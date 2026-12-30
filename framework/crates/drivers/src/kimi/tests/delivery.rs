//! Kimi Code's reported waits and the input shown while a dialog opens.

#![cfg(test)]

use super::*;
use facade_base::model::agent::WaitKind;

/// MSG-30, MSG-59. Leave the recorded idle input on screen for a second between
/// Kimi Code's permission report and its workspace trust dialog.
#[tokio::test]
async fn msg_30_kimi_holds_the_first_symbol_before_the_trust_dialog_appears() {
    let (keep, held) = hold_clock();
    let home = facade_base::test_support::TestFolder::new("actor-kimi-delayed-trust");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_sized(&home, &messages, "kimi", 125, 30).await;
    let frames = recorded_output(include_bytes!(
        "../cases/replays/kimi-2.11.1-macos-125-own-line-busy-idle-draft-emoji-long-shell-stop.log"
    ));

    // Start with the idle report and input box recorded after the trust check.
    replay_output(&mut actor, &mut cli, &frames[16..26]).await;
    assert!(actor.state.is_idle());
    assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
    read_output(&mut actor, &mut cli, frames[10]).await;
    assert_eq!(actor.state.reported_wait(), Some(WaitKind::Permission));
    assert!(actor.input_gate.blocks_delivery());

    let written = actor.terminal.written();
    let settled = queue_a_message(
        &mut actor,
        &messages,
        Instant::now() + Duration::from_secs(20),
    );
    for ms in [200, 800] {
        advance_delivery(&mut actor, ms).await;
        actor.read_screen_status();
        assert!(actor.input_gate.blocks_delivery() && actor.pending_delivery.is_none());
    }

    replay_output(&mut actor, &mut cli, &frames[11..15]).await;
    assert!(shown(&actor).contains("Trust this project?"));
    actor.type_next();
    assert!(actor.input_gate.blocks_delivery() && actor.pending_delivery.is_none());
    assert_eq!(actor.terminal.written(), written);
    assert!(settled.borrow().is_none());
    drop(keep);
    held.await.unwrap();
}
