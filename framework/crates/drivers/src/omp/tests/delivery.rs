//! Messages typed into Oh My Pi over its recorded screens. The kernel runs these tests where it
//! delivers messages.

#![cfg(test)]

use super::*;

fn omp_recorded_probe_frames() -> [&'static [u8]; 3] {
    let mut frames = include_bytes!("../cases/agent/omp-load.log").split(|&byte| byte == b'\n');
    [
        frames.next().unwrap(),
        frames.next().unwrap(),
        frames.next().unwrap(),
    ]
}

#[tokio::test]
async fn msg_33_omp_load_never_authorizes_an_automatic_space_or_backspace() {
    let home = facade_base::test_support::TestFolder::new("omp-no-probe");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_for(&home, &messages, "omp").await;
    for frame in omp_recorded_probe_frames()
        .into_iter()
        .chain([include_bytes!("../cases/agent/omp-soak-prediction.log").as_slice()])
    {
        read_output(&mut actor, &mut cli, frame).await;
        actor.type_next();
        assert!(actor.pending_delivery.is_none());
        assert_eq!(actor.terminal.queued(), 0);
    }
}
