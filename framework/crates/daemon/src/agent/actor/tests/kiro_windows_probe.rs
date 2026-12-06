use super::*;

/// Kiro's last idle frame before the probe, the probe space's echo, and Kiro's cursor move after
/// the echo.
const IDLE: usize = 753;
const ECHO: usize = 758;
const CURSOR_MOVE: usize = 759;

/// The Windows console journal of Kiro CLI V3 (a10, build ae3afa990), from its start at 120×30 to
/// the two reads after the probe space's echo, each read with its original boundary. The test
/// folder in its status bar is replaced with equal-width text.
fn journal() -> Vec<&'static [u8]> {
    let log: &'static [u8] = include_bytes!("kiro-windows-probe.log");
    let mut bytes = log.strip_prefix(b"facade screen log\n").unwrap();
    let mut records = Vec::new();
    while !bytes.is_empty() {
        let (head, tail) = bytes.split_at(bytes.iter().position(|&byte| byte == b'\n').unwrap());
        let size = std::str::from_utf8(head.strip_prefix(b"output ").unwrap())
            .unwrap()
            .parse()
            .unwrap();
        let (output, tail) = tail[1..].split_at(size);
        bytes = tail.strip_prefix(b"\n").unwrap();
        records.push(output);
    }
    assert_eq!(records.len(), 761);
    records
}

fn replay(actor: &mut Actor, bytes: &[u8]) {
    let event = actor.terminal.replay_read(bytes);
    actor.take_terminal(event);
}

// MSG-31. Kiro ends the space's echo with its synchronized update and moves its cursor in its next
// read, which is already waiting when the typist checks the input before its Backspace.
#[tokio::test]
async fn kiro_probe_takes_back_its_space_when_a_cursor_move_waits_after_the_echo() {
    let records = journal();
    let home = crate::test_folder::TestFolder::new("kiro-windows-probe");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_sized(&home, &messages, "kiro-cli", 120, 30).await;
    // As for a CLI that Facade Framework started, as it started this one.
    actor.untouched_input = true;
    actor.before_input_box = true;
    for record in &records[..=IDLE] {
        replay(&mut actor, record);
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
    for record in &records[IDLE + 1..=ECHO] {
        replay(&mut actor, record);
    }
    assert!(actor.typist.probe_is_erasing(), "the echo shows the space");
    cli.write_output(records[CURSOR_MOVE]).unwrap();
    actor
        .terminal
        .wait_for_queued_output(records[CURSOR_MOVE].len())
        .await;
    assert_eq!(read_queued_probe_input(&mut actor, &mut cli).await, b"\x7f");
}
