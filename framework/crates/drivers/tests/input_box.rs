//! MSG-29, MSG-33, MSG-34. The input box learned from the message symbol, on recorded and composed
//! screens. The recordings are contiguous excerpts of complete frames; their names give the
//! program, version, terminal size and output record numbers. Temporary paths and usage figures
//! have been replaced.

mod recorded;

use facade_kernel::input_box::{
    Content, Landing, Shape, Site, new_symbol, plain_landing, restored, visible,
};
use facade_kernel::reading::Frame;
use facade_screen::Screen;
use serde::Deserialize;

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

const RULE: &str = "────────────────────────────────────────";

/// An input box between two rules.
fn ruled(above: &[&str], input: &str, below: &[&str]) -> String {
    let mut rows: Vec<String> = above.iter().map(|s| (*s).to_owned()).collect();
    rows.push(RULE.to_owned());
    rows.extend(input.split('\n').map(str::to_owned));
    rows.push(RULE.to_owned());
    rows.extend(below.iter().map(|s| (*s).to_owned()));
    rows.join("\n")
}

#[test]
fn msg_33_the_box_is_found_after_output_moves_it_down() {
    let before = ruled(
        &["Claude Code", ""],
        "❯ ",
        &["  ? for shortcuts", "", "", "", ""],
    );
    let first = ruled(
        &["Claude Code", ""],
        "❯ 📨",
        &["  ? for shortcuts", "", "", "", ""],
    );
    let (_, _, shape) = learned(40, &before, &first);
    assert_eq!(shape.left, "❯ ");
    let later = ruled(
        &["Claude Code", "", "⏺ one", "⏺ two", "⏺ three"],
        "❯ ",
        &["  ? for shortcuts"],
    );
    let view = screen(40, &later, "");
    assert_eq!(shape.find(&view), Some(Site { first: 6, below: 7 }));
    assert_eq!(
        shape.content(&view, &Site { first: 6, below: 7 }),
        Content::Empty
    );
}

#[test]
fn msg_33_a_box_on_the_last_row_has_a_blank_row_below_it() {
    let before = "status · auto · ◔ 1%\n\n› \n";
    let first = "status · auto · ◔ 1%\n\n› 📨\n";
    let (now, spot, shape) = learned(40, before, first);
    assert_eq!((shape.above.as_str(), shape.below.as_str()), ("", ""));
    assert_eq!(shape.landing(&now, spot), Landing::Empty);
    let later = screen(
        40,
        "⠋ Thinking (3s)\nstatus · auto · ◔ 2%\n\n› fix it\n",
        "",
    );
    let site = shape.find(&later).expect("the box");
    assert_eq!(site, Site { first: 3, below: 4 });
    assert_eq!(shape.text(&later, &site), "fix it");
}

/// MSG-33. A box learned over a blank row ends at the nearest blank row under it: the footer
/// under that row is not in the box, which reads empty, and a symbol landing in it is alone.
#[test]
fn msg_33_a_footer_under_the_blank_row_below_a_box_is_not_in_it() {
    let before = format!("fakecli\n\n{RULE}\n› \n\n  test-model default · /work");
    let first = format!("fakecli\n\n{RULE}\n› 📨\n\n  test-model default · /work");
    let (now, spot, shape) = learned(40, &before, &first);
    assert_eq!(shape.below, "");
    assert_eq!(shape.find(&now), Some(Site { first: 3, below: 4 }));
    assert_eq!(shape.landing(&now, spot), Landing::Empty);
    let later = screen(40, &before, "");
    let site = shape.find(&later).expect("the box");
    assert_eq!(shape.content(&later, &site), Content::Empty);
}

/// MSG-29, MSG-33. OpenCode draws the left border on every row of the box, including the top and
/// bottom edges. Blank lines anywhere in the draft, even several at the end, belong to the same
/// box.
#[test]
fn msg_33_empty_lines_do_not_end_a_box_with_a_border_on_every_row() {
    let draw = |text: &str| {
        let above = ["  ┃  sent before", "", "  ┃"].map(str::to_owned);
        let below = ["  ┃", "  ┃  Build", "  ╹▀▀▀▀"].map(str::to_owned);
        let text = text.split('\n').map(|line| format!("  ┃  {line}"));
        let rows: Vec<String> = above.into_iter().chain(text).chain(below).collect();
        rows.join("\n")
    };
    let (_, _, shape) = learned(40, &draw(""), &draw("📨"));
    let empty = at(40, &draw(""), (3, 5));
    let site = Site { first: 3, below: 4 };
    assert_eq!(shape.find(&empty), Some(site.clone()));
    assert_eq!(shape.content(&empty, &site), Content::Empty);
    for draft in [
        "one",
        "one\n\ntwo",
        "one\n\n",
        "\n\none",
        "\n\n",
        "one\n\ntwo\n\n\n",
    ] {
        let rows = draft.split('\n').count();
        let last = draft.rsplit('\n').next().unwrap();
        let view = at(40, &draw(draft), (2 + rows, 5 + last.len()));
        let site = shape.find(&view).expect("the box");
        assert_eq!((site.first, site.below), (3, 3 + rows), "{draft:?}");
        assert_eq!(shape.text(&view, &site), draft.trim_end(), "{draft:?}");
        assert_eq!(shape.content(&view, &site), Content::Text, "{draft:?}");
    }
}

#[test]
fn msg_33_a_ticking_timer_and_a_narrower_window_keep_the_box() {
    let wide = "═".repeat(60);
    let before = format!("── ⠋ Working 3s {wide}\n\n{wide}\nmodel · high");
    let first = format!("── ⠋ Working 3s {wide}\n📨\n{wide}\nmodel · high");
    let (_, _, shape) = learned(80, &before, &first);
    assert_eq!(shape.left, "");
    let half = "═".repeat(30);
    let ticked = screen(
        80,
        &format!("── ⠙ Working 4s {half}\nfix it\n{half}\nmodel · high"),
        "",
    );
    assert_eq!(shape.find(&ticked), Some(Site { first: 1, below: 2 }));
    let narrow = "═".repeat(12);
    let lost = screen(
        80,
        &format!("── ⠙ Working 4s {narrow}\nfix it\n{narrow}\nmodel · high"),
        "",
    );
    assert_eq!(
        shape.find(&lost),
        None,
        "a third of the edge rows is too little"
    );
}

#[test]
fn msg_29_a_draft_of_several_lines_makes_the_box_taller() {
    let before = ruled(&["Claude Code"], "❯ ", &["  ? for shortcuts"]);
    let first = ruled(&["Claude Code"], "❯ 📨", &["  ? for shortcuts"]);
    let (_, _, shape) = learned(40, &before, &first);
    let draft = ruled(
        &["Claude Code"],
        "❯ first line\n  second line\n\n  fourth",
        &["  ? for shortcuts"],
    );
    let view = at(40, &draft, (5, 8));
    let site = shape.find(&view).expect("the taller box");
    assert_eq!(site, Site { first: 2, below: 6 });
    assert_eq!(
        shape.text(&view, &site),
        "first line\nsecond line\n\nfourth"
    );
    assert_eq!(shape.content(&view, &site), Content::Text);
}

#[test]
fn msg_29_the_cursor_tells_a_hint_from_text() {
    let before = ruled(&["Claude Code"], "❯ ", &["  ? for shortcuts"]);
    let first = ruled(&["Claude Code"], "❯ 📨", &["  ? for shortcuts"]);
    let (_, _, shape) = learned(40, &before, &first);
    let hint = ruled(
        &["Claude Code"],
        "❯ Try \"fix lint errors\"",
        &["  ? for shortcuts"],
    );
    let site = Site { first: 2, below: 3 };
    assert_eq!(
        shape.content(&at(40, &hint, (2, 2)), &site),
        Content::MaybeHint
    );
    assert_eq!(shape.content(&at(40, &hint, (2, 7)), &site), Content::Text);
    assert_eq!(
        shape.content(&screen(40, &hint, ""), &site),
        Content::MaybeHint,
        "no cursor"
    );
    let empty = ruled(&["Claude Code"], "❯ ", &["  ? for shortcuts"]);
    assert_eq!(
        shape.content(&at(40, &empty, (2, 2)), &site),
        Content::Empty
    );
    let space = ruled(&["Claude Code"], "❯  ", &["  ? for shortcuts"]);
    assert_eq!(
        shape.content(&at(40, &space, (2, 3)), &site),
        Content::Text,
        "a space typed"
    );
}

#[test]
fn msg_29_with_the_cursor_hidden_a_box_shows_only_whether_it_holds_text() {
    let block = "\x1b[7m \x1b[27m";
    let before = format!("{RULE}\n > {block}\n{RULE}\n model");
    let first = format!("{RULE}\n > 📨{block}\n{RULE}\n model");
    let old = screen(40, &before, "");
    let now = screen(40, &first, "");
    let spot = new_symbol(&old, &now, SYMBOL).expect("the symbol");
    let shape = Shape::learn(&now, spot.0, spot.1);
    assert_eq!(shape.left, " > ");
    let site = Site { first: 1, below: 2 };
    let text = screen(40, &format!("{RULE}\n > fix it{block}\n{RULE}\n model"), "");
    assert_eq!(shape.content(&text, &site), Content::MaybeHint);
    assert_eq!(shape.content(&old, &site), Content::Empty);
    let spaces = screen(40, &format!("{RULE}\n >    {block}\n{RULE}\n model"), "");
    assert_eq!(
        shape.content(&spaces, &site),
        Content::Empty,
        "spaces typed do not show"
    );
}

#[test]
fn msg_33_the_right_edge_and_the_left_border_are_not_text() {
    let top = format!("  ╭{RULE}╮");
    let bottom = format!("  ╰{RULE}╯");
    let row = |text: &str| format!("  │ {text:<39}│");
    let before = [top.clone(), row("❯ "), bottom.clone()].join("\n");
    let first = [top.clone(), row("❯ 📨"), bottom.clone()].join("\n");
    let (_, _, shape) = learned(50, &before, &first);
    assert_eq!(shape.left, "  │ ❯ ");
    let empty = screen(50, &before, "");
    let site = shape.find(&empty).expect("the box");
    assert_eq!(shape.content(&empty, &site), Content::Empty);
    assert_eq!(
        shape.content(&at(50, &before, (1, 6)), &site),
        Content::Empty,
        "the cursor right after the left text"
    );
    let two = [top, row("❯ one"), row("  two"), bottom].join("\n");
    let view = screen(50, &two, "");
    let site = shape.find(&view).expect("the taller box");
    assert_eq!(shape.text(&view, &site), "one\ntwo");
}

#[test]
fn msg_33_a_symbol_is_taken_back_once_its_row_shows_again_what_it_showed() {
    let draft = ruled(&["Claude Code"], "❯ fix", &["  ? for shortcuts"]);
    let shown = ruled(&["Claude Code"], "❯ fix📨", &["  ? for shortcuts"]);
    let before = screen(40, &draft, "");
    let now = screen(40, &shown, "");
    let (row, _) = new_symbol(&before, &now, SYMBOL).expect("the symbol");
    assert!(
        !restored(&before, &now, row, SYMBOL),
        "the symbol still shows"
    );
    assert!(restored(&before, &screen(40, &draft, ""), row, SYMBOL));
    let erased = ruled(&["Claude Code"], "❯ fi", &["  ? for shortcuts"]);
    assert!(
        !restored(&before, &screen(40, &erased, ""), row, SYMBOL),
        "a character of the draft went with it"
    );
}

#[test]
fn msg_33_a_symbol_lands_in_a_known_empty_box_right_after_its_left_text() {
    let before = ruled(&["Claude Code"], "❯ ", &["  ? for shortcuts"]);
    let first = ruled(&["Claude Code"], "❯ 📨", &["  ? for shortcuts"]);
    let (now, spot, shape) = learned(40, &before, &first);
    assert_eq!(shape.landing(&now, spot), Landing::Empty);
    for draft in ["❯ fix the bug📨", "❯ 📨fix the bug"] {
        let view = screen(
            40,
            &ruled(&["Claude Code"], draft, &["  ? for shortcuts"]),
            "",
        );
        let old = screen(
            40,
            &ruled(
                &["Claude Code"],
                &draft.replace(SYMBOL, ""),
                &["  ? for shortcuts"],
            ),
            "",
        );
        let spot = new_symbol(&old, &view, SYMBOL).expect(draft);
        assert_eq!(shape.landing(&view, spot), Landing::Text, "{draft}");
    }
    // The symbol is the message's first character: a start prompt's can be a letter, which is
    // not text in the box, while letters after it are.
    let old = screen(40, &before, "");
    let lettered = screen(
        40,
        &ruled(&["Claude Code"], "❯ f", &["  ? for shortcuts"]),
        "",
    );
    let spot = new_symbol(&old, &lettered, "f").expect("the letter");
    assert_eq!(
        shape.landing(&lettered, spot),
        Landing::Empty,
        "a letter alone"
    );
    let old = screen(
        40,
        &ruled(&["Claude Code"], "❯ bug", &["  ? for shortcuts"]),
        "",
    );
    let drafted = screen(
        40,
        &ruled(&["Claude Code"], "❯ fbug", &["  ? for shortcuts"]),
        "",
    );
    let spot = new_symbol(&old, &drafted, "f").expect("the letter before a draft");
    assert_eq!(
        shape.landing(&drafted, spot),
        Landing::Text,
        "a letter before a draft"
    );
    let lower = ruled(&["Claude Code"], "❯ 📨\n  step 2", &["  ? for shortcuts"]);
    let view = screen(40, &lower, "");
    let old = screen(40, &lower.replace(SYMBOL, ""), "");
    let spot = new_symbol(&old, &view, SYMBOL).expect("the symbol");
    assert_eq!(
        shape.landing(&view, spot),
        Landing::Text,
        "a digit on another row of the box"
    );
    // Marks or spaces before the symbol are a draft, as at a slash that opened a list of
    // commands, or spaces a hidden cursor does not show.
    for draft in ["❯ /📨", "❯    📨"] {
        let view = screen(
            40,
            &ruled(&["Claude Code"], draft, &["  ? for shortcuts"]),
            "",
        );
        let old = screen(
            40,
            &ruled(
                &["Claude Code"],
                &draft.replace(SYMBOL, ""),
                &["  ? for shortcuts"],
            ),
            "",
        );
        let spot = new_symbol(&old, &view, SYMBOL).expect(draft);
        assert_eq!(shape.landing(&view, spot), Landing::Text, "{draft}");
    }
    let menu = ruled(
        &["Claude Code"],
        "❯ ",
        &["  Search: 📨", "  1. Sonnet", "  2. Opus"],
    );
    let view = screen(40, &menu, "");
    let old = screen(40, &menu.replace(SYMBOL, ""), "");
    let spot = new_symbol(&old, &view, SYMBOL).expect("the symbol");
    assert_eq!(shape.landing(&view, spot), Landing::Outside);
}

#[test]
fn msg_33_a_symbol_with_no_box_to_compare_needs_a_bare_row_a_blank_before_it_and_steady_neighbors()
{
    // The cursor stood where the symbol went: on the row it shows on, unless output moved it.
    let moved = |before: &str, after: &str, stored: bool, rows_down: usize| {
        let now = screen(40, after, "");
        let spot = new_symbol(&screen(40, before, ""), &now, SYMBOL).expect(after);
        let column = now.rows[spot.0][spot.1].column;
        let old = at(40, before, (spot.0 - rows_down, column));
        plain_landing(&old, &now, spot, stored)
    };
    let case = |before: &str, after: &str, stored: bool| moved(before, after, stored, 0);
    let empty = ruled(&["Claude Code"], "❯ ", &["  ? for shortcuts"]);
    let shown = ruled(&["Claude Code"], "❯ 📨", &["  ? for shortcuts"]);
    assert_eq!(case(&empty, &shown, true), Landing::Empty);
    let draft = ruled(&["Claude Code"], "❯ fix the bug", &["  ? for shortcuts"]);
    let after = ruled(&["Claude Code"], "❯ fix the bug📨", &["  ? for shortcuts"]);
    assert_eq!(
        case(&draft, &after, false),
        Landing::Text,
        "letters before it"
    );
    let ahead = ruled(&["Claude Code"], "❯ 📨fix the bug", &["  ? for shortcuts"]);
    assert_eq!(
        case(&draft, &ahead, false),
        Landing::Text,
        "letters after it"
    );
    // Marks alone can be a draft, such as a slash that opened a list of commands: a box's left
    // part ends in a blank or at the row's start.
    let slash = ruled(&["Claude Code"], "❯ /", &["  ? for shortcuts"]);
    let after_slash = ruled(&["Claude Code"], "❯ /📨", &["  ? for shortcuts"]);
    assert_eq!(
        case(&slash, &after_slash, false),
        Landing::Text,
        "a mark right before it"
    );
    let bare = format!("{RULE}\n\n{RULE}");
    let bare_shown = format!("{RULE}\n📨\n{RULE}");
    assert_eq!(
        case(&bare, &bare_shown, false),
        Landing::Empty,
        "at the row's start"
    );
    // A menu's list changes as its search line takes a character.
    let signs = "Select model\n  > \n  1. Sonnet\n  2. Opus\n  Esc to cancel";
    let filtered = "Select model\n  > 📨\n  No matches\n\n  Esc to cancel";
    assert_eq!(case(signs, filtered, false), Landing::Outside);
    let deep = format!("{empty}\n1\n2\n3\n4\n5");
    let deep_shown = format!("{shown}\n1\n2\n3\n4\n5");
    assert_eq!(
        case(&deep, &deep_shown, true),
        Landing::Outside,
        "far above the last text, where a stored box never stands"
    );
    assert_eq!(
        case(&deep, &deep_shown, false),
        Landing::Empty,
        "a first box may stand there"
    );
    // Output printed above pushes the box down: the rows beside it move with it.
    let pushed = ruled(
        &["Claude Code", "Tools added", "  for this session"],
        "❯ 📨",
        &["  ? for shortcuts"],
    );
    assert_eq!(moved(&empty, &pushed, false, 2), Landing::Empty);
    // Output that comes between the box and the row above it leaves nothing to compare.
    let parted = format!("Claude Code\n{RULE}\nTools added\n❯ 📨\n{RULE}\n  ? for shortcuts");
    assert_eq!(moved(&empty, &parted, false, 1), Landing::Outside);
}

/// MSG-33. A wrapped hint can start with a faint row and continue on a plain row. When the symbol
/// replaces both rows, the reader still recognizes the empty box. Two similar cases give different
/// results. If a list disappears below a search field with no hint, the symbol is outside the box.
/// If the symbol pushes the first word of a draft onto the next row, it is beside text.
#[test]
fn msg_33_a_hint_that_wraps_goes_from_all_its_rows() {
    let landing = |before: &str, after: &str| {
        let (row, left) = (before.split('\n').enumerate())
            .find_map(|(row, line)| Some((row, line.split_once('‸')?.0)))
            .expect("the cursor");
        let before = at(24, &before.replace('‸', ""), (row, left.chars().count()));
        let now = screen(24, after, "");
        let spot = new_symbol(&before, &now, SYMBOL).expect(after);
        plain_landing(&before, &now, spot, false)
    };
    let edge = "─".repeat(24);
    let ruled = |rows: &str| format!("answer\n{edge}\n{rows}\n{edge}\n  model");
    let shown = ruled("❯ 📨");
    let kiro = |rows: &str| format!("status\n\n{rows}\n\n");
    let hint = "\x1b[2mType a message\x1b[m\n  \x1b[2mor a path\x1b[m";
    let plain = "Type a message\n  or a path";
    let sides = |rows: &str| format!("╭{0}╮\n{rows}\n╰{0}╯", "─".repeat(22));
    for (before, after) in [
        (ruled(&format!("❯ ‸{hint}")), shown.clone()),
        (
            ruled(&format!("❯ ‸{}", hint.replace("[2m", "[36m"))),
            shown.clone(),
        ),
        (ruled(&format!("❯ ‸{plain}")), shown.clone()),
        (
            ruled("❯ ‸\x1b[2mType a message\x1b[m\n  or a path"),
            shown.clone(),
        ),
        (kiro(&format!("› ‸{hint}")), kiro("› 📨")),
        (
            kiro("› ‸\x1b[36mdescribe a task\x1b[m\n  \x1b[36m↵\x1b[m"),
            kiro("› 📨"),
        ),
        (
            sides(&format!(
                "│ ❯ ‸{:<26}│\n│   {:<26}│",
                "\x1b[2mType a message\x1b[m", "\x1b[2mor a path\x1b[m"
            )),
            sides(&format!("│ ❯ {:<18}│", "📨")),
        ),
        // The CLI's status is directly below the hint and drawn in the same style.
        (
            format!("{edge}\n❯ ‸{hint}\n  \x1b[2mmodel · /work\x1b[m"),
            format!("{edge}\n❯ 📨\n  \x1b[2mmodel · /work\x1b[m"),
        ),
    ] {
        assert_eq!(landing(&before, &after), Landing::Empty, "{before}");
    }
    for (before, after, wanted) in [
        // A list disappears when the search field above it takes the symbol.
        (
            ruled("❯ ‸\n  \x1b[36malpha\x1b[m\n  beta"),
            shown.clone(),
            Landing::Outside,
        ),
        (
            ruled(&format!("❯ ‸{hint}")),
            ruled("❯ 📨\n  No results"),
            Landing::Outside,
        ),
        // The cursor was at the start of a draft whose first word is too wide to stay beside the
        // symbol.
        (
            ruled("❯ ‸https://example.com/1\n  https://example.com/2"),
            ruled("❯ 📨\n  https://example.com/1\n  https://example.com/2"),
            Landing::Text,
        ),
    ] {
        assert_eq!(landing(&before, &after), wanted, "{before}");
    }
}

/// MSG-33. Codex clears the moving dots around its empty box on the first keystroke. The rows
/// above and below the symbol still match if only the dots disappear. Changing the words beside
/// the dots must still affect the comparison.
#[test]
fn msg_33_dots_around_an_empty_box_can_go_when_the_symbol_shows() {
    let landing = |before: &str, now: &str| {
        let [before, now] =
            [(before, 2), (now, 4)].map(|(text, column)| at(125, text, (1, column)));
        let spot = new_symbol(&before, &now, SYMBOL).expect("the symbol shows");
        plain_landing(&before, &now, spot, false)
    };
    // Codex 0.180.0, macOS 125×30, outputs 125 and 127.
    let macos = "⠁   ⠈         ⠄          ⢀      ⠁                ⠐      ⡀⠐  ⠄             ⢀ ⠄  ⠈      ⠄⠈   ⠠        ⡀    ⡀ ⠂ ⡀    ⠁     ⠐   ⡀
› Ask Codex to do anything   ⠈       ⠂  ⠁                             ⠄    ⠂         ⠐ ⠁   ⢀            ⠄       ⠂
        ⠐                                             ⠄⠂                   ⠈   ⠄    ⠂
  GPT-6.3 Astra max · /work";
    let shown = "\n› 📨\n\n  GPT-6.3 Astra max · /work";
    assert_eq!(landing(macos, shown), Landing::Empty);
    // Codex 0.177.4, Windows 125×30, outputs 277 and 282.
    let windows = "                                ⠁       ⠁               ⡀   ⠄           ⠄   ⠄  ⠈   ⠄   ⠈            ⡀      ⠂ ⡀           ⠁
› Ask Codex to do anything                                   ⠈                      ⠁  ⠁⠈  ⢀    ⠁       ⠄
      ⠠                             ⠠        ⢀ ⢀     ⡀                         ⠄    ⠂                              ⡀
  GPT-6.3-Astra max · /work";
    let shown = "\n› 📨\n\n  GPT-6.3-Astra max · /work";
    assert_eq!(landing(windows, shown), Landing::Empty);
    let words = landing("⠁\n› \n⠂ 12 skills", "\n› 📨\n⠐ No results");
    assert_eq!(words, Landing::Outside);
}

#[test]
fn msg_35_a_tall_message_is_cleared_only_once_the_box_shows_without_it() {
    const MESSAGE: &str = "📨 Message m1\nline 2\nline 3\nline 4\nthe last line ends here";
    let before = ruled(&["Claude Code"], "❯ ", &["  ? for shortcuts"]);
    let first = ruled(&["Claude Code"], "❯ 📨", &["  ? for shortcuts"]);
    let (_, _, shape) = learned(40, &before, &first);
    // The symbol and the box's upper edge went out of sight: no box shows, nothing is cleared.
    let tall = "  line 2\n  line 3\n  line 4\n  the last line ends here\n".to_owned()
        + RULE
        + "\n  ? for shortcuts";
    assert!(!shape.cleared(&at(40, &tall, (3, 25)), MESSAGE, None));
    let kept = ruled(
        &["Claude Code"],
        "❯ 📨 Message m1\n  the last line",
        &["  ? for shortcuts"],
    );
    assert!(!shape.cleared(&at(40, &kept, (3, 15)), MESSAGE, None));
    let sent = ruled(
        &["❯ 📨 Message m1", "  the last line", ""],
        "❯ ",
        &["  ? for shortcuts"],
    );
    assert!(shape.cleared(&at(40, &sent, (4, 2)), MESSAGE, None));
    let hint = ruled(
        &["❯ 📨 Message m1", ""],
        "❯ Try \"edit\"",
        &["  ? for shortcuts"],
    );
    assert!(
        shape.cleared(&at(40, &hint, (3, 2)), MESSAGE, None),
        "a hint once the message went"
    );
    let other = ruled(&["❯ 📨 Message m1", ""], "❯ more", &["  ? for shortcuts"]);
    assert!(
        !shape.cleared(&at(40, &other, (3, 6)), MESSAGE, None),
        "a person's text"
    );
}

/// MSG-35. The original hint counts as clear. A different hint that shares eight consecutive
/// visible characters with the message does not.
#[test]
fn msg_35_the_hint_the_box_showed_before_the_message_is_not_the_message() {
    const MESSAGE: &str = "📨 Message m1\nIs your message ready?";
    let qoder = |input: &str| format!("Qoder\n{RULE}\n * {input}\n{RULE}\n Model · ctx 0%");
    let (hint, other) = (
        "  Type your message or @path/to/file",
        "  Queue your message",
    );
    let before = screen(40, &qoder(hint), "");
    let (_, _, shape) = learned(40, &qoder(hint), &qoder("📨"));
    let shown = shape.hint(&before);
    let cleared = |input: &str, hint: Option<&str>| {
        shape.cleared(&screen(40, &qoder(input), ""), MESSAGE, hint)
    };
    assert!(cleared(hint, shown.as_deref()));
    assert!(
        !cleared(hint, None),
        "the hint shares a run with the message"
    );
    assert!(!cleared("📨 Message m1", shown.as_deref()));
    assert!(!cleared("Is your message ready?", shown.as_deref()));
    assert!(!cleared(other, shown.as_deref()), "another hint");
    assert!(cleared("", shown.as_deref()));
}

#[test]
fn msg_33_a_new_symbol_is_one_the_screen_did_not_show() {
    let old_line = "❯ 📨 Message m1 from a1";
    let before = ruled(&[old_line, "⏺ done"], "❯ ", &["  ? for shortcuts"]);
    let first = ruled(&[old_line, "⏺ done"], "❯ 📨", &["  ? for shortcuts"]);
    let old = screen(40, &before, "");
    let now = screen(40, &first, "");
    assert_eq!(new_symbol(&old, &now, SYMBOL), Some((3, 2)));
    let scrolled = ruled(&["⏺ done", old_line], "❯ ", &["  ? for shortcuts"]);
    assert_eq!(new_symbol(&old, &screen(40, &scrolled, ""), SYMBOL), None);
    let cursor_at = |above: &[&str], draft: &str, below: &[&str], column: usize| {
        at(40, &ruled(above, draft, below), (above.len() + 1, column))
    };
    // Moving an unchanged row up or down does not make its final symbol new. In the second case,
    // the cursor stays just after the symbol in the person's draft.
    for (before, now) in [
        (
            cursor_at(&["start", "📨", "done"], "❯ draft", &[], 7),
            cursor_at(&["📨", "done", "more"], "❯ draft", &[], 7),
        ),
        (
            cursor_at(&["done"], "❯ 📨", &[""], 4),
            cursor_at(&["done", "more"], "❯ 📨", &[], 4),
        ),
    ] {
        assert_eq!(new_symbol(&before, &now, SYMBOL), None);
    }
    // The visible cursor immediately follows the new symbol in both cases. An old symbol occupied
    // the same position in the first case and preceded the same words in the second.
    let old_line = "📨 Message m1 from A";
    for (before, now, spot) in [
        (
            cursor_at(&["", "> 📨", "", ""], "❯ ", &[], 2),
            cursor_at(&[], "❯ 📨", &["", "", "", ""], 4),
            (1, 2),
        ),
        (
            cursor_at(&[old_line], "❯ Message m1 from A", &[], 2),
            cursor_at(&[old_line], "❯ 📨Message m1 from A", &[], 4),
            (2, 2),
        ),
    ] {
        assert_eq!(new_symbol(&before, &now, SYMBOL), Some(spot));
    }
}

/// MSG-33. Editing the text around an old symbol can move it to another row or column. The reader
/// must still recognize it as an old symbol so the typist does not send Backspace.
#[test]
fn msg_33_an_old_symbol_is_not_new_because_the_text_around_it_changed() {
    let box_with = |rows: &[&str], draft: &str| {
        let view = ruled(rows, draft, &["  ? for shortcuts"]);
        at(40, &view, (rows.len() + 1, draft.chars().count()))
    };
    for (was, is) in [
        // The text after the symbol changes.
        (
            ["📨 Message m1 from A", "done"],
            ["📨 Message m1 from Alice", "done"],
        ),
        // The symbol also moves up one row.
        (
            ["start", "📨 Message m1 from A"],
            ["📨 Message m1 from Alice", "done"],
        ),
        // A longer prefix shifts the symbol one column to the right.
        (
            ["9s 📨 Message m1 from A", ""],
            ["10s 📨 Message m1 from A", ""],
        ),
        // The count next to the symbol changes.
        (["📨 3", ""], ["📨 4", ""]),
        (["3 📨", ""], ["4 📨", ""]),
    ] {
        let (before, now) = (box_with(&was, "❯ draft"), box_with(&is, "❯ draft"));
        assert_eq!(new_symbol(&before, &now, SYMBOL), None, "{is:?}");
    }
    // The time changes, but the cursor follows the same symbol in both frames.
    let (before, now) = (
        at(40, &ruled(&["done"], "❯ 📨            9:41", &[]), (2, 4)),
        at(40, &ruled(&["done"], "❯ 📨            9:42", &[]), (2, 4)),
    );
    assert_eq!(new_symbol(&before, &now, SYMBOL), None);
}

/// MSG-33. With the cursor hidden, the text to the right helps distinguish a new symbol from an old
/// one, even if the old symbol occupied the same position or the text around it changes in the same
/// frame.
#[test]
fn msg_33_a_new_symbol_is_found_beside_old_ones_with_the_cursor_hidden() {
    let hidden =
        |above: &[&str], draft: &str, below: &[&str]| screen(40, &ruled(above, draft, below), "");
    let footer = &["  ? for shortcuts"][..];
    let old = "❯ 📨 Message m1 from A";
    let changed = "❯ 📨 Message m1 from Alice";
    for (case, before, now, symbol, spot) in [
        (
            "an old one changed above it",
            hidden(&[old, ""], "❯ ", footer),
            hidden(&[changed, ""], "❯ 📨", footer),
            SYMBOL,
            (3, 2),
        ),
        (
            "output moved the box to where the old one stood",
            hidden(&["", old, "", ""], "❯ ", footer),
            hidden(&[], "❯ 📨", &["  ? for shortcuts", "", "", "", ""]),
            SYMBOL,
            (1, 2),
        ),
        (
            "after a draft that has one",
            hidden(&["done"], changed, footer),
            hidden(&["done"], &format!("{changed}📨"), footer),
            SYMBOL,
            (2, changed.chars().count()),
        ),
        (
            "a prompt's first letter, which the hint began with",
            hidden(&["done"], "❯ Try \"edit\"", footer),
            hidden(&["done"], "❯ T", footer),
            "T",
            (2, 2),
        ),
        (
            "a letter that a changing footer has too",
            hidden(&["done"], "❯ ", &["  100% context left"]),
            hidden(&["done"], "❯ f", &["  99% context left"]),
            "f",
            (2, 2),
        ),
    ] {
        assert_eq!(new_symbol(&before, &now, symbol), Some(spot), "{case}");
    }
}
