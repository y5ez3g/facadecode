//! What the screen shows right now, cell by cell: enough to find a CLI's input box and state.

use alacritty_terminal::grid::{Dimensions, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::vte::ansi::{Color, NamedColor};

use crate::Screen;
use crate::read::{CellText, cell_text, is_spacer, wraps};

/// A cell as drawn. A wide character spans two columns, and its spacer is not listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisibleCell {
    text: CellText,
    /// The cell's first column.
    pub column: usize,
    pub bold: bool,
    pub dim: bool,
    pub inverse: bool,
    /// The foreground is not the default one.
    pub colored: bool,
    /// Tells foregrounds apart: the same color has the same number.
    pub foreground: u32,
    /// The background color, when it differs from the terminal default.
    pub background: Option<u32>,
}

impl VisibleCell {
    /// Builds a cell with the supplied text and attributes, giving colored and default cells
    /// distinct foregrounds.
    pub fn new(
        text: &str,
        column: usize,
        bold: bool,
        dim: bool,
        inverse: bool,
        colored: bool,
    ) -> Self {
        Self {
            text: CellText::of(text),
            column,
            bold,
            dim,
            inverse,
            colored,
            foreground: u32::from(colored),
            background: None,
        }
    }

    /// What the cell draws, combining characters included; a space when empty.
    pub fn text(&self) -> &str {
        self.text.as_str()
    }
}

/// The screen as drawn, with the cursor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScreenView {
    /// Each row's cells, from the top of the view.
    pub rows: Vec<Vec<VisibleCell>>,
    /// How many columns the screen has.
    pub cols: usize,
    /// For each visible row, whether the row above wrapped into it; for the top row, that can be
    /// a scrollback row.
    pub continues: Vec<bool>,
    /// Column and row.
    pub cursor: (usize, usize),
    /// Whether the cursor is shown.
    pub cursor_visible: bool,
    /// Whether a synchronized update holds a frame back, so that the rows are still the one before.
    pub synchronized_update: bool,
}

fn color_id(color: Color) -> u32 {
    match color {
        Color::Named(name) => name as u32,
        Color::Indexed(index) => 1 << 24 | u32::from(index),
        Color::Spec(rgb) => 2 << 24 | u32::from_be_bytes([0, rgb.r, rgb.g, rgb.b]),
    }
}

fn visible_cells(row: &Row<Cell>, cols: usize, cells: &mut Vec<VisibleCell>) {
    cells.clear();
    cells.reserve(cols);
    for column in 0..cols {
        let cell = &row[Column(column)];
        if is_spacer(cell) {
            continue;
        }
        let flagged = |flag| cell.flags.contains(flag);
        cells.push(VisibleCell {
            text: cell_text(cell),
            column,
            bold: flagged(Flags::BOLD),
            dim: flagged(Flags::DIM),
            inverse: flagged(Flags::INVERSE),
            colored: cell.fg != Color::Named(NamedColor::Foreground),
            foreground: color_id(cell.fg),
            background: (cell.bg != Color::Named(NamedColor::Background))
                .then(|| color_id(cell.bg)),
        });
    }
}

impl Screen {
    /// Whether these cells use default colors and carry no text styling or hyperlink.
    pub fn cells_are_unstyled(&self, row: usize, columns: std::ops::Range<usize>) -> bool {
        let grid = self.terminal.grid();
        row < grid.screen_lines()
            && columns.start <= columns.end
            && columns.end <= grid.columns()
            && grid[Line(row as i32)][Column(columns.start)..Column(columns.end)]
                .iter()
                .all(|cell| {
                    let layout = Flags::WRAPLINE
                        | Flags::WIDE_CHAR
                        | Flags::WIDE_CHAR_SPACER
                        | Flags::LEADING_WIDE_CHAR_SPACER;
                    cell.flags.difference(layout).is_empty()
                        && cell.fg == Color::Named(NamedColor::Foreground)
                        && cell.bg == Color::Named(NamedColor::Background)
                        && cell.underline_color().is_none()
                        && cell.hyperlink().is_none()
                })
    }

    /// The visible rows with how their cells are drawn, and the cursor.
    pub fn view(&self) -> ScreenView {
        let mut view = ScreenView::default();
        self.refresh_view(&mut view);
        view
    }

    /// A view starting `rows_above` rows before the live viewport. Its cursor is relative to
    /// that first row. Returns None if any requested history rows are unavailable.
    pub fn view_with_history(&self, rows_above: usize) -> Option<ScreenView> {
        let rows = self.readable_rows();
        let first = rows.scrollback().checked_sub(rows_above)?;
        let mut view = ScreenView {
            cols: rows.grid.columns(),
            ..ScreenView::default()
        };
        view.rows.reserve(rows.len() - first);
        view.continues.reserve(rows.len() - first);
        for index in first..rows.len() {
            let cells = rows.with_row(index, |row| {
                let mut cells = Vec::new();
                visible_cells(row, view.cols, &mut cells);
                cells
            });
            view.rows.push(cells);
            view.continues.push(index > 0 && rows.wraps(index - 1));
        }
        let (column, row) = self.cursor();
        view.cursor = (column.into(), usize::from(row) + rows_above);
        view.cursor_visible = self.terminal.has(TermMode::SHOW_CURSOR);
        view.synchronized_update = self.is_drawing();
        Some(view)
    }

    /// Replaces the view's contents, reusing its row storage.
    pub fn refresh_view(&self, view: &mut ScreenView) {
        let grid = self.terminal.grid();
        let (cols, height) = (grid.columns(), grid.screen_lines());
        let oldest = -(grid.history_size() as i32);
        view.rows.resize_with(height, Vec::new);
        view.continues.resize(height, false);
        for (y, row) in view.rows.iter_mut().enumerate() {
            let line = y as i32;
            visible_cells(&grid[Line(line)], cols, row);
            view.continues[y] = line > oldest && wraps(&grid[Line(line - 1)], cols);
        }
        let (column, row) = self.cursor();
        view.cols = cols;
        view.cursor = (column.into(), row.into());
        view.cursor_visible = self.terminal.has(TermMode::SHOW_CURSOR);
        view.synchronized_update = self.is_drawing();
    }
}

#[cfg(test)]
mod tests {
    use crate::Screen;

    #[test]
    fn a_view_shows_cells_by_column_with_their_attributes_and_the_cursor() {
        let mut screen = Screen::new(10, 3, 0);
        screen.feed("a\x1b[2mb\x1b[0;7mc\x1b[0;31md\x1b[0m你e\r\n\x1b[?25l".as_bytes());
        let view = screen.view();
        let first: Vec<(&str, usize, bool, bool, bool)> = view.rows[0]
            .iter()
            .take(6)
            .map(|cell| {
                (
                    cell.text(),
                    cell.column,
                    cell.dim,
                    cell.inverse,
                    cell.colored,
                )
            })
            .collect();
        assert_eq!(
            first,
            [
                ("a", 0, false, false, false),
                ("b", 1, true, false, false),
                ("c", 2, false, true, false),
                ("d", 3, false, false, true),
                ("你", 4, false, false, false),
                ("e", 6, false, false, false)
            ],
            "the wide character's spacer is left out and the next cell keeps its column"
        );
        assert_eq!(view.rows[0].len(), 9, "ten columns less one spacer");
        assert_eq!(view.rows[0][0].foreground, view.rows[0][1].foreground);
        assert_ne!(view.rows[0][0].foreground, view.rows[0][3].foreground);
        assert_eq!(
            (view.cursor, view.cursor_visible, view.synchronized_update),
            ((0, 1), false, false)
        );
        assert_eq!((view.cols, view.continues), (10, vec![false, false, false]));
        screen.feed(b"\x1b[?25h\x1b[?2026hhidden");
        let view = screen.view();
        assert!(view.cursor_visible && view.synchronized_update);
        assert!(
            view.rows[1].iter().all(|cell| cell.text() == " "),
            "an open synchronized update shows the frame before it"
        );
    }

    #[test]
    fn a_view_keeps_every_combining_character_and_the_next_column() {
        let mut screen = Screen::new(10, 2, 0);
        let combined = "é\u{323}\u{30a}";
        screen.feed(format!("{combined}x").as_bytes());
        let view = screen.view();
        assert_eq!(view.rows[0][0].text(), combined);
        assert_eq!((view.rows[0][1].column, view.rows[0][1].text()), (1, "x"));
    }

    #[test]
    fn a_view_marks_each_row_that_continues_a_wrapped_one_even_above_the_screen() {
        let mut screen = Screen::new(4, 2, 10);
        screen.feed(b"abcdefgh");
        assert_eq!(screen.view().continues, [false, true]);
        screen.feed(b"ij");
        assert_eq!(
            screen.view().continues,
            [true, true],
            "the first row continues the row scrolled out above"
        );
        screen.feed(b"\r\nkl");
        assert_eq!(screen.view().continues, [true, false]);
        screen.feed(b"\x1b[?1049h");
        assert_eq!(
            screen.view().continues,
            [false, false],
            "the alternate screen has no rows above it"
        );
    }
}
