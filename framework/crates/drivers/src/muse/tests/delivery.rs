//! Messages typed into Muse Code over its recorded screens. The kernel runs these tests where it
//! delivers messages.

#![cfg(test)]

use super::*;

// Muse 1.4.25 on Windows, 120 columns by 30 rows. The composer and its cursor are
// from the recording. The clock and the CLI's responses to the new keys are controlled.
const MUSE_WINDOWS_DRAFT: &str = "📨 Message m35 from command line · no reply address: answer in your terminal\n\
     perf-busy-25-11\ncount from 1 to 300, one number per line, no tools";

fn muse_windows_output() -> Vec<&'static [u8]> {
    recorded_output(include_bytes!(
        "../cases/agent/muse-1.4.25-win32-delivery.log"
    ))
}

async fn muse_windows_first_enter(
    home: &Path,
    messages: &Messages,
    frames: &[&[u8]],
    deadline: Instant,
    text: &str,
) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
    let (mut actor, mut cli) = test_actor_sized(home, messages, "muse", 120, 30).await;
    let program = crate::runtime::catalog::cli_if_valid(Some("muse"));
    // Use Muse's Windows console settings on every host playing the recorded output.
    let console = facade_kernel::interface::typing::ConsoleTyping {
        per_char: Duration::from_millis(1),
        records_above_bmp: true,
        line_break: facade_base::terminal::KeyRecord::enter("Shift+Enter"),
        key_records: false,
    };
    actor.typist = Typist::new(program, Some(console), messages.delivery_handle());
    // The earlier startup records negotiate terminal modes. Begin with the empty composer.
    replay_output(&mut actor, &mut cli, &frames[6..24]).await;
    let (kept, settled) = post_new(messages, message(0, "a1"));
    actor.typist.deliver(MessageTyping::new(
        text.into(),
        number(&kept),
        deadline,
        Submission {
            text: text.into(),
            sender: Sender::person(),
        },
    ));
    until_offered(&mut actor).await;
    let paste = actor.pending_delivery.as_ref().unwrap();
    assert!(matches!(paste.kind, DeliveryWrite::Paste));
    let bytes = paste.write.clone();
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, &bytes);
    replay_header(&mut actor, &mut cli, text.chars().next().unwrap()).await;
    replay_output(&mut actor, &mut cli, &frames[24..123]).await;
    actor.type_next();
    tokio::time::advance(Duration::from_millis(900)).await;
    actor.type_next();
    let enter = actor.pending_delivery.as_ref().expect("the first Enter");
    assert!(matches!(enter.kind, DeliveryWrite::Submit));
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, b"\r");
    (actor, cli, settled)
}

/// MSG-36, MSG-37. Leave the draft alone and release the next delivery after Enter.
#[tokio::test(start_paused = true)]
async fn muse_leaves_both_added_blank_rows_after_an_intervening_edit() {
    // The PTY uses the real clock. Hold Tokio's clock until the test advances it.
    let (keep_clock, blocked) = hold_clock();
    let home = facade_base::test_support::TestFolder::new("actor-muse-blank-row");
    let (messages, _) = messages();
    let frames = muse_windows_output();
    assert_eq!(frames.len(), 299);
    let deadline = Instant::now() + Duration::from_secs(30);
    let (mut actor, mut cli, first) =
        muse_windows_first_enter(&home, &messages, &frames, deadline, MUSE_WINDOWS_DRAFT).await;
    // No fresh output after Enter yet, so the deadline is the only wake.
    assert_eq!(actor.typist_at, Some(deadline));

    let redraw = std::str::from_utf8(frames[123]).unwrap();
    let after = redraw.replace("\x1b[8;3H", "\x1b[8;4H");
    let two_blank_rows = redraw
        .replace("\x1b[10;1H", "\x1b[11;1H")
        .replace("\x1b[9;1H", "\x1b[9;1H  \x1b[10;1H");
    let text_on_row = redraw.replace("\x1b[9;1H", "x\x1b[9;1H");
    for other in [&after, &two_blank_rows, &text_on_row] {
        replay_output(&mut actor, &mut cli, &[other.as_bytes()]).await;
        assert!(actor.pending_delivery.is_none());
    }
    replay_output(&mut actor, &mut cli, &frames[123..153]).await;
    tokio::time::advance(Duration::from_millis(1199)).await;
    actor.type_next();
    assert!(actor.pending_delivery.is_none());
    tokio::time::advance(Duration::from_millis(1)).await;
    actor.type_next();
    assert!(
        actor.pending_delivery.is_none(),
        "Enter must not be repeated"
    );

    // A further redraw adds a second blank row and puts the caret at its start.
    let second_break = two_blank_rows.replace("\x1b[8;3H", "\x1b[9;3H");
    replay_output(&mut actor, &mut cli, &[second_break.as_bytes()]).await;
    tokio::time::advance(Duration::from_millis(1200)).await;
    actor.type_next();
    assert!(actor.pending_delivery.is_none());
    assert!(first.borrow().is_none());

    tokio::time::advance(deadline - Instant::now()).await;
    actor.type_next();
    assert!(actor.pending_delivery.is_none(), "no Backspace goes");
    assert!(matches!(
        first.borrow().as_ref(),
        Some(Settled::Kept(message))
            if message.delivery.status == DeliveryStatus::Failure
                && message.delivery.enter_written == Some(true)
    ));

    let next = queue_a_message(
        &mut actor,
        &messages,
        Instant::now() + Duration::from_secs(5),
    );
    until_offered(&mut actor).await;
    assert!(actor.pending_delivery.is_some() && next.borrow().is_none());
    // The person empties the composer.
    let empty = "\x1b[5;1H\x1b[J❯ \x1b[6;1H─\x1b[119b\x1b[5;3H";
    read_output(&mut actor, &mut cli, empty.as_bytes()).await;
    assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
    issue_delivery(&mut actor).await;
    send_body(&mut actor, &mut cli, "\x1b[5;3Ha").await;
    expect_cli_input(&mut cli, BODY);
    read_output(&mut actor, &mut cli, b"\x1b[5;3Ha message \x1b[5;13H").await;
    // The second message also waits out its Windows transfer estimate.
    let remaining = actor.typist_at.expect("the body is settling") - Instant::now();
    assert!(remaining >= Duration::from_millis(200));
    tokio::time::advance(remaining).await;
    actor.type_next();
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, b"\r");
    read_output(&mut actor, &mut cli, b"\x1b[5;3H          \x1b[5;3H").await;
    tokio::time::advance(Duration::from_millis(200)).await;
    actor.type_next();
    assert!(was_delivered(&next));
    drop(keep_clock);
    blocked.await.unwrap();
}

/// MSG-33: on its recorded Windows screens, Muse Code gets a message that ends in line breaks and
/// other whitespace as the same keys as the message without them, the space after its last visible
/// character included. The first Enter goes over the drawn draft, and the emptied composer delivers
/// the message.
#[tokio::test(start_paused = true)]
async fn msg_33_a_message_that_ends_in_line_breaks_is_submitted_on_windows() {
    let (keep_clock, blocked) = hold_clock();
    let muse = muse_windows_output();
    for ending in ["\n", "\r\n", "\r", "\n\n\n", " \n\t"] {
        let home = facade_base::test_support::TestFolder::new("actor-muse-final-line-break");
        let (posts, _) = messages();
        let deadline = Instant::now() + Duration::from_secs(30);
        let text = format!("{MUSE_WINDOWS_DRAFT}{ending}");
        let (mut actor, mut cli, settled) =
            muse_windows_first_enter(&home, &posts, &muse, deadline, &text).await;
        replay_output(&mut actor, &mut cli, &muse[123..125]).await;
        let empty = "\x1b[5;1H\x1b[J❯ \x1b[6;1H─\x1b[119b\x1b[5;3H";
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        tokio::time::advance(Duration::from_millis(1782)).await;
        actor.type_next();
        assert!(actor.pending_delivery.is_none(), "{ending:?}");
        assert!(was_delivered(&settled), "{ending:?}");
    }
    drop(keep_clock);
    blocked.await.unwrap();
}

/// MSG-36. A completed submission gets only one Enter.
#[tokio::test(start_paused = true)]
async fn muse_receives_a_single_enter_when_the_composer_empties() {
    let (keep_clock, blocked) = hold_clock();
    let home = facade_base::test_support::TestFolder::new("actor-muse-empty-after-enter");
    let (messages, _) = messages();
    let frames = muse_windows_output();
    let deadline = Instant::now() + Duration::from_secs(30);
    let (mut actor, mut cli, settled) =
        muse_windows_first_enter(&home, &messages, &frames, deadline, MUSE_WINDOWS_DRAFT).await;
    replay_output(&mut actor, &mut cli, &frames[123..125]).await;
    let empty = "\x1b[5;1H\x1b[J❯ \x1b[6;1H─\x1b[119b\x1b[5;3H";
    read_output(&mut actor, &mut cli, empty.as_bytes()).await;
    tokio::time::advance(Duration::from_millis(1782)).await;
    actor.type_next();
    assert!(actor.pending_delivery.is_none());
    tokio::time::advance(Duration::from_millis(200)).await;
    actor.type_next();
    assert!(was_delivered(&settled));
    drop(keep_clock);
    blocked.await.unwrap();
}
