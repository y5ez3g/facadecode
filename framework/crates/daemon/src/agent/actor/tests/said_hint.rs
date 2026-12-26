//! What a person submitted to a CLI whose emptied input shows its submission hint.

use super::*;

/// The records of the Devin journal: the one that draws the person's draft, and the first after
/// their Enter.
const DRAFT: usize = 16;
const ENTER_AFTER: usize = 17;
const WORKING_HINT: &[u8] = b"Guide Devin while it works";

/// The Windows console journal of Devin 3000.15.14 from its start at 120×30 until the turn the
/// person began with `1+1` ended. The working folder and the plan's remaining share are replaced
/// with equal-width text.
fn journal() -> Vec<Option<&'static [u8]>> {
    let log: &'static [u8] =
        include_bytes!("../../../../../drivers/tests/cases/devin/agent/devin-said.log");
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
    assert_eq!(records.len(), 50);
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

async fn person_enters(actor: &mut Actor, cli: &mut TestCli) {
    actor
        .take_input(Input::Raw(b"\r".to_vec()), actor.run)
        .unwrap();
    actor.let_enter_go();
    write_input(actor).await;
    actor.take_terminal(TerminalEvent::Wrote);
    expect_cli_input(cli, b"\r");
}

fn said(actor: &Actor) -> Option<(&str, &str)> {
    actor
        .state
        .said_line()
        .map(|said| (said.text.as_str(), said.from.as_str()))
}

/// Replays the Devin journal with the person typing `1+1` and pressing Enter, its working hint
/// replaced by `hint`.
async fn devin_journal(folder: &str, hint: &[u8]) -> Actor {
    assert_eq!(hint.len(), WORKING_HINT.len());
    let records = journal();
    let home = facade_base::test_support::TestFolder::new(folder);
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_sized(&home, &messages, "devin", 120, 30).await;
    for record in &records[..DRAFT] {
        replay(&mut actor, *record);
        read_queued_input(&mut actor, &mut cli).await;
    }
    write_person_bytes(&mut actor, &mut cli, b"1+1").await;
    replay(&mut actor, records[DRAFT]);
    assert_eq!(actor.person.text.line(), Some("1+1"));
    person_enters(&mut actor, &mut cli).await;
    let mut replaced = 0;
    for record in &records[ENTER_AFTER..] {
        let record = record.map(|bytes| {
            let mut bytes = bytes.to_vec();
            while let Some(at) = bytes
                .windows(WORKING_HINT.len())
                .position(|window| window == WORKING_HINT && window != hint)
            {
                bytes[at..at + hint.len()].copy_from_slice(hint);
                replaced += 1;
            }
            bytes
        });
        replay(&mut actor, record.as_deref());
        actor.follow_enter();
    }
    assert_eq!(replaced > 0, hint != WORKING_HINT);
    actor
}

// Devin never leaves its input blank: it draws its working hint there while it works.
#[tokio::test]
async fn devin_says_what_the_person_submitted() {
    let actor = devin_journal("said-devin", WORKING_HINT).await;
    assert_eq!(said(&actor), Some(("1+1", "human")));
}

#[tokio::test]
async fn devin_says_only_the_typed_text_when_the_hint_changes() {
    let actor = devin_journal("said-devin-other", b"Guide Devin while it waits").await;
    assert_eq!(said(&actor), Some(("1+1", "human")));
}

/// A person types `1+1` into `rule`'s composer, drawn by `frame` with the cursor at the given
/// column, and presses Enter; the CLI then draws `after` there.
async fn synthetic(
    rule: &str,
    folder: &str,
    frame: impl Fn(&str, usize) -> String,
    after: &str,
) -> Actor {
    let home = facade_base::test_support::TestFolder::new(folder);
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_for(&home, &messages, rule).await;
    read_output(&mut actor, &mut cli, frame("", 0).as_bytes()).await;
    write_person_bytes(&mut actor, &mut cli, b"1+1").await;
    read_output(&mut actor, &mut cli, frame("1+1", 3).as_bytes()).await;
    assert_eq!(actor.person.text.line(), Some("1+1"));
    person_enters(&mut actor, &mut cli).await;
    read_output(&mut actor, &mut cli, frame(after, 0).as_bytes()).await;
    assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
    actor.follow_enter();
    actor
}

/// Kiro draws its own cursor, one inverse cell, and hides the terminal's.
fn kiro_frame(input: &str, cursor: usize) -> String {
    let caret = "\x1b[7m \x1b[0m";
    let row = match cursor {
        0 => format!("{caret}{input}"),
        _ => format!("{input}{caret}"),
    };
    synchronized(&format!("\x1b[?25l\x1b[?2004h\x1b[2J\x1b[18;1H› {row}"))
}

#[tokio::test]
async fn kiro_says_what_the_person_submitted() {
    let hint = "\x1b[38;5;245mKiro is working · 4s · Type to steer · Ctrl+S to queue\x1b[0m";
    let actor = synthetic("kiro-cli", "said-kiro", kiro_frame, hint).await;
    assert_eq!(said(&actor), Some(("1+1", "human")));
}

fn qoder_frame(input: &str, cursor: usize) -> String {
    let border = "─".repeat(80);
    synchronized(&format!(
        "\x1b[?25h\x1b[?2004h\x1b[2J\x1b[21;1H{border}\x1b[22;1H > {input}\x1b[23;1H{border}\x1b[22;{}H",
        4 + cursor,
    ))
}

#[tokio::test]
async fn qoder_says_what_the_person_submitted() {
    let hint = "\x1b[38;2;107;107;107mType your message or @path/to/file\x1b[0m";
    let actor = synthetic("qoder", "said-qoder", qoder_frame, hint).await;
    assert_eq!(said(&actor), Some(("1+1", "human")));
}

const DEVIN_HINT: &str = "\x1b[38;2;107;107;107mGuide Devin while it works\x1b[0m";

fn devin_frame(input: &str, cursor: usize) -> String {
    let border = "─".repeat(80);
    synchronized(&format!(
        "\x1b[?25h\x1b[?2004h\x1b[2J\x1b[21;1H{border}\x1b[22;1H❭ {input}\x1b[23;1H{border}\x1b[22;{}H",
        3 + cursor,
    ))
}

// MSG-35. The hint after a person's Enter over Facade's own paste settles nothing and records
// nothing, whether Devin draws the message's text or its placeholder for it.
#[tokio::test]
async fn msg_35_a_hint_after_the_person_s_enter_over_a_paste_records_nothing() {
    for (text, shown) in [
        ("a message".to_string(), "a message "),
        ("a".repeat(801), "[Pasted text #1 (802 chars)]"),
    ] {
        let home = facade_base::test_support::TestFolder::new("said-devin-paste");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "devin").await;
        read_output(&mut actor, &mut cli, devin_frame("", 0).as_bytes()).await;
        let (kept, settled) = post_new(&messages, message(0, "a1"));
        actor.typist.deliver(MessageTyping::new(
            text.clone(),
            crate::messages::number(&kept),
            Instant::now() + Duration::from_secs(15),
            Submission {
                text: text.clone(),
                sender: Sender::person(),
            },
        ));
        actor.type_next();
        paste_into(&mut actor, &mut cli, &text, &devin_frame("a", 1)).await;
        // The person's Enter waits out the paste's hold and goes before the paste shows, so it
        // goes before Facade's own.
        actor
            .take_input(Input::Raw(b"\r".to_vec()), actor.run)
            .unwrap();
        let hold = actor.typist.paste_hold_until().unwrap();
        tokio::time::pause();
        tokio::time::advance(hold.saturating_duration_since(Instant::now())).await;
        tokio::time::resume();
        actor.release_held();
        let draft = devin_frame(shown, shown.len());
        read_output(&mut actor, &mut cli, draft.as_bytes()).await;
        assert!(super::shown(&actor).contains(shown.trim_end()));
        actor.let_enter_go();
        assert_eq!(actor.terminal.queued(), 1, "{shown}: one manual Enter");
        write_input(&mut actor).await;
        actor.take_terminal(TerminalEvent::Wrote);
        expect_cli_input(&mut cli, b"\r");
        read_output(&mut actor, &mut cli, devin_frame(DEVIN_HINT, 0).as_bytes()).await;
        actor.follow_enter();
        actor.type_next();
        assert_unconfirmed_paste(&settled, false);
        assert_eq!(said(&actor), None, "{shown}");
    }
}

// A message that waits for the person's draft to leave has put nothing into the input.
#[tokio::test]
async fn devin_says_the_person_s_line_while_a_message_waits() {
    let home = facade_base::test_support::TestFolder::new("said-devin-waiting");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_for(&home, &messages, "devin").await;
    read_output(&mut actor, &mut cli, devin_frame("", 0).as_bytes()).await;
    write_person_bytes(&mut actor, &mut cli, b"1+1").await;
    read_output(&mut actor, &mut cli, devin_frame("1+1", 3).as_bytes()).await;
    let _settled = queue_a_message(
        &mut actor,
        &messages,
        Instant::now() + Duration::from_secs(15),
    );
    actor.type_next();
    person_enters(&mut actor, &mut cli).await;
    read_output(&mut actor, &mut cli, devin_frame(DEVIN_HINT, 0).as_bytes()).await;
    actor.follow_enter();
    assert_eq!(said(&actor), Some(("1+1", "human")));
}

/// A message the typist took up, its paste yet to be written, has put nothing into the input.
#[tokio::test]
async fn devin_says_the_person_s_line_before_a_message_s_paste_is_written() {
    let home = facade_base::test_support::TestFolder::new("said-devin-awaiting-paste");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_for(&home, &messages, "devin").await;
    read_output(&mut actor, &mut cli, devin_frame("", 0).as_bytes()).await;
    let _settled = queue_a_message(
        &mut actor,
        &messages,
        Instant::now() + Duration::from_secs(15),
    );
    until_offered(&mut actor).await;
    assert!(actor.typist.pasting() && !actor.typist.occupies_input());
    // The CLI draws a draft and the person's Enter goes over it before the paste does.
    write_person_bytes(&mut actor, &mut cli, b"1+1").await;
    actor.take_keys(Instant::now(), b"\r".to_vec(), false);
    actor.feed_own(devin_frame("1+1", 3).as_bytes());
    actor.input_drawn_at = Some(Instant::now());
    actor.let_enter_go();
    write_input(&mut actor).await;
    actor.take_terminal(TerminalEvent::Wrote);
    expect_cli_input(&mut cli, b"\r");
    read_output(&mut actor, &mut cli, devin_frame(DEVIN_HINT, 0).as_bytes()).await;
    actor.follow_enter();
    assert_eq!(said(&actor), Some(("1+1", "human")));
}

// Devin 3000.15.14's question about trusting the folder, as its recording in the drivers crate's
// `tests/dialogs` shows it, at 80 columns.
const DEVIN_MENU: &str = "\x1b[2J\x1b[H\x1b[?25l ✱ Do you trust the authors of this directory?\r\n \
                          For security, devin should not be run in directories with untrusted \
                          content.\r\n\r\n /example/demo-dir/devin\r\n\r\n ❭ 1 Yes, trust\r\n   \
                          2 No, exit\r\n\r\n ↑↓ select · ↵ confirm · esc cancel";

// MSG-35. A person's Enter that answers a menu over a message's paste counts no hint after it.
#[tokio::test]
async fn msg_35_a_hint_after_a_menu_s_enter_records_nothing() {
    let home = facade_base::test_support::TestFolder::new("said-devin-menu");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_for(&home, &messages, "devin").await;
    read_output(&mut actor, &mut cli, devin_frame("", 0).as_bytes()).await;
    let settled = queue_a_message(
        &mut actor,
        &messages,
        Instant::now() + Duration::from_secs(15),
    );
    actor.type_next();
    issue_delivery(&mut actor).await;
    send_body(&mut actor, &mut cli, &devin_frame("a", 1)).await;
    expect_cli_input(&mut cli, BODY);
    let menu = synchronized(DEVIN_MENU);
    read_output(&mut actor, &mut cli, menu.as_bytes()).await;
    assert_eq!(
        actor.read_screen_input().info.state,
        InputState::Interaction
    );
    person_enters(&mut actor, &mut cli).await;
    let draft = devin_frame("a message ", 10);
    read_output(&mut actor, &mut cli, draft.as_bytes()).await;
    assert!(
        shown(&actor).contains("a message"),
        "the paste shows again after the menu"
    );
    read_output(&mut actor, &mut cli, devin_frame(DEVIN_HINT, 0).as_bytes()).await;
    actor.follow_enter();
    actor.type_next();
    assert!(settled.borrow().is_none());
    assert_eq!(said(&actor), None);
    advance_delivery(&mut actor, 31_000).await;
    assert_unconfirmed_paste(&settled, false);
    assert_eq!(said(&actor), None);
}
