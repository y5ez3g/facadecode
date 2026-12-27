//! Tests when the typist can confirm message delivery after sending Enter (MSG-35).

use super::*;

/// Grok Build 2.0.6 at 120x40, as recorded: its rounded box with a side at each end of the
/// prompt row and the terminal's own cursor where the input ends. A submission settles once a
/// complete frame shows the box empty again, not on the working row drawn over the draft.
async fn grok_after_enter(
    home: &Path,
) -> (Actor, TestCli, watch::Receiver<Option<Settled>>, String) {
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_sized(home, &messages, "grok", 120, 40).await;
    let rule = "─".repeat(114);
    let lower = format!("  ╰{} Grok 4.7 ─╯", "─".repeat(103));
    let row = |text: &str| {
        format!(
            "\x1b[36;1H\x1b[2K  │ ❯ {text}\x1b[36;118H│\x1b[36;{}H",
            7 + text.len()
        )
    };
    let empty = format!(
        "\x1b[35;1H  ╭{rule}╮{}\x1b[37;1H{lower}\x1b[39;1H  Shift+Tab:mode  │  \
         Ctrl+x:shortcuts{}",
        row(""),
        row("")
    );
    read_output(&mut actor, &mut cli, synchronized(&empty).as_bytes()).await;
    let read = actor.read_screen_input();
    assert_eq!(read.info.state, InputState::Usable, "{read:?}");
    assert_eq!(actor.screen().screen().cursor(), (6, 35));

    let settled = queue_a_message(
        &mut actor,
        &messages,
        Instant::now() + Duration::from_secs(20),
    );
    actor.type_next();
    issue_delivery(&mut actor).await;
    send_body(&mut actor, &mut cli, &synchronized(&row("a"))).await;
    expect_cli_input(&mut cli, BODY);
    let draft = synchronized(&row("a message"));
    read_output(&mut actor, &mut cli, draft.as_bytes()).await;

    tokio::time::pause();
    tokio::time::advance(Duration::from_millis(201)).await;
    tokio::time::resume();
    actor.type_next();
    assert!(matches!(
        actor.pending_delivery.as_ref().map(|offer| offer.kind),
        Some(DeliveryWrite::Submit)
    ));
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, b"\r");

    let working = "\x1b[33;1H   ⠋ Waiting for response… 0.0s\x1b[33;111H0.0s [stop]\x1b[36;16H";
    read_output(&mut actor, &mut cli, synchronized(working).as_bytes()).await;
    assert!(
        settled.borrow().is_none(),
        "the box still shows the message"
    );

    (actor, cli, settled, row(""))
}

#[tokio::test]
async fn grok_delivery_confirms_the_empty_box_after_a_complete_frame() {
    let home = facade_base::test_support::TestFolder::new("grok-box-input-receipt");
    let (mut actor, mut cli, settled, empty) = grok_after_enter(&home).await;
    let first = format!("\x1b[?2026h{empty}");
    read_output(&mut actor, &mut cli, first.as_bytes()).await;
    assert!(
        settled.borrow().is_none(),
        "the empty box's frame is still open"
    );
    read_output(&mut actor, &mut cli, b"\x1b[?2026l").await;
    advance_delivery(&mut actor, 200).await;
    assert!(
        was_delivered(&settled),
        "the completed frame shows the box empty"
    );
}

#[tokio::test]
async fn devin_confirms_an_enter_while_the_working_hint_is_visible() {
    let home = facade_base::test_support::TestFolder::new("actor-devin-working-enter");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_for(&home, &messages, "devin").await;
    actor.links.shared.record.lock().unwrap().status.state = ManagedAgentState::Working;
    let settled = queue_a_message(
        &mut actor,
        &messages,
        Instant::now() + Duration::from_secs(15),
    );
    let border = "─".repeat(80);
    let frame = |input: &str, cursor: usize| {
        synchronized(&format!(
            "\x1b[?25h\x1b[?2004h\x1b[2J\x1b[20;1H  Thinking (esc twice to interrupt)\x1b[21;1H{border}\x1b[22;1H❭ {input}\x1b[23;1H{border}\x1b[22;{cursor}H",
        ))
    };
    read_output(&mut actor, &mut cli, frame("", 3).as_bytes()).await;
    assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
    actor.type_next();
    issue_delivery(&mut actor).await;
    send_body(&mut actor, &mut cli, &frame("a", 4)).await;
    expect_cli_input(&mut cli, BODY);

    read_output(&mut actor, &mut cli, frame("a message ", 13).as_bytes()).await;
    write_automatic_submission(&mut actor, &mut cli).await;
    assert!(settled.borrow().is_none());
    let hint = frame("\x1b[38;2;107;107;107mGuide Devin while it works\x1b[0m", 3);
    read_output(&mut actor, &mut cli, hint.as_bytes()).await;
    assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
    actor.type_next();
    advance_delivery(&mut actor, 200).await;
    advance_delivery(&mut actor, 200).await;
    assert!(was_delivered(&settled));
    assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"");
}

#[tokio::test]
async fn copilot_restores_the_composer_cursor_after_closing_its_first_frame() {
    let home = facade_base::test_support::TestFolder::new("actor-copilot-restored-cursor");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_for(&home, &messages, "copilot").await;
    actor.untouched_input = true;
    actor.before_input_box = true;
    let _settled = queue_a_message(
        &mut actor,
        &messages,
        Instant::now() + Duration::from_secs(15),
    );
    let trust = synchronized(
        "\x1b[?25l\x1b[20;1H│ Do you trust the files in this folder? │\r\n│ ❯ 1. Yes │\r\nEnter to select · Esc to cancel",
    );
    read_output(&mut actor, &mut cli, trust.as_bytes()).await;
    assert_eq!(
        actor.read_screen_input().info.state,
        InputState::Interaction
    );
    assert!(actor.input_gate.blocks_delivery());

    let border = "─".repeat(80);
    let composer = synchronized(&format!(
        "\x1b[2J\x1b[21;1H{border}\x1b[22;1H❯ \x1b[23;1H{border}\x1b[24;1H Interactive · Allow All"
    ));
    read_output(&mut actor, &mut cli, composer.as_bytes()).await;
    assert!(
        !actor.input_gate.blocks_delivery(),
        "MSG-30: the question is gone"
    );
    read_output(&mut actor, &mut cli, b"\x1b[22;3H\x1b[?25").await;
    assert!(
        !actor.delivery_can_issue(),
        "MSG-39: the reveal is incomplete"
    );
    read_output(&mut actor, &mut cli, b"h").await;
    assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
    assert!(!actor.input_gate.blocks_delivery());
}

#[tokio::test]
async fn copilot_confirms_delivery_when_the_cursor_stays_hidden_after_enter() {
    let home = facade_base::test_support::TestFolder::new("actor-copilot-hidden-cursor-receipt");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_for(&home, &messages, "copilot").await;
    let settled = queue_a_message(
        &mut actor,
        &messages,
        Instant::now() + Duration::from_secs(15),
    );
    let border = "─".repeat(80);
    let composer = format!(
        "\x1b[?25l\x1b[?2004h\x1b[21;1H{border}\x1b[22;1H❯ \
        \x1b[23;1H{border}\x1b[24;1H Interactive · Allow All\x1b[22;3H"
    );
    read_output(&mut actor, &mut cli, composer.as_bytes()).await;
    assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
    actor.type_next();
    issue_delivery(&mut actor).await;
    send_body(&mut actor, &mut cli, "\x1b[22;3Ha\x1b[22;3H").await;
    expect_cli_input(&mut cli, BODY);

    read_output(&mut actor, &mut cli, b"a message \x1b[22;3H").await;
    write_automatic_submission(&mut actor, &mut cli).await;
    let empty = synchronized("\x1b[22;3H\x1b[K\x1b[24;1H\x1b[K ● Working ctrl+c interrupt");
    read_output(&mut actor, &mut cli, empty.as_bytes()).await;
    // MSG-35. With the cursor hidden, a box without text reads empty, wherever the cursor is.
    actor.type_next();
    assert!(was_delivered(&settled));
    advance_delivery(&mut actor, 200).await;
    assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"");
}

#[tokio::test]
async fn an_automatic_enter_needs_an_empty_frame_after_its_write() {
    let empty = synchronized(&plain_claude_frame("", ""));
    let (open, close) = empty.split_at(empty.len() - "\x1b[?2026l".len());
    let old_then_new = format!("{close}{empty}");
    let draft = synchronized(&plain_claude_frame("a message", ""));
    let empty_then_draft = format!("{empty}{draft}");
    let empty_then_open = format!("{empty}{}", &draft[..draft.len() - close.len()]);
    let empty_then_start = format!("{empty}\x1b[?2026h");
    for (case, before_enter, after_enter, after_edit, delivered) in [
        (
            "working before the write",
            "\x1b]7501;state=working\x07",
            "",
            None,
            false,
        ),
        (
            "working after the write",
            "",
            "\x1b]7501;state=working\x07",
            None,
            true,
        ),
        (
            "old empty then title",
            empty.as_str(),
            "\x1b]2;new\x07",
            None,
            false,
        ),
        (
            "old empty then cursor movement",
            empty.as_str(),
            "\x1b[4;1H",
            None,
            false,
        ),
        (
            "old empty then unrelated output",
            empty.as_str(),
            "\x1b[1;1Helsewhere",
            None,
            false,
        ),
        ("new frame", "", empty.as_str(), None, true),
        (
            "empty then the same draft",
            "",
            empty_then_draft.as_str(),
            None,
            false,
        ),
        (
            "empty then an unfinished redraw",
            "",
            empty_then_open.as_str(),
            None,
            false,
        ),
        (
            "empty then an unfinished redraw crosses an edit",
            "",
            empty_then_open.as_str(),
            Some(close),
            false,
        ),
        (
            "empty then a synchronized update start",
            "",
            empty_then_start.as_str(),
            None,
            false,
        ),
        ("buffered frame", empty.as_str(), "", None, false),
        ("old frame ends", open, close, None, false),
        (
            "old frame then new",
            open,
            old_then_new.as_str(),
            None,
            true,
        ),
        ("first empty after edit", "", "", Some(empty.as_str()), true),
    ] {
        let home = facade_base::test_support::TestFolder::new("automatic-enter-empty-order");
        let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(&home).await;
        let paste = b"\x1b[200~ message \x1b[201~";
        let mut received = [0; 64];
        let mut n = 0;
        while n < paste.len() {
            let count = cli.read_input(&mut received[n..]).unwrap();
            assert!(count > 0);
            n += count;
        }
        assert_eq!(&received[..n], paste);
        actor.take_terminal(TerminalEvent::Wrote);
        read_output(&mut actor, &mut cli, draft.as_bytes()).await;

        tokio::time::pause();
        if actor.pending_delivery.is_none() {
            let wake = actor.typist_at.expect("wait for the draft to settle");
            tokio::time::advance(wake.saturating_duration_since(Instant::now())).await;
            actor.type_next();
        }
        assert_eq!(
            pending_delivery_bytes(&actor),
            1,
            "the automatic Enter is an unissued intent"
        );
        assert!(settled.borrow().is_none());
        tokio::time::resume();

        // The sampled write prefix has already been read. These bytes arrive before issue.
        actor.pending_delivery.as_mut().unwrap().read_through =
            Some(actor.terminal.output_position());
        cli.write_output(before_enter.as_bytes()).unwrap();
        actor
            .terminal
            .wait_for_queued_output(before_enter.len())
            .await;
        if !before_enter.is_empty() {
            let bytes = actor.terminal.written();
            read_buffered_frames(&mut actor, before_enter.len()).await;
            assert_eq!(actor.terminal.written(), bytes, "{case}");
            if !actor.delivery_can_issue() {
                read_output(&mut actor, &mut cli, after_enter.as_bytes()).await;
                advance_delivery(&mut actor, 201).await;
                assert_eq!(actor.terminal.written(), bytes, "{case}");
                assert!(!was_delivered(&settled), "{case}");
                continue;
            }
        }
        write_input(&mut actor).await;
        assert_eq!(cli.read_input(&mut received[..1]).unwrap(), 1);
        assert_eq!(received[0], b'\r');
        cli.write_output(after_enter.as_bytes()).unwrap();
        if let Some(after_edit) = after_edit {
            actor
                .terminal
                .wait_for_queued_output(after_enter.len())
                .await;
            actor.take_keys(Instant::now(), vec![3], false);
            write_input(&mut actor).await;
            assert_eq!(cli.read_input(&mut received[..1]).unwrap(), 1);
            assert_eq!(received[0], 3);
            cli.write_output(after_edit.as_bytes()).unwrap();
        }
        let len = after_enter.len() + after_edit.unwrap_or_default().len();
        actor.terminal.wait_for_queued_output(len).await;
        let end = actor.terminal.output_position() + len as u64;
        actor.take_terminal(TerminalEvent::Wrote);
        read_to(&mut actor, end).await;
        advance_delivery(&mut actor, 201).await;
        assert_eq!(was_delivered(&settled), delivered, "{case}");
        if case.starts_with("empty then") && after_edit.is_none() {
            assert!(
                settled.borrow().is_none(),
                "a redraw leaves the receipt pending"
            );
        }
    }
}

async fn after_written_automatic_enter(
    home: &Path,
) -> (Actor, TestCli, watch::Receiver<Option<Settled>>, Instant) {
    let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(home).await;
    let deadline = actor.typist.draft_deadline().unwrap();
    expect_cli_input(&mut cli, b"\x1b[200~ message \x1b[201~");
    actor.take_terminal(TerminalEvent::Wrote);
    let draft = synchronized(&plain_claude_frame("a message", ""));
    read_output(&mut actor, &mut cli, draft.as_bytes()).await;
    write_automatic_enter(&mut actor, &mut cli).await;
    (actor, cli, settled, deadline)
}

#[tokio::test]
async fn msg_35_a_display_timeout_cannot_confirm_an_open_update() {
    for finish in ["draft", "empty", "never", "working"] {
        let home = facade_base::test_support::TestFolder::new("actor-slow-update");
        let (mut actor, mut cli, settled, deadline) = after_written_automatic_enter(&home).await;
        tokio::time::pause();
        let open = format!("\x1b[?2026h{}", plain_claude_frame("", ""));
        read_output(&mut actor, &mut cli, open.as_bytes()).await;
        tokio::time::advance(Duration::from_millis(150)).await;
        actor.end_sync();
        actor.type_next();
        tokio::time::advance(Duration::from_millis(700)).await;
        actor.type_next();
        assert!(settled.borrow().is_none(), "{finish}");
        if finish == "working" {
            read_output(&mut actor, &mut cli, b"\x1b]7501;state=working\x07").await;
            actor.type_next();
            // A report of work that is new after Enter confirms it, in an open update too.
            assert!(was_delivered(&settled));
            read_output(&mut actor, &mut cli, b"\x1b[?2026l").await;
        } else if finish == "never" {
            tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
        } else {
            if finish == "draft" {
                let draft = plain_claude_frame("a message", "");
                read_output(&mut actor, &mut cli, draft.as_bytes()).await;
            }
            read_output(&mut actor, &mut cli, b"\x1b[?2026l").await;
            actor.type_next();
            // The complete frame confirms at once where it shows the box empty.
            assert_eq!(was_delivered(&settled), finish == "empty");
            tokio::time::advance(Duration::from_millis(201)).await;
        }
        actor.type_next();
        assert_eq!(
            was_delivered(&settled),
            matches!(finish, "working" | "empty"),
            "{finish}"
        );
        if finish == "never" {
            assert_unconfirmed_paste(&settled, true);
        } else {
            assert_eq!(settled.borrow().is_some(), finish != "draft");
        }
        tokio::time::resume();
    }
}

#[tokio::test]
async fn an_empty_frame_is_confirmed_only_when_the_ready_update_is_complete() {
    let empty = synchronized(&plain_claude_frame("", ""));
    let empty_then_open = format!("{empty}\x1b[?2026h");
    for on_time in [true, false] {
        let home = facade_base::test_support::TestFolder::new("actor-stable-frame-deadline");
        let (mut actor, mut cli, settled, deadline) = after_written_automatic_enter(&home).await;
        tokio::time::pause();
        let before = deadline - Duration::from_millis(300);
        tokio::time::advance(before.saturating_duration_since(Instant::now())).await;
        read_output(&mut actor, &mut cli, empty_then_open.as_bytes()).await;
        assert!(Instant::now() < deadline);
        assert!(!actor.screen().screen().output_frame_complete());
        assert!(settled.borrow().is_none());

        let close_at = if on_time {
            deadline - Duration::from_millis(225)
        } else {
            deadline - Duration::from_millis(5)
        };
        tokio::time::advance(close_at.saturating_duration_since(Instant::now())).await;
        read_output(&mut actor, &mut cli, b"\x1b[?2026l").await;
        assert!(actor.screen().screen().output_frame_complete());
        // MSG-35. The complete frame shows the box empty: that confirms the message at once.
        actor.type_next();
        assert!(was_delivered(&settled), "on time: {on_time}");
        assert_eq!(actor.terminal.queued(), 0);
        tokio::time::resume();
    }
}

#[tokio::test]
async fn an_unacknowledged_enter_reports_unknown_even_after_a_brief_clear() {
    let draft = synchronized(&plain_claude_frame("a message", ""));
    let empty = synchronized(&plain_claude_frame("", ""));
    for (case, later, complete) in [
        ("partial title", b"\x1b]2;later title".as_slice(), false),
        ("later draft", draft.as_bytes(), true),
    ] {
        let home = facade_base::test_support::TestFolder::new("actor-confirmed-frame-late-ack");
        let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(&home).await;
        let deadline = actor.typist.draft_deadline().unwrap();
        expect_cli_input(&mut cli, b"\x1b[200~ message \x1b[201~");
        actor.take_terminal(TerminalEvent::Wrote);
        read_output(&mut actor, &mut cli, draft.as_bytes()).await;
        issue_automatic_enter(&mut actor, &mut cli).await;
        actor.terminal.withhold_last_write_acknowledgement();

        tokio::time::pause();
        let on_time = deadline - Duration::from_millis(20);
        tokio::time::advance(on_time.saturating_duration_since(Instant::now())).await;
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        assert!(Instant::now() <= deadline);
        assert!(settled.borrow().is_none());

        read_output(&mut actor, &mut cli, later).await;
        assert_eq!(actor.screen().screen().output_frame_complete(), complete);
        assert!(settled.borrow().is_none());
        tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
        actor.type_next();
        let receipt = settled.borrow();
        let Some(Settled::Kept(message)) = receipt.as_ref() else {
            panic!("{case}: {receipt:?}");
        };
        assert_eq!(
            message.delivery.reason,
            Some(DeliveryFailure::SubmissionUnconfirmed)
        );
        assert_eq!(message.delivery.text_written, TextWritten::Full);
        assert_eq!(message.delivery.enter_written, None);
        assert_eq!(actor.terminal.queued(), 0);
        tokio::time::resume();
    }
}

#[tokio::test]
async fn a_scrolled_empty_composer_confirms_the_head_and_releases_the_next_paste() {
    let folder = facade_base::test_support::TestFolder::new("actor-scrolled-empty-receipt");
    let (messages, _) = messages();
    let (mut actor, mut cli, settled) = pending_paste_in(&folder, &messages).await;
    issue_message(&mut actor, &mut cli).await;
    let border = "─".repeat(80);
    let draft = format!("\x1b[2J\x1b[22;1H{border}\r\n❯\u{a0}a message \r\n{border}\x1b[23;13H");
    read_output(&mut actor, &mut cli, draft.as_bytes()).await;
    write_automatic_enter(&mut actor, &mut cli).await;
    let _next = queue_a_message(
        &mut actor,
        &messages,
        Instant::now() + Duration::from_secs(20),
    );

    // ConPTY draws the empty prompt and scrolls it up in the same output frame.
    let empty = "\x1b[23;1H\x1b[2K❯\u{a0}\x1b[24;1H\n\x1b[22;3H";
    read_output(&mut actor, &mut cli, empty.as_bytes()).await;
    assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
    advance_delivery(&mut actor, 200).await;
    assert!(
        was_delivered(&settled),
        "the new empty prompt survived the scroll"
    );
    // The next message goes once the box was still for 200 ms (MSG-33).
    until_offered(&mut actor).await;
    assert!(matches!(
        actor.pending_delivery.as_ref().map(|offer| offer.kind),
        Some(DeliveryWrite::Paste)
    ));
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, HEADER);
}

async fn write_automatic_enter(actor: &mut Actor, cli: &mut TestCli) {
    issue_automatic_enter(actor, cli).await;
    actor.take_terminal(TerminalEvent::Wrote);
}

async fn issue_automatic_enter(actor: &mut Actor, cli: &mut TestCli) {
    if actor.pending_delivery.is_none() {
        tokio::time::pause();
        let wake = actor.typist_at.expect("wait for the draft to settle");
        tokio::time::advance(wake.saturating_duration_since(Instant::now())).await;
        actor.type_next();
        tokio::time::resume();
    }
    assert_eq!(pending_delivery_bytes(actor), 1);
    write_input(actor).await;
    expect_cli_input(cli, b"\r");
}

fn assert_interaction_warning(settled: &watch::Receiver<Option<Settled>>, enter_written: bool) {
    let result = settled.borrow();
    let Some(Settled::Kept(message)) = result.as_ref() else {
        panic!("expected a retained delivery with an interaction warning, got {result:?}");
    };
    assert_eq!(message.delivery.status, DeliveryStatus::Failure);
    assert_eq!(
        message.delivery.reason,
        Some(DeliveryFailure::InteractionAfterWrite)
    );
    assert_eq!(message.delivery.text_written, TextWritten::Full);
    assert_eq!(message.delivery.enter_written, Some(enter_written));
}

async fn after_written_submission(
    home: &Path,
) -> (Actor, TestCli, watch::Receiver<Option<Settled>>, Instant) {
    let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(home).await;
    let deadline = actor.typist.draft_deadline().unwrap();
    expect_cli_input(&mut cli, b"\x1b[200~ message \x1b[201~");
    draw_input(&mut actor, "a message");
    write_automatic_submission(&mut actor, &mut cli).await;
    (actor, cli, settled, deadline)
}

#[tokio::test]
async fn h2_a_native_question_warns_with_an_unreadable_screen_before_proof() {
    let empty = synchronized(&plain_claude_frame("", ""));
    let unknown = synchronized("\x1b[2J\x1b[H\x1b[?25l");
    for empty_first in [true, false] {
        let home = facade_base::test_support::TestFolder::new("actor-question-with-unknown-frame");
        let (mut actor, mut cli, settled, deadline) = after_written_submission(&home).await;
        let before = if empty_first { empty.as_str() } else { "" };
        let question = std::str::from_utf8(BLOCKED).unwrap();
        let output = format!("{before}{question}{unknown}{IDLE}");
        cli.write_output(output.as_bytes()).unwrap();
        read_buffered_frames(&mut actor, output.len()).await;
        assert!(
            actor.state.native_wait().is_none(),
            "the report was withdrawn"
        );
        reach_receipt_deadline(&mut actor, deadline).await;
        assert_interaction_warning(&settled, true);
    }
}

#[tokio::test]
async fn h2_a_native_question_started_before_the_paste_is_older_evidence() {
    let home = facade_base::test_support::TestFolder::new("actor-question-starts-before-paste");
    let (mut actor, mut cli, settled) = pending_paste(&home).await;
    // MSG-30. A report can start after the first check and suspend the header itself.
    actor.pending_delivery.as_mut().unwrap().read_through = Some(actor.terminal.output_position());
    let (report, last) = BLOCKED.split_at(BLOCKED.len() - 1);
    cli.write_output(report).unwrap();
    actor.terminal.wait_for_queued_output(report.len()).await;
    let end = actor.terminal.output_position() + report.len() as u64;
    let written = actor.terminal.written();
    read_to(&mut actor, end).await;
    assert!(actor.screen().screen().has_unfinished_unit());
    assert!(!actor.delivery_can_issue());
    read_output(&mut actor, &mut cli, last).await;
    assert_eq!(actor.state.native_wait(), Some(WaitKind::Question));
    assert_eq!(actor.terminal.written(), written);
    assert!(settled.borrow().is_none());
    read_output(
        &mut actor,
        &mut cli,
        format!("{IDLE}{}", plain_claude_frame("", "")).as_bytes(),
    )
    .await;
    advance_delivery(&mut actor, 201).await;
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, HEADER);
}

#[tokio::test]
async fn h2_a_split_menu_opener_keeps_the_preceding_erased_composer() {
    let erase = "\x1b[2;3H\x1b[K";
    check_empty_before_a_split_menu(erase, &[(erase.len() + "\x1b[?2026".len(), true)]).await;
}

async fn check_empty_before_a_split_menu(empty: &str, splits: &[(usize, bool)]) {
    let output = format!("{empty}{}", synchronized(MENU));
    for (through, unfinished) in
        std::iter::once((output.len(), false)).chain(splits.iter().copied())
    {
        let home = facade_base::test_support::TestFolder::new("actor-empty-before-split-menu");
        let (mut actor, mut cli, settled, deadline) = after_written_submission(&home).await;
        let (prefix, tail) = output.as_bytes().split_at(through);
        read_output(&mut actor, &mut cli, prefix).await;
        if !tail.is_empty() {
            assert_eq!(actor.screen().screen().has_unfinished_unit(), unfinished);
            assert!(settled.borrow().is_none());
            read_output(&mut actor, &mut cli, tail).await;
        }
        assert_eq!(
            actor.read_screen_input().info.state,
            InputState::Interaction
        );
        if settled.borrow().is_none() {
            reach_receipt_deadline(&mut actor, deadline).await;
        }
        assert_interaction_warning(&settled, true);
    }
}

#[tokio::test]
async fn h2_an_immediately_restored_draft_invalidates_the_empty_frame_before_a_menu() {
    let empty = synchronized(&plain_claude_frame("", ""));
    let draft = synchronized(&plain_claude_frame("a message", ""));
    let menu = synchronized(MENU);
    let question = format!("{}{IDLE}", std::str::from_utf8(BLOCKED).unwrap());
    for between in ["", question.as_str()] {
        let home = facade_base::test_support::TestFolder::new("actor-transient-empty-before-menu");
        let (mut actor, mut cli, settled, deadline) = after_written_submission(&home).await;
        let output = format!("{empty}{between}{draft}{menu}");
        read_output(&mut actor, &mut cli, output.as_bytes()).await;
        assert_eq!(actor.terminal.output(), output.as_bytes());
        assert_eq!(
            actor.read_screen_input().info.state,
            InputState::Interaction
        );
        reach_receipt_deadline(&mut actor, deadline).await;
        assert_interaction_warning(&settled, true);
    }
}

#[cfg(windows)]
#[tokio::test]
async fn h2_closed_peer_output_is_drained_before_settling_the_empty_frame() {
    let empty = synchronized(&plain_claude_frame("", ""));
    let draft = synchronized(&plain_claude_frame("a message", ""));
    let menu = synchronized(MENU);
    for has_tail in [false, true] {
        let home = facade_base::test_support::TestFolder::new("actor-ready-output-closed-pipe");
        let (mut actor, mut cli, settled, deadline) = after_written_submission(&home).await;
        let output = if has_tail {
            format!("{empty}{draft}{menu}")
        } else {
            empty.clone()
        };
        cli.write_output(output.as_bytes()).unwrap();
        let mut cut = Some(actor.terminal.output_position() + empty.len() as u64);
        let first_frame = DeliveryInput {
            bytes: &[],
            read_through: &mut cut,
            deadline,
            pastes: false,
        };
        let read = tokio::time::timeout(
            Duration::from_secs(5),
            actor
                .terminal
                .ready_with_delivery(TerminalWait::ReadAndWrite, Some(first_frame)),
        )
        .await
        .unwrap();
        assert!(matches!(read, TerminalEvent::Read));
        assert_eq!(actor.terminal.output(), empty.as_bytes());
        drop(cli);

        actor.take_terminal(read);
        tokio::time::timeout(Duration::from_secs(5), async {
            while actor.terminal.is_open() {
                let event = actor.terminal.ready(TerminalWait::ReadAndWrite).await;
                actor.take_terminal(event);
            }
        })
        .await
        .expect("the closed peer's output reaches EOF");
        if has_tail {
            assert_eq!(
                actor.read_screen_input().info.state,
                InputState::Interaction
            );
            reach_receipt_deadline(&mut actor, deadline).await;
            assert_interaction_warning(&settled, true);
        } else {
            assert!(
                was_delivered(&settled),
                "EOF followed an intact empty composer"
            );
        }
    }
}

#[tokio::test]
async fn h2_a_terminal_read_failure_does_not_confirm_a_provisional_empty_frame() {
    let home = facade_base::test_support::TestFolder::new("actor-read-failure-before-receipt");
    let (mut actor, mut cli, settled, _) = after_written_submission(&home).await;
    let empty = synchronized(&plain_claude_frame("", ""));
    cli.write_output(empty.as_bytes()).unwrap();
    assert!(matches!(
        actor.terminal.ready(TerminalWait::ReadAndWrite).await,
        TerminalEvent::Read
    ));
    actor.apply_output();
    assert!(
        settled.borrow().is_none(),
        "the empty frame is only a candidate"
    );

    actor.take_terminal(TerminalEvent::ReadFailed(
        std::io::ErrorKind::PermissionDenied.into(),
    ));
    let result = settled.borrow();
    let Some(Settled::Kept(message)) = result.as_ref() else {
        panic!("the written delivery has a receipt: {result:?}");
    };
    assert_eq!(message.delivery.status, DeliveryStatus::Failure);
    assert_eq!(message.delivery.reason, Some(DeliveryFailure::Ended));
    assert_eq!(message.delivery.text_written, TextWritten::Full);
    assert_eq!(message.delivery.enter_written, Some(true));
}

#[tokio::test]
async fn msg_35_a_persons_enter_does_not_supply_an_automatic_receipt() {
    let draft = synchronized(&plain_claude_frame("a message", ""));
    let empty = synchronized(&plain_claude_frame("", ""));
    let open = empty.strip_suffix("\x1b[?2026l").unwrap();
    for (before, after) in [
        ("", empty.as_str()),
        (&draft, &empty),
        ("", &format!("{draft}{empty}")),
        (&empty, ""),
        (&empty, "\x1b]2;title\x07"),
        (&empty, "\x1b[1;1H"),
        (&empty, "\x1b[1;1Helsewhere"),
        (open, "\x1b[?2026l"),
        (open, &format!("\x1b[?2026l{empty}")),
        ("", &format!("{empty}{draft}")),
        ("", &format!("{empty}{open}")),
        ("", &format!("{empty}\x1b[?2026h")),
    ] {
        let home = facade_base::test_support::TestFolder::new("actor-person-enter-order");
        let (mut actor, mut cli, settled) = draft_after_its_hold(&home).await;
        let deadline = actor.typist.draft_deadline().unwrap();
        let written = actor.terminal.written();
        let end = actor.terminal.output_position() + before.len() as u64;
        if !before.is_empty() {
            cli.write_output(before.as_bytes()).unwrap();
            actor.terminal.wait_for_queued_output(before.len()).await;
        }
        person_enter(&mut actor, &mut cli).await;
        read_to(&mut actor, end).await;
        if !after.is_empty() {
            read_output(&mut actor, &mut cli, after.as_bytes()).await;
        }
        advance_delivery(&mut actor, 201).await;
        reach_receipt_deadline(&mut actor, deadline).await;
        assert_unconfirmed_paste(&settled, false);
        assert_eq!(actor.terminal.written(), written + 1);
        assert_eq!(actor.terminal.queued(), 0);
        assert!(actor.pending_delivery.is_none());
    }
}

#[tokio::test]
async fn msg_35_peer_eof_cannot_turn_a_manual_enter_into_delivery() {
    for queued in [true, false] {
        let home = facade_base::test_support::TestFolder::new("actor-manual-before-eof");
        let (mut actor, mut cli, settled) = draft_after_its_hold(&home).await;
        let empty = synchronized(&plain_claude_frame("", ""));
        person_enter(&mut actor, &mut cli).await;
        cli.write_output(empty.as_bytes()).unwrap();
        if queued {
            actor.terminal.wait_for_queued_output(empty.len()).await;
        } else {
            read_buffered_frames(&mut actor, empty.len()).await;
        }
        drop(cli);
        tokio::time::timeout(Duration::from_secs(5), async {
            while actor.terminal.is_open() {
                let event = actor.terminal.ready(TerminalWait::ReadAndWrite).await;
                actor.take_terminal(event);
            }
        })
        .await
        .expect("read through peer EOF");
        assert_unconfirmed_paste(&settled, false);
    }
}

#[tokio::test]
async fn a_terminal_read_failure_does_not_confirm_a_pending_empty_frame() {
    use facade_base::model::message::{DeliveryFailure, TextWritten};

    let home = facade_base::test_support::TestFolder::new("actor-read-failure-before-receipt");
    let (mut actor, mut cli, settled, _) = after_written_automatic_enter(&home).await;
    let empty = synchronized(&plain_claude_frame("", ""));
    cli.write_output(empty.as_bytes()).unwrap();
    let event = tokio::time::timeout(
        Duration::from_secs(5),
        actor.terminal.ready(TerminalWait::ReadAndWrite),
    )
    .await
    .expect("read the candidate empty input");
    assert!(matches!(event, TerminalEvent::Read));
    actor.apply_output();
    assert!(settled.borrow().is_none());

    actor.take_terminal(TerminalEvent::ReadFailed(
        std::io::ErrorKind::PermissionDenied.into(),
    ));
    let result = settled.borrow();
    let Some(Settled::Kept(message)) = result.as_ref() else {
        panic!("the written delivery has a receipt: {result:?}");
    };
    assert_eq!(message.delivery.status, DeliveryStatus::Failure);
    assert_eq!(message.delivery.reason, Some(DeliveryFailure::Ended));
    assert_eq!(message.delivery.text_written, TextWritten::Full);
    assert_eq!(message.delivery.enter_written, Some(true));
}

async fn the_earlier_draft_cannot_confirm_the_next_one(source: DraftInput, same_write: bool) {
    let home = facade_base::test_support::TestFolder::new("actor-two-unshown-edits");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor(&home, &messages).await;
    draw_input(&mut actor, "");
    write_composer_keys(&mut actor, &mut cli, source, &["x"], b"x").await;
    if same_write {
        write_composer_keys(&mut actor, &mut cli, source, &["Ctrl+U", "y"], b"\x15y").await;
    } else {
        write_composer_keys(&mut actor, &mut cli, source, &["Ctrl+U"], b"\x15").await;
        write_composer_keys(&mut actor, &mut cli, source, &["y"], b"y").await;
    }
    let settled = queue_a_message(
        &mut actor,
        &messages,
        Instant::now() + Duration::from_secs(60),
    );

    let before = actor.terminal.written();
    for earlier in ["", "x", ""] {
        let frame = plain_claude_frame(earlier, "");
        read_output(&mut actor, &mut cli, frame.as_bytes()).await;
        if actor.delivery_can_issue() {
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, HEADER);
        }
        assert_eq!(
            actor.terminal.written(),
            before,
            "the second draft has not drawn"
        );
        assert!(
            actor.pending_delivery.is_none(),
            "the second draft has not drawn"
        );
        assert_eq!(actor.terminal.queued(), 0);
        assert!(settled.borrow().is_none());
    }
    let final_draft = plain_claude_frame("y", "");
    read_output(&mut actor, &mut cli, final_draft.as_bytes()).await;
    assert_eq!(actor.read_screen_input().info.state, InputState::Draft);
    assert!(actor.pending_delivery.is_none());
    assert_eq!(actor.terminal.queued(), 0);
    assert_eq!(actor.terminal.written(), before);
    write_composer_keys(&mut actor, &mut cli, source, &["Ctrl+C"], b"\x03").await;
    deliver_once_after_the_person(&mut actor, &mut cli, &settled).await;
}

#[tokio::test]
async fn earlier_raw_frames_do_not_confirm_the_next_draft() {
    for same_write in [false, true] {
        the_earlier_draft_cannot_confirm_the_next_one(DraftInput::Raw, same_write).await;
    }
}

#[tokio::test]
async fn earlier_typed_frames_do_not_confirm_the_next_draft() {
    for same_write in [false, true] {
        the_earlier_draft_cannot_confirm_the_next_one(DraftInput::Typed, same_write).await;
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
    /// The display timeout inside Devin's first update after the Enter, the composer row it paints
    /// after that timeout, and the end of the same update.
    const TIMEOUT: usize = 171;
    const COMPOSER: usize = 172;
    const CLOSE: usize = 173;

    /// The Windows console L50 journal of Devin 3000.15.14 (a18, signed build 31da8cb63), from its
    /// start at 120×30. The hook path's user folder is replaced with equal-width text.
    fn journal() -> Vec<Option<&'static [u8]>> {
        let log: &'static [u8] =
            include_bytes!("../../../../../../drivers/tests/cases/devin/agent/devin-m121.log");
        let mut bytes = log.strip_prefix(b"facade screen log\n").unwrap();
        let mut records = Vec::new();
        while !bytes.is_empty() {
            let (head, tail) =
                bytes.split_at(bytes.iter().position(|&byte| byte == b'\n').unwrap());
            bytes = &tail[1..];
            if head == b"sync_end" {
                records.push(None);
                continue;
            }
            let size = std::str::from_utf8(head.strip_prefix(b"output ").unwrap())
                .unwrap()
                .parse()
                .unwrap();
            let (output, tail) = bytes.split_at(size);
            bytes = tail.strip_prefix(b"\n").unwrap();
            records.push(Some(output));
        }
        assert_eq!(records.len(), 210);
        assert!(records[TIMEOUT].is_none());
        records
    }

    fn replay(actor: &mut Actor, record: Option<&[u8]>) {
        match record {
            Some(bytes) => {
                let event = actor.terminal.replay_read(bytes);
                actor.take_terminal(event);
            }
            None => actor.end_sync(),
        }
    }

    /// Replays the journal up to m121's draft, pastes m121, replays its draft and writes the Enter.
    async fn entered(
        home: &Path,
        messages: &Messages,
        records: &[Option<&[u8]>],
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (mut actor, mut cli) = test_actor_sized(home, messages, "devin", 120, 30).await;
        for record in &records[..DRAFT] {
            replay(&mut actor, *record);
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
            replay(&mut actor, *record);
        }
        assert!(actor.typist.owns_draft(), "{}", shown(&actor));
        advance_delivery(&mut actor, 200).await;
        assert_eq!(pending_delivery_bytes(&actor), 1, "Enter over the draft");
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\r");
        (actor, cli, settled)
    }

    // MSG-35 and TERM-57. Devin's first update after the Enter clears the composer and echoes the
    // prompt. The display timeout comes before Devin paints its native submission hint, "Guide
    // Devin while it works", in the composer row and closes the same update.
    #[tokio::test]
    async fn devin_m121_confirms_at_the_close_of_the_timed_out_update() {
        let records = journal();
        let home = facade_base::test_support::TestFolder::new("devin-m121-replay");
        let (messages, _) = messages();
        let (mut actor, _cli, settled) = entered(&home, &messages, &records).await;
        for record in &records[ENTER_AFTER..CLOSE] {
            replay(&mut actor, *record);
        }
        assert!(settled.borrow().is_none(), "not before the update closes");
        replay(&mut actor, records[CLOSE]);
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
        let composer = records[COMPOSER].unwrap();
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
                Some(other.as_slice())
            } else {
                *record
            };
            replay(&mut actor, record);
        }
        assert!(was_delivered(&settled));
    }
}

/// Checks when OpenCode confirms a folded paste and releases the next message.
mod m129 {
    use super::*;

    const M129: &str = "📨 Message m129 from command line · no reply address: answer in your terminal\n\
        perf-busy-50-30\ncount from 1 to 300, one number per line, no tools";
    const END_SYNC: &[u8] = b"\x1b[?2026l";

    /// The signed Windows L50 journal through m129's first submitted frame, starting at its blank
    /// 120×30 checkpoint. The workspace label is replaced with equal-width text.
    fn journal() -> [Option<&'static [u8]>; 27] {
        let mut bytes = include_bytes!(
            "../../../../../../drivers/tests/cases/opencode/agent/opencode-m129.log"
        )
        .strip_prefix(b"facade screen log\n")
        .unwrap();
        let records = std::array::from_fn(|_| {
            let (head, tail) =
                bytes.split_at(bytes.iter().position(|&byte| byte == b'\n').unwrap());
            bytes = &tail[1..];
            if head == b"sync_end" {
                return None;
            }
            let size = std::str::from_utf8(head.strip_prefix(b"output ").unwrap())
                .unwrap()
                .parse()
                .unwrap();
            let (output, tail) = bytes.split_at(size);
            bytes = tail.strip_prefix(b"\n").unwrap();
            Some(output)
        });
        assert!(bytes.is_empty());
        records
    }

    fn replay_read(actor: &mut Actor, bytes: &[u8]) {
        let event = actor.terminal.replay_read(bytes);
        actor.take_terminal(event);
    }

    async fn enter_ready(
        home: &Path,
        messages: &Messages,
        records: &[Option<&[u8]>; 27],
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (mut actor, mut cli) = test_actor_sized(home, messages, "opencode", 120, 30).await;
        for record in &records[..17] {
            match record {
                Some(bytes) => replay_read(&mut actor, bytes),
                None => actor.end_sync(),
            }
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
        // OpenCode replaced the paste, its symbol too, with its label: the screen moved after the
        // paste, and Enter follows once it is still, whatever it shows (MSG-36).
        replay_read(&mut actor, records[17].unwrap());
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
        records: &[Option<&[u8]>; 27],
    ) {
        issue_delivery(actor).await;
        expect_cli_input(cli, b"\r");
        for record in &records[18..25] {
            replay_read(actor, record.unwrap());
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
            assert!(records[25].is_none());
            if keep_timeout {
                actor.end_sync();
            }
            // Records 18–23 already report working before the open update in record 24.
            assert!(actor.state.native_working() && was_delivered(&first));
            assert!(next.borrow().is_none());
            if !keep_timeout {
                assert!(actor.pending_delivery.is_none());
            }

            replay_read(&mut actor, records[26].unwrap());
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
        let r26_open = records[26].unwrap().strip_suffix(END_SYNC).unwrap();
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
            replay_read(&mut actor, r26_open);
            actor.end_sync();
            advance_delivery(&mut actor, 200).await;
            assert!(was_delivered(&settled), "{name}");
            if !after.is_empty() {
                replay_read(&mut actor, &after);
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
        replay_read(&mut actor, records[24].unwrap());
        actor.end_sync();
        let restored = synchronized("\x1b[25;6H📨[Pasted ~3 lines]\x1b[25;23H");
        replay_read(
            &mut actor,
            &[records[26].unwrap(), restored.as_bytes()].concat(),
        );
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
