//! MSG-33, MSG-39, MSG-41. A menu, a view or a search can take the input's place, and only the
//! screen tells it.
use super::*;

/// A whole frame with the cursor at `row;column`, hidden or shown.
fn frame(rows: &str, cursor: &str, shown: bool) -> String {
    let show = if shown { 'h' } else { 'l' };
    synchronized(&format!("\x1b[2J\x1b[H{rows}\x1b[{cursor}H\x1b[?25{show}"))
}

/// A key can come before the CLI has drawn its input, or while its cursor rests elsewhere. That
/// says nothing about the input's sign.
#[tokio::test]
async fn msg_33_an_empty_row_elsewhere_is_no_input_without_a_sign() {
    let rule = "─".repeat(80);
    for (early, cursor) in [
        (String::new(), "1;1"),
        ("✓ Logged in\r\n".into(), "2;1"),
        (format!("{rule}\r\n\r\nWelcome"), "2;1"),
        (format!("Welcome\r\n\r\n{rule}"), "2;1"),
        (format!("{rule}\r\n❯ \r\n{rule}\r\n"), "4;1"),
        (format!("{rule}\r\n  Search\r\n{rule}"), "2;1"),
        (format!("{rule}\r\n\r\n{rule}"), "2;1"),
    ] {
        for shown in [false, true] {
            let home = facade_base::test_support::TestFolder::new("empty-row-elsewhere");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            let early = frame(&format!("\x1b[?2004h{early}"), cursor, shown);
            read_output(&mut actor, &mut cli, early.as_bytes()).await;
            write_person_bytes(&mut actor, &mut cli, b"a\x7f").await;
            let input = frame(&format!("{rule}\r\n❯ \r\n{rule}"), "2;3", true);
            read_output(&mut actor, &mut cli, input.as_bytes()).await;
            let deadline = Instant::now() + Duration::from_secs(40);
            let _result = queue_a_message(&mut actor, &messages, deadline);
            advance_delivery(&mut actor, 3_000).await;
            assert_eq!(pending_delivery_bytes(&actor), HEADER.len(), "{early:?}");
        }
    }
}

/// MSG-41. A stored box that does not read counts as none: the first message checks the line.
#[tokio::test]
async fn msg_41_a_damaged_or_missing_box_counts_as_none() {
    for input_box in [
        serde_json::json!(null),
        serde_json::json!(7),
        serde_json::json!("❯ "),
        serde_json::json!({"left": "❯ "}),
        serde_json::json!({"left": 7, "above": "", "below": ""}),
        serde_json::json!({"sign": "❯ ", "row": null}),
    ] {
        let home = facade_base::test_support::TestFolder::new("damaged-box");
        let (messages, _) = messages();
        let facts = serde_json::json!({"counts_turns": true, "input_box": input_box});
        let file = crate::runtime::agent::state::state_file(&home);
        std::fs::write(file, facts.to_string()).unwrap();
        let input = plain_claude_frame("", "");
        let (mut actor, _cli) = recovered_actor(&home, &messages, &input, None).await;
        assert_eq!(actor.typist.stored, None, "{facts}");
        let others = serde_json::to_value(actor.state.kept()).unwrap();
        assert_eq!(others["counts_turns"], true, "{facts}");
        let deadline = Instant::now() + Duration::from_secs(60);
        let _result = queue_a_message(&mut actor, &messages, deadline);
        advance_delivery(&mut actor, 3_000).await;
        assert_eq!(pending_delivery_bytes(&actor), HEADER.len(), "{facts}");
    }
}

/// MSG-35, MSG-41. The box that a replaced daemon stored is that of the run it stored it for. A
/// resume that the new daemon adopts has another one.
#[tokio::test]
async fn msg_41_a_stored_box_counts_for_its_run_alone() {
    for resume in [None, Some((80, 24))] {
        let home = facade_base::test_support::TestFolder::new("box-of-its-run");
        let (messages, _) = messages();
        let stored = serde_json::json!({"left": "❯ ", "above": "────", "below": "────"});
        let file = crate::runtime::agent::state::state_file(&home);
        std::fs::write(file, serde_json::json!({"input_box": stored}).to_string()).unwrap();
        let input = plain_claude_frame("", "");
        let (actor, _cli) = recovered_actor(&home, &messages, &input, resume).await;
        assert_eq!(actor.typist.stored.is_some(), resume.is_none());
    }
}

/// An agent that a new daemon takes back with `home`'s facts, or its resume, adopted at the size
/// `resume`. Its CLI draws `shown` again.
async fn recovered_actor(
    home: &Path,
    messages: &Messages,
    shown: &str,
    resume: Option<(u16, u16)>,
) -> (Actor, TestCli) {
    let (mut actor, mut cli) = test_actor_unstarted(home, messages, "claude", 80, 24);
    let mut screen = facade_screen::Screen::new(80, 24, 0);
    screen.feed(shown.as_bytes());
    actor.recovered = true;
    actor.screen_start = Some(ScreenStart::Recovered {
        screen: Box::new(screen),
        log: None,
        restart_size: resume,
    });
    actor.begin(true, false, TerminalColors::default()).await;
    read_output(&mut actor, &mut cli, shown.as_bytes()).await;
    advance_delivery(&mut actor, 400).await;
    (actor, cli)
}

/// The actor settles an Escape by itself, with no message, key or output after it.
#[tokio::test]
async fn msg_39_an_escape_is_settled_while_nothing_else_happens() {
    let home = facade_base::test_support::TestFolder::new("settled-escape");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_unstarted(&home, &messages, "claude", 80, 24);
    let room = Arc::clone(&actor.links.room);
    let (send, commands) = mpsc::channel(4);
    let actor = tokio::spawn(async move {
        let colors = TerminalColors::default();
        actor.run(commands, false, false, colors).await;
        actor
    });
    for key in [b"\x12", b"\x1b"] {
        let written = room.notified();
        tokio::pin!(written);
        written.as_mut().enable();
        let (reply, accepted) = oneshot::channel();
        let (input, run) = (Input::Raw(key.to_vec()), FIRST_RUN);
        let command = AgentCommand::WriteInput { input, run, reply };
        send.send(command).await.unwrap();
        accepted.await.unwrap().unwrap();
        let limit = Duration::from_secs(5);
        tokio::time::timeout(limit, written).await.unwrap();
        expect_cli_input(&mut cli, key);
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let later = Instant::now();
    let (reply, quiet) = oneshot::channel();
    send.send(AgentCommand::Quiesce { reply }).await.unwrap();
    quiet.await.unwrap();
    drop(send);
    let actor = actor.await.unwrap();
    assert!(!actor.person.lone_escape());
    assert!(!actor.person.text.blocked(), "the search is over");
    // MSG-29. The key counts from then on.
    assert!(actor.person.last_key() < Some(later));
}

/// MSG-29, MSG-39. No key holds a message once its quiet time is over and the box reads empty: not
/// Ctrl+R at the input, nor Ctrl+R let go, pasted or answering a question.
#[tokio::test]
async fn msg_29_no_key_holds_a_message_once_the_box_reads_empty() {
    for (keys, menu) in [
        ("\x12", false),
        ("\x1b[114;5:3u", false),
        ("\x1b[200~\x12\x1b[201~", false),
        ("\x12", true),
    ] {
        let home = facade_base::test_support::TestFolder::new("no-ctrl-r");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        draw_input(&mut actor, "");
        if menu {
            read_output(&mut actor, &mut cli, synchronized(MENU).as_bytes()).await;
        }
        write_person_bytes(&mut actor, &mut cli, keys.as_bytes()).await;
        draw_input(&mut actor, "");
        let deadline = Instant::now() + Duration::from_secs(60);
        let _result = queue_a_message(&mut actor, &messages, deadline);
        advance_delivery(&mut actor, 31_000).await;
        assert_eq!(pending_delivery_bytes(&actor), HEADER.len(), "{keys:?}");
    }
}
