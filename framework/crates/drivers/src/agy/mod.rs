//! Antigravity.
//!
//! Each run loads its plugin from its private folder.

mod launch;
mod session;

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Instant;

use facade_base::model::agent::WaitKind;
use facade_base::model::error::ErrorBody;
use facade_base::model::terminal::InputState;
use facade_base::system::{SYSTEM, System};
use facade_kernel::interface::Program;
use facade_kernel::interface::history::uuid;
use facade_kernel::interface::hooks::{Hook, HookOutcome};
use facade_kernel::interface::input_box::visible;
use facade_kernel::interface::reading::{CliState, Frame, Pattern, Reading, Ready, Report};
use facade_kernel::interface::start_keys::{
    KeyPress, KeyStatus, KeyStep, KeyTarget, KeyView, StartKeys,
};
use facade_kernel::interface::tools::{NativeRelay, RelayOwner, Tools};
use serde::Deserialize;
use serde_json::json;

/// How Antigravity checks the saved sign-in each time it starts.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {
    /// The last line on the screen during the check.
    signing_in: Pattern,
    /// The words of the report that Antigravity sends during every check, also for a person who is
    /// signed in.
    sign_in_report: String,
    /// The heading of the sign-in menu, also used to read an earlier daemon's saved check.
    login_methods: Pattern,
    /// The panel of MCP servers, which a start opens and closes (START-47).
    panel: Panel,
}

/// Antigravity's panel of MCP servers: what opens it, what shows it and what closes it.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Panel {
    /// The command that opens the panel, which starts the servers.
    text: String,
    /// The line that shows the panel's command alone in the input.
    typed: Pattern,
    /// The line that shows Facade Framework's server ready.
    ready: Pattern,
    /// A line that shows the panel open.
    opened: Pattern,
    /// The key that closes the panel.
    close: String,
}

/// Where a run's saved instructions stand in its folder, as earlier versions wrote them.
const INSTRUCTIONS_FILE: &str = "instructions.md";

/// The person's own title command in the `arguments` of a `title` hook: the word after the session
/// file, unless that is the option that names the CLI.
fn title_command<'a>(arguments: &[&'a str]) -> Option<&'a str> {
    (arguments.get(1).copied()).filter(|word| !word.is_empty() && !word.starts_with("--cli"))
}

/// Runs the shell command `command`, with the shell Antigravity uses for title commands, with
/// `input` on its standard input and the hook's standard output and error as its own, and waits
/// for it.
fn pipe_to_shell(command: &str, input: &[u8]) {
    let (program, arguments): (_, &[&str]) = match SYSTEM {
        System::Unix => ("/bin/sh", &["-c"]),
        System::Windows => ("cmd.exe", &["/d", "/s", "/c"]),
    };
    let shell = Command::new(program)
        .args(arguments)
        .arg(command)
        .stdin(Stdio::piped())
        .spawn();
    if let Ok(mut shell) = shell {
        if let Some(mut stdin) = shell.stdin.take() {
            let _ = stdin.write_all(input);
        }
        let _ = shell.wait();
    }
}

impl Program for Driver {}

impl Tools for Driver {
    /// Reads the current conversation ID from the input to Antigravity's title command and saves
    /// it, then passes the same input to the person's own title command the hook command names. For
    /// runs started by earlier versions, the `instructions` hook must also return a JSON object when
    /// no instructions are available; this driver reads the run's saved instructions itself.
    fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
        match hook.event {
            "title" => {
                let session = session::shown_by_title(hook.input).unwrap_or_default();
                let Some(command) = title_command(hook.arguments) else {
                    return HookOutcome {
                        session,
                        output: None,
                    };
                };
                // The person's command can take long, and Antigravity can end the hook with it. So
                // the session is saved before it and not once more after it, when a later title can
                // have named another conversation. A write failure must not keep their title away.
                if let Some(folder) = hook.folder {
                    let _ = session.save(folder);
                }
                pipe_to_shell(command, hook.input);
                HookOutcome::default()
            }
            "instructions" => HookOutcome {
                output: Some(
                    hook.folder
                        .and_then(|folder| {
                            std::fs::read_to_string(folder.join(INSTRUCTIONS_FILE)).ok()
                        })
                        .map_or("{}".into(), |instructions| {
                            json!({ "injectSteps": [{ "ephemeralMessage": instructions }] })
                                .to_string()
                        }),
                ),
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

// Antigravity reports that a sign-in is required before it knows whether the person is signed in.
// That report counts once the screen shows more than the check.
impl Reading for Driver {
    fn on_report(&self, report: &Report, frame: &Frame) -> Option<CliState> {
        match report {
            Report::Working(_) if self.before_typing(frame) == Ready::NotYet => {
                Some(CliState::Unrecognized)
            }
            Report::Blocked {
                kind: Some(WaitKind::Auth),
                text: Some(text),
            } if text == &self.sign_in_report => Some(CliState::Unrecognized),
            _ => None,
        }
    }

    fn state(
        &self,
        frame: &Frame,
        reported: Option<&CliState>,
        _written: Option<&dyn Fn(usize) -> bool>,
    ) -> Option<CliState> {
        let past_check = last_line(frame).is_some_and(|line| !self.signing_in.is_match(line));
        match reported? {
            // An older run can have saved the check without its original sign-in report.
            // The end of the spinner alone does not mean anyone needs to sign in.
            CliState::Unrecognized if past_check && shows(frame, &self.login_methods) => {
                Some(self.sign_in())
            }
            state if *state == self.sign_in() && !past_check => Some(CliState::Unrecognized),
            _ => None,
        }
    }

    // MSG-28. The check has no input box.
    fn before_typing(&self, frame: &Frame) -> Ready {
        Ready::unless(shows_last(frame, &self.signing_in))
    }
}

impl Driver {
    fn sign_in(&self) -> CliState {
        CliState::Blocked {
            kind: Some(WaitKind::Auth),
            text: Some(self.sign_in_report.clone()),
        }
    }
}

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
    panel: Panel,
    signing_in: Pattern,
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

/// The log line for a start whose first turn may go without the tools.
fn without_tools(reason: String) -> String {
    format!("{reason}. Its first turn may run without Facade's tools")
}

impl ToolStart {
    fn new(driver: &Driver, deadline: Instant) -> ToolStart {
        ToolStart {
            panel: driver.panel.clone(),
            signing_in: driver.signing_in.clone(),
            phase: ToolPhase::Input,
            deadline,
            issued: false,
            before: None,
            echo_at: None,
        }
    }

    fn wait(&mut self, phase: ToolPhase, deadline: Instant) {
        self.phase = phase;
        self.deadline = deadline;
        self.issued = false;
    }

    fn wake(&self, view: &KeyView<'_>) -> Option<Instant> {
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
        view: &KeyView<'_>,
        press: &mut dyn FnMut(KeyPress) -> Result<(), String>,
    ) -> Option<Result<String, String>> {
        let input = if !view.complete || shows_last(view.frame, &self.signing_in) {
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
            InputState::Usable => match press(KeyPress::Text {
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
        Some(Err(failure))
    }

    fn text(
        &mut self,
        now: Instant,
        view: &KeyView<'_>,
        press: &mut dyn FnMut(KeyPress) -> Result<(), String>,
    ) -> Option<Result<String, String>> {
        if view.typing
            || !view.complete
            || view.input != InputState::Usable
            || !self.echoed(view.frame)
        {
            self.echo_at = None;
            return None;
        }
        if now < *self.echo_at.get_or_insert(now) + view.quiet {
            return None;
        }
        if let Err(why) = press(KeyPress::Key {
            key: "Enter".into(),
            deadline: self.deadline,
            target: KeyTarget::Input,
        }) {
            return Some(Err(why));
        }
        self.wait(ToolPhase::Panel, self.deadline);
        None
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

    fn remains(&self, view: &KeyView<'_>) -> bool {
        self.before.is_some()
            && (!view.complete
                || view.input == InputState::Interaction
                || shows(view.frame, &self.panel.opened)
                || command_row(view.frame, false).contains(&self.panel.text))
    }

    fn ready_panel(&self, frame: &Frame) -> bool {
        shows(frame, &self.panel.opened) && shows(frame, &self.panel.ready)
    }

    fn awaiting_submit(&self) -> bool {
        matches!(self.phase, ToolPhase::Text)
            || (matches!(self.phase, ToolPhase::Panel) && !self.issued)
    }

    fn unsubmitted_command(&self, mut reason: String) -> String {
        if self.before.is_some() {
            reason.push_str(&format!(
                ", and some or all of {} may remain in its input",
                self.panel.text
            ));
        }
        reason
    }

    fn panel(
        &mut self,
        view: &KeyView<'_>,
        press: &mut dyn FnMut(KeyPress) -> Result<(), String>,
    ) -> Option<Result<String, String>> {
        if view.typing || !view.complete || !self.ready_panel(view.frame) {
            return None;
        }
        Some(Ok(
            match press(KeyPress::Key {
                key: self.panel.close.clone(),
                deadline: self.deadline,
                target: KeyTarget::Dialog,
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

/// The last line of the screen that is not blank.
fn last_line(frame: &Frame) -> Option<&str> {
    let mut lines = frame.lines().iter().rev().map(|line| line.trim_end());
    lines.find(|line| !line.is_empty())
}

fn shows_last(frame: &Frame, pattern: &Pattern) -> bool {
    last_line(frame).is_some_and(|line| pattern.is_match(line))
}

impl StartKeys for ToolStart {
    fn step(
        &mut self,
        now: Instant,
        view: &KeyView<'_>,
        press: &mut dyn FnMut(KeyPress) -> Result<(), String>,
    ) -> KeyStep {
        let expired = now >= self.deadline;
        let outcome = match self.phase {
            ToolPhase::Input => self.input(now, view, press),
            _ if expired && self.awaiting_submit() => Some(Err(self.unsubmitted_command(format!(
                "the startup deadline passed before {} was submitted",
                self.panel.text
            )))),
            ToolPhase::Text => self.text(now, view, press),
            ToolPhase::Panel if expired => Some(Err(
                "its panel did not show its tools ready by the startup deadline".into(),
            )),
            ToolPhase::Panel => self.panel(view, press),
            ToolPhase::Drain if !self.issued && expired => Some(Err(
                "its startup deadline passed before it could close the panel".into(),
            )),
            ToolPhase::Drain if self.issued && !view.typing => Some(Err(
                "its tool panel close key failed to reach the terminal".into(),
            )),
            ToolPhase::Drain | ToolPhase::Pause | ToolPhase::Done => None,
        };
        let outcome = outcome.map(|outcome| {
            outcome
                .map(|done| format!("before its first turn {done}"))
                .map_err(without_tools)
        });
        if matches!(outcome, Some(Err(_))) || (matches!(self.phase, ToolPhase::Pause) && expired) {
            self.phase = ToolPhase::Done;
        }
        let done = matches!(self.phase, ToolPhase::Done);
        KeyStep {
            wake: if done { None } else { self.wake(view) },
            outcome,
            keep: !done || self.remains(view),
        }
    }

    fn status(&self) -> KeyStatus {
        match self.phase {
            ToolPhase::Input => KeyStatus::Watching,
            ToolPhase::Drain if self.issued => KeyStatus::Finishing,
            ToolPhase::Pause => KeyStatus::Finishing,
            ToolPhase::Done => KeyStatus::Done,
            _ => KeyStatus::Active,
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
        if self.awaiting_submit() {
            reason = self.unsubmitted_command(reason);
        }
        self.phase = ToolPhase::Done;
        Some(without_tools(reason))
    }

    fn issued(&mut self, frame: &Frame) {
        self.issued = true;
        if matches!(self.phase, ToolPhase::Text) {
            self.before = Some(command_row(frame, false));
        }
    }

    fn written(&mut self, ready_at: Instant) {
        if self.issued && matches!(self.phase, ToolPhase::Drain) {
            self.wait(ToolPhase::Pause, ready_at);
        }
    }
}

#[cfg(test)]
mod tests {
    use facade_base::model::agent::WaitKind;
    use facade_kernel::interface::reading::{
        CliState, Frame, Ready, Report, before_typing, on_report, state,
    };

    use super::typed_over;
    use crate::test_support::{built_in, labeled, recorded::view_of};

    /// MSG-28, MSG-48. Antigravity reports that a sign-in is required while it checks the saved
    /// one. The report counts only once the screen shows something else, such as the sign-in
    /// methods.
    #[test]
    fn msg_28_a_sign_in_report_counts_only_after_the_check() {
        let cli = built_in("agy");
        let blocked = |text: &str| Report::Blocked {
            kind: Some(WaitKind::Auth),
            text: Some(text.into()),
        };
        let report = blocked("Sign in required");
        let held = on_report(cli, &report, &Frame::default()).unwrap();
        let reported = CliState::from(report);
        for (file, label, checks) in [
            (
                "agy-platforms",
                "agy-1.5.22-linux-nocolor-120/starting",
                true,
            ),
            (
                "agy-platforms",
                "agy-1.5.22-linux-colors-120/starting",
                true,
            ),
            ("agy-platforms", "agy-1.5.23-windows-palette/sign-in", false),
            ("agy-platforms", "agy-1.5.23-windows-nocolor/sign-in", false),
            ("agy", "agy-1.5.6/sign-in", false),
        ] {
            let frame: Frame = view_of(&labeled("agy", "input", file, label)).into();
            assert_eq!(
                before_typing(cli, &frame) == Ready::NotYet,
                checks,
                "{label}"
            );
            let shown = (!checks).then(|| reported.clone());
            assert_eq!(state(cli, &frame, Some(&held), None), shown, "{label}");
        }
        assert_eq!(state(cli, &Frame::default(), Some(&held), None), None);
        for other in [
            blocked("another sign-in"),
            Report::Blocked {
                kind: Some(WaitKind::Permission),
                text: None,
            },
            Report::Idle(None),
        ] {
            assert_eq!(on_report(cli, &other, &Frame::default()), None);
        }
    }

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
