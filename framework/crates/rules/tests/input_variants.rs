//! MSG-30, MSG-59. Dialog controls under layout, color and width variations.
#[allow(dead_code)]
mod recorded;

use facade_rules::{read_wait, rules};
use facade_screen::{Screen, ScreenView, VisibleCell};
use recorded::view_of;

/// Every screen recorded from `cli`, in `tests/input/<cli>.json` and `tests/input/<cli>-*.json`:
/// its file, its entry there and its view. An entry holds the screen's `rows`, or the `output` that
/// draws it over the entry before it, with the terminal's size in `cols` and `rows`.
fn screens_of(cli: &str) -> Vec<(String, serde_json::Value, ScreenView)> {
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
        let mut terminal: Option<Screen> = None;
        for entry in list.as_array().into_iter().flatten() {
            let view = if let Some(output) = entry["output"].as_str() {
                let size = |side: &str| u16::try_from(entry[side].as_u64().unwrap()).unwrap();
                let (cols, rows) = (size("cols"), size("rows"));
                let screen = terminal.get_or_insert_with(|| Screen::new(cols, rows, 0));
                screen.feed(output.as_bytes());
                assert!(screen.output_frame_complete(), "{file} {}", entry["label"]);
                screen.view()
            } else if entry["rows"].is_array() {
                view_of(entry)
            } else {
                panic!("{file}: an entry with no screen");
            };
            screens.push((file.clone(), entry.clone(), view));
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

// Old fixture labels describe the superseded layout reader. The controls of an
// independent search or answer field must also hold, even if that reader saw text.
fn blocks(screen: &serde_json::Value) -> bool {
    let name = screen["label"].as_str().unwrap_or_default();
    match name {
        "codex-0.166.0/history-search"
        | "codex-0.166.0/transcript-search"
        | "pi-1.4.0-30rows/one-line-question"
        | "pi-1.4.0-30rows/one-line-question-answered"
        | "pi-1.4.0-30rows/resume-picker"
        | "pi-1.4.0-12rows/resume-picker"
        | "pi-1.4.0-12rows/thinking-picker"
        | "pi-1.4.0-8rows/thinking-picker" => true,
        _ if name.starts_with("codex-0.170.0/extra-thought-menu") => false,
        _ if name.ends_with("/shell") && name.starts_with("copilot-") => true,
        _ if name.contains("-model-menu/") => !name.ends_with("/closed"),
        _ if name.starts_with("kiro-3.6.2/") && name.ends_with("-selected") => true,
        _ if name.starts_with("qoder-1.1.98/terminal-setup-") => true,
        _ => screen["expect"] == "interaction",
    }
}

#[test]
fn every_recorded_screen_reads_as_recorded() {
    let mut wrong = Vec::new();
    for rule in rules().unwrap() {
        for (file, screen, view) in screens_of(&rule.cli) {
            let wait = read_wait(Some(rule), &view);
            if wait.is_some() != blocks(&screen) {
                wrong.push(format!("{file} {} {wait:?}", screen["label"]));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn recorded_dialogs_under_each_variation() {
    // MSG-59. Changing the actual controls or moving them out of the search
    // window can lose a wait. Require the precise set, in both directions.
    let mut losses = include_str!("dialog-variants.txt")
        .lines()
        .collect::<std::collections::BTreeSet<_>>();
    let mut applied = [0; VARIATIONS.len()];
    let mut wrong = Vec::new();
    for rule in rules().unwrap() {
        for (file, screen, view) in screens_of(&rule.cli) {
            let anchor = view.cursor.1;
            if anchor >= view.rows.len() {
                continue;
            }
            for (index, (name, variation)) in VARIATIONS.iter().enumerate() {
                for varied in variation(&view, anchor) {
                    applied[index] += 1;
                    let case = format!("{name} {}", screen["label"].as_str().unwrap());
                    let expected = if losses.remove(case.as_str()) {
                        assert!(blocks(&screen), "{case}");
                        false
                    } else {
                        blocks(&screen)
                    };
                    if read_wait(Some(rule), &varied).is_some() != expected {
                        wrong.push(format!("{case} in {file}, expected wait = {expected}"));
                    }
                }
            }
        }
    }
    assert!(losses.is_empty(), "untested variants: {losses:?}");
    assert!(applied.iter().all(|&n| n > 0));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
