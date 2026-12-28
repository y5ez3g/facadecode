//! MSG-30, MSG-59. Tests state and dialog recognition on recorded screens. The dialog tests also
//! vary borders, colors, notices and spacing in the input recordings.

use facade_base::model::agent::WaitKind;
use facade_base::test_support::TestFolder;
use facade_drivers::catalog;
use facade_drivers::test_support::recorded::{self, waits};
use facade_drivers::test_support::{read_state, wait_on, written};
use facade_kernel::interface::Cli;
use facade_kernel::interface::reading::{Frame, control_row, read_wait};
use facade_screen::{Screen, ScreenView, VisibleCell};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

#[test]
fn every_recorded_state_screen_reads_as_it_expects() {
    let (mut read, mut wrong) = (0, Vec::new());
    for (name, folder) in recorded::cases() {
        let cli = catalog().get(&name).unwrap().unwrap();
        for path in recorded::json_files(&folder.join("state")) {
            for (screen, view) in recorded::replay(&path) {
                let expect = screen["expect"].as_str().unwrap();
                let shown = written(read_state(cli, &view.into()));
                if shown != expect {
                    let label = &screen["label"];
                    wrong.push(format!("{name}, {label}: {shown}, expected {expect}"));
                }
                read += 1;
            }
        }
    }
    assert!(read > 0, "no recorded state screens");
    assert!(
        wrong.is_empty(),
        "{} of {read} screens produced an unexpected state:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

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
    label_problems(
        recording,
        control_row(cli.profile(), &frame).is_some(),
        read_wait(cli, &frame),
    )
}

/// Reports any mismatch between a recording's labels and the reader's findings. Both `controls` and
/// `wait` default to `hold` when omitted.
fn label_problems(recording: &Recording, controls: bool, wait: Option<WaitKind>) -> Vec<String> {
    let mut problems = Vec::new();
    if controls != recording.controls.unwrap_or(recording.hold) {
        problems.push(format!("controls: {controls}"));
    }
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

/// MSG-30, MSG-59. Replays each recording from a blank terminal. The final frame must be complete
/// and match the labels for dialog controls and waits.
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

/// MSG-59. A menu can ask a question without showing a dialog control. Check that each mismatch in
/// `controls` or `wait` is reported separately.
#[test]
fn msg_59_a_dialog_recording_is_checked_by_each_of_its_labels() {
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
        let recording = recording(labels.clone());
        let found = label_problems(&recording, false, Some(WaitKind::Question));
        assert_eq!(found, wrong, "{labels}");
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

/// Every screen in the JSON files of `cases/input`: its file, its entry there and its view.
fn screens_of(cases: &Path) -> Vec<(String, Value, ScreenView)> {
    let mut screens = Vec::new();
    for path in recorded::json_files(&cases.join("input")) {
        let file = path.file_name().unwrap().to_str().unwrap();
        let replayed = recorded::replay(&path).into_iter();
        screens.extend(replayed.map(|(entry, view)| (file.to_owned(), entry, view)));
    }
    screens
}

fn text(cell: &VisibleCell) -> &str {
    cell.text()
}

fn blank(row: &[VisibleCell]) -> bool {
    row.iter().all(|cell| text(cell).trim().is_empty())
}

/// Whether the row shows only box-drawing and block glyphs, at least 8 of them.
fn rule_only(row: &[VisibleCell]) -> bool {
    let glyphs: Vec<char> = row
        .iter()
        .flat_map(|cell| text(cell).chars())
        .filter(|ch| !ch.is_whitespace())
        .collect();
    glyphs.len() >= 8
        && glyphs
            .iter()
            .all(|ch| ('\u{2500}'..='\u{259f}').contains(ch))
}

fn cell(text: &str, column: usize, dim: bool, colored: bool) -> VisibleCell {
    let mut cell = VisibleCell::new(text, column);
    cell.dim = dim;
    cell.colored = colored;
    cell.foreground = u32::from(colored);
    cell
}

fn rule_row(cols: usize) -> Vec<VisibleCell> {
    (0..cols).map(|x| cell("─", x, false, true)).collect()
}

fn blank_row(cols: usize) -> Vec<VisibleCell> {
    (0..cols).map(|x| cell(" ", x, false, false)).collect()
}

fn text_row(line: &str, cols: usize) -> Vec<VisibleCell> {
    let mut row = Vec::new();
    let mut column = 0;
    for ch in line.chars() {
        let glyph = ch.to_string();
        let width = unicode_width::UnicodeWidthStr::width(glyph.as_str()).max(1);
        if column + width > cols {
            break;
        }
        row.push(cell(&glyph, column, false, true));
        column += width;
    }
    row.extend((column..cols).map(|x| cell(" ", x, false, false)));
    row
}

/// The closest blank row above `anchor`, at most `reach` rows up.
fn blank_above(view: &ScreenView, anchor: usize, reach: usize) -> Option<usize> {
    (anchor.saturating_sub(reach)..anchor)
        .rev()
        .find(|&y| blank(&view.rows[y]))
}

/// The closest blank row below `anchor`, at most `reach` rows down.
fn blank_below(view: &ScreenView, anchor: usize, reach: usize) -> Option<usize> {
    (anchor + 1..(anchor + 1 + reach).min(view.rows.len())).find(|&y| blank(&view.rows[y]))
}

/// Varied looks of `view`, whose input's row is `anchor`.
type Variation = fn(&ScreenView, usize) -> Vec<ScreenView>;

/// A rule line in the closest blank row above the input.
fn rule_above(view: &ScreenView, anchor: usize) -> Vec<ScreenView> {
    blank_above(view, anchor, 3)
        .map(|y| {
            let mut varied = view.clone();
            varied.rows[y] = rule_row(varied.cols);
            varied
        })
        .into_iter()
        .collect()
}

/// A rule line in the closest blank row below the input.
fn rule_below(view: &ScreenView, anchor: usize) -> Vec<ScreenView> {
    blank_below(view, anchor, 4)
        .map(|y| {
            let mut varied = view.clone();
            varied.rows[y] = rule_row(varied.cols);
            varied
        })
        .into_iter()
        .collect()
}

/// Rule lines in the closest blank rows above and below the input, as Codex 0.174.0 draws them
/// where the terminal's colors are unknown.
fn rules_around(view: &ScreenView, anchor: usize) -> Vec<ScreenView> {
    match (blank_above(view, anchor, 3), blank_below(view, anchor, 4)) {
        (Some(above), Some(below)) => {
            let mut varied = view.clone();
            varied.rows[above] = rule_row(varied.cols);
            varied.rows[below] = rule_row(varied.cols);
            vec![varied]
        }
        _ => Vec::new(),
    }
}

/// A background band over the input and the blank rows next to it, as Codex 0.174.0 draws it
/// where the terminal's colors are known.
fn band(view: &ScreenView, anchor: usize) -> Vec<ScreenView> {
    let top = blank_above(view, anchor, 3).unwrap_or(anchor);
    let bottom = blank_below(view, anchor, 4).unwrap_or(anchor);
    let mut varied = view.clone();
    for row in &mut varied.rows[top..=bottom] {
        for cell in row {
            cell.background = Some(0x02_1e_1e_2e);
        }
    }
    vec![varied]
}

/// Each rule line near the input, one at a time, replaced by a blank row.
fn drop_rule(view: &ScreenView, anchor: usize) -> Vec<ScreenView> {
    let near = anchor.saturating_sub(3)..(anchor + 4).min(view.rows.len());
    near.filter(|&y| rule_only(&view.rows[y]))
        .map(|y| {
            let mut varied = view.clone();
            varied.rows[y] = blank_row(varied.cols);
            varied
        })
        .collect()
}

/// The screen without any dim attribute, as a terminal that ignores dim shows it.
fn lost_dim(view: &ScreenView, _anchor: usize) -> Vec<ScreenView> {
    if !view.rows.iter().flatten().any(|cell| cell.dim) {
        return Vec::new();
    }
    let mut varied = view.clone();
    for cell in varied.rows.iter_mut().flatten() {
        cell.dim = false;
    }
    vec![varied]
}

const NOTICE: &str =
    "⚠ Heads up, you have less than 10% of your weekly limit left. Run /status for a breakdown.";

/// A notice in the blank row over the closest blank row above the input.
fn notice_over_gap(view: &ScreenView, anchor: usize) -> Vec<ScreenView> {
    blank_above(view, anchor, 3)
        .filter(|&y| y >= 1 && blank(&view.rows[y - 1]))
        .map(|y| {
            let mut varied = view.clone();
            varied.rows[y - 1] = text_row(NOTICE, varied.cols);
            varied
        })
        .into_iter()
        .collect()
}

/// A notice in the closest blank row above the input.
fn notice_adjacent(view: &ScreenView, anchor: usize) -> Vec<ScreenView> {
    blank_above(view, anchor, 3)
        .map(|y| {
            let mut varied = view.clone();
            varied.rows[y] = text_row(NOTICE, varied.cols);
            varied
        })
        .into_iter()
        .collect()
}

/// The first row of the input's box: up from the input over the rows that carry the box's side
/// bar, then over its upper rule, with or without a label. A rule that closes another box above
/// stays out.
fn box_top(view: &ScreenView, anchor: usize) -> usize {
    let first = |y: usize| {
        view.rows[y]
            .iter()
            .find(|cell| !text(cell).trim().is_empty())
            .map(|cell| (cell.column, text(cell).to_string()))
    };
    let side = first(anchor).filter(|(_, glyph)| matches!(glyph.as_str(), "┃" | "│"));
    let mut top = anchor;
    if let Some(side) = &side {
        while top > 0 && first(top - 1).as_ref() == Some(side) {
            top -= 1;
        }
    }
    let upper_rule = |y: usize| {
        let line: String = view.rows[y].iter().map(text).collect();
        let line = line.trim();
        line.chars()
            .filter(|ch| ('\u{2500}'..='\u{259f}').contains(ch))
            .count()
            >= 8
            && !line.starts_with(['╹', '╰', '└', '▀'])
    };
    if top > 0 && upper_rule(top - 1) {
        top -= 1;
    }
    top
}

/// A notice printed above the closest blank row over the input's box, or right above the box;
/// the rows above it scroll up by one, as when a CLI prints one more line into its transcript.
fn notice_insert(view: &ScreenView, anchor: usize) -> Vec<ScreenView> {
    let top = box_top(view, anchor);
    let at = blank_above(view, top, 3).unwrap_or(top);
    if at == 0 {
        return Vec::new();
    }
    let mut varied = view.clone();
    varied.rows.remove(0);
    varied.rows.insert(at - 1, text_row(NOTICE, varied.cols));
    if varied.cursor.1 < at {
        varied.cursor.1 = varied.cursor.1.saturating_sub(1);
    }
    vec![varied]
}

/// Animation dots, as Codex 0.174.0 draws them in its band at startup: sparse "·" and "." in the
/// blank rows next to the input's row and after the text of that row, never over the cursor.
fn dots(view: &ScreenView, anchor: usize, dim: bool) -> Vec<ScreenView> {
    let mut varied = view.clone();
    let mut rows = Vec::new();
    for y in [anchor.wrapping_sub(1), anchor + 1] {
        if y < varied.rows.len() && blank(&varied.rows[y]) {
            rows.push((y, 0));
        }
    }
    let after = varied.rows[anchor]
        .iter()
        .rposition(|cell| !text(cell).trim().is_empty())
        .map_or(0, |index| varied.rows[anchor][index].column + 4);
    rows.push((anchor, after));
    let cursor = varied.cursor;
    for (y, from) in rows {
        for cell in &mut varied.rows[y] {
            let x = cell.column;
            if (x, y) == cursor || cell.inverse {
                continue;
            }
            if x >= from && (x * 7 + y * 3) % 11 == 0 && cell.text().trim().is_empty() {
                let glyph = if (x + y) % 2 == 0 { "·" } else { "." };
                *cell = self::cell(glyph, x, dim, true);
            }
        }
    }
    vec![varied]
}

fn dim_dots(view: &ScreenView, anchor: usize) -> Vec<ScreenView> {
    dots(view, anchor, true)
}

fn plain_dots(view: &ScreenView, anchor: usize) -> Vec<ScreenView> {
    dots(view, anchor, false)
}

const VARIATIONS: [(&str, Variation); 11] = [
    ("dim dots", dim_dots),
    ("plain dots", plain_dots),
    ("a notice printed above", notice_insert),
    ("a notice over the gap", notice_over_gap),
    ("a notice in the gap", notice_adjacent),
    ("a rule above", rule_above),
    ("a rule below", rule_below),
    ("rules around", rules_around),
    ("a band", band),
    ("a rule fewer", drop_rule),
    ("lost dim", lost_dim),
];

/// MSG-30, MSG-59. `controls` says whether a screen shows one of the CLI's dialog controls, read
/// apart from the waits, which could mask a missing pattern. For each CLI that ships, this test
/// must decode and check at least one screen from `input/`.
#[test]
fn every_recorded_screen_reads_as_recorded() {
    let (mut checked, mut wrong) = (BTreeSet::new(), Vec::new());
    for (name, cases) in recorded::cases() {
        let cli = catalog().get(&name).unwrap().unwrap();
        for (file, screen, view) in screens_of(&cases) {
            let file = format!("{name}: {file}");
            let frame = Frame::from(view);
            let wait = read_wait(cli, &frame);
            if wait.is_some() != waits(&screen) {
                wrong.push(format!("{file} {} {wait:?}", screen["label"]));
            }
            let kind = wait.map(|kind| format!("{kind:?}").to_lowercase());
            if screen["wait"].is_string() && screen["wait"].as_str() != kind.as_deref() {
                wrong.push(format!("{file} {} waits for {kind:?}", screen["label"]));
            }
            if let Some(controls) = screen["controls"].as_bool()
                && control_row(cli.profile(), &frame).is_some() != controls
            {
                wrong.push(format!(
                    "{file} {} controls: {}",
                    screen["label"], !controls
                ));
            }
            checked.insert(cli.name());
        }
    }
    let unchecked = catalog().shipping().filter(|cli| !checked.contains(cli));
    wrong.extend(unchecked.map(|cli| format!("{cli}: no recorded screen was checked")));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn recorded_dialogs_under_each_variation() {
    // MSG-59. Changing the actual controls or moving them out of the search
    // window can lose a wait. Require each CLI's precise set, in both directions.
    let mut applied = [0; VARIATIONS.len()];
    let mut wrong = Vec::new();
    for (name, cases) in recorded::cases() {
        let cli = catalog().get(&name).unwrap().unwrap();
        let listed = cases.join("dialog-variants.txt");
        let listed = match listed.is_file() {
            true => std::fs::read_to_string(listed).unwrap(),
            false => String::new(),
        };
        let mut losses: BTreeSet<&str> = listed.lines().collect();
        for (file, screen, view) in screens_of(&cases) {
            let anchor = view.cursor.1;
            if anchor >= view.rows.len() {
                continue;
            }
            for (index, (variation, vary)) in VARIATIONS.iter().enumerate() {
                for varied in vary(&view, anchor) {
                    applied[index] += 1;
                    let case = format!("{variation} {}", screen["label"].as_str().unwrap());
                    let lost = losses.remove(case.as_str());
                    assert!(!lost || waits(&screen), "{name}: {case}");
                    let expected = waits(&screen) && !lost;
                    if read_wait(cli, &varied.into()).is_some() != expected {
                        wrong.push(format!(
                            "{name}: {case} in {file}, expected wait = {expected}"
                        ));
                    }
                }
            }
        }
        let untested = losses.iter().map(|case| format!("{name}: untested {case}"));
        wrong.extend(untested);
    }
    assert!(applied.iter().all(|&n| n > 0));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Two CLIs may have recordings of the same name, and each reads its own.
#[test]
fn a_recording_belongs_to_the_cli_whose_folder_it_is_in() {
    let root = TestFolder::new("recordings");
    let src = root.join("src");
    for (cli, row) in [("one", "first"), ("two", "second")] {
        let input = root.join("tests/cases").join(cli).join("input");
        std::fs::create_dir_all(&input).unwrap();
        std::fs::create_dir_all(src.join(cli)).unwrap();
        std::fs::write(src.join(cli).join(format!("{cli}.json")), "{}").unwrap();
        let screens = json!([{ "label": "same", "cols": 20, "rows": [{ "cells": row }] }]);
        std::fs::write(input.join("same.json"), screens.to_string()).unwrap();
    }
    std::fs::create_dir(src.join("no-cli")).unwrap();
    let read = recorded::cases_in(&root).into_iter().map(|(cli, cases)| {
        let screens = screens_of(&cases);
        let row = |(_, _, view): &(_, _, ScreenView)| {
            let row: String = view.rows[0].iter().map(VisibleCell::text).collect();
            row.trim_end().to_owned()
        };
        (cli, screens.iter().map(row).collect())
    });
    let read: Vec<(String, Vec<String>)> = read.collect();
    let own = |cli: &str, row: &str| (cli.to_owned(), vec![row.to_owned()]);
    assert_eq!(read, [own("one", "first"), own("two", "second")]);
}

/// The output of an entry goes on where the one before it stopped, and a file that is no list of
/// screens is refused rather than passed over.
#[test]
fn every_entry_of_a_recording_is_replayed_or_refused() {
    let folder = TestFolder::new("entries");
    let replay = |recording: Value| {
        let path = folder.join("sample.json");
        std::fs::write(&path, recording.to_string()).unwrap();
        std::panic::catch_unwind(|| recorded::replay(&path)).map_err(|panic| {
            let text = panic.downcast_ref::<String>().cloned();
            text.unwrap_or_else(|| "a panic without text".into())
        })
    };
    let output = |output: &str| json!({ "label": "x", "cols": 9, "rows": 2, "output": output });
    let drawn = replay(json!([output("one"), output("\x1b[1Dly")])).unwrap();
    let last: String = drawn[1].1.rows[0].iter().map(VisibleCell::text).collect();
    assert_eq!(last.trim_end(), "only");
    for refused in [
        json!([]),
        json!({ "label": "x", "cols": 9, "rows": [] }),
        json!({ "draft": "one" }),
        json!([{ "label": "x" }]),
        json!([{ "label": "x", "output": "one" }]),
    ] {
        let error = replay(refused.clone()).map(|_| ()).unwrap_err();
        assert!(error.contains("sample.json"), "{refused}: {error}");
    }
}
