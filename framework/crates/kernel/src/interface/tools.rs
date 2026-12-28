//! Defines how a driver handles the CLI's hooks and determines whether a relay belongs to a run.

use std::path::Path;

use facade_base::model::error::ErrorBody;
use facade_base::process::ProcessIdentity;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::interface::Cli;
use crate::interface::hooks::{Hook, HookOutcome, session_start};

/// How the CLI receives Facade Framework's tools and managed instructions.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolsRule {
    /// Whether the CLI gets the managed instructions through its own channel.
    #[serde(default)]
    pub(crate) managed_instructions_from_hook: bool,
    /// Whether the CLI starts the relay at launch and defers requesting the tool list until the
    /// model first needs a Facade Framework tool. If so, Facade Framework treats the tools as
    /// available as soon as the relay answers `initialize` (START-46).
    #[serde(default)]
    pub(crate) deferred_tool_list: bool,
}

/// The driver's operations for CLI hooks and MCP relays.
pub trait Tools {
    /// Returns any session change reported by the hook and any text the hook should print. The
    /// CLI's hook runs `facade hook`, which calls this method. By default, the method reads the
    /// session from a standard `SessionStart` event and returns no text to print.
    fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
        session_start(hook)
    }

    /// Determines whether a relay without a run credential belongs to this run, to another session
    /// or to another program. By default, a relay without a run credential does not belong to this
    /// run.
    fn relay_owner(&self, _relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        Ok(RelayOwner::Other)
    }
}

/// A relay without a run credential and the CLI process it descends from. The daemon has verified
/// that the CLI process matches the one recorded for the run (SEC-25).
pub struct NativeRelay<'a> {
    /// The processes between the CLI and the relay, starting with the one closest to the CLI.
    pub helpers: &'a [ProcessIdentity],
    /// The identity of the run's CLI process.
    pub cli: &'a ProcessIdentity,
    /// The identity of the relay process.
    pub relay: &'a ProcessIdentity,
    /// The folder in which the run started.
    pub folder: &'a Path,
    /// The session ID recorded for the run, if any.
    pub session: Option<&'a str>,
    /// The tool call's `_meta` field, or `None` if the relay has received no call or the call has
    /// no metadata.
    pub meta: Option<&'a Value>,
}

/// The owner of a relay without a run credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayOwner {
    /// The managed run.
    Run,
    /// Another session of the run's CLI process, or a session that the driver cannot identify.
    OtherSession,
    /// Another program started by the run's CLI process.
    Other,
}

impl Cli {
    /// See [`Tools::on_hook`].
    pub fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
        self.driver().on_hook(hook)
    }

    /// Calls [`Tools::relay_owner`] on the CLI's driver. This call blocks.
    pub fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        self.driver().relay_owner(relay)
    }

    /// Whether the CLI gets the managed instructions through its own channel, so that the MCP
    /// server leaves them out.
    pub fn instructs_by_hook(&self) -> bool {
        self.profile().tools.managed_instructions_from_hook
    }

    /// Whether the CLI starts the relay at launch and defers requesting the tool list until the
    /// model first needs a Facade Framework tool. If so, Facade Framework treats the tools as
    /// available as soon as the relay answers `initialize` (START-46).
    pub fn defers_tool_list(&self) -> bool {
        self.profile().tools.deferred_tool_list
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::test_support::catalog;

    /// Checks that, by default, a relay without a run credential does not belong to the run even if
    /// the CLI starts it directly (SEC-25).
    #[test]
    fn a_relay_without_a_run_credential_is_not_the_run_s_by_default() {
        let process = |pid| ProcessIdentity {
            pid,
            birth: "1".into(),
        };
        let relay = NativeRelay {
            helpers: &[],
            cli: &process(1),
            relay: &process(9),
            folder: Path::new("/work"),
            session: None,
            meta: None,
        };
        let catalog = catalog(&[("plain", json!({}))]);
        let owner = catalog.get("plain").unwrap().unwrap().relay_owner(&relay);
        assert_eq!(owner, Ok(RelayOwner::Other));
    }
}
