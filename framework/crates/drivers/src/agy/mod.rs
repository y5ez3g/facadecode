//! Antigravity.
//!
//! Each run loads its plugin from its private folder.

mod launch;
mod session;

use std::time::{Duration, Instant};

use facade_base::model::error::ErrorBody;
use facade_base::model::terminal::InputState;
use facade_kernel::interface::Program;
use facade_kernel::interface::history::uuid;
use facade_kernel::interface::hooks::{Hook, HookOutcome};
use facade_kernel::interface::input_box::visible;
use facade_kernel::interface::reading::{Frame, Pattern, Reading, ToolsPanel};
use facade_kernel::interface::tools::{
    NativeRelay, RelayOwner, ToolPress, ToolStartup, ToolStatus, ToolStep, ToolView, Tools,
};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {}

impl Program for Driver {}

impl Tools for Driver {
    fn start_tools(
        &self,
        panel: &'static ToolsPanel,
        deadline: Instant,
    ) -> Option<Box<dyn ToolStartup>> {
        Some(Box::new(ToolStart {
            panel,
            phase: ToolPhase::Input,
            deadline,
            issued: false,
            before: None,
            echo_at: None,
        }))
    }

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

/// Opens the CLI's MCP panel during startup to check that Facade Framework's server is ready before
/// the first turn (START-47).
///
/// Before Enter, the cursor row must show a fresh `typed` match for the quiet interval.
/// A completion or an old command elsewhere is insufficient. The echo and panel share the startup
/// deadline. Send the close key only when the same complete frame matches both `opened` and
/// `ready`.
///
/// The pause starts when the terminal finishes writing the close key. Even after a timeout, if the
/// daemon has tried to type the command, hold messages while the frame is incomplete, a dialog or
/// the panel is visible, or the cursor row still contains the command.
struct ToolStart {
    panel: &'static ToolsPanel,
    phase: ToolPhase,
    deadline: Instant,
    /// Whether the system has already taken the most recent stroke.
    issued: bool,
    /// The row at the instant the startup command went to the terminal.
    before: Option<String>,
    echo_at: Option<Instant>,
}

enum ToolPhase {
    Input,
    Text,
    Panel,
    Drain,
    Pause,
    Done,
}

impl ToolStart {
    fn wait(&mut self, phase: ToolPhase, deadline: Instant) {
        self.phase = phase;
        self.deadline = deadline;
        self.issued = false;
    }

    fn wake(&self, view: &ToolView<'_>) -> Option<Instant> {
        match self.phase {
            ToolPhase::Input
                if view.start_bound.is_none() || view.input == InputState::Interaction =>
            {
                None
            }
            ToolPhase::Text => Some(
                self.echo_at
                    .map_or(self.deadline, |at| self.deadline.min(at + view.quiet)),
            ),
            ToolPhase::Drain if self.issued => None,
            _ => Some(self.deadline),
        }
    }

    fn input(
        &mut self,
        now: Instant,
        view: &ToolView<'_>,
        press: &mut dyn FnMut(ToolPress) -> Result<(), String>,
    ) -> Option<Result<String, String>> {
        let input = if !view.complete {
            InputState::Unknown
        } else if view.input == InputState::Usable && !self.can_type(view.frame) {
            InputState::Draft
        } else {
            view.input
        };
        let deadline = view.start_bound?;
        if input == InputState::Interaction {
            return None;
        }
        if input == InputState::Unknown && now < deadline {
            self.deadline = deadline;
            return None;
        }
        // A draft read while the CLI still draws may be half of a redraw: judged once the screen is
        // still, or once the start's time is up.
        if input == InputState::Draft && now < view.still_at && now < deadline {
            self.deadline = deadline.min(view.still_at);
            return None;
        }
        let failure = match input {
            InputState::Unknown => {
                "its input showed nothing it could read before its startup deadline".into()
            }
            InputState::Usable if view.works => {
                "it was working when its input first showed empty".into()
            }
            InputState::Usable if now >= deadline => {
                "its input first showed empty at the startup deadline".into()
            }
            InputState::Usable => match press(ToolPress::Text {
                text: self.panel.text.clone(),
                deadline,
            }) {
                Ok(()) => {
                    self.wait(ToolPhase::Text, deadline);
                    return None;
                }
                Err(why) => why,
            },
            input => format!("its input first read {}", input.as_str()),
        };
        self.phase = ToolPhase::Done;
        Some(Err(failure))
    }

    fn text(
        &mut self,
        now: Instant,
        view: &ToolView<'_>,
        press: &mut dyn FnMut(ToolPress) -> Result<(), String>,
    ) -> Option<Result<String, String>> {
        if now < self.deadline {
            if !view.typing
                && view.complete
                && view.input == InputState::Usable
                && self.echoed(view.frame)
            {
                if now < *self.echo_at.get_or_insert(now) + view.quiet {
                    return None;
                }
                if let Err(why) = press(ToolPress::Key {
                    key: "Enter".into(),
                    deadline: self.deadline,
                }) {
                    self.phase = ToolPhase::Done;
                    return Some(Err(why));
                }
                self.wait(ToolPhase::Panel, self.deadline);
            } else {
                self.echo_at = None;
            }
            return None;
        }
        Some(Err(self.unsubmitted_command()))
    }

    // START-47. The command has its own insertion site. An identical item in
    // a completion list can neither authorize Enter nor hide the real echo.
    fn can_type(&self, frame: &Frame) -> bool {
        let mut prefix = command_row(frame, true);
        prefix.push_str(&self.panel.text);
        self.panel.typed.is_match(&prefix)
    }

    fn echoed(&self, frame: &Frame) -> bool {
        let row = command_row(frame, false);
        self.panel.typed.is_match(row.trim_end())
            && self
                .before
                .as_ref()
                .is_some_and(|before| typed_over(before, &row, &self.panel.text))
    }

    fn remains(&self, view: &ToolView<'_>) -> bool {
        self.before.is_some()
            && (!view.complete
                || view.input == InputState::Interaction
                || shows(view.frame, &self.panel.opened)
                || command_row(view.frame, false).contains(&self.panel.text))
    }

    fn ready_panel(&self, frame: &Frame) -> bool {
        shows(frame, &self.panel.opened) && shows(frame, &self.panel.ready)
    }

    fn unsubmitted_command(&mut self) -> String {
        self.phase = ToolPhase::Done;
        let text = &self.panel.text;
        let mut reason = format!("the startup deadline passed before {text} was submitted");
        if self.before.is_some() {
            reason.push_str(&format!(
                ", and some or all of {text} may remain in its input"
            ));
        }
        reason
    }

    fn panel(
        &mut self,
        now: Instant,
        view: &ToolView<'_>,
        press: &mut dyn FnMut(ToolPress) -> Result<(), String>,
    ) -> Option<Result<String, String>> {
        if now >= self.deadline {
            if !self.issued {
                return Some(Err(self.unsubmitted_command()));
            }
            self.phase = ToolPhase::Done;
            return Some(Err(
                "its panel did not show its tools ready by the startup deadline".into(),
            ));
        }
        if view.typing || !view.complete || !self.ready_panel(view.frame) {
            return None;
        }
        Some(Ok(
            match press(ToolPress::Key {
                key: self.panel.close.clone(),
                deadline: self.deadline,
            }) {
                Ok(()) => {
                    self.wait(ToolPhase::Drain, self.deadline);
                    "its tools showed ready".into()
                }
                Err(why) => {
                    self.phase = ToolPhase::Done;
                    format!("its tools showed ready, and its panel could not be closed: {why}")
                }
            },
        ))
    }
}

/// START-47. Checks whether the CLI echoed `text` on the cursor row. Ignore blanks.
/// The row must have changed. Split it at the last occurrence of `text`.
/// `before` must start with the same prefix. The rest of `before` must not contain
/// `text`. If anything follows the last occurrence, it must match that remainder.
fn typed_over(before: &str, row: &str, text: &str) -> bool {
    let [old, now, text] = [before, row, text].map(|s| visible(s).collect::<String>());
    if old == now {
        return false;
    }
    let Some((left, right)) = now.rsplit_once(&text) else {
        return false;
    };
    let Some(rest) = old.strip_prefix(left) else {
        return false;
    };
    !rest.contains(&text) && (right.is_empty() || rest == right)
}

fn command_row(frame: &Frame, prefix: bool) -> String {
    let (col, row) = frame.cursor;
    frame
        .rows
        .get(row)
        .into_iter()
        .flatten()
        .take(if prefix { col } else { usize::MAX })
        .map(|cell| cell.text())
        .collect()
}

fn shows(frame: &Frame, pattern: &Pattern) -> bool {
    (frame.lines().iter()).any(|line| pattern.is_match(line.trim_end()))
}

impl ToolStartup for ToolStart {
    fn step(
        &mut self,
        now: Instant,
        view: &ToolView<'_>,
        press: &mut dyn FnMut(ToolPress) -> Result<(), String>,
    ) -> ToolStep {
        let outcome = match self.phase {
            ToolPhase::Input => self.input(now, view, press),
            ToolPhase::Text => self.text(now, view, press),
            ToolPhase::Panel => self.panel(now, view, press),
            ToolPhase::Drain if !self.issued && now >= self.deadline => {
                self.phase = ToolPhase::Done;
                Some(Err(
                    "its startup deadline passed before it could close the panel".into(),
                ))
            }
            ToolPhase::Drain if self.issued && !view.typing => {
                self.phase = ToolPhase::Done;
                Some(Err(
                    "its tool panel close key failed to reach the terminal".into()
                ))
            }
            ToolPhase::Drain => None,
            ToolPhase::Pause => {
                if now >= self.deadline {
                    self.phase = ToolPhase::Done;
                }
                None
            }
            ToolPhase::Done => None,
        };
        let done = matches!(self.phase, ToolPhase::Done);
        ToolStep {
            wake: if done { None } else { self.wake(view) },
            outcome,
            keep: !done || self.remains(view),
        }
    }

    fn status(&self) -> ToolStatus {
        match self.phase {
            ToolPhase::Input => ToolStatus::Watching,
            ToolPhase::Drain if self.issued => ToolStatus::Finishing,
            ToolPhase::Pause => ToolStatus::Finishing,
            ToolPhase::Done => ToolStatus::Done,
            _ => ToolStatus::Active,
        }
    }

    fn can_write(&self, frame: &Frame) -> bool {
        match self.phase {
            ToolPhase::Text => self.can_type(frame),
            ToolPhase::Panel => self.echoed(frame),
            ToolPhase::Drain => self.ready_panel(frame),
            _ => false,
        }
    }

    fn owns_dialog(&self, frame: &Frame) -> bool {
        (matches!(self.phase, ToolPhase::Drain)
            || (matches!(self.phase, ToolPhase::Panel) && self.issued))
            && shows(frame, &self.panel.opened)
    }

    fn interrupt(&mut self) -> Option<String> {
        let mut reason = String::from("its CLI began waiting for a person during tool preparation");
        if self.before.is_some()
            && (matches!(self.phase, ToolPhase::Text)
                || (matches!(self.phase, ToolPhase::Panel) && !self.issued))
        {
            reason.push_str(&format!(
                ", and some or all of {} may remain in its input",
                self.panel.text
            ));
        }
        self.phase = ToolPhase::Done;
        Some(reason)
    }

    fn issued(&mut self, frame: &Frame) {
        self.issued = true;
        if matches!(self.phase, ToolPhase::Text) {
            self.before = Some(command_row(frame, false));
        }
    }

    fn written(&mut self, at: Instant, escape_delay: Duration) {
        if self.issued && matches!(self.phase, ToolPhase::Drain) {
            self.wait(ToolPhase::Pause, at + escape_delay);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::typed_over;

    /// START-47. A command shows on the cursor's row typed over what the row showed before: in
    /// place of a hint, after a partial copy, or inside earlier text, but not where the row did
    /// not change, does not show it, or already held it.
    #[test]
    fn start_47_a_command_counts_only_typed_over_the_row_it_changed() {
        for (before, row, typed) in [
            ("> ", "> /mcp", true),
            ("> type a command", "> /mcp", true),
            ("> /mc", "> /mcp", true),
            ("> ab", "> a/mcpb", true),
            ("> /mcp", "> /mcp", false),
            ("> ", "> /mc", false),
            ("> ab", "> x/mcp", false),
            ("> /mcpx", "> /mcp", false),
        ] {
            assert_eq!(typed_over(before, row, "/mcp"), typed, "{before:?} {row:?}");
        }
    }
}
