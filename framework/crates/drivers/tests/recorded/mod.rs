//! Screens recorded from the CLIs, as the readers see them. The folder a recording is in says whose it
//! is, so two CLIs may have recordings of the same name. A recorded screen keeps its width (`cols`),
//! its rows' text (`cells`, a string or one string per cell), the characters of each row drawn bold,
//! dim, inverse, or coloured (each a list of start and end indexes), and the cursor where it shows
//! one. Or it keeps the terminal's size (`cols`, `rows`) and the `output` that draws it over the
//! screen before it.
//!
//! A screen in `cases/input` may also say what the tests of every CLI expect of it: `wait`, whether
//! it waits for the person or for what; `controls`, whether it shows a dialog control; `shown`, the
//! line its message box shows where that is not what was typed; and `learns_box`, on a one-row draft
//! that a box is learned from.
#![allow(dead_code, reason = "each user reads some of the recordings")]

use std::path::{Path, PathBuf};

use facade_screen::{Screen, ScreenView, VisibleCell};
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

/// Whether this build has the CLIs for tests.
pub const TEST_BUILD: bool = cfg!(any(debug_assertions, feature = "perf"));

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// Each CLI of this build, by name, and the folder of its recordings.
pub fn cases() -> Vec<(String, PathBuf)> {
    cases_in(root())
}

/// The same for a crate in `root`.
pub fn cases_in(root: &Path) -> Vec<(String, PathBuf)> {
    let mut found: Vec<_> = std::fs::read_dir(root.join("src"))
        .unwrap()
        .map(|entry| entry.unwrap())
        .map(|entry| (entry.file_name().into_string().unwrap(), entry.path()))
        .filter(|(cli, folder)| {
            let rule = folder.join(format!("{cli}.json"));
            rule.is_file() && (TEST_BUILD || read_json(&rule)["catalog"]["test_only"] != true)
        })
        .map(|(cli, _)| {
            let recordings = root.join("tests/cases").join(&cli);
            (cli, recordings)
        })
        .collect();
    found.sort();
    found
}

/// The recording of `cli` at `path` in the CLI's folder of `cases`, such as `state/muse.json`.
pub fn case(cli: &str, path: &str) -> PathBuf {
    let file = root().join("tests/cases").join(cli).join(path);
    assert!(file.is_file(), "{cli} has no {path}");
    file
}

/// The files of `folder` in name order, none where there is no such folder.
pub fn files(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten();
    let mut files: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();
    files.sort();
    files
}

/// The JSON files of `folder` in name order.
pub fn json_files(folder: &Path) -> Vec<PathBuf> {
    let mut files = files(folder);
    files.retain(|path| path.extension().is_some_and(|ext| ext == "json"));
    files
}

pub fn read_json(path: &Path) -> Value {
    let file = path.display();
    let bytes = std::fs::read(path).unwrap_or_else(|err| panic!("{file}: {err}"));
    serde_json::from_slice(&bytes).unwrap_or_else(|err| panic!("{file}: {err}"))
}

/// The screens recorded in `cases/<folder>/<name>.json` of `cli`.
pub fn screens(cli: &str, folder: &str, name: &str) -> Vec<Value> {
    entries(&case(cli, &format!("{folder}/{name}.json")))
}

/// The entries of the recording at `path`: a list, or the one dialog of a file in `dialogs`.
pub fn entries(path: &Path) -> Vec<Value> {
    let dialog = path
        .parent()
        .is_some_and(|folder| folder.ends_with("dialogs"));
    match read_json(path) {
        Value::Array(entries) if !dialog && !entries.is_empty() => entries,
        entry @ Value::Object(_) if dialog => vec![entry],
        _ if dialog => panic!("{}: expected one dialog", path.display()),
        _ => panic!("{}: expected a list of screens", path.display()),
    }
}

/// Each entry of the recording at `path`, with its screen. The `output` of one entry goes on in the
/// terminal of the one before it.
pub fn replay(path: &Path) -> Vec<(Value, ScreenView)> {
    let file = path.display();
    let mut terminal: Option<Screen> = None;
    let views = entries(path).into_iter().map(|entry| {
        let label = &entry["label"];
        let view = if let Some(output) = entry["output"].as_str() {
            let side = |side: &str| {
                let size = entry[side]
                    .as_u64()
                    .and_then(|size| u16::try_from(size).ok());
                size.filter(|size| *size > 0)
                    .unwrap_or_else(|| panic!("{file} {label}: no {side}"))
            };
            let (cols, rows) = (side("cols"), side("rows"));
            let screen = terminal.get_or_insert_with(|| Screen::new(cols, rows, 0));
            assert!(!output.is_empty(), "{file} {label}: no output");
            screen.feed(output.as_bytes());
            assert!(
                screen.output_frame_complete(),
                "{file} {label}: incomplete final frame"
            );
            let view = screen.view();
            assert_eq!(
                (view.cols, view.rows.len()),
                (cols.into(), rows.into()),
                "{file} {label}: another size than the entry before it"
            );
            view
        } else if entry["rows"].is_array() {
            view_of(&entry)
        } else {
            panic!("{file} {label}: an entry with no screen");
        };
        (entry, view)
    });
    views.collect()
}

/// Whether a recorded screen waits for the person. `wait` says it where `expect`, which is what an
/// earlier reader made of the input, does not: true, false, or what it waits for.
pub fn waits(screen: &Value) -> bool {
    match &screen["wait"] {
        Value::Null => screen["expect"] == "interaction",
        wait => *wait != false,
    }
}

/// Whether character `index` of a row lies in one of `ranges`, each a start and an end index.
fn within(ranges: &Value, index: usize) -> bool {
    ranges.as_array().is_some_and(|ranges| {
        ranges.iter().any(|range| {
            range[0].as_u64().is_some_and(|start| index as u64 >= start)
                && range[1].as_u64().is_some_and(|end| (index as u64) < end)
        })
    })
}

/// The view of a recorded screen: each row's characters at their columns, padded to the screen's
/// width.
pub fn view_of(screen: &Value) -> ScreenView {
    let cols = screen["cols"].as_u64().unwrap() as usize;
    let rows: Vec<Vec<VisibleCell>> = screen["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let chars: Vec<String> = match &row["cells"] {
                Value::String(text) => text.chars().map(|c| c.to_string()).collect(),
                Value::Array(cells) => cells
                    .iter()
                    .map(|cell| cell.as_str().unwrap_or(" ").to_string())
                    .collect(),
                _ => Vec::new(),
            };
            let (mut cells, mut column, mut index) = (Vec::new(), 0, 0);
            while index < chars.len() || column < cols {
                let text = chars.get(index).cloned().unwrap_or_else(|| " ".into());
                let width = UnicodeWidthStr::width(text.as_str()).max(1);
                cells.push(VisibleCell::new(
                    &text,
                    column,
                    within(&row["bold"], index),
                    within(&row["dim"], index),
                    within(&row["inverse"], index),
                    within(&row["colored"], index),
                ));
                column += width;
                index += 1;
            }
            cells
        })
        .collect();
    let cursor = &screen["cursor"];
    let cursor = (
        cursor["x"].as_u64().unwrap_or(0) as usize,
        cursor["y"].as_u64().unwrap_or(0) as usize,
    );
    let continues = vec![false; rows.len()];
    ScreenView {
        rows,
        cols,
        continues,
        cursor,
        cursor_visible: screen["cursor_hidden"] != true,
        synchronized_update: false,
    }
}
