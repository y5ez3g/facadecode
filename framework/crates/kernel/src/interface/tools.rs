//! Defines how drivers prepare tools, handle hooks and identify a run's relay.

use std::path::Path;
use std::time::{Duration, Instant};

use facade_base::model::error::ErrorBody;
use facade_base::model::terminal::InputState;
use facade_base::process::ProcessIdentity;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::interface::Cli;
use crate::interface::hooks::{Hook, HookOutcome, session_start};
use crate::interface::reading::{self, Frame, ToolsPanel};

/// How the CLI receives Facade Framework's tools and managed instructions.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolsRule {
    /// Whether the CLI gets the managed instructions through its own channel.
    #[serde(default)]
    managed_instructions_from_hook: bool,
    /// Whether the CLI starts the relay at launch and defers requesting the tool list until the
    /// model first needs a Facade Framework tool. If so, Facade Framework treats the tools as
    /// available as soon as the relay answers `initialize` (START-46).
    #[serde(default)]
    deferred_tool_list: bool,
}

/// The driver's operations for CLI hooks and MCP relays.
pub trait Tools {
    /// START-47. A CLI that starts its tool servers only after an interactive command
    /// can plan that command and check its result for each run. Most need no input.
    fn start_tools(
        &self,
        _panel: &'static ToolsPanel,
        _deadline: Instant,
    ) -> Option<Box<dyn ToolStartup>> {
        None
    }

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

/// START-47. A driver whose tools need an interactive start plans one run's input.
/// The actor owns the plan and all terminal I/O. Requests can expire before issue.
pub trait ToolStartup: Send + Sync {
    /// Read a frame or timer and request input through the actor's queue.
    /// The actor rejects a second request while the first is pending.
    fn step(
        &mut self,
        now: Instant,
        view: &ToolView<'_>,
        press: &mut dyn FnMut(ToolPress) -> Result<(), String>,
    ) -> ToolStep;
    /// Whether a person's key can take over or has to wait.
    fn status(&self) -> ToolStatus;
    /// Distinguish a dialog opened by this plan from a question for the person.
    fn owns_dialog(&self, frame: &Frame) -> bool;
    /// The actor cancels pending requests when a question appears. Return a warning, if any.
    fn interrupt(&mut self) -> Option<String>;
    /// Recheck a queued request against the latest complete frame before issue.
    fn can_write(&self, frame: &Frame) -> bool;
    /// Capture what was on screen when the terminal took the request.
    fn issued(&mut self, frame: &Frame);
    /// Start any key interval at the actual completion time, even for a late receipt.
    fn written(&mut self, at: Instant, escape_delay: Duration);
}

/// A driver can wait for a quiet frame or a fresh echo without reading a clock or terminal.
pub struct ToolView<'a> {
    /// The same screen the actor used to read the input.
    pub frame: &'a Frame,
    /// Whether the terminal finished drawing this frame.
    pub complete: bool,
    /// What the actor can use the input box for.
    pub input: InputState,
    /// Whether a turn is already under way.
    pub works: bool,
    /// Suspended while the CLI asks its own question.
    pub start_bound: Option<Instant>,
    /// When the current drawing counts as still.
    pub still_at: Instant,
    /// How long to observe unchanged input.
    pub quiet: Duration,
    /// Whether the typist still has calls to finish.
    pub typing: bool,
}

/// A CLI can require separate confirmation after echoing pasted text.
pub enum ToolPress {
    /// Paste the text without submitting it.
    Text {
        /// Command to paste.
        text: String,
        /// The request expires at this instant.
        deadline: Instant,
    },
    /// Request one key.
    Key {
        /// Key name accepted by the typist.
        key: String,
        /// The request expires at this instant.
        deadline: Instant,
    },
}

/// An interactive start can yield to the person before requesting any input.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToolStatus {
    /// A key from the person can take over.
    Watching,
    /// Keep other input queued.
    Active,
    /// The actor has sent the final key. Wait for the write receipt and the pause after the write.
    Finishing,
    /// Release keys and calls even if delivery must still wait.
    Done,
}

/// A plan can keep messages waiting after it releases the person's keys, for
/// example while its command remains in the input box.
pub struct ToolStep {
    /// Next timer, if needed. Output also wakes the actor.
    pub wake: Option<Instant>,
    /// A success or failure to log on this call.
    pub outcome: Option<Result<String, String>>,
    /// Keep the plan and hold messages until another observation.
    pub keep: bool,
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
    /// Ask for a fresh plan when a rule describes interactive tool setup (START-47).
    pub fn start_tools(&'static self, deadline: Instant) -> Option<Box<dyn ToolStartup>> {
        self.driver()
            .start_tools(reading::startup(self).tools.as_ref()?, deadline)
    }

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
