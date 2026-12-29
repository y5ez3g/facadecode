//! Claude Code.

mod launch;
mod session;

use facade_base::model::agent::{ManagedAgentState, WaitKind};
use facade_base::model::error::ErrorBody;
use facade_base::system::env_var;
use facade_kernel::interface::Program;
use facade_kernel::interface::hooks::{Hook, HookOutcome, session_start};
use facade_kernel::interface::reading::{CliState, Frame, Page, Pattern, Reading};
use facade_kernel::interface::tools::{NativeRelay, RelayOwner, Tools};
use serde::Deserialize;

/// The marks before Claude Code's window title: two that take turns while it works, and one at rest.
const WORKING_GLYPHS: [&str; 2] = ["◐", "◑"];
const RESTING_GLYPH: &str = "✳";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {
    /// The words of a `working` report sent while only background work runs.
    report_background: Pattern,
    /// The end of the line that says that the person is not signed in.
    signed_out: Pattern,
    /// The lines over and under the message input.
    input_edge: Pattern,
    /// The transcript record that holds the title the person gave a session. If the driver finds no
    /// title in the transcript text it reads, it looks for one in a JSON file in the session
    /// folder. The file takes its name from the record's `type`.
    custom_title: Record,
}

/// A kind of record in a session's transcript.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    /// The record's `type`.
    kind: String,
    /// The field that holds the record's text.
    field: String,
}

// Claude Code is started as its program is found.
impl Program for Driver {}

// A run of Claude Code writes nothing into the person's projects or configuration.
impl Tools for Driver {
    /// Ignores hooks from background jobs, identified by a nonempty `CLAUDE_JOB_DIR`, so they
    /// cannot change the run's recorded session.
    fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
        if env_var(hook.env, "CLAUDE_JOB_DIR").is_some_and(|folder| !folder.is_empty()) {
            return HookOutcome::default();
        }
        session_start(hook)
    }

    /// Treats a relay without a run credential as part of this run only if Claude Code started it
    /// directly.
    fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        Ok(match relay.helpers {
            [] => RelayOwner::Run,
            _ => RelayOwner::Other,
        })
    }
}

impl Reading for Driver {
    /// Claude Code reports `working` while work it left in the background outlives its turn, and
    /// names that work in the report's words. Such a report means that the turn has ended.
    fn state(&self, _: &Frame, reported: Option<&CliState>) -> Option<CliState> {
        let Some(CliState::Working { text: Some(words) }) = reported else {
            return None;
        };
        self.report_background
            .is_match(words)
            .then_some(CliState::Idle)
    }

    /// MSG-59. The sign-in notice ends a row under the input's frame, or the row right over the
    /// frame where the footer has no room. The conversation and the draft can quote it. Without an
    /// input it counts on any row.
    fn shown_wait(&self, frame: &Frame) -> Option<WaitKind> {
        let page = Page::of(frame);
        let edge = |from| page.climb(from, |at| !self.input_edge.is_match(page.text(at)));
        let lower = edge(page.len().checked_sub(1));
        let upper = lower.and_then(|lower| edge(lower.checked_sub(1)));
        (0..page.len())
            .filter_map(|at| page.matched(&self.signed_out, at))
            .any(|last| lower.is_none_or(|lower| last > lower) || upper == Some(last + 1))
            .then_some(WaitKind::Auth)
    }

    /// Claude Code leaves its glyph out of the title once the terminal accepts its status reports
    /// (OSC 7501), so the driver adds the one for the reported state.
    fn window_title(&self, title: &str, state: ManagedAgentState, second: usize) -> Option<String> {
        let glyph = match state {
            ManagedAgentState::Working => WORKING_GLYPHS[second % WORKING_GLYPHS.len()],
            ManagedAgentState::Starting
            | ManagedAgentState::Ended
            | ManagedAgentState::Unknown
            | ManagedAgentState::Unrecognized => return None,
            _ => RESTING_GLYPH,
        };
        let own = title.split(' ').next()?;
        let marked = own == RESTING_GLYPH || WORKING_GLYPHS.contains(&own);
        (!marked).then(|| format!("{glyph} {title}"))
    }
}

#[cfg(test)]
mod tests {
    use facade_base::model::agent::{ManagedAgentState as State, WaitKind};
    use facade_kernel::interface::input_box::{Landing, Shape, new_symbol, plain_landing};
    use facade_kernel::interface::reading::{
        CliState, Frame, read_wait, startup, state, window_title,
    };
    use facade_kernel::interface::session::SessionChange;
    use facade_screen::Screen;
    use serde_json::json;

    use crate::test_support::recorded::{self, view_of};
    use crate::test_support::{ID, built_in, on_hook, owns_only_direct_relays, reach};

    /// Checks that a relay without a run credential belongs to the run only if Claude Code started it
    /// directly (SEC-25).
    #[test]
    fn only_a_relay_that_it_started_directly_is_the_run_s() {
        owns_only_direct_relays("claude");
    }

    /// Checks that a background job's hook leaves the run's recorded session unchanged (START-17).
    #[test]
    fn a_background_job_s_hook_reports_no_session() {
        let input = json!({ "hook_event_name": "SessionStart", "session_id": ID }).to_string();
        let reported = |variables: &[(&str, &str)]| {
            on_hook("claude", "session-start", &input, variables).session
        };
        let job = reported(&[("CLAUDE_JOB_DIR", "/jobs/1")]);
        assert_eq!(job, SessionChange::Ignore);
        for run in [&[][..], &[("CLAUDE_JOB_DIR", "")]] {
            assert!(matches!(reported(run), SessionChange::Set(_)), "{run:?}");
        }
    }

    #[test]
    fn a_working_report_of_work_in_the_background_means_idle() {
        let claude = crate::catalog().get("claude").unwrap().unwrap();
        for (words, meant) in [
            (Some("2 tasks still running"), Some(CliState::Idle)),
            (Some("Still working"), None),
            (Some("2 tasks still running in parallel"), None),
            (None, None),
        ] {
            let text = words.map(String::from);
            let report = CliState::Working { text };
            assert_eq!(
                state(claude, &Frame::default(), Some(&report)),
                meant,
                "{words:?}"
            );
        }
    }

    /// Checks the title in each state. The two working glyphs take turns, and a title that already
    /// has a glyph stays as it is.
    #[test]
    fn its_window_title_gets_the_glyph_of_each_state() {
        let title = |own, state, second| window_title(built_in("claude"), own, state, second);
        for second in 0..3 {
            for state in [
                State::Idle,
                State::JustDone,
                State::WaitingForYou,
                State::Error,
            ] {
                assert_eq!(title("Fix it", state, second).as_deref(), Some("✳ Fix it"));
            }
            for state in [
                State::Starting,
                State::Ended,
                State::Unknown,
                State::Unrecognized,
            ] {
                assert_eq!(title("Fix it", state, second), None, "{state:?}");
            }
            let working = ["◐ Fix it", "◑ Fix it", "◐ Fix it"][second];
            assert_eq!(
                title("Fix it", State::Working, second).as_deref(),
                Some(working)
            );
        }
        for own in ["✳ Fix it", "◐ Fix it", "◑ Fix it"] {
            assert_eq!(title(own, State::Idle, 0), None, "{own}");
        }
    }

    // Claude Code's dialogs and questions on its screens.

    /// MSG-59. Claude Code 2.1.332 without a login ends the row under its input's frame with a notice, or
    /// the row over the frame where the footer has no room, as recorded in a trial. A quote of the
    /// notice in the conversation or the draft is no wait, and without an input the notice counts on
    /// any row.
    #[test]
    fn msg_59_its_sign_in_notice_counts_beside_the_input_and_a_quote_does_not() {
        let notice = "Not logged in · run /login";
        let rule = "─".repeat(120);
        let mode = "  ⏵⏵ auto mode on (shift+tab to cycle)";
        let right = format!("{notice:>118}");
        let quote = format!("⏺ The CLI says: {notice}");
        let second = format!("  {notice}");
        // The rows over the frame, the draft with its cursor, and the rows under the frame.
        let read = |over: &[&str], draft: &[&str], under: &str| {
            let mut screen = Screen::new(120, 30, 0);
            let draft = draft.join("\r\n");
            let (over, frame) = (over.join("\r\n"), format!("{rule}\r\n❯\u{a0}{draft}"));
            screen.feed(format!("{over}\r\n{frame}\x1b7\r\n{rule}\r\n{under}\x1b8").as_bytes());
            read_wait(built_in("claude"), &screen.view().into())
        };
        let auth = Some(WaitKind::Auth);
        let footer = format!(
            "{mode} · ← for agents{notice:>60}\r\n{:>119}",
            "○ low · /effort"
        );
        assert_eq!(read(&["", ""], &[""], &footer), auth, "under the frame");
        assert_eq!(read(&["", &right], &[""], mode), auth, "over the frame");
        assert_eq!(read(&[&quote, "", &right], &["a", "  b"], mode), auth);
        for over in [&[&quote[..], ""][..], &[notice, "", "✻ Baked for 1s", ""]] {
            assert_eq!(read(over, &[""], mode), None, "{over:?}");
        }
        for draft in [
            &[notice][..],
            &["what is this?", &second],
            &["", &second, "  b"],
        ] {
            assert_eq!(read(&["", ""], draft, mode), None, "{draft:?}");
        }
        let mut screen = Screen::new(120, 30, 0);
        screen.feed(format!("{notice}{}", "\r\nrow".repeat(20)).as_bytes());
        assert_eq!(read_wait(built_in("claude"), &screen.view().into()), auth);
    }

    /// SEC-4. Claude Code wraps its folder trust question to the terminal's width: 40 columns wide,
    /// 2.1.339 breaks `Quick safety check: Is this a project you created` after `project`. 2.1.358
    /// asks `Trust this folder?` instead. The rule finds either question, its trusting answer and that
    /// answer's selection, so a start with YOLO on can answer it. The earlier sentence's first line
    /// counts cut after any of its words from `Is` on. A line that goes on with other words, or has
    /// these words further in, is not the question, and no recorded screen shows the question without
    /// its trusting answer.
    #[test]
    fn sec_4_claude_finds_its_trust_question_wrapped_in_a_narrow_terminal() {
        let cli = built_in("claude");
        let question = startup(cli).question.as_ref().unwrap();
        let patterns = [&question.shown, &question.answer, &question.selected];
        let mut wrong = Vec::new();

        let rows = |screen: &Screen| -> Vec<String> {
            (screen.view().rows.iter())
                .map(|row| {
                    let text: String = row.iter().map(|cell| cell.text()).collect();
                    text.trim_end().to_owned()
                })
                .collect()
        };
        for (file, cols, lines) in [
            ("claude-2.1.339-trust-40.vt", 40, 20),
            ("claude-2.1.358-trust-200.vt", 200, 30),
        ] {
            let mut screen = Screen::new(cols, lines, 0);
            let recording = recorded::case("claude", &format!("input/{file}"));
            screen.feed(&std::fs::read(recording).unwrap());
            let at = (rows(&screen).iter())
                .position(|row| row.ends_with("No, exit"))
                .expect("the recorded screen shows both answers");
            for (name, redraw, selected) in [
                ("as recorded", String::new(), false),
                (
                    "with the trusting answer selected",
                    format!(
                        "\x1b[{};1H\x1b[2K   No, exit\x1b[{};1H\x1b[2K \u{276f} Yes, I trust this folder",
                        at + 1,
                        at + 2
                    ),
                    true,
                ),
            ] {
                screen.feed(redraw.as_bytes());
                let found =
                    patterns.map(|pattern| rows(&screen).iter().any(|row| pattern.is_match(row)));
                let reading = read_wait(cli, &screen.view().into());
                if found != [true, true, selected] || reading.is_none() {
                    wrong.push(format!(
                        "{file} {name}: {reading:?}; question, trusting answer, its selection found: {found:?}",
                    ));
                }
            }
        }

        let sentence = "Quick safety check: Is this a project you created or one you trust?";
        for (end, _) in sentence.match_indices(' ').chain([(sentence.len(), "")]) {
            let line = &sentence[..end];
            if line.len() >= "Quick safety check: Is".len()
                && !question.shown.is_match(&format!(" {line}"))
            {
                wrong.push(format!("{line:?} is not taken for the question"));
            }
        }
        for line in [
            " Quick safety check:",
            " Quick safety check: Is this a sandbox",
            " Quick safety check: Is this a project from last week",
            " Quick safety check: Is the build green?",
            " Note: Quick safety check: Is this a project you created",
            " Note: Quick safety check: Is this a project",
            " Trust this folder? It holds the build.",
            " Note: Trust this folder?",
        ] {
            if question.shown.is_match(line) {
                wrong.push(format!("{line:?} is taken for the question"));
            }
        }
        for screen in recorded::screens("claude", "input", "claude")
            .into_iter()
            .chain(recorded::screens("claude", "input", "claude-platforms"))
        {
            let found = [&question.shown, &question.answer].map(|pattern| {
                view_of(&screen).rows.iter().any(|row| {
                    let text: String = row.iter().map(|cell| cell.text()).collect();
                    pattern.is_match(text.trim_end())
                })
            });
            if found[0] != found[1] {
                wrong.push(format!(
                    "{}: question, trusting answer found: {found:?}",
                    screen["label"]
                ));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} wrong:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    #[test]
    fn msg_59_how_far_from_the_bottom_its_controls_count() {
        let row = "Enter to confirm · Esc to cancel";
        assert_eq!(reach("claude", row), 6);
    }

    /// MSG-34. Claude Code 2.1.332 queues a message sent while it works, and shows `Press up to edit
    /// queued messages` in the box the message left. The message went, and nothing waits for the person.
    #[test]
    fn msg_34_a_queued_message_has_left_the_box() {
        let text = "📨 Message m2 from s02 (a3@devbox-1)\nstorm-00004-a3: reply with the single word ok \
                    and nothing else. Use no tools.";
        let recording = recorded::case("claude", "input/claude-queued-2.1.332.json");
        let (entries, frames): (Vec<_>, Vec<Frame>) = recorded::replay(&recording)
            .into_iter()
            .map(|(entry, view)| (entry, Frame::from(view)))
            .unzip();
        let [empty, unsent, queued] = &frames[..] else {
            panic!("{} screens", frames.len());
        };
        // The message's symbol goes in alone, and the box is learned from it.
        let mut screen = Screen::new(120, 30, 0);
        screen.feed(entries[0]["output"].as_str().unwrap().as_bytes());
        screen.feed("📨".as_bytes());
        let first = Frame::from(screen.view());
        let spot = new_symbol(empty, &first, "📨").unwrap();
        assert_eq!(plain_landing(empty, &first, spot, false), Landing::Empty);
        let shape = Shape::learn(&first, spot.0, spot.1);
        assert!(!shape.cleared(unsent, text, None));
        assert!(shape.cleared(queued, text, None));
        let hint = queued
            .lines()
            .iter()
            .any(|line| line.contains("Press up to edit queued messages"));
        assert!(hint);
        for frame in &frames {
            assert_eq!(read_wait(built_in("claude"), frame), None);
        }
    }
}
