//! Checks that Devin's startup redraws do not trigger an input probe.

use super::*;

/// Devin's idle frame before the probe, the probe space's echo, and the last frame: a late startup
/// line has pushed the input two rows down, where the Backspace brought the hint back.
const IDLE: usize = 16;
const ECHO: usize = 17;
const BACK: usize = 29;

/// The Windows console journal of Devin 3000.15.14 (a79, build d803c7b39), from its start at
/// 200×50. The test folder, the hook's path and the account's plan are replaced with equal-width
/// text.
fn journal() -> Vec<Option<&'static [u8]>> {
    let log: &'static [u8] =
        include_bytes!("../../../../../../drivers/tests/cases/devin/agent/devin-moved-probe.log");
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

#[tokio::test]
async fn msg_33_devin_startup_redraws_do_not_trigger_a_probe() {
    let records = journal();
    let home = facade_base::test_support::TestFolder::new("devin-moved-probe");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_sized(&home, &messages, "devin", 200, 50).await;
    for record in &records[..=IDLE] {
        replay(&mut actor, *record);
        read_queued_input(&mut actor, &mut cli).await;
    }
    assert!(records[ECHO].is_some());
    for record in &records[IDLE + 1..=BACK] {
        replay(&mut actor, *record);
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
