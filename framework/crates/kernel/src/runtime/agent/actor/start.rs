//! Plans input during startup and checks when the run is ready for the start prompt.

use facade_base::model::agent::ToolsState;
use facade_base::model::message::Sender;
use facade_base::model::terminal::InputState;
use facade_base::task::blocking_in_place;
use facade_kernel::interface::reading;
use tokio::time::Instant;

use super::delivery::settle_answers;
use super::{Actor, log};
use crate::runtime::agent::readiness::{Press, StartView};
use crate::runtime::agent::typist::Typing;

const ERASE_SAVED_LINES: &[u8] = b"\x1b[3J";

impl Actor {
    /// Releases the first prompt after tools settle or while a live initializer awaits discovery.
    pub(super) fn start_prompt_ready(&self) -> bool {
        if self.links.shared.record.lock().unwrap().status.tools_state != ToolsState::Connecting {
            return true;
        }
        let connections = *self.links.tools_connections.borrow();
        connections.run == self.run && connections.accepting && connections.initialized > 0
    }

    /// MSG-28. The CLI is starting, shows that it still prepares its start, or its start still holds
    /// the input: no message goes in yet.
    /// MSG-43. A recovered run whose state is not known yet is not starting.
    pub(super) fn starting(&self) -> bool {
        self.readiness.holds_delivery()
            || self.start_prompt_bytes.is_some()
            || (!self.recovered && self.state.cli_starting(Instant::now()))
            || (self.cli).is_some_and(|cli| reading::still_starting(cli, &self.screen().frame()))
    }

    /// Whether the screen shows a complete frame drawn by the CLI, outside an update, with no
    /// bracketed paste suspended, and no native question just withdrawn (MSG-30, MSG-33).
    pub(super) fn terminal_ready(&mut self) -> bool {
        let screen = self
            .screen
            .as_ref()
            .expect("the screen exists while the actor runs")
            .screen();
        let complete = self.undrawn.is_none()
            && screen.output_frame_complete()
            && !screen.awaiting_sync_end()
            && !screen.paste_suspended();
        let accepts = self.input_gate.accepts_input(Instant::now());
        settle_answers(&self.input_gate, &mut self.terminal);
        accepts && complete
    }

    /// Whether the run's start holds keys and calls now. The input is read only while it might.
    pub(super) fn start_holds_input(&self) -> bool {
        self.readiness.readies_tools()
            && self
                .readiness
                .holds_input(if self.state.native_wait().is_some() {
                    InputState::Interaction
                } else {
                    self.read_screen_input().info.state
                })
    }

    /// One step of the run's start; the keys it asks for go to the typist.
    pub(super) fn step_start(&mut self) {
        let now = Instant::now();
        if self.startup_at.is_some_and(|sample| now >= sample) {
            // Expiry of an old bound cannot stop the tools step before startup progress is read.
            self.publish_state();
        }
        let revoked = self
            .pending_tool_write
            .take_if(|write| now >= write.deadline)
            .is_some();
        self.typist
            .withdraw_tool_writes(revoked, |deadline| now >= deadline);
        let reading = self.read_screen_input();
        let native_wait = self.state.native_wait().is_some();
        let screen = self
            .screen
            .as_ref()
            .expect("the screen exists while the actor runs");
        let (screen, frame) = (screen.screen(), screen.frame());
        let asking = native_wait
            || (screen.output_frame_complete()
                && reading.info.state == InputState::Interaction
                && !self.readiness.in_tool_panel(&frame));
        if asking && self.readiness.interrupt_tools_for_question() {
            let revoked = self.pending_tool_write.take().is_some();
            self.typist.withdraw_tool_writes(revoked, |_| true);
            self.state.tools_not_started();
            self.state_changed = true;
        }
        let input = if native_wait {
            InputState::Interaction
        } else if self.readiness.waiting_for_input()
            && reading.info.state != InputState::Interaction
            && (self.person_first(now) || self.input_gate.blocks_delivery())
        {
            InputState::Unknown
        } else {
            reading.info.state
        };
        let view = StartView {
            screen,
            frame: &frame,
            input,
            works: self.state.works(),
            start_bound: if native_wait {
                None
            } else {
                self.state.start_bound()
            },
            drawn_at: self.drawn_at,
            typing: self.typist.types_calls(),
        };
        let typist = &mut self.typist;
        let mut press = |press: Press| {
            let (typing, deadline) = match press {
                Press::ToolCommand { text, deadline } => {
                    let typing = Typing::text(text, false, Sender::person());
                    (typing, Some(deadline))
                }
                Press::ToolKey { key, deadline } => (Typing::keys(&[key]), Some(deadline)),
                Press::Keys(keys) => (Typing::keys(&keys), None),
            };
            let mut typing = typing.map_err(|error| error.message)?;
            if let Some(deadline) = deadline {
                typing.start_tools_by(deadline);
            }
            typist.push(typing);
            Ok(())
        };
        let step = self.readiness.step(now, &view, &mut press);
        self.ready_at = step.wake;
        if step.answered {
            self.drop_start_rows();
        }
        if step.trust_confirmed
            && let Some(path) = &self.trust_note
            && let Err(error) =
                blocking_in_place(|| crate::runtime::runs::note_automatic_trust(path))
        {
            log(
                "warn",
                &format!(
                    "#{}: could not record the automatic trust answer: {error}",
                    self.id
                ),
            );
        }
        if step.tools_not_started {
            self.state.tools_not_started();
            self.state_changed = true;
        }
    }

    pub(super) fn yield_start_input_to_person(&mut self) {
        if self.readiness.waiting_for_input() {
            let input = if self.state.native_wait().is_some() {
                InputState::Interaction
            } else {
                self.read_screen_input().info.state
            };
            if self.readiness.yield_to_input(input) {
                self.state.tools_not_started();
                self.state_changed = true;
            }
        }
    }

    /// The person or Facade Framework answers a question of the CLI's own before a new session's
    /// conversation begins: the rows the question pushed off the top of the screen go, as the CLI
    /// cannot erase them when it redraws. More than a screenful can be a conversation that the CLI
    /// goes on with.
    pub(super) fn drop_start_rows(&mut self) {
        let screen = self.screen().screen();
        if self.start_rows
            && self.state.said_line().is_none()
            && (1..=usize::from(screen.rows())).contains(&screen.scrollback_rows())
        {
            self.feed_own(ERASE_SAVED_LINES);
        }
    }
}

#[cfg(test)]
mod tests {
    //! Tests tool setup, trust questions, the start prompt and the error if the CLI never gets
    //! ready.

    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use facade_base::model::agent::{ManagedAgentState, StateReason, ToolsReason, WaitKind};
    use facade_base::model::terminal::TerminalColors;
    use facade_base::process::{ProcessExit, ProcessState};
    use facade_base::terminal::{TestCli, test_terminal};
    use facade_screen::Screen;
    use tokio::sync::{mpsc, oneshot};

    use super::*;
    #[cfg(windows)]
    use crate::runtime::agent::InputRejection;
    use crate::runtime::agent::actor::tests::{
        Harness, IDLE_REPORT, actor_with_cli, answered, claude, expect_cli_input, hold_clock, home,
        next_input_or_output, plain_claude_frame, published, raw_terminal, read_output,
        read_queued_input, record, reports, synchronized, test_actor, test_actor_sized,
        write_input,
    };
    use crate::runtime::agent::readiness::Readiness;
    use crate::runtime::agent::screen::ScreenLog;
    use crate::runtime::agent::startup_diagnostic::StartupDiagnostic;
    use crate::runtime::agent::state::{Kept, StateTracker, Viewing};
    use crate::runtime::agent::terminal::{TerminalEvent, TerminalWait};
    use crate::runtime::agent::typist::{MessageTyping, Typist};
    use crate::runtime::agent::{
        ActorStart, AgentCommand, ESCAPE_DELAY, FIRST_RUN, Input, MAX_QUEUED_COMMANDS,
        SCROLLBACK_ROWS, START_TIMEOUT, ScreenStart, StateStart, Submission, ToolsConnection,
        ToolsConnections, ToolsStage, screen as screen_log, spawn,
    };
    use crate::runtime::events::{Reporter, RunId};
    use crate::runtime::ledger::Ledger;
    use crate::runtime::runs::ToolsGiven;
    use crate::runtime::test_support::ledger::{Messages, message, messages, number, post_new};

    #[tokio::test(start_paused = true)]
    async fn start_42_a_live_initializer_releases_the_prompt_without_a_screen_state() {
        let home = facade_base::test_support::TestFolder::new("prompt-initializer");
        let (messages, _) = messages();
        let (mut actor, _cli) = test_actor(&home, &messages).await;
        actor
            .state
            .restarted(Instant::now(), crate::runtime::runs::ToolsGiven::Injected);
        actor.record_state();
        assert!(!actor.start_prompt_ready());
        let mut connection = ToolsConnections::new(actor.run, true);
        connection.initialized = 1;
        actor.links.tools.send_replace(connection);
        assert!(actor.start_prompt_ready());
        connection.accepting = false;
        actor.links.tools.send_replace(connection);
        assert!(!actor.start_prompt_ready());
        connection.accepting = true;
        connection.run += 1;
        actor.links.tools.send_replace(connection);
        assert!(!actor.start_prompt_ready());
    }

    #[tokio::test(start_paused = true)]
    async fn startup_error_publishes_before_its_slow_diagnosis() {
        let home = facade_base::test_support::TestFolder::new("actor-slow-startup-diagnosis");
        let (messages, _) = messages();
        let (mut actor, _cli) = test_actor(&home, &messages).await;
        let started = Instant::now();
        actor
            .state
            .restarted(started, crate::runtime::runs::ToolsGiven::Injected);
        let (release, diagnostic) = oneshot::channel::<String>();
        actor.startup_diagnostic =
            StartupDiagnostic::Checking(tokio::spawn(async move { diagnostic.await.ok() }));
        actor.record_state();
        assert!(!actor.start_prompt_ready());
        assert_eq!(
            actor.state_at,
            Some(started + crate::runtime::agent::START_TIMEOUT)
        );
        let mut events = reports(&mut actor);

        tokio::time::advance(crate::runtime::agent::START_TIMEOUT).await;
        actor.publish_state();
        let status =
            published(&actor, &mut events).expect("the startup error is reported at the deadline");
        assert_eq!(status.state, ManagedAgentState::Error);
        assert_eq!(status.tools_reason, Some(ToolsReason::NotConnected));
        let detail = status.state_detail.unwrap();
        assert_eq!(
            (detail.reason, detail.text),
            (Some(StateReason::NotReady), None),
            "a CLI that has not finished starting is not ready (START-44)"
        );
        assert!(actor.start_prompt_ready());

        let hint = "The account reached its inotify instance limit";
        release.send(hint.to_owned()).unwrap();
        actor.startup_diagnostic.finish().await;
        actor.publish_state();
        let status = published(&actor, &mut events)
            .expect("the completed diagnosis updates the startup error");
        assert_eq!(status.state, ManagedAgentState::Error);
        assert_eq!(
            status.state_detail.unwrap().text,
            Some(format!(
                "its CLI's activity could not be determined within 30 seconds of startup. {hint}"
            ))
        );
    }

    async fn starting_grok(folder: &Path, messages: &Messages) -> (Actor, TestCli) {
        let (mut actor, cli) = test_actor_sized(folder, messages, "grok", 120, 40).await;
        actor
            .state
            .restarted(Instant::now(), crate::runtime::runs::ToolsGiven::Injected);
        actor.untouched_input = true;
        actor.before_input_box = true;
        actor.state_changed = true;
        (actor, cli)
    }

    fn grok_startup_frame(status: &str) -> String {
        synchronized(&format!(
            "\x1b[33;1H\x1b[2K{status}\x1b[35;1H  ╭{}╮\x1b[36;1H  │ ❯ \
             \x1b[36;118H│\x1b[37;1H  ╰{} Grok 4.7 ─╯\x1b[36;7H",
            "─".repeat(114),
            "─".repeat(103),
        ))
    }

    #[tokio::test]
    async fn startup_reads_the_usable_screen_when_verified_tools_arrive() {
        let home = facade_base::test_support::TestFolder::new("grok-ready-screen");
        let (messages, _) = messages();
        let (mut actor, mut cli) = starting_grok(&home, &messages).await;
        let frame = grok_startup_frame("");
        read_output(&mut actor, &mut cli, frame.as_bytes()).await;
        actor.end_turn().await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        assert_eq!(
            actor.links.shared.record.lock().unwrap().status.state,
            ManagedAgentState::Starting,
        );
        assert!(actor.screen_status_at.is_some());

        actor.links.tools.send_modify(|connections| {
            connections.verified = true;
            connections.listed = 1;
        });
        // START-42, START-46: the tools watch wakes the actor before the screen timer.
        actor.links.tools_connections.changed().await.unwrap();
        actor.state_changed = true;
        actor.end_turn().await;
        assert_eq!(
            actor.links.shared.record.lock().unwrap().status.state,
            ManagedAgentState::Idle,
        );
        assert!(actor.screen_status_at.is_none());
    }

    /// MSG-48. The actor keeps the previous state during a synchronized update and reads the screen
    /// again when the update ends.
    #[tokio::test]
    async fn msg_48_an_update_being_drawn_leaves_the_state_as_it_was() {
        let home = facade_base::test_support::TestFolder::new("actor-state-in-an-update");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &messages, "grok", 120, 40).await;
        let read = |actor: &mut Actor| {
            actor.read_screen_status();
            actor.state.read(Instant::now(), Viewing::Unwatched).state
        };
        read_output(&mut actor, &mut cli, grok_startup_frame("").as_bytes()).await;
        assert_eq!(read(&mut actor), ManagedAgentState::Idle);
        assert!(actor.screen_status_at.is_none());

        read_output(&mut actor, &mut cli, b"\x1b[?2026h\x1b[2J").await;
        assert_eq!(read(&mut actor), ManagedAgentState::Idle);
        assert!(actor.screen_status_at.is_some());

        read_output(&mut actor, &mut cli, b"\x1b[?2026l").await;
        assert_eq!(read(&mut actor), ManagedAgentState::Unknown);
        assert!(actor.screen_status_at.is_none());
    }

    async fn actor_with_listed_tools(folder: &Path) -> (Actor, TestCli, ToolsConnection) {
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(folder, &messages).await;
        actor
            .state
            .restarted(Instant::now(), crate::runtime::runs::ToolsGiven::Injected);
        read_output(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        actor
            .links
            .tools
            .send_modify(|tools| tools.connect(ToolsStage::Listed));
        let relay = ToolsConnection {
            tools: actor.links.tools.clone(),
            run: actor.run,
            stage: ToolsStage::Listed,
        };
        actor.publish_state();
        assert_eq!(
            actor.links.shared.record.lock().unwrap().status.tools_state,
            ToolsState::Available
        );
        (actor, cli, relay)
    }

    /// START-46: The relay can close before the keeper reports the exit from a stop.
    #[tokio::test]
    async fn start_46_a_stopping_run_keeps_its_tools_until_ended() {
        use facade_base::model::agent::HowEnded;

        let home = facade_base::test_support::TestFolder::new("stopping-run-tools");
        let (mut actor, _cli, relay) = actor_with_listed_tools(&home).await;
        let before = actor.links.shared.record.lock().unwrap().status.state;
        assert_ne!(before, ManagedAgentState::Error);
        let mut events = reports(&mut actor);
        let (reply, released) = oneshot::channel();
        assert!(
            actor
                .take_command(AgentCommand::LetGoBeforeStop { reply })
                .await
        );
        released.await.unwrap();

        drop(relay);
        actor.publish_state();
        {
            let record = actor.links.shared.record.lock().unwrap();
            assert_eq!(record.status.state, before);
            assert_eq!(record.status.tools_state, ToolsState::Available);
            assert_eq!(record.status.tools_reason, None);
        }
        assert!(published(&actor, &mut events).is_none());

        assert!(
            actor
                .take_command(AgentCommand::ProcessExited {
                    run: actor.run,
                    exit: ProcessExit {
                        code: Some(0),
                        signal: None,
                        reason: None,
                        at: "2026-11-10T00:00:00.000Z".into(),
                    },
                    stopped: true,
                    stopped_by: None,
                })
                .await
        );
        let status = published(&actor, &mut events).expect("the stopped run is reported");
        assert_eq!(status.state, ManagedAgentState::Ended);
        assert_eq!(
            status.state_detail.and_then(|detail| detail.how),
            Some(HowEnded::Stopped)
        );
        assert_eq!(status.tools_reason, Some(ToolsReason::Ended));
    }

    /// START-46: Losing a verified relay while the CLI runs keeps the agent as it was for two
    /// seconds, long enough for a CLI that exits by itself to end, then reports Error.
    #[tokio::test(start_paused = true)]
    async fn start_46_a_disconnect_without_a_stop_reports_error_after_two_seconds() {
        // The clock moves only when the test advances it.
        let (keep_clock, blocked) = hold_clock();
        let home = facade_base::test_support::TestFolder::new("live-run-tools-lost");
        let (mut actor, _cli, relay) = actor_with_listed_tools(&home).await;
        let before = actor.links.shared.record.lock().unwrap().status.state;
        let mut events = reports(&mut actor);
        let closed = Instant::now();
        drop(relay);
        actor.publish_state();
        {
            let record = actor.links.shared.record.lock().unwrap();
            assert_eq!(
                (record.status.state, record.status.tools_state),
                (before, ToolsState::Available)
            );
        }
        assert_eq!(
            actor.state_at,
            Some(closed + crate::runtime::agent::STATE_HOLD)
        );
        assert!(published(&actor, &mut events).is_none());

        tokio::time::advance(crate::runtime::agent::STATE_HOLD).await;
        actor.publish_state();
        let status = published(&actor, &mut events).expect("the error is reported");
        assert_eq!(status.state, ManagedAgentState::Error);
        assert_eq!(status.tools_state, ToolsState::Unavailable);
        assert_eq!(status.tools_reason, Some(ToolsReason::Disconnected));
        drop(keep_clock);
        blocked.await.unwrap();
    }

    #[tokio::test]
    async fn startup_leaves_the_screen_timer_armed_until_grok_input_is_usable() {
        let home = facade_base::test_support::TestFolder::new("grok-preparing-screen");
        let (messages, _) = messages();
        let (mut actor, mut cli) = starting_grok(&home, &messages).await;
        actor.links.tools.send_modify(|connections| {
            connections.verified = true;
            connections.listed = 1;
        });
        let frame = grok_startup_frame("   ⠋ Starting session… 0.1s");
        read_output(&mut actor, &mut cli, frame.as_bytes()).await;
        actor.end_turn().await;
        // START-44: a visible composer with the startup indicator is still preparing.
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        assert_eq!(
            actor.links.shared.record.lock().unwrap().status.state,
            ManagedAgentState::Starting,
        );
        assert!(actor.screen_status_at.is_some());

        let frame = grok_startup_frame("");
        read_output(&mut actor, &mut cli, frame.as_bytes()).await;
        actor.end_turn().await;
        assert_eq!(
            actor.links.shared.record.lock().unwrap().status.state,
            ManagedAgentState::Idle,
        );
        assert!(actor.screen_status_at.is_none());
    }

    #[tokio::test]
    async fn start_13_focus_reports_do_not_cancel_authorized_trust() {
        let recording: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../drivers/tests/cases/copilot/dialogs/copilot-1.0.125-trust-129x16.json"
        ))
        .unwrap();
        let full = recording["output"].as_str().unwrap().as_bytes();
        let mut results = vec![];
        for report in [b"".as_slice(), b"\x1b[I", b"x"] {
            let home = facade_base::test_support::TestFolder::new("scope-trust");
            let (msgs, _) = messages();
            let (mut actor, mut cli) = test_actor_sized(&home, &msgs, "copilot", 129, 16).await;
            actor.ready_at = actor.readiness.begin(
                Instant::now(),
                crate::runtime::runs::ToolsGiven::Injected,
                true,
            );
            let event = actor.terminal.replay_read(full);
            actor.take_terminal(event);
            read_queued_input(&mut actor, &mut cli).await;
            assert_eq!(
                actor.read_screen_input().info.state,
                InputState::Interaction
            );
            if !report.is_empty() {
                actor
                    .take_input(Input::Raw(report.to_vec()), actor.run)
                    .unwrap();
                let got = read_queued_input(&mut actor, &mut cli).await;
                assert_eq!(got, report);
            }
            tokio::time::pause();
            tokio::time::advance(Duration::from_millis(1050)).await;
            tokio::time::resume();
            actor.step_start();
            actor.type_next();
            let out = read_queued_input(&mut actor, &mut cli).await;
            results.push(out);
        }
        assert_eq!(results, vec![vec![13u8], vec![13u8], vec![]]);
    }

    #[tokio::test]
    async fn start_13_terminal_setup_and_half_frames_have_unknown_input() {
        let home = facade_base::test_support::TestFolder::new("startup-setup");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        actor.undrawn = Some("the CLI has not produced any output");
        for partial in [b"\x1b[>4;2m".as_slice(), b"\x1b[?2026hstill drawing"] {
            read_output(&mut actor, &mut cli, partial).await;
            assert_eq!(actor.read_screen_input().info.state, InputState::Unknown);
        }
        read_output(&mut actor, &mut cli, b"\x1b[?2026l").await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        read_output(&mut actor, &mut cli, b"\x1b[?2026h").await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Unknown);
    }

    async fn actor_readying_tools(folder: &Path, deliveries: Arc<dyn Ledger>) -> (Actor, TestCli) {
        let (mut actor, mut cli) = actor_with_cli(folder, deliveries.clone()).await;
        let program = crate::runtime::catalog::cli_if_valid(Some("agy"));
        actor.cli = program;
        actor.typist = Typist::new(program, None, deliveries);
        actor.readiness = Readiness::new(program, &actor.id);
        actor.readiness.begin(
            actor.state.started(),
            crate::runtime::runs::ToolsGiven::Injected,
            false,
        );
        read_output(&mut actor, &mut cli, agy_composer("", 0).as_bytes()).await;
        (actor, cli)
    }

    fn agy_composer(text: &str, caret: usize) -> String {
        let border = "─".repeat(80);
        format!(
            "\x1b[2J\x1b[HAntigravity CLI 1.4.12\r\n\r\n{border}\r\n> {text}\r\n{border}\r\n? for shortcuts\x1b[4;{}H",
            3 + caret
        )
    }

    async fn write_startup_input(actor: &mut Actor, cli: &mut TestCli, expected: &[u8]) {
        let event = next_input_or_output(actor, TerminalWait::ReadAndWrite).await;
        let TerminalEvent::ToolWriteIssued { wrote, .. } = event else {
            panic!("the terminal issued the startup stroke");
        };
        actor.take_terminal(event);
        if !wrote {
            write_input(actor).await;
            actor.take_terminal(TerminalEvent::Wrote);
        }
        expect_cli_input(cli, expected);
    }

    async fn echo_startup_command(actor: &mut Actor, cli: &mut TestCli) {
        write_startup_input(actor, cli, b"/mcp").await;
        read_output(actor, cli, agy_composer("/mcp", 4).as_bytes()).await;
        assert!(
            actor.pending_tool_write.is_none(),
            "the first echo is not stable"
        );
        tokio::time::pause();
        for _ in 0..3 {
            let wake = actor
                .typist_at
                .into_iter()
                .chain(actor.ready_at)
                .min()
                .expect("next start check");
            tokio::time::advance(wake.saturating_duration_since(Instant::now())).await;
            actor.type_next();
            actor.step_start();
            actor.type_next();
            if actor.pending_tool_write.is_some() {
                break;
            }
        }
        tokio::time::resume();
        assert!(actor.pending_tool_write.is_some(), "Enter is pending");
    }

    #[tokio::test]
    async fn a_slow_trust_answer_readies_tools_on_the_first_composer() {
        use crate::runtime::agent::START_TIMEOUT;

        let home = facade_base::test_support::TestFolder::new("actor-slow-startup-trust");
        let (messages, _) = messages();
        let deliveries = messages.delivery_handle();
        let (mut actor, _cli) = actor_with_cli(&home, deliveries.clone()).await;
        let program = crate::runtime::catalog::cli_if_valid(Some("agy"));
        let started = Instant::now();
        actor.cli = program;
        actor.state = StateTracker::new(
            program,
            started,
            Kept::new_run(crate::runtime::runs::ToolsGiven::Injected),
            None,
            None,
        );
        actor.typist = Typist::new(program, None, deliveries);
        actor.readiness = Readiness::new(program, &actor.id);
        actor.ready_at =
            actor
                .readiness
                .begin(started, crate::runtime::runs::ToolsGiven::Injected, false);
        actor.feed_own(
            "\x1b[2J\x1b[HDo you trust the contents of this project?\r\n\r\n\
             > Yes, I trust this folder\r\n  No, exit\r\n\r\n  ↑/↓ Navigate · enter Confirm"
                .as_bytes(),
        );
        actor.read_screen_status();
        assert_eq!(actor.state.start_bound(), None);

        tokio::time::pause();
        tokio::time::advance(START_TIMEOUT * 2).await;
        actor.feed_own(agy_composer("", 0).as_bytes());
        // A complete composer can reach readiness before the status reader settles the wait.
        actor.step_start();
        assert!(actor.readiness.waiting_for_input());
        assert!(actor.pending_tool_write.is_none());

        actor.read_screen_status();
        assert_eq!(actor.ready_at, Some(Instant::now()));
        assert_eq!(
            actor.state.start_bound(),
            Some(Instant::now() + START_TIMEOUT)
        );
        actor.step_start();
        actor.type_next();
        assert!(actor.pending_tool_write.is_some());
    }

    #[tokio::test]
    async fn a_buffered_question_withdraws_pending_startup_strokes() {
        question_with_pending_startup(false).await;
    }

    #[tokio::test]
    async fn an_applied_question_withdraws_pending_startup_strokes() {
        question_with_pending_startup(true).await;
    }

    async fn question_with_pending_startup(already_read: bool) {
        for strokes_written in [1, 0, 2] {
            let home = facade_base::test_support::TestFolder::new("actor-startup-question");
            let (messages, _) = messages();
            let (mut actor, mut cli) =
                actor_readying_tools(&home, messages.delivery_handle()).await;
            if strokes_written >= 1 {
                echo_startup_command(&mut actor, &mut cli).await;
            }
            if strokes_written == 2 {
                write_startup_input(&mut actor, &mut cli, b"\r").await;
                actor.feed_own(
                    "\x1b[2J\x1b[HMCP Servers\r\n\r\n> ✓ facade_facade\r\nesc Exit".as_bytes(),
                );
                actor.step_start();
                actor.type_next();
            }
            assert!(actor.pending_tool_write.is_some());
            let report = b"\x1b]7501;state=blocked:kind=question\x07";
            if already_read {
                read_output(&mut actor, &mut cli, report).await;
            } else {
                cli.write_output(report).unwrap();
                actor.terminal.wait_for_queued_output(report.len()).await;
                assert!(actor.terminal.queued_output_bytes().unwrap() >= report.len());
            }

            if actor.pending_tool_write.is_some() {
                let event = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
                if let TerminalEvent::ToolWriteIssued { wrote, .. } = event {
                    actor.take_terminal(event);
                    if !wrote {
                        write_input(&mut actor).await;
                        actor.take_terminal(TerminalEvent::Wrote);
                    }
                    let sent: &[u8] = match strokes_written {
                        0 => b"/mcp",
                        1 => b"\r",
                        _ => b"\x1b",
                    };
                    expect_cli_input(&mut cli, sent);
                    panic!(
                        "the PTY took {sent:?} over Question, report already read={already_read}"
                    );
                }
                assert!(matches!(event, TerminalEvent::Read));
                actor.take_terminal(event);
            }
            assert_eq!(actor.state.native_wait(), Some(WaitKind::Question));
            assert!(actor.pending_tool_write.is_none());
            actor
                .take_input(Input::Raw(b"x".to_vec()), actor.run)
                .unwrap();
            assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"x");
        }
    }

    #[tokio::test]
    async fn a_buffered_title_allows_the_rechecked_startup_enter() {
        let home = facade_base::test_support::TestFolder::new("actor-startup-title");
        let (messages, _) = messages();
        let (mut actor, mut cli) = actor_readying_tools(&home, messages.delivery_handle()).await;
        echo_startup_command(&mut actor, &mut cli).await;
        let title = b"\x1b]0;new title\x07";
        cli.write_output(title).unwrap();
        actor.terminal.wait_for_queued_output(title.len()).await;
        let event = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
        assert!(matches!(event, TerminalEvent::Read));
        actor.take_terminal(event);
        write_startup_input(&mut actor, &mut cli, b"\r").await;
    }

    #[tokio::test]
    async fn unissued_startup_keys_expire_before_the_pty_can_take_them() {
        for keys_already_written in [1, 0, 2] {
            let home = facade_base::test_support::TestFolder::new("actor-startup-unissued-key");
            let (messages, _) = messages();
            let (mut actor, mut cli) =
                actor_readying_tools(&home, messages.delivery_handle()).await;
            if keys_already_written >= 1 {
                echo_startup_command(&mut actor, &mut cli).await;
            }
            if keys_already_written == 2 {
                write_startup_input(&mut actor, &mut cli, b"\r").await;
                actor.feed_own(
                    "\x1b[2J\x1b[HMCP Servers\r\n\r\n> ✓ facade_facade\r\nesc Exit".as_bytes(),
                );
                actor.step_start();
                actor.type_next();
            }
            assert!(
                actor.typist.types_calls(),
                "the next startup write is pending"
            );
            actor
                .take_input(Input::Raw(b"x".to_vec()), actor.run)
                .unwrap();

            let deadline = actor.state.start_bound().unwrap();
            tokio::time::pause();
            tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
            let expired = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
            assert!(matches!(expired, TerminalEvent::ToolWriteExpired));
            actor.take_terminal(expired);
            actor.release_held();
            tokio::time::resume();

            assert_eq!(
                read_queued_input(&mut actor, &mut cli).await,
                b"x",
                "only the person's key goes after the bound, prior startup writes={keys_already_written}"
            );
        }
    }

    #[tokio::test]
    async fn an_enter_still_waiting_for_the_paste_interval_expires_with_startup() {
        let home = facade_base::test_support::TestFolder::new("actor-startup-enter-between-keys");
        let (messages, _) = messages();
        let (mut actor, mut cli) = actor_readying_tools(&home, messages.delivery_handle()).await;
        let deadline = actor.state.start_bound().unwrap();
        let before_deadline = deadline - Duration::from_millis(20);
        tokio::time::pause();
        tokio::time::advance(before_deadline.saturating_duration_since(Instant::now())).await;
        // Keep the virtual clock from automatically advancing while the real PTY writes.
        let (keep_clock, blocked) = hold_clock();
        write_startup_input(&mut actor, &mut cli, b"/mcp").await;
        drop(keep_clock);
        blocked.await.unwrap();
        actor.feed_own(agy_composer("/mcp", 4).as_bytes());
        actor.step_start();
        actor.type_next();
        assert!(actor.readiness.holds_delivery());
        assert!(!actor.typist.types_calls(), "the echo has not settled yet");
        assert!(actor.pending_tool_write.is_none());
        actor
            .take_input(Input::Raw(b"x".to_vec()), actor.run)
            .unwrap();

        tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
        actor.step_start();
        actor.type_next();
        actor.release_held();
        tokio::time::advance(Duration::from_secs(1)).await;
        actor.type_next();
        assert!(actor.pending_tool_write.is_none(), "Enter was withdrawn");
        tokio::time::resume();

        assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"x");
    }

    #[tokio::test]
    async fn an_expired_start_leaves_the_unsent_draft_for_the_person() {
        for (draft, caret) in [("/mcp words", 10), ("/mcp", 2), ("/mcp", 4)] {
            let home = facade_base::test_support::TestFolder::new("actor-startup-unproved-erase");
            let (messages, _) = messages();
            let (mut actor, mut cli) =
                actor_readying_tools(&home, messages.delivery_handle()).await;
            write_startup_input(&mut actor, &mut cli, b"/mcp").await;
            actor
                .take_input(Input::Raw(b"x".to_vec()), actor.run)
                .unwrap();

            let deadline = actor.state.start_bound().unwrap();
            tokio::time::pause();
            tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
            actor.feed_own(agy_composer(draft, caret).as_bytes());
            actor.step_start();
            actor.type_next();
            actor.release_held();
            tokio::time::resume();

            assert_eq!(
                read_queued_input(&mut actor, &mut cli).await,
                b"x",
                "no erase is authorized at caret {caret} in {draft:?}"
            );
        }
    }

    #[tokio::test]
    async fn the_startup_panel_releases_keys_after_escape_reaches_the_pty_and_its_pause() {
        close_panel_and_release_keys(false, false).await;
    }

    #[tokio::test]
    async fn a_terminal_status_reply_does_not_complete_a_pending_startup_escape() {
        close_panel_and_release_keys(true, false).await;
    }

    #[tokio::test]
    async fn a_late_escape_receipt_does_not_restart_the_elapsed_key_gap() {
        close_panel_and_release_keys(true, true).await;
    }

    #[tokio::test]
    async fn a_redraw_cannot_replace_the_late_escape_receipt_before_readiness_observes_it() {
        use crate::runtime::agent::ESCAPE_DELAY;

        let home = facade_base::test_support::TestFolder::new("actor-close-then-probe");
        let (messages, _) = messages();
        let (mut actor, mut cli) = actor_readying_tools(&home, messages.delivery_handle()).await;
        echo_startup_command(&mut actor, &mut cli).await;
        write_startup_input(&mut actor, &mut cli, b"\r").await;
        actor.feed_own("\x1b[2J\x1b[HMCP Servers\r\n\r\n> ✓ facade_facade\r\nesc Exit".as_bytes());
        actor.step_start();
        actor.type_next();
        assert!(actor.pending_tool_write.is_some());

        let event = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
        let TerminalEvent::ToolWriteIssued { offset, wrote } = event else {
            panic!("the system took the close key");
        };
        actor.take_terminal(TerminalEvent::ToolWriteIssued {
            offset,
            wrote: false,
        });
        if !wrote {
            write_input(&mut actor).await;
        }
        let reached = actor.terminal.written_at().unwrap();
        expect_cli_input(&mut cli, b"\x1b");

        // The CLI redraws its prompt before the actor receives the close key's write event.
        let prompt = agy_composer("\x1b[31mpossible hint\x1b[0m", 0);
        read_output(&mut actor, &mut cli, prompt.as_bytes()).await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        assert!(
            actor.typist.types_calls(),
            "the close still awaits its write event"
        );
        assert!(actor.pending_delivery.is_none());

        tokio::time::pause();
        let after_gap = reached + ESCAPE_DELAY + Duration::from_millis(1);
        tokio::time::advance(after_gap.saturating_duration_since(Instant::now())).await;
        let before = actor.state.kept();
        actor.take_terminal(TerminalEvent::Wrote);
        assert!(actor.pending_delivery.is_none());
        actor.step_start();
        assert!(
            !actor.readiness.readies_tools(),
            "an elapsed Escape gap finishes startup"
        );
        assert_eq!(
            actor.state.kept(),
            before,
            "a successful Escape must not turn into a tool-readiness failure"
        );
    }

    async fn close_panel_and_release_keys(with_query: bool, delay_receipt: bool) {
        use crate::runtime::agent::ESCAPE_DELAY;

        let home = facade_base::test_support::TestFolder::new("actor-startup-panel-drain");
        let (messages, _) = messages();
        let (mut actor, mut cli) = actor_readying_tools(&home, messages.delivery_handle()).await;
        echo_startup_command(&mut actor, &mut cli).await;
        write_startup_input(&mut actor, &mut cli, b"\r").await;

        let deadline = actor.state.start_bound().unwrap();
        actor.feed_own("\x1b[2J\x1b[HMCP Servers\r\n\r\n> ✓ facade_facade\r\nesc Exit".as_bytes());
        actor.step_start();
        actor.type_next();
        assert!(actor.pending_tool_write.is_some(), "Escape is pending");
        actor
            .take_input(Input::Raw(b"x".to_vec()), actor.run)
            .unwrap();

        if with_query {
            let query = b"\x1b[5n";
            cli.write_output(query).unwrap();
            actor.terminal.wait_for_queued_output(query.len()).await;
            let read = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
            assert!(matches!(read, TerminalEvent::Read));
            actor.take_terminal(read);
            let reply = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
            assert!(matches!(reply, TerminalEvent::Wrote));
            expect_cli_input(&mut cli, b"\x1b[0n");
            actor.take_terminal(reply);
            assert!(actor.pending_tool_write.is_some());
            assert!(
                actor.typist.types_calls(),
                "the status reply cannot complete the pending Escape"
            );
        }

        // Give Escape to the PTY before the bound and delay the actor's write receipt.
        let issued = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
        let TerminalEvent::ToolWriteIssued { offset, wrote } = issued else {
            panic!("the terminal took the close key before the deadline");
        };
        actor.take_terminal(TerminalEvent::ToolWriteIssued {
            offset,
            wrote: false,
        });
        if !wrote {
            write_input(&mut actor).await;
        }
        let reached = actor.terminal.written_at().unwrap();
        let interval_end = reached + ESCAPE_DELAY;
        tokio::time::pause();
        expect_cli_input(&mut cli, b"\x1b");
        if delay_receipt {
            let after_deadline = deadline + ESCAPE_DELAY * 2;
            tokio::time::advance(after_deadline.saturating_duration_since(Instant::now())).await;
            assert!(Instant::now() >= interval_end);
        }
        actor.step_start();
        actor.release_held();
        assert_eq!(actor.terminal.queued(), 0, "x still waits for the receipt");
        actor.take_terminal(TerminalEvent::Wrote);
        if !delay_receipt && Instant::now() < interval_end {
            let halfway = reached + ESCAPE_DELAY / 2;
            tokio::time::advance(halfway.saturating_duration_since(Instant::now())).await;
            actor.step_start();
            actor.release_held();
            assert_eq!(
                actor.terminal.queued(),
                0,
                "the write's interval is still running"
            );
            tokio::time::advance(interval_end.saturating_duration_since(Instant::now())).await;
        }
        actor.step_start();
        actor.release_held();
        assert_eq!(
            actor.terminal.queued(),
            1,
            "the Escape's interval has elapsed"
        );
        tokio::time::resume();
        write_input(&mut actor).await;
        expect_cli_input(&mut cli, b"x");
    }

    #[tokio::test]
    async fn split_focus_keeps_startup_watching_until_a_persons_key_arrives() {
        let folder = facade_base::test_support::TestFolder::new("actor-startup-passive-focus");
        let (messages, _) = messages();
        let (mut actor, _cli) = actor_with_cli(&folder, messages.delivery_handle()).await;
        let program = crate::runtime::catalog::cli_if_valid(Some("agy"));
        actor.cli = program;
        actor.readiness = Readiness::new(program, &actor.id);
        actor.ready_at = actor.readiness.begin(
            Instant::now(),
            crate::runtime::runs::ToolsGiven::Injected,
            false,
        );
        assert!(actor.readiness.waiting_for_input());

        for fragment in [b"\x1b[".as_slice(), b"I"] {
            actor
                .take_input(Input::Raw(fragment.to_vec()), actor.run)
                .unwrap();
            assert!(actor.readiness.waiting_for_input());
        }
        assert!(actor.pending_delivery.is_none());
        actor
            .take_input(Input::Raw(b"x".to_vec()), actor.run)
            .unwrap();
        assert!(!actor.readiness.waiting_for_input());
        assert!(actor.held.is_empty());
        assert_eq!(actor.terminal.queued(), 4);
    }

    /// The first prompt's terminal bytes take room before ordinary messages wait behind it.
    #[cfg(windows)]
    #[tokio::test(flavor = "multi_thread")]
    async fn the_start_prompt_reserves_encoded_input_room_before_other_messages() {
        let home = home("startpromptroom");
        let harness = Harness::start_by_rule(
            &home,
            record(ProcessState::Running, None, 80, 24),
            b"",
            Some("codex"),
            ScreenStart::New,
        );
        let text = format!("{}{}end", "😀".repeat(7_000), "\n".repeat(539));
        facade_base::model::message::check_message_text(&text).unwrap();
        let (ready, _started) = oneshot::channel();
        harness
            .send(AgentCommand::AwaitPrompt {
                text: text.clone(),
                ready,
            })
            .await;

        let deadline = Instant::now() + Duration::from_secs(30);
        let send = async |input| {
            let (reply, taken) = oneshot::channel();
            harness
                .send(AgentCommand::WriteInput {
                    input,
                    run: FIRST_RUN,
                    reply,
                })
                .await;
            taken.await.unwrap()
        };
        let message = || {
            let number = number(&post_new(&harness.messages, message(0, "a1")).0);
            Input::Message(MessageTyping::new(
                text.clone(),
                number,
                deadline,
                Submission {
                    text: text.clone(),
                    sender: Sender::person(),
                },
            ))
        };
        assert!(send(message()).await.is_ok());
        assert!(send(message()).await.is_ok());
        let Err(InputRejection::Backpressured(waiting)) = send(message()).await else {
            panic!("a third waiting message and the first prompt exceed 1 MiB");
        };

        harness
            .send(AgentCommand::StartPrompt {
                run: FIRST_RUN,
                prompt: None,
                reply: oneshot::channel().0,
            })
            .await;
        assert!(send(waiting).await.is_ok(), "the prompt gave back its room");
        harness.stop().await;
    }

    /// A Facade Framework server that connects before its agent's actor first runs still counts:
    /// the actor follows its connections from the moment the agent can be found.
    #[tokio::test]
    async fn a_server_that_connects_before_the_actor_first_runs_makes_the_tools_available() {
        let home = home("toolsearly");
        // The CLI's side stays open until the test ends.
        let (master, _cli) = test_terminal(80, 24).unwrap();
        let dir = home.join("screens").join("a1");
        let (tx, rx) = mpsc::channel(MAX_QUEUED_COMMANDS);
        let state = StateStart {
            trust_note: None,
            tools_config: None,
            folder: dir.clone(),
            kept: Kept::new_run(ToolsGiven::Injected),
            keeper_stopping: false,
            started: Instant::now(),
            process: None,
            start_slot: None,
        };
        let start = ActorStart {
            colors: TerminalColors::default(),
            id: "a1".into(),
            status: record(ProcessState::Running, None, 80, 24),
            master: Some(master),
            screen: ScreenStart::New(dir),
            untouched_input: false,
            rule: None,
            captures: false,
            allow_auto_trust: false,
            launch_command: None,
            deliveries: messages().0.delivery_handle(),
            state,
        };
        let handle = spawn(start, rx, tx, Reporter::new(RunId(FIRST_RUN)).0).unwrap();
        // This runtime runs one task at a time: the actor has not run yet when the server connects.
        let _connection = handle.tools_connected();
        let tools = || handle.status().tools_state;
        let until = Instant::now() + Duration::from_secs(5);
        while tools() != facade_base::model::agent::ToolsState::Available && Instant::now() < until
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(tools(), facade_base::model::agent::ToolsState::Available);
        let (reply, removed) = oneshot::channel();
        handle
            .mailbox()
            .send(AgentCommand::Remove { reply })
            .await
            .unwrap();
        removed.await.unwrap();
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A run's start prompt waits for its start to settle, the CLI's tools connected, and a message
    /// sent meanwhile waits behind it as behind a draft. Once the prompt comes, it goes first, then
    /// the message.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_start_prompt_waits_for_the_tools_and_messages_sent_meanwhile_wait_behind_it() {
        let home = home("startprompt");
        let (master, mut cli) = raw_terminal(40, 6);
        // The test CLI's empty input, with bracketed paste on, and its state reported.
        cli.write_all(IDLE_REPORT).unwrap();
        cli.write_all("\x1b[?2004hready\r\n❯ ".as_bytes()).unwrap();
        let dir = home.join("screens").join("a1");
        let (tx, rx) = mpsc::channel(MAX_QUEUED_COMMANDS);
        let state = StateStart {
            trust_note: None,
            tools_config: None,
            folder: dir.clone(),
            kept: Kept::new_run(ToolsGiven::Injected),
            keeper_stopping: false,
            started: Instant::now(),
            process: None,
            start_slot: None,
        };
        let post = messages().0;
        let start = ActorStart {
            colors: TerminalColors::default(),
            id: "a1".into(),
            status: record(ProcessState::Running, None, 40, 6),
            master: Some(master),
            screen: ScreenStart::New(dir),
            untouched_input: false,
            rule: Some("fake".into()),
            captures: false,
            allow_auto_trust: false,
            launch_command: None,
            deliveries: post.delivery_handle(),
            state,
        };
        let handle = spawn(start, rx, tx, Reporter::new(RunId(FIRST_RUN)).0).unwrap();
        let (ready, mut settled) = oneshot::channel();
        handle
            .mailbox()
            .send(AgentCommand::AwaitPrompt {
                text: "fix it".into(),
                ready,
            })
            .await
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        // A message kept in the message store, for the actor to deliver as `text`.
        let kept = |text: &str, prompt: bool| {
            let number = number(&post_new(&post, message(0, "a1")).0);
            let said = Submission {
                text: text.into(),
                sender: Sender::person(),
            };
            let typing = if prompt {
                MessageTyping::start_prompt
            } else {
                MessageTyping::new
            };
            (typing(text.into(), number, deadline, said), number)
        };
        let status = |number: u64| {
            post.message(&format!("m{number}"))
                .expect("a kept message")
                .delivery
                .status
        };
        let (message, message_number) = kept("a message", false);
        let (reply, taken) = oneshot::channel();
        handle
            .mailbox()
            .send(AgentCommand::WriteInput {
                input: Input::Message(message),
                run: FIRST_RUN,
                reply,
            })
            .await
            .unwrap();
        assert!(taken.await.unwrap().is_ok());
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(
            settled.try_recv(),
            Err(oneshot::error::TryRecvError::Empty),
            "the start settles once its tools connected"
        );
        let mut harness = Harness {
            handle,
            cli,
            dir: home.join("screens").join("a1"),
            messages: post.clone(),
        };
        assert!(
            harness
                .cli_reads_within(1, Duration::from_millis(500))
                .is_empty(),
            "the message waits behind the prompt to come"
        );
        let _connection = harness.handle.tools_connected();
        tokio::time::timeout(Duration::from_secs(5), &mut settled)
            .await
            .unwrap()
            .unwrap();
        let (prompt, prompt_number) = kept("fix it", true);
        harness
            .send(AgentCommand::StartPrompt {
                run: FIRST_RUN,
                prompt: Some(prompt),
                reply: oneshot::channel().0,
            })
            .await;
        harness.cli_reads_header("fix it");
        harness.cli.write_all(b"f").unwrap();
        let paste = b"\x1b[200~ix it\x1b[201~";
        assert_eq!(
            harness.cli_reads(paste.len()),
            paste,
            "the prompt goes first"
        );
        harness
            .cli
            .write_all("\r\x1b[K❯ fix it".as_bytes())
            .unwrap();
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.cli.write_all("\r\x1b[K❯ ".as_bytes()).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while status(prompt_number) == facade_base::model::message::DeliveryStatus::Pending
            && Instant::now() < until
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            status(prompt_number),
            facade_base::model::message::DeliveryStatus::Success
        );
        harness.cli_reads_header("a message");
        harness.cli.write_all(b"a").unwrap();
        let paste = b"\x1b[200~ message \x1b[201~";
        assert_eq!(harness.cli_reads(paste.len()), paste, "then the message");
        assert_eq!(
            status(message_number),
            facade_base::model::message::DeliveryStatus::Pending
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// An Antigravity run given Facade Framework's tools, at 80 by 24, whose CLI has drawn nothing
    /// yet.
    fn antigravity(home: &Path) -> Harness {
        antigravity_started(home, Instant::now())
    }

    /// An Antigravity run as [`antigravity`] starts one, its run started at `started`.
    fn antigravity_started(home: &Path, started: Instant) -> Harness {
        let kept = Kept::new_run(ToolsGiven::Injected);
        Harness::start_kept(
            home,
            record(ProcessState::Running, None, 80, 24),
            b"",
            Some("agy"),
            (kept, started),
            false,
            ScreenStart::New,
        )
    }

    /// The agent's state, and why its CLI cannot use Facade Framework's tools, once the actor
    /// published them.
    fn tools_now(
        harness: &Harness,
    ) -> (
        ManagedAgentState,
        Option<facade_base::model::agent::ToolsReason>,
    ) {
        let status = harness.handle.status();
        (status.state, status.tools_reason)
    }

    /// Waits up to five seconds for the agent's state and tools' reason to read `wanted`.
    async fn tools_read(
        harness: &Harness,
        wanted: (
            ManagedAgentState,
            Option<facade_base::model::agent::ToolsReason>,
        ),
    ) -> bool {
        tools_read_within(harness, wanted, Duration::from_secs(5)).await
    }

    /// Waits up to `time` for the agent's state and tools' reason to read `wanted`.
    async fn tools_read_within(
        harness: &Harness,
        wanted: (
            ManagedAgentState,
            Option<facade_base::model::agent::ToolsReason>,
        ),
        time: Duration,
    ) -> bool {
        let until = Instant::now() + time;
        while tools_now(harness) != wanted && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tools_now(harness) == wanted
    }

    impl Harness {
        /// Draws Antigravity's input frame as 1.4.12 does, its input holding `input`, with the
        /// cursor after it.
        fn agy_input(&mut self, input: &str) {
            let rule = "─".repeat(80);
            let frame = format!(
                "\x1b[2J\x1b[HAntigravity CLI 1.4.12\r\n\r\n{rule}\r\n> {input}\r\n{rule}\r\n? for \
                 shortcuts\x1b[4;{}H",
                3 + input.chars().count()
            );
            self.cli.write_all(frame.as_bytes()).unwrap();
        }

        /// Draws a question of Antigravity's own in place of its input, such as its trust question
        /// in a new folder, with the terminal cursor hidden, as its questions hide it.
        fn agy_question(&mut self) {
            let question = "Do you trust the files in this folder?\r\n\r\n> 1. Trust folder\r\n  \
                            2. Exit\r\n\r\n  ↑/↓ Navigate · enter Select";
            self.cli
                .write_all(format!("\x1b[2J\x1b[H\x1b[?25l{question}").as_bytes())
                .unwrap();
        }

        /// Draws Antigravity's MCP panel, with Facade Framework's server ready or still starting.
        fn agy_panel(&mut self, ready: bool) {
            let server = if ready {
                ">  ✓ facade_facade  Tools: list_agents"
            } else {
                ">  ⋯ facade_facade"
            };
            self.cli
                .write_all(
                    format!("\x1b[2J\x1b[HMCP Servers\r\n\r\n{server}\r\n\r\nesc Exit\x1b[3;1H")
                        .as_bytes(),
                )
                .unwrap();
        }
    }

    /// A run's start readies Antigravity's tools before its first turn, as START-42, START-47 says:
    /// `/mcp` once the input first reads empty, Enter once it shows alone, and Escape once the
    /// panel shows the tools ready. A message sent meanwhile waits for it, as behind a draft, and
    /// goes in after.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_start_readies_antigravity_s_tools_before_its_first_turn() {
        let home = home("readytools");
        let mut harness = antigravity(&home);
        harness.cli.write_all(IDLE_REPORT).unwrap();
        let number = number(&post_new(&harness.messages, message(0, "a1")).0);
        let hello = Submission {
            text: "hello".into(),
            sender: Sender::person(),
        };
        let typing = MessageTyping::new(
            "📨 hello".into(),
            number,
            Instant::now() + Duration::from_secs(29),
            hello,
        );
        let (reply, taken) = oneshot::channel();
        harness
            .send(AgentCommand::WriteInput {
                input: Input::Message(typing),
                run: FIRST_RUN,
                reply,
            })
            .await;
        assert!(taken.await.unwrap().is_ok());
        assert!(
            harness
                .cli_reads_within(1, Duration::from_millis(300))
                .is_empty(),
            "nothing before the input reads"
        );
        harness.agy_input("");
        assert_eq!(harness.cli_reads(4), b"/mcp");
        // The screen still shows the input empty, before the CLI draws `/mcp`: the message waits
        // for the start all the same.
        assert!(
            harness
                .cli_reads_within(1, Duration::from_millis(500))
                .is_empty(),
            "the message waits for the panel step"
        );
        harness.agy_input("/mcp");
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.agy_panel(false);
        assert!(
            harness
                .cli_reads_within(1, Duration::from_millis(500))
                .is_empty(),
            "the panel stays while the tools start"
        );
        harness.agy_panel(true);
        // The panel shows the server ready: its relay has connected.
        let _connection = harness.handle.tools_connected();
        assert_eq!(harness.cli_reads(1), b"\x1b");
        assert!(
            harness
                .cli_reads_within(1, Duration::from_millis(250))
                .is_empty(),
            "the message waits until the panel actually closes"
        );
        harness.agy_input("");
        assert_eq!(harness.cli_reads("📨".len()), "📨".as_bytes());
        harness.agy_input("📨");
        let paste = b"\x1b[200~ hello \x1b[201~";
        assert_eq!(
            harness.cli_reads(paste.len()),
            paste,
            "the message goes in after"
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A draft that the CLI draws away within a second, as a redraw to a new size does, is no draft
    /// to give up on: the start types `/mcp` once the input reads empty.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_start_waits_for_a_draft_that_is_a_redraw_to_go() {
        let home = home("readyredraw");
        let mut harness = antigravity(&home);
        harness.agy_input("hello");
        assert!(
            harness
                .cli_reads_within(1, Duration::from_millis(300))
                .is_empty()
        );
        harness.agy_input("");
        assert_eq!(harness.cli_reads(4), b"/mcp");
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// The start types nothing where the input first reads anything but empty, as a draft or a
    /// question of the CLI's, or the CLI is working. A completion beside `/mcp` leaves its command
    /// unsubmitted. The start reports that the first turn may run without the tools.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_start_readies_no_tools_over_other_input_or_a_turn_and_says_so() {
        let home = home("readynothing");
        let mut drafted = antigravity(&home.join("drafted"));
        drafted.agy_input("hello");
        let mut working = antigravity(&home.join("working"));
        working
            .cli
            .write_all(b"\x1b]7501;state=working\x07")
            .unwrap();
        working.agy_input("");
        let started = Instant::now() - START_TIMEOUT + Duration::from_secs(8);
        let mut joined = antigravity_started(&home.join("joined"), started);
        joined.agy_input("");
        assert_eq!(joined.cli_reads(4), b"/mcp");
        // A completion shows beside it.
        joined.agy_input("/mcp facade_facade");
        for harness in [&mut drafted, &mut working] {
            assert!(
                harness
                    .cli_reads_within(4, Duration::from_millis(2500))
                    .is_empty()
            );
        }
        let until_expired = START_TIMEOUT.saturating_sub(started.elapsed());
        assert!(
            joined
                .cli_reads_within(1, until_expired + Duration::from_secs(1))
                .is_empty(),
            "the command and completion stay available to the person"
        );
        let not_started = (
            ManagedAgentState::Error,
            Some(facade_base::model::agent::ToolsReason::NotStarted),
        );
        for harness in [&drafted, &working, &joined] {
            assert!(
                tools_read(harness, not_started).await,
                "{:?}",
                tools_now(harness)
            );
        }
        for harness in [drafted, working, joined] {
            harness.stop().await;
        }
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A question Antigravity asks at its start, such as its trust question in a new folder, is the
    /// person's to answer: the keys held before it reach it once it shows, and so do the person's
    /// keys while it shows, and the time it takes uses up none of the start's bound. Once it is
    /// answered and the input reads empty, the start readies the tools, and they become available.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_question_antigravity_asks_at_its_start_is_answered_first_and_takes_none_of_its_time()
    {
        let home = home("readyquestion");
        // The start's bound ends ten seconds from now, and the question shows from before then
        // until half a second after: a loaded machine has taken seconds to start the actor, and as
        // long to take the next screen.
        let started = Instant::now() - START_TIMEOUT + Duration::from_secs(10);
        let mut harness = antigravity_started(&home, started);
        let answer = harness
            .type_call(Typing::keys(&["1".into()]).unwrap())
            .await
            .unwrap();
        assert!(
            harness
                .cli_reads_within(1, Duration::from_millis(300))
                .is_empty(),
            "scripted keys wait while the CLI shows nothing"
        );
        harness.agy_question();
        assert_eq!(
            harness.cli_reads(1),
            b"1",
            "the keys that waited reach the question"
        );
        assert_eq!(answered(answer).await, Ok(()));
        tokio::time::sleep_until(started + START_TIMEOUT + Duration::from_millis(500)).await;
        harness.type_bytes(b"2").await.unwrap();
        assert_eq!(
            harness.cli_reads_within(1, Duration::from_millis(500)),
            b"2",
            "and so do the person's keys while it shows"
        );
        // Answered, the question goes, and the CLI draws its input half a second later.
        harness.cli.write_all(b"\x1b[?25h\x1b[2J\x1b[H").unwrap();
        assert!(
            harness
                .cli_reads_within(1, Duration::from_millis(500))
                .is_empty(),
            "nothing is typed while the CLI shows nothing"
        );
        harness.agy_input("");
        assert_eq!(
            harness.cli_reads(4),
            b"/mcp",
            "answered past the start's first bound, the start readies the tools"
        );
        harness.agy_input("/mcp");
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.agy_panel(false);
        let waits = harness.cli_reads_within(1, Duration::from_millis(500));
        assert!(
            waits.is_empty(),
            "the panel waits for the tools, within the bound, which runs again from the \
             question's end"
        );
        harness.agy_panel(true);
        assert_eq!(harness.cli_reads(1), b"\x1b");
        harness.agy_input("");
        let _connection = harness.handle.tools_connected();
        let tools = || harness.handle.status().tools_state;
        let until = Instant::now() + Duration::from_secs(5);
        while tools() != facade_base::model::agent::ToolsState::Available && Instant::now() < until
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            (tools(), tools_now(&harness).1),
            (facade_base::model::agent::ToolsState::Available, None),
            "the tools are ready"
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// The Enter a start types to ready Antigravity's tools asks its CLI for nothing: its working
    /// is no turn until someone asks.
    #[tokio::test(flavor = "multi_thread")]
    async fn readying_the_tools_asks_the_cli_for_nothing() {
        let home = home("readyasks");
        let mut harness = antigravity(&home);
        let asked = |dir: &Path| {
            let kept = std::fs::read(crate::runtime::agent::state::state_file(dir))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
            kept.is_some_and(|kept| kept["counts_turns"] == true)
        };
        harness.agy_input("");
        assert_eq!(harness.cli_reads(4), b"/mcp");
        harness.agy_input("/mcp");
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.agy_panel(true);
        assert_eq!(harness.cli_reads(1), b"\x1b");
        harness.agy_input("");
        tokio::time::sleep(ESCAPE_DELAY + Duration::from_millis(500)).await;
        assert!(!asked(&harness.dir), "the start's Enter asks nothing");
        let answer = harness
            .type_call(Typing::keys(&["Enter".into()]).unwrap())
            .await
            .unwrap();
        assert_eq!(harness.cli_reads(1), b"\r", "a call after it goes in");
        assert_eq!(answered(answer).await, Ok(()));
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while !asked(&harness.dir) && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(asked(&harness.dir), "the call's Enter asks");
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// Keys from an attached terminal and calls that come while a start readies Antigravity's tools
    /// wait once it owns the composer or its panel. They go in, in the order they came,
    /// after the panel is closed.
    #[tokio::test(flavor = "multi_thread")]
    async fn keys_and_calls_wait_while_a_start_readies_the_tools() {
        let home = home("readyhold");
        let mut harness = antigravity(&home);
        harness.agy_input("");
        assert_eq!(harness.cli_reads(4), b"/mcp", "the start goes first");
        harness.agy_input("/mcp");
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.agy_panel(false);
        harness
            .type_bytes(b"hi")
            .await
            .expect("the person's keys are taken, to wait");
        let answer = harness
            .type_call(Typing::text(" there".into(), false, Sender::person()).unwrap())
            .await
            .unwrap();
        assert!(
            harness
                .cli_reads_within(1, Duration::from_millis(1500))
                .is_empty(),
            "the panel shows the tools late: the keys still wait"
        );
        harness.agy_panel(true);
        assert_eq!(harness.cli_reads(1), b"\x1b");
        assert_eq!(
            harness.cli_reads(8),
            b"hi there",
            "then the keys and the call, in the order they came"
        );
        assert_eq!(answered(answer).await, Ok(()));
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A person's keystroke takes over a passive startup probe, even if the CLI has not yet
    /// shown an input that Facade Framework recognizes. No probe is typed after control passes to
    /// the person.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_person_can_type_while_tool_startup_waits_for_an_input_box() {
        let home = home("type-before-tools");
        let mut harness = antigravity(&home);
        harness.type_bytes(b"hi").await.unwrap();
        assert_eq!(harness.cli_reads_within(2, Duration::from_secs(2)), b"hi");
        harness.agy_input("");
        assert!(
            harness
                .cli_reads_within(1, Duration::from_millis(300))
                .is_empty(),
            "no automatic command follows the person's keys"
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// The hold on scripted input ends at the start's bound even if no composer was found.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_hold_ends_at_the_start_s_bound() {
        let home = home("holdbound");
        let almost = Instant::now()
            .checked_sub(START_TIMEOUT - Duration::from_secs(1))
            .expect("a clock that has run a minute");
        let mut harness = antigravity_started(&home, almost);
        let answer = harness
            .type_call(Typing::keys(&["h".into(), "i".into()]).unwrap())
            .await
            .unwrap();
        assert!(
            harness
                .cli_reads_within(1, Duration::from_millis(500))
                .is_empty(),
            "held until the bound"
        );
        assert_eq!(
            harness.cli_reads_within(2, Duration::from_secs(3)),
            b"hi",
            "let in at the bound"
        );
        assert_eq!(answered(answer).await, Ok(()));
        assert!(
            tools_read(
                &harness,
                (
                    ManagedAgentState::Error,
                    Some(facade_base::model::agent::ToolsReason::NotStarted)
                )
            )
            .await,
            "{:?}",
            tools_now(&harness)
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// An unready panel releases the person's keys at the startup bound and reports the outcome.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_unready_tools_panel_releases_the_person_at_the_startup_deadline() {
        let home = home("readybound");
        let started = Instant::now() - START_TIMEOUT + Duration::from_secs(8);
        let (mut open, mut closed) = (
            antigravity_started(&home.join("open"), started),
            antigravity_started(&home.join("closed"), started),
        );
        for harness in [&mut open, &mut closed] {
            harness.agy_input("");
            assert_eq!(harness.cli_reads(4), b"/mcp");
            harness.agy_input("/mcp");
            assert_eq!(harness.cli_reads(1), b"\r");
        }
        open.agy_panel(false);
        closed.agy_input("");
        for harness in [&mut open, &mut closed] {
            harness.type_bytes(b"hi").await.unwrap();
            assert!(
                harness
                    .cli_reads_within(1, Duration::from_millis(200))
                    .is_empty(),
                "held while the tool panel can still become ready"
            );
        }
        let not_started = (
            ManagedAgentState::Error,
            Some(facade_base::model::agent::ToolsReason::NotStarted),
        );
        for harness in [&mut open, &mut closed] {
            assert!(
                tools_read_within(
                    harness,
                    not_started,
                    START_TIMEOUT.saturating_sub(started.elapsed()) + Duration::from_secs(10)
                )
                .await,
                "{:?}",
                tools_now(harness)
            );
            assert_eq!(harness.cli_reads(2), b"hi");
        }
        for harness in [open, closed] {
            harness.stop().await;
        }
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A run that a daemon recovers is under way: its tools are not readied again, and neither are
    /// those of a run not given them.
    #[tokio::test(flavor = "multi_thread")]
    async fn only_a_start_given_the_tools_readies_them() {
        let home = home("readyonly");
        let kept = Kept::new_run(ToolsGiven::Injected);
        let recovered = |dir: PathBuf| ScreenStart::Recovered {
            restart_size: None,
            screen: Box::new(Screen::new(80, 24, SCROLLBACK_ROWS)),
            log: Some(ScreenLog::create(
                dir,
                "a1",
                screen_log::Checkpoint::capture(&Screen::new(80, 24, SCROLLBACK_ROWS)),
            )),
        };
        let mut again = Harness::start_kept(
            &home.join("again"),
            record(ProcessState::Running, None, 80, 24),
            b"",
            Some("agy"),
            (kept, Instant::now()),
            false,
            recovered,
        );
        let mut plain = Harness::start_by_rule(
            &home.join("plain"),
            record(ProcessState::Running, None, 80, 24),
            b"",
            Some("agy"),
            ScreenStart::New,
        );
        for harness in [&mut again, &mut plain] {
            harness.agy_input("");
        }
        for harness in [&mut again, &mut plain] {
            assert!(
                harness
                    .cli_reads_within(4, Duration::from_millis(800))
                    .is_empty()
            );
        }
        for harness in [again, plain] {
            harness.stop().await;
        }
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A resume readies its run's tools as a start does, where its CLI was given them.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_resumed_run_readies_its_tools_too() {
        let home = home("readyresumed");
        let mut harness = antigravity(&home);
        // The first run's own step ends before the resume: its input first shows a draft.
        harness.agy_input("left over");
        assert!(
            tools_read(
                &harness,
                (
                    ManagedAgentState::Error,
                    Some(facade_base::model::agent::ToolsReason::NotStarted)
                )
            )
            .await
        );
        harness.end_run(FIRST_RUN, 0).await;
        harness.prepare_restart(2, 80, 24).await;
        let (master, cli) = raw_terminal(80, 24);
        harness.install_given(2, master, ToolsGiven::Injected).await;
        harness.cli = cli;
        harness.agy_input("");
        assert_eq!(harness.cli_reads(4), b"/mcp");
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A run with permission answers Claude Code's question about trusting the launch's folder as a
    /// person would (START-12, START-13, SEC-4), each key once the screen has been still for a
    /// moment, as Claude Code 2.1.322 loses keys that come before it draws its question again: Down
    /// once the question shows, then Enter once the selection shows on the answer that trusts,
    /// never Enter alone, which would end the run. It answers once: the question coming back is the
    /// person's.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_allowed_run_answers_claude_code_s_trust_question_once_as_a_person_would() {
        let home = home("trustanswer");
        let mut harness = claude(&home, true);
        assert!(
            harness
                .cli_reads_within(1, Duration::from_millis(300))
                .is_empty(),
            "nothing before the question shows"
        );
        let (before, drawn) = harness.claude_trust_at_start();
        assert!(
            !before.windows(3).any(|keys| keys == b"\x1b[B") && !before.contains(&b'\r'),
            "no key before it is drawn again: {before:?}"
        );
        assert_eq!(harness.cli_reads(3), b"\x1b[B", "Down first");
        assert!(
            drawn.elapsed() >= TRUST_STILL,
            "once the screen was still: {:?}",
            drawn.elapsed()
        );
        assert!(
            harness
                .cli_reads_within(1, Duration::from_millis(500))
                .is_empty(),
            "Enter waits for the selection to show on Yes"
        );
        harness.claude_trust(true);
        let selected = std::time::Instant::now();
        assert_eq!(harness.cli_reads(1), b"\r", "then Enter");
        assert!(
            selected.elapsed() >= TRUST_STILL,
            "once the screen was still: {:?}",
            selected.elapsed()
        );
        harness.claude_input();
        // The question left, which answered it once no read had shown it for TRUST_STILL; then it
        // comes back.
        std::thread::sleep(TRUST_STILL + Duration::from_millis(500));
        harness.claude_trust(false);
        assert!(
            harness
                .cli_reads_within(1, TRUST_STILL + Duration::from_secs(1))
                .is_empty(),
            "the question coming back is the person's"
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A quiet agent, as a newer Facade Framework taking over leaves it, presses no key of its
    /// start: the start's steps read a screen it reads no more. Its trust question is left to the
    /// person, as after a crash.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_quiet_agent_presses_no_key_of_its_start() {
        let home = home("trustquiet");
        let mut harness = claude(&home, true);
        harness.claude_trust(false);
        assert!(
            harness
                .shows("Yes, I trust this folder", Duration::from_secs(5))
                .await,
            "{:?}",
            harness.text().await
        );
        let (reply, quiet) = tokio::sync::oneshot::channel();
        harness.send(AgentCommand::Quiesce { reply }).await;
        quiet.await.unwrap();
        assert!(
            harness
                .cli_reads_within(1, TRUST_STILL + Duration::from_secs(1))
                .is_empty(),
            "no key once quiet"
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// Enter goes only while a still screen shows the selection on the answer that trusts: not on a
    /// selection that showed there and was drawn back on the answer that refuses, which would end
    /// the run, nor while the screen keeps changing. Nothing more is pressed for a question that
    /// stays on after its answer.
    #[tokio::test(flavor = "multi_thread")]
    async fn enter_goes_only_while_a_still_screen_shows_the_selection_on_the_answer_that_trusts() {
        let home = home("trustenter");
        let mut first = claude(&home.join("first"), true);
        first.claude_trust(true);
        std::thread::sleep(Duration::from_millis(300));
        first.claude_trust(false);
        let mut reset = claude(&home.join("reset"), true);
        reset.claude_trust(false);
        assert_eq!(reset.cli_reads(3), b"\x1b[B");
        reset.claude_trust(true);
        std::thread::sleep(Duration::from_millis(300));
        reset.claude_trust(false);
        assert!(
            reset
                .cli_reads_within(1, TRUST_SELECTED + Duration::from_secs(1))
                .is_empty(),
            "no Enter on the answer that refuses"
        );
        assert_eq!(
            first.cli_reads(3),
            b"\x1b[B",
            "a question drawn first on Yes, then on No, gets Down, not Enter"
        );
        let mut busy = claude(&home.join("busy"), true);
        busy.claude_trust(false);
        assert_eq!(busy.cli_reads(3), b"\x1b[B");
        let moved = std::time::Instant::now();
        while moved.elapsed() < TRUST_SELECTED + Duration::from_millis(500) {
            busy.claude_trust(true);
            assert!(
                busy.cli_reads_within(1, Duration::from_millis(300))
                    .is_empty(),
                "no Enter while the screen changes"
            );
        }
        assert!(
            busy.cli_reads_within(1, TRUST_STILL + Duration::from_secs(1))
                .is_empty(),
            "its wait for the selection is over"
        );
        let mut stays = claude(&home.join("stays"), true);
        stays.claude_trust(false);
        assert_eq!(stays.cli_reads(3), b"\x1b[B");
        stays.claude_trust(true);
        assert_eq!(stays.cli_reads(1), b"\r");
        assert!(
            stays
                .cli_reads_within(1, TRUST_GONE + Duration::from_secs(1))
                .is_empty(),
            "nothing more for a question that stays"
        );
        for harness in [first, reset, busy, stays] {
            harness.stop().await;
        }
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A CLI that draws slowly after Down, as Claude Code does on a machine starting several agents
    /// at once, still gets its Enter: here the selection takes 5 seconds to show on the answer that
    /// trusts.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_selection_that_shows_slowly_after_down_still_gets_its_enter() {
        let home = home("trustslow");
        let mut slow = claude(&home, true);
        slow.claude_trust(false);
        assert_eq!(slow.cli_reads(3), b"\x1b[B", "Down first");
        std::thread::sleep(Duration::from_secs(5));
        slow.claude_trust(true);
        assert_eq!(slow.cli_reads(1), b"\r", "Enter once the selection shows");
        slow.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A run without permission leaves Claude Code's trust question for the person, even with YOLO
    /// on. An allowed run answers that question alone: not another menu drawn the same way, not the
    /// question once the person has typed, and no Enter where the selection does not show on the
    /// answer that trusts.
    #[tokio::test(flavor = "multi_thread")]
    async fn only_an_allowed_run_answers_and_only_the_trust_question_with_its_selection_on_yes() {
        let home = home("trustonly");
        let mut off = claude(&home.join("off"), false);
        off.claude_trust(false);
        let mut other = claude(&home.join("other"), true);
        other.claude_bypass();
        let mut later = claude(&home.join("later"), true);
        later.claude_input();
        later.type_bytes(b"x").await.unwrap();
        assert_eq!(later.cli_reads(1), b"x");
        let mut stuck = claude(&home.join("stuck"), true);
        stuck.claude_trust(false);
        assert_eq!(stuck.cli_reads(3), b"\x1b[B");
        for harness in [&mut off, &mut other, &mut later] {
            assert!(
                harness
                    .cli_reads_within(1, Duration::from_millis(1000))
                    .is_empty()
            );
        }
        later.claude_trust(false);
        assert!(
            later
                .cli_reads_within(1, TRUST_STILL + Duration::from_secs(1))
                .is_empty(),
            "a person had already typed: the folder was trusted"
        );
        assert!(
            stuck
                .cli_reads_within(1, TRUST_SELECTED + Duration::from_secs(1))
                .is_empty(),
            "no Enter while the selection stays on No"
        );
        stuck.claude_trust(true);
        assert!(
            stuck
                .cli_reads_within(1, TRUST_STILL + Duration::from_secs(1))
                .is_empty(),
            "its wait for the selection is over"
        );
        for harness in [off, other, later, stuck] {
            harness.stop().await;
        }
        std::fs::remove_dir_all(&home).unwrap();
    }

    // Timing bounds remain behavioral expectations, independent of the module's private constants.
    const TRUST_STILL: Duration = Duration::from_secs(1);
    const TRUST_SELECTED: Duration = Duration::from_secs(10);
    const TRUST_GONE: Duration = Duration::from_secs(5);
}
