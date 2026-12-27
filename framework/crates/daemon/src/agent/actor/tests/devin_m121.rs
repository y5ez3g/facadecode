//! Checks delivery confirmation as Devin finishes a synchronized update.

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
        include_bytes!("../../../../../drivers/tests/cases/devin/agent/devin-m121.log");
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
                crate::messages::number(&kept),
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
// prompt. The display timeout comes before Devin paints its native submission hint, "Guide Devin
// while it works", in the composer row and closes the same update.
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

// MSG-35. Text that Devin draws after the cursor at the start of its emptied composer is no draft:
// other words there confirm the message as its own hint does.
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
