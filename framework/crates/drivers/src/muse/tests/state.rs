//! Muse Code's states over its recorded screens. The kernel runs these tests where it keeps an
//! agent's state.

#![cfg(test)]

use super::*;

/// MSG-48, MSG-49: Muse Code 1.4.25 on Windows at 120 by 30, recorded in a stress run, counted
/// from 1 to 300 in an answer taller than its screen and sent no reports. The turn is Working
/// and then done, never left Unknown.
#[test]
fn muse_s_turn_with_an_answer_taller_than_the_screen_ends_done() {
    let log = include_bytes!("../cases/state/muse-1.4.25-win32-long-answer.log");
    let mut rest = log.strip_prefix(b"facade screen log\n".as_slice()).unwrap();
    let now = Instant::now();
    let mut muse = tracker(Some("muse"), now);
    let mut screen = Screen::new(120, 30, 0);
    let mut worked = false;
    while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
        let length = std::str::from_utf8(&rest[..end]).unwrap();
        let length = length.strip_prefix("output ").unwrap().parse().unwrap();
        let (bytes, after) = rest[end + 1..].split_at(length);
        screen.feed(bytes);
        rest = &after[1..];
        muse.observe(&screen.view().into());
        worked |= state(&mut muse, now).0 == ManagedAgentState::Working;
    }
    assert!(worked);
    let later = now + STATE_HOLD;
    assert_eq!(state(&mut muse, later).0, ManagedAgentState::JustDone);
    muse.seen();
    assert_eq!(state(&mut muse, later).0, ManagedAgentState::Idle);
}
