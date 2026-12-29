//! Reads a run's last output, reports its exit and prepares the screen for the next run.

use std::sync::atomic::Ordering;

use facade_base::api_v1::Size;
use facade_base::model::agent::Stopper;
use facade_base::process::{ProcessExit, ProcessState};
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::{Actor, MAX_DRAIN_BYTES, OUTPUT_DRAIN_TIMEOUT};
use crate::runtime::agent::ToolsConnections;
use crate::runtime::agent::card::CardReader;

impl Actor {
    /// Reads the last output into the screen before removal, and ends an open synchronized update.
    pub(super) fn drain_for_removal(&mut self) {
        let mut read = 0;
        while read < MAX_DRAIN_BYTES {
            let Some(n) = self.terminal.read_now() else {
                break;
            };
            read += n;
            let output = self.terminal.output().to_vec();
            let fed = self.screen_mut().feed(&output);
            self.viewers.show(&fed);
        }
        if self
            .screen()
            .screen()
            .synchronized_update_deadline()
            .is_some()
        {
            self.screen_mut().end_synchronized_update(false);
        }
    }

    /// The current run ended: the status says so first, input stops, and viewers get the exit once
    /// the run's output is read, or now if the terminal closed.
    pub(super) fn end_run(
        &mut self,
        exit: ProcessExit,
        stopped: bool,
        stopped_by: Option<Stopper>,
    ) {
        self.publish_at = None;
        self.links
            .tools
            .send_modify(|tools| tools.accepting = false);
        self.state.ended(&exit, stopped, stopped_by);
        self.process = ProcessState::Ended;
        self.exit = Some(exit.clone());
        self.record_state();
        self.publish();
        self.viewers.note_exit(Instant::now());
        self.stop_input(&format!("Agent {} stopped.", self.id));
        self.readiness.end();
        self.ready_at = None;
        (self.start_prompt_bytes, self.prompt_ready) = (None, None);
        self.links.room.notify_waiters();
        let _ = self.links.exit.send(Some(exit));
        if self.terminal.is_closed() {
            self.send_exit();
        } else {
            self.drain_deadline = Some(Instant::now() + OUTPUT_DRAIN_TIMEOUT);
        }
    }

    /// Tells viewers the exit, once.
    pub(super) fn send_exit(&mut self) {
        let Some(exit) = self.exit.clone() else {
            return;
        };
        if self.exit_sent {
            return;
        }
        (self.exit_sent, self.drain_deadline) = (true, None);
        self.links.settled.send_replace(true);
        self.viewers.send_exit(&exit);
        self.admit_viewers();
    }

    /// Reserves the next run and waits for room to log its eventual screen reset.
    pub(super) async fn prepare_restart(
        &mut self,
        run: u64,
        cols: u16,
        rows: u16,
        reply: oneshot::Sender<()>,
    ) {
        // The new run's output goes on in the screen and its log.
        self.screen_mut().hold_with_log().await;
        self.record_title();
        // Input bound to the ended run is refused from now on, also for senders waiting for room.
        self.run = run;
        self.links
            .tools
            .send_replace(ToolsConnections::new(run, false));
        self.links.shared.run.store(run, Ordering::SeqCst);
        self.stop_input(&format!("Agent {} is resuming.", self.id));
        self.pending_size = None;
        self.links.room.notify_waiters();
        self.next_run = Some((run, Size { cols, rows }));
        self.early_exit = None;
        self.readiness.end();
        self.ready_at = None;
        self.terminal.detach();
        if self.screen().is_full() {
            self.pending_restart = Some(reply);
        } else {
            let _ = reply.send(());
        }
    }

    /// Viewers get the ended run's end. The actor records the cleared screen, fresh terminal modes
    /// and new size in the screen log. The box of the ended run goes with its screen (MSG-35,
    /// MSG-61).
    pub(super) fn restart_screen(&mut self, cols: u16, rows: u16) {
        let exit = self.exit.clone();
        let screen = self
            .screen
            .as_ref()
            .expect("the screen exists while the actor runs");
        self.viewers.finish_run(screen.screen(), exit.as_ref());
        for part in self.screen().screen().restart_output() {
            self.feed_own(&part);
        }
        self.resize(cols, rows);
        self.typist.stored = None;
        self.card = CardReader::default();
    }

    /// Whether the screen can leave memory: the run ended and its terminal closed, viewers were
    /// told, none watches, no resume is under way and no checkpoint is being written.
    pub(super) fn screen_unneeded(&self) -> bool {
        let screen = self.screen();
        screen.is_held()
            && self.terminal.is_closed()
            && self.exit.is_some()
            && self.exit_sent
            && self.next_run.is_none()
            && self.pending_restart.is_none()
            && !self.viewers.is_watched()
            && !screen.checkpoint_running()
            && !screen.checkpoint_waiting()
    }
}

#[cfg(test)]
mod tests {
    //! Tests how output, exit, recovery and resume affect viewers and the agent's record.

    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use facade_base::model::agent::{ManagedAgentState, ToolsState};
    use facade_base::model::error::Reason;
    use facade_base::model::message::{Sender, TextWritten};
    use facade_base::model::terminal::{InputState, TerminalColors};
    use facade_base::terminal::{TestCli, test_terminal};
    use facade_screen::Screen;
    use tokio::sync::mpsc;

    use super::*;
    use crate::runtime::agent::actor::tests::{
        Harness, answered, claude, exit_with, expect_cli_input, home, published, raw_terminal,
        read_queued_input, receive_delivery, record, recorded_output, recovered, reports,
        test_actor_sized, write_input, write_person_bytes,
    };
    use crate::runtime::agent::screen::{SCROLLBACK_ROWS, ScreenLog};
    use crate::runtime::agent::startup::START_TIMEOUT;
    use crate::runtime::agent::state::Kept;
    use crate::runtime::agent::terminal::{self, TerminalEvent};
    use crate::runtime::agent::typist::{MessageTyping, Typing};
    use crate::runtime::agent::viewers::{
        self, ViewKind, ViewerChange, ViewerRequest, viewer_channel,
    };
    use crate::runtime::agent::{
        ActorStart, AgentCommand, AgentHandle, FIRST_RUN, Input, InputRejection,
        MAX_QUEUED_COMMANDS, ScreenStart, StateStart, Submission, screen as screen_log, spawn,
    };
    use crate::runtime::events::{Events, Reporter, RunId};
    use crate::runtime::runs::ToolsGiven;
    use crate::runtime::test_support::ledger::{
        Messages, Settled, message, messages, number, post_new,
    };

    #[tokio::test(flavor = "multi_thread")]
    async fn a_full_log_waiting_for_its_checkpoint_holds_output_and_input_but_answers_commands() {
        let home = home("fulllog");
        let (release, released) = oneshot::channel();
        // The CLI wrote while no daemon read its terminal, and writes more once the actor runs.
        let mut harness = Harness::start_after_output(
            &home,
            record(ProcessState::Running, None, 80, 24),
            b"HELD BACK",
            |dir| {
                let screen = Screen::new(80, 24, SCROLLBACK_ROWS);
                let mut log =
                    ScreenLog::create(dir, "a1", screen_log::Checkpoint::capture(&screen));
                log.begin_stalled_checkpoint(screen_log::Checkpoint::capture(&screen), released);
                log.fill_to_the_cap();
                ScreenStart::Recovered {
                    restart_size: None,
                    screen: Box::new(screen),
                    log: Some(log),
                }
            },
        );
        // While the full log waits for its writer, keep only the latest size.
        harness
            .handle
            .mailbox()
            .send(AgentCommand::ResizeTerminal(100, 30))
            .await
            .unwrap();
        assert!(
            !harness.shows("HELD BACK", Duration::from_millis(300)).await,
            "a full log waiting for its checkpoint reads no pending output"
        );
        harness.cli.write_all(b" AND MORE").unwrap();
        assert!(
            !harness.shows("AND MORE", Duration::from_millis(300)).await,
            "nor output written after it starts"
        );
        harness
            .handle
            .mailbox()
            .send(AgentCommand::ResizeTerminal(90, 28))
            .await
            .unwrap();
        let refused = harness.type_bytes(b"after the resize").await;
        assert!(
            matches!(
                &refused,
                Err(InputRejection::Backpressured(Input::Raw(back))) if back == b"after the resize"
            ),
            "input waits for the size: {refused:?}"
        );
        let answered = Instant::now();
        assert!(
            harness.text().await.is_empty() && answered.elapsed() < Duration::from_millis(200),
            "the actor still responds to commands"
        );
        assert_eq!(
            (harness.handle.status().cols, harness.cli_size()),
            (Some(80), (80, 24))
        );
        // The full log takes no record and the checkpoint writer is held, so nothing writes the
        // folder while it is copied.
        assert_eq!(
            harness.recovered_from_copy().1,
            (80, 24),
            "a crash before application recovers the last logged size"
        );
        release.send(()).unwrap();
        assert!(
            harness
                .shows("HELD BACK AND MORE", Duration::from_secs(5))
                .await,
            "reading resumes when the checkpoint writer finishes"
        );
        assert_eq!(
            (harness.handle.status().cols, harness.cli_size()),
            (Some(90), (90, 28)),
            "the latest size is applied"
        );
        harness.type_bytes(b"typed").await.unwrap();
        let mut typed = [0u8; 5];
        harness.cli.read_exact(&mut typed).unwrap();
        assert_eq!(&typed, b"typed");
        assert_eq!(recovered(&harness.stop().await).1, (90, 28));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_ended_run_whose_terminal_stays_open_tells_viewers_its_exit_after_the_drain_timeout()
    {
        let home = home("drain");
        let exit = ProcessExit {
            code: Some(3),
            signal: None,
            reason: None,
            at: "2026-11-09T17:25:40.017Z".into(),
        };
        // The test holds the CLI side open, as a process the CLI left behind would.
        let harness = Harness::start(
            &home,
            record(ProcessState::Ended, Some(exit.clone()), 80, 24),
            |_| ScreenStart::Recovered {
                restart_size: None,
                screen: Box::new(Screen::new(80, 24, SCROLLBACK_ROWS)),
                log: None,
            },
        );
        let (tx, mut changes) = viewer_channel();
        let (reply, snapshot) = oneshot::channel();
        let added = Instant::now();
        harness
            .handle
            .mailbox()
            .send(AgentCommand::AddViewer {
                viewer: 1,
                tx,
                keep_scrollback: false,
                include_scrollback: true,
                reply,
            })
            .await
            .unwrap();
        assert_eq!(
            snapshot.await.unwrap().exit,
            None,
            "the exit follows the drain"
        );
        let told = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Some(ViewerChange::Exit(told)) = changes.recv().await {
                    return told;
                }
            }
        })
        .await
        .expect("the viewer is told the exit");
        assert_eq!(told, exit);
        assert!(
            added.elapsed() < Duration::from_millis(1000),
            "told after {:?}",
            added.elapsed()
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_synchronized_update_the_actor_ends_after_its_timeout_is_in_the_log() {
        let home = home("syncend");
        let mut harness = Harness::start(
            &home,
            record(ProcessState::Running, None, 80, 6),
            ScreenStart::New,
        );
        harness.cli.write_all(b"\x1b[?2026h\x1b[1;70HMARK").unwrap();
        // The mark shows only once the actor ends the update after its timeout.
        assert!(harness.shows("MARK", Duration::from_secs(5)).await);
        harness
            .handle
            .mailbox()
            .send(AgentCommand::ResizeTerminal(40, 6))
            .await
            .unwrap();
        harness.cli.write_all(b"\x1b[?2026l tail").unwrap();
        assert!(harness.shows("tail", Duration::from_secs(5)).await);
        let shown = harness.text().await;
        assert_eq!(recovered(&harness.stop().await), (shown, (40, 6)));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resizes_alone_keep_the_log_within_its_cap() {
        let home = home("resizecap");
        let harness = Harness::start(&home, record(ProcessState::Running, None, 80, 24), |dir| {
            let screen = Screen::new(80, 24, SCROLLBACK_ROWS);
            let mut log = ScreenLog::create(dir, "a1", screen_log::Checkpoint::capture(&screen));
            log.fill_to_the_cap();
            ScreenStart::Recovered {
                restart_size: None,
                screen: Box::new(screen),
                log: Some(log),
            }
        });
        for size in 0..40u16 {
            harness
                .handle
                .mailbox()
                .send(AgentCommand::ResizeTerminal(80 + size % 2, 24))
                .await
                .unwrap();
        }
        harness
            .handle
            .mailbox()
            .send(AgentCommand::ResizeTerminal(70, 20))
            .await
            .unwrap();
        // The full log got a checkpoint before the first resize record; the records went on in the
        // next generation.
        let dir = harness.stop().await;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            assert!(
                std::fs::metadata(&path).unwrap().len() <= screen_log::MAX_LOG_BYTES,
                "{}",
                path.display()
            );
        }
        assert_eq!(recovered(&dir).1, (70, 20), "every resize is logged");
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// Text and keys waiting in the typist count toward the agent's waiting input. When the agent
    /// ends, the call being typed says what of it was typed, and a waiting call that nothing of it
    /// was.
    #[tokio::test(flavor = "multi_thread")]
    async fn calls_cut_off_by_the_agent_s_end_say_what_was_typed() {
        let home = home("typingend");
        let mut harness = Harness::start(
            &home,
            record(ProcessState::Running, None, 80, 24),
            ScreenStart::New,
        );
        // The CLI reads only the paste's first bytes. The terminal takes at most tens of KiB more,
        // so most of the paste stays queued, and the next call waits in the typist.
        let typing = harness
            .type_call(Typing::text("x".repeat(500 * 1024), true, Sender::person()).unwrap())
            .await
            .unwrap();
        let waiting = harness
            .type_call(Typing::text("w".repeat(400 * 1024), false, Sender::person()).unwrap())
            .await
            .unwrap();
        assert_eq!(harness.cli_reads(6), b"xxxxxx");
        let refused = harness.type_bytes(&[b'r'; 300 * 1024]).await;
        assert!(
            matches!(&refused, Err(InputRejection::Backpressured(Input::Raw(_)))),
            "the queued paste and the waiting call leave no room: {refused:?}"
        );
        let refused = harness
            .type_call(Typing::text("y".repeat(300 * 1024), false, Sender::person()).unwrap())
            .await
            .err();
        assert!(
            matches!(
                &refused,
                Some(InputRejection::Backpressured(Input::Typed(_)))
            ),
            "{refused:?}"
        );
        let exit = ProcessExit {
            code: Some(0),
            signal: None,
            reason: None,
            at: "2026-11-10T00:00:00.000Z".into(),
        };
        harness
            .handle
            .mailbox()
            .send(AgentCommand::ProcessExited {
                run: FIRST_RUN,
                exit,
                stopped: false,
                stopped_by: None,
            })
            .await
            .unwrap();
        let cut_off = answered(typing).await.unwrap_err();
        assert_eq!(
            (cut_off.data.reason, cut_off.message.as_str()),
            (
                Reason::PartialInput,
                "Agent a1 stopped. Only part of the text was typed."
            )
        );
        assert_eq!(
            (cut_off.data.text_written, cut_off.data.enter_written),
            (Some(TextWritten::Partial), Some(false))
        );
        let waited = answered(waiting).await.unwrap_err();
        assert_eq!(
            (waited.data.reason, waited.message.as_str()),
            (Reason::Ended, "Agent a1 stopped. Nothing was typed.")
        );
        let refused = harness
            .type_call(Typing::keys(&["z".into()]).unwrap())
            .await
            .err();
        assert!(
            matches!(refused, Some(InputRejection::AgentExited)),
            "{refused:?}"
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// Matches either kind of title output, from a redraw or a live viewer update.
    fn has_title(bytes: &[u8], title: &str) -> bool {
        String::from_utf8_lossy(bytes).contains(&format!("\x1b]2;{title}\x1b\\"))
    }

    async fn next_title(changes: &mut viewers::ViewerReceiver, title: &str) {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let ViewerChange::Output(bytes) = changes.recv().await.unwrap() else {
                    continue;
                };
                if has_title(&bytes, title) {
                    return;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("viewer did not get title {title:?}"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_glyph_timer_runs_only_while_working_and_watched_even_during_output() {
        let home = home("glyph-timer");
        let mut harness = Harness::start_by_rule(
            &home,
            record(ProcessState::Running, None, 80, 24),
            b"",
            Some("claude"),
            ScreenStart::New,
        );
        harness
            .cli
            .write_all(b"\x1b]7501;?\x07\x1b]2;Title\x07\x1b]7501;state=working\x07Working")
            .unwrap();
        assert!(harness.shows("Working", Duration::from_secs(5)).await);
        assert_eq!(harness.handle.status().state, ManagedAgentState::Working);
        let one_frame = Duration::from_millis(1100);
        tokio::time::sleep(one_frame).await;
        let (snapshot, mut changes) = harness.watch_screen(1).await;
        assert!(has_title(&snapshot.redraw, "◐ Title"));

        let mut output = tokio::time::interval(Duration::from_millis(30));
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                tokio::select! {
                    _ = output.tick() => {
                        harness.cli.write_all(b"\x1b]7501;state=working\x07.").unwrap();
                    }
                    change = changes.recv() => {
                        if let ViewerChange::Output(bytes) = change.unwrap()
                            && has_title(&bytes, "◑ Title")
                        {
                            break;
                        }
                    }
                }
            }
        })
        .await
        .expect("continuous output and repeated reports leave the glyph timer armed");

        harness.send(AgentCommand::RemoveViewer { viewer: 1 }).await;
        harness.round_trip().await;
        tokio::time::sleep(one_frame).await;
        let (snapshot, mut changes) = harness.watch_screen(2).await;
        assert!(has_title(&snapshot.redraw, "◑ Title"));

        harness
            .cli
            .write_all(b"\x1b]7501;state=blocked\x07")
            .unwrap();
        next_title(&mut changes, "✳ Title").await;
        assert!(
            tokio::time::timeout(one_frame, changes.recv())
                .await
                .is_err()
        );
        harness.stop().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_resumed_run_starts_without_a_status_glyph() {
        let home = home("glyph-resume");
        let mut harness = Harness::start_by_rule(
            &home,
            record(ProcessState::Running, None, 80, 24),
            b"",
            Some("claude"),
            ScreenStart::New,
        );
        let (_, mut changes) = harness.watch_screen(1).await;
        harness
            .cli
            .write_all(b"\x1b]7501;?\x07\x1b]2;First\x07\x1b]7501;state=working\x07")
            .unwrap();
        next_title(&mut changes, "◐ First").await;

        harness.end_run(FIRST_RUN, 0).await;
        harness.prepare_restart(2, 80, 24).await;
        let (master, mut cli) = raw_terminal(80, 24);
        let resumed = harness.install(2, master).await;
        assert_eq!(resumed.state, ManagedAgentState::Starting);
        cli.write_all(b"\x1b]7501;?\x07\x1b]2;Resumed\x1b\\")
            .unwrap();
        next_title(&mut changes, "Resumed").await;

        cli.write_all(b"\x1b]7501;state=working\x07").unwrap();
        next_title(&mut changes, "◐ Resumed").await;
        harness.stop().await;
    }

    /// Returns the next status glyph the viewer receives as a prefix to `title`.
    async fn next_glyph(changes: &mut viewers::ViewerReceiver, title: &str) -> &'static str {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let ViewerChange::Output(bytes) = changes.recv().await.unwrap() else {
                    continue;
                };
                let shown = ["◐", "◑", "✳"]
                    .into_iter()
                    .find(|glyph| has_title(&bytes, &format!("{glyph} {title}")));
                if let Some(glyph) = shown {
                    return glyph;
                }
            }
        })
        .await
        .expect("the viewer should receive a window title with a status glyph")
    }

    /// Checks that when work continues after a pause in the same run, the viewer sees the last
    /// working glyph again. A resumed run starts with the first working glyph.
    #[tokio::test(flavor = "multi_thread")]
    async fn working_glyphs_continue_after_a_rest_and_start_over_in_a_resumed_run() {
        let home = home("glyph-frames");
        let mut harness = Harness::start_by_rule(
            &home,
            record(ProcessState::Running, None, 80, 24),
            b"",
            Some("claude"),
            ScreenStart::New,
        );
        let (_, mut changes) = harness.watch_screen(1).await;
        let work = |title: &str| {
            format!("\x1b]7501;?\x07\x1b]2;{title}\x07\x1b]7501;state=working\x07").into_bytes()
        };
        harness.cli.write_all(&work("Title")).unwrap();
        next_title(&mut changes, "◑ Title").await;

        // Keep track of the last working glyph until the resting glyph appears.
        harness
            .cli
            .write_all(b"\x1b]7501;state=blocked\x07")
            .unwrap();
        let mut last = "◑";
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                match next_glyph(&mut changes, "Title").await {
                    "✳" => break,
                    working => last = working,
                }
            }
        })
        .await
        .expect("the viewer should receive the resting glyph");
        harness
            .cli
            .write_all(b"\x1b]7501;state=working\x07")
            .unwrap();
        assert_eq!(next_glyph(&mut changes, "Title").await, last);
        if last != "◑" {
            next_title(&mut changes, "◑ Title").await;
        }

        harness.end_run(FIRST_RUN, 0).await;
        harness.prepare_restart(2, 80, 24).await;
        let (master, mut cli) = raw_terminal(80, 24);
        harness.install(2, master).await;
        cli.write_all(&work("Resumed")).unwrap();
        assert_eq!(next_glyph(&mut changes, "Resumed").await, "◐");
        harness.stop().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_synchronized_update_timing_out_sends_its_glyph_with_the_new_title() {
        let home = home("glyph-sync");
        let mut harness = Harness::start_by_rule(
            &home,
            record(ProcessState::Running, None, 80, 24),
            b"",
            Some("claude"),
            ScreenStart::New,
        );
        let (_, mut changes) = harness.watch_screen(1).await;
        harness.cli.write_all(b"\x1b]2;Old\x1b\\").unwrap();
        next_title(&mut changes, "Old").await;

        harness
            .cli
            .write_all(b"\x1b]7501;?\x07\x1b[?2026h\x1b]2;New\x1b\\\x1b]7501;state=idle\x07")
            .unwrap();
        next_title(&mut changes, "✳ New").await;
        harness.stop().await;
    }

    /// MSG-43. A recovered agent's input goes by the screen it recovers, here the output its CLI
    /// wrote while no daemon read the terminal: nothing waits for the CLI to draw again.
    #[tokio::test(flavor = "multi_thread")]
    async fn msg_43_a_recovered_agent_s_input_reads_the_screen_it_recovers() {
        let home = home("undrawn");
        let harness = Harness::start_by_rule(
            &home,
            record(ProcessState::Running, None, 40, 6),
            "❯ \r\n".as_bytes(),
            Some("fake"),
            |_| ScreenStart::Recovered {
                restart_size: None,
                screen: Box::new(Screen::new(40, 6, SCROLLBACK_ROWS)),
                log: None,
            },
        );
        let inspect = |harness: &Harness| {
            let commands = harness.handle.mailbox();
            async move {
                let (reply, inspected) = oneshot::channel();
                commands
                    .send(AgentCommand::Inspect { reply })
                    .await
                    .unwrap();
                inspected.await.unwrap().input
            }
        };
        assert!(harness.shows("❯", Duration::from_secs(5)).await);
        let until = Instant::now() + Duration::from_secs(5);
        while inspect(&harness).await.state != InputState::Usable && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            inspect(&harness).await.state,
            InputState::Usable,
            "the recovered screen counts"
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// MSG-43. The log can end partway through a UTF-8 character after a crash.
    /// If the terminal still holds the rest of the frame, the daemon reads it. Otherwise, the
    /// daemon closes the frame at the end of the log. In both cases, the input must be usable.
    #[tokio::test(flavor = "multi_thread")]
    async fn msg_43_a_frame_whose_end_a_crash_lost_ends_with_the_log() {
        let frame = "\x1b[?2026h\x1b[2J\x1b[H❯ \r\nready ─\x1b[1;3H\x1b[?2026l";
        let (logged, rest) = frame.as_bytes().split_at(frame.find('─').unwrap() + 1);
        for (unread, row) in [(&b""[..], "ready"), (rest, "ready ─")] {
            let home = home("cutframe");
            let mut screen = Screen::new(40, 6, SCROLLBACK_ROWS);
            screen.feed(logged);
            let harness = Harness::start_by_rule(
                &home,
                record(ProcessState::Running, None, 40, 6),
                unread,
                Some("fake"),
                |_| ScreenStart::Recovered {
                    restart_size: None,
                    screen: Box::new(screen),
                    log: None,
                },
            );
            let until = Instant::now() + Duration::from_secs(5);
            while harness.inspect().await.input.state != InputState::Usable
                && Instant::now() < until
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let input = harness.inspect().await.input;
            assert_eq!(input.state, InputState::Usable, "{row}: {}", input.evidence);
            let text = harness.text().await;
            assert!(text[1].starts_with(row), "{text:?}");
            harness.stop().await;
            std::fs::remove_dir_all(&home).unwrap();
        }
    }

    /// Reports a recovered CLI wrote while no daemon read its terminal count as it is taken back.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_recovered_agent_takes_the_reports_its_cli_wrote_while_no_daemon_read_them() {
        let home = home("pendingreports");
        let reported = b"\x1b]7501;state=blocked:kind=question\x07";
        let harness = Harness::start_after_output(
            &home,
            record(ProcessState::Running, None, 40, 6),
            reported,
            |_| ScreenStart::Recovered {
                restart_size: None,
                screen: Box::new(Screen::new(40, 6, SCROLLBACK_ROWS)),
                log: None,
            },
        );
        let state = || harness.handle.status().state;
        let until = Instant::now() + Duration::from_secs(5);
        while state() != ManagedAgentState::WaitingForYou && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(state(), ManagedAgentState::WaitingForYou);
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn input_and_exits_meant_for_an_ended_run_never_reach_the_run_that_resumes_it() {
        let home = home("runbinding");
        let harness = Harness::start(
            &home,
            record(ProcessState::Running, None, 80, 24),
            ScreenStart::New,
        );
        harness.end_run(FIRST_RUN, 1).await;
        harness.prepare_restart(2, 80, 24).await;
        assert_eq!(
            harness.handle.run(),
            2,
            "input admitted from now on is for the new run"
        );
        let installed = harness.handle.status();
        assert_eq!(
            (installed.run, installed.process, installed.exit),
            (RunId(FIRST_RUN), ProcessState::Ended, Some(exit_with(1)))
        );
        assert!(
            matches!(
                harness.type_for(2, b"early").await,
                Err(InputRejection::AgentExited)
            ),
            "the agent stays ended until its terminal is installed"
        );
        let (master, mut cli) = raw_terminal(80, 24);
        let installed = harness.install(2, master).await;
        assert_eq!(
            (
                installed.run,
                installed.pid,
                installed.process,
                installed.exit
            ),
            (RunId(2), Some(4242), ProcessState::Running, None)
        );
        assert!(
            matches!(
                harness.type_for(FIRST_RUN, b"OLD").await,
                Err(InputRejection::AgentExited)
            ),
            "input admitted for the ended run is refused"
        );
        harness.type_for(2, b"NEW").await.unwrap();
        let mut typed = [0u8; 3];
        cli.read_exact(&mut typed).unwrap();
        assert_eq!(&typed, b"NEW");
        harness
            .send(AgentCommand::ProcessExited {
                run: FIRST_RUN,
                exit: exit_with(7),
                stopped: false,
                stopped_by: None,
            })
            .await;
        harness.round_trip().await;
        assert_eq!(
            harness.handle.status().process,
            ProcessState::Running,
            "a late exit of the ended run is ignored"
        );
        harness.end_run(2, 3).await;
        assert_eq!(harness.handle.status().exit, Some(exit_with(3)));
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_that_ends_before_its_terminal_is_installed_ends_the_agent_once_it_is() {
        let home = home("earlyexit");
        let harness = Harness::start(
            &home,
            record(ProcessState::Running, None, 80, 24),
            ScreenStart::New,
        );
        harness.end_run(FIRST_RUN, 1).await;
        harness.prepare_restart(2, 80, 24).await;
        harness
            .send(AgentCommand::ProcessExited {
                run: 2,
                exit: exit_with(9),
                stopped: false,
                stopped_by: None,
            })
            .await;
        harness.round_trip().await;
        assert_eq!(
            harness.handle.status().exit,
            Some(exit_with(1)),
            "the earlier exit stands until the new run is installed"
        );
        // The CLI's side closes at once.
        let master = test_terminal(80, 24).unwrap().0;
        harness.install(2, master).await;
        let mut exit = harness.handle.exit();
        let ended = tokio::time::timeout(
            Duration::from_secs(5),
            exit.wait_for(|exit| exit.as_ref().is_some_and(|exit| exit.code == Some(9))),
        )
        .await;
        assert!(ended.is_ok(), "the new run's exit is recorded");
        let status = harness.handle.status();
        assert_eq!(
            (status.run, status.process, status.exit),
            (RunId(2), ProcessState::Ended, Some(exit_with(9)))
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_resumed_run_starts_at_the_caller_s_size_and_a_crash_recovers_it_at_that_size() {
        let home = home("restartsize");
        let mut harness = Harness::start(
            &home,
            record(ProcessState::Running, None, 10, 6),
            ScreenStart::New,
        );
        harness.cli.write_all(b"\x1b[?1049h\x1b[?2004hold").unwrap();
        assert!(harness.shows("old", Duration::from_secs(5)).await);
        harness.end_run(FIRST_RUN, 0).await;
        harness.prepare_restart(2, 20, 6).await;
        let (master, mut cli) = raw_terminal(10, 6);
        harness.install(2, master).await;
        assert_eq!(
            cli.size(),
            (20, 6),
            "the new run's terminal has the caller's size"
        );
        cli.write_all(b"\x1b[1;17HX").unwrap();
        assert!(harness.shows("X", Duration::from_secs(5)).await);
        let live = harness.text().await;
        assert!(
            live.iter()
                .any(|line| line == &format!("{}X", " ".repeat(16))),
            "{live:?}"
        );
        assert!(
            !live.iter().any(|line| line.contains("old")),
            "the ended run's alternate screen is left"
        );
        let (recovered, size) = harness.recovered_from_copy();
        assert_eq!(
            (recovered, size),
            (live, (20, 6)),
            "the log recovers the reset, the size, and the new run's output"
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn viewers_get_the_ended_run_before_the_next_and_one_that_never_reads_is_dropped() {
        let home = home("restartviewers");
        // The ended run's last screen is redrawn in more bytes than any read of output takes, so a
        // viewer that fell behind holds more than its budget once it has the ended run's end,
        // whatever sizes the terminal's reads had.
        let (cols, rows) = (300, 240);
        let mut harness = Harness::start(
            &home,
            record(ProcessState::Running, None, cols, rows),
            ScreenStart::New,
        );
        let add = |viewer: u64| {
            let (tx, rx) = viewer_channel();
            let (reply, snapshot) = oneshot::channel();
            (
                AgentCommand::AddViewer {
                    viewer,
                    tx,
                    keep_scrollback: false,
                    include_scrollback: false,
                    reply,
                },
                rx,
                snapshot,
            )
        };
        let (command, mut reader, snapshot) = add(1);
        harness.send(command).await;
        snapshot.await.unwrap();
        let (command, mut never, snapshot) = add(2);
        harness.send(command).await;
        snapshot.await.unwrap();
        // Both viewers fall behind.
        let flood = vec![b'x'; 3 * VIEWER_BUDGET];
        harness.cli.write_all(&flood).unwrap();
        harness.cli.write_all(b"\r\nLAST LINE").unwrap();
        assert!(harness.shows("LAST LINE", Duration::from_secs(10)).await);
        harness.end_run(FIRST_RUN, 5).await;
        harness.prepare_restart(2, 80, 24).await;
        // Installing the replacement finishes the old viewers' frame. The CLI's side closes at
        // once.
        let master = test_terminal(80, 24).unwrap().0;
        harness.install(2, master).await;
        // What the viewer reads, each redraw with its size. Reading makes room, so the next run's
        // screen can come while it reads.
        let mut kinds = Vec::new();
        let (mut redrawn, mut last_redraw) = (Vec::new(), Vec::new());
        while let Ok(Some(change)) =
            tokio::time::timeout(Duration::from_millis(100), reader.recv()).await
        {
            match change {
                ViewerChange::Redraw { bytes, cols, rows } => {
                    kinds.push(format!("redraw {cols}x{rows}"));
                    redrawn = bytes;
                }
                ViewerChange::Output(_) => kinds.push("output".to_string()),
                ViewerChange::Activity(_) => panic!("the viewer did not request activity"),
                ViewerChange::Exit(exit) => {
                    assert_eq!(exit, exit_with(5));
                    kinds.push("exit".to_string());
                    last_redraw = std::mem::take(&mut redrawn);
                }
                ViewerChange::Removed => kinds.push("removed".to_string()),
            }
        }
        let exit = kinds
            .iter()
            .position(|kind| kind == "exit")
            .unwrap_or_else(|| panic!("the ended run's exit: {kinds:?}"));
        let ended = [format!("redraw {cols}x{rows}"), "exit".to_string()];
        assert_eq!(
            kinds[exit.saturating_sub(1)..=exit],
            ended,
            "the ended run's last screen and exit come before anything of the next run: {kinds:?}"
        );
        assert!(
            kinds[exit + 1..].iter().all(|kind| kind == "redraw 80x24"),
            "only the next run's screen follows: {kinds:?}"
        );
        assert!(
            last_redraw.len() > terminal::MAX_READ_BYTES,
            "the last screen takes more bytes than a read"
        );
        assert!(String::from_utf8_lossy(&last_redraw).contains("LAST LINE"));
        harness.end_run(2, 6).await;
        // The viewer that never read still holds the first run's end beyond its budget: it is
        // dropped, not grown.
        let stalled = never.stalled();
        harness.prepare_restart(3, 80, 24).await;
        let (master, _cli) = raw_terminal(80, 24);
        harness.install(3, master).await;
        tokio::time::timeout(Duration::from_secs(5), stalled)
            .await
            .expect("the stalled viewer's client is disconnected");
        let mut stalled_bytes = 0;
        while let Ok(Some(change)) =
            tokio::time::timeout(Duration::from_millis(100), never.recv()).await
        {
            stalled_bytes += viewer_bytes(&change);
        }
        assert!(stalled_bytes <= VIEWER_BUDGET + last_redraw.len());
        // The viewer that read stays. Where it had read all of the second run before that run
        // ended, the run's exit came to it at once, before the third run's screen.
        assert!(
            tokio::time::timeout(Duration::from_millis(20), reader.stalled())
                .await
                .is_err(),
            "the viewer that read stays"
        );
        let next = tokio::time::timeout(Duration::from_secs(5), reader.recv()).await;
        let changes = matches!(
            next,
            Ok(Some(
                ViewerChange::Redraw { .. } | ViewerChange::Output(_) | ViewerChange::Exit(_)
            ))
        );
        assert!(
            changes,
            "the viewer that read gets the runs' changes: {next:?}"
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A viewer that is behind receives a redraw once it has room, even without further output.
    /// Any missed exit follows the redraw.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_viewer_behind_gets_a_redraw_before_the_exit() {
        let home = home("viewerbehind");
        let mut harness = Harness::start(
            &home,
            record(ProcessState::Running, None, 80, 24),
            ScreenStart::New,
        );
        let (tx, mut feed) = viewer_channel();
        let (reply, snapshot) = oneshot::channel();
        harness
            .send(AgentCommand::AttachViewer {
                viewer: 1,
                name: Some("terminal one".into()),
                attachment: None,
                allow_ended: false,
                report_activity: false,
                size: None,
                tx,
                keep_scrollback: false,
                include_scrollback: false,
                reply,
            })
            .await;
        assert_eq!(snapshot.await.unwrap().process, ProcessState::Running);
        let (reply, inspection) = oneshot::channel();
        harness.send(AgentCommand::Inspect { reply }).await;
        assert_eq!(inspection.await.unwrap().viewers, ["terminal one"]);
        harness
            .cli
            .write_all(&vec![b'x'; 3 * VIEWER_BUDGET])
            .unwrap();
        harness.cli.write_all(b"\r\nLAST LINE").unwrap();
        assert!(harness.shows("LAST LINE", Duration::from_secs(10)).await);
        harness.end_run(FIRST_RUN, 0).await;
        let mut incremental = 0;
        let mut redrawn = false;
        loop {
            let change = tokio::time::timeout(Duration::from_secs(5), feed.recv())
                .await
                .unwrap()
                .unwrap();
            match change {
                ViewerChange::Output(bytes) => incremental += bytes.len(),
                ViewerChange::Activity(_) => panic!("the viewer did not request activity"),
                ViewerChange::Redraw { bytes, .. } => {
                    assert!(String::from_utf8_lossy(&bytes).contains("LAST LINE"));
                    redrawn = true;
                }
                ViewerChange::Exit(exit) => {
                    assert!(redrawn, "the redraw precedes the missed exit");
                    assert_eq!(exit, exit_with(0));
                    break;
                }
                ViewerChange::Removed => panic!("the viewer stays connected"),
            }
        }
        assert!(
            incremental > 0 && incremental <= VIEWER_BUDGET,
            "incremental output stays within the viewer budget"
        );
        assert!(
            tokio::time::timeout(Duration::from_secs(1), feed.recv())
                .await
                .expect("the watch closes")
                .is_none(),
            "Attach ends with the run"
        );
        harness.stop().await;
    }

    /// A daemon that recovers a run its Facade Framework server connected to long ago waits the
    /// start's bound from the recovery for the server to connect to it.
    #[tokio::test]
    async fn a_recovered_run_waits_for_its_server_from_the_recovery() {
        let home = home("toolsrecovered");
        let long_ago = Instant::now()
            .checked_sub(START_TIMEOUT * 2)
            .expect("a clock that has run two minutes");
        let (handle, _cli) =
            recovered_tools_run(&home, Kept::new_run(ToolsGiven::Injected), false, long_ago);
        assert_eq!(handle.status().tools_state, ToolsState::Connecting);
        remove_actor(&handle).await;
    }

    /// START-71: A recovered relay's last reading is held only when the keeper started the stop.
    #[tokio::test]
    async fn start_71_a_recovered_run_uses_the_keepers_stop_evidence() {
        for keeper_stopping in [false, true] {
            let home = home("recovered-stop-tools");
            let mut kept = Kept::new_run(ToolsGiven::Injected);
            kept.stopped = true;
            let (handle, _cli) = recovered_tools_run(&home, kept, keeper_stopping, Instant::now());
            assert_eq!(handle.status().tools_state, ToolsState::Connecting);
            let relay = handle.tools_connected();
            drop(relay);
            assert_eq!(handle.holds_tools_to_the_end(), keeper_stopping);
            remove_actor(&handle).await;
        }
    }

    fn recovered_tools_run(
        home: &Path,
        kept: Kept,
        keeper_stopping: bool,
        started: Instant,
    ) -> (AgentHandle, TestCli) {
        let (master, cli) = test_terminal(80, 24).unwrap();
        let dir = home.join("screens").join("a1");
        let (tx, rx) = mpsc::channel(MAX_QUEUED_COMMANDS);
        let state = StateStart {
            folder: dir.clone(),
            kept,
            keeper_stopping,
            started,
            process: None,
            start_slot: None,
        };
        let screen = ScreenStart::Recovered {
            restart_size: None,
            screen: Box::new(Screen::new(80, 24, SCROLLBACK_ROWS)),
            log: None,
        };
        let messages = messages().0;
        let start = ActorStart {
            colors: TerminalColors::default(),
            id: "a1".into(),
            status: record(ProcessState::Running, None, 80, 24),
            master: Some(master),
            screen,
            untouched_input: false,
            rule: None,
            captures: false,
            allow_auto_answer: false,
            launch_command: None,
            deliveries: messages.delivery_handle(),
            state,
        };
        (
            spawn(start, rx, tx, Reporter::new(RunId(FIRST_RUN)).0).unwrap(),
            cli,
        )
    }

    async fn remove_actor(handle: &AgentHandle) {
        let (reply, removed) = oneshot::channel();
        handle
            .mailbox()
            .send(AgentCommand::Remove { reply })
            .await
            .unwrap();
        removed.await.unwrap();
    }

    /// An agent that ends says so in its record before anything that waits on the run learns it: a
    /// start prompt that waited for the CLI's tools fails as ended only once the record shows the
    /// run ended and its tools unavailable, so that the result the prompt writes says so. Here a
    /// reader holds the record while the run ends: the prompt learns nothing until it lets go.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_ended_run_is_in_its_record_before_its_waiting_prompt_learns_it_ended() {
        let home = home("endedorder");
        let harness = claude(&home, false);
        let (ready, mut started) = oneshot::channel();
        harness
            .send(AgentCommand::AwaitPrompt {
                text: "fix it".into(),
                ready,
            })
            .await;
        // The actor has taken the command and its start's work is done: it waits for the next one,
        // the record free.
        let (reply, inspected) = oneshot::channel();
        harness.send(AgentCommand::Inspect { reply }).await;
        assert_eq!(
            inspected.await.unwrap().status.tools_state,
            ToolsState::Connecting
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
        // Exercise record-before-notification ordering by holding the shared leaf lock.
        let (shared, (locked, holding), (release, released)) = (
            harness.handle.shared.clone(),
            std::sync::mpsc::channel(),
            std::sync::mpsc::channel::<()>(),
        );
        let reader = std::thread::spawn(move || {
            let _held = shared.record.lock().unwrap();
            locked.send(()).unwrap();
            let _ = released.recv();
        });
        holding.recv().unwrap();
        harness
            .send(AgentCommand::ProcessExited {
                run: FIRST_RUN,
                exit: exit_with(0),
                stopped: false,
                stopped_by: None,
            })
            .await;
        let early = tokio::time::timeout(Duration::from_millis(500), &mut started).await;
        assert!(
            early.is_err(),
            "the prompt learned the run ended before its record said so"
        );
        release.send(()).unwrap();
        reader.join().unwrap();
        let learned = tokio::time::timeout(Duration::from_secs(5), &mut started)
            .await
            .expect("the prompt learns it once the record says so");
        assert!(learned.is_err(), "a run that ended takes no prompt");
        let status = harness.handle.status();
        let ended = (
            ProcessState::Ended,
            ToolsState::Unavailable,
            Some(facade_base::model::agent::ToolsReason::Ended),
        );
        let shown = (status.process, status.tools_state, status.tools_reason);
        assert_eq!(shown, ended);
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A message the typist is typing, its paste begun, fails as ended only once the agent's record
    /// shows the run ended, as a waiting start prompt does. Here a reader holds the record while
    /// the run ends: the message learns nothing until it lets go.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_ended_run_is_in_its_record_before_a_message_being_typed_learns_it_ended() {
        let home = home("endedtyping");
        let mut harness = Harness::start_by_rule(
            &home,
            record(ProcessState::Running, None, 40, 6),
            b"\x1b]7501;state=idle\x07\x1b[?2004hready\r\n\xe2\x9d\xaf ",
            Some("fake"),
            ScreenStart::New,
        );
        let (kept, mut settled) = post_new(&harness.messages, message(0, "a1"));
        let said = Submission {
            text: "a message".into(),
            sender: Sender::person(),
        };
        let typing = MessageTyping::new(
            "a message".into(),
            number(&kept),
            Instant::now() + Duration::from_secs(30),
            said,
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
        harness.cli_reads_header("a message");
        harness.cli.write_all(b"a").unwrap();
        let body = b"\x1b[200~ message \x1b[201~";
        assert_eq!(harness.cli_reads(body.len()), body);
        // The CLI does not draw the draft: the typist waits for it, the message being typed. The
        // actor waits for its next command.
        harness.round_trip().await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        // Exercise record-before-notification ordering by holding the shared leaf lock.
        let (shared, (locked, holding), (release, released)) = (
            harness.handle.shared.clone(),
            std::sync::mpsc::channel(),
            std::sync::mpsc::channel::<()>(),
        );
        let reader = std::thread::spawn(move || {
            let _held = shared.record.lock().unwrap();
            locked.send(()).unwrap();
            let _ = released.recv();
        });
        holding.recv().unwrap();
        harness
            .send(AgentCommand::ProcessExited {
                run: FIRST_RUN,
                exit: exit_with(0),
                stopped: false,
                stopped_by: None,
            })
            .await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(
            settled.borrow().is_none(),
            "the message learned the run ended before its record said so"
        );
        release.send(()).unwrap();
        reader.join().unwrap();
        tokio::time::timeout(Duration::from_secs(5), settled.wait_for(Option::is_some))
            .await
            .expect("the message learns it once the record says so")
            .unwrap();
        let Some(Settled::Kept(message)) = settled.borrow().clone() else {
            panic!("the message is kept")
        };
        let failed = (
            facade_base::model::message::DeliveryStatus::Failure,
            Some(facade_base::model::message::DeliveryFailure::Ended),
        );
        assert_eq!((message.delivery.status, message.delivery.reason), failed);
        let status = harness.handle.status();
        assert_eq!(
            (status.process, status.exit.is_some()),
            (ProcessState::Ended, true)
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    // The existing viewer queue budget, checked through its receiving interface.
    const VIEWER_BUDGET: usize = 1024 * 1024;

    fn viewer_bytes(change: &ViewerChange) -> usize {
        match change {
            ViewerChange::Output(bytes) => bytes.len(),
            ViewerChange::Redraw { bytes, .. } => bytes.len(),
            ViewerChange::Activity(_) | ViewerChange::Exit(_) | ViewerChange::Removed => 0,
        }
    }

    /// Checks the agent card as Claude Code exits after manual or automatic input.
    mod claude_exit {
        use super::*;
        use crate::runtime::agent::viewers::viewer_channel;

        /// Claude Code 2.1.337 on Windows at 120×30, from its start until its process ends after
        /// `/exit`: three runs exited from Idle, and one after a turn that finished while nobody
        /// watched. The work folder's name and the session ID are replaced with neutral text of the
        /// same length.
        const EXITS: [(&str, &[u8]); 4] = [
            (
                "exit-1",
                include_bytes!(
                    "../../../../../drivers/tests/cases/claude/agent/claude-2.1.337-win32-exit-1.log"
                ),
            ),
            (
                "exit-2",
                include_bytes!(
                    "../../../../../drivers/tests/cases/claude/agent/claude-2.1.337-win32-exit-2.log"
                ),
            ),
            (
                "exit-3",
                include_bytes!(
                    "../../../../../drivers/tests/cases/claude/agent/claude-2.1.337-win32-exit-3.log"
                ),
            ),
            (
                "exit-after-turn",
                include_bytes!(
                    "../../../../../drivers/tests/cases/claude/agent/claude-2.1.337-win32-exit-after-turn.log"
                ),
            ),
        ];

        /// Whether `record` carries a `state=<state>` report.
        fn carries(record: &[u8], state: &str) -> bool {
            let report = format!("\x1b]7501;state={state}");
            record
                .windows(report.len())
                .any(|bytes| bytes == report.as_bytes())
        }

        /// The record that carries the first `state=<state>` report at or after record `from`.
        fn report(records: &[&[u8]], from: usize, state: &str) -> usize {
            (from..records.len())
                .find(|&at| carries(records[at], state))
                .unwrap_or_else(|| panic!("a {state} report from record {from}"))
        }

        /// Plays `records` as reads of the actor's loop: each one's answers to the CLI's questions
        /// are written, and the turn ends with the state recorded.
        async fn replay(actor: &mut Actor, cli: &mut TestCli, records: &[&[u8]]) {
            for &record in records {
                let event = actor.terminal.replay_read(record);
                actor.take_terminal(event);
                read_queued_input(actor, cli).await;
                actor.release_held();
                if actor.state_changed {
                    actor.publish_state();
                }
            }
        }

        /// The time passes on the actor's clock, and the actor reads its state again.
        async fn pass(actor: &mut Actor, time: Duration) {
            tokio::time::pause();
            tokio::time::advance(time).await;
            tokio::time::resume();
            actor.state_changed = true;
            actor.publish_state();
        }

        /// The state the `agents` topic carries now, where the actor reported a change since the
        /// last call.
        fn sent(actor: &Actor, changes: &mut Events) -> Option<ManagedAgentState> {
            published(actor, changes).map(|status| status.state)
        }

        /// A person's terminal attaches to the agent, as the editor's terminal and `facade attach`
        /// do.
        async fn attach(actor: &mut Actor) -> impl Sized + use<> {
            let (tx, receiver) = viewer_channel();
            let (reply, snapshot) = oneshot::channel();
            actor
                .add_viewer(ViewerRequest {
                    viewer: 1,
                    kind: ViewKind::Test,
                    size: None,
                    tx,
                    keep_scrollback: false,
                    include_scrollback: false,
                    reply,
                })
                .await;
            (receiver, snapshot)
        }

        /// The person presses Enter in the attached terminal, and the actor writes it.
        async fn person_enters(actor: &mut Actor, cli: &mut TestCli) {
            actor
                .take_input(Input::Raw(b"\r".to_vec()), actor.run)
                .unwrap();
            actor.let_enter_go();
            write_input(actor).await;
            actor.take_terminal(TerminalEvent::Wrote);
            expect_cli_input(cli, b"\r");
        }

        /// Facade types `typing`, as `agent.type` does, and its `bytes` reach the CLI.
        async fn facade_types(actor: &mut Actor, cli: &mut TestCli, typing: Typing, bytes: &[u8]) {
            let (typing, mut answer) = typing.with_answer();
            actor.take_input(Input::Typed(typing), actor.run).unwrap();
            let mut written = Vec::new();
            for _ in 0..400 {
                actor.type_next();
                written.extend(read_queued_input(actor, cli).await);
                if answer.try_recv().is_ok() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(
                written,
                bytes,
                "Facade typed {:?}",
                String::from_utf8_lossy(bytes)
            );
        }

        /// The CLI's process ends with exit code 0.
        async fn exits(actor: &mut Actor) {
            let exit = ProcessExit {
                code: Some(0),
                signal: None,
                reason: None,
                at: "2026-12-07T09:07:11.612Z".into(),
            };
            let ended = AgentCommand::ProcessExited {
                run: actor.run,
                exit,
                stopped: false,
                stopped_by: None,
            };
            assert!(actor.take_command(ended).await);
        }

        fn command_line() -> Sender {
            Sender {
                from: "command_line".into(),
                from_name: None,
            }
        }

        /// A Claude run played from `records` up to its first Idle, with Idle on the `agents`
        /// topic. Returns the record after it, and the messages the run delivers.
        async fn at_idle(
            name: &str,
            records: &[&'static [u8]],
        ) -> (Actor, TestCli, Events, usize, Arc<Messages>) {
            let home = facade_base::test_support::TestFolder::new(&format!("claude-{name}"));
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor_sized(&home, &messages, "claude", 120, 30).await;
            let mut changes = reports(&mut actor);
            let idle = report(records, 0, "idle");
            replay(&mut actor, &mut cli, &records[..=idle]).await;
            actor.publish_now();
            assert_eq!(
                sent(&actor, &mut changes),
                Some(ManagedAgentState::Idle),
                "{name}"
            );
            (actor, cli, changes, idle + 1, messages)
        }

        /// The turn in `records` from `next` through its `done` report, if there is one before the
        /// exit: the command line's message, finished while nobody watched, with Just finished on
        /// the `agents` topic. Returns the record after it.
        async fn turn_done_unwatched(
            actor: &mut Actor,
            cli: &mut TestCli,
            changes: &mut Events,
            records: &[&[u8]],
            next: usize,
        ) -> usize {
            let Some(done) = (next..records.len()).find(|&at| carries(records[at], "done")) else {
                return next;
            };
            // As the typist does once Claude takes the command line's message.
            actor.state.said(Submission {
                text: "What is 1+1? Reply with the number only.".into(),
                sender: command_line(),
            });
            replay(actor, cli, &records[next..=done]).await;
            // Working stays published for two seconds after it stops (MSG-48).
            pass(actor, Duration::from_secs(2)).await;
            actor.publish_now();
            assert_eq!(sent(actor, changes), Some(ManagedAgentState::JustDone));
            done + 1
        }

        /// Who types a key.
        #[derive(Clone, Copy)]
        enum Keys {
            /// A person, in an attached terminal.
            Person,
            /// Facade, as `agent.type` does.
            Facade,
        }

        /// The state the card shows before `/exit`, and what the `agents` topic carries after
        /// `/exit` is typed by `text` and its Enter pressed by `enter`, and Claude exits. Claude's
        /// Working report for `/exit` and its withdrawal reach the actor within one publication, as
        /// on Windows, where the card never showed that Working.
        async fn exit_typed(
            name: &str,
            log: &'static [u8],
            text: Keys,
            enter: Keys,
        ) -> (ManagedAgentState, Vec<ManagedAgentState>) {
            let records = recorded_output(log);
            let (mut actor, mut cli, mut changes, idle, _) = at_idle(name, &records).await;
            let next =
                turn_done_unwatched(&mut actor, &mut cli, &mut changes, &records, idle).await;
            let shown = if next == idle {
                ManagedAgentState::Idle
            } else {
                ManagedAgentState::JustDone
            };
            let _terminal = attach(&mut actor).await;
            match text {
                Keys::Person => write_person_bytes(&mut actor, &mut cli, b"/exit").await,
                Keys::Facade => {
                    let typing = Typing::text("/exit".into(), false, command_line()).unwrap();
                    facade_types(&mut actor, &mut cli, typing, b"\x1b[200~/exit\x1b[201~").await;
                }
            }
            let working = report(&records, next, "working");
            replay(&mut actor, &mut cli, &records[next..working]).await;
            match enter {
                Keys::Person => person_enters(&mut actor, &mut cli).await,
                Keys::Facade => {
                    let typing = Typing::keys(&["Enter".into()]).unwrap();
                    facade_types(&mut actor, &mut cli, typing, b"\r").await;
                }
            }
            replay(&mut actor, &mut cli, &records[working..]).await;
            (shown, exited(&mut actor, &mut changes).await)
        }

        /// The states the `agents` topic carries as the last change before the CLI's exit goes out,
        /// and then the exit.
        async fn exited(actor: &mut Actor, changes: &mut Events) -> Vec<ManagedAgentState> {
            actor.publish_now();
            let before = sent(actor, changes);
            exits(actor).await;
            before.into_iter().chain(sent(actor, changes)).collect()
        }

        // MSG-48. A person typed /exit in Claude's terminal. Claude reported Working for it,
        // withdrew the report and exited, and the card showed `Status unavailable` before the agent
        // ended: the hold compared the Working recorded, which the card had not shown. The card
        // keeps its state instead.
        #[tokio::test]
        async fn msg_48_claude_keeps_its_card_through_a_persons_exit() {
            let mut wrong = Vec::new();
            for (name, log) in EXITS {
                let (shown, sent) = exit_typed(name, log, Keys::Person, Keys::Person).await;
                let kept = sent.split_last().is_some_and(|(last, before)| {
                    *last == ManagedAgentState::Ended && before.iter().all(|state| *state == shown)
                });
                if !kept {
                    wrong.push(format!("{name}: {shown:?} then {sent:?}"));
                }
            }
            assert!(wrong.is_empty(), "{wrong:#?}");
        }

        // MSG-48. With no key from a person, the hold compares the recorded state as before: Facade
        // types /exit, and the Working Claude reports for it ends the hold.
        #[tokio::test]
        async fn msg_48_claude_exiting_from_facade_typing_is_published_as_before() {
            let (_, log) = EXITS[1];
            let (_, sent) = exit_typed("facade-exit", log, Keys::Facade, Keys::Facade).await;
            assert_eq!(sent, [ManagedAgentState::Unknown, ManagedAgentState::Ended]);
        }

        // MSG-48. Once Facade types after a person's keys, the hold compares the recorded state
        // again: the person types /exit, Facade presses Enter, and Unknown is published as before.
        #[tokio::test]
        async fn msg_48_facade_typing_after_a_persons_keys_compares_the_recorded_state_again() {
            let (_, log) = EXITS[1];
            let (_, sent) = exit_typed("person-then-facade", log, Keys::Person, Keys::Facade).await;
            assert_eq!(sent, [ManagedAgentState::Unknown, ManagedAgentState::Ended]);
        }

        // MSG-48. A typist step that writes nothing is not Facade typing: a message arrives as
        // Claude exits after a person's /exit, its input already gone, and the typist looks at the
        // input and writes nothing. The card keeps its state.
        #[tokio::test]
        async fn msg_48_a_typist_step_that_writes_nothing_is_not_facade_typing() {
            let mut wrong = Vec::new();
            for (name, log) in EXITS {
                let records = recorded_output(log);
                let (mut actor, mut cli, mut changes, idle, messages) =
                    at_idle(name, &records).await;
                let next =
                    turn_done_unwatched(&mut actor, &mut cli, &mut changes, &records, idle).await;
                let shown = if next == idle {
                    ManagedAgentState::Idle
                } else {
                    ManagedAgentState::JustDone
                };
                let _terminal = attach(&mut actor).await;
                write_person_bytes(&mut actor, &mut cli, b"/exit").await;
                let working = report(&records, next, "working");
                replay(&mut actor, &mut cli, &records[next..working]).await;
                person_enters(&mut actor, &mut cli).await;
                let clear = report(&records, working, "clear");
                replay(&mut actor, &mut cli, &records[working..clear]).await;
                let written = actor.terminal.written();
                let deadline = Instant::now() + Duration::from_secs(20);
                let _settled = receive_delivery(&mut actor, &messages, deadline, "a message");
                assert!(actor.typist.reads_input(), "{name}: the message waits");
                replay(&mut actor, &mut cli, &records[clear..]).await;
                assert!(
                    actor.pending_delivery.is_none() && actor.terminal.written() == written,
                    "{name}: the typist wrote nothing"
                );
                let sent = exited(&mut actor, &mut changes).await;
                let kept = sent.split_last().is_some_and(|(last, before)| {
                    *last == ManagedAgentState::Ended && before.iter().all(|state| *state == shown)
                });
                if !kept {
                    wrong.push(format!("{name}: {shown:?} then {sent:?}"));
                }
            }
            assert!(wrong.is_empty(), "{wrong:#?}");
        }

        // MSG-48. After a person's keys the hold still stands in only for Unknown: the Working
        // Claude reports for the person's prompt is published, not kept as Idle.
        #[tokio::test]
        async fn msg_48_claude_working_on_a_persons_prompt_is_published() {
            let records = recorded_output(EXITS[1].1);
            let (mut actor, mut cli, mut changes, next, _) =
                at_idle("person-prompt", &records).await;
            let _terminal = attach(&mut actor).await;
            write_person_bytes(&mut actor, &mut cli, b"What is 1+1?").await;
            person_enters(&mut actor, &mut cli).await;
            let working = report(&records, next, "working");
            replay(&mut actor, &mut cli, &records[working..=working]).await;
            actor.publish_now();
            assert_eq!(sent(&actor, &mut changes), Some(ManagedAgentState::Working));
        }

        // MSG-48. After a person's keys the recorded state still counts: Claude's turn on the
        // person's prompt ended, and its Idle was recorded but not yet sent, with the card still at
        // Working, when the reading fell to Unknown. The hold keeps that Idle, as it did before a
        // person's keys counted.
        #[tokio::test]
        async fn msg_48_an_idle_not_yet_sent_still_holds_after_a_persons_keys() {
            let (name, log) = EXITS[3];
            let records = recorded_output(log);
            let (mut actor, mut cli, mut changes, next, _) = at_idle(name, &records).await;
            let _terminal = attach(&mut actor).await;
            write_person_bytes(&mut actor, &mut cli, b"What is 1+1?").await;
            person_enters(&mut actor, &mut cli).await;
            let working = report(&records, next, "working");
            replay(&mut actor, &mut cli, &records[next..=working]).await;
            actor.publish_now();
            assert_eq!(sent(&actor, &mut changes), Some(ManagedAgentState::Working));
            let done = report(&records, working, "done");
            replay(&mut actor, &mut cli, &records[working + 1..=done]).await;
            // Working stays for two seconds after it stops (MSG-48). Then Idle is recorded, and the
            // card still shows Working.
            pass(&mut actor, Duration::from_secs(2)).await;
            {
                let record = actor.links.shared.record.lock().unwrap();
                assert_eq!(
                    (record.status.state, record.sent.0),
                    (ManagedAgentState::Idle, ManagedAgentState::Working)
                );
            }
            assert!(sent(&actor, &mut changes).is_none());
            let clear = report(&records, done, "clear");
            replay(&mut actor, &mut cli, &records[clear..=clear]).await;
            actor.publish_now();
            assert_eq!(sent(&actor, &mut changes), Some(ManagedAgentState::Idle));
            // The reading was Unknown: it is published once the two seconds pass.
            pass(&mut actor, Duration::from_secs(2)).await;
            actor.publish_now();
            assert_eq!(sent(&actor, &mut changes), Some(ManagedAgentState::Unknown));
        }
    }
}
