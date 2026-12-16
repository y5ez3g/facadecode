//! The state readers against screens recorded from each CLI whose rule reads its screen, kept in
//! `tests/state/<cli>.json`. Each screen's label names the CLI's version, the system it ran on and
//! the screen; it expects `working`, `idle`, `blocked:<kind>`, `error:<the CLI's words>`, or `none`
//! where the screen is no evidence.

#[path = "../../../tests/support/catalog.rs"]
mod catalog;
mod recorded;

use facade_rules::{ScreenState, StateRule, find, read_state, rules};

/// How a recording writes `state`.
fn written(state: Option<ScreenState>) -> String {
    match state {
        None => "none".into(),
        Some(ScreenState::Working) => "working".into(),
        Some(ScreenState::Idle) => "idle".into(),
        Some(ScreenState::Blocked(kind)) => format!("blocked:{kind:?}").to_lowercase(),
        Some(ScreenState::Error(words)) => format!("error:{words}"),
    }
}

/// Reads every recorded state screen of `cli` as it expects, and checks that its recordings
/// expect each of `shown` and nothing else.
fn reads_as_recorded(cli: &str, shown: &[&str]) {
    let rule = find(cli).unwrap().unwrap();
    let screens = recorded::screens("state", cli);
    let mut wrong = Vec::new();
    let mut expected: Vec<&str> = Vec::new();
    for screen in &screens {
        let expect = screen["expect"].as_str().unwrap();
        let read = written(read_state(rule, &recorded::view_of(screen)));
        if read != expect {
            wrong.push(format!("{}: {read}, expected {expect}", screen["label"]));
        }
        // An error's words differ from screen to screen; what counts is that it is one.
        expected.push(if expect.starts_with("error:") {
            "error"
        } else {
            expect
        });
    }
    assert!(
        wrong.is_empty(),
        "{} of {} screens of {cli} read wrong:\n{}",
        wrong.len(),
        screens.len(),
        wrong.join("\n")
    );
    expected.sort();
    expected.dedup();
    assert_eq!(
        expected, shown,
        "the recordings of {cli} show every reading"
    );
}

#[test]
fn muse_state_screens_read_as_recorded() {
    reads_as_recorded(
        "muse",
        &["blocked:auth", "blocked:permission", "idle", "working"],
    );
}

/// MSG-48: Muse Code 1.4.25 prints what `/usage` shows as a card in the conversation, over a live
/// input box. With the card's bottom border right over the frame, it waits for the person and reads
/// as idle; an answer or a working line after the card reads as it does anywhere else.
#[test]
fn msg_48_muse_s_usage_card_reads_idle() {
    let rule = find("muse").unwrap().unwrap();
    let screens = recorded::screens("state", "muse");
    for (name, state) in [
        ("win32/usage-card", ScreenState::Idle),
        ("darwin/usage-card-over-a-draft", ScreenState::Idle),
        ("darwin/answer-after-a-usage-card", ScreenState::Idle),
        ("darwin/working-after-a-usage-card", ScreenState::Working),
    ] {
        let label = format!("muse-1.4.25-{name}");
        let screen = screens
            .iter()
            .find(|screen| screen["label"] == label.as_str())
            .unwrap();
        let read = read_state(rule, &recorded::view_of(screen));
        assert_eq!(read, Some(state), "{label}");
    }
}

/// The reading after each output record of the daemon screen log `name` from `tests/state`,
/// recorded at `cols` by `rows`, with the screen's top row.
fn replay_states(cli: &str, name: &str, (cols, rows): (u16, u16)) -> Vec<(String, String)> {
    let rule = find(cli).unwrap().unwrap();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/state")
        .join(name);
    let data = std::fs::read(path).unwrap();
    let mut rest = data
        .strip_prefix(b"facade screen log\n".as_slice())
        .unwrap();
    let mut screen = facade_screen::Screen::new(cols, rows, 0);
    let mut readings = Vec::new();
    while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
        let length = std::str::from_utf8(&rest[..end]).unwrap();
        let length = length.strip_prefix("output ").unwrap().parse().unwrap();
        let (bytes, after) = rest[end + 1..].split_at(length);
        screen.feed(bytes);
        rest = &after[1..];
        let view = screen.view();
        let top = view.rows[0].iter().map(|cell| cell.text()).collect();
        readings.push((written(read_state(rule, &view)), top));
    }
    readings
}

/// MSG-48: Muse Code 1.4.25 on Windows, 131 columns wide, reasoned about a question. It hung a line
/// that summed up its thought, indented, under its working line, and the screen read as nothing, so
/// the agent showed no work while it worked.
#[test]
fn muse_s_working_line_counts_over_the_summary_of_its_thought() {
    let readings = replay_states("muse", "muse-1.4.25-win32-thinking-summary.log", (131, 40));
    let first_work = readings
        .iter()
        .position(|(read, _)| read == "working")
        .unwrap();
    let idle = 1 + readings
        .iter()
        .rposition(|(read, _)| read != "idle")
        .unwrap();
    let wrong: Vec<_> = (first_work..idle)
        .filter(|&at| readings[at].0 != "working")
        .collect();
    assert!(
        idle < readings.len(),
        "the finished turn does not read idle"
    );
    assert!(
        wrong.is_empty(),
        "records not working after the first: {wrong:?}"
    );
}

/// MSG-48: Muse Code 1.4.25 on Windows at 120 by 30, recorded in a stress run, counted from 1 to
/// 300 as asked. Its answer outgrew the screen, so only indented lines stood over the frame and the
/// answer's `◆ ` marker had scrolled away. The working line stood over the frame until the turn
/// ended, and the frame without it read as nothing, so the agent stayed Unknown.
#[test]
fn muse_s_answer_taller_than_the_screen_reads_idle_once_its_working_line_goes() {
    let readings = replay_states("muse", "muse-1.4.25-win32-long-answer.log", (120, 30));
    let scrolled = |top: &str| top.trim().parse::<u32>().is_ok();
    let first_work = readings.iter().position(|(read, _)| read == "working");
    let idle = readings
        .iter()
        .rposition(|(read, _)| read != "idle")
        .unwrap()
        + 1;
    assert!(first_work.is_some_and(|work| work < idle));
    assert!(
        readings[first_work.unwrap()..idle]
            .iter()
            .all(|(read, _)| read == "working" || read == "none"),
        "nothing in the turn reads idle"
    );
    assert!(
        readings[..idle]
            .iter()
            .any(|(read, top)| read == "working" && scrolled(top)),
        "the working line over the same tall answer reads working"
    );
    assert!(idle < readings.len() && readings[idle..].iter().all(|(_, top)| scrolled(top)));
}

/// Muse Code 1.4.25 on Windows, recorded at 120 by 30 and at 40 by 40 while it worked: right under
/// its working line it hangs a detail row that starts with `└`, for a hook that runs, a running
/// command's hint, or the start of the command's output with indented rows under it. Each reads as
/// working. Made from those rows, not recorded: the working line right over a `└` row reads as
/// working, and with a blank row between them as nothing; a command's result row reads as nothing,
/// with or without its output under it and with a working line left above it; and an answer that
/// quotes a working line over a `└` row reads as idle.
#[test]
fn muse_s_working_line_reads_over_the_detail_row_under_it() {
    let rule = find("muse").unwrap().unwrap();
    let screens = recorded::screens("state", "muse");
    for name in [
        "working-line-over-a-session-start-hook",
        "working-line-over-a-prompt-hook",
        "running-command-over-a-tool-hook",
        "running-command-over-its-background-hint",
        "running-command-over-its-output",
        "working-line-over-a-stop-hook",
        "working-line-over-a-stop-hook-40-cols",
        "running-command-over-its-background-hint-40-cols",
    ] {
        let label = format!("muse-1.4.25-win32/{name}");
        let screen = screens
            .iter()
            .find(|screen| screen["label"] == label.as_str())
            .unwrap();
        let read = read_state(rule, &recorded::view_of(screen));
        assert_eq!(read, Some(ScreenState::Working), "{label}");
    }
    let border = "─".repeat(120);
    let read = |transcript: &str| {
        let mut screen = facade_screen::Screen::new(120, 30, 0);
        screen.feed(
            format!(
                "\r\n  Muse Code 1.4.25\r\n\r\n{transcript}\r\n\r\n{border}\r\n❯ \r\n{border}\r\n  \
                 muse-ember-1.0 · none · C:\\scratch\\work · Launch overrides"
            )
            .as_bytes(),
        );
        read_state(rule, &screen.view())
    };
    let working = "◇ Working (6s · esc to interrupt)";
    let hook = "└ Hooks running · Stop · 0s";
    assert_eq!(
        read(&format!("{working}\r\n{hook}")),
        Some(ScreenState::Working)
    );
    assert_eq!(read(&format!("{working}\r\n\r\n{hook}")), None);
    let thinking = "◇ Thinking (6s · esc to interrupt)";
    let ran = "◆ Ran command · Print each addition step · ✓ · 1.1s · ctrl+o";
    let output = "└ … +40 lines\r\n  step 41 : 1517\r\n  step 42 : 1554";
    assert_eq!(read(&format!("{thinking}\r\n{ran}")), None);
    assert_eq!(read(&format!("{thinking}\r\n{ran}\r\n{output}")), None);
    assert_eq!(
        read(
            "\x1b[1m◆\x1b[22m It printed:\r\n  ◇ Working (6s · esc to interrupt)\r\n  └ Hooks running · Stop · 0s"
        ),
        Some(ScreenState::Idle)
    );
}

/// Muse Code 1.4.25 on Windows, recorded at 40 by 40 while a command ran for 10 seconds: once its
/// time took a second digit, the running command's line was wider than the screen even with its
/// words shortened, and Muse squeezed out the mark at its start, with and without the hint under
/// it. Both read as working. Made from that line, not recorded, none of these reads as working: a
/// finished turn's answer that quotes it on its first line, on a line of its own short of the
/// screen's right edge, or indented as Muse indents an answer's text; the person's own message
/// ending the same way and filling its row, while Muse waits for them, right over the frame or over
/// a `└` row; and a command's result row.
#[test]
fn muse_s_running_command_reads_as_working_with_its_mark_squeezed_out() {
    let rule = find("muse").unwrap().unwrap();
    let screens = recorded::screens("state", "muse");
    for name in [
        "running-command-without-its-mark-over-its-hint-40-cols",
        "running-command-without-its-mark-40-cols",
    ] {
        let label = format!("muse-1.4.25-win32/{name}");
        let screen = screens
            .iter()
            .find(|screen| screen["label"] == label.as_str())
            .unwrap();
        let read = read_state(rule, &recorded::view_of(screen));
        assert_eq!(read, Some(ScreenState::Working), "{label}");
    }
    let read = |cols: usize, transcript: &str| {
        let border = "─".repeat(cols);
        let mut screen = facade_screen::Screen::new(cols as u16, 24, 0);
        screen.feed(
            format!(
                "\r\n  Muse Code 1.4.25\r\n\r\n{transcript}\r\n\r\n{border}\r\n❯ \r\n{border}\r\n  \
                 muse-ember-… · none · Launch overrides"
            )
            .as_bytes(),
        );
        read_state(rule, &screen.view())
    };
    let line = "Run … — running (10s · esc to interrupt)";
    assert_eq!(read(40, line), Some(ScreenState::Working));
    let answer = "\x1b[1m◆\x1b[22m It showed:";
    assert_eq!(
        read(120, &format!("{answer} {line}")),
        Some(ScreenState::Idle)
    );
    assert_eq!(read(120, &format!("{answer}\r\n{line}")), None);
    assert_eq!(
        read(120, &format!("{answer}\r\n  {line}")),
        Some(ScreenState::Idle)
    );
    let message = "❯ Run — running (10s · esc to interrupt)";
    assert_eq!(read(40, message), Some(ScreenState::Idle));
    assert_eq!(
        read(40, &format!("{message}\r\n└ Hooks running · Stop · 0s")),
        None
    );
    assert_eq!(read(40, "◆ Ran command · Run sleep com… · ✓ · 11s"), None);
}

/// Grok Build 2.0.6: its spinner row ending `[stop]` over the box while it works, its approval cards
/// in place of the box. Its trust question and the session it starts show no state; the input
/// reading tells them.
#[test]
fn grok_state_screens_read_as_recorded() {
    reads_as_recorded(
        "grok",
        &[
            "blocked:auth",
            "blocked:permission",
            "idle",
            "none",
            "working",
        ],
    );
}

/// Grok Build 1.0.104 draws its `Help improve Grok` notice, and the messages it has queued,
/// between its spinner row and its box. 40 columns wide they put the spinner row 10 and 13 rows
/// over the box's prompt row, past the eight rows the composer reader looks through by default,
/// so above a recognized box Grok's spinner row counts at any distance. A row in the conversation,
/// which starts five columns in or more, is no spinner row even when it ends in `[stop]`. Where no
/// box shows, as under a question form, the eight rows over the screen's last row still bound the
/// search, and the question is what reads.
#[test]
fn grok_reads_its_spinner_row_at_any_distance_above_its_box() {
    let rule = find("grok").unwrap().unwrap();
    let screen = |folder: &str, label: &str| {
        recorded::screens(folder, "grok")
            .into_iter()
            .find(|screen| screen["label"] == label)
            .unwrap_or_else(|| panic!("no screen {label}"))
    };
    let state = |screen: &serde_json::Value| written(read_state(rule, &recorded::view_of(screen)));
    for label in [
        "grok-1.0.104-windows-40/working",
        "grok-1.0.104-windows-40/working-queued",
    ] {
        assert_eq!(state(&screen("state", label)), "working", "{label}");
    }

    // The turn is over, and the conversation quotes the spinner row seven and five columns in.
    let done = screen("state", "grok-1.0.104-windows-120/done");
    let mut quoted = done.clone();
    quoted["rows"][27] =
        serde_json::json!({ "cells": "       \\ Waiting for…   0.0s ↓1.81k [stop]" });
    quoted["rows"][12] = serde_json::json!({ "cells": "     / Thinking…      2.1s ↓2.25k [stop]" });
    assert_eq!(state(&done), "idle");
    assert_eq!(state(&quoted), "idle");

    // Grok Build draws a row three columns in that ends in `[stop]` only while it works, and it
    // redraws its whole screen, so no such row stays once a turn is over; none does in the runs
    // recorded. The reader takes one even at the top of the screen for the spinner row.
    let mut far = done.clone();
    far["rows"][2] = serde_json::json!({ "cells": "   / Thinking…      2.1s ↓2.25k [stop]" });
    assert_eq!(state(&far), "working");

    for label in [
        "grok-1.0.104-windows-120/ask-question",
        "grok-1.0.104-windows-40/ask-question",
    ] {
        assert_eq!(state(&screen("input", label)), "none", "{label}");
    }
}

/// A CLI may move its cursor by tabs. One over a blank cell leaves it blank, and the screen reads as
/// it did.
#[test]
fn a_tab_over_blank_cells_changes_no_state() {
    let rule = find("muse").unwrap().unwrap();
    let border = "─".repeat(60);
    let state = |moved: &str| {
        let mut screen = facade_screen::Screen::new(60, 10, 0);
        screen.feed(
            format!(
                "\r\n  Muse Code 1.4.25\r\n\r\n{border}\r\n❯ \r\n{border}\r\n  \
                 muse-example-1.0 · /work/probe · Launch overrides\
                 \x1b[2;1H{moved}\x1b[7;1H{moved}\x1b[5;3H"
            )
            .as_bytes(),
        );
        read_state(rule, &screen.view())
    };
    assert_eq!(state(""), Some(ScreenState::Idle));
    assert_eq!(state("\t"), Some(ScreenState::Idle));
}

#[test]
fn codex_state_screens_read_as_recorded() {
    reads_as_recorded("codex", &["idle", "none"]);
}

#[test]
fn opencode_state_screens_read_as_recorded() {
    reads_as_recorded("opencode", &["error", "none"]);
}

#[test]
fn clis_with_screen_based_state_read_their_screens() {
    let reading: Vec<&str> = rules()
        .unwrap()
        .iter()
        .filter(|rule| match &rule.status {
            Some(
                StateRule::BackgroundCorrection(_)
                | StateRule::FrameTranscript(_)
                | StateRule::TurnError(_)
                | StateRule::Composer(_),
            ) => true,
            Some(StateRule::BackgroundReport(_)) | None => false,
        })
        .map(|rule| rule.cli.as_str())
        .collect();
    let expected = catalog::names(|rule| {
        rule["status"]["mechanism"]
            .as_str()
            .is_some_and(|kind| kind != "background_report")
    });
    assert_eq!(reading, expected);
    for cli in [
        "codex", "muse", "opencode", "devin", "grok", "kiro-cli", "qoder",
    ] {
        assert!(reading.contains(&cli), "{cli} must still read its screen");
    }
}
