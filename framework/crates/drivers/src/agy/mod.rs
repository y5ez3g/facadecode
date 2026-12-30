//! Antigravity.
//!
//! Each run loads its plugin from its private folder.

mod launch;
mod session;

use facade_base::model::error::ErrorBody;
use facade_kernel::interface::Program;
use facade_kernel::interface::history::uuid;
use facade_kernel::interface::hooks::{Hook, HookOutcome};
use facade_kernel::interface::reading::Reading;
use facade_kernel::interface::tools::{NativeRelay, RelayOwner, Tools};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {}

impl Program for Driver {}

impl Tools for Driver {
    /// Reads the current conversation ID from the input to Antigravity's title command. For runs
    /// started by earlier versions, the `instructions` hook must also return a JSON object when no
    /// instructions are available.
    fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
        match hook.event {
            "title" => HookOutcome {
                session: session::shown_by_title(hook.input).unwrap_or_default(),
                output: None,
            },
            "instructions" => HookOutcome {
                output: Some(hook.instructions.map_or("{}".into(), |instructions| {
                    json!({ "injectSteps": [{ "ephemeralMessage": instructions }] }).to_string()
                })),
                ..HookOutcome::default()
            },
            _ => HookOutcome::default(),
        }
    }

    /// Checks the conversation ID in each call's metadata because all conversations in an
    /// Antigravity process share one relay. The recorded ID must be a canonical UUID.
    fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        if !relay.helpers.is_empty() {
            return Ok(RelayOwner::Other);
        }
        let key = "antigravity.google/root_conversation_id";
        let named = relay.meta.and_then(|meta| meta.get(key)?.as_str());
        let own = relay.session.filter(|id| uuid(id).as_deref() == Some(*id));
        Ok(if own.is_some() && named == own {
            RelayOwner::Run
        } else {
            RelayOwner::OtherSession
        })
    }
}

impl Reading for Driver {}
