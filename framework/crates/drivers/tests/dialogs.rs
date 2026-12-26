//! MSG-30, MSG-59. Replay each CLI's terminal output from startup through its last complete frame.

mod recorded;

use facade_base::model::agent::WaitKind;
use facade_base::model::error::ErrorBody;
use facade_drivers::catalog;
use facade_kernel::catalog::{Catalog, Cli, Program, Registration};
use facade_kernel::launch::{Launch, LaunchPlan, Run};
use facade_kernel::project::Project;
use facade_kernel::reading::{Frame, Reading, control_row, read_wait};
use facade_kernel::session::Session;
use facade_screen::Screen;
use serde::Deserialize;
use serde_json::{Value, json};

/// What `cli` waits for on a screen that shows `text` alone.
fn wait_over(cli: &Cli, text: &str) -> Option<WaitKind> {
    let mut screen = Screen::new(80, 24, 0);
    screen.feed(text.as_bytes());
    read_wait(cli, &screen.view().into())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recording {
    cols: u16,
    rows: u16,
    output: String,
    /// Whether the screen is a dialog, which holds delivery.
    hold: bool,
    /// Whether it shows one of the CLI's `controls` or `notices`, where that is not `hold`: a dialog
    /// may show only what `menus` or `sign_in` describes.
    controls: Option<bool>,
    /// Whether it waits for the person or for what, where that is not `hold`.
    wait: Option<Value>,
}

/// What the reader makes of the screen's controls and its wait, against what the recording expects.
fn problems(cli: &Cli, recording: &Recording) -> Vec<String> {
    let mut screen = Screen::new(recording.cols, recording.rows, 0);
    screen.feed(recording.output.as_bytes());
    if !screen.output_frame_complete() {
        return vec!["incomplete final frame".into()];
    }
    let frame = Frame::from(screen.view());
    let mut problems = Vec::new();
    let controls = control_row(cli.profile(), &frame).is_some();
    if controls != recording.controls.unwrap_or(recording.hold) {
        problems.push(format!("controls: {controls}"));
    }
    let wait = read_wait(cli, &frame);
    let kind = wait.map(|kind| format!("{kind:?}").to_lowercase());
    let expected = match &recording.wait {
        None => wait.is_some() == recording.hold,
        Some(Value::Bool(waits)) => wait.is_some() == *waits,
        Some(expected) => expected.as_str() == kind.as_deref() && kind.is_some(),
    };
    if !expected {
        problems.push(format!("wait: {kind:?}"));
    }
    problems
}

#[test]
fn msg_59_replay_dialogs_and_ordinary_screens() {
    let mut checked = [false; 2];
    for (name, folder) in recorded::cases() {
        let cli = catalog().get(&name).unwrap().unwrap();
        for path in recorded::files(&folder.join("dialogs")) {
            let file = path.display();
            assert!(path.extension().is_some_and(|ext| ext == "json"), "{file}");
            let recording: Recording = serde_json::from_value(recorded::read_json(&path))
                .unwrap_or_else(|err| panic!("{file}: {err}"));
            assert!(
                recording.cols > 0 && recording.rows > 0 && !recording.output.is_empty(),
                "{file}"
            );
            assert_eq!(problems(cli, &recording), [""; 0], "{file}");
            checked[usize::from(recording.hold)] = true;
        }
    }
    assert_eq!(
        checked, [true; 2],
        "include a dialog and an ordinary screen"
    );
}

/// A driver with nothing of its own.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plain {}

impl Program for Plain {}
impl Launch for Plain {
    fn prepare(&self, _: &Run, _: &mut LaunchPlan) -> Result<(), ErrorBody> {
        Ok(())
    }
}
impl Project for Plain {}
impl Session for Plain {}
impl Reading for Plain {}

/// CLIs of these names, each with its `reading.dialogs`.
fn made(clis: &[(&'static str, Value)]) -> Vec<&'static Cli> {
    let registrations = clis.iter().enumerate().map(|(order, (cli, dialogs))| {
        let json = json!({
            "catalog": { "cli": cli, "display_name": cli, "order": order },
            "program": { "name": cli },
            "launch": { "arguments": { "reserved": [] } },
            "project": {},
            "mcp": {},
            "session": { "capture": "none" },
            "typing": {},
            "reading": { "dialogs": dialogs },
        });
        Registration::new::<Plain>(cli, json.to_string().leak())
    });
    let registrations: Vec<_> = registrations.collect();
    let catalog = Box::leak(Box::new(Catalog::new(registrations.leak())));
    catalog.clis().to_vec()
}

/// MSG-59. A dialog that only a menu describes shows no control, and still waits.
#[test]
fn msg_59_a_dialog_may_be_known_by_its_menu_alone() {
    let menu = json!({ "menus": [{
        "selected": "^> \\S", "hint": { "pattern": "^Pick one$" }, "wait_kind": "question",
    }] });
    let cli = made(&[("sample", menu)])[0];
    let recording = |labels: Value| {
        let mut recording = json!({
            "cols": 40, "rows": 10, "output": "> One\r\n  Two\r\nPick one", "hold": true,
        });
        let labels = labels.as_object().unwrap().clone();
        recording.as_object_mut().unwrap().extend(labels);
        serde_json::from_value::<Recording>(recording).unwrap()
    };
    for (labels, wrong) in [
        (json!({ "controls": false }), vec![]),
        (json!({ "controls": false, "wait": "question" }), vec![]),
        (json!({}), vec!["controls: false"]),
        (
            json!({ "controls": false, "wait": "auth" }),
            vec!["wait: Some(\"question\")"],
        ),
        (
            json!({ "controls": false, "wait": false }),
            vec!["wait: Some(\"question\")"],
        ),
    ] {
        assert_eq!(problems(cli, &recording(labels.clone())), wrong, "{labels}");
    }
}

#[test]
fn msg_30_instructions_in_the_conversation_do_not_hold_delivery() {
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
        for cli in catalog().clis() {
            // OpenCode shows its shell mode so at 43 columns or fewer.
            let mode = cli.name() == "opencode" && text == "┃ Shell";
            assert_eq!(
                wait_over(cli, text).is_some(),
                mode,
                "{}: {text}",
                cli.name()
            );
        }
    }
}

/// MSG-30. A control that only one CLI draws holds no other CLI's delivery.
#[test]
fn msg_30_a_control_counts_only_for_the_cli_that_draws_it() {
    let row = "Enter next · Esc skip";
    let clis = made(&[
        ("draws", json!({ "controls": ["^enter next · esc skip$"] })),
        ("other", json!({ "controls": ["^enter confirm$"] })),
    ]);
    assert_eq!(wait_over(clis[0], row), Some(WaitKind::Unknown));
    assert_eq!(wait_over(clis[1], row), None);
}

/// What `cli` waits for on a screen `cols` wide that shows `rows` and no cursor.
fn wait_on(cli: &str, cols: u16, rows: &[&str]) -> Option<WaitKind> {
    let mut screen = Screen::new(cols, 30, 0);
    screen.feed(format!("\x1b[?25l{}", rows.join("\r\n")).as_bytes());
    read_wait(catalog().get(cli).unwrap().unwrap(), &screen.view().into())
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
        for cli in catalog().clis() {
            for cols in [20, 125] {
                let held = wait_on(cli.name(), cols, rows);
                assert_eq!(held, None, "{} {cols}: {rows:?}", cli.name());
            }
        }
    }
}

/// MSG-59, MSG-29. Copilot runs what its shell mode takes as a command, so the mode holds delivery
/// wherever its footer names it. These footers are recorded ones with the mode, the permission or
/// the notice before them changed.
#[test]
fn msg_59_copilot_s_shell_mode_is_known_by_any_footer_that_names_it() {
    let shows = |cols: u16, footer: &str| {
        let rule = "─".repeat(cols.into());
        wait_on("copilot", cols, &[&rule, "! ", &rule, footer]).is_some()
    };
    let update = " Update: v1.0.125 · next launch or /restart · ← open sidebar";
    for (cols, footer) in [
        (
            120,
            &format!("{update} · Shell · Allow All · / commands")[..],
        ),
        (40, " Shell               Copilot Fusion → …"),
        (48, " Shell · Allow All Copilot Fusion → mai-…"),
        (40, " Shell · Manual Approval Copilot Fusion"),
        (40, " Interactive · Allow All · Shell"),
        (80, " ● Working ctrl+c interrupt · Shell"),
        (80, " Interactive · Allow All · esc exit shell mode"),
    ] {
        assert!(shows(cols, footer), "{footer}");
    }
    for (cols, footer) in [
        (
            120,
            &format!("{update} · Interactive · Allow All · / commands")[..],
        ),
        (40, " Interactive         Copilot Fusion → …"),
        (48, " Plan · Allow All Copilot Fusion → mai-…"),
        (40, " Interactive · Manual Approval Copilot…"),
        (80, " ● Working ctrl+c interrupt"),
    ] {
        assert!(!shows(cols, footer), "{footer}");
    }
}

/// MSG-59, MSG-29. OpenCode's sidebar shows its words on the rows of the message input, also beside
/// the words that tell its shell mode or its permission question.
#[test]
fn msg_59_opencode_s_box_is_read_beside_its_sidebar() {
    let edge = format!("  ╹{}", "▀".repeat(88));
    let shows = |row: &str, beside: &str| {
        let row = format!("  ┃  {row:<88}{beside}");
        wait_on("opencode", 131, &["  ┃", "  ┃", "  ┃", &row, &edge, "  ~"]).is_some()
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
