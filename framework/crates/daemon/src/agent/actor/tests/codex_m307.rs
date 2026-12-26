//! Checks submission when ConPTY leaves part of the Codex draft undrawn.

use super::*;

/// m307 as the orchestrator sent it to the smoke test's driver. Codex shows it in rows 24 to 27,
/// its body wrapped at the screen's width.
const M307: &str = "📨 Message m307 from command line\n\
    PHASE2: Send \"What is 1+1?\" with send_message to EVERY agent you started in PHASE 1 (all \
    100 agents, in order, in batches of 10; you may make 10 calls in one response). Do NOT reply \
    to their 📨 messages; keep count of replies and notices. When all have replied or I tell you \
    time is up, print \"PHASE2_DONE replies=R\" and wait for PHASE3.";
/// The journal's last complete frame before m307's paste, and the record that closes the frame
/// drawing all of m307.
const BEFORE_PASTE: usize = 6994;
const DRAWN: usize = 7006;

/// The Windows console journal of the smoke test's driver, Codex with a DeepSeek model, at 120×30
/// in the signed build ae3afa990, from its start through the frame that draws m307. The working
/// folder's name is replaced with equal-width text.
fn journal() -> Vec<Option<&'static [u8]>> {
    let log: &'static [u8] =
        include_bytes!("../../../../../drivers/tests/cases/codex/agent/codex-m307.log");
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
    assert_eq!(records.len(), DRAWN);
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

// MSG-34. Codex drew m307's first row over a history row that held the same letters in columns
// 12 and 29, and ConPTY moved over those two cells without printing them. The rest of the row and
// the draft's last glyph were printed after the paste, so the draft shows the paste's end and the
// Enter follows it.
#[tokio::test]
async fn msg_34_codex_m307_gets_its_enter_over_letters_conpty_left_unprinted() {
    let records = journal();
    let home = facade_base::test_support::TestFolder::new("codex-m307-replay");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_sized(&home, &messages, "codex", 120, 30).await;
    let program = crate::catalog::cli(Some("codex"));
    // Codex's Windows console typing, on every host playing the recorded output.
    let console = facade_kernel::typing::ConsoleTyping {
        per_char: Duration::from_millis(3),
        records_above_bmp: true,
        line_break: Some(facade_base::terminal::KeyRecord::SHIFT_ENTER),
        burst_end_key: Some(facade_base::terminal::KeyRecord::RIGHT),
        key_records: false,
    };
    actor.typist = Typist::new(program, Some(console), messages.delivery_handle());
    for record in &records[..BEFORE_PASTE] {
        replay(&mut actor, *record);
        read_queued_input(&mut actor, &mut cli).await;
    }
    assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

    let (kept, settled) = post_new(&messages, message(0, "a1"));
    actor.typist.deliver(MessageTyping::new(
        M307.into(),
        crate::messages::number(&kept),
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
        replay(&mut actor, *record);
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
