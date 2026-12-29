//! The editor layouts with a status line in the frame or below the input.

use super::{Cells, Reading, Screen, all_space, draws, joined, row_span, styled_only};
use crate::{ComposerSide, EditorComposer};
use facade_base::model::terminal::InputState;

/// How many columns past the input's start the cursor may stand and still be where an empty
/// composer's input starts. No recording shows Oh My Pi's cursor away from the input's start in an
/// empty composer, so the 3 columns have no evidence.
pub(super) const NEAR_START: usize = 3;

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
    if cursor <= start + NEAR_START
        // More than 3 columns between the cursor and the hint: no recording shows why 3.
        && cells[first].column > cursor + 3
        // Oh My Pi 19.1.1 ends the hint 2 columns before the input's end in its Rail layout, 1 in
        // Box and Field, and none in its band, Rule, Claude and Borderless layouts, at 60, 80 and
        // 120 columns (the QA composer recordings of b917f505d and d36df12e2).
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

/// How a composer marks its rows.
enum Layout<'rule> {
    /// The status in the upper border, side glyphs and the band's prompt in the last row.
    Framed,
    /// A glyph in the first column of each row.
    Side(&'rule ComposerSide),
    /// The prompt on the first row, blank columns under it.
    Prompt,
}

impl Screen<'_> {
    pub(super) fn with_paste_preview(
        &self,
        composer: Option<&EditorComposer>,
        editor_row: Option<&Cells>,
        mut reading: Reading,
    ) -> Reading {
        reading.paste_preview = composer
            .zip(editor_row)
            .is_some_and(|(composer, row)| self.has_paste_preview(composer, row, &reading));
        reading
    }

    /// The preview is outside the editor (MSG-39). Check it without changing the draft's text,
    /// cursor offsets, or prediction handling.
    fn has_paste_preview(
        &self,
        composer: &EditorComposer,
        editor_row: &Cells,
        reading: &Reading,
    ) -> bool {
        let Some(preview) = &composer.paste_preview else {
            return false;
        };
        let Some(((_, first), draft)) = reading.draft_start.zip(reading.draft.as_deref()) else {
            return false;
        };
        if reading.state != InputState::Draft
            || reading.hidden.is_some()
            || reading
                .line
                .as_ref()
                .is_none_or(|line| line.cut || line.rest)
        {
            return false;
        }
        let Some(number) = preview.chip.captures(draft).and_then(|label| label.get(1)) else {
            return false;
        };
        // Use the editor's existing bounds before the reader removes hints or predictions.
        // Other visible input prevents the chip from proving a whole paste.
        if joined(editor_row).trim_end() != draft {
            return false;
        }
        let mut preceding = (0..first).rev().take(4).filter(|&row| !self.blank(row));
        let mut bottom = preceding.next();
        if bottom.is_some_and(|row| {
            preview.status.is_match(&self.lines[row])
                || composer.framed_status.is_match(&self.lines[row])
                || self.lines[row]
                    .trim_end()
                    .trim_start_matches(composer.rule.as_str())
                    .is_empty()
        }) {
            bottom = preceding.next();
        }
        let Some(bottom) =
            bottom.filter(|&row| preview.bottom.is_match(self.lines[row].trim_end()))
        else {
            return false;
        };
        let Some(right) = self.row(bottom).iter().rfind(|cell| draws(cell)) else {
            return false;
        };
        for row in (0..bottom).rev().take(preview.rows + 1) {
            let cells = self.row(row);
            let Some((first, last)) = cells.first().zip(cells.iter().rfind(|cell| draws(cell)))
            else {
                return false;
            };
            if first.column != 0 || last.column != right.column {
                return false;
            }
            if let Some(title) = preview.title.captures(self.lines[row].trim_end()) {
                return bottom > row + 1
                    && title
                        .get(1)
                        .is_some_and(|id| id.as_str() == number.as_str());
            }
            if first.text() != composer.frame.side || last.text() != composer.frame.side {
                return false;
            }
        }
        false
    }

    /// `prompt` is the band's: the framed layout's last row starts with it.
    pub(super) fn in_composer(
        &self,
        rule: &EditorComposer,
        prompt: &str,
        cursor_visible: bool,
        limit: usize,
    ) -> Option<Reading> {
        if !cursor_visible {
            return None;
        }
        let (column, cursor_row) = self.cursor;
        let bottom = (cursor_row..self.height()).rfind(|&row| !self.blank(row))?;
        let (first, last, layout) = if rule.footer.is_match(&self.lines[bottom])
            && self
                .row(bottom)
                .iter()
                .any(|cell| cell.column == 1 && cell.colored)
        {
            let mut last = bottom.checked_sub(1)?;
            // Some styles leave a gap or a closing rule above the status line.
            if last > cursor_row
                && (self.blank(last)
                    || self.lines[last]
                        .trim_start_matches(rule.rule.as_str())
                        .is_empty())
            {
                last -= 1;
            }
            let side = self.char(last, 0);
            match rule.sides.iter().find(|each| each.left == side) {
                Some(side) => {
                    let first = (0..last)
                        .rfind(|&row| self.char(row, 0) != side.left)
                        .map_or(0, |row| row + 1);
                    (first, last, Layout::Side(side))
                }
                None => {
                    let first =
                        (0..=cursor_row).rfind(|&row| self.lines[row].starts_with(&rule.prompt))?;
                    (first, last, Layout::Prompt)
                }
            }
        } else if self.lines[bottom].starts_with(prompt) {
            let top =
                (0..cursor_row).rfind(|&row| rule.framed_status.is_match(&self.lines[row]))?;
            (top + 1, bottom, Layout::Framed)
        } else {
            return None;
        };
        if !(first..=last).contains(&cursor_row) || last - first >= limit {
            return None;
        }

        // The cells of a prompt's glyphs, before the blank columns that end it.
        let glyphs = |prompt: &str| prompt.trim_end().chars().count();
        let start = unicode_width::UnicodeWidthStr::width(match layout {
            Layout::Framed => prompt,
            _ => rule.prompt.as_str(),
        });
        let mut lines = Vec::new();
        let mut cursor_end = self.cols;
        for row in first..=last {
            let cells = self.row(row);
            let (prefix, end) = match layout {
                Layout::Framed if row == last && self.lines[row].starts_with(prompt) => {
                    let corner = cells.last().filter(|cell| {
                        cell.column + 1 == self.cols && cell.text() == rule.frame.corner
                    })?;
                    let before = cells.iter().rev().nth(1)?;
                    (
                        glyphs(prompt),
                        if before.text() == rule.rule {
                            before.column
                        } else {
                            corner.column
                        },
                    )
                }
                Layout::Framed if row != last && self.char(row, 0) == rule.frame.side => {
                    (1, right_edge(cells, self.cols, &rule.frame.edges)?)
                }
                Layout::Side(side) if self.char(row, 0) == side.left => {
                    let end = match side.edges.is_empty() {
                        true => self.cols,
                        false => right_edge(cells, self.cols, &side.edges)?,
                    };
                    (1, end)
                }
                Layout::Prompt if row == first => (glyphs(&rule.prompt), self.cols),
                Layout::Prompt if self.wrapped(row) => (0, self.cols),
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
        let editor_row = if let [line] = lines.as_mut_slice() {
            let original = *line;
            *line = without_hint(line, column, start, cursor_end, &rule.hint);
            Some(original)
        } else {
            None
        };
        let reading = self.editor_reading(
            first,
            start,
            &lines,
            &place,
            (None, None),
            column <= start + NEAR_START,
        );
        Some(self.with_paste_preview(Some(rule), editor_row, reading))
    }
}

fn right_edge(cells: &Cells, cols: usize, marks: &[String]) -> Option<usize> {
    let edge = cells.last()?;
    (edge.column + 1 == cols && marks.iter().any(|mark| mark == edge.text())).then_some(edge.column)
}
