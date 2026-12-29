//! A line a person types by hand and enters is said once the CLI shows that it took the line
//! (MSG-58): also when the Enter goes on before the CLI drew the keys or while it draws a frame,
//! when the terminal reported a key let go, the mouse moving or the focus changing after the CLI
//! drew the line, and when one read holds several frames the CLI drew after the Enter, also one that
//! ends in the middle of a character. The tests replay screen records from the owner's own test,
//! with the person's keys put back before the frames that drew them and the Enter placed as each
//! test says. The Enter waits out its hold with no new frame.

use std::ops::Range;

use super::*;

/// Devin 3000.17.16 on macOS, from its start at 108×57 until it shows its working hint after `hi`.
/// The plan's remaining share is replaced with equal-width text.
const DEVIN: &[u8] = include_bytes!("devin-3000.17.16-macos-fast-enter.log");
/// After this record Devin asks whether to switch its theme, and the person answers with Enter.
const DEVIN_THEME: usize = 6;
/// After this record the person types `hi` and presses Enter. Devin draws `hi` in the next one.
const DEVIN_TYPED: usize = 15;
/// The records Devin wrote after the Enter.
const DEVIN_AFTER: Range<usize> = 16..19;
/// The record that draws `hi`, and the next one, which ends in the middle of a character.
const DEVIN_SPLIT: Range<usize> = 16..18;

/// Devin 3000.17.16 on macOS in VS Code's dark terminal, from its start at 108×57 until it shows its
/// working hint after `say ok 6`. Devin asks whether to switch to the dark theme it detected, and the
/// person keeps its light one. The plan's reset time is replaced with equal-width text.
const DEVIN_LIGHT: &[u8] = include_bytes!("devin-3000.17.16-macos-light-theme.log");
/// After this record the person presses Down to `No, keep current`.
const DEVIN_LIGHT_ASKS: usize = 4;
/// After this record the person presses Enter on it.
const DEVIN_LIGHT_KEPT: usize = 11;
/// From the record after this one, Devin draws each key of the line in a record of its own.
const DEVIN_LIGHT_TYPED: usize = 21;

/// Codex 0.173.0 on Linux, from its start at 94×45 until it clears its input after `hi`.
const CODEX: &[u8] = include_bytes!("codex-0.173.0-linux-fast-enter.log");
/// Codex draws the `h` in the record after `CODEX_H`, and the `i` in the record after `CODEX_I`.
const CODEX_H: usize = 28;
const CODEX_I: usize = 39;
/// In this record Codex draws `hi` in a complete frame.
const CODEX_DRAWN: usize = 47;
/// Codex begins a frame in this record, a synchronized update that the next one ends.
const CODEX_DRAWING: usize = 48;
/// The records Codex wrote after the Enter.
const CODEX_AFTER: Range<usize> = 49..61;

/// What VS Code's terminal writes between the drawn line and the Enter: the `i` let go, once the
/// CLI pushes the kitty keyboard flags 7 as Codex does; a mouse motion, for its any-motion
/// tracking (1003); and the focus coming back, for its focus reports (1004).
const REPORTS: [(&str, &[u8]); 3] = [
    ("key release", b"\x1b[105;1:3u"),
    ("mouse motion", b"\x1b[<35;40;2M"),
    ("focus in", b"\x1b[I"),
];

/// The log's records as the actor reads them, each with the index of its last record. The records
/// in `together` come in one read, as they do when the actor reads them late.
fn reads(log: &'static [u8], together: Range<usize>) -> Vec<(usize, Vec<u8>)> {
    let mut reads: Vec<(usize, Vec<u8>)> = Vec::new();
    for (index, output) in recorded_output(log).into_iter().enumerate() {
        match reads.last_mut() {
            Some((last, read)) if together.contains(last) && together.contains(&index) => {
                read.extend_from_slice(output);
                *last = index;
            }
            _ => reads.push((index, output.to_vec())),
        }
    }
    reads
}

async fn replay(actor: &mut Actor, cli: &mut TestCli, read: &[u8]) {
    let event = actor.terminal.replay_read(read);
    actor.take_terminal(event);
    read_queued_probe_input(actor, cli).await;
}

async fn advance(by: Duration) {
    tokio::time::pause();
    tokio::time::advance(by).await;
    tokio::time::resume();
}

/// Holds Tokio's clock, which the PTY's real waits would otherwise let move on, until the sender
/// is dropped and the task awaited: the test moves it with `tokio::time::advance` alone.
fn hold_clock() -> (std::sync::mpsc::Sender<()>, tokio::task::JoinHandle<()>) {
    tokio::time::pause();
    let (keep, clock) = std::sync::mpsc::channel::<()>();
    let held = tokio::task::spawn_blocking(move || {
        let _ = clock.recv_timeout(Duration::from_secs(5));
    });
    (keep, held)
}

/// The person types `keys` a key at a time, quickly.
async fn person_types(actor: &mut Actor, cli: &mut TestCli, keys: &str) {
    for key in keys.as_bytes().chunks(1) {
        write_person_bytes(actor, cli, key).await;
        advance(Duration::from_millis(60)).await;
    }
}

/// The person presses Enter: the actor's loop follows the held Enter each time it wakes, with no
/// new frame from the CLI, until the Enter reaches the CLI.
async fn person_enters(actor: &mut Actor, cli: &mut TestCli) {
    actor
        .take_input(Input::Raw(b"\r".to_vec()), actor.run)
        .unwrap();
    while actor.held_enter.is_some() {
        let wake = actor.enter_wake().expect("a held Enter wakes the actor");
        advance(wake.saturating_duration_since(Instant::now())).await;
        actor.follow_enter();
    }
    actor.release_held();
    write_input(actor).await;
    actor.take_terminal(TerminalEvent::Wrote);
    expect_cli_input(cli, b"\r");
}

fn said(actor: &Actor) -> Option<(&str, &str)> {
    actor
        .state
        .said_line()
        .map(|said| (said.text.as_str(), said.from.as_str()))
}

/// In the owner's test, Devin on macOS drew `hi` only after the Enter's hold ended.
#[tokio::test]
async fn devin_on_macos_says_a_line_entered_before_it_drew_it() {
    let mut wrong = Vec::new();
    for together in [0..0, DEVIN_AFTER, DEVIN_SPLIT] {
        let home = crate::test_folder::TestFolder::new("typed-line-devin");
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

/// In the owner's test, Devin on macOS asked whether to switch to the dark theme it detected, and
/// the person kept its light one. Its input then shows a hint no probe has read, and the line the
/// person typed after it is said.
#[tokio::test]
async fn devin_on_macos_says_a_line_typed_after_its_theme_question() {
    let home = crate::test_folder::TestFolder::new("typed-line-devin-light");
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

/// An Escape whose wait for the rest of a sequence ends is a key that edits the input, also where the
/// actor's own timer ends that wait: the line no frame showed before it is not said.
#[tokio::test]
async fn an_escape_after_the_enter_ends_the_line_no_frame_showed() {
    let home = crate::test_folder::TestFolder::new("typed-line-escape");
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

/// A CLI that draws the line, then in the same read clears it in a synchronized update, has the
/// line said: the frame before the update is whole, as Muse Code draws its input around an Enter.
#[tokio::test]
async fn a_line_drawn_just_before_an_update_that_clears_it_is_said() {
    let home = crate::test_folder::TestFolder::new("typed-line-before-update");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor(&home, &messages).await;
    replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    person_types(&mut actor, &mut cli, "ship it").await;
    person_enters(&mut actor, &mut cli).await;
    let read = plain_claude_frame("ship it", "") + &synchronized(&plain_claude_frame("", ""));
    replay(&mut actor, &mut cli, read.as_bytes()).await;
    assert_eq!(said(&actor), Some(("ship it", "human")));
}

/// A line the CLI did not take, pasted into again, is said with both pastes where the CLI drew the
/// new draft and a terminal report came before the next Enter, also when its next frame empties
/// the input without drawing the line again. The person types and pastes again 6 seconds after
/// the first Enter, past the 4 seconds in which a frame can say that Enter's line, as people do.
#[tokio::test]
async fn a_line_pasted_into_again_is_said_after_a_report_before_its_enter() {
    let home = crate::test_folder::TestFolder::new("typed-line-pasted-again-report");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor(&home, &messages).await;
    let first = "[Pasted text #1 +1 lines]";
    let both = format!("{first} and [Pasted text #2 +1 lines]");
    replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    write_person_bytes(&mut actor, &mut cli, b"\x1b[200~a\rb\x1b[201~").await;
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(first, "").as_bytes(),
    )
    .await;
    person_enters(&mut actor, &mut cli).await;
    // The CLI does not take the line.
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(first, "").as_bytes(),
    )
    .await;
    advance(Duration::from_secs(6)).await;
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(first, "").as_bytes(),
    )
    .await;
    write_person_bytes(&mut actor, &mut cli, b" and \x1b[200~c\rd\x1b[201~").await;
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(&both, "").as_bytes(),
    )
    .await;
    write_person_bytes(&mut actor, &mut cli, b"\x1b[I").await;
    person_enters(&mut actor, &mut cli).await;
    replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    assert_eq!(said(&actor), Some(("a b and c d", "human")));
}

/// Another Enter over a line the CLI did not take, pressed 6 seconds later as a person does, says
/// the line with what was pasted into it (MSG-58).
#[tokio::test]
async fn an_enter_again_long_after_one_the_cli_did_not_take_says_its_paste() {
    let home = crate::test_folder::TestFolder::new("typed-line-enter-again-late");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor(&home, &messages).await;
    let first = "[Pasted text #1 +1 lines]";
    replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    write_person_bytes(&mut actor, &mut cli, b"\x1b[200~a\rb\x1b[201~").await;
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(first, "").as_bytes(),
    )
    .await;
    person_enters(&mut actor, &mut cli).await;
    // The CLI does not take the line, and draws it again after the person waited.
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(first, "").as_bytes(),
    )
    .await;
    advance(Duration::from_secs(6)).await;
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(first, "").as_bytes(),
    )
    .await;
    person_enters(&mut actor, &mut cli).await;
    replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    assert_eq!(said(&actor), Some(("a b", "human")));
}

/// A line the CLI shows as taken only 6 seconds after the person's Enter, past the 4 seconds in
/// which a frame says it, is not said. The next line, which the CLI shows with the same
/// placeholder for a new paste of the same size, is said with that paste alone (MSG-58).
#[tokio::test]
async fn a_line_taken_after_4_seconds_is_not_said_nor_kept_for_the_next_line() {
    let home = crate::test_folder::TestFolder::new("typed-line-taken-late");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor(&home, &messages).await;
    let placeholder = "[Pasted text #1 +1 lines]";
    replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    write_person_bytes(&mut actor, &mut cli, b"\x1b[200~a\rb\x1b[201~").await;
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(placeholder, "").as_bytes(),
    )
    .await;
    person_enters(&mut actor, &mut cli).await;
    // The CLI takes the line, or empties its input, only 6 seconds later.
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(placeholder, "").as_bytes(),
    )
    .await;
    advance(Duration::from_secs(6)).await;
    replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    assert_eq!(said(&actor), None);
    // The person pastes and types a new line, which the CLI numbers from #1 again.
    write_person_bytes(&mut actor, &mut cli, b"\x1b[200~c\rd\x1b[201~ new").await;
    let next = format!("{placeholder} new");
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(&next, "").as_bytes(),
    )
    .await;
    person_enters(&mut actor, &mut cli).await;
    replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    assert_eq!(said(&actor), Some(("c d new", "human")));
}

/// A line the CLI hides behind a screen with no input 6 seconds after the person's Enter, as while
/// it works, is not kept: the next line, which the CLI shows with the same placeholder for a new
/// paste of the same size, is said with that paste alone (MSG-58).
#[tokio::test]
async fn a_line_hidden_after_4_seconds_is_not_kept_for_the_next_line() {
    let home = crate::test_folder::TestFolder::new("typed-line-hidden-late");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor(&home, &messages).await;
    let placeholder = "[Pasted text #1 +1 lines]";
    replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    write_person_bytes(&mut actor, &mut cli, b"\x1b[200~a\rb\x1b[201~").await;
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(placeholder, "").as_bytes(),
    )
    .await;
    person_enters(&mut actor, &mut cli).await;
    advance(Duration::from_secs(6)).await;
    replay(&mut actor, &mut cli, b"\x1b[2J\x1b[HWorking").await;
    assert_eq!(said(&actor), None);
    // The person pastes and types a new line, which the CLI shows when it gives the input back.
    write_person_bytes(&mut actor, &mut cli, b"\x1b[200~c\rd\x1b[201~ new").await;
    let next = format!("{placeholder} new");
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(&next, "").as_bytes(),
    )
    .await;
    person_enters(&mut actor, &mut cli).await;
    replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    assert_eq!(said(&actor), Some(("c d new", "human")));
}

/// A line the CLI hides behind a screen with no input right after the person's Enter is not kept:
/// the next line, which the person pastes and types, is said with its own paste alone. They paste
/// and type 6 seconds later, and the CLI draws that line before the next Enter or after it; or
/// they paste and type at once, and press Enter 6 seconds after the CLI drew it.
#[tokio::test]
async fn a_line_hidden_before_4_seconds_pass_is_not_kept_for_the_next_line() {
    for (enter_first, wait_last) in [(false, false), (true, false), (false, true)] {
        let home = crate::test_folder::TestFolder::new("typed-line-hidden-early");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        let placeholder = "[Pasted text #1 +1 lines]";
        replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        write_person_bytes(&mut actor, &mut cli, b"\x1b[200~a\rb\x1b[201~").await;
        replay(
            &mut actor,
            &mut cli,
            plain_claude_frame(placeholder, "").as_bytes(),
        )
        .await;
        person_enters(&mut actor, &mut cli).await;
        replay(&mut actor, &mut cli, b"\x1b[2J\x1b[HWorking").await;
        if !wait_last {
            advance(Duration::from_secs(6)).await;
        }
        write_person_bytes(&mut actor, &mut cli, b"\x1b[200~c\rd\x1b[201~ new").await;
        let next = format!("{placeholder} new");
        if enter_first {
            person_enters(&mut actor, &mut cli).await;
            replay(
                &mut actor,
                &mut cli,
                plain_claude_frame(&next, "").as_bytes(),
            )
            .await;
        } else {
            replay(
                &mut actor,
                &mut cli,
                plain_claude_frame(&next, "").as_bytes(),
            )
            .await;
            if wait_last {
                advance(Duration::from_secs(6)).await;
            }
            person_enters(&mut actor, &mut cli).await;
        }
        replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        assert_eq!(
            said(&actor),
            Some(("c d new", "human")),
            "enter first: {enter_first}, wait last: {wait_last}"
        );
    }
}

/// A line the CLI did not take twice, typed into between the Enters, is not said with a paste
/// that came 6 seconds after the second Enter in place of the first one, where the CLI draws
/// nothing after the second Enter: once it empties the input without drawing the new paste,
/// nothing is said, and after another Enter 6 seconds later the line keeps its placeholder, as
/// before MSG-58 kept a line past 4 seconds.
#[tokio::test]
async fn a_paste_long_after_a_second_ignored_enter_does_not_take_the_first_paste_s_place() {
    for enter_again in [false, true] {
        let home = crate::test_folder::TestFolder::new("typed-line-paste-after-second-enter");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        let placeholder = "[Pasted text #1 +1 lines]";
        let edited = format!("{placeholder} old");
        replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        write_person_bytes(&mut actor, &mut cli, b"\x1b[200~a\rb\x1b[201~").await;
        replay(
            &mut actor,
            &mut cli,
            plain_claude_frame(placeholder, "").as_bytes(),
        )
        .await;
        person_enters(&mut actor, &mut cli).await;
        replay(
            &mut actor,
            &mut cli,
            plain_claude_frame(placeholder, "").as_bytes(),
        )
        .await;
        write_person_bytes(&mut actor, &mut cli, b" old").await;
        replay(
            &mut actor,
            &mut cli,
            plain_claude_frame(&edited, "").as_bytes(),
        )
        .await;
        person_enters(&mut actor, &mut cli).await;
        // The CLI draws nothing more until it empties the input.
        advance(Duration::from_secs(6)).await;
        write_person_bytes(&mut actor, &mut cli, b"\x1b[200~c\rd\x1b[201~").await;
        person_enters(&mut actor, &mut cli).await;
        if enter_again {
            advance(Duration::from_secs(6)).await;
            person_enters(&mut actor, &mut cli).await;
        }
        replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        let expected = enter_again.then_some((edited.as_str(), "human"));
        assert_eq!(said(&actor), expected, "enter again: {enter_again}");
    }
}

/// A line the CLI did not take, before which the person pastes again after moving the cursor to
/// the start, with a CLI that shows each paste of the same size the same way, as Grok Build does:
/// the next Enter keeps the placeholders rather than put the pastes in the wrong order (MSG-58).
#[tokio::test]
async fn a_paste_after_a_cursor_move_is_not_read_as_after_the_line() {
    let home = crate::test_folder::TestFolder::new("typed-line-moved");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor(&home, &messages).await;
    let placeholder = "[Pasted text #1 +1 lines]";
    replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    write_person_bytes(&mut actor, &mut cli, b"\x1b[200~a\rb\x1b[201~").await;
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(placeholder, "").as_bytes(),
    )
    .await;
    person_enters(&mut actor, &mut cli).await;
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(placeholder, "").as_bytes(),
    )
    .await;
    advance(Duration::from_secs(6)).await;
    write_person_bytes(&mut actor, &mut cli, b"\x01\x1b[200~c\rd\x1b[201~ and \x05").await;
    let both = format!("{placeholder} and {placeholder}");
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(&both, "").as_bytes(),
    )
    .await;
    person_enters(&mut actor, &mut cli).await;
    replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    assert_eq!(said(&actor), Some((both.as_str(), "human")));
}

/// A line the person empties with Ctrl+C, types and pastes into again and enters, before the CLI
/// drew any of it, is said as the CLI draws it after the Enter. On Windows the CLI reads the Ctrl+C
/// on its own and draws the empty input first, which does not show that it took a line.
#[tokio::test]
async fn a_line_cleared_and_pasted_into_before_the_cli_drew_it_is_said_as_drawn_after_it() {
    let home = crate::test_folder::TestFolder::new("typed-line-cleared-before-drawn");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor(&home, &messages).await;
    let first = "[Pasted text #1 +1 lines]";
    replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    write_person_bytes(&mut actor, &mut cli, b"\x1b[200~a\rb\x1b[201~").await;
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(first, "").as_bytes(),
    )
    .await;
    person_enters(&mut actor, &mut cli).await;
    // The CLI does not take the line.
    replay(
        &mut actor,
        &mut cli,
        plain_claude_frame(first, "").as_bytes(),
    )
    .await;
    write_person_bytes(&mut actor, &mut cli, b"\x03then \x1b[200~c\rd\x1b[201~").await;
    person_enters(&mut actor, &mut cli).await;
    for draft in ["", "then ", "then [Pasted text #2 +1 lines]", ""] {
        replay(
            &mut actor,
            &mut cli,
            plain_claude_frame(draft, "").as_bytes(),
        )
        .await;
    }
    assert_eq!(said(&actor), Some(("then c d", "human")));
}

/// After an Enter the CLI did not take, a key other than text or a cursor move ends the line,
/// whether the person presses it or an agent sends it: the input it may empty says nothing, also
/// where the CLI draws it before the person's Escape is known to be a key of its own.
#[tokio::test]
async fn a_key_other_than_text_after_the_enter_ends_the_line() {
    let mut wrong = Vec::new();
    for (name, bytes) in [
        ("Backspace", b"\x7f".as_slice()),
        ("Ctrl+W", b"\x17"),
        ("Tab", b"\t"),
        ("Ctrl+C", b"\x03"),
        ("Esc", b"\x1b"),
        ("Shift+Tab", b"\x1b[Z"),
    ] {
        for agent in [false, true] {
            let home = crate::test_folder::TestFolder::new("typed-line-key-ends");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
            person_types(&mut actor, &mut cli, "hi").await;
            replay(
                &mut actor,
                &mut cli,
                plain_claude_frame("hi", "").as_bytes(),
            )
            .await;
            person_enters(&mut actor, &mut cli).await;
            // The CLI does not take the line.
            replay(
                &mut actor,
                &mut cli,
                plain_claude_frame("hi", "").as_bytes(),
            )
            .await;
            if agent {
                let (typing, _answer) = Typing::keys(&[name.into()]).unwrap();
                actor.take_input(Input::Typed(typing), actor.run).unwrap();
                write_input(&mut actor).await;
                actor.take_terminal(TerminalEvent::Wrote);
                expect_cli_input(&mut cli, bytes);
            } else {
                write_person_bytes(&mut actor, &mut cli, bytes).await;
            }
            replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
            if let Some((text, _)) = said(&actor) {
                wrong.push((name, agent, text.to_owned()));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// A cursor move after an Enter the CLI did not take leaves the line as it is, whether the person
/// presses it, also as the kitty keyboard protocol sends it, or an agent sends it: the empty input
/// after it says the line.
#[tokio::test]
async fn a_cursor_move_after_the_enter_keeps_the_line() {
    let mut wrong = Vec::new();
    for (name, bytes, agent) in [
        ("Left", b"\x1b[D".as_slice(), false),
        ("Left", b"\x1b[D", true),
        ("Ctrl+A", b"\x01", false),
        ("Ctrl+A", b"\x01", true),
        ("Ctrl+A", b"\x1b[97;5u", false),
    ] {
        let home = crate::test_folder::TestFolder::new("typed-line-move-keeps");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        person_types(&mut actor, &mut cli, "hi").await;
        replay(
            &mut actor,
            &mut cli,
            plain_claude_frame("hi", "").as_bytes(),
        )
        .await;
        person_enters(&mut actor, &mut cli).await;
        replay(
            &mut actor,
            &mut cli,
            plain_claude_frame("hi", "").as_bytes(),
        )
        .await;
        if agent {
            let (typing, _answer) = Typing::keys(&[name.into()]).unwrap();
            actor.take_input(Input::Typed(typing), actor.run).unwrap();
            write_input(&mut actor).await;
            actor.take_terminal(TerminalEvent::Wrote);
            expect_cli_input(&mut cli, bytes);
        } else {
            write_person_bytes(&mut actor, &mut cli, bytes).await;
        }
        replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        if said(&actor) != Some(("hi", "human")) {
            wrong.push((
                name,
                bytes,
                agent,
                said(&actor).map(|(text, _)| text.to_owned()),
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// A terminal report that comes in two reads, its Escape first, leaves the line the CLI draws in
/// between, as it draws keys it had yet to draw, and the empty input after the report says it.
#[tokio::test]
async fn a_line_drawn_while_a_report_comes_in_two_parts_is_said() {
    let home = crate::test_folder::TestFolder::new("typed-line-split-report");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor(&home, &messages).await;
    replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    person_types(&mut actor, &mut cli, "ship it").await;
    person_enters(&mut actor, &mut cli).await;
    // The report's second part comes within the Escape's wait, also on a slow machine.
    let (keep, held) = hold_clock();
    write_person_bytes(&mut actor, &mut cli, b"\x1b").await;
    let drawn = plain_claude_frame("ship it", "");
    replay(&mut actor, &mut cli, drawn.as_bytes()).await;
    write_person_bytes(&mut actor, &mut cli, b"[I").await;
    replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    drop(keep);
    held.await.unwrap();
    assert_eq!(said(&actor), Some(("ship it", "human")));
}

/// A synchronized update the CLI empties the input in, and that ends at its deadline while the
/// person's Escape may still be a key of its own, says nothing: the Escape ends the line. The
/// Escape comes 120 ms into the update, and the test does what the actor's loop does at the
/// update's deadline 30 ms later.
#[tokio::test]
async fn an_update_that_ends_at_its_deadline_before_an_escape_is_known_says_nothing() {
    let home = crate::test_folder::TestFolder::new("typed-line-escape-update");
    let (messages, _) = messages();
    let (mut actor, mut cli) = test_actor(&home, &messages).await;
    let drawn = plain_claude_frame("hi", "");
    replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
    person_types(&mut actor, &mut cli, "hi").await;
    replay(&mut actor, &mut cli, drawn.as_bytes()).await;
    person_enters(&mut actor, &mut cli).await;
    replay(&mut actor, &mut cli, drawn.as_bytes()).await;
    let (keep, held) = hold_clock();
    let open = format!("\x1b[?2026h{}", plain_claude_frame("", ""));
    replay(&mut actor, &mut cli, open.as_bytes()).await;
    assert!(actor.screen().screen().is_drawing());
    tokio::time::advance(Duration::from_millis(120)).await;
    write_person_bytes(&mut actor, &mut cli, b"\x1b").await;
    tokio::time::advance(Duration::from_millis(30)).await;
    actor.end_sync();
    let due = actor.person.pending_escape_deadline().unwrap();
    tokio::time::advance(due.saturating_duration_since(Instant::now())).await;
    actor.finish_escape(Instant::now());
    drop(keep);
    held.await.unwrap();
    assert_eq!(said(&actor), None);
}

/// Codex draws in synchronized updates, and the Enter's hold can end while one is open, as it did in
/// the owner's test on Linux: the frame that update ends with shows the line.
#[tokio::test]
async fn codex_on_linux_says_a_line_entered_while_it_draws_a_frame() {
    let mut wrong = Vec::new();
    for together in [0..0, CODEX_AFTER] {
        let home = crate::test_folder::TestFolder::new("typed-line-codex-drawing");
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
        let home = crate::test_folder::TestFolder::new("typed-line-codex-report");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &messages, "codex", 94, 45).await;
        for (index, read) in reads(CODEX, 0..0) {
            replay(&mut actor, &mut cli, &read).await;
            match index {
                CODEX_H => person_types(&mut actor, &mut cli, "h").await,
                CODEX_I => person_types(&mut actor, &mut cli, "i").await,
                CODEX_DRAWN => {
                    assert_eq!(actor.read_screen_input().draft.as_deref(), Some("hi"));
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
