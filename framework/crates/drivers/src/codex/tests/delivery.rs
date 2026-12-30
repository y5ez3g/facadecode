//! Messages typed into Codex over its recorded screens. The kernel runs these tests where it
//! delivers messages.

#![cfg(test)]

use super::*;

// Codex 0.174.0 on Windows, 120 columns by 30 rows, typed with no wait before Enter: Codex
// took Enter as a line break. The working directory in the recording is renamed.
const CODEX_WINDOWS_DRAFT: &str = "📨 Message m1 from command line\n\
     FW272 smoke: call your exec tool once with exactly this code: \
     text(ALL_TOOLS.map(t => t.name).join('\\n')) Then reply with exactly DONE.";

/// Types the recorded Codex draft into the recorded empty input and issues its first Enter.
async fn codex_windows_first_enter(
    home: &Path,
    messages: &Messages,
    frames: &[&[u8]],
    deadline: Instant,
    text: &str,
) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
    let (mut actor, mut cli) = test_actor_sized(home, messages, "codex", 120, 30).await;
    let program = crate::runtime::catalog::cli_if_valid(Some("codex"));
    // Codex's Windows console settings, on every host playing the recorded output.
    let console = facade_kernel::interface::typing::ConsoleTyping {
        per_char: Duration::from_millis(3),
        records_above_bmp: true,
        line_break: facade_base::terminal::KeyRecord::enter("Shift+Enter"),
        key_records: false,
    };
    actor.typist = Typist::new(program, Some(console), messages.delivery_handle());
    replay_output(&mut actor, &mut cli, &frames[..107]).await;
    // Codex asked for the terminal's device attributes as it started; the answer went first.
    expect_cli_input(&mut cli, b"\x1b[?6c");
    let (kept, settled) = post_new(messages, message(0, "a1"));
    actor.typist.deliver(MessageTyping::new(
        text.into(),
        number(&kept),
        deadline,
        Submission {
            text: text.into(),
            sender: Sender::person(),
        },
    ));
    until_offered(&mut actor).await;
    let paste = actor.pending_delivery.as_ref().unwrap();
    assert!(matches!(paste.kind, DeliveryWrite::Paste));
    let bytes = paste.write.clone();
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, &bytes);
    replay_header(&mut actor, &mut cli, text.chars().next().unwrap()).await;
    replay_output(&mut actor, &mut cli, &frames[107..113]).await;
    for _ in 0..400 {
        actor.type_next();
        if actor.pending_delivery.is_some() {
            break;
        }
        tokio::time::advance(Duration::from_millis(5)).await;
    }
    let enter = actor.pending_delivery.as_ref().expect("the first Enter");
    assert!(matches!(enter.kind, DeliveryWrite::Submit));
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, b"\r");
    (actor, cli, settled)
}

/// MSG-35, MSG-36, MSG-37, MSG-54. Windows Codex 0.174.0 shifted the whole message up
/// one row and inserted a blank line. Do not retry or report success on that screen.
#[tokio::test(start_paused = true)]
async fn codex_on_windows_line_break_is_never_recorded_as_delivered() {
    let (keep_clock, blocked) = hold_clock();
    let home = facade_base::test_support::TestFolder::new("actor-codex-line-break");
    let (messages, _) = messages();
    let frames = recorded_output(include_bytes!(
        "../cases/agent/codex-0.174.0-win32-line-break.log"
    ));
    assert_eq!(frames.len(), 116);
    let deadline = Instant::now() + Duration::from_secs(30);
    let (mut actor, mut cli, settled) =
        codex_windows_first_enter(&home, &messages, &frames, deadline, CODEX_WINDOWS_DRAFT).await;
    replay_output(&mut actor, &mut cli, &frames[113..]).await;
    // The text moved up a row and still shows: the box is not empty (MSG-35).
    tokio::time::advance(Duration::from_secs(6)).await;
    actor.type_next();
    assert!(actor.pending_delivery.is_none() && settled.borrow().is_none());
    let mut wrote = Vec::new();
    tokio::time::advance(deadline - Instant::now()).await;
    for _ in 0..50 {
        actor.type_next();
        if let Some(write) = actor.pending_delivery.as_ref() {
            let bytes = write.write.clone();
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, &bytes);
            wrote.extend(bytes);
        }
        if settled.borrow().is_some() {
            break;
        }
        tokio::time::advance(Duration::from_millis(100)).await;
    }
    // The reading does not show the draft as the message's own, so the typist leaves it.
    assert!(wrote.is_empty(), "{wrote:?}");
    assert!(
        matches!(
            settled.borrow().as_ref(),
            Some(Settled::Kept(message))
                if message.delivery.status == DeliveryStatus::Failure
                    && message.delivery.reason
                        == Some(DeliveryFailure::SubmissionUnconfirmed)
        ),
        "{:?}",
        settled.borrow()
    );
    drop(keep_clock);
    blocked.await.unwrap();
}

/// MSG-33: on its recorded Windows screens, Codex gets a message that ends in line breaks and other
/// whitespace as the same keys as the message without them, the space after its last visible
/// character included. The first Enter goes over the drawn draft.
#[tokio::test(start_paused = true)]
async fn msg_33_a_message_that_ends_in_line_breaks_is_submitted_on_windows() {
    let (keep_clock, blocked) = hold_clock();
    let codex = recorded_output(include_bytes!(
        "../cases/agent/codex-0.174.0-win32-line-break.log"
    ));
    for ending in ["\n", "\r\n", "\r", "\n\n\n", " \n\t"] {
        let home = facade_base::test_support::TestFolder::new("actor-codex-final-line-break");
        let (posts, _) = messages();
        let deadline = Instant::now() + Duration::from_secs(30);
        let text = format!("{CODEX_WINDOWS_DRAFT}{ending}");
        codex_windows_first_enter(&home, &posts, &codex, deadline, &text).await;
    }
    drop(keep_clock);
    blocked.await.unwrap();
}

/// MSG-33, MSG-34. On a Windows console in a terminal 60 columns wide, as recorded, a message's
/// last row and the space after it can fill the input's width: Codex 0.174.0 then draws the caret
/// on the blank row under it, with no terminal wrap or line feed. Enter goes, also for a message
/// that ended in a line break, which is typed without it.
#[tokio::test(start_paused = true)]
async fn msg_34_a_message_that_fills_its_last_row_is_submitted_on_windows() {
    let (keep_clock, blocked) = hold_clock();
    let codex = recorded_output(include_bytes!(
        "../cases/agent/codex-0.174.0-win32-full-row.log"
    ));
    assert_eq!(codex.len(), 432);
    for ending in ["", "\n"] {
        let text = format!(
            "📨 Message m38 from command line\n\
             width 60 try 1 : reply with one word in the terminal: ok{ending}"
        );
        let shift_enter = facade_base::terminal::KeyRecord::enter("Shift+Enter").unwrap();
        enter_goes_after_a_full_last_row("codex", shift_enter, &codex, 419, text).await;
    }
    drop(keep_clock);
    blocked.await.unwrap();
}

const CODEX_WINDOWS_M47: &[u8] = include_bytes!("../cases/input/codex-0.171.0-win32-m47-paste.log");
const CODEX_WINDOWS_M40: &[u8] = include_bytes!("../cases/input/codex-0.171.0-win32-m40-paste.log");
const CODEX_WINDOWS_M47_TEXT: &str = "📨 Message m47 from command line · no reply address: answer in your terminal\nperf-busy-25-16\ncount from 1 to 300, one number per line, no tools";
const CODEX_WINDOWS_M40_TEXT: &str = "📨 Message m40 from command line · no reply address: answer in your terminal\nperf-busy-25-4\ncount from 1 to 300, one number per line, no tools";
const CODEX_WINDOWS_COMPOSER: &str = "\x1b[25;1H\x1b[2K\x1b[26;1H\x1b[2K\x1b[27;1H\x1b[2K› \x1b[2mAsk Codex to do anything\x1b[0m\x1b[29;3HGPT-6-Luna low · ~\x1b[30;95H⚠ 2 warnings · f2 to view\x1b[27;3H";

async fn codex_console_paste(
    home: &Path,
    text: &str,
) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
    let delivery_time = Duration::from_secs(30);
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_sized(home, &messages, "codex", 120, 30).await;
    let program = crate::runtime::catalog::cli_if_valid(Some("codex"));
    let console = &facade_kernel::interface::typing::rule(program.unwrap()).windows;
    actor.typist = Typist::new(
        program,
        Some(facade_kernel::interface::typing::ConsoleTyping {
            per_char: Duration::from_millis(console.per_char_ms),
            records_above_bmp: console.records_above_bmp,
            line_break: facade_base::terminal::KeyRecord::enter("Shift+Enter"),
            key_records: false,
        }),
        messages.delivery_handle(),
    );
    read_output(
        &mut actor,
        &mut cli,
        synchronized(CODEX_WINDOWS_COMPOSER).as_bytes(),
    )
    .await;
    assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

    let (kept, settled) = post_new(&messages, message(0, "a1"));
    let typing = MessageTyping::new(
        text.into(),
        number(&kept),
        Instant::now() + delivery_time,
        Submission {
            text: text.into(),
            sender: Sender::person(),
        },
    );
    actor.typist.deliver(typing);
    until_offered(&mut actor).await;
    let paste = actor.pending_delivery.as_ref().unwrap().write.clone();
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, &paste);
    // These journals predate split writes. Supply the first character alone before
    // replaying the recorded output for the rest of the paste.
    let head = text.chars().next().unwrap();
    let first = synchronized(&format!("\x1b7\x1b[27;3H\x1b[K{head}\x1b8"));
    read_output(&mut actor, &mut cli, first.as_bytes()).await;
    until_offered(&mut actor).await;
    let body = actor
        .pending_delivery
        .as_ref()
        .expect("after header")
        .write
        .clone();
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, &body);
    (actor, cli, settled)
}

async fn replay_codex_console_paste(actor: &mut Actor, cli: &mut TestCli, log: &[u8]) {
    let mut timeouts = 0;
    for record in records(log) {
        if let Record::Output(bytes) = record {
            for chunk in bytes.chunks(512) {
                read_output(actor, cli, chunk).await;
            }
        } else {
            assert_eq!(record, Record::SyncEnd);
            feed(actor, record);
            timeouts += 1;
        }
    }
    assert_eq!(timeouts, 6);
    assert!(actor.screen().screen().output_frame_complete());
}

/// MSG-34. The Windows L25 captures for m40 and m47 close six stalled updates before the
/// literal echo.
#[tokio::test]
async fn msg_34_codex_console_submits_each_complete_literal_draft_after_sync_timeouts() {
    for (log, text) in [
        (CODEX_WINDOWS_M47, CODEX_WINDOWS_M47_TEXT),
        (CODEX_WINDOWS_M40, CODEX_WINDOWS_M40_TEXT),
    ] {
        let home = facade_base::test_support::TestFolder::new("actor-codex-console-literal");
        let (mut actor, mut cli, settled) = codex_console_paste(&home, text).await;
        let pasted = actor.terminal.input_through();
        replay_codex_console_paste(&mut actor, &mut cli, log).await;
        assert!(settled.borrow().is_none());
        actor.type_next();
        advance_delivery(&mut actor, 2000).await;
        write_automatic_submission(&mut actor, &mut cli).await;
        let empty = synchronized(CODEX_WINDOWS_COMPOSER);
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        actor.type_next();
        advance_delivery(&mut actor, 200).await;
        assert!(was_delivered(&settled));
        assert_eq!(actor.terminal.input_through(), pasted + 1);
        assert!(actor.pending_delivery.is_none());
    }
}

/// MSG-36. Enter waits for a frame that shows the paste.
#[tokio::test]
async fn msg_36_codex_console_enters_only_after_a_frame_shows_the_paste() {
    let home = facade_base::test_support::TestFolder::new("actor-codex-unshown-paste");
    let (mut actor, mut cli, settled) = codex_console_paste(&home, CODEX_WINDOWS_M47_TEXT).await;
    let pending = actor.terminal.input_through();
    advance_delivery(&mut actor, 1200).await;
    assert!(actor.pending_delivery.is_none());
    assert_eq!(actor.terminal.input_through(), pending);
    assert!(settled.borrow().is_none());
    replay_codex_console_paste(&mut actor, &mut cli, CODEX_WINDOWS_M47).await;
    write_automatic_submission(&mut actor, &mut cli).await;
}

/// Checks submission when ConPTY leaves part of the Codex draft undrawn.
mod codex_m307 {
    use super::*;

    /// m307 as the orchestrator sent it to the smoke test's driver. Codex shows it in rows 24
    /// to 27, its body wrapped at the screen's width.
    const M307: &str = "📨 Message m307 from command line\n\
        PHASE2: Send \"What is 1+1?\" with send_message to EVERY agent you started in PHASE 1 (all \
        100 agents, in order, in batches of 10; you may make 10 calls in one response). Do NOT reply \
        to their 📨 messages; keep count of replies and notices. When all have replied or I tell you \
        time is up, print \"PHASE2_DONE replies=R\" and wait for PHASE3.";
    /// The journal's last complete frame before m307's paste, and the record that closes the
    /// frame drawing all of m307.
    const BEFORE_PASTE: usize = 6994;
    const DRAWN: usize = 7006;

    /// The Windows console journal of the smoke test's driver, Codex with a DeepSeek model, at
    /// 120×30 in the signed build ae3afa990, from its start through the frame that draws m307.
    /// The working folder's name is replaced with equal-width text.
    fn journal() -> Vec<Record<'static>> {
        let records = records(include_bytes!("../cases/agent/codex-m307.log"));
        assert_eq!(records.len(), DRAWN);
        records
    }

    // MSG-34. Codex drew m307's first row over a history row that held the same letters in
    // columns 12 and 29, and ConPTY moved over those two cells without printing them. The rest
    // of the row and the draft's last glyph were printed after the paste, so the draft shows
    // the paste's end and the Enter follows it.
    #[tokio::test]
    async fn msg_34_codex_m307_gets_its_enter_over_letters_conpty_left_unprinted() {
        let records = journal();
        let home = facade_base::test_support::TestFolder::new("codex-m307-replay");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &messages, "codex", 120, 30).await;
        let program = crate::runtime::catalog::cli_if_valid(Some("codex"));
        // Codex's Windows console typing, on every host playing the recorded output.
        let console = facade_kernel::interface::typing::ConsoleTyping {
            per_char: Duration::from_millis(3),
            records_above_bmp: true,
            line_break: facade_base::terminal::KeyRecord::enter("Shift+Enter"),
            key_records: false,
        };
        actor.typist = Typist::new(program, Some(console), messages.delivery_handle());
        for record in &records[..BEFORE_PASTE] {
            feed(&mut actor, *record);
            read_queued_input(&mut actor, &mut cli).await;
        }
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

        let (kept, settled) = post_new(&messages, message(0, "a1"));
        actor.typist.deliver(MessageTyping::new(
            M307.into(),
            number(&kept),
            Instant::now() + Duration::from_secs(30),
            Submission {
                text: M307.into(),
                sender: Sender::person(),
            },
        ));
        until_offered(&mut actor).await;
        let paste = actor.pending_delivery.as_ref().expect("m307's paste");
        assert!(matches!(paste.kind, DeliveryWrite::Paste));
        let bytes = paste.write.clone();
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, &bytes);
        replay_header(&mut actor, &mut cli, M307.chars().next().unwrap()).await;
        for record in &records[BEFORE_PASTE..] {
            feed(&mut actor, *record);
        }
        assert!(actor.typist.owns_draft(), "{}", shown(&actor));

        for _ in 0..400 {
            actor.type_next();
            if actor.pending_delivery.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let enter = actor
            .pending_delivery
            .as_ref()
            .expect("the Enter over m307's draft");
        assert!(matches!(enter.kind, DeliveryWrite::Submit));
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\r");
        assert!(
            settled.borrow().is_none(),
            "delivered only once Codex shows it"
        );
    }
}

/// Checks when Codex can submit a wrapped draft and when an edit must stop submission.
mod codex_w264_a1 {
    use super::*;

    /// The opening message the W264-75 run's driver sent to seat 2: one line of 633 characters,
    /// under Facade's header, with the run's token replaced by text of equal length. Codex
    /// shows the header in row 21 and wraps the body at its own word breaks over rows 22 to 27.
    const M2: &str = "📨 Message m2 from command line\n\
        Facade flower test flower-0000e000000-0000. The rule: whenever a message arrives whose \
        text is exactly `FLOWER flower-0000e000000-0000 <number>`, choose one agent at random \
        from your list_agents answer, never yourself, and call send_message with its address and \
        exactly the same text. Pass on only the flowers you receive: never start one or change \
        its number. Do nothing else: do not reply to the sender, run commands or edit files. \
        Each message arrives by itself as your next input once your turn has ended, so never \
        wait or poll for one. Now call list_agents once, send no message, and end your turn by \
        writing the one word ready.";
    /// An opening message in Chinese with no space in it, longer than a row of Codex's input.
    const M2_HAN: &str = "📨 Message m2 from command line\n\
        请把这条消息当成一次中文开场消息的测试：它比输入框的一行还长，命令行会在两个汉字之间自己折行，\
        那里原文既没有空格也没有换行。读完以后不用做任何事，只回复一个字：好。";
    /// The journal's last frame before m2's paste, with the input empty, and the record that
    /// closes the frame the daemon read when m2's deadline passed.
    const BEFORE_PASTE: usize = 100;
    const DRAWN: usize = 319;

    /// The Windows console journal of seat 2 in the W264-75 run, Codex 0.174.0 with a DeepSeek
    /// model, at 120×30 in the build b6c4f1d59 while 75 agents started, from its start through
    /// the frame the daemon read when m2's deadline passed. The working folder's name and the
    /// run's token are replaced with equal-width text.
    fn journal() -> Vec<Record<'static>> {
        let records = records(include_bytes!("../cases/agent/codex-w264-a1.log"));
        assert_eq!(records.len(), DRAWN);
        records
    }

    /// Plays the journal until Codex waits with its input empty, then types `text` as m2 with
    /// Codex's Windows console typing, on every host playing the recorded output, and reads the
    /// paste from the CLI's input.
    async fn paste_m2(
        home: &Path,
        messages: &Messages,
        records: &[Record<'_>],
        text: &str,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let deadline = Instant::now() + Duration::from_secs(30);
        paste_after(home, messages, &records[..BEFORE_PASTE], text, deadline).await
    }

    /// Plays `before` from a journal's start, which ends with Codex waiting with its input
    /// empty, then types `text` with Codex's Windows console typing, due by `deadline`, on
    /// every host playing the recorded output, and reads the paste from the CLI's input.
    async fn paste_after(
        home: &Path,
        messages: &Messages,
        before: &[Record<'_>],
        text: &str,
        deadline: Instant,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (actor, cli, settled, _) = paste_numbered(home, messages, before, text, deadline).await;
        (actor, cli, settled)
    }

    /// As `paste_after`, and also the number of the message it pastes.
    async fn paste_numbered(
        home: &Path,
        messages: &Messages,
        before: &[Record<'_>],
        text: &str,
        deadline: Instant,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>, u64) {
        let (mut actor, mut cli) = test_actor_sized(home, messages, "codex", 120, 30).await;
        let program = crate::runtime::catalog::cli_if_valid(Some("codex"));
        let console = facade_kernel::interface::typing::ConsoleTyping {
            per_char: Duration::from_millis(3),
            records_above_bmp: true,
            line_break: facade_base::terminal::KeyRecord::enter("Shift+Enter"),
            key_records: false,
        };
        actor.typist = Typist::new(program, Some(console), messages.delivery_handle());
        for record in before {
            feed(&mut actor, *record);
            read_queued_input(&mut actor, &mut cli).await;
        }
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

        let (kept, settled) = post_new(messages, message(0, "a1"));
        let number = number(&kept);
        actor.typist.deliver(MessageTyping::new(
            text.into(),
            number,
            deadline,
            Submission {
                text: text.into(),
                sender: Sender::person(),
            },
        ));
        until_offered(&mut actor).await;
        let paste = actor.pending_delivery.as_ref().expect("m2's paste");
        assert!(matches!(paste.kind, DeliveryWrite::Paste));
        let bytes = paste.write.clone();
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, &bytes);
        replay_header(&mut actor, &mut cli, text.chars().next().unwrap()).await;
        (actor, cli, settled, number)
    }

    /// Whether the typist's next write, within two seconds, is Enter.
    async fn enter_follows(actor: &mut Actor) -> bool {
        for _ in 0..400 {
            actor.type_next();
            if let Some(write) = &actor.pending_delivery {
                return matches!(write.kind, DeliveryWrite::Submit);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        false
    }

    // MSG-34. While Codex drew m2 under load, its synchronized updates outlasted their timeout
    // 15 times. Even without any paint since the paste, the last frame shows the whole paste,
    // its body wrapped at Codex's word breaks, with the caret after the typed space, and the
    // paste is the terminal's last input, so Enter follows.
    #[tokio::test]
    async fn msg_34_codex_gets_its_enter_over_a_wrapped_draft_without_paint() {
        let records = journal();
        let home = facade_base::test_support::TestFolder::new("codex-w264-a1-replay");
        let (messages, _) = messages();
        let (mut actor, mut cli, settled) = paste_m2(&home, &messages, &records, M2).await;
        for record in &records[BEFORE_PASTE..] {
            feed(&mut actor, *record);
        }

        assert!(enter_follows(&mut actor).await, "the Enter over m2's draft");
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\r");
        assert!(
            settled.borrow().is_none(),
            "delivered only once Codex shows it"
        );
    }

    // MSG-34. Codex wraps a Chinese message between two characters, where the text has no
    // space, and the update that draws it outlasts its timeout. The literal draft still shows
    // the whole paste, so Enter follows.
    #[tokio::test]
    async fn msg_34_codex_gets_its_enter_over_a_chinese_draft_wrapped_between_two_characters() {
        let records = journal();
        let home = facade_base::test_support::TestFolder::new("codex-w264-a1-chinese");
        let (messages, _) = messages();
        let (mut actor, mut cli, settled) = paste_m2(&home, &messages, &records, M2_HAN).await;
        let body = M2_HAN.split_once('\n').unwrap().1;
        let (first, second) = body.split_at(body.char_indices().nth(57).unwrap().0);
        // After the prompt, each character takes two cells and the typed space one.
        let caret = 4 + 2 * second.chars().count();
        let frame = format!(
            "\x1b[?2026h\x1b[24;1H\x1b[2K{rule}\x1b[25;1H\x1b[2K› 📨 Message m2 from command line\
             \x1b[26;1H\x1b[2K  {first}\x1b[27;1H\x1b[2K  {second}\x1b[27;{caret}H",
            rule = "─".repeat(120),
        );
        feed(&mut actor, Record::Output(frame.as_bytes()));
        feed(&mut actor, Record::SyncEnd);
        let caret_only = format!("\x1b[?2026h\x1b[27;{caret}H\x1b[?25h\x1b[?2026l");
        feed(&mut actor, Record::Output(caret_only.as_bytes()));

        assert!(enter_follows(&mut actor).await, "the Enter over m2's draft");
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\r");
        assert!(
            settled.borrow().is_none(),
            "delivered only once Codex shows it"
        );
    }

    // MSG-34, MSG-39. A person's keys after the paste leave the draft as it was, but the paste
    // is no longer the terminal's last input, the typist no longer owns the draft, and the
    // delivery now needs a frame drawn after its own keys, so its literal draft gets no Enter.
    // Each of these holds it back alone; the typist's tests check the first two one at a time.
    #[tokio::test]
    async fn msg_34_codex_gets_no_enter_over_a_literal_draft_after_a_person_s_keys() {
        let records = journal();
        let home = facade_base::test_support::TestFolder::new("codex-w264-a1-person-keys");
        let (messages, _) = messages();
        let (mut actor, mut cli, settled) = paste_m2(&home, &messages, &records, M2).await;
        write_person_bytes(&mut actor, &mut cli, b"x\x7f").await;
        for record in &records[BEFORE_PASTE..] {
            feed(&mut actor, *record);
        }
        assert!(shown(&actor).contains("📨 Message m2"));
        assert_unconfirmed_paste(&settled, false);
        assert!(!enter_follows(&mut actor).await);
    }

    // MSG-34. A person's Backspaces after the paste take its final period and typed space away,
    // and the draft no longer shows the paste, so it gets no Enter.
    #[tokio::test]
    async fn msg_34_codex_gets_no_enter_over_a_draft_a_person_edited() {
        let records = journal();
        let home = facade_base::test_support::TestFolder::new("codex-w264-a1-person-edit");
        let (messages, _) = messages();
        let (mut actor, mut cli, _settled) = paste_m2(&home, &messages, &records, M2).await;
        write_person_bytes(&mut actor, &mut cli, b"\x7f\x7f").await;
        for record in &records[BEFORE_PASTE..] {
            feed(&mut actor, *record);
        }
        feed(
            &mut actor,
            Record::Output(b"\x1b[?2026h\x1b[27;59H \x1b[27;59H\x1b[?2026l"),
        );
        assert!(shown(&actor).contains(" word ready"));

        assert!(!enter_follows(&mut actor).await);
    }

    /// Five Codex seats of the two W264-75 runs whose opening message failed. Codex took the
    /// message's keys so slowly under load that its draft was still growing when the deadline
    /// passed, and it first showed the whole message in the frame the daemon read then, each
    /// journal's last record. Each agent had its own message number. The working folders and
    /// the runs' tokens are replaced with equal-width text, so each body is M2's.
    const SLOW_SEATS: [(&str, u32, &[u8]); 5] = [
        (
            "W264-75 a42",
            42,
            include_bytes!("../cases/agent/codex-w264-75-a42.log"),
        ),
        (
            "W264-75 a46",
            46,
            include_bytes!("../cases/agent/codex-w264-75-a46.log"),
        ),
        (
            "W264-75-b a42",
            42,
            include_bytes!("../cases/agent/codex-w264-75b-a42.log"),
        ),
        (
            "W264-75-b a49",
            50,
            include_bytes!("../cases/agent/codex-w264-75b-a49.log"),
        ),
        (
            "W264-75-b a74",
            54,
            include_bytes!("../cases/agent/codex-w264-75b-a74.log"),
        ),
    ];

    /// How many of `records` Codex had drawn when it last waited with its input empty before it
    /// showed any of `text`: where the typist pasted it.
    fn paste_point(records: &[Record<'_>], text: &str) -> usize {
        let mut screen = facade_screen::Screen::new(120, 30, 0);
        let mut empty = None;
        for (index, record) in records.iter().enumerate() {
            let _ = match record {
                Record::Output(bytes) => screen.feed(bytes),
                Record::SyncEnd => screen.end_synchronized_update(),
                Record::Resize(..) => panic!("these journals keep their size"),
            };
            if crate::runtime::agent::reading::visible(&screen)
                .contains(text.chars().next().unwrap())
            {
                return empty.expect("a complete frame before the draft");
            }
            if screen.output_frame_complete() {
                empty = Some(index + 1);
            }
        }
        panic!("no frame shows the message")
    }

    // MSG-55. Codex first showed the complete message after the original deadline. Replay each
    // seat in order. The deadline set at paste start must cover the final frame and Enter.
    // Pause the clock after writing the paste so that host load cannot change the test.
    #[tokio::test]
    async fn msg_55_codex_gets_its_enter_over_a_draft_that_grew_past_its_deadline() {
        let body = M2.split_once('\n').unwrap().1;
        let mut missed = Vec::new();
        for (seat, number, log) in SLOW_SEATS {
            let records = records(log);
            let text = format!("📨 Message m{number} from command line\n{body}");
            let pasted = paste_point(&records, &text);
            let home = facade_base::test_support::TestFolder::new("codex-w264-slow-draft");
            let (messages, _) = messages();
            let deadline = Instant::now() + Duration::from_secs(10);
            let (mut actor, mut cli, settled) =
                paste_after(&home, &messages, &records[..pasted], &text, deadline).await;
            tokio::time::pause();
            let (last, growing) = records[pasted..].split_last().unwrap();
            for record in growing {
                feed(&mut actor, *record);
                actor.type_next();
                assert!(
                    actor.pending_delivery.is_none(),
                    "{seat}: no key over part of it"
                );
            }
            assert!(
                Instant::now() < deadline,
                "{seat}: the draft grew before the deadline"
            );
            tokio::time::sleep_until(deadline + Duration::from_millis(100)).await;
            feed(&mut actor, *last);
            if !enter_follows(&mut actor).await {
                missed.push(seat);
                tokio::time::resume();
                continue;
            }
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, b"\r");
            assert!(
                settled.borrow().is_none(),
                "{seat}: delivered once Codex shows it"
            );
            tokio::time::resume();
        }
        assert!(
            missed.is_empty(),
            "no Enter over the whole draft: {missed:?}"
        );
    }

    // MSG-55. The slow seat finishes drawing after the initial deadline and both grace periods.
    // The sender still waits for the transfer allowance set at paste start.
    #[tokio::test]
    async fn msg_55_a_waiting_send_is_delivered_after_its_draft_grew_past_its_deadline() {
        let body = M2.split_once('\n').unwrap().1;
        let (seat, number, log) = SLOW_SEATS[0];
        let records = records(log);
        let text = format!("📨 Message m{number} from command line\n{body}");
        let pasted = paste_point(&records, &text);
        let home = facade_base::test_support::TestFolder::new("codex-w264-slow-send");
        let (messages, _) = messages();
        let deadline = Instant::now() + Duration::from_secs(10);
        let (mut actor, mut cli, settled, kept) =
            paste_numbered(&home, &messages, &records[..pasted], &text, deadline).await;
        tokio::time::pause();
        let backstop = tokio::spawn({
            let messages = messages.clone();
            let mut settled = settled.clone();
            async move {
                messages
                    .settle_by_deadline(kept, &mut settled, deadline)
                    .await
            }
        });
        let (last, growing) = records[pasted..].split_last().unwrap();
        for record in growing {
            feed(&mut actor, *record);
            actor.type_next();
            assert!(
                actor.pending_delivery.is_none(),
                "{seat}: no key over part of it"
            );
        }
        assert!(
            Instant::now() < deadline,
            "{seat}: the draft grew before the deadline"
        );
        let graces = RESPONSE_GRACE * 2;
        tokio::time::sleep_until(deadline + graces + Duration::from_millis(250)).await;
        assert!(
            settled.borrow().is_none(),
            "{seat}: the backstop waits for the moved deadline"
        );

        feed(&mut actor, *last);
        assert!(
            enter_follows(&mut actor).await,
            "{seat}: Enter over the whole draft"
        );
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\r");
        // Restore this seat's actual recorded prompt and neighboring lines, which
        // differ from the prompt in the separate Windows L25 recording.
        let mut original = facade_screen::Screen::new(120, 30, 0);
        for record in &records[..pasted] {
            if let Record::Output(output) = record {
                original.feed(output);
            }
        }
        let previous = crate::runtime::agent::reading::visible(&original);
        let empty = synchronized(&format!(
            "\x1b[2J\x1b[H{}",
            previous.trim_end().replace('\n', "\r\n")
        ));
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        actor.type_next();
        tokio::time::advance(Duration::from_millis(200)).await;
        actor.type_next();
        assert!(was_delivered(&settled), "{seat}: delivered");
        backstop.await.unwrap();
    }
}
