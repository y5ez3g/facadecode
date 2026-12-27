//! A message never goes into text a person left in the input (MSG-29, MSG-33, MSG-39). With no
//! box stored, its first character probes the input once the person's last key is 2.5 seconds
//! old and the input was still for 200 ms. Beside text, a Backspace takes it back, and the message
//! goes again only once the box changed and shows empty.

use super::*;

/// The person's `keys` reach the CLI, which then draws `shown` in its input.
async fn type_keys(actor: &mut Actor, cli: &mut TestCli, keys: &[u8], shown: &str) {
    write_person_bytes(actor, cli, keys).await;
    // A lone Escape is told apart after its delay.
    advance_delivery(actor, 100).await;
    read_output(actor, cli, plain_claude_frame(shown, "").as_bytes()).await;
}

/// Runs delivery up to `deadline` and checks that no byte is ever offered.
async fn hold_until(actor: &mut Actor, deadline: Instant) {
    while Instant::now() + Duration::from_millis(500) < deadline {
        advance_delivery(actor, 500).await;
        assert_eq!(
            pending_delivery_bytes(actor),
            0,
            "a byte went toward the draft"
        );
    }
    reach_receipt_deadline(actor, deadline).await;
    assert_eq!(
        pending_delivery_bytes(actor),
        0,
        "a byte went toward the draft"
    );
}

fn withdrawn_as(settled: &watch::Receiver<Option<Settled>>, reason: DeliveryFailure) -> bool {
    matches!(
        settled.borrow().as_ref(),
        Some(Settled::Withdrawn(message)) if message.delivery.reason == Some(reason)
            && message.delivery.text_written == TextWritten::None
    )
}

/// The message's first character goes in and shows after the person's `text`, and a Backspace
/// takes it back (MSG-33).
async fn take_back(actor: &mut Actor, cli: &mut TestCli, text: &str) {
    issue_delivery(actor).await;
    expect_cli_input(cli, HEADER);
    let landed = format!("{text}a");
    read_output(actor, cli, plain_claude_frame(&landed, "").as_bytes()).await;
    issue_delivery(actor).await;
    expect_cli_input(cli, b"\x7f");
    read_output(actor, cli, plain_claude_frame(text, "").as_bytes()).await;
}

// MSG-29, MSG-33. The person sends a line and starts the next one at once. A message that comes
// later, with no box stored, probes once: its first character lands beside their text, and a
// Backspace takes it back. Nothing else goes, however long the person leaves the text, and the
// message fails as a draft.
#[tokio::test]
async fn msg_29_a_first_message_takes_its_symbol_back_from_text_typed_after_enter() {
    let home = facade_base::test_support::TestFolder::new("draft-after-enter");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor(&home, &messages).await;
    draw_input(&mut actor, "");
    type_keys(&mut actor, &mut cli, b"first", "first").await;
    person_enter(&mut actor, &mut cli).await;
    read_output(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    advance_delivery(&mut actor, 500).await;
    type_keys(&mut actor, &mut cli, b"second", "second").await;
    nothing_before(&mut actor, Instant::now() + Duration::from_secs(5), 500).await;
    let deadline = Instant::now() + Duration::from_secs(30);
    let settled = queue_a_message(&mut actor, &messages, deadline);
    take_back(&mut actor, &mut cli, "second").await;
    hold_until(&mut actor, deadline).await;
    assert!(
        withdrawn_as(&settled, DeliveryFailure::InputDraft),
        "{:?}",
        settled.borrow()
    );
}

// MSG-29, MSG-33. Keys of 0.1.1's incidents that leave the input empty: `?` opens the help and
// Escape closes it, and Up brings back an earlier line that Down takes away again. No box was
// stored, so the first character checks the row 2.5 seconds after the last key. No 30-second
// wait comes first.
#[tokio::test]
async fn msg_33_after_keys_that_leave_the_input_empty_the_message_goes_in_soon() {
    for (first, shown, second) in [
        (&b"?"[..], "", &b"\x1b"[..]),
        (b"\x1b[A", "an earlier line", b"\x1b[B"),
    ] {
        let home = facade_base::test_support::TestFolder::new("keys-left-it-empty");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        draw_input(&mut actor, "");
        type_keys(&mut actor, &mut cli, first, shown).await;
        type_keys(&mut actor, &mut cli, second, "").await;
        let settled = receive_delivery(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(30),
            "a message",
        );
        let end = typing_at(&mut actor);
        assert!(
            end <= Instant::now() + SLOWEST_DRAW,
            "{first:?}: no 30-second wait"
        );
        nothing_before(&mut actor, end, 20).await;
        type_after(&mut actor, end.saturating_duration_since(Instant::now())).await;
        assert_eq!(pending_delivery_bytes(&actor), HEADER.len(), "{first:?}");
        submit_over(&mut actor, &mut cli, &settled, "a message ").await;
    }
}

// MSG-33. An uncertain key the CLI does not draw: the check waits for the slowest draw.
#[tokio::test]
async fn msg_33_an_uncertain_key_without_a_frame_is_checked_after_the_slowest_draw() {
    let home = facade_base::test_support::TestFolder::new("uncertain-undrawn");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor(&home, &messages).await;
    draw_input(&mut actor, "");
    write_person_bytes(&mut actor, &mut cli, b"\x15").await;
    // The key's time as the actor took it: the check is due the slowest draw after it.
    let went = actor.person.last_key().expect("the key went on");
    let _settled = queue_a_message(&mut actor, &messages, went + Duration::from_secs(30));
    nothing_before(&mut actor, went + SLOWEST_DRAW, 100).await;
    advance_delivery(&mut actor, 100).await;
    advance_delivery(&mut actor, 1).await;
    assert_eq!(pending_delivery_bytes(&actor), HEADER.len());
}

/// A rating prompt of the CLI above its empty input, with the cursor after the input's sign.
fn rating_prompt() -> String {
    let border = "─\x1b[79b";
    format!(
        "\x1b[?2004h\x1b[2J\x1b[H How did it go? [1] Good  [2] Bad  [0] Skip\r\n\
         {border}\r\n❯\u{a0}\r\n{border}\x1b[3;3H"
    )
}

// MSG-29, MSG-33, MSG-39. A prompt of the CLI's own takes a key the person meant for it, and the
// cursor still follows the sign the empty input showed before the key. Once the screen is quiet,
// the message's first character checks the line, finds nothing else on it, and the message goes
// in once.
#[tokio::test]
async fn msg_29_a_key_a_prompt_above_the_input_took_lets_the_symbol_check_the_line() {
    let home = facade_base::test_support::TestFolder::new("prompt-took-key");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor(&home, &messages).await;
    read_output(&mut actor, &mut cli, rating_prompt().as_bytes()).await;
    assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
    type_keys(&mut actor, &mut cli, b"0", "").await;
    assert_eq!(actor.read_screen_input().info.state, InputState::Draft);
    let deadline = Instant::now() + Duration::from_secs(30);
    let settled = receive_delivery(&mut actor, &messages, deadline, "a message");
    let end = typing_at(&mut actor);
    nothing_before(&mut actor, end, 20).await;
    advance_delivery(&mut actor, 20).await;
    assert_eq!(pending_delivery_bytes(&actor), HEADER.len());
    submit_over(&mut actor, &mut cli, &settled, "a message ").await;
}

/// OpenCode 2.5.1 on macOS at 125×30: its start screen, a first message there, the session it opens
/// beside a sidebar, and a person's line with two line breaks after it. The folder is replaced with
/// equal-width text, and most frames of the working animation are left out.
const OPENCODE: &[u8] =
    include_bytes!("../../../../../../drivers/tests/cases/opencode/agent/opencode-m8.log");

/// Where in that recording the first message's symbol shows, then its text, the session, the
/// person's line, each line break after it, and a symbol at the start of the session's input.
const FIRST: usize = 12;
const FIRST_TEXT: usize = 13;
const SESSION: usize = 19;
const LINE: usize = 34;
const BREAKS: usize = 52;
const NEXT: usize = 54;

async fn replay_records(actor: &mut Actor, cli: &mut TestCli, records: &[&[u8]]) {
    for record in records {
        let event = actor.terminal.replay_read(record);
        actor.take_terminal(event);
        read_queued_input(actor, cli).await;
    }
}

/// The message's next write reaches the CLI, which then draws `records`. Returns what was written.
async fn write_and_replay(actor: &mut Actor, cli: &mut TestCli, records: &[&[u8]]) -> Vec<u8> {
    advance_delivery(actor, 200).await;
    until_offered(actor).await;
    let pending = actor.pending_delivery.as_ref();
    let bytes = pending.expect("the typist's next write").write.clone();
    issue_delivery(actor).await;
    expect_cli_input(cli, &bytes);
    replay_records(actor, cli, records).await;
    bytes
}

// MSG-29, MSG-33, MSG-54. OpenCode draws its left border on every row of its box, so an empty line
// of a draft looks like an empty box between the box's edges. The box that a first message stored
// on the start screen does not show in the session, as if none was stored. Either way, no byte goes
// into the draft, and the message fails as a draft at its deadline. The next one goes in once the
// person cleared the box, and stores the session's box.
#[tokio::test]
async fn msg_29_opencode_takes_no_message_on_an_empty_line_of_a_draft() {
    const TEXT: &str = "half line: 这句我还没写完";
    let records = recorded_output(OPENCODE);
    // The text on this row, under an empty first line that the cursor stands on.
    let below = |row: u16| {
        synchronized(&format!(
            "\x1b[48;2;32;32;32m\x1b[23;6H\x1b[26X\x1b[{row};6H{TEXT}\x1b[m\x1b[23;6H"
        ))
    };
    let (next_line, after_a_blank) = (below(24), below(25));
    let [one, two] = [records[BREAKS], records[BREAKS + 1]];
    for (at, draft) in [
        vec![one],
        vec![one, two],
        vec![one, two, next_line.as_bytes()],
        vec![one, two, after_a_blank.as_bytes()],
    ]
    .iter()
    .enumerate()
    {
        for first_message in [true, false] {
            let case = format!("draft {at}, a first message: {first_message}");
            let home = facade_base::test_support::TestFolder::new("opencode-draft");
            let (messages, _) = messages();
            let (mut actor, mut cli) =
                test_actor_sized(&home, &messages, "opencode", 125, 30).await;
            let in_time = || Instant::now() + Duration::from_secs(30);
            replay_records(&mut actor, &mut cli, &records[..FIRST]).await;
            if first_message {
                let first = receive_delivery(&mut actor, &messages, in_time(), "📨 A first one");
                for shown in [FIRST..FIRST_TEXT, FIRST_TEXT..SESSION, SESSION..LINE] {
                    write_and_replay(&mut actor, &mut cli, &records[shown]).await;
                }
                assert!(was_delivered(&first), "{case}");
                let stored = actor.typist.stored.as_ref().unwrap();
                assert_eq!(stored.left, format!("{:25}┃  ", ""));
            } else {
                replay_records(&mut actor, &mut cli, &records[FIRST..LINE]).await;
                assert_eq!(actor.typist.stored, None);
            }
            write_person_bytes(&mut actor, &mut cli, TEXT.as_bytes()).await;
            replay_records(&mut actor, &mut cli, &records[LINE..BREAKS]).await;
            for shown in draft {
                write_person_bytes(&mut actor, &mut cli, b"\n").await;
                replay_records(&mut actor, &mut cli, &[shown]).await;
            }

            let deadline = in_time();
            let held = receive_delivery(&mut actor, &messages, deadline, "📨 A message");
            hold_until(&mut actor, deadline).await;
            let told = held.borrow().clone();
            assert!(
                withdrawn_as(&held, DeliveryFailure::InputDraft),
                "{case}: {told:?}"
            );

            let next = receive_delivery(&mut actor, &messages, in_time(), "📨 A message");
            advance_delivery(&mut actor, 5_000).await;
            assert_eq!(pending_delivery_bytes(&actor), 0, "{case}");
            write_person_bytes(&mut actor, &mut cli, b"\x15").await;
            // The box is back to one line, on the row that both line breaks left the cursor on.
            let empty = synchronized(
                "\x1b[m\x1b[22;3H\x1b[79X\x1b[23;3H\x1b[79X\x1b[48;2;32;32;32m\x1b[24;4H\x1b[78X\
                 \x1b[25;4H\x1b[78X\x1b[m\x1b[25;6H",
            );
            let text = synchronized("\x1b[25;6H📨 A message\x1b[25;18H");
            replay_records(&mut actor, &mut cli, &[empty.as_bytes()]).await;
            advance_delivery(&mut actor, 2_500).await;
            for shown in [records[NEXT], text.as_bytes(), empty.as_bytes()] {
                write_and_replay(&mut actor, &mut cli, &[shown]).await;
            }
            assert!(was_delivered(&next), "{case}");
            assert_eq!(actor.typist.stored.as_ref().unwrap().left, "  ┃  ");
        }
    }
}

/// A recording that starts when the CLI opens in a terminal 20 columns wide and 30 rows high. The
/// recording first shows an empty box with a wrapped hint. The person types a draft. The typist
/// writes the symbol beside the draft and takes it back. The person clears the draft. The typist
/// writes the symbol in the empty box and takes it back. Each folder name has been replaced with
/// text of the same width.
struct WrappedHint {
    cli: &'static str,
    log: &'static [u8],
    /// The cumulative number of records at the end of each of the seven stages.
    ends: [usize; 7],
}

/// In these macOS recordings, the hint spans two rows in Kiro CLI V3 and three in Qoder CLI
/// 1.1.112.
const WRAPPED_HINTS: [WrappedHint; 2] = [
    WrappedHint {
        cli: "kiro-cli",
        log: include_bytes!(
            "../../../../../../drivers/tests/cases/kiro-cli/agent/kiro-20-columns.log"
        ),
        ends: [47, 110, 112, 114, 180, 183, 185],
    },
    WrappedHint {
        cli: "qoder",
        log: include_bytes!(
            "../../../../../../drivers/tests/cases/qoder/agent/qoder-20-columns.log"
        ),
        ends: [26, 46, 47, 48, 79, 81, 84],
    },
];

const SYMBOL_PASTE: &[u8] = "\x1b[200~📨\x1b[201~".as_bytes();

// MSG-29, MSG-33. The box shrinks when the symbol replaces a wrapped hint. Check that the first
// message goes in at startup. Also check the case where the symbol lands beside a draft and the
// message goes in after the person clears it. In both cases, the next message goes into the stored
// box.
#[tokio::test]
async fn msg_33_a_message_goes_into_a_box_whose_hint_wraps() {
    for WrappedHint {
        cli: name,
        log,
        ends,
    } in WRAPPED_HINTS
    {
        let records = recorded_output(log);
        let [empty, line, beside, back, erased, alone, cleared] = ends;
        for after_a_line in [false, true] {
            let case = format!("{name}, after a line: {after_a_line}");
            let home = facade_base::test_support::TestFolder::new("wrapped-hint");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor_sized(&home, &messages, name, 20, 30).await;
            let in_time = || Instant::now() + Duration::from_secs(30);
            replay_records(&mut actor, &mut cli, &records[..empty]).await;
            let mut message = None;
            if after_a_line {
                write_person_bytes(&mut actor, &mut cli, b"half line I am still typing").await;
                replay_records(&mut actor, &mut cli, &records[empty..line]).await;
                message = Some(receive_delivery(
                    &mut actor,
                    &messages,
                    in_time(),
                    "📨 A message",
                ));
                advance_delivery(&mut actor, 2_500).await;
                let shown = &records[line..beside];
                let symbol = write_and_replay(&mut actor, &mut cli, shown).await;
                assert_eq!(symbol, SYMBOL_PASTE, "{case}");
                let shown = &records[beside..back];
                let taken_back = write_and_replay(&mut actor, &mut cli, shown).await;
                assert_eq!(taken_back, b"\x7f", "{case}");
                advance_delivery(&mut actor, 200).await;
                write_person_bytes(&mut actor, &mut cli, b"\x15").await;
                replay_records(&mut actor, &mut cli, &records[back..erased]).await;
                advance_delivery(&mut actor, 2_500).await;
            }
            for number in 1..=2 {
                let message = message.take().unwrap_or_else(|| {
                    receive_delivery(&mut actor, &messages, in_time(), "📨 A message")
                });
                let text = synchronized("\x1b[m A message");
                for (wanted, shown) in [
                    (SYMBOL_PASTE, &records[erased..alone]),
                    (b"\x1b[200~ A message \x1b[201~", &[text.as_bytes()]),
                    (b"\r", &records[alone..cleared]),
                ] {
                    let written = write_and_replay(&mut actor, &mut cli, shown).await;
                    let written = String::from_utf8_lossy(&written).into_owned();
                    assert_eq!(written, String::from_utf8_lossy(wanted), "{case}, {number}");
                }
                assert!(was_delivered(&message), "{case}, message {number}");
                assert!(actor.typist.stored.is_some(), "{case}, message {number}");
            }
        }
    }
}
