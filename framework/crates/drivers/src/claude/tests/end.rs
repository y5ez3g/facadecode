//! Claude Code's exit on its recorded screens. The kernel runs these tests where it ends a run.

#![cfg(test)]

use super::*;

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
            include_bytes!("../cases/agent/claude-2.1.337-win32-exit-1.log"),
        ),
        (
            "exit-2",
            include_bytes!("../cases/agent/claude-2.1.337-win32-exit-2.log"),
        ),
        (
            "exit-3",
            include_bytes!("../cases/agent/claude-2.1.337-win32-exit-3.log"),
        ),
        (
            "exit-after-turn",
            include_bytes!("../cases/agent/claude-2.1.337-win32-exit-after-turn.log"),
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
            feed(actor, Record::Output(record));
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
        let next = turn_done_unwatched(&mut actor, &mut cli, &mut changes, &records, idle).await;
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
            let (mut actor, mut cli, mut changes, idle, messages) = at_idle(name, &records).await;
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
        let (mut actor, mut cli, mut changes, next, _) = at_idle("person-prompt", &records).await;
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
