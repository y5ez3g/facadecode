//! Messages typed into Claude Code over its recorded screens. The kernel runs these tests where it
//! delivers messages.

#![cfg(test)]

use super::*;

/// Checks that a partial redraw after Enter cannot trigger a second paste in Claude Code.
mod claude_queued_m373 {
    use super::*;

    const M373: &str = "📨 Message m373 from flower-1a250d49ac5-5026-seat-063 (a84@build-test-machine)\n\
        FLOWER flower-1a250d49ac5-5026 6";

    /// Claude Code 2.1.337 on macOS, busy, taking m373 into its queue twice: twelve reads
    /// recorded in a 120×30 terminal. The fourth after the draft ends at the pseudo-terminal's
    /// 1024 bytes, with the cursor still behind the hint that the next read parks it before.
    /// The host name is replaced with text of the same width.
    const RECORDED: &[u8] = include_bytes!("../cases/agent/claude-queued-m373.log");

    /// The read that ends inside the frame.
    const HALF_FRAME: usize = 4;

    /// The empty input box that the recorded reads redraw.
    fn empty_box() -> String {
        let rule = "─".repeat(120);
        format!(
            "\x1b[?25l\x1b[?2004h\x1b[27;1H{rule}\x1b[28;1H❯\u{a0}\x1b[7m \x1b[27m\x1b[29;1H{rule}\x1b[28;3H"
        )
    }

    async fn collect_writes(actor: &mut Actor, cli: &mut TestCli, writes: &mut Vec<Vec<u8>>) {
        while let Some(intent) = &actor.pending_delivery {
            let write = intent.write.clone();
            issue_delivery(actor).await;
            expect_cli_input(cli, &write);
            writes.push(write);
        }
    }

    // FW-325. A busy CLI queues the message and draws its hint; a read that ends inside that
    // frame must not make Facade erase the box and send the message again.
    async fn start_m373(
        home: &Path,
        messages: &Messages,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (mut actor, mut cli) = test_actor_sized(home, messages, "claude", 120, 30).await;
        read_output(&mut actor, &mut cli, empty_box().as_bytes()).await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

        let (kept, settled) = post_new(messages, message(0, "a1"));
        actor
            .take_input(
                Input::Message(MessageTyping::new(
                    M373.into(),
                    number(&kept),
                    Instant::now() + Duration::from_secs(20),
                    Submission {
                        text: M373.into(),
                        sender: Sender::person(),
                    },
                )),
                actor.run,
            )
            .unwrap();
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, "\x1b[200~📨\x1b[201~".as_bytes());
        read_output(&mut actor, &mut cli, "\x1b[28;3H📨".as_bytes()).await;
        // The rest of the message goes once the symbol's rows are still (MSG-33).
        until_offered(&mut actor).await;
        (actor, cli, settled)
    }

    #[tokio::test]
    async fn a_half_drawn_frame_after_enter_sends_the_message_once() {
        let paste = format!(
            "\x1b[200~{} \x1b[201~",
            M373.strip_prefix('📨').unwrap().replace('\n', "\r")
        )
        .into_bytes();
        // The read after the half frame can come before or after what Facade wrote on that
        // frame.
        for next_read_waits in [true, false] {
            let home = facade_base::test_support::TestFolder::new("claude-queued-m373");
            let (messages, _) = messages();
            let (mut actor, mut cli, settled) = start_m373(&home, &messages).await;
            let mut writes = Vec::new();
            collect_writes(&mut actor, &mut cli, &mut writes).await;
            for (read, record) in recorded_output(RECORDED).into_iter().enumerate() {
                feed(&mut actor, Record::Output(record));
                if read == 2 {
                    advance_delivery(&mut actor, 200).await;
                }
                if !(next_read_waits && read == HALF_FRAME) {
                    collect_writes(&mut actor, &mut cli, &mut writes).await;
                }
            }

            assert_eq!(
                writes,
                [paste.clone(), b"\r".to_vec()],
                "next read waits: {next_read_waits}"
            );
            advance_delivery(&mut actor, 200).await;
            assert!(was_delivered(&settled));
        }
    }

    /// `bytes` as Claude Code draws them in a terminal without focus: no cursor of its own, and
    /// its hint dim from the first letter. Made from the recording; no unfocused terminal was
    /// recorded.
    fn unfocused(bytes: &[u8]) -> Vec<u8> {
        let replace = |bytes: Vec<u8>, from: &[u8], to: &[u8]| {
            let (mut out, mut at) = (Vec::new(), 0);
            while at < bytes.len() {
                if bytes[at..].starts_with(from) {
                    out.extend_from_slice(to);
                    at += from.len();
                } else {
                    out.push(bytes[at]);
                    at += 1;
                }
            }
            out
        };
        let bytes = replace(bytes.to_vec(), b"\x1b[7mP\x1b[27m\x1b[2m", b"\x1b[2mP");
        let bytes = replace(bytes, b"\x1b[7m", b"");
        replace(bytes, b"\x1b[27m", b"")
    }

    // FW-325. Wherever a read ends inside the frames that follow the Enter, and however long
    // the rest takes, the message is not pasted again.
    #[tokio::test]
    async fn no_read_that_ends_inside_a_frame_pastes_the_message_again() {
        let records = recorded_output(RECORDED);
        for focused in [true, false] {
            let edit = |bytes: Vec<u8>| if focused { bytes } else { unfocused(&bytes) };
            let all = edit(records.concat());
            let end_of = |read: usize| edit(records[..read].concat()).len();
            for cut in (end_of(HALF_FRAME - 1) + 1..end_of(HALF_FRAME + 2)).step_by(53) {
                let home = facade_base::test_support::TestFolder::new("claude-queued-cut");
                let (messages, _) = messages();
                let (mut actor, mut cli, settled) = start_m373(&home, &messages).await;
                let mut writes = Vec::new();
                collect_writes(&mut actor, &mut cli, &mut writes).await;
                let mut at = 0;
                for end in [end_of(1), end_of(2), end_of(3), cut] {
                    while at < end {
                        let next = end.min(at + 1024);
                        let event = actor.terminal.replay_read(&all[at..next]);
                        actor.take_terminal(event);
                        if next == end_of(3) {
                            advance_delivery(&mut actor, 200).await;
                        }
                        collect_writes(&mut actor, &mut cli, &mut writes).await;
                        at = next;
                    }
                }

                tokio::time::pause();
                // An unfinished frame never starts MSG-35's five-second release.
                // A complete intermediate frame can. Finish that read just before the release.
                let screen = actor.screen().screen();
                let pause = if screen.output_frame_complete() && !screen.awaiting_sync_end() {
                    4900
                } else {
                    5000
                };
                tokio::time::advance(Duration::from_millis(pause)).await;
                actor.type_next();
                tokio::time::resume();
                collect_writes(&mut actor, &mut cli, &mut writes).await;
                // Only the initial body may contain a paste.
                let body = writes[0].clone();
                assert!(body.starts_with(b"\x1b[200~ Message m373"));
                assert_eq!(writes.len(), 2);
                assert!(writes[1..].iter().all(|w| w == b"\r"));

                let event = actor
                    .terminal
                    .replay_read(&all[cut..end_of(HALF_FRAME + 2)]);
                actor.take_terminal(event);
                collect_writes(&mut actor, &mut cli, &mut writes).await;
                assert!(writes[1..].iter().all(|w| w == b"\r"));
                assert_eq!(writes.len(), 2);
                advance_delivery(&mut actor, 200).await;
                assert!(was_delivered(&settled), "focused {focused}, cut {cut}");
            }
        }
    }
}
