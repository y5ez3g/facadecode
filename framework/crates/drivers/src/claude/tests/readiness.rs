//! Claude Code's trust question on its recorded screens. The kernel runs these tests where it waits
//! until a CLI is ready.

#![cfg(test)]

use super::*;

#[test]
fn sec_4_a_split_read_cannot_end_the_trust_watch() {
    let bytes = include_bytes!("../cases/input/claude-2.1.339-trust-40.vt");
    let cli = crate::runtime::catalog::cli_if_valid(Some("claude"));
    for cut in 0..=bytes.len() {
        let mut screen = Screen::new(40, 20, 0);
        let now = Instant::now();
        let mut readiness = Readiness::new(cli, "a1");
        readiness.begin(now, ToolsGiven::Injected, true);
        let mut keys = Vec::new();
        for (chunk, delay) in [
            (&bytes[..cut], Duration::ZERO),
            (&bytes[cut..], Duration::ZERO),
            (&[][..], SCREEN_STILL),
        ] {
            if chunk.is_empty() && delay.is_zero() {
                continue;
            }
            screen.feed(chunk);
            let input = crate::runtime::agent::reading::InputReading::at(
                cli,
                false,
                None,
                &screen.view().into(),
                &Default::default(),
            );
            let view = StartView {
                screen: &screen,
                frame: &screen.view().into(),
                input: input.info.state,
                works: false,
                start_bound: None,
                drawn_at: Some(now),
                typing: false,
            };
            readiness.step(now + delay, &view, &mut |press| {
                let Press::Keys(answer) = press else { panic!() };
                keys.extend(answer);
                Ok(())
            });
        }
        assert_eq!(keys, ["Down"], "split at byte {cut}");
    }
}
