//! Lines the person enters in Devin over its recorded screens. The kernel runs these tests where it
//! follows an Enter.

#![cfg(test)]

use super::*;

/// Devin 3000.17.16 on macOS, from its start at 108×57 until it shows its working hint after
/// `hi`. The plan's remaining share is replaced with equal-width text.
const DEVIN: &[u8] = include_bytes!("../cases/agent/devin-3000.17.16-macos-fast-enter.log");
/// After this record Devin asks whether to switch its theme, and the person answers with Enter.
const DEVIN_THEME: usize = 6;
/// After this record the person types `hi` and presses Enter. Devin draws `hi` in the next one.
const DEVIN_TYPED: usize = 15;
/// The records Devin wrote after the Enter.
const DEVIN_AFTER: Range<usize> = 16..19;
/// The record that draws `hi`, and the next one, which ends in the middle of a character.
const DEVIN_SPLIT: Range<usize> = 16..18;

/// Devin 3000.17.16 on macOS in VS Code's dark terminal, from its start at 108×57 until it
/// shows its working hint after `say ok 6`. Devin asks whether to switch to the dark theme it
/// detected, and the person keeps its light one. The plan's reset time is replaced with
/// equal-width text.
const DEVIN_LIGHT: &[u8] = include_bytes!("../cases/agent/devin-3000.17.16-macos-light-theme.log");
/// After this record the person presses Down to `No, keep current`.
const DEVIN_LIGHT_ASKS: usize = 4;
/// After this record the person presses Enter on it.
const DEVIN_LIGHT_KEPT: usize = 11;
/// From the record after this one, Devin draws each key of the line in a record of its own.
const DEVIN_LIGHT_TYPED: usize = 21;

/// In the owner's test, Devin on macOS drew `hi` only after the Enter's hold ended.
#[tokio::test]
async fn devin_on_macos_says_a_line_entered_before_it_drew_it() {
    let mut wrong = Vec::new();
    for together in [0..0, DEVIN_AFTER, DEVIN_SPLIT] {
        let home = facade_base::test_support::TestFolder::new("typed-line-devin");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &messages, "devin", 108, 57).await;
        for (index, read) in reads(DEVIN, together.clone()) {
            replay(&mut actor, &mut cli, &read).await;
            if index == DEVIN_THEME {
                assert_eq!(
                    actor.read_screen_input().info.state,
                    InputState::Interaction
                );
                person_enters(&mut actor, &mut cli).await;
            }
            if index == DEVIN_TYPED {
                person_types(&mut actor, &mut cli, "hi").await;
                person_enters(&mut actor, &mut cli).await;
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

/// In the owner's test, Devin on macOS asked whether to switch to the dark theme it detected,
/// and the person kept its light one. Its input then shows a hint no probe has read, and the
/// line the person typed after it is said.
#[tokio::test]
async fn devin_on_macos_says_a_line_typed_after_its_theme_question() {
    let home = facade_base::test_support::TestFolder::new("typed-line-devin-light");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_sized(&home, &messages, "devin", 108, 57).await;
    let line = b"say ok 6";
    for (index, read) in reads(DEVIN_LIGHT, 0..0) {
        replay(&mut actor, &mut cli, &read).await;
        if index == DEVIN_LIGHT_ASKS {
            write_person_bytes(&mut actor, &mut cli, b"\x1b[B").await;
        }
        if index == DEVIN_LIGHT_KEPT {
            person_enters(&mut actor, &mut cli).await;
        }
        if let Some(key) = index
            .checked_sub(DEVIN_LIGHT_TYPED)
            .and_then(|at| line.get(at..at + 1))
        {
            advance(Duration::from_millis(60)).await;
            write_person_bytes(&mut actor, &mut cli, key).await;
        }
        if index == DEVIN_LIGHT_TYPED + line.len() {
            advance(Duration::from_millis(60)).await;
            person_enters(&mut actor, &mut cli).await;
        }
    }
    assert_eq!(said(&actor), Some(("say ok 6", "human")));
}

/// An Escape whose wait for the rest of a sequence ends is a key that edits the input, also
/// where the actor's own timer ends that wait: the line no frame showed before it is not said.
#[tokio::test]
async fn an_escape_after_the_enter_ends_the_line_no_frame_showed() {
    let home = facade_base::test_support::TestFolder::new("typed-line-escape");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor_sized(&home, &messages, "devin", 108, 57).await;
    for (index, read) in reads(DEVIN, 0..0) {
        replay(&mut actor, &mut cli, &read).await;
        if index == DEVIN_THEME {
            person_enters(&mut actor, &mut cli).await;
        }
        if index == DEVIN_TYPED {
            person_types(&mut actor, &mut cli, "hi").await;
            person_enters(&mut actor, &mut cli).await;
            write_person_bytes(&mut actor, &mut cli, b"\x1b").await;
            let due = actor.person.pending_escape_deadline().unwrap();
            advance(due.saturating_duration_since(Instant::now())).await;
            actor.finish_escape(Instant::now());
        }
    }
    assert_eq!(said(&actor), None);
}

/// What a person submitted to Devin, whose emptied input shows its submission hint.
mod said_hint {
    use super::super::said_hint::person_enters;
    use super::*;

    /// The records of the Devin journal: the one that draws the person's draft, and the first
    /// after their Enter.
    const DRAFT: usize = 16;
    const ENTER_AFTER: usize = 17;
    const WORKING_HINT: &[u8] = b"Guide Devin while it works";

    /// The Windows console journal of Devin 3000.15.14 from its start at 120×30 until the turn
    /// the person began with `1+1` ended. The working folder and the plan's remaining share are
    /// replaced with equal-width text.
    fn journal() -> Vec<Record<'static>> {
        let records = records(include_bytes!("../cases/agent/devin-said.log"));
        assert_eq!(records.len(), 50);
        records
    }

    /// Replays the Devin journal with the person typing `1+1` and pressing Enter, its working
    /// hint replaced by `hint`.
    async fn devin_journal(folder: &str, hint: &[u8]) -> Actor {
        assert_eq!(hint.len(), WORKING_HINT.len());
        let records = journal();
        let home = facade_base::test_support::TestFolder::new(folder);
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &messages, "devin", 120, 30).await;
        for record in &records[..DRAFT] {
            feed(&mut actor, *record);
            read_queued_input(&mut actor, &mut cli).await;
        }
        write_person_bytes(&mut actor, &mut cli, b"1+1").await;
        feed(&mut actor, records[DRAFT]);
        assert_eq!(actor.person.text.line(), Some("1+1"));
        person_enters(&mut actor, &mut cli).await;
        let mut replaced = 0;
        for record in &records[ENTER_AFTER..] {
            let mut bytes = Vec::new();
            if let Record::Output(output) = record {
                bytes.extend_from_slice(output);
                while let Some(at) = bytes
                    .windows(WORKING_HINT.len())
                    .position(|window| window == WORKING_HINT && window != hint)
                {
                    bytes[at..at + hint.len()].copy_from_slice(hint);
                    replaced += 1;
                }
                feed(&mut actor, Record::Output(&bytes));
            } else {
                feed(&mut actor, *record);
            }
            actor.follow_enter();
        }
        assert_eq!(replaced > 0, hint != WORKING_HINT);
        actor
    }

    // Devin never leaves its input blank: it draws its working hint there while it works.
    #[tokio::test]
    async fn devin_says_what_the_person_submitted() {
        let actor = devin_journal("said-devin", WORKING_HINT).await;
        assert_eq!(said(&actor), Some(("1+1", "human")));
    }

    #[tokio::test]
    async fn devin_says_only_the_typed_text_when_the_hint_changes() {
        let actor = devin_journal("said-devin-other", b"Guide Devin while it waits").await;
        assert_eq!(said(&actor), Some(("1+1", "human")));
    }
}
