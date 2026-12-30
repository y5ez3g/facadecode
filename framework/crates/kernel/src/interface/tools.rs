//! Defines how drivers prepare tools, handle hooks and identify a run's relay.

use std::path::Path;

use facade_base::model::error::ErrorBody;
use facade_base::process::ProcessIdentity;
use serde_json::Value;

use crate::interface::Cli;
use crate::interface::hooks::{Hook, HookOutcome, session_start};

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
