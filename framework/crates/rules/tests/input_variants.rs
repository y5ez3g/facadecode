//! MSG-53. The input readers against every recorded screen of every built-in CLI, each read again
//! with its look varied as a CLI's next version, a terminal or a notice can vary it: a rule line
//! more or fewer, a background band in place of a blank line, an animation's dots, lost dim
//! attributes, and a notice line above the box. A variation never changes what the box holds, so
//! its reading is known in advance from the recorded one: an empty box still reads as empty, and a
//! draft, menu, question, sign-in or start never does. Where lost dim attributes make a placeholder
//! look like typed text, the box reads as a draft, or as unsure on the typing path where the CLI's
//! rule probes plain hints (MSG-31).

// This test reads recorded screens of every file, not one file's list.
#[allow(dead_code)]
mod recorded;

use facade_base::model::terminal::InputState;
use facade_rules::{InputRule, find, read_box, read_box_for_typing, rules};
use facade_screen::{ScreenView, VisibleCell};
use recorded::view_of;

/// Every screen recorded from `cli`, in `tests/input/<cli>.json` and `tests/input/<cli>-*.json`.
fn screens_of(cli: &str) -> Vec<(String, serde_json::Value)> {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/input");
    let mut files: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| {
            name == &format!("{cli}.json")
                || name.starts_with(&format!("{cli}-")) && name.ends_with(".json")
        })
        .collect();
    files.sort();
    let mut screens = Vec::new();
    for file in files {
        let list: serde_json::Value =
            serde_json::from_slice(&std::fs::read(folder.join(&file)).unwrap()).unwrap();
        for screen in list.as_array().into_iter().flatten() {
            if screen.get("rows").is_some() {
                screens.push((file.clone(), screen.clone()));
            }
        }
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
    VisibleCell::new(text, column, false, dim, false, colored)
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
                *cell = VisibleCell::new(glyph, x, false, dim, false, true);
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

/// Whether the row shows text drawn dim, as a placeholder is.
fn dim_text(view: &ScreenView, row: usize) -> bool {
    view.rows[row]
        .iter()
        .any(|cell| cell.dim && !text(cell).trim().is_empty())
}

/// MSG-53, MSG-29, MSG-31. Each recorded screen, read under each variation: the reading the
/// screen has recorded holds, as the variation changes nothing in the box.
#[test]
fn recorded_screens_read_the_same_under_each_variation() {
    let mut wrong = Vec::new();
    let mut applied = vec![0usize; VARIATIONS.len()];
    // The fake CLI's rule serves the automated tests only.
    for rule in rules().unwrap().iter().filter(|rule| rule.cli != "fake") {
        let screens = screens_of(&rule.cli);
        // Whether the CLI's rule can tell a plain hint from a draft by typing a space and taking it
        // back (MSG-31).
        let probes = match &rule.input {
            InputRule::Frame(frame) => frame.probe_unstyled_hint,
            InputRule::PromptRow {
                placeholder,
                plain_hints,
                ..
            } => placeholder.is_some() || *plain_hints,
            _ => false,
        };
        let mut empty = 0;
        for (file, screen) in &screens {
            let label = format!("{file} {}", screen["label"].as_str().unwrap_or("?"));
            let view = view_of(screen);
            let recorded = read_box(&rule.input, &view);
            let row = recorded.line.as_ref().map(|line| line.row);
            let anchor = row.unwrap_or(view.cursor.1);
            if anchor >= view.rows.len() {
                continue;
            }
            let usable = recorded.info.state == InputState::Usable;
            // A box whose only text may be a hint or a draft: typing probes it.
            let probed = read_box_for_typing(&rule.input, &view, true);
            let unsure = !usable && probed.unsure;
            let probed_row = probed.line.as_ref().map(|line| line.row);
            empty += usize::from(usable || unsure);
            for (index, (name, variation)) in VARIATIONS.iter().enumerate() {
                for varied in variation(&view, anchor) {
                    applied[index] += 1;
                    let read = read_box(&rule.input, &varied);
                    let typing = read_box_for_typing(&rule.input, &varied, true);
                    let fault = match (usable, read.info.state) {
                        (true, InputState::Usable)
                            if read.line.as_ref().map(|line| line.row) != row =>
                        {
                            Some("reads another row")
                        }
                        (true, InputState::Usable) => None,
                        // A placeholder that lost its dim attribute looks like typed text.
                        (true, InputState::Draft)
                            if *name == "lost dim" && dim_text(&view, anchor) =>
                        {
                            (probes && !typing.unsure).then_some("reads a draft, not unsure")
                        }
                        (true, _) => Some("no longer reads empty"),
                        (false, InputState::Usable) => Some("reads empty"),
                        (false, _) if typing.info.state == InputState::Usable => {
                            Some("reads empty when typing")
                        }
                        // The probe still runs on the same row, so an empty box still takes the
                        // message.
                        (false, _)
                            if unsure
                                && !(typing.unsure
                                    && typing.line.as_ref().map(|line| line.row) == probed_row) =>
                        {
                            Some("is no longer probed")
                        }
                        (false, _) => None,
                    };
                    if let Some(fault) = fault {
                        wrong.push(format!(
                            "{} {label}, {name}: {fault}: {} ({}) -> {} ({})",
                            rule.cli,
                            recorded.info.state.as_str(),
                            recorded.info.evidence,
                            read.info.state.as_str(),
                            read.info.evidence
                        ));
                    }
                }
            }
        }
        if screens.is_empty() {
            wrong.push(format!("{} has no recorded screens", rule.cli));
        } else if empty == 0 {
            wrong.push(format!(
                "{} has no recorded screen of an empty box",
                rule.cli
            ));
        } else if empty == screens.len() {
            wrong.push(format!(
                "{} has only recorded screens of an empty box",
                rule.cli
            ));
        }
    }
    for ((name, _), count) in VARIATIONS.iter().zip(&applied) {
        assert!(*count > 0, "{name} applied to no recorded screen");
    }
    assert!(
        wrong.is_empty(),
        "{} wrong readings:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Every recorded screen of every built-in CLI, in all of the CLI's files, reads as its `expect`
/// says, and is probed exactly where its `unsure` says. One wrong reading fails the test.
#[test]
fn every_recorded_screen_reads_as_recorded() {
    let mut wrong = Vec::new();
    for rule in rules().unwrap().iter().filter(|rule| rule.cli != "fake") {
        for (file, screen) in screens_of(&rule.cli) {
            let Some(expect) = screen["expect"].as_str() else {
                continue;
            };
            let read = read_box(&rule.input, &view_of(&screen));
            let unsure = screen["unsure"] == true;
            if read.info.state.as_str() != expect || read.unsure != unsure {
                wrong.push(format!(
                    "{file} {}: {}{} ({}), expected {expect}{}",
                    screen["label"],
                    read.info.state.as_str(),
                    if read.unsure { " unsure" } else { "" },
                    read.info.evidence,
                    if unsure { " unsure" } else { "" },
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong readings:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// `screen` with the rows from `from` replaced by `rows`, each plain text or, with a cell drawn
/// inverse at its start, the CLI's own cursor.
fn with_rows(screen: &serde_json::Value, from: usize, rows: &[(&str, bool)]) -> serde_json::Value {
    let mut screen = screen.clone();
    for (offset, (line, cursor)) in rows.iter().enumerate() {
        let mut row = serde_json::json!({ "cells": line });
        if *cursor {
            row["inverse"] = serde_json::json!([[0, 1]]);
        }
        screen["rows"][from + offset] = row;
    }
    screen
}

fn reads(cli: &str, screen: &serde_json::Value) -> (InputState, InputState, String) {
    let rule = find(cli).unwrap().unwrap();
    let view = view_of(screen);
    let read = read_box(&rule.input, &view);
    let typing = read_box_for_typing(&rule.input, &view, true);
    (read.info.state, typing.info.state, read.info.evidence)
}

fn recorded_screen(cli: &str, label: &str) -> serde_json::Value {
    screens_of(cli)
        .into_iter()
        .map(|(_, screen)| screen)
        .find(|screen| screen["label"] == label)
        .unwrap_or_else(|| panic!("no screen {label}"))
}

/// MSG-53, MSG-29. Without its lower rule, an input box ends at its first blank row, and only the
/// CLI's footer may stand under it. A draft whose second line is empty, with the cursor on its
/// empty first line, shows its third line there as well: it never reads as empty, in a frame or in
/// Pi's editor. With the rule, the same rows read as the draft.
#[test]
fn a_draft_with_an_empty_second_line_never_reads_empty_without_its_lower_rule() {
    // Muse Code: the upper rule at row 4, the prompt row at row 5, the footer under the frame.
    let muse = recorded_screen("muse", "muse-1.4.14/empty");
    let footer = muse["rows"][7]["cells"].as_str().unwrap().to_string();
    let lower = "─".repeat(muse["cols"].as_u64().unwrap() as usize);
    let framed = with_rows(
        &muse,
        6,
        &[
            ("", false),
            ("  third line", false),
            (&lower, false),
            (&footer, false),
        ],
    );
    assert_eq!(
        reads("muse", &framed).0,
        InputState::Draft,
        "{:?}",
        reads("muse", &framed)
    );
    let open = with_rows(
        &muse,
        6,
        &[
            ("", false),
            ("  third line", false),
            ("", false),
            (&footer, false),
        ],
    );
    let (read, typing, evidence) = reads("muse", &open);
    assert!(
        read != InputState::Usable && typing != InputState::Usable,
        "{read:?} {typing:?} ({evidence})"
    );

    // Pi: the editor between the rules at rows 24 and 26, its footer at rows 27 and 28. The rows
    // above move up by two to make room.
    let pi = recorded_screen("pi", "pi-1.5.1/package-updates-before-second-send");
    let rows = pi["rows"].as_array().unwrap();
    let (rule, folder, usage) = (
        rows[24]["cells"].as_str().unwrap().to_string(),
        rows[27]["cells"].as_str().unwrap().to_string(),
        rows[28]["cells"].as_str().unwrap().to_string(),
    );
    let mut moved = pi.clone();
    for y in 0..22 {
        moved["rows"][y] = rows[y + 2].clone();
    }
    moved["cursor"] = serde_json::json!({ "x": 0, "y": 23 });
    let framed = with_rows(
        &moved,
        22,
        &[
            (&rule, false),
            (" ", true),
            ("", false),
            ("third line", false),
            (&rule, false),
            (&folder, false),
            (&usage, false),
        ],
    );
    assert_eq!(
        reads("pi", &framed).0,
        InputState::Draft,
        "{:?}",
        reads("pi", &framed)
    );
    let open = with_rows(
        &moved,
        22,
        &[
            (&rule, false),
            (" ", true),
            ("", false),
            ("third line", false),
            ("", false),
            (&folder, false),
            (&usage, false),
        ],
    );
    let (read, typing, evidence) = reads("pi", &open);
    assert!(
        read != InputState::Usable && typing != InputState::Usable,
        "{read:?} {typing:?} ({evidence})"
    );
}
