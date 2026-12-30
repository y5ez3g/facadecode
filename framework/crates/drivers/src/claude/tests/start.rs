//! Claude Code's start on its recorded screens. The kernel runs these tests where it starts a run.

#![cfg(test)]

use super::*;

#[tokio::test]
async fn sec_4_focus_reports_do_not_cancel_authorized_trust() {
    let full = include_bytes!("../cases/input/claude-2.1.339-trust-40.vt");
    let mut results = vec![];
    let typed = Typing::text("x".into(), false, Sender::person()).unwrap();
    for (input, written) in [
        (None, ""),
        (Some(Input::Raw("\x1b[I".into())), "\x1b[I"),
        (Some(Input::Raw("x".into())), "x"),
        (Some(Input::Typed(typed)), "\x1b[200~x\x1b[201~"),
    ] {
        let home = facade_base::test_support::TestFolder::new("scope-trust");
        let (msgs, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &msgs, "claude", 40, 20).await;
        actor.ready_at = actor.readiness.begin(
            Instant::now(),
            crate::runtime::runs::ToolsGiven::Injected,
            true,
        );
        let event = actor.terminal.replay_read(full);
        actor.take_terminal(event);
        read_queued_input(&mut actor, &mut cli).await;
        assert_eq!(
            actor.read_screen_input().info.state,
            InputState::Interaction
        );
        if let Some(input) = input {
            actor.take_input(input, actor.run).unwrap();
            let got = read_queued_input(&mut actor, &mut cli).await;
            assert_eq!(got, written.as_bytes());
        }
        tokio::time::pause();
        tokio::time::advance(Duration::from_millis(1050)).await;
        tokio::time::resume();
        actor.step_start();
        actor.type_next();
        let out = read_queued_input(&mut actor, &mut cli).await;
        results.push(out);
    }
    let down = b"\x1b[B".to_vec();
    assert_eq!(results, vec![down.clone(), down, vec![], vec![]]);
}
