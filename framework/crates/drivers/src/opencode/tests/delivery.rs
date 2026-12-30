//! Messages typed into OpenCode over its recorded screens. The kernel runs these tests where it
//! delivers messages.

#![cfg(test)]

use super::*;

/// Checks when OpenCode confirms a folded paste and releases the next message.
mod m129 {
    use super::*;

    const M129: &str = "📨 Message m129 from command line · no reply address: answer in your terminal\n\
        perf-busy-50-30\ncount from 1 to 300, one number per line, no tools";
    const END_SYNC: &[u8] = b"\x1b[?2026l";

    /// The signed Windows L50 journal through m129's first submitted frame, starting at its
    /// blank 120×30 checkpoint. The workspace label is replaced with equal-width text.
    fn journal() -> Vec<Record<'static>> {
        let records = records(include_bytes!("../cases/agent/opencode-m129.log"));
        assert_eq!(records.len(), 27);
        records
    }

    async fn enter_ready(
        home: &Path,
        messages: &Messages,
        records: &[Record<'_>],
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (mut actor, mut cli) = test_actor_sized(home, messages, "opencode", 120, 30).await;
        for record in &records[..17] {
            feed(&mut actor, *record);
            read_queued_input(&mut actor, &mut cli).await;
        }
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

        let (kept, settled) = post_new(messages, message(0, "a1"));
        actor
            .take_input(
                Input::Message(MessageTyping::new(
                    M129.into(),
                    number(&kept),
                    Instant::now() + Duration::from_secs(20),
                    Submission {
                        text: M129.into(),
                        sender: Sender::person(),
                    },
                )),
                actor.run,
            )
            .unwrap();
        until_offered(&mut actor).await;
        let bytes = actor.pending_delivery.as_ref().unwrap().write.clone();
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, &bytes);
        replay_header(&mut actor, &mut cli, '📨').await;
        // OpenCode replaced the paste, its symbol too, with its label: the screen moved after
        // the paste, and Enter follows once it is still, whatever it shows (MSG-36).
        feed(&mut actor, Record::Output(records[17].output()));
        until_offered(&mut actor).await;
        assert!(settled.borrow().is_none());
        assert_eq!(
            pending_delivery_bytes(&actor),
            1,
            "Enter over the paste marker"
        );
        (actor, cli, settled)
    }

    async fn replay_through_open_clear(
        actor: &mut Actor,
        cli: &mut TestCli,
        records: &[Record<'_>],
    ) {
        issue_delivery(actor).await;
        expect_cli_input(cli, b"\r");
        for record in &records[18..25] {
            feed(actor, Record::Output(record.output()));
        }
        assert!(actor.screen().screen().is_drawing());
    }

    // MSG-35 and TERM-57. The timeout split the cleared composer from its restored cursor.
    #[tokio::test]
    async fn m129_confirms_after_the_native_close_and_releases_the_next_message() {
        let records = journal();
        for keep_timeout in [true, false] {
            let home = facade_base::test_support::TestFolder::new("opencode-m129-replay");
            let (messages, _) = messages();
            let (mut actor, mut cli, first) = enter_ready(&home, &messages, &records).await;
            let next = queue_a_message(
                &mut actor,
                &messages,
                Instant::now() + Duration::from_secs(20),
            );
            replay_through_open_clear(&mut actor, &mut cli, &records).await;
            assert_eq!(records[25], Record::SyncEnd);
            if keep_timeout {
                actor.end_sync();
            }
            // Records 18–23 already report working before the open update in record 24.
            assert!(actor.state.native_working() && was_delivered(&first));
            assert!(next.borrow().is_none());
            if !keep_timeout {
                assert!(actor.pending_delivery.is_none());
            }

            feed(&mut actor, Record::Output(records[26].output()));
            advance_delivery(&mut actor, 200).await;
            assert!(was_delivered(&first), "timeout present: {keep_timeout}");
            actor.type_next();
            issue_delivery(&mut actor).await;
            send_body(&mut actor, &mut cli, &synchronized("\x1b[25;6Ha")).await;
            expect_cli_input(&mut cli, BODY);
            read_output(
                &mut actor,
                &mut cli,
                synchronized("\x1b[25;6Ha message \x1b[25;16H").as_bytes(),
            )
            .await;
            write_automatic_submission(&mut actor, &mut cli).await;
            read_output(
                &mut actor,
                &mut cli,
                synchronized("\x1b[25;6H\x1b[10X").as_bytes(),
            )
            .await;
            advance_delivery(&mut actor, 200).await;
            assert!(was_delivered(&next));
        }
    }

    // MSG-35 and TERM-57. A later display timeout leaves the earlier native proof intact.
    #[tokio::test]
    async fn m129_a_native_turn_before_a_timed_out_update_stays_confirmed() {
        let records = journal();
        let r26_open = records[26].output().strip_suffix(END_SYNC).unwrap();
        let report = b"\x1b]7501;state=working:app=opencode\x1b\\".as_slice();
        for (name, after) in [
            ("nothing", Vec::new()),
            ("close", END_SYNC.to_vec()),
            ("report then close", [report, END_SYNC].concat()),
            (
                "new update without close",
                b"\x1b[?2026h\x1b[1;1H\x1b[?2026l".to_vec(),
            ),
        ] {
            let home = facade_base::test_support::TestFolder::new("opencode-m129-whole-frame");
            let (messages, _) = messages();
            let (mut actor, mut cli, settled) = enter_ready(&home, &messages, &records).await;
            replay_through_open_clear(&mut actor, &mut cli, &records).await;
            assert!(
                actor.state.native_working() && was_delivered(&settled),
                "{name}"
            );
            feed(&mut actor, Record::Output(r26_open));
            actor.end_sync();
            advance_delivery(&mut actor, 200).await;
            assert!(was_delivered(&settled), "{name}");
            if !after.is_empty() {
                feed(&mut actor, Record::Output(&after));
            }
            assert!(was_delivered(&settled), "{name}");
        }
    }

    #[tokio::test]
    async fn m129_a_timed_out_repaint_before_enter_cannot_confirm_it() {
        let records = journal();
        let home = facade_base::test_support::TestFolder::new("opencode-m129-before-enter");
        let (messages, _) = messages();
        let (mut actor, mut cli, settled) = enter_ready(&home, &messages, &records).await;

        // This output reached the PTY after the actor sampled its ready prefix, before Enter
        // issued.
        actor.pending_delivery.as_mut().unwrap().read_through =
            Some(actor.terminal.output_position());
        let open = b"\x1b[?2026h\x1b[?25l\x1b[17;27H\x1b[19X";
        cli.write_output(open).unwrap();
        actor.terminal.wait_for_queued_output(open.len()).await;
        let before = actor.terminal.written();
        read_buffered_frames(&mut actor, open.len()).await;
        assert!(!actor.delivery_can_issue());
        actor.end_sync();
        advance_delivery(&mut actor, 500).await;
        assert!(!actor.delivery_can_issue());
        assert_eq!(actor.terminal.written(), before);
        read_output(&mut actor, &mut cli, b"\x1b[17;27H\x1b[?25h\x1b[?2026l").await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        assert!(settled.borrow().is_none());
    }

    #[tokio::test]
    async fn m129_a_restored_draft_displaces_the_timed_out_clear() {
        let records = journal();
        let home = facade_base::test_support::TestFolder::new("opencode-m129-restored-draft");
        let (messages, _) = messages();
        let (mut actor, mut cli, settled) = enter_ready(&home, &messages, &records).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\r");
        // Isolate restoration from the native acknowledgement in records 18–23.
        feed(&mut actor, Record::Output(records[24].output()));
        actor.end_sync();
        let restored = synchronized("\x1b[25;6H📨[Pasted ~3 lines]\x1b[25;23H");
        let redrawn = [records[26].output(), restored.as_bytes()].concat();
        feed(&mut actor, Record::Output(&redrawn));
        advance_delivery(&mut actor, 201).await;
        // MSG-37. This label moved from row 17 to row 25. The old site is no longer
        // occupied. Neither its disappearance nor the reappearing fold confirms delivery.
        assert!(
            shown(&actor)
                .lines()
                .nth(24)
                .unwrap()
                .contains("📨[Pasted ~3 lines]")
        );
        assert!(actor.pending_delivery.is_none());
        assert!(settled.borrow().is_none());
    }
}
