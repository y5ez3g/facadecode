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
    let log: &'static [u8] = include_bytes!("devin-moved-probe.log");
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

// MSG-31. Output above Devin's input moves it between the probe's Backspace and the redraw that
// brings its hint back: the hint on its new row proves the input empty, and the message goes in.
#[tokio::test]
async fn devin_probe_follows_its_hint_to_another_row_after_the_backspace() {
    let records = journal();
    let home = crate::test_folder::TestFolder::new("devin-moved-probe");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_sized(&home, &messages, "devin", 200, 50).await;
    for record in &records[..=IDLE] {
        replay(&mut actor, *record);
        read_queued_probe_input(&mut actor, &mut cli).await;
    }
    let idle = actor.read_screen_input();
    assert!(idle.unsure, "{:?}", idle.info);
    let _settled = queue_a_message(
        &mut actor,
        &messages,
        Instant::now() + Duration::from_secs(60),
    );
    actor.type_next();
    assert_eq!(read_queued_probe_input(&mut actor, &mut cli).await, b" ");
    replay(&mut actor, records[ECHO]);
    assert!(actor.typist.probe_is_erasing(), "the echo shows the space");
    assert_eq!(read_queued_probe_input(&mut actor, &mut cli).await, b"\x7f");
    for record in &records[ECHO + 1..=BACK] {
        replay(&mut actor, *record);
    }
    let back = actor.read_screen_input();
    assert!(back.unsure, "{:?}", back.info);
    assert_ne!(
        back.line.map(|line| line.row),
        idle.line.map(|line| line.row)
    );
    actor.type_next();
    assert!(!actor.typist.probe_is_erasing(), "the probe is over");
    assert!(pending_delivery_bytes(&actor) > 0, "the paste follows");
}
