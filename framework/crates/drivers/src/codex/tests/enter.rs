//! Lines the person enters in Codex over its recorded screens. The kernel runs these tests where it
//! follows an Enter.

#![cfg(test)]

use super::*;

/// Codex 0.173.0 on Linux, from its start at 94×45 until it clears its input after `hi`.
const CODEX: &[u8] = include_bytes!("../cases/agent/codex-0.173.0-linux-fast-enter.log");
/// Codex draws the `h` in the record after `CODEX_H`, and the `i` in the record after
/// `CODEX_I`.
const CODEX_H: usize = 28;
const CODEX_I: usize = 39;
/// In this record Codex draws `hi` in a complete frame.
const CODEX_DRAWN: usize = 47;
/// Codex begins a frame in this record, a synchronized update that the next one ends.
const CODEX_DRAWING: usize = 48;
/// The records Codex wrote after the Enter.
const CODEX_AFTER: Range<usize> = 49..61;

/// Codex draws in synchronized updates, and the Enter's hold can end while one is open, as it
/// did in the owner's test on Linux: the frame that update ends with shows the line.
#[tokio::test]
async fn codex_on_linux_says_a_line_entered_while_it_draws_a_frame() {
    let mut wrong = Vec::new();
    for together in [0..0, CODEX_AFTER] {
        let home = facade_base::test_support::TestFolder::new("typed-line-codex-drawing");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &messages, "codex", 94, 45).await;
        for (index, read) in reads(CODEX, together.clone()) {
            replay(&mut actor, &mut cli, &read).await;
            match index {
                CODEX_H => person_types(&mut actor, &mut cli, "h").await,
                CODEX_I => person_types(&mut actor, &mut cli, "i").await,
                CODEX_DRAWING => {
                    assert!(actor.screen().screen().is_drawing());
                    person_enters(&mut actor, &mut cli).await;
                }
                _ => {}
            }
        }
        if said(&actor) != Some(("hi", "human")) {
            wrong.push((
                together,
                said(&actor).map(|(text, from)| format!("{from}: {text}")),
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// A report after Codex drew `hi` edits nothing, so the drawn line is what the Enter submits.
#[tokio::test]
async fn codex_on_linux_says_a_line_entered_after_a_terminal_report() {
    let mut wrong = Vec::new();
    for (name, report) in REPORTS {
        let home = facade_base::test_support::TestFolder::new("typed-line-codex-report");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &messages, "codex", 94, 45).await;
        for (index, read) in reads(CODEX, 0..0) {
            replay(&mut actor, &mut cli, &read).await;
            match index {
                CODEX_H => person_types(&mut actor, &mut cli, "h").await,
                CODEX_I => person_types(&mut actor, &mut cli, "i").await,
                CODEX_DRAWN => {
                    assert_eq!(actor.person.text.line(), Some("hi"));
                    write_person_bytes(&mut actor, &mut cli, report).await;
                    person_enters(&mut actor, &mut cli).await;
                }
                _ => {}
            }
        }
        if said(&actor) != Some(("hi", "human")) {
            wrong.push((
                name,
                said(&actor).map(|(text, from)| format!("{from}: {text}")),
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}
