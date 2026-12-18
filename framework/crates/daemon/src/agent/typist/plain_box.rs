//! MSG-33. Compares the box at the terminal's cursor across two frames. Even without a stored box,
//! the typist can tell when the same box reads empty after a draft disappears.

use facade_rules::input_box::{hint_rows, line, visible};
use facade_screen::{ScreenView, VisibleCell};

/// MSG-33. Returns `true` if the box reads empty in `now` but did not in `before`, the frame just
/// before the typist wrote the symbol. The box must start with the same marks in both frames.
pub(super) fn emptied(before: &ScreenView, now: &ScreenView) -> bool {
    let Some(marks) = empty_at_cursor(now) else {
        return false;
    };
    empty_at_cursor(before).is_none() && starts_with(before, &marks)
}

/// Returns the marks to the left of the cursor if the box reads empty, or `None` otherwise. Only
/// spaces and marks such as a prompt or the edge of the box may precede the cursor, which must be
/// at the start of the row or immediately after a blank. To the right, any text other than those
/// marks must be a faint or colored hint.
///
/// Before another probe, the typist has to distinguish a hint from a draft in a single frame. It
/// cannot type a key to see whether the text disappears, so it relies on how the CLI styles the
/// text. A draft can look like an empty box if its first line is entirely colored and the cursor is
/// at the start of that line. The typist may then write the symbol again and take it back. The box
/// already read empty before that probe, so `emptied` cannot detect when the person clears the
/// draft. The message expires with `input_draft` unless a stored box is visible and reads empty.
///
/// An empty line can be part of a draft. Check for text above and below the cursor's row. When
/// looking down, skip any rows that continue the hint. If there are no marks to the left of the
/// cursor, require horizontal borders of equal length on the row immediately above the cursor's row
/// and the first row below it that is not part of the hint.
fn empty_at_cursor(view: &ScreenView) -> Option<String> {
    let (column, row) = view.cursor;
    let cells = view.rows.get(row).filter(|_| row > 0)?;
    let (left, right) = split_at(cells, column);
    let left = text(left);
    if left.chars().any(char::is_alphanumeric)
        || left.chars().next_back().is_some_and(|c| !c.is_whitespace())
    {
        return None;
    }
    let marks: String = visible(&left).collect();
    let bare = |shown: &str| visible(shown).all(|c| marks.contains(c));
    if !right.iter().all(|c| c.dim || c.colored || bare(c.text())) {
        return None;
    }
    let next = row + 1 + hint_rows(view);
    let (above, below) = (line(view, row - 1), line(view, next));
    let Some(first) = marks.chars().next() else {
        let edges = is_edge(&above) && is_edge(&below);
        return (edges && above.chars().count() == below.chars().count()).then_some(marks);
    };
    // Continuation rows can repeat the box's left edge or line up with the text after a prompt.
    let edged = |shown: &str| visible(shown).next() == Some(first);
    let indented = (view.rows.get(next))
        .is_some_and(|cells| text(split_at(cells, column).0).trim().is_empty());
    let bare_above = (0..row)
        .rev()
        .map(|row| line(view, row))
        .take_while(|shown| edged(shown))
        .all(|shown| bare(&shown));
    let bare_below = bare(&below) || !(edged(&below) || indented);
    (bare_above && bare_below).then_some(marks)
}

/// Checks whether the box in the earlier frame starts with `marks`. The search runs upward from the
/// cursor's row and stops at the first match or the top edge of the box. With no marks to match,
/// the cursor must lie between two horizontal edges.
fn starts_with(view: &ScreenView, marks: &str) -> bool {
    let row = view.cursor.1;
    if marks.is_empty() {
        let edge = |row: usize| is_edge(&line(view, row));
        return (0..row).any(edge) && (row + 1..view.rows.len()).any(edge);
    }
    let starts = |row: usize| {
        let shown = line(view, row);
        let mut shown = visible(&shown);
        marks.chars().all(|mark| shown.next() == Some(mark))
    };
    (0..=row)
        .rev()
        .find(|&row| starts(row) || is_edge(&line(view, row)))
        .is_some_and(starts)
}

/// Recognizes the top or bottom edge of a box even if a label interrupts the line.
fn is_edge(line: &str) -> bool {
    let mut marks = visible(line);
    let drawn = |c: Option<char>| c.is_some_and(|c| ('\u{2500}'..='\u{259f}').contains(&c));
    let level = |c: Option<char>| c.is_some_and(|c| "─━┄┅┈┉╌╍═▀▄▁▔".contains(c));
    drawn(marks.next()) && level(marks.next()) && drawn(marks.next_back())
}

/// Splits the row before the first cell at or beyond `column`.
fn split_at(cells: &[VisibleCell], column: usize) -> (&[VisibleCell], &[VisibleCell]) {
    cells.split_at(cells.partition_point(|cell| cell.column < column))
}

fn text(cells: &[VisibleCell]) -> String {
    cells.iter().map(VisibleCell::text).collect()
}
