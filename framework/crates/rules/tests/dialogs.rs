//! MSG-30, MSG-59. Replay each CLI's terminal output from startup through its last complete frame.

mod recorded;

use std::{fs, path::Path};

use facade_base::model::agent::WaitKind;
use facade_rules::{Rule, dialog_row, find, read_wait, rules};
use facade_screen::{Screen, ScreenView};
use serde::Deserialize;

fn rule(cli: &str) -> &'static Rule {
    find(cli).unwrap().unwrap()
}

/// The lowest of `lines` that shows one of the dialog controls or notices of `rule`.
fn anchor(rule: &Rule, lines: &[String]) -> Option<usize> {
    dialog_row(rule, lines.iter().map(String::as_str))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recording {
    cli: String,
    cols: u16,
    rows: u16,
    output: String,
    hold: bool,
    /// Whether it shows one of the rule's `dialogs`, where that is not `hold`: a wait of the rule or
    /// its state patterns may describe what the CLI asks.
    dialogs: Option<bool>,
}

#[test]
fn msg_59_replay_dialogs_and_ordinary_screens() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/dialogs");
    let mut checked = [false; 2];
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let file = path.display();
        assert!(path.extension().is_some_and(|ext| ext == "json"), "{file}");
        let bytes = fs::read(&path).unwrap_or_else(|err| panic!("{file}: {err}"));
        let rec: Recording =
            serde_json::from_slice(&bytes).unwrap_or_else(|err| panic!("{file}: {err}"));
        let rule = find(&rec.cli)
            .unwrap()
            .unwrap_or_else(|| panic!("{file}: unknown CLI {}", rec.cli));
        assert!(
            rec.cols > 0 && rec.rows > 0 && !rec.output.is_empty(),
            "{file}"
        );
        let mut screen = Screen::new(rec.cols, rec.rows, 0);
        screen.feed(rec.output.as_bytes());
        assert!(
            screen.output_frame_complete(),
            "{file}: incomplete final frame"
        );
        let lines: Vec<String> = screen
            .view()
            .rows
            .iter()
            .map(|row| row.iter().map(|cell| cell.text()).collect())
            .collect();
        assert_eq!(
            anchor(rule, &lines).is_some(),
            rec.dialogs.unwrap_or(rec.hold),
            "{file}: final frame, the rule's dialogs"
        );
        assert_eq!(
            read_wait(Some(rule), &screen.view()).is_some(),
            rec.hold,
            "{file}"
        );
        checked[usize::from(rec.hold)] = true;
    }
    assert_eq!(
        checked, [true; 2],
        "include a dialog and an ordinary screen"
    );
}

#[test]
fn msg_30_instructions_in_the_conversation_do_not_hold_delivery() {
    let claude = rule("claude");
    let controls = "Enter to confirm · Esc to cancel";
    let rows = [controls, "1", "2", "3", "4", "5", "6"].map(String::from);
    assert_eq!(anchor(claude, &rows[..6]), Some(0));
    assert_eq!(anchor(claude, &rows), None);
    for text in [
        "Explain ↑↓ select · ↵ confirm",
        "//  Enter to confirm or Esc to cancel a pending action",
        "↑↓ select any item then ↵ confirm",
        "Enter to confirm · some text · Esc to cancel",
        "Ready · Enter to confirm · Esc to cancel",
        "Yes, proceed y",
        "to select · esc to cancel",
        "Open editor ctrl+x e",
        "Find:",
        "Shell",
        "┃ Shell",
        "↑↓ select · ↵ confirm · esc closes the window",
    ] {
        for rule in rules().unwrap() {
            let cli = &rule.cli;
            // OpenCode shows its shell mode so at 43 columns or fewer.
            let mode = cli == "opencode" && text == "┃ Shell";
            assert_eq!(
                anchor(rule, &[text.into()]).is_some(),
                mode,
                "{cli}: {text}"
            );
        }
    }
}

#[test]
fn msg_59_hints_count_only_in_the_six_bottom_rows() {
    for distance in [5, 6, 7] {
        let mut rows = vec!["history".to_owned(); distance];
        for (cli, current) in [
            ("kiro-cli", "esc to cancel · ↵ to select"),
            ("claude", "Enter to confirm · Esc to cancel"),
            ("opencode", "Open editor  ctrl+x e"),
            ("opencode", "View all integrations ctrl+a"),
            ("opencode", "┃   View all integrations ctrl+a"),
            ("kiro-cli", "You are not logged in. Login now?"),
        ] {
            rows[0] = current.into();
            let found = anchor(rule(cli), &rows);
            assert_eq!(found, (distance <= 6).then_some(0), "{current}");
        }
    }
}

fn sample(file: &str, label: &str) -> ScreenView {
    let screen = recorded::screens("input", file)
        .into_iter()
        .find(|screen| screen["label"] == label)
        .expect(label);
    recorded::view_of(&screen)
}

// These older captures have cells but no startup byte stream. Check the CLI's dialogs
// directly so its existing menu reader cannot mask a missing pattern.
#[test]
fn msg_59_dialogs_in_recorded_screens() {
    let controls = |file: &str, label: &str| {
        let rows: Vec<String> = sample(file, label)
            .rows
            .iter()
            .map(|row| row.iter().map(|cell| cell.text()).collect())
            .collect();
        let cli = file
            .trim_end_matches("-platforms")
            .trim_end_matches("-model-filter");
        anchor(rule(cli), &rows)
    };
    for (file, label) in [
        ("claude", "claude-2.1.312/permission"),
        ("claude", "claude-2.1.358-macos-125x30/shell"),
        ("claude", "claude-2.1.358-macos-125x30/shell-draft"),
        ("claude", "claude-2.1.358-macos-125x16/shell"),
        ("claude", "claude-2.1.358-macos-125x16/shell-draft"),
        ("agy", "agy-1.4.12/permission"),
        (
            "kiro-cli-platforms",
            "kiro-cli-3.8.2-macos-text-40/question",
        ),
        ("opencode", "opencode-2.1.4/shell-empty"),
        ("opencode", "opencode-2.1.4/permission"),
        ("opencode", "opencode-2.1.4/commands"),
        ("opencode", "opencode-2.5.1-macos-193/shell-sidebar"),
        ("opencode", "opencode-2.5.1-macos-193/shell-sidebar-draft"),
        ("opencode-platforms", "opencode-2.1.4-linux-colors-80/menu"),
        ("omp-model-filter", "omp-model-menu/open"),
        ("omp-model-filter", "omp-model-menu/models-pane"),
        ("pi", "pi-1.4.0-30rows/question-empty"),
        ("copilot-model-filter", "copilot-model-menu/scanning"),
        ("copilot-model-filter", "copilot-model-menu/filtered"),
        ("copilot", "copilot-1.0.121-macos-40/shell"),
        ("copilot", "copilot-1.0.121-macos-48/shell"),
        ("copilot", "copilot-1.0.121-macos-120/shell"),
        ("copilot", "copilot-1.0.125-macos-125/shell"),
        ("copilot", "copilot-1.0.125-macos-125/shell-draft"),
        ("copilot", "copilot-1.0.125-macos-48/shell"),
        ("copilot", "copilot-1.0.125-macos-48/shell-draft"),
        ("copilot", "copilot-1.0.125-macos-40/shell"),
        ("copilot", "copilot-1.0.125-macos-40/shell-draft"),
        ("copilot", "copilot-1.0.125-macos-125/autopilot-confirm"),
        ("codex", "codex-0.166.0/history-search"),
        ("codex", "codex-0.166.0/transcript-search"),
        ("codex", "codex-0.177.4-win32/trust"),
        ("pi", "pi-1.4.0-30rows/one-line-question"),
        ("pi", "pi-1.4.0-30rows/one-line-question-answered"),
        ("pi", "pi-1.4.0-30rows/resume-picker"),
        ("pi", "pi-1.4.0-12rows/resume-picker"),
        ("pi", "pi-1.4.0-12rows/thinking-picker"),
        ("pi", "pi-1.4.0-8rows/thinking-picker"),
    ] {
        assert!(controls(file, label).is_some(), "{label}");
    }
    for cols in [40, 48, 120] {
        let label = format!("copilot-1.0.121-macos-{cols}/after-shell");
        assert_eq!(controls("copilot", &label), None, "{label}");
    }
    for label in [
        "copilot-1.0.125-macos-125/autopilot-limited-working",
        "copilot-1.0.125-macos-125/autopilot-limited",
    ] {
        assert_eq!(controls("copilot", label), None, "{label}");
    }
}

/// MSG-59, MSG-29. Copilot runs what its shell mode takes as a command, so the mode holds delivery
/// wherever its footer names it. These footers are recorded ones with the mode, the permission or
/// the notice before them changed.
#[test]
fn msg_59_copilot_s_shell_mode_is_known_by_any_footer_that_names_it() {
    let shows = |footer: &str| {
        let rows = ["────", "! ", "────", footer].map(String::from);
        anchor(rule("copilot"), &rows).is_some()
    };
    let update = " Update: v1.0.125 · next launch or /restart · ← open sidebar";
    for footer in [
        &format!("{update} · Shell · Allow All · / commands")[..],
        " Shell               Copilot Fusion → …",
        " Shell · Allow All Copilot Fusion → mai-…",
        " Shell · Manual Approval Copilot Fusion",
        " Interactive · Allow All · Shell",
        " ● Working ctrl+c interrupt · Shell",
        " Interactive · Allow All · esc exit shell mode",
    ] {
        assert!(shows(footer), "{footer}");
    }
    for footer in [
        &format!("{update} · Interactive · Allow All · / commands")[..],
        " Interactive         Copilot Fusion → …",
        " Plan · Allow All Copilot Fusion → mai-…",
        " Interactive · Manual Approval Copilot…",
        " ● Working ctrl+c interrupt",
    ] {
        assert!(!shows(footer), "{footer}");
    }
}

/// MSG-59, MSG-29. OpenCode's sidebar shows its words on the rows of the message input, also beside
/// the words that tell its shell mode or its permission question.
#[test]
fn msg_59_opencode_s_box_is_read_beside_its_sidebar() {
    let edge = format!("  ╹{}", "▀".repeat(88));
    let shows = |row: &str, beside: &str| {
        let row = format!("  ┃  {row:<88}{beside}");
        let rows = ["  ┃", "  ┃", "  ┃", &row, &edge, "  ~"].map(String::from);
        anchor(rule("opencode"), &rows).is_some()
    };
    let asks =
        "Allow once   Always allow   Reject             ctrl+f fullscreen  ⇆ select  enter confirm";
    for beside in ["", "~/Code/project", "src/index.ts            +12 -3"] {
        assert!(shows("Shell", beside), "{beside}");
        assert!(shows(asks, &format!("  {beside}")), "{beside}");
        assert!(
            !shows("Build auto · Big Pickle OpenCode", beside),
            "{beside}"
        );
    }
}

// MSG-30. These screens rely on the specific wait kind even without a dialog control.
#[test]
fn msg_30_a_known_wait_blocks_without_a_dialog_hint() {
    for (cli, file, label, kind) in [
        ("grok", "grok", "grok-2.0.6/sign-in", WaitKind::Auth),
        ("grok", "grok", "grok-2.0.6/trust", WaitKind::Permission),
        (
            "grok",
            "grok",
            "grok-2.0.6/mcp-approval",
            WaitKind::Permission,
        ),
        (
            "grok",
            "grok",
            "grok-1.0.104-windows-120/ask-question",
            WaitKind::Question,
        ),
        (
            "copilot",
            "copilot-platforms",
            "copilot-1.0.120-windows-palette/sign-in-notice",
            WaitKind::Auth,
        ),
    ] {
        let rule = find(cli).unwrap().unwrap();
        assert_eq!(
            read_wait(Some(rule), &sample(file, label)),
            Some(kind),
            "{label}"
        );
    }
}

// MSG-30. What the status patterns read as blocked is a wait, on a screen that shows neither the
// rule's own waits nor a shared control. The same words over a composer are conversation.
#[test]
fn msg_30_a_screen_the_status_patterns_read_as_blocked_is_a_wait() {
    let sign_in = " Log in with browser\r\n Set an API key";
    let border = "─".repeat(60);
    let muse = format!("{border}\r\n❯ \r\n{border}\r\n  model · effort · folder");
    for (cli, shown, kind, composer) in [
        (
            "qoder",
            " Waiting for user confirmation...",
            WaitKind::Permission,
            " > ",
        ),
        (
            "qoder",
            " Waiting for authentication...",
            WaitKind::Auth,
            " > ",
        ),
        ("devin", " Log in to Devin", WaitKind::Auth, border.as_str()),
        (
            "kiro-cli",
            " Trust this workspace?",
            WaitKind::Permission,
            "› ",
        ),
        ("muse", sign_in, WaitKind::Auth, muse.as_str()),
        (
            "muse",
            "Do you trust this workspace?",
            WaitKind::Permission,
            muse.as_str(),
        ),
    ] {
        let rule = find(cli).unwrap().unwrap();
        let mut screen = Screen::new(80, 24, 0);
        screen.feed(shown.as_bytes());
        let frame = screen.view();
        assert_eq!(read_wait(None, &frame), None, "{cli}: no shared control");
        assert_eq!(read_wait(Some(rule), &frame), Some(kind), "{cli}: {shown}");
        screen.feed(b"\x1b[?2026h\x1b[2J");
        assert_eq!(
            read_wait(Some(rule), &screen.view()),
            Some(kind),
            "{cli}: the wait still shows while the next frame is drawn"
        );
        screen.feed(format!("\x1b[?2026l\x1b[H{shown}\r\n\r\n{composer}").as_bytes());
        assert_eq!(
            read_wait(Some(rule), &screen.view()),
            None,
            "{cli}: over its composer"
        );
    }
}

#[test]
fn msg_59_wrapped_controls_do_not_join_history_to_a_live_input_hint() {
    let mut screen = Screen::new(40, 6, 0);
    let kiro = Some(rule("kiro-cli"));
    screen.feed("  esc to cancel ·\r\n   ↵ to select\r".as_bytes());
    let view = screen.view();
    assert!(view.cursor_visible);
    assert_eq!(view.cursor.1, 1);
    assert_eq!(read_wait(kiro, &view), None);
    screen.feed(b"\x1b[?25l");
    let view = screen.view();
    assert_eq!(read_wait(kiro, &view), Some(WaitKind::Unknown));
    // A program without a rule has no dialog controls.
    assert_eq!(read_wait(None, &view), None);
    screen.feed(b"\r\n1\r\n2");
    assert_eq!(read_wait(kiro, &screen.view()), Some(WaitKind::Unknown));
    screen.feed(b"\r\n3\r\n4\r\n5");
    assert_eq!(read_wait(kiro, &screen.view()), None);
    assert_eq!(
        anchor(
            rule("kiro-cli"),
            &["esc to cancel ·".into(), "".into(), "↵ to select".into()]
        ),
        None
    );
}

/// MSG-59. At 80 columns, the recorded hint in Copilot's model menu spans three rows. This test
/// uses the same hint wrapped at 60 columns so that no single row matches a control on its own.
#[test]
fn msg_59_copilot_s_model_menu_hint_counts_where_it_wraps() {
    let rows = [
        " ● Scanning Ollama · ↑/↓ to navigate · ←/→ routing profile ·",
        " shift+tab group: recommended · ctrl+x → a add · ctrl+x → m",
        " manage · enter to select · esc to cancel",
    ];
    let copilot = rule("copilot");
    assert_eq!(anchor(copilot, &rows.map(String::from)), Some(0));
    let mut screen = Screen::new(60, 6, 0);
    screen.feed(rows.join("\r\n").as_bytes());
    // The cursor is on the second row, as on an input line of its own.
    screen.feed(b"\x1b[2;1H");
    assert_eq!(read_wait(Some(copilot), &screen.view()), None);
    screen.feed(b"\x1b[?25l");
    assert_eq!(
        read_wait(Some(copilot), &screen.view()),
        Some(WaitKind::Unknown)
    );
}

#[test]
fn msg_59_only_complete_multi_key_list_controls_follow_a_long_result_set() {
    for (cli, row) in [
        (
            "pi",
            "ctrl+s sort · ctrl+n named · ctrl+d delete · ctrl+p path (off) · ctrl+r rename",
        ),
        (
            "omp",
            "│ ⏎ models · ↑/↓ providers · type to search · ⌥←/⌥→ kind · ⎋ close │",
        ),
        (
            "copilot",
            "↑/↓ to navigate · shift+tab group: recommended · ctrl+r rescan providers",
        ),
        ("opencode", "┃ View all integrations ctrl+a  Filter ctrl+f"),
    ] {
        let mut screen = Screen::new(120, 30, 0);
        screen.feed(format!("history\r\n{row}\r\n{}", "result\r\n".repeat(20)).as_bytes());
        let view = screen.view();
        let read = read_wait(Some(rule(cli)), &view);
        assert_eq!(read, Some(WaitKind::Unknown), "{row}");
    }
    for (cli, row) in [
        ("pi", "ctrl+s sort · ctrl+n named"),
        ("pi", "Shift+Tab cycles thinking levels"),
        ("opencode", "┃ View all integrations ctrl+a"),
        ("kiro-cli", "You are not logged in. Login now?"),
        ("kiro-cli", "esc to cancel · ↵ to select"),
    ] {
        let mut lines = vec![row.to_owned()];
        lines.extend((1..20).map(|i| format!("result {i}")));
        assert_eq!(anchor(rule(cli), &lines), None, "{row}");
    }
}

/// MSG-59. Claude Code 2.1.332 without a login ends the row under its input's frame with a notice, or
/// the row over the frame where the footer has no room, as recorded in a trial. A quote of the
/// notice in the conversation or the draft is no wait, and without an input the notice counts on
/// any row.
#[test]
fn msg_59_claude_s_sign_in_notice_counts_beside_its_input_and_a_quote_does_not() {
    let claude = Some(rule("claude"));
    let notice = "Not logged in · run /login";
    let border = "─".repeat(120);
    let mode = "  ⏵⏵ auto mode on (shift+tab to cycle)";
    let right = format!("{notice:>118}");
    let quote = format!("⏺ The CLI says: {notice}");
    let second = format!("  {notice}");
    // The rows over the frame, the draft with its cursor, and the rows under the frame.
    let read = |over: &[&str], draft: &[&str], under: &str| {
        let mut screen = Screen::new(120, 30, 0);
        let draft = draft.join("\r\n");
        let (over, frame) = (over.join("\r\n"), format!("{border}\r\n❯\u{a0}{draft}"));
        screen.feed(format!("{over}\r\n{frame}\x1b7\r\n{border}\r\n{under}\x1b8").as_bytes());
        read_wait(claude, &screen.view())
    };
    let auth = Some(WaitKind::Auth);
    let footer = format!(
        "{mode} · ← for agents{notice:>60}\r\n{:>119}",
        "○ low · /effort"
    );
    assert_eq!(read(&["", ""], &[""], &footer), auth, "under the frame");
    assert_eq!(read(&["", &right], &[""], mode), auth, "over the frame");
    assert_eq!(read(&[&quote, "", &right], &["a", "  b"], mode), auth);
    for over in [&[&quote[..], ""][..], &[notice, "", "✻ Baked for 1s", ""]] {
        assert_eq!(read(over, &[""], mode), None, "{over:?}");
    }
    for draft in [
        &[notice][..],
        &["what is this?", &second],
        &["", &second, "  b"],
    ] {
        assert_eq!(read(&["", ""], draft, mode), None, "{draft:?}");
    }
    let mut screen = Screen::new(120, 30, 0);
    screen.feed(format!("{notice}{}", "\r\nrow".repeat(20)).as_bytes());
    assert_eq!(read_wait(claude, &screen.view()), auth);
}

/// MSG-59. Copilot without a login draws a bold notice over its input, with the folder's rows
/// between them. The same bold words in the conversation or in the draft are no wait.
#[test]
fn msg_59_copilot_s_sign_in_notice_counts_beside_its_input_and_a_quote_does_not() {
    let labeled = |file: &str, label: &str| {
        recorded::screens("input", file)
            .into_iter()
            .find(|screen| screen["label"] == label)
            .unwrap_or_else(|| panic!("no screen {label}"))
    };
    let read =
        |screen: &serde_json::Value| read_wait(Some(rule("copilot")), &recorded::view_of(screen));
    for (file, label) in [
        ("copilot", "copilot-1.0.116/login-above-wrapped-context"),
        (
            "copilot-platforms",
            "copilot-1.0.120-windows-palette/sign-in-notice",
        ),
        (
            "copilot-platforms",
            "copilot-1.0.120-windows-nocolor/sign-in-notice",
        ),
    ] {
        assert_eq!(read(&labeled(file, label)), Some(WaitKind::Auth), "{label}");
    }
    let notice = "Please use /login to sign in to use Copilot";
    let bold = serde_json::json!({ "cells": notice, "bold": [[0, notice.len()]] });
    for label in [
        "copilot-1.0.121-macos-colors/answered",
        "copilot-1.0.121-macos-nocolor/started",
    ] {
        let mut screen = labeled("copilot-platforms", label);
        assert_eq!(read(&screen), None, "{label}");
        screen["rows"][18] = bold.clone();
        assert_eq!(read(&screen), None, "in the conversation: {label}");
        screen["rows"][24] = bold.clone();
        assert_eq!(
            read(&screen),
            Some(WaitKind::Auth),
            "beside the input: {label}"
        );
    }
}

/// What `cli` waits for on a screen `cols` wide that shows `rows` and no cursor.
fn wait_on(cli: &str, cols: u16, rows: &[&str]) -> Option<WaitKind> {
    let mut screen = Screen::new(cols, 30, 0);
    screen.feed(format!("\x1b[?25l{}", rows.join("\r\n")).as_bytes());
    read_wait(Some(rule(cli)), &screen.view())
}

/// MSG-59. Dialogs that no recording holds, in the words an earlier version of the rules had for
/// them.
#[test]
fn msg_59_dialogs_that_no_recording_holds() {
    let theme = "  ↑↓ move · enter save · esc go back";
    let title = "              Themes                                          esc";
    let over = "  ┃  Ask      Sessions                       esc     ▀▀▀▀▀▀▀▀";
    let hooks = "Warning: Global hooks/ directory found. Hooks have been renamed to extensions.";
    let mut screens = vec![
        ("muse", vec!["  Theme", "", "⟩ Dark", "  Light", "", theme]),
        (
            "opencode",
            vec![title, "", "              Search", "", "              One"],
        ),
        ("opencode", vec![over, "", "              Search"]),
        (
            "pi",
            vec![
                "> zzz",
                "",
                "  No matching models",
                "",
                "  Escape/Ctrl+C to cancel",
            ],
        ),
        ("pi", vec![hooks, "", "Press any key to continue..."]),
    ];
    for keys in [
        "↑/↓ select · ⏎ confirm · ⎋ skip · ⌃C exit setup",
        "↑/↓ select · ⏎ confirm · ⎋ skip · Ctrl+C exit setup",
        "Up/Down select · Enter confirm · Esc skip · Ctrl+C exit setup",
        "↑/↓ select · \u{F0311} confirm · \u{F12B7} skip · \u{F0634} C exit setup",
    ] {
        screens.push(("omp", vec!["Welcome", "", "❯ One", "  Two", "", keys]));
    }
    for (cli, rows) in screens {
        assert!(wait_on(cli, 80, &rows).is_some(), "{cli}: {rows:?}");
    }
    // OpenCode's footers name the key without a dialog.
    for footer in [
        "  ⬝⬝⬝⬝■■■■ esc interrupt                    ctrl+p commands",
        "  /work/probe                                esc exit shell mode",
    ] {
        assert_eq!(wait_on("opencode", 80, &["  ┃", footer]), None, "{footer}");
    }
}

/// MSG-30, MSG-59. What stays in the conversation once a command of the person's has ended, a
/// command that the model runs, text that starts with `!` and a draft that holds one leave delivery
/// alone, in a narrow terminal and a wide one. The first rows are recorded ones.
#[test]
fn msg_30_a_shell_command_in_the_conversation_does_not_hold_delivery() {
    for rows in [
        &["• You ran true"][..],
        &["  !true"],
        &["● ! true"],
        &["┃ ! true"],
        &["◆ ! true · exit 0"],
        &["◆ Ran (user) true"],
        &[" $ true"],
        &["◦ ran 1 command", "  └ running Sleep for 20 seconds"],
        &["⎋ Running the exa…"],
        &["• Running the tests now"],
        &["! [rejected] main -> main (fetch first)"],
        &["The shell mode is on"],
        &["─────", "wow ! ls", "─────", "status"],
        &["› wow ! ls"],
        &["╰─ wow ! ls"],
    ] {
        for rule in rules().unwrap() {
            let cli = &rule.cli;
            for cols in [20, 125] {
                let held = wait_on(cli, cols, rows);
                assert_eq!(held, None, "{cli} {cols}: {rows:?}");
            }
        }
    }
}
