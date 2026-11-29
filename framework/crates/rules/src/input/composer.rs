//! The editor layouts with a status line in the frame or below the input.

use super::{Cells, Reading, Screen, all_space, draws, joined, row_span, styled_only};
use crate::EditorComposer;

/// The right-aligned shortcut on an empty composer row is separate from its input.
pub(super) fn without_hint<'screen>(
    cells: &'screen Cells,
    cursor: usize,
    start: usize,
    end: usize,
    hint: &str,
) -> &'screen Cells {
    let Some(first) = cells.iter().position(draws) else {
        return cells;
    };
    let last = cells.iter().rposition(draws).expect("the row holds text");
    let shortcut = &cells[first..=last];
    let input = cells.iter().find(|cell| cell.column == cursor);
    if cursor <= start + 3
        && cells[first].column > cursor + 3
        && end.saturating_sub(cells[last].column + 1) <= 2
        && styled_only(shortcut)
        && input.is_some_and(|cell| cell.foreground != cells[first].foreground || cells[first].dim)
        && joined(shortcut) == hint
    {
        &cells[..first]
    } else {
        cells
    }
}

impl Screen<'_> {
    pub(super) fn in_composer(
        &self,
        rule: &EditorComposer,
        cursor_visible: bool,
        limit: usize,
    ) -> Option<Reading> {
        if !cursor_visible {
            return None;
        }
        let (column, cursor_row) = self.cursor;
        let bottom = (cursor_row..self.height()).rfind(|&row| !self.blank(row))?;
        let (first, last, framed) = if rule.footer.is_match(&self.lines[bottom])
            && self
                .row(bottom)
                .iter()
                .any(|cell| cell.column == 1 && cell.colored)
        {
            let mut last = bottom.checked_sub(1)?;
            // Some styles leave a gap or a closing rule above the status line.
            if last > cursor_row && (self.blank(last) || self.lines[last].chars().all(|c| c == '─'))
            {
                last -= 1;
            }
            let first = match self.char(last, 0) {
                marker @ ("▎" | "▐") => (0..last)
                    .rfind(|&row| self.char(row, 0) != marker)
                    .map_or(0, |row| row + 1),
                _ => (0..=cursor_row).rfind(|&row| self.lines[row].starts_with("❯ "))?,
            };
            (first, last, false)
        } else if self.lines[bottom].starts_with("╰─ ") {
            let top =
                (0..cursor_row).rfind(|&row| rule.framed_status.is_match(&self.lines[row]))?;
            (top + 1, bottom, true)
        } else {
            return None;
        };
        if !(first..=last).contains(&cursor_row) || last - first >= limit {
            return None;
        }

        let marker = self.char(first, 0);
        let start = if framed { 3 } else { 2 };
        let mut lines = Vec::new();
        let mut cursor_end = self.cols;
        for row in first..=last {
            let cells = self.row(row);
            let (prefix, end) = match (framed, marker, row == last) {
                (true, _, true) if self.lines[row].starts_with("╰─ ") => {
                    let corner = cells
                        .last()
                        .filter(|cell| cell.column + 1 == self.cols && cell.text() == "╯")?;
                    let before = cells.iter().rev().nth(1)?;
                    (
                        2,
                        if before.text() == "─" {
                            before.column
                        } else {
                            corner.column
                        },
                    )
                }
                (true, _, false) if self.char(row, 0) == "│" => {
                    (1, right_edge(cells, self.cols, &["│", "█"])?)
                }
                (false, "▐", _) if self.char(row, 0) == "▐" => {
                    (1, right_edge(cells, self.cols, &["▌", "█"])?)
                }
                (false, "▎", _) if self.char(row, 0) == "▎" => (1, self.cols),
                (false, "❯", _) if row == first || self.wrapped(row) => {
                    (usize::from(row == first), self.cols)
                }
                _ => return None,
            };
            let from = cells.partition_point(|cell| cell.column < start);
            let to = cells.partition_point(|cell| cell.column < end);
            if end <= start || !all_space(cells.get(prefix..from)?) {
                return None;
            }
            if row == cursor_row {
                cursor_end = end;
            }
            lines.push(&cells[from..to]);
        }
        if !(start..cursor_end).contains(&column) {
            return None;
        }
        let place = format!("the editor at {}", row_span(first + 1, last + 1));
        if lines.len() == limit {
            let at = lines[cursor_row - first].partition_point(|cell| cell.column < column);
            return Some(self.full_editor(last + 1, at, lines, &place));
        }
        if let [line] = lines.as_mut_slice() {
            *line = without_hint(line, column, start, cursor_end, &rule.hint);
        }
        Some(self.editor_reading(
            first,
            start,
            &lines,
            &place,
            (None, None),
            column <= start + 3,
        ))
    }
}

fn right_edge(cells: &Cells, cols: usize, marks: &[&str]) -> Option<usize> {
    let edge = cells.last()?;
    (edge.column + 1 == cols && marks.contains(&edge.text())).then_some(edge.column)
}
