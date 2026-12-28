//! The actor and daemon operations of a relay.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::time::Instant;

use facade_base::api_v1;
use facade_base::api_v1::daemon as wire;
use facade_base::model::agent::{AgentKind, AgentRef};
use facade_base::model::error::ErrorBody;
use serde_json::Value;
use tokio::sync::Mutex;

use crate::access::calls::CallResult;
use crate::access::mcp::{
    AcquirePresence, CatalogEvent, InboxAnswer, InboxOutput, Initialization, PresenceStage, Relay,
};
use crate::bus::{InboxRead, SendControl};
use crate::records::api::Cancel;

#[derive(Clone)]
pub(in crate::access) struct ActorIdentity {
    pub(in crate::access) reference: AgentRef,
    pub(in crate::access) kind: AgentKind,
    pub(in crate::access) receives_terminal_messages: bool,
}

pub(in crate::access) struct AuthenticatedActor {
    pub(in crate::access) identity: ActorIdentity,
    /// The live connection may hold this after it has served its catalog.
    pub(in crate::access) acquire: Option<AcquirePresence>,
}

pub(in crate::access) type ActorFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub(in crate::access) type Authenticate = Box<
    dyn for<'a> Fn(
            Option<&'a str>,
            Option<&'a Value>,
            Option<&'a str>,
        ) -> ActorFuture<'a, Result<AuthenticatedActor, ErrorBody>>
        + Send
        + Sync,
>;

pub(in crate::access) type ActorCall = Box<
    dyn for<'a> Fn(
            &'a AgentRef,
            wire::DaemonCall,
            SendControl,
            Cancel,
            Option<crate::network::StopNotice>,
        ) -> ActorFuture<'a, Result<CallResult, api_v1::ErrorBody>>
        + Send
        + Sync,
>;

pub(in crate::access) type ReadInbox = Box<
    dyn for<'a> Fn(
            &'a AgentRef,
            InboxRead,
            Cancel,
            Option<InboxOutput>,
        ) -> ActorFuture<'a, Result<InboxAnswer, ErrorBody>>
        + Send
        + Sync,
>;

pub(in crate::access) type DiscoverClis = Box<
    dyn for<'a> Fn(
            &'a AgentRef,
            &'a [wire::MachineQuery],
            Instant,
        ) -> ActorFuture<'a, BTreeMap<String, Result<Vec<String>, String>>>
        + Send
        + Sync,
>;

/// The instructions for the verified run and its prepared initialize lease.
pub(in crate::access) type ManagedInstructions = Box<
    dyn for<'a> Fn(
            Option<&'a str>,
            Option<&'a Value>,
        ) -> ActorFuture<'a, Result<Initialization, ErrorBody>>
        + Send
        + Sync,
>;

/// Prepares catalog presence for a verified run without joining a Guest.
pub(in crate::access) type Ready = Box<
    dyn for<'a> Fn(
            Option<&'a str>,
            Option<&'a Value>,
            CatalogEvent,
        ) -> ActorFuture<'a, anyhow::Result<Option<AcquirePresence>>>
        + Send
        + Sync,
>;

pub(in crate::access) struct ActorServices {
    pub(in crate::access) authenticate: Authenticate,
    pub(in crate::access) call: ActorCall,
    pub(in crate::access) read_inbox: ReadInbox,
    pub(in crate::access) managed_instructions: ManagedInstructions,
    pub(in crate::access) ready: Ready,
}

pub(super) struct Verified {
    pub(super) services: ActorServices,
    pub(super) discover_clis: Option<DiscoverClis>,
    connection: Mutex<Connection>,
}

#[derive(Default)]
struct Connection {
    client_name: Option<String>,
    actor: Option<ActorIdentity>,
}

impl Verified {
    pub(super) fn new(services: ActorServices) -> Self {
        Self {
            services,
            discover_clis: None,
            connection: Mutex::default(),
        }
    }

    pub(super) async fn initialize(
        &self,
        relay: &Relay,
        client_name: Option<&str>,
        meta: Option<&Value>,
    ) -> Result<Initialization, ErrorBody> {
        {
            let mut connection = self.connection.lock().await;
            if connection.actor.is_none() {
                connection.client_name = client_name.map(str::to_string);
            }
        }
        (self.services.managed_instructions)(credential(relay), meta).await
    }

    pub(super) async fn actor(
        &self,
        relay: &Relay,
        meta: Option<&Value>,
    ) -> Result<ActorIdentity, ErrorBody> {
        let credential = credential(relay);
        let mut connection = self.connection.lock().await;
        // A native host can share its server across sessions. Its current request still
        // has to prove the managed actor even after the connection established one.
        if let Some(actor) = &connection.actor
            && (credential.is_some() || actor.kind == AgentKind::Guest)
        {
            return Ok(actor.clone());
        }
        let AuthenticatedActor { identity, acquire } =
            (self.services.authenticate)(credential, meta, connection.client_name.as_deref())
                .await?;
        if let Some(acquire) = acquire {
            relay.acquire_presence(PresenceStage::Authenticated, acquire);
        }
        connection.actor = Some(identity.clone());
        Ok(identity)
    }

    pub(super) async fn prepare_presence(
        &self,
        relay: &Relay,
        event: CatalogEvent,
        meta: Option<&Value>,
    ) -> Option<AcquirePresence> {
        match (self.services.ready)(credential(relay), meta, event).await {
            Ok(acquire) => acquire,
            // The callback can inspect private run material. Keep it out of logs.
            Err(_) => {
                facade_base::log::write(
                    "facade-mcp",
                    "warn",
                    "could not show that the verified run's tools are there",
                );
                None
            }
        }
    }
}

fn credential(relay: &Relay) -> Option<&str> {
    relay.hello.args.windows(2).find_map(|pair| {
        (pair[0] == facade_kernel::interface::mcp::RUN_CREDENTIAL_ARG).then_some(pair[1].as_str())
    })
}
