use super::*;

/// The opening message the W264-75 run's driver sent to seat 2: one line of 633 characters, under
/// Facade's header, with the run's token replaced by text of equal length. Codex shows the header in
/// row 21 and wraps the body at its own word breaks over rows 22 to 27.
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
/// The journal's last frame before m2's paste, with the input empty, and the record that closes the
/// frame the daemon read when m2's deadline passed.
const BEFORE_PASTE: usize = 100;
const DRAWN: usize = 319;

/// The Windows console journal of seat 2 in the W264-75 run, Codex 0.174.0 with a DeepSeek model,
/// at 120×30 in the build b6c4f1d59 while 75 agents started, from its start through the frame the
/// daemon read when m2's deadline passed. The working folder's name and the run's token are
/// replaced with equal-width text.
fn journal() -> Vec<Option<&'static [u8]>> {
    let records = records_of(include_bytes!("codex-w264-a1.log"));
    assert_eq!(records.len(), DRAWN);
    records
}

/// The records of a Windows console journal: each terminal output, or None where a synchronized
/// update ended.
fn records_of(log: &'static [u8]) -> Vec<Option<&'static [u8]>> {
    let mut bytes = log.strip_prefix(b"facade screen log\n").unwrap();
    let mut records = Vec::new();
    while !bytes.is_empty() {
        let (head, tail) = bytes.split_at(bytes.iter().position(|&byte| byte == b'\n').unwrap());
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

/// Plays the journal until Codex waits with its input empty, then types `text` as m2 with Codex's
/// Windows console typing, on every host playing the recorded output, and reads the paste from
/// the CLI's input.
async fn paste_m2(
    home: &Path,
    messages: &Messages,
    records: &[Option<&'static [u8]>],
    text: &str,
) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
    let deadline = Instant::now() + Duration::from_secs(30);
    paste_after(home, messages, &records[..BEFORE_PASTE], text, deadline).await
}

/// Plays `before` from a journal's start, which ends with Codex waiting with its input empty, then
/// types `text` with Codex's Windows console typing, due by `deadline`, on every host playing the
/// recorded output, and reads the paste from the CLI's input.
async fn paste_after(
    home: &Path,
    messages: &Messages,
    before: &[Option<&'static [u8]>],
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
    before: &[Option<&'static [u8]>],
    text: &str,
    deadline: Instant,
) -> (Actor, TestCli, watch::Receiver<Option<Settled>>, u64) {
    let (mut actor, mut cli) = test_actor_sized(home, messages, "codex", 120, 30).await;
    let rule = facade_rules::find("codex").unwrap().unwrap();
    let console = facade_rules::ConsoleTyping {
        per_char: Duration::from_millis(3),
        records_above_bmp: true,
        line_break: Some(facade_base::terminal::KeyRecord::SHIFT_ENTER),
        burst_end_key: Some(facade_base::terminal::KeyRecord::RIGHT),
        key_records: false,
    };
    actor.typist = Typist::new(
        &actor.id,
        Some(rule),
        Some(console),
        messages.delivery_handle(),
    );
    for record in before {
        replay(&mut actor, *record);
        read_queued_probe_input(&mut actor, &mut cli).await;
    }
    assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

    let (kept, settled) = post_new(messages, message(0, "a1"));
    let number = crate::messages::number(&kept);
    actor.typist.deliver(MessageTyping::new(
        text.into(),
        number,
        deadline,
        Submission {
            text: text.into(),
            sender: Sender::person(),
        },
    ));
    actor.type_next();
    let paste = actor.pending_delivery.as_ref().expect("m2's paste");
    assert!(matches!(paste.kind, DeliveryWrite::Paste));
    let bytes = paste.write.clone();
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, &bytes);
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

/// The frame the actor reads now: a draft whose paint since the paste is gone.
fn read_without_paint(actor: &Actor) -> facade_rules::BoxReading {
    let reading = actor.read_screen_input();
    assert_eq!(reading.info.state, InputState::Draft);
    assert_eq!(
        reading.paste_drawing, None,
        "the timeouts discarded the paste's paint"
    );
    reading
}

// MSG-34. While Codex drew m2 under load, its synchronized updates outlasted their timeout 15
// times, and each timeout discarded the paint observed since the paste. Codex printed only the
// cells that changed, so in the last frame only the end of the last row counts as painted after
// the paste. That frame still shows the whole paste, its body wrapped at Codex's word breaks, with
// the caret after the typed space, and the paste is the terminal's last input, so Enter follows.
#[tokio::test]
async fn msg_34_codex_gets_its_enter_over_a_wrapped_draft_whose_paint_timed_out() {
    let records = journal();
    let home = crate::test_folder::TestFolder::new("codex-w264-a1-replay");
    let (messages, _) = messages();
    let (mut actor, mut cli, settled) = paste_m2(&home, &messages, &records, M2).await;
    for record in &records[BEFORE_PASTE..] {
        replay(&mut actor, *record);
    }
    read_without_paint(&actor);

    assert!(enter_follows(&mut actor).await, "the Enter over m2's draft");
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, b"\r");
    assert!(
        settled.borrow().is_none(),
        "delivered only once Codex shows it"
    );
}

// MSG-34. Codex wraps a Chinese message between two characters, where the text has no space, and
// the update that draws it outlasts its timeout. The literal draft still shows the whole paste, so
// Enter follows.
#[tokio::test]
async fn msg_34_codex_gets_its_enter_over_a_chinese_draft_wrapped_between_two_characters() {
    let records = journal();
    let home = crate::test_folder::TestFolder::new("codex-w264-a1-chinese");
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
    replay(&mut actor, Some(frame.as_bytes()));
    replay(&mut actor, None);
    let caret_only = format!("\x1b[?2026h\x1b[27;{caret}H\x1b[?25h\x1b[?2026l");
    replay(&mut actor, Some(caret_only.as_bytes()));
    read_without_paint(&actor);

    assert!(enter_follows(&mut actor).await, "the Enter over m2's draft");
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, b"\r");
    assert!(
        settled.borrow().is_none(),
        "delivered only once Codex shows it"
    );
}

// MSG-34, MSG-39. A person's keys after the paste leave the draft as it was, but the paste is no
// longer the terminal's last input, the typist no longer owns the draft, and the delivery now needs
// a frame drawn after its own keys, so its literal draft gets no Enter. Each of these holds it back
// alone; the typist's tests check the first two one at a time.
#[tokio::test]
async fn msg_34_codex_gets_no_enter_over_a_literal_draft_after_a_person_s_keys() {
    let records = journal();
    let home = crate::test_folder::TestFolder::new("codex-w264-a1-person-keys");
    let (messages, _) = messages();
    let (mut actor, mut cli, _settled) = paste_m2(&home, &messages, &records, M2).await;
    write_person_bytes(&mut actor, &mut cli, b"x\x7f").await;
    for record in &records[BEFORE_PASTE..] {
        replay(&mut actor, *record);
    }
    let rule = facade_rules::find("codex").unwrap().unwrap();
    let reading = read_without_paint(&actor);
    assert!(reading.shows_literal_paste(&rule.paste, &format!("{M2} ")));

    assert!(!enter_follows(&mut actor).await);
}

// MSG-34. A person's Backspaces after the paste take its final period and typed space away, and the
// draft no longer shows the paste, so it gets no Enter.
#[tokio::test]
async fn msg_34_codex_gets_no_enter_over_a_draft_a_person_edited() {
    let records = journal();
    let home = crate::test_folder::TestFolder::new("codex-w264-a1-person-edit");
    let (messages, _) = messages();
    let (mut actor, mut cli, _settled) = paste_m2(&home, &messages, &records, M2).await;
    write_person_bytes(&mut actor, &mut cli, b"\x7f\x7f").await;
    for record in &records[BEFORE_PASTE..] {
        replay(&mut actor, *record);
    }
    replay(
        &mut actor,
        Some(b"\x1b[?2026h\x1b[27;59H \x1b[27;59H\x1b[?2026l"),
    );
    let rule = facade_rules::find("codex").unwrap().unwrap();
    let reading = actor.read_screen_input();
    assert!(reading.draft.as_deref().unwrap().ends_with(" word ready"));
    assert!(!reading.shows_literal_paste(&rule.paste, &format!("{M2} ")));

    assert!(!enter_follows(&mut actor).await);
}

/// Five Codex seats of the two W264-75 runs whose opening message failed. Codex took the message's
/// keys so slowly under load that its draft was still growing when the deadline passed, and it
/// first showed the whole message in the frame the daemon read then, each journal's last record.
/// Each agent had its own message number. The working folders and the runs' tokens are replaced
/// with equal-width text, so each body is M2's.
const SLOW_SEATS: [(&str, u32, &[u8]); 5] = [
    ("W264-75 a42", 42, include_bytes!("codex-w264-75-a42.log")),
    ("W264-75 a46", 46, include_bytes!("codex-w264-75-a46.log")),
    (
        "W264-75-b a42",
        42,
        include_bytes!("codex-w264-75b-a42.log"),
    ),
    (
        "W264-75-b a49",
        50,
        include_bytes!("codex-w264-75b-a49.log"),
    ),
    (
        "W264-75-b a74",
        54,
        include_bytes!("codex-w264-75b-a74.log"),
    ),
];

/// How many of `records` Codex had drawn when it last waited with its input empty before it showed
/// any of `text`: where the typist pasted it.
fn paste_point(records: &[Option<&[u8]>], text: &str) -> usize {
    let rule = facade_rules::find("codex").unwrap().unwrap();
    let mut screen = facade_screen::Screen::new(120, 30, 0);
    let mut empty = None;
    for (index, record) in records.iter().enumerate() {
        let _ = match record {
            Some(bytes) => screen.feed(bytes),
            None => screen.end_synchronized_update(),
        };
        let reading = facade_rules::read_box(&rule.input, &screen.view());
        if reading.typed_paste_len(text).is_some_and(|typed| typed > 0) {
            return empty.expect("an empty input before the draft");
        }
        if reading.info.state == InputState::Usable {
            empty = Some(index + 1);
        }
    }
    panic!("no frame shows the message")
}

// MSG-55. Codex drew the opening message of each seat over more than its deadline, and first showed
// all of it in the frame the daemon read when the deadline passed, so the message failed. The
// replay keeps each seat's frames and their order, and puts the deadline after every frame but that
// last one, on a clock paused once the paste is written, so a slow host cannot pass it. The frames before it show the draft growing, and each that shows
// more of the message moves the deadline on, so the last one gets its Enter.
#[tokio::test]
async fn msg_55_codex_gets_its_enter_over_a_draft_that_grew_past_its_deadline() {
    let body = M2.split_once('\n').unwrap().1;
    let mut missed = Vec::new();
    for (seat, number, log) in SLOW_SEATS {
        let records = records_of(log);
        let text = format!("📨 Message m{number} from command line\n{body}");
        let pasted = paste_point(&records, &text);
        let home = crate::test_folder::TestFolder::new("codex-w264-slow-draft");
        let (messages, _) = messages();
        let deadline = Instant::now() + Duration::from_secs(10);
        let (mut actor, mut cli, settled) =
            paste_after(&home, &messages, &records[..pasted], &text, deadline).await;
        tokio::time::pause();
        let (last, growing) = records[pasted..].split_last().unwrap();
        for record in growing {
            replay(&mut actor, *record);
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
        replay(&mut actor, *last);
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

// MSG-55, end to end. A waiting send's backstop settles its delivery by the deadline, and follows the
// deadline the typist moved while the draft grew. The first slow seat's draft grows past its first
// deadline and past both of the backstop's graces, then gets its Enter, and the send is delivered.
#[tokio::test]
async fn msg_55_a_waiting_send_is_delivered_after_its_draft_grew_past_its_deadline() {
    let body = M2.split_once('\n').unwrap().1;
    let (seat, number, log) = SLOW_SEATS[0];
    let records = records_of(log);
    let text = format!("📨 Message m{number} from command line\n{body}");
    let pasted = paste_point(&records, &text);
    let home = crate::test_folder::TestFolder::new("codex-w264-slow-send");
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
        replay(&mut actor, *record);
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
    let graces = crate::messages::RESPONSE_GRACE * 2;
    tokio::time::sleep_until(deadline + graces + Duration::from_millis(250)).await;
    assert!(
        settled.borrow().is_none(),
        "{seat}: the backstop waits for the moved deadline"
    );

    replay(&mut actor, *last);
    assert!(
        enter_follows(&mut actor).await,
        "{seat}: Enter over the whole draft"
    );
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, b"\r");
    let empty = synchronized(&format!("\x1b[2J{CODEX_WINDOWS_COMPOSER}"));
    read_output(&mut actor, &mut cli, empty.as_bytes()).await;
    actor.type_next();
    assert!(was_delivered(&settled), "{seat}: delivered");
    backstop.await.unwrap();
}
