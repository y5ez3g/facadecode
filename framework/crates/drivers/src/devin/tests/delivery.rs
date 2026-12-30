//! Messages typed into Devin over its recorded screens. The kernel runs these tests where it
//! delivers messages.

#![cfg(test)]

use super::*;

/// Checks that Devin's startup redraws do not trigger an input probe.
mod devin_moved_probe {
    use super::*;

    /// Devin's idle frame before the probe, the probe space's echo, and the last frame: a late
    /// startup line has pushed the input two rows down, where the Backspace brought the hint
    /// back.
    const IDLE: usize = 16;
    const ECHO: usize = 17;
    const BACK: usize = 29;

    /// The Windows console journal of Devin 3000.15.14 (a79, build d803c7b39), from its start
    /// at 200×50. The test folder, the hook's path and the account's plan are replaced with
    /// equal-width text.
    fn journal() -> Vec<Record<'static>> {
        records(include_bytes!("../cases/agent/devin-moved-probe.log"))
    }

    #[tokio::test]
    async fn msg_33_devin_startup_redraws_do_not_trigger_a_probe() {
        let records = journal();
        let home = facade_base::test_support::TestFolder::new("devin-moved-probe");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &messages, "devin", 200, 50).await;
        for record in &records[..=IDLE] {
            feed(&mut actor, *record);
            read_queued_input(&mut actor, &mut cli).await;
        }
        assert!(matches!(records[ECHO], Record::Output(_)));
        for record in &records[IDLE + 1..=BACK] {
            feed(&mut actor, *record);
            actor.type_next();
            assert!(actor.pending_delivery.is_none());
            assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"");
        }
        let settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(20),
        );
        // The first character goes once the input was still for 200 ms (MSG-33).
        until_offered(&mut actor).await;
        let header = actor
            .pending_delivery
            .as_ref()
            .expect("first character")
            .write
            .clone();
        assert!(header == b"a" || header == b"\x1b[200~a\x1b[201~");
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, &header);
        assert!(settled.borrow().is_none());
    }
}

/// Checks delivery confirmation as Devin finishes a synchronized update.
mod devin_m121 {
    use super::*;

    const M121: &str = "📨 Message m121 from command line · no reply address: answer in your terminal\n\
        perf-many-50-12: reply with the single word ok";
    /// The journal's record that draws m121's draft, and the first record after its Enter.
    const DRAFT: usize = 163;
    const ENTER_AFTER: usize = 166;
    /// The display timeout inside Devin's first update after the Enter, the composer row it
    /// paints after that timeout, and the end of the same update.
    const TIMEOUT: usize = 171;
    const COMPOSER: usize = 172;
    const CLOSE: usize = 173;

    /// The Windows console L50 journal of Devin 3000.15.14 (a18, signed build 31da8cb63), from
    /// its start at 120×30. The hook path's user folder is replaced with equal-width text.
    fn journal() -> Vec<Record<'static>> {
        let records = records(include_bytes!("../cases/agent/devin-m121.log"));
        assert_eq!(records.len(), 210);
        assert_eq!(records[TIMEOUT], Record::SyncEnd);
        records
    }

    /// Replays the journal up to m121's draft, pastes m121, replays its draft and writes the
    /// Enter.
    async fn entered(
        home: &Path,
        messages: &Messages,
        records: &[Record<'_>],
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (mut actor, mut cli) = test_actor_sized(home, messages, "devin", 120, 30).await;
        for record in &records[..DRAFT] {
            feed(&mut actor, *record);
            read_queued_input(&mut actor, &mut cli).await;
        }
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

        let (kept, settled) = post_new(messages, message(0, "a1"));
        actor
            .take_input(
                Input::Message(MessageTyping::new(
                    M121.into(),
                    number(&kept),
                    Instant::now() + Duration::from_secs(20),
                    Submission {
                        text: M121.into(),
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
        for record in &records[DRAFT..ENTER_AFTER] {
            feed(&mut actor, *record);
        }
        assert!(actor.typist.owns_draft(), "{}", shown(&actor));
        advance_delivery(&mut actor, 200).await;
        assert_eq!(pending_delivery_bytes(&actor), 1, "Enter over the draft");
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\r");
        (actor, cli, settled)
    }

    // MSG-35 and TERM-57. Devin's first update after the Enter clears the composer and echoes
    // the prompt. The display timeout comes before Devin paints its native submission hint,
    // "Guide Devin while it works", in the composer row and closes the same update.
    #[tokio::test]
    async fn devin_m121_confirms_at_the_close_of_the_timed_out_update() {
        let records = journal();
        let home = facade_base::test_support::TestFolder::new("devin-m121-replay");
        let (messages, _) = messages();
        let (mut actor, _cli, settled) = entered(&home, &messages, &records).await;
        for record in &records[ENTER_AFTER..CLOSE] {
            feed(&mut actor, *record);
        }
        assert!(settled.borrow().is_none(), "not before the update closes");
        feed(&mut actor, records[CLOSE]);
        advance_delivery(&mut actor, 200).await;
        assert!(was_delivered(&settled));
    }

    // MSG-35. Text that Devin draws after the cursor at the start of its emptied composer is no
    // draft: other words there confirm the message as its own hint does.
    #[tokio::test]
    async fn msg_35_devin_m121_other_text_at_the_start_of_the_emptied_composer_confirms() {
        let records = journal();
        let home = facade_base::test_support::TestFolder::new("devin-m121-other-text");
        let (messages, _) = messages();
        let (mut actor, _cli, settled) = entered(&home, &messages, &records).await;
        let hint = b"Guide Devin while it works";
        let composer = records[COMPOSER].output();
        let at = composer
            .windows(hint.len())
            .position(|window| window == hint)
            .unwrap();
        let other = [
            &composer[..at],
            b"Guide Devin while it waits",
            &composer[at + hint.len()..],
        ]
        .concat();
        for (index, record) in records.iter().enumerate().take(CLOSE + 1).skip(ENTER_AFTER) {
            let record = if index == COMPOSER {
                Record::Output(&other)
            } else {
                *record
            };
            feed(&mut actor, record);
        }
        assert!(was_delivered(&settled));
    }
}
