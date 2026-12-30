//! What OpenCode's recorded screens do to a message. The kernel runs these tests where it reads the
//! screen.

#![cfg(test)]

use super::*;

/// MSG-33, MSG-36. OpenCode draws the left border on every row, so two trailing blank lines can
/// look like an empty box below the message. The test replays two versions of the message from
/// recorded OpenCode screens. One retains both final line breaks. The other omits them, as the
/// typist does on Windows.
#[tokio::test]
async fn msg_36_opencode_takes_a_message_that_ends_in_line_breaks() {
    let cases = include_bytes!("../cases/input_box.json");
    let cases: Vec<serde_json::Value> = serde_json::from_slice(cases).unwrap();
    let field = |name: &str| cases[0][name].as_str().unwrap();
    // The cursor's row and column, counted from 1.
    let frame = |name: &str, row: u16, column: u16| {
        let rows = field(name).replace('\n', "\r\n");
        synchronized(&format!(
            "\x1b[?2004h\x1b[2J\x1b[H{rows}\x1b[{row};{column}H"
        ))
    };
    let empty = frame("before", 8, 6);
    for whole in [frame("newline", 11, 6), frame("now", 9, 54)] {
        let home = facade_base::test_support::TestFolder::new("opencode-final-breaks");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &messages, "opencode", 128, 35).await;
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        let (kept, settled) = post_new(&messages, message(0, "a1"));
        actor.typist.deliver(MessageTyping::new(
            field("text").into(),
            number(&kept),
            Instant::now() + Duration::from_secs(30),
            Submission {
                text: field("text").into(),
                sender: Sender::person(),
            },
        ));
        for shown in [frame("first", 8, 8), whole] {
            until_offered(&mut actor).await;
            let bytes = actor.pending_delivery.as_ref().unwrap().write.clone();
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, &bytes);
            read_output(&mut actor, &mut cli, shown.as_bytes()).await;
        }
        write_automatic_submission(&mut actor, &mut cli).await;
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        actor.type_next();
        assert!(was_delivered(&settled));
    }
}

/// MSG-30, MSG-34. OpenCode draws its permission question in the box's place with the box's left
/// border, so that a row of it looks like the box: the question is read, and Enter waits until it
/// closed and the box shows the message again.
#[tokio::test]
async fn msg_30_a_question_drawn_like_the_box_holds_enter() {
    let home = facade_base::test_support::TestFolder::new("box-like-question");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_sized(&home, &messages, "opencode", 120, 40).await;
    let text = "📨 Message m1 from command line\nhello";
    let frame = |s: &str| recorded("opencode", "opencode-2.1.4/working", s);
    read_output(&mut actor, &mut cli, frame("").as_bytes()).await;
    let (kept, settled) = post_new(&messages, message(0, "a1"));
    actor.typist.deliver(MessageTyping::new(
        text.into(),
        number(&kept),
        Instant::now() + Duration::from_secs(30),
        Submission {
            text: text.into(),
            sender: Sender::person(),
        },
    ));
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, "\x1b[200~📨\x1b[201~".as_bytes());
    read_output(&mut actor, &mut cli, frame("📨").as_bytes()).await;
    issue_delivery(&mut actor).await;
    expect_cli_input(
        &mut cli,
        b"\x1b[200~ Message m1 from command line\rhello \x1b[201~",
    );
    let pasted = frame("📨[Pasted ~2 lines]");
    read_output(&mut actor, &mut cli, pasted.as_bytes()).await;
    advance_delivery(&mut actor, 80).await;
    let question = recorded("opencode", "opencode-2.1.4/permission", "");
    read_output(&mut actor, &mut cli, question.as_bytes()).await;
    assert_eq!(
        actor.read_screen_input().info.state,
        InputState::Interaction
    );
    advance_delivery(&mut actor, 500).await;
    assert!(actor.delivery_blocked());
    assert_eq!(pending_delivery_bytes(&actor), 0);
    assert!(settled.borrow().is_none());
    // The question closed and the box shows the message again: Enter goes once it stood still.
    read_output(&mut actor, &mut cli, pasted.as_bytes()).await;
    write_automatic_submission(&mut actor, &mut cli).await;
    read_output(&mut actor, &mut cli, frame("").as_bytes()).await;
    actor.type_next();
    assert!(was_delivered(&settled));
}

/// MSG-34, MSG-36. OpenCode folds the message into a label after its symbol, and the cursor is
/// hidden: the box the symbol showed in still shows the message's symbol, so the message did
/// not get lost there and gets its Enter.
#[tokio::test]
async fn msg_36_a_message_folded_after_its_symbol_with_the_cursor_hidden_takes_its_enter() {
    let home = facade_base::test_support::TestFolder::new("folded-hidden-cursor");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_sized(&home, &messages, "opencode", 120, 40).await;
    let working = |draft| recorded("opencode", "opencode-2.1.4/working", draft);
    read_output(&mut actor, &mut cli, working("").as_bytes()).await;
    let text = "📨 Message m1 from command line\nhello";
    let (kept, settled) = post_new(&messages, message(0, "a1"));
    actor.typist.deliver(MessageTyping::new(
        text.into(),
        number(&kept),
        Instant::now() + Duration::from_secs(30),
        Submission {
            text: text.into(),
            sender: Sender::person(),
        },
    ));
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, "\x1b[200~📨\x1b[201~".as_bytes());
    read_output(&mut actor, &mut cli, working("📨").as_bytes()).await;
    issue_delivery(&mut actor).await;
    expect_cli_input(
        &mut cli,
        b"\x1b[200~ Message m1 from command line\rhello \x1b[201~",
    );
    let folded = working("📨[Pasted ~2 lines]\x1b[?25l");
    read_output(&mut actor, &mut cli, folded.as_bytes()).await;
    write_automatic_submission(&mut actor, &mut cli).await;
    read_output(&mut actor, &mut cli, working("").as_bytes()).await;
    actor.type_next();
    assert!(was_delivered(&settled));
}
