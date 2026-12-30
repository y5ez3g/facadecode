//! Messages beside a person's own line in OpenCode, over its recorded screens. The kernel runs these
//! tests where it takes a person's keys.

#![cfg(test)]

use super::*;

/// OpenCode 2.5.1 on macOS at 125×30: its start screen, a first message there, the session it
/// opens beside a sidebar, and a person's line with two line breaks after it. The folder is
/// replaced with equal-width text, and most frames of the working animation are left out.
const OPENCODE: &[u8] = include_bytes!("../cases/agent/opencode-m8.log");

/// Where in that recording the first message's symbol shows, then its text, the session, the
/// person's line, each line break after it, and a symbol at the start of the session's input.
const FIRST: usize = 12;
const FIRST_TEXT: usize = 13;
const SESSION: usize = 19;
const LINE: usize = 34;
const BREAKS: usize = 52;
const NEXT: usize = 54;

// MSG-29, MSG-33, MSG-54. OpenCode draws its left border on every row of its box, so an empty
// line of a draft looks like an empty box between the box's edges. The box that a first message
// stored on the start screen does not show in the session, as if none was stored. Either way,
// no byte goes into the draft, and the message fails as a draft at its deadline. The next one
// goes in once the person cleared the box, and stores the session's box.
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
