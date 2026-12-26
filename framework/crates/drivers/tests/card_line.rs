//! MSG-60, MSG-61. A person's line as each CLI's recorded screens show it in the message box, by a
//! box learned from the same terminal's empty input and a one-row draft in it.
mod recorded;

use std::collections::BTreeMap;

use facade_kernel::input_box::Shape;
use facade_kernel::reading::Frame;
use facade_screen::Screen;
use recorded::view_of;
use serde_json::Value;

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

fn typed(kind: &str) -> Option<&'static str> {
    TYPED
        .iter()
        .find(|(name, _)| *name == kind)
        .map(|(_, text)| *text)
}

/// The box learned from an empty input and a one-row draft of the terminal's, if any pair
/// shows one.
fn learned(screens: &[&Value]) -> Option<Shape> {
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
            let Some(shape) = learned(&screens) else {
                count.none += 1;
                println!("BOX\t{cli}\t{group}\tnone");
                continue;
            };
            learned_groups.push(group.to_owned());
            let right = screens
                .iter()
                .filter(|screen| ONE_ROW.contains(&kind(screen)))
                .all(|screen| read(&shape, screen).as_deref() == typed(kind(screen)));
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
                let mark = match shown.or(typed(kind(screen)).map(Some)) {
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

/// A screen `cols` wide and `rows` high after a CLI wrote `bytes`.
fn fed(cols: u16, rows: u16, bytes: &str) -> Frame {
    let mut screen = Screen::new(cols, rows, 0);
    screen.feed(bytes.as_bytes());
    screen.view().into()
}

/// A box with Claude Code's prompt, between two rules as wide as the box.
fn ruled(width: usize) -> Shape {
    Shape {
        left: "❯ ".into(),
        above: "─".repeat(width),
        below: "─".repeat(width),
    }
}

/// MSG-61. Where the cursor shows, the box is learned from its row once that row changed: a row of
/// other output that changes first is not the box, and a later frame where the cursor's row
/// changed too is compared with the same frame before the key.
#[test]
fn msg_61_a_box_is_learned_from_the_cursor_s_row_once_it_changes() {
    let frame = |output: &str, draft: &str| {
        let bytes = format!(
            "history\r\n• {output}\r\n────────\r\n❯ {draft}\r\n────────\x1b[4;{}H",
            3 + draft.len()
        );
        fed(40, 8, &bytes)
    };
    let before = frame("", "");
    assert_eq!(Shape::typed(&before, &frame("other output", "")), None);
    let shape = Shape::typed(&before, &frame("other output", "mine")).expect("the box");
    assert_eq!(shape.left, "❯ ");
    assert_eq!(
        shape.card_line(&frame("other output", "mine")),
        Some(("mine".into(), false))
    );
}

/// MSG-60. A row the terminal wrapped goes on from the next row's first column, with the space it
/// wrapped on.
#[test]
fn msg_60_a_row_the_terminal_wrapped_goes_on_from_its_first_column() {
    let view = fed(14, 8, "─\x1b[9b\r\n❯ abcdefghijk XYZ\r\n─\x1b[9b\x1b[3;4H");
    assert!(view.continues[2]);
    assert_eq!(
        ruled(10).card_line(&view),
        Some(("abcdefghijk XYZ".into(), false))
    );
}

/// MSG-60. Under the first row, only spaces and the box's edges before the column where the first
/// row's text starts are left out.
#[test]
fn msg_60_rows_under_the_first_keep_text_before_its_column() {
    let view = fed(
        30,
        8,
        "─\x1b[29b\r\n❯     first\r\n  second\r\n─\x1b[29b\x1b[3;9H",
    );
    assert_eq!(
        ruled(30).card_line(&view),
        Some(("first second".into(), false))
    );
}

/// MSG-60. A row goes on into the next with nothing between only where its text, faint cells left
/// out, reaches the last column; a row one column short is joined by a space.
#[test]
fn msg_60_a_row_joins_the_next_directly_only_where_it_reaches_the_last_column() {
    let lines: Vec<String> = [
        "abcdefghij",
        "abcdefghijk",
        "abcdefghijkl",
        "abcdefghij\x1b[2m..\x1b[0m",
    ]
    .iter()
    .map(|left| {
        let bytes = format!("──────────\r\n❯ {left}\r\n  XYZ\r\n──────────\x1b[3;6H");
        ruled(10).card_line(&fed(14, 8, &bytes)).expect("a line").0
    })
    .collect();
    assert_eq!(
        lines,
        [
            "abcdefghij XYZ",
            "abcdefghijk XYZ",
            "abcdefghijklXYZ",
            "abcdefghij XYZ"
        ]
    );
}
