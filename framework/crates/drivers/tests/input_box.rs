//! MSG-34, MSG-60, MSG-61. Tests how the kernel learns and reads input boxes. The recordings also
//! show whether the readers' shared limits work across CLIs.

use facade_drivers::test_support::recorded;
use facade_drivers::test_support::recorded::view_of;
use facade_kernel::interface::catalog::Cli;
use facade_kernel::interface::input_box::{
    Landing, MESSAGE_RUN_LENGTH, Shape, new_symbol, plain_landing, visible,
};
use facade_kernel::interface::reading::{BOTTOM_ROWS, Frame, narrow_selector, read_wait};
use facade_screen::Screen;
use regex::bytes::Regex;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

const SYMBOL: &str = "📨";

/// The text's rows in a terminal of this width and as many rows, the cursor hidden.
fn screen(cols: u16, text: &str, more: &str) -> Frame {
    let rows = text.split('\n').count() as u16;
    let mut screen = Screen::new(cols, rows, 0);
    screen.feed(text.replace('\n', "\r\n").as_bytes());
    screen.feed(b"\x1b[?25l");
    screen.feed(more.as_bytes());
    screen.view().into()
}

/// The same with the cursor shown at this row and column.
fn at(cols: u16, text: &str, (row, column): (usize, usize)) -> Frame {
    screen(
        cols,
        text,
        &format!("\x1b[{};{}H\x1b[?25h", row + 1, column + 1),
    )
}

/// The column right after the last cell that is not blank in this row.
fn end_of(view: &Frame, row: usize) -> usize {
    view.rows[row]
        .iter()
        .rfind(|cell| !cell.text().trim().is_empty())
        .map_or(0, |cell| {
            cell.column + cell.text().chars().count().max(1) * width(cell.text())
        })
}

fn width(text: &str) -> usize {
    if text.chars().any(|c| c as u32 >= 0x1100) {
        2
    } else {
        1
    }
}

/// The symbol at row and cell, shown in `first` after `before`, with the cursor right after it.
fn learned(cols: u16, before: &str, first: &str) -> (Frame, (usize, usize), Shape) {
    let old = screen(cols, before, "");
    let plain = screen(cols, first, "");
    let (row, cell) = new_symbol(&old, &plain, SYMBOL).expect("the symbol shows");
    let column = plain.rows[row][cell].column + 2;
    let now = at(cols, first, (row, column));
    assert_eq!(new_symbol(&old, &now, SYMBOL), Some((row, cell)));
    let shape = Shape::learn(&now, row, cell);
    (now, (row, cell), shape)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Example {
    recording: String,
    text: String,
    before: String,
    first: String,
    now: String,
    incomplete: Option<String>,
    still: Option<String>,
    newline: Option<String>,
    after: Option<String>,
    /// Whether the box shows a marker in place of the text.
    #[serde(default)]
    folded: bool,
}

/// Whether `screen` shows part of `text`: 16 characters in a row, or all of a shorter one.
fn shows(screen: &str, text: &str) -> bool {
    let screen: String = visible(screen).collect();
    let text: Vec<char> = visible(text).collect();
    let mut parts = text.windows(text.len().min(16));
    parts.any(|part| screen.contains(&part.iter().collect::<String>()))
}

fn columns(recording: &str) -> u16 {
    let size = recording
        .split(|c: char| c.is_whitespace() || c == ',')
        .find(|word| word.contains('×'))
        .expect("the size");
    size.split('×').next().unwrap().parse().unwrap()
}

/// The frame with the cursor where typing leaves it: after the lowest row that ends like the
/// message, else after the symbol's row.
fn typed(cols: u16, frame: &str, text: &str) -> Frame {
    let plain = screen(cols, frame, "");
    let tail: String = visible(text)
        .rev()
        .take(2)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let rows: Vec<String> = plain
        .rows
        .iter()
        .map(|cells| visible(&cells.iter().map(|c| c.text()).collect::<String>()).collect())
        .collect();
    let row = rows
        .iter()
        .rposition(|row| row.ends_with(&tail))
        .or_else(|| rows.iter().rposition(|row| row.contains(SYMBOL)))
        .expect("the message shows");
    let column = end_of(&plain, row);
    at(cols, frame, (row, column))
}

#[test]
fn msg_34_recorded_boxes_across_wraps_folds_and_scrolling() {
    let mut cases: Vec<Example> = Vec::new();
    for (_, folder) in recorded::cases() {
        let file = folder.join("input_box.json");
        if file.is_file() {
            let recorded: Vec<Example> =
                serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
            cases.extend(recorded);
        }
    }
    assert!(cases.len() >= 18, "{} recordings", cases.len());
    for case in cases {
        let source = &case.recording;
        assert_eq!(
            shows(&case.now, &case.text),
            !case.folded,
            "{source}: `text` is the message on the screen `now`, shown unless `folded`"
        );
        let cols = columns(source);
        let (first, spot, shape) = learned(cols, &case.before, &case.first);
        // The cursor stood where the symbol went in.
        let old = at(
            cols,
            &case.before,
            (spot.0, first.rows[spot.0][spot.1].column),
        );
        assert_eq!(
            plain_landing(&old, &first, spot, false),
            Landing::Empty,
            "{source}"
        );
        assert_eq!(shape.landing(&first, spot), Landing::Empty, "{source}");
        assert!(
            !shape.cleared(&first, &case.text, None),
            "{source}: the symbol alone"
        );
        let now = typed(cols, &case.now, &case.text);
        assert!(
            !shape.cleared(&now, &case.text, None),
            "{source}: the message stands in the box"
        );
        if let Some(part) = &case.incomplete {
            assert!(
                !shape.cleared(&typed(cols, part, &case.text), &case.text, None),
                "{source}"
            );
        }
        for kept in [&case.still, &case.newline].into_iter().flatten() {
            assert!(
                !shape.cleared(&screen(cols, kept, ""), &case.text, None),
                "{source}"
            );
        }
        if let Some(after) = &case.after {
            assert!(
                shape.cleared(&screen(cols, after, ""), &case.text, None),
                "{source}"
            );
        }
    }
}

/// What the person typed into the drafts the recordings name.
const TYPED: [(&str, &str); 6] = [
    ("draft-short", "hello from facade"),
    (
        "draft-chinese",
        "这是一段测试输入框读法的中文草稿，只打字不发送，录完就删掉谢谢。",
    ),
    (
        "unsent-draft",
        "draft 草稿: this unsent text stays in the input box and must never read as empty; \
         这一行故意写长，在 120 列的终端里会换到第二行。",
    ),
    (
        "draft-wrapped",
        "The quick brown fox jumps over the lazy dog. The quick brown fox jumps over the lazy \
         dog. The quick brown fox jumps over the lazy dog. The quick brown fox jumps over the \
         lazy dog. The quick brown fox jumps over.",
    ),
    (
        "draft-multiline",
        "line one of the draft line two of the draft line three of the draft",
    ),
    ("draft", "hello draft"),
];

/// Screens of an empty input.
const EMPTY: [&str; 5] = [
    "started",
    "empty-after-answer",
    "answered",
    "cleared",
    "ready",
];

/// Drafts one row high, that a box is learned from.
const ONE_ROW: [&str; 2] = ["draft-short", "draft-chinese"];

fn kind(screen: &Value) -> &str {
    screen["label"].as_str().unwrap().split('/').nth(1).unwrap()
}

fn typed_text(kind: &str) -> Option<&'static str> {
    TYPED
        .iter()
        .find(|(name, _)| *name == kind)
        .map(|(_, text)| *text)
}

/// The box learned from an empty input and a one-row draft of the terminal's, if any pair
/// shows one.
fn box_of(screens: &[&Value]) -> Option<Shape> {
    let empty = screens
        .iter()
        .filter(|screen| EMPTY.contains(&kind(screen)) && screen["expect"] != "interaction");
    empty.into_iter().find_map(|empty| {
        screens
            .iter()
            .filter(|screen| ONE_ROW.contains(&kind(screen)))
            .find_map(|draft| Shape::typed(&view_of(empty).into(), &view_of(draft).into()))
    })
}

fn read(shape: &Shape, screen: &Value) -> Option<String> {
    shape
        .card_line(&view_of(screen).into())
        .map(|(text, cut)| match cut {
            true => format!("…{text}"),
            false => text,
        })
}

#[derive(Default)]
struct Count {
    right: usize,
    wrong: usize,
    none: usize,
    drafts: usize,
    drafts_read: usize,
    empty: usize,
    empty_read: usize,
}

/// MSG-60, MSG-61. No terminal learns a box that reads its one-row drafts other than as typed;
/// those whose one-row drafts say `learns_box` learn one, which reads every draft as typed and every
/// empty input as nothing. Where the box shows something other than what the person typed, such as
/// a paste's placeholder, the screen's `shown` is that line, or null where it reads as nothing.
///
/// Qoder's box changes with a status and a hidden cursor, Pi's has no left text, and the other
/// terminals' recordings hold no one-row draft or none with an empty input that shows the same
/// screen. Grok's hint after a command, drawn in a color while the cursor shows past the left text,
/// is read with the line. Kiro CLI draws its paste marker in a color with the cursor hidden, as a
/// hint, so that line reads as nothing.
#[test]
fn msg_60_61_the_recorded_screens_read_as_typed_in_a_learned_box() {
    let mut counts: BTreeMap<String, Count> = BTreeMap::new();
    let (mut learned_groups, mut expected_groups) = (Vec::new(), Vec::new());
    for (cli, folder) in recorded::cases() {
        let files = recorded::json_files(&folder.join("input")).into_iter();
        let platforms = files.filter(|path| path.to_str().unwrap().ends_with("-platforms.json"));
        let screens: Vec<Value> = platforms
            .flat_map(|path| recorded::entries(&path))
            .collect();
        if screens.is_empty() {
            continue;
        }
        let mut groups: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
        for screen in &screens {
            let group = screen["label"].as_str().unwrap().split('/').next().unwrap();
            groups.entry(group).or_default().push(screen);
        }
        let count = counts.entry(cli.clone()).or_default();
        for (group, screens) in groups {
            if screens.iter().any(|screen| screen["learns_box"] == true) {
                expected_groups.push(group.to_owned());
            }
            let Some(shape) = box_of(&screens) else {
                count.none += 1;
                println!("BOX\t{cli}\t{group}\tnone");
                continue;
            };
            learned_groups.push(group.to_owned());
            let right = screens
                .iter()
                .filter(|screen| ONE_ROW.contains(&kind(screen)))
                .all(|screen| read(&shape, screen).as_deref() == typed_text(kind(screen)));
            if right {
                count.right += 1;
            } else {
                count.wrong += 1;
            }
            println!(
                "BOX\t{cli}\t{group}\t{}\tleft {:?}\tabove {:?}\tbelow {:?}",
                if right { "right" } else { "wrong" },
                shape.left,
                shape.above.chars().take(30).collect::<String>(),
                shape.below.chars().take(40).collect::<String>(),
            );
            for screen in screens {
                let read = read(&shape, screen);
                let shown = screen.get("shown").map(Value::as_str);
                let mark = match shown.or(typed_text(kind(screen)).map(Some)) {
                    Some(text) => {
                        count.drafts += 1;
                        let same = read.as_deref() == text;
                        count.drafts_read += usize::from(same);
                        if same { "as typed" } else { "OTHER" }
                    }
                    None if EMPTY.contains(&kind(screen)) && screen["expect"] != "interaction" => {
                        count.empty += 1;
                        count.empty_read += usize::from(read.is_some());
                        if read.is_some() {
                            "EMPTY READ"
                        } else {
                            "empty"
                        }
                    }
                    None => "",
                };
                println!("CARD\t{cli}\t{group}\t{}\t{mark}\t{read:?}", kind(screen));
            }
        }
    }
    for (cli, count) in &counts {
        println!(
            "SUM\t{cli}\tboxes right {} wrong {} none {}\tdrafts as typed {}/{}\tempty read {}/{}",
            count.right,
            count.wrong,
            count.none,
            count.drafts_read,
            count.drafts,
            count.empty_read,
            count.empty
        );
    }
    let wrong: Vec<&str> = counts
        .iter()
        .filter(|(_, count)| count.wrong > 0)
        .map(|(cli, _)| cli.as_str())
        .collect();
    assert!(wrong.is_empty(), "boxes learned wrong: {wrong:?}");
    assert!(!learned_groups.is_empty());
    assert_eq!(learned_groups, expected_groups);
    for (cli, count) in counts {
        assert_eq!(
            count.drafts_read, count.drafts,
            "{cli}: drafts read otherwise"
        );
        assert_eq!(count.empty_read, 0, "{cli}: empty inputs read as text");
    }
}

/// `cases/terminals.json`: what a CLI's raw recordings, its `.log` and `.vt` files, do not say
/// themselves.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Terminals {
    /// Text that only the CLI's start page shows, where that page has its input higher on the screen
    /// than the limit. A first box may stand there.
    start_page: Option<String>,
    /// The terminal of each raw recording, by its path in `cases`.
    recordings: BTreeMap<String, Terminal>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Terminal {
    cols: u16,
    rows: u16,
    /// Whether the CLI ran on Windows, where its rule may read some widths otherwise.
    #[serde(default)]
    windows: bool,
}

/// What is measured, and which recorded screens come closest to its limit.
///
/// Between two recorded screens of one terminal, the rows beside an empty input are least alike in
/// Antigravity CLI, 66 percent, where `MATCH_PERCENT` asks for 50: 16 to spare. This is not measured
/// here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Measure {
    /// The row below an empty input, counting rows up from the last with text. It is the fifth in
    /// Codex, in a narrow window where its footer wraps, and in Devin: 1 to spare. OpenCode's start
    /// page has its box higher, where a message goes in as into a first box, which may stand
    /// anywhere. In most CLIs the input and what is under it take four rows, so the upper two can
    /// show the end of an answer.
    BoxRow,
    /// The row a dialog's hint shows in, counting rows with text from the lowest. OpenCode draws one
    /// in the sixth: none to spare.
    HintRow,
    /// Characters in a row that the input shares with a message that went. The hints of Codex and
    /// Kiro CLI share 2 with one: 5 to spare. A hint can share more with another message.
    RunLeft,
}

impl Measure {
    const ALL: [Measure; 3] = [Measure::BoxRow, Measure::HintRow, Measure::RunLeft];

    /// The most that the readers take.
    fn limit(self) -> usize {
        match self {
            Measure::BoxRow | Measure::HintRow => BOTTOM_ROWS,
            Measure::RunLeft => MESSAGE_RUN_LENGTH - 1,
        }
    }
}

/// The largest of each measure for one CLI, with where it shows, and what is over its limit.
#[derive(Default)]
struct Measured {
    start_page: Option<String>,
    start_page_shown: bool,
    largest: BTreeMap<Measure, (usize, String)>,
    over: Vec<String>,
}

impl Measured {
    fn take(&mut self, measure: Measure, value: usize, place: &str, limited: bool) {
        if limited && value > measure.limit() {
            let limit = measure.limit();
            self.over
                .push(format!("{place}: {measure:?} {value}, over {limit}"));
        }
        let largest = self.largest.entry(measure).or_default();
        if largest.1.is_empty() || value > largest.0 {
            *largest = (value, place.to_owned());
        }
    }

    /// Measures a frame's hints, where it is a dialog. `asks` says that the recording is of a
    /// dialog; any other frame counts as one where it reads as a wait.
    fn frame(&mut self, cli: &Cli, frame: &Frame, asks: bool, place: &str) {
        let dialogs = &cli.profile().reading.dialogs;
        let texts: Vec<&str> = with_text(frame).map(|row| frame.line(row).trim()).collect();
        // List controls count anywhere on the screen.
        let listed = texts.iter().any(|text| dialogs.lists.is_match(text));
        let hint = texts
            .iter()
            .position(|text| dialogs.controls.is_match(text) || dialogs.notices.is_match(text));
        if let Some(under) = hint
            && !listed
            && (asks || read_wait(cli, frame).is_some())
        {
            self.take(Measure::HintRow, under + 1, place, true);
        }
    }

    /// Measures how high the row below an input on `row` stands.
    fn box_row(&mut self, frame: &Frame, row: usize, place: &str) {
        let last = with_text(frame).next().unwrap_or(0);
        let start_page = (self.start_page.as_deref())
            .is_some_and(|text| with_text(frame).any(|row| frame.line(row).contains(text)));
        self.start_page_shown |= start_page;
        let below = (last + 1).saturating_sub(row + 1);
        self.take(Measure::BoxRow, below, place, !start_page);
    }
}

/// The rows with text, the lowest first.
fn with_text(frame: &Frame) -> impl Iterator<Item = usize> {
    (0..frame.rows.len())
        .rev()
        .filter(|&row| !frame.line(row).trim().is_empty())
}

/// The most characters in a row that two texts share, whitespace left out.
fn shared_run(a: &str, b: &str) -> usize {
    let [a, b] = [a, b].map(|text| visible(text).collect::<Vec<_>>());
    let mut longest = 0;
    let mut above = vec![0; b.len() + 1];
    for x in &a {
        let mut runs = vec![0; b.len() + 1];
        for (at, y) in b.iter().enumerate() {
            if x == y {
                runs[at + 1] = above[at] + 1;
                longest = longest.max(runs[at + 1]);
            }
        }
        above = runs;
    }
    longest
}

/// The screens and terminal output of the JSON recording at `path`.
fn measure_screens(measured: &mut Measured, cli: &Cli, name: &str, path: &Path) {
    for (entry, view) in recorded::replay(path) {
        let label = entry["label"].as_str().unwrap_or("");
        let place = format!("{name} {label}");
        let expect = entry["expect"].as_str().unwrap_or("");
        let asks =
            entry["hold"] == true || recorded::waits(&entry) || expect.starts_with("blocked:");
        let frame = Frame::from(view);
        measured.frame(cli, &frame, asks, &place);
        let kind = label.split('/').nth(1).unwrap_or("");
        let empty = expect == "usable" || !asks && EMPTY.contains(&kind);
        if empty && entry["cursor"]["y"].is_u64() {
            measured.box_row(&frame, frame.cursor.1, &place);
        }
    }
}

/// What a terminal recording holds, in order.
enum Record<'a> {
    Output(&'a [u8]),
    Resize(u16, u16),
    SyncEnd,
}

/// The records of a daemon screen log, or a terminal's output cut before each escape. A record
/// ends where the next one starts, as some recordings had names replaced after their lengths were
/// written.
fn records(data: &[u8]) -> Vec<Record<'_>> {
    const HEADER: &[u8] = b"facade screen log";
    if !data.starts_with(HEADER) {
        let mut cuts: Vec<usize> = (1..data.len()).filter(|&at| data[at] == 0x1b).collect();
        cuts.insert(0, 0);
        cuts.push(data.len());
        let output = |cut: &[usize]| Record::Output(&data[cut[0]..cut[1]]);
        return cuts.windows(2).map(output).collect();
    }
    let head = Regex::new(r"(?-u)\n(?:output \d+|resize (\d+) (\d+)|sync_end)(?:\n|$)").unwrap();
    let number = |bytes: &[u8]| std::str::from_utf8(bytes).unwrap().parse().unwrap();
    let mut records = Vec::new();
    let mut at = HEADER.len();
    while let Some(found) = head.captures_at(data, at) {
        let whole = found.get(0).unwrap();
        if whole.as_bytes().starts_with(b"\noutput") {
            let next = head.find_at(data, whole.end());
            at = next.map_or(data.len(), |next| next.start());
            records.push(Record::Output(&data[whole.end()..at]));
            continue;
        }
        records.push(match (found.get(1), found.get(2)) {
            (Some(cols), Some(rows)) => {
                Record::Resize(number(cols.as_bytes()), number(rows.as_bytes()))
            }
            _ => Record::SyncEnd,
        });
        // The line feed that ends this record starts the next one's head.
        at = whole.end() - 1;
    }
    records
}

/// Replays terminal output, and measures each frame that shows other text than those before it.
fn measure_output(
    measured: &mut Measured,
    cli: &Cli,
    name: &str,
    terminal: &Terminal,
    data: &[u8],
) {
    let (cols, rows) = (terminal.cols, terminal.rows);
    let to_row = Regex::new(r"(?-u)\x1b\[(\d+)(?:;\d+)?H").unwrap();
    let lowest = to_row.captures_iter(data).map(|to| {
        let row = std::str::from_utf8(to.get(1).unwrap().as_bytes()).unwrap();
        row.parse::<u16>().unwrap()
    });
    assert!(
        lowest.max().unwrap_or(0) <= rows,
        "{name} is from a terminal of more than {rows} rows"
    );
    let mut screen = Screen::new(cols, rows, 0);
    screen.set_narrow_selector(terminal.windows && narrow_selector(cli));
    let mut seen = HashSet::new();
    let mut before: Option<Frame> = None;
    let mut stored: Option<Shape> = None;
    // A symbol can be new only in a frame that output wrote one for.
    let mut written = false;
    for (at, record) in records(data).into_iter().enumerate() {
        match record {
            Record::Output(bytes) => {
                written |= bytes
                    .windows(SYMBOL.len())
                    .any(|at| at == SYMBOL.as_bytes());
                screen.feed(bytes);
            }
            Record::Resize(cols, rows) => screen.resize(cols, rows),
            Record::SyncEnd => drop(screen.end_synchronized_update()),
        }
        if !screen.output_frame_complete() {
            continue;
        }
        let frame = Frame::from(screen.view());
        let place = format!("{name} record {at}");
        if seen.insert(frame.lines().to_vec()) {
            measured.frame(cli, &frame, false, &place);
        }
        let symbol = before.as_ref().filter(|_| written).and_then(|before| {
            let spot = new_symbol(before, &frame, SYMBOL)?;
            let shown = stored.as_ref().filter(|shape| shape.find(&frame).is_some());
            let landing = match shown {
                Some(shape) => shape.landing(&frame, spot),
                None => plain_landing(before, &frame, spot, stored.is_some()),
            };
            (landing == Landing::Empty).then_some(spot)
        });
        if let Some((row, cell)) = symbol {
            measured.box_row(&frame, row, &place);
            stored = Some(Shape::learn(&frame, row, cell));
        }
        before = Some(frame);
        written = false;
    }
}

/// The boxes of `input_box.json`: where each stands, and what it shows of its message after
/// that went.
fn measure_boxes(measured: &mut Measured, examples: Vec<Value>) {
    for example in examples {
        let recording = example["recording"].as_str().unwrap();
        let place = format!("input_box.json {recording}");
        let (before, _) = recording.split_once('×').expect("the size");
        let digits = before.rfind(|c: char| !c.is_ascii_digit());
        let cols = before[digits.map_or(0, |at| at + 1)..].parse().unwrap();
        let frame = |text: &Value| {
            let text = text.as_str()?;
            let mut screen = Screen::new(cols, text.split('\n').count() as u16, 0);
            screen.feed(text.replace('\n', "\r\n").as_bytes());
            Some(Frame::from(screen.view()))
        };
        let first = frame(&example["first"]).unwrap();
        let (row, cell) = new_symbol(&frame(&example["before"]).unwrap(), &first, SYMBOL).unwrap();
        measured.box_row(&first, row, &place);
        if let Some(after) = frame(&example["after"]) {
            let shape = Shape::learn(&first, row, cell);
            let site = shape.find(&after).expect("the box after the message went");
            let left = shared_run(
                &shape.text(&after, &site),
                example["text"].as_str().unwrap(),
            );
            measured.take(Measure::RunLeft, left, &place, true);
        }
    }
}

/// MSG-33, MSG-35, MSG-59. What the readers' limits (`reading` in the kernel) must cover, measured
/// on every recording in `tests/cases/<cli>/`: each distance and length is within its limit, so a
/// CLI that needs more fails on its own recordings. Run with `--nocapture`, the test prints the
/// largest of each per CLI and where it shows.
#[test]
fn every_recording_stays_within_the_readers_limits() {
    let mut over = Vec::new();
    let mut found = HashSet::new();
    for (name, folder) in recorded::cases() {
        let cli = facade_drivers::catalog().get(&name).unwrap().unwrap();
        let file = folder.join("terminals.json");
        let mut terminals = match file.is_file() {
            true => serde_json::from_value(recorded::read_json(&file))
                .unwrap_or_else(|err| panic!("{}: {err}", file.display())),
            false => Terminals::default(),
        };
        let mut measured = Measured {
            start_page: terminals.start_page.take(),
            ..Measured::default()
        };
        for kind in ["agent", "dialogs", "input", "state"] {
            for path in recorded::files(&folder.join(kind)) {
                let file = path.file_name().unwrap().to_str().unwrap();
                match path.extension().and_then(|extension| extension.to_str()) {
                    Some("json") => measure_screens(&mut measured, cli, file, &path),
                    Some("log" | "vt") => {
                        let at = format!("{kind}/{file}");
                        let terminal = terminals.recordings.remove(&at).unwrap_or_else(|| {
                            panic!("{name}: give the terminal of {at} in cases/terminals.json")
                        });
                        let data = std::fs::read(&path).unwrap();
                        measure_output(&mut measured, cli, file, &terminal, &data);
                    }
                    // The text of a message that a recording beside it shows.
                    Some("txt") => {}
                    _ => panic!("{}: no kind of recording", path.display()),
                }
            }
        }
        let gone: Vec<_> = terminals.recordings.keys().collect();
        assert!(gone.is_empty(), "{name}: terminals.json names {gone:?}");
        assert_eq!(
            measured.start_page.is_some(),
            measured.start_page_shown,
            "{name}: no recording shows the start page"
        );
        let boxes = folder.join("input_box.json");
        if boxes.is_file() {
            measure_boxes(&mut measured, recorded::entries(&boxes));
        }
        for (measure, (value, place)) in &measured.largest {
            println!("{name}\t{measure:?}\t{value}\t{}\t{place}", measure.limit());
            found.insert(*measure as usize);
        }
        over.extend(measured.over.iter().map(|line| format!("{name}: {line}")));
    }
    assert!(over.is_empty(), "over the limits:\n{}", over.join("\n"));
    assert_eq!(found.len(), Measure::ALL.len(), "each measure is taken");
}
