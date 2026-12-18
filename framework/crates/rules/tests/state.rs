//! The state readers against screens recorded from each CLI whose rule reads its screen, kept in
//! `tests/state/<cli>.json`. Each screen's label names the CLI's version, the system it ran on and
//! the screen; it expects `working`, `idle`, `blocked:<kind>`, `error:<the CLI's words>`, or `none`
//! where the screen is no evidence.

#[path = "../../../tests/support/catalog.rs"]
mod catalog;
mod recorded;

use facade_rules::{ScreenState, StateRule, find, read_state, read_wait, rules, still_starting};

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

/// The input screen `label` from `tests/input/<file>.json`.
fn labeled(file: &str, label: &str) -> serde_json::Value {
    recorded::screens("input", file)
        .into_iter()
        .find(|screen| screen["label"] == label)
        .unwrap_or_else(|| panic!("no screen {label}"))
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

/// MSG-48. A few minutes after its answer, Muse Code 1.4.28 adds a recap over its frame, whose
/// mark is not bold as an answer's is. A line of the same look with other words is no evidence.
#[test]
fn msg_48_muse_is_idle_under_its_recap() {
    let rule = find("muse").unwrap().unwrap();
    let read = |last: &str| {
        let mut screen = facade_screen::Screen::new(80, 20, 0);
        let output = format!(
            "❯ Reply with one word.\r\n\r\n\x1b[1m◆ \x1b[mReceived\r\n\r\n{last}\r\n\r\n── Voice \
             input (Alt+V to start) ────────\r\n❯ \r\n{}\r\n  model · effort · folder",
            "─".repeat(40)
        );
        screen.feed(output.as_bytes());
        read_state(rule, &screen.view())
    };
    let recap = "◆ Recap: The goal is to acknowledge the message. The next action is to wait\r\n         \
                 for further instructions.";
    assert_eq!(read(recap), Some(ScreenState::Idle));
    assert_eq!(
        read(&format!(
            "{recap}\r\n\r\n◈ Thinking (3s · esc to interrupt)"
        )),
        Some(ScreenState::Working)
    );
    assert_eq!(read("◆ Something else"), None);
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

/// Grok Build 2.0.6: its spinner row ending `[stop]` over the box while it works, its trust question
/// and approval cards in place of the box. A start screen and a question form show no state.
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
/// over the box's prompt row. A row in the conversation, which starts five columns in or more, is
/// no spinner row even when it ends in `[stop]`. Where no box shows, as under a question form, no
/// spinner row counts, and the question is what reads.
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

    // Grok Build draws a row two or three columns in that ends in `[stop]` only while it works, and it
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

/// MSG-48. Kiro's trust question shows at any height, and its input is the line that its hidden
/// cursor is in. Neither the choices of a question nor the spinner of a launch is one. Kiro draws a
/// mark before its Thinking line, and says in its empty input that it works.
#[test]
fn msg_48_kiro_s_recorded_screens_show_their_state() {
    let rule = find("kiro-cli").unwrap().unwrap();
    let state = |screen: &serde_json::Value| written(read_state(rule, &recorded::view_of(screen)));
    let platforms = "kiro-cli-platforms";
    for (file, label, expect) in [
        (
            platforms,
            "kiro-cli-3.8.2-macos-nocolor-120/question",
            "blocked:permission",
        ),
        (
            platforms,
            "kiro-cli-3.8.1-linux-nocolor-120/question-login",
            "blocked:auth",
        ),
        (platforms, "kiro-cli-3.8.2-macos-nocolor-80/started", "idle"),
        (
            platforms,
            "kiro-cli-3.8.2-macos-nocolor-120/draft-multiline",
            "idle",
        ),
        (platforms, "kiro-cli-3.8.2-macos-nocolor-120/menu", "none"),
        ("kiro-cli", "kiro-3.6.2/work-hint", "working"),
        ("kiro-cli", "kiro-3.6.2/ready-after-work", "idle"),
        (
            platforms,
            "kiro-cli-3.8.2-macos-nocolor-120/working",
            "working",
        ),
        (
            platforms,
            "kiro-cli-3.8.2-macos-colors-120/working",
            "working",
        ),
        (
            platforms,
            "kiro-cli-3.8.2-macos-nocolor-120/empty-after-answer",
            "idle",
        ),
    ] {
        assert_eq!(state(&labeled(file, label)), expect, "{label}");
    }
    // While it writes its answer, only the hint of its empty input says that it works.
    let mut answering = labeled("kiro-cli", "kiro-3.6.2/work-hint");
    for row in answering["rows"].as_array_mut().unwrap() {
        if row["cells"].to_string().contains("Thinking...") {
            *row = serde_json::json!({ "cells": "• 2" });
        }
    }
    assert_eq!(state(&answering), "working");
    let mut screen = facade_screen::Screen::new(120, 30, 0);
    screen.feed("⠋ Launching...".as_bytes());
    assert_eq!(read_state(rule, &screen.view()), None);
}

/// MSG-48. Qoder's trust question shows at any height, and its input is the line that its hidden
/// cursor is in. A screen drawn only down to its status row has none yet.
#[test]
fn msg_48_qoder_s_recorded_screens_show_their_state() {
    let rule = find("qoder").unwrap().unwrap();
    for (label, expect) in [
        (
            "qoder-1.1.106-windows-nocolor-80/trust-question",
            "blocked:permission",
        ),
        ("qoder-1.1.106-macos-nocolor-120/starting", "none"),
        ("qoder-1.1.106-macos-nocolor-120/started", "idle"),
        ("qoder-1.1.106-macos-nocolor-120/draft-multiline", "idle"),
        ("qoder-1.1.106-macos-nocolor-120/menu", "none"),
        ("qoder-1.1.106-macos-nocolor-120/working", "working"),
    ] {
        let view = recorded::view_of(&labeled("qoder-platforms", label));
        assert_eq!(written(read_state(rule, &view)), expect, "{label}");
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

/// MSG-48. The terminal's short layout has a narrower margin. Both captures start at launch.
#[test]
fn msg_48_grok_is_idle_at_both_terminal_heights() {
    let rule = find("grok").unwrap().unwrap();
    for (cols, rows) in [(129, 16), (120, 30)] {
        let file = format!("tests/dialogs/grok-2.0.21-ready-{cols}x{rows}.json");
        let data: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        let mut screen = facade_screen::Screen::new(cols, rows, 0);
        let output = data["output"].as_str().unwrap().as_bytes();
        let mut start = 0;
        let mut check = |end, expected| {
            screen.feed(&output[start..end]);
            start = end;
            assert!(screen.output_frame_complete(), "{file} at byte {end}");
            assert_eq!(
                read_state(rule, &screen.view()),
                expected,
                "{file} at byte {end}"
            );
        };
        if rows == 16 {
            // Ends of recorded writes 7, 9, 31 and 32.
            check(3944, None); // Welcome with the resume shortcut
            check(5847, None); // Starting the session
            check(14049, None); // Last spinner
            check(14141, Some(ScreenState::Idle));
        }
        check(output.len(), Some(ScreenState::Idle));
    }
}

/// MSG-59. A visible cursor on the lower part of a wrapped control parts the two, for the state
/// around the input as for the wait.
#[test]
fn msg_59_a_control_parted_by_the_cursor_leaves_the_input_idle() {
    let rule = find("kiro-cli").unwrap().unwrap();
    for (cursor, state) in [("", Some(ScreenState::Idle)), ("\x1b[?25l", None)] {
        let mut screen = facade_screen::Screen::new(80, 12, 0);
        screen.feed(format!("> One\r\n  esc to cancel · ↵\r\n  to select{cursor}").as_bytes());
        let view = screen.view();
        assert_eq!(read_state(rule, &view), state, "{cursor:?}");
        assert_eq!(read_wait(Some(rule), &view).is_none(), state.is_some());
    }
}

/// MSG-48. Devin 3000.15.14 also uses its input prompt in the transcript.
#[test]
fn msg_48_devin_history_alone_does_not_mean_idle() {
    let rule = find("devin").unwrap().unwrap();
    let mut screen = facade_screen::Screen::new(120, 30, 0);
    screen.feed("❭ 📨 Message m10 from command line\r\n  hello\r\n".as_bytes());
    assert_eq!(read_state(rule, &screen.view()), None);
}

/// MSG-48. Devin 3000.15.14 and 3000.18.13 add a count to the line that shows while they work.
#[test]
fn msg_48_devin_works_with_or_without_a_count_after_its_hint() {
    let rule = find("devin").unwrap().unwrap();
    let border = "─".repeat(120);
    for (end, state) in [
        ("", "working"),
        (" · (2c)", "working"),
        (" · (3769c)", "working"),
        (" · as the manual says", "idle"),
    ] {
        let mut screen = facade_screen::Screen::new(120, 30, 0);
        let line = format!("⡆⠀ Thinking · 0s (esc twice to interrupt){end}");
        let input = format!("{border}\r\n❭ Guide Devin while it works\r\n{border}");
        screen.feed(format!("{line}\r\n{input}").as_bytes());
        assert_eq!(written(read_state(rule, &screen.view())), state, "{line}");
    }
}

/// Whether Pi still starts on a screen `cols` wide that shows `notices`, each as Pi draws it but
/// for `\x1b[22m`, which ends the dim text, over its message input.
fn pi_starts(cols: u16, notices: &[&str]) -> bool {
    let mut screen = facade_screen::Screen::new(cols, 24, 0);
    for notice in notices {
        screen.feed(format!(" \x1b[2m{notice}\x1b[0m\r\n").as_bytes());
    }
    let rule = "─".repeat(cols.into());
    screen.feed(format!("\x1b[20;1H\x1b[2m{rule}\r\n\x1b[0m\r\n\x1b[2m{rule}").as_bytes());
    still_starting(find("pi").unwrap().unwrap(), &screen.view())
}

/// MSG-28. Recorded from Pi 1.5.1, which reports Idle while it downloads fd and puts the line
/// back into its input on an Enter.
#[test]
fn msg_28_pi_still_starts_while_it_downloads_its_tools() {
    for (label, expected) in [
        ("pi-1.5.1/provisioning", true),
        ("pi-1.5.1/provisioning-draft", true),
        ("pi-1.5.1/provisioned-draft", false),
    ] {
        let view = recorded::view_of(&labeled("pi", label));
        let pi = find("pi").unwrap().unwrap();
        assert_eq!(still_starting(pi, &view), expected, "{label}");
    }
}

/// MSG-28. The last notice for each tool counts, also where a narrow terminal wraps it.
#[test]
fn msg_28_each_tool_counts_until_its_last_notice_ends_it() {
    let mut notices = vec![
        "fd not found. Downloading...",
        "ripgrep not found. Down",
        "loading...",
        "fd installed to",
        "/private/tmp/tools/bin/fd",
    ];
    assert!(pi_starts(80, &notices), "ripgrep is still on its way");
    notices.push("\x1b[22mWarning: Failed to down");
    notices.push("\x1b[22mload ripgrep: unavailable");
    assert!(!pi_starts(80, &notices), "a download that failed has ended");
    notices.push("fd not found. Downloading...");
    assert!(pi_starts(80, &notices), "fd again");

    let (missing, installed) = (notices[0], "fd installed to /private/tmp/tools/bin/fd");
    assert!(pi_starts(12, &[missing]), "wrapped by the terminal");
    assert!(!pi_starts(12, &[missing, installed]));
    for split in 1..installed.len() {
        let (first, rest) = installed.split_at(split);
        let notices = [missing, first.trim_end(), rest.trim_start()];
        assert!(!pi_starts(60, &notices), "{notices:?}");
    }
}

/// MSG-28. An answer or a message that quotes the notice does not hold later messages.
#[test]
fn msg_28_the_notice_quoted_in_the_conversation_starts_nothing() {
    for quoted in [
        "\x1b[22mfd not found. Downloading...",
        "It said: fd not found. Downloading...",
        " fd not found. Downloading...",
        "fd not found. Install it first.",
    ] {
        assert!(!pi_starts(80, &[quoted]), "{quoted}");
    }
}
