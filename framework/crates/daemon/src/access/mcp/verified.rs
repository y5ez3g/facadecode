//! The actor and daemon operations of a relay.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;

use facade_base::api_v1;
use facade_base::api_v1::daemon as wire;
use facade_base::model::agent::{AgentKind, AgentRef};
use facade_base::model::error::ErrorBody;
use serde_json::Value;
use tokio::sync::Mutex;

use crate::access::calls::CallResult;
use crate::access::mcp::{InboxAnswer, InboxOutput, Relay};
use crate::bus::{InboxRead, SendControl};
use crate::network::StopNotice;
use crate::request::Cancel;

/// The agent on whose behalf the relay makes calls.
#[derive(Clone)]
pub(in crate::access) struct ActorIdentity {
    pub(in crate::access) reference: AgentRef,
    pub(in crate::access) kind: AgentKind,
    pub(in crate::access) receives_terminal_messages: bool,
}

pub(in crate::access) type ActorFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Daemon services for one relay. Once a request establishes the relay's actor, all calls on that
/// connection act on behalf of that actor.
pub(in crate::access) trait ActorServices: Send + Sync {
    /// Returns the relay's actor, or `None` before a request establishes it.
    fn established_actor(&self) -> Option<&ActorIdentity>;

    /// Verifies the relay's actor for a tool call. For a new Guest, the first tool call registers
    /// the Guest with `app` as the client name, if supplied.
    fn authenticate<'a>(
        &'a self,
        credential: Option<&'a str>,
        meta: Option<&'a Value>,
        app: Option<&'a str>,
    ) -> ActorFuture<'a, Result<ActorIdentity, ErrorBody>>;

    /// Verifies the relay's managed run without registering a Guest. Returns the run's instructions
    /// for the reply to `initialize`, or `None` for a Guest.
    fn instructions<'a>(
        &'a self,
        credential: Option<&'a str>,
        meta: Option<&'a Value>,
    ) -> ActorFuture<'a, Result<Option<String>, ErrorBody>>;

    /// Verifies the relay's managed run, if it has one, without registering a Guest.
    fn find_run<'a>(
        &'a self,
        credential: Option<&'a str>,
        meta: Option<&'a Value>,
    ) -> ActorFuture<'a, Result<(), ErrorBody>>;

    /// Runs a Daemon API operation for the actor.
    fn call(
        &self,
        call: wire::DaemonCall,
        control: SendControl,
        cancel: Cancel,
        stop_accepted: Option<StopNotice>,
    ) -> ActorFuture<'_, Result<CallResult, api_v1::ErrorBody>>;

    /// Reads the actor's inbox.
    fn read_inbox(
        &self,
        read: InboxRead,
        cancel: Cancel,
        output: Option<InboxOutput>,
    ) -> ActorFuture<'_, Result<InboxAnswer, ErrorBody>>;

    /// Returns a result for each machine in `machines` that responded. Each result lists the CLIs
    /// the actor can start there or explains why the list is unavailable.
    fn discover_clis<'a>(
        &'a self,
        machines: &'a [wire::MachineQuery],
        deadline: Instant,
    ) -> ActorFuture<'a, BTreeMap<String, Result<Vec<String>, String>>>;
}

pub(super) struct Verified {
    pub(super) services: Arc<dyn ActorServices>,
    connection: Mutex<Connection>,
}

#[derive(Default)]
struct Connection {
    client_name: Option<String>,
    /// Whether a tool call has verified the actor. The first tool call verifies the actor even if
    /// `initialize` or `tools/list` has already established its identity.
    authenticated: bool,
}

impl Verified {
    pub(super) fn new(services: Arc<dyn ActorServices>) -> Self {
        Self {
            services,
            connection: Mutex::default(),
        }
    }

    pub(super) async fn initialize(
        &self,
        relay: &Relay,
        client_name: Option<&str>,
        meta: Option<&Value>,
    ) -> Result<Option<String>, ErrorBody> {
        {
            let mut connection = self.connection.lock().await;
            if !connection.authenticated {
                connection.client_name = client_name.map(str::to_string);
            }
        }
        self.services.instructions(credential(relay), meta).await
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
        if connection.authenticated
            && let Some(actor) = self.services.established_actor()
            && (credential.is_some() || actor.kind == AgentKind::Guest)
        {
            return Ok(actor.clone());
        }
        let identity = self
            .services
            .authenticate(credential, meta, connection.client_name.as_deref())
            .await?;
        connection.authenticated = true;
        Ok(identity)
    }

    pub(super) async fn find_run(&self, relay: &Relay, meta: Option<&Value>) {
        let found = self.services.find_run(credential(relay), meta).await;
        if found.is_err() {
            // The error can describe private run material. Keep it out of logs.
            facade_base::log::write("facade-mcp", "warn", "could not verify the relay's run");
        }
    }
}

fn credential(relay: &Relay) -> Option<&str> {
    relay.hello.args.windows(2).find_map(|pair| {
        (pair[0] == facade_kernel::interface::mcp::RUN_CREDENTIAL_ARG).then_some(pair[1].as_str())
    })
}

/// Test services that run without a daemon.
#[cfg(test)]
#[derive(Default)]
pub(super) struct NoDaemon {
    /// The identity returned when a tool call passes verification.
    pub(super) actor: Option<ActorIdentity>,
    /// The `nativeSession` each tool call must supply, if set.
    pub(super) session: Option<&'static str>,
}

#[cfg(test)]
impl ActorServices for NoDaemon {
    fn established_actor(&self) -> Option<&ActorIdentity> {
        self.actor.as_ref()
    }

    fn authenticate<'a>(
        &'a self,
        _credential: Option<&'a str>,
        meta: Option<&'a Value>,
        _app: Option<&'a str>,
    ) -> ActorFuture<'a, Result<ActorIdentity, ErrorBody>> {
        let identity = self.actor.clone();
        let identity = identity.expect("this tool call must not authenticate");
        let named = meta.and_then(|meta| meta["nativeSession"].as_str());
        let answer = if self.session.is_some() && self.session != named {
            Err(ErrorBody::refused(
                "This request does not match the relay's managed session",
            ))
        } else {
            Ok(identity)
        };
        Box::pin(async { answer })
    }

    fn instructions<'a>(
        &'a self,
        _credential: Option<&'a str>,
        _meta: Option<&'a Value>,
    ) -> ActorFuture<'a, Result<Option<String>, ErrorBody>> {
        Box::pin(async { Ok(None) })
    }

    fn find_run<'a>(
        &'a self,
        _credential: Option<&'a str>,
        _meta: Option<&'a Value>,
    ) -> ActorFuture<'a, Result<(), ErrorBody>> {
        Box::pin(async { Ok(()) })
    }

    fn call(
        &self,
        _call: wire::DaemonCall,
        _control: SendControl,
        _cancel: Cancel,
        _stop_accepted: Option<StopNotice>,
    ) -> ActorFuture<'_, Result<CallResult, api_v1::ErrorBody>> {
        panic!("a rejected tool call must not reach the daemon")
    }

    fn read_inbox(
        &self,
        _read: InboxRead,
        _cancel: Cancel,
        _output: Option<InboxOutput>,
    ) -> ActorFuture<'_, Result<InboxAnswer, ErrorBody>> {
        panic!("unit tests have no inbox")
    }

    fn discover_clis<'a>(
        &'a self,
        _machines: &'a [wire::MachineQuery],
        _deadline: Instant,
    ) -> ActorFuture<'a, BTreeMap<String, Result<Vec<String>, String>>> {
        panic!("unit tests have no machines")
    }
}
