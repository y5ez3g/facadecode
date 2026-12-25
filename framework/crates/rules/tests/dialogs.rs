//! MSG-30, MSG-59. Replay each CLI's terminal output from startup through its last complete frame.

mod recorded;

use std::{fs, path::Path};

use facade_base::model::{agent::WaitKind, terminal::InputState};
use facade_rules::{Rule, dialog_row, find, read_box, read_box_for_screen, rules};
use facade_screen::{Screen, ScreenView};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recording {
    cli: String,
    cols: u16,
    rows: u16,
    output: String,
    hold: bool,
    /// Whether it shows one of the rule's dialogs, where that is not `hold`: the menus of the
    /// rule's input may describe what the CLI asks.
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
            dialog_row(rule, &lines).is_some(),
            rec.dialogs.unwrap_or(rec.hold),
            "{file}: final frame, the rule's dialogs"
        );
        for untouched in [false, true] {
            let read = read_box_for_screen(&rule.input, &screen, untouched);
            assert_eq!(
                read.info.state == InputState::Interaction,
                rec.hold,
                "{file}: final frame, untouched={untouched}, {:?}",
                read.info
            );
        }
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
    assert_eq!(dialog_row(claude, &rows[..6]), Some(0));
    assert_eq!(dialog_row(claude, &rows), None);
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
            assert_eq!(dialog_row(rule, &[text.into()]), None, "{cli}: {text}");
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
            let found = dialog_row(rule(cli), &rows);
            assert_eq!(found, (distance <= 6).then_some(0), "{current}");
        }
    }
}

fn rule(cli: &str) -> &'static Rule {
    find(cli).unwrap().unwrap()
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
        dialog_row(rule(cli), &rows)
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
}

/// MSG-59, MSG-29. Copilot runs what its shell mode takes as a command, so the mode holds delivery
/// wherever its footer names it. These footers are recorded ones with the mode, the permission or
/// the notice before them changed.
#[test]
fn msg_59_copilot_s_shell_mode_is_known_by_any_footer_that_names_it() {
    let shows = |footer: &str| {
        let rows = ["────", "! ", "────", footer].map(String::from);
        dialog_row(rule("copilot"), &rows).is_some()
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
        dialog_row(rule("opencode"), &rows).is_some()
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
        let read = read_box(&rule.input, &sample(file, label));
        assert_eq!(read.info.state, InputState::Interaction, "{label}");
        assert_eq!(read.wait_kind, Some(kind), "{label}");
    }
}
