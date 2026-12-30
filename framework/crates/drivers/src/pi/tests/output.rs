//! What Pi's recorded screens do to a message. The kernel runs these tests where it reads the screen.

#![cfg(test)]

use super::*;

/// MSG-28, MSG-54. Pi downloads its missing tools as it starts, with its input drawn and Idle
/// reported, and an Enter then only puts the line back. No message is typed meanwhile: one
/// whose deadline comes first fails with nothing typed, as `input_unknown` while no box is
/// stored, and a later one goes once the tools are there.
#[tokio::test]
async fn msg_28_no_message_goes_in_while_pi_downloads_its_tools() {
    let home = facade_base::test_support::TestFolder::new("pi-downloads");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_sized(&home, &messages, "pi", 120, 30).await;
    read_output(&mut actor, &mut cli, b"\x1b]7501;state=idle:app=pi\x1b\\").await;
    let downloads = recorded("pi", "pi-1.5.1/provisioning", "");
    // The recording holds no colors. Pi draws the notice dim.
    let notice = "fd not found. Downloading...";
    assert!(downloads.contains(notice));
    let downloads = downloads.replace(notice, &format!("\x1b[2m{notice}\x1b[22m"));
    read_output(&mut actor, &mut cli, downloads.as_bytes()).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let settled = queue_a_message(&mut actor, &messages, deadline);
    advance_delivery(&mut actor, 3_000).await;
    assert_eq!(pending_delivery_bytes(&actor), 0);
    assert!(settled.borrow().is_none());
    advance_delivery(&mut actor, 20_000).await;
    {
        let receipt = settled.borrow();
        let Some(Settled::Withdrawn(message)) = receipt.as_ref() else {
            panic!("{receipt:?}");
        };
        assert_eq!(message.delivery.reason, Some(DeliveryFailure::InputUnknown));
        assert_eq!(message.delivery.text_written, TextWritten::None);
    }
    assert_eq!(actor.terminal.written(), 0, "nothing was typed");

    let deadline = Instant::now() + Duration::from_secs(20);
    let _settled = queue_a_message(&mut actor, &messages, deadline);
    let done = "\x1b7\x1b[15;1H \x1b[2mfd installed to /work/bin/fd\x1b[22m\x1b8";
    read_output(&mut actor, &mut cli, synchronized(done).as_bytes()).await;
    advance_delivery(&mut actor, 250).await;
    issue_delivery(&mut actor).await;
    expect_cli_input(&mut cli, b"\x1b[200~a\x1b[201~");
}
