//! Redraws: output that turns any viewer's terminal into a copy of the agent's screen.

use std::io::Write;
use std::ops::Range;

use alacritty_terminal::grid::{Charsets, Cursor, Dimensions, Row};
use alacritty_terminal::index::Column;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};
use alacritty_terminal::vte::ansi::{CharsetIndex, Color, NamedColor, StandardCharset};

use crate::kept_modes::{ActiveCharset, ModifyOtherKeys};
use crate::program_status::STATUS_QUERY;
use crate::read::{AllRows, cell_text, is_blank, is_spacer};
use crate::sequences::TitleNegotiation;
use crate::{REDRAW_SCROLLBACK_ROWS, Screen, title_has_text, write_title_body};

/// Plain pen, ASCII in G0 and G1 with G0 in use, whole-screen scrolling region, origin mode off,
/// wrap on, insert and newline modes off, and the initial modifyOtherKeys setting.
const DRAW_SETTINGS: &[u8] = b"\x1b[0m\x1b]8;;\x1b\\\x1b(B\x1b)B\x0f\x1b[r\
    \x1b[?6l\x1b[?7h\x1b[4l\x1b[20l\x1b[>4m";

/// End host synchronization, hide the cursor, and clear the visible area using absolute positions.
pub(crate) const HELD_VIEW_START: &[u8] =
    b"\x1b[?2026l\x1b[?25l\x1b[0m\x1b]8;;\x1b\\\x1b(B\x0f\x1b[?6l\x1b[H\x1b[J";
pub(crate) const RESET_PEN: &[u8] = b"\x1b[0m\x1b]8;;\x1b\\";

/// DEC private modes a redraw sets as the CLI left them, on or off.
const DEC_MODES: [(u16, TermMode); 4] = [
    (25, TermMode::SHOW_CURSOR),
    (1, TermMode::APP_CURSOR),
    (2004, TermMode::BRACKETED_PASTE),
    (1004, TermMode::FOCUS_IN_OUT),
];

impl Screen {
    /// A redraw. With `keep_scrollback` the viewer's own scrollback stays; with
    /// `include_scrollback` up to [`REDRAW_SCROLLBACK_ROWS`] rows of the agent's scrollback come
    /// before the screen.
    pub fn redraw(&self, keep_scrollback: bool, include_scrollback: bool) -> Vec<u8> {
        Redraw::build(
            self,
            keep_scrollback,
            replayed_scrollback(include_scrollback),
            Layout::SameSize,
        )
        .with_viewer_title()
    }

    /// Draws the grid in the top left of a terminal with at least as many rows and columns.
    /// The outer margins are cleared and scrollback follows the same options as [`Self::redraw`].
    /// Feed later output to the canonical screen and draw from it again to keep its wrapping
    /// and scrolling geometry.
    pub fn redraw_in_viewport(&self, keep_scrollback: bool, include_scrollback: bool) -> Vec<u8> {
        Redraw::build(
            self,
            keep_scrollback,
            replayed_scrollback(include_scrollback),
            Layout::Viewport,
        )
        .with_viewer_title()
    }

    /// Draws a full frame in the buffer already selected by Attach, preserving host scrollback.
    /// A viewport draw places the grid at the top left of a larger terminal.
    pub fn redraw_for_attach(&self, viewport: bool, include_scrollback: bool) -> Vec<u8> {
        let layout = if viewport {
            Layout::Viewport
        } else {
            Layout::SameSize
        };
        let mut redraw = Redraw::new(self);
        redraw.put(b"\x1b[?2026l");
        redraw.start(true);
        redraw
            .draw(replayed_scrollback(include_scrollback), layout)
            .with_viewer_title()
    }

    /// Overwrites the visible rows in the active buffer of a terminal at least as large as the
    /// grid. Clears stale row tails and restores the grid's cursor and interactive modes.
    pub fn redraw_in_viewport_update(&self) -> Vec<u8> {
        let mut redraw = Redraw::new(self);
        redraw.put(DRAW_SETTINGS);
        let mut rows = self.all_rows();
        rows.keep_newest_scrollback(0);
        write_viewport_rows(&mut redraw.out, &rows, true);
        redraw.cursor(Layout::Viewport);
        redraw.modes();
        redraw.with_viewer_title()
    }

    /// Draws one viewport starting `offset` rows above the live view, clamped to the active
    /// grid's readable scrollback. Uses the selected host buffer and hides its cursor, leaving
    /// input modes in place. The host must be at least as large as the grid.
    pub fn redraw_scrollback_view(&self, offset: usize) -> Vec<u8> {
        let mut redraw = Redraw::new(self);
        let rows = self.readable_rows();
        redraw.put(HELD_VIEW_START);
        write_positioned_rows(&mut redraw.out, &rows, rows.viewport_start(offset), false);
        redraw.out
    }

    /// A redraw with the whole scrollback, for a checkpoint. Taken at a clean point
    /// ([`Screen::at_clean_point`]), it rebuilds the rows, cursor, pen, CLI title, title negotiation,
    /// charsets and modes on an empty screen of the same size and scrollback.
    pub fn redraw_with_all_scrollback(&self) -> Vec<u8> {
        let mut out = Redraw::build(self, false, usize::MAX, Layout::SameSize).out;
        // Preserve MSG-33 on replay without changing the mode or any viewer's redraw.
        if self.paste_suspended() {
            out.extend_from_slice(b"\x1b[?2004h\x1b[?2004l");
        }
        // Their order restores whether the current title was set before or after the question.
        if self.title_negotiation == TitleNegotiation::Eligible {
            out.extend_from_slice(STATUS_QUERY);
        }
        self.write_title(&mut out, None);
        if self.title_negotiation == TitleNegotiation::Asked {
            out.extend_from_slice(STATUS_QUERY);
        }
        out
    }

    /// The viewer's title as a sanitized OSC sequence, or empty bytes without a nonblank title.
    pub fn title_output(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write_viewer_title(&mut out);
        out
    }

    fn write_viewer_title(&self, out: &mut Vec<u8>) {
        let glyph = if self.title_negotiation == TitleNegotiation::Eligible {
            self.status_glyph.as_deref()
        } else {
            None
        };
        self.write_title(out, glyph);
    }

    fn write_title(&self, out: &mut Vec<u8>, status_glyph: Option<&str>) {
        if let Some(title) = &self.terminal.title
            && title_has_text(title)
        {
            let title = title.replace(char::is_control, "");
            out.extend_from_slice(b"\x1b]2;");
            write_title_body(out, title.as_bytes(), status_glyph);
            out.extend_from_slice(b"\x1b\\");
        }
    }
}

fn replayed_scrollback(include_scrollback: bool) -> usize {
    if include_scrollback {
        REDRAW_SCROLLBACK_ROWS
    } else {
        0
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    SameSize,
    Viewport,
}

/// A redraw being written.
struct Redraw<'a> {
    screen: &'a Screen,
    out: Vec<u8>,
}

impl<'a> Redraw<'a> {
    fn new(screen: &'a Screen) -> Self {
        let grid = screen.terminal.grid();
        let capacity = 2 * grid.columns() * grid.screen_lines();
        Redraw {
            screen,
            out: Vec::with_capacity(capacity),
        }
    }

    fn build(screen: &'a Screen, keep_scrollback: bool, replayed: usize, layout: Layout) -> Self {
        let mut redraw = Redraw::new(screen);
        redraw.put(b"\x1b[?2026l\x1b[?1049l");
        redraw.start(keep_scrollback);
        if screen.on_alternate_screen() {
            redraw.put(b"\x1b[?1049h\x1b[H\x1b[J");
        }
        redraw.draw(replayed, layout)
    }

    fn draw(mut self, replayed: usize, layout: Layout) -> Self {
        let mut rows = self.screen.all_rows();
        rows.keep_newest_scrollback(replayed);
        match layout {
            Layout::SameSize => write_rows(&mut self.out, &rows),
            Layout::Viewport => write_viewport_rows(&mut self.out, &rows, false),
        }
        self.saved_cursor();
        self.cursor(layout);
        self.modes();
        self
    }

    fn with_viewer_title(mut self) -> Vec<u8> {
        self.screen.write_viewer_title(&mut self.out);
        self.out
    }

    fn put(&mut self, bytes: &[u8]) {
        self.out.extend_from_slice(bytes);
    }

    /// Erase from the top left down so the visible rows stay out of scrollback. Restore tab stops
    /// and optionally clear the viewer's existing scrollback.
    fn start(&mut self, keep_scrollback: bool) {
        self.put(DRAW_SETTINGS);
        self.put(b"\x1b[H\x1b[J\x1b[3g");
        for column in self.screen.tab_stops.columns() {
            write!(self.out, "\x1b[1;{}H\x1bH", column + 1).unwrap();
        }
        self.put(b"\x1b[H");
        if !keep_scrollback {
            self.put(b"\x1b[3J");
        }
    }

    /// The saved cursor: placed, given its pen and charsets, saved, and the pen reset after.
    fn saved_cursor(&mut self) {
        let saved: &Cursor<Cell> = &self.screen.terminal.grid().saved_cursor;
        let (line, column) = (saved.point.line.0.max(0) + 1, saved.point.column.0 + 1);
        write!(self.out, "\x1b[{line};{column}H").unwrap();
        write_pen(&mut self.out, &saved.template);
        write_charsets(&mut self.out, &saved.charsets);
        self.put(b"\x1b7\x1b[0m\x1b(B\x1b)B");
    }

    /// The scrolling region and origin mode, then the cursor, relative to the region when origin
    /// mode is on. A same-size redraw restores a pending wrap by writing the margin's cell again.
    fn cursor(&mut self, layout: Layout) {
        let screen = self.screen;
        let grid = screen.terminal.grid();
        let region = screen.modes.scroll_region.or_else(|| {
            let rows = grid.screen_lines();
            (layout == Layout::Viewport && rows > 1).then_some((1, rows as u16))
        });
        if let Some((top, bottom)) = region {
            write!(self.out, "\x1b[{top};{bottom}r").unwrap();
        }
        let origin = screen.terminal.has(TermMode::ORIGIN);
        if origin {
            self.put(b"\x1b[?6h");
        }
        let cursor = &grid.cursor;
        let top = if origin {
            region.map_or(1, |(top, _)| i32::from(top))
        } else {
            1
        };
        let line = cursor.point.line.0.max(0) + 2 - top;
        if layout == Layout::Viewport || !cursor.input_needs_wrap {
            write!(self.out, "\x1b[{line};{}H", cursor.point.column.0 + 1).unwrap();
            return;
        }
        let row = &grid[cursor.point.line];
        let mut margin = grid.columns() - 1;
        if row[Column(margin)].flags.contains(Flags::WIDE_CHAR_SPACER) {
            margin -= 1;
        }
        let cell = &row[Column(margin)];
        write!(self.out, "\x1b[{line};{}H", margin + 1).unwrap();
        self.put(sgr(cell, false).as_bytes());
        self.put(cell_text(cell).as_str().as_bytes());
    }

    /// Drawing, key and paste modes; the keyboard flags of the screen in use; modifyOtherKeys
    /// (DRAW_SETTINGS put it at the initial setting); the cursor's charsets; the pen.
    fn modes(&mut self) {
        let screen = self.screen;
        let terminal = &screen.terminal;
        if !terminal.has(TermMode::LINE_WRAP) {
            self.put(b"\x1b[?7l");
        }
        if terminal.has(TermMode::INSERT) {
            self.put(b"\x1b[4h");
        }
        if terminal.has(TermMode::LINE_FEED_NEW_LINE) {
            self.put(b"\x1b[20h");
        }
        for (number, mode) in DEC_MODES {
            let on_off = if terminal.has(mode) { 'h' } else { 'l' };
            write!(self.out, "\x1b[?{number}{on_off}").unwrap();
        }
        self.out.extend_from_slice(&screen.mouse_modes());
        let on_off = match terminal.has(TermMode::ALTERNATE_SCROLL) {
            true => 'h',
            false => 'l',
        };
        write!(self.out, "\x1b[?1007{on_off}").unwrap();
        self.put(match terminal.has(TermMode::APP_KEYPAD) {
            true => b"\x1b=",
            false => b"\x1b>",
        });
        let keyboard = &screen.modes.keyboard;
        let flags = match screen.on_alternate_screen() {
            true => keyboard.alternate(),
            false => keyboard.main(),
        };
        write!(self.out, "\x1b[={flags};1u").unwrap();
        match screen.modes.modify_other_keys {
            ModifyOtherKeys::Initial => {}
            ModifyOtherKeys::Level(level) => write!(self.out, "\x1b[>4;{level}m").unwrap(),
            ModifyOtherKeys::Disabled => self.put(b"\x1b[>4n"),
        }
        let cursor = &terminal.grid().cursor;
        write_charsets(&mut self.out, &cursor.charsets);
        self.out.push(match screen.modes.active_charset {
            ActiveCharset::G0 => 0x0f,
            ActiveCharset::G1 => 0x0e,
        });
        write_pen(&mut self.out, &cursor.template);
    }
}

/// Every row in `rows`. A row that wraps is written to the right margin, so that the viewer's
/// terminal wraps into the next; the others end with a line break.
fn write_rows(out: &mut Vec<u8>, rows: &AllRows<'_>) {
    let cols = rows.grid.columns();
    // TERM-22: start() erased the grid already. With no selected history, plain trailing
    // rows need no line feeds that could scroll content into a shorter viewer's history.
    // Keep every nondefault cell and both sides of a soft wrap (TERM-33).
    let blank = Cell::default();
    let end = if rows.scrollback() == 0 {
        (0..rows.len())
            .rfind(|&y| {
                rows.wraps(y)
                    || (y > 0 && rows.wraps(y - 1))
                    || rows.with_row(y, |row| (0..cols).any(|x| row[Column(x)] != blank))
            })
            .map_or(0, |y| y + 1)
    } else {
        rows.len()
    };
    let mut wrapped_into = false;
    for y in 0..end {
        let wraps = rows.wraps(y);
        // A row the one above wrapped into starts with a character, even a space, to make the wrap.
        let to_margin = wraps || wrapped_into;
        rows.with_row(y, |row| write_row(out, row, cols, to_margin, 0..0));
        if !wraps && y + 1 < end {
            out.extend_from_slice(b"\x1b[0m\x1b]8;;\x1b\\\r\n");
        }
        wrapped_into = wraps;
    }
    out.extend_from_slice(RESET_PEN);
}

/// Write scrollback rows at the top and scroll them out from the physical bottom, then draw the
/// viewport.
fn write_viewport_rows(out: &mut Vec<u8>, rows: &AllRows<'_>, erase_tail: bool) {
    let cols = rows.grid.columns();
    let scrollback = rows.scrollback();
    for y in 0..scrollback {
        out.extend_from_slice(b"\x1b[H");
        rows.with_row(y, |row| write_row(out, row, cols, false, 0..0));
        // CUP clamps the row to the physical bottom, where Index scrolls the full screen.
        out.extend_from_slice(b"\x1b[0m\x1b[65535;1H\x1bD");
    }
    write_positioned_rows(out, rows, scrollback, erase_tail);
}

/// Place one viewport explicitly so the host terminal's line endings never decide where the
/// grid wraps.
fn write_positioned_rows(out: &mut Vec<u8>, rows: &AllRows<'_>, first: usize, erase_tail: bool) {
    let cols = rows.grid.columns();
    for line in 0..rows.grid.screen_lines() {
        let end = rows.with_row(first + line, |row| {
            write_positioned_row(out, line, row, cols, 0..0)
        });
        // A full row on an equally wide terminal leaves the cursor on its last cell.
        if erase_tail && end < cols {
            out.extend_from_slice(b"\x1b[0m\x1b[K");
        }
    }
    out.extend_from_slice(RESET_PEN);
}

pub(crate) fn write_positioned_row(
    out: &mut Vec<u8>,
    line: usize,
    row: &Row<Cell>,
    cols: usize,
    highlighted: Range<usize>,
) -> usize {
    write!(out, "\x1b[{};1H", line + 1).unwrap();
    write_row(out, row, cols, false, highlighted)
}

/// One row, with pen and link changes only where they change: to the margin, or to its last
/// cell that draws something.
fn write_row(
    out: &mut Vec<u8>,
    row: &Row<Cell>,
    cols: usize,
    to_margin: bool,
    highlighted: Range<usize>,
) -> usize {
    let end = match to_margin {
        true => cols,
        false => (0..cols)
            .rposition(|x| highlighted.contains(&x) || !is_blank(&row[Column(x)]))
            .map_or(0, |x| x + 1),
    };
    let mut pen = String::new();
    let mut link: Option<Hyperlink> = None;
    let mut written = 0;
    for x in 0..end {
        let cell = &row[Column(x)];
        let selected = highlighted.contains(&x);
        // A leading wide spacer is an empty position at the right margin that can be highlighted.
        if is_spacer(cell) && !(selected && cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER)) {
            continue;
        }
        let cell_pen = sgr(cell, selected);
        if cell_pen != pen {
            out.extend_from_slice(cell_pen.as_bytes());
            pen = cell_pen;
        }
        let cell_link = cell.hyperlink();
        if link_key(cell_link.as_ref()) != link_key(link.as_ref()) {
            write_link(out, cell_link.as_ref());
            link = cell_link;
        }
        out.extend_from_slice(cell_text(cell).as_str().as_bytes());
        written = x + 1 + usize::from(cell.flags.contains(Flags::WIDE_CHAR));
    }
    if link.is_some() {
        write_link(out, None);
    }
    written
}

/// The ID the CLI gave a link: the IDs alacritty makes up itself mean nothing to a viewer.
fn given_id(link: &Hyperlink) -> Option<&str> {
    let id = link.id();
    (!id.ends_with("_alacritty")).then_some(id)
}

/// What tells two links apart for a viewer.
fn link_key(link: Option<&Hyperlink>) -> Option<(Option<&str>, &str)> {
    link.map(|link| (given_id(link), link.uri()))
}

fn write_link(out: &mut Vec<u8>, link: Option<&Hyperlink>) {
    let Some(link) = link else {
        return out.extend_from_slice(b"\x1b]8;;\x1b\\");
    };
    let params = given_id(link)
        .map(|id| format!("id={id}"))
        .unwrap_or_default();
    write!(out, "\x1b]8;{params};{}\x1b\\", link.uri()).unwrap();
}

/// The pen of `template`: SGR and hyperlink.
fn write_pen(out: &mut Vec<u8>, template: &Cell) {
    out.extend_from_slice(sgr(template, false).as_bytes());
    write_link(out, template.hyperlink().as_ref());
}

fn write_charsets(out: &mut Vec<u8>, charsets: &Charsets) {
    let slots = [
        CharsetIndex::G0,
        CharsetIndex::G1,
        CharsetIndex::G2,
        CharsetIndex::G3,
    ];
    for (slot, designator) in slots.into_iter().zip(['(', ')', '*', '+']) {
        let final_byte = match charsets[slot] {
            StandardCharset::Ascii => 'B',
            StandardCharset::SpecialCharacterAndLineDrawing => '0',
        };
        write!(out, "\x1b{designator}{final_byte}").unwrap();
    }
}

/// The SGR sequence for a cell's look, from a reset pen. Selection reverses its colours.
fn sgr(cell: &Cell, selected: bool) -> String {
    let mut flags = cell.flags;
    if selected {
        flags.toggle(Flags::INVERSE);
    }
    let underline = [
        (Flags::UNDERLINE, "4"),
        (Flags::DOUBLE_UNDERLINE, "4:2"),
        (Flags::UNDERCURL, "4:3"),
        (Flags::DOTTED_UNDERLINE, "4:4"),
        (Flags::DASHED_UNDERLINE, "4:5"),
    ]
    .into_iter()
    .find(|&(flag, _)| flags.contains(flag));
    let attributes = [(Flags::BOLD, "1"), (Flags::DIM, "2"), (Flags::ITALIC, "3")]
        .into_iter()
        .chain(underline)
        .chain([
            (Flags::INVERSE, "7"),
            (Flags::HIDDEN, "8"),
            (Flags::STRIKEOUT, "9"),
        ])
        .filter(|&(flag, _)| flags.contains(flag));
    let mut parts = vec![String::from("0")];
    parts.extend(attributes.map(|(_, code)| code.to_owned()));
    parts.extend(colour(cell.fg, 30));
    parts.extend(colour(cell.bg, 40));
    parts.extend(
        cell.underline_color()
            .and_then(|underline| colour(underline, 50)),
    );
    format!("\x1b[{}m", parts.join(";"))
}

/// The SGR parameters for `colour`, where `base` is 30 (foreground), 40 (background) or 50
/// (underline); None for a default colour.
fn colour(colour: Color, base: usize) -> Option<String> {
    let palette = match colour {
        Color::Indexed(index) => return Some(format!("{};5;{index}", base + 8)),
        Color::Spec(rgb) => return Some(format!("{};2;{};{};{}", base + 8, rgb.r, rgb.g, rgb.b)),
        Color::Named(named) => named as usize,
    };
    // A dim named colour is drawn as the plain one.
    let first_dim = NamedColor::DimBlack as usize;
    let palette = match palette {
        0..=15 => palette,
        dim if (first_dim..first_dim + 8).contains(&dim) => dim - first_dim,
        _ => return None,
    };
    Some(match palette {
        _ if base == 50 => format!("58;5;{palette}"),
        0..=7 => (base + palette).to_string(),
        bright => (base + 52 + bright).to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::*;

    #[test]
    fn redraw_carries_the_modes_a_viewer_needs() {
        let mut screen = Screen::new(20, 5, 0);
        screen.feed(b"\x1b[?2004h\x1b[?1h\x1b[?25l\x1b[?1000h\x1b[?1006h");
        let redraw = String::from_utf8(screen.redraw(false, true)).unwrap();
        assert!(
            redraw.contains("\x1b[?2004h")
                && redraw.contains("\x1b[?1h")
                && redraw.contains("\x1b[?25l")
        );
        let mut viewer = Screen::new(20, 5, 0);
        viewer.feed(redraw.as_bytes());
        assert!(viewer.reports_mouse());
        assert_eq!(
            viewer.encode_wheel(20, 5, -240, 12).as_deref(),
            Some(&b"\x1b[<77;20;5M\x1b[<77;20;5M"[..])
        );
        assert_eq!(viewer.encode_wheel(21, 5, 120, 0), None);
        viewer.feed(b"\x1b[?1006l");
        assert_eq!(
            viewer.encode_wheel(20, 5, 120, 16).as_deref(),
            Some(&b"\x1b[Mp4%"[..])
        );
        viewer.resize(250, 5);
        assert_eq!(viewer.encode_wheel(250, 5, 120, 0), None);
        viewer.feed(b"\x1b[?1005h");
        assert_eq!(
            viewer.encode_wheel(250, 5, 120, 0).as_deref(),
            Some("\x1b[M`Ě%".as_bytes())
        );
    }

    #[test]
    fn blank_grid_tails_do_not_scroll_old_content_when_the_viewer_is_shorter() {
        // TERM-22, TERM-33: the CLI starts at 80x24; the first Attach grows the canonical grid before its redraw.
        let mut source = Screen::new(80, 24, 1000);
        for n in 1..=40 {
            source.feed(format!("HIST-{n:04}\r\n").as_bytes());
        }
        source.feed(b"\x1b[H\x1b[0JFRAME-1\r\nINPUT-1");
        source.resize(104, 59);
        assert_eq!(source.scrollback_rows(), 0);

        let mut equal_size = Screen::new(104, 59, 1000);
        equal_size.feed(&source.redraw(true, true));
        assert_eq!(equal_size.view(), source.view());
        assert_eq!(equal_size.cursor(), source.cursor());

        // A public VS Code dimension override cannot enlarge a pane that is already 57 rows.
        let mut viewer = Screen::new(104, 57, 1000);
        viewer.feed(&source.redraw(true, true));
        let next = b"\x1b[H\x1b[0JFRAME-2\r\nINPUT-2";
        source.feed(next);
        viewer.feed(next);
        source.resize(108, 57);
        viewer.resize(108, 57);
        viewer.feed(&source.redraw(true, false));

        assert_eq!(
            viewer.scrollback_rows(),
            0,
            "cleared grid tails are not history"
        );
        assert_eq!(viewer.text(1000), source.text(1000));
        assert_eq!(viewer.cursor(), source.cursor());
    }

    #[test]
    fn a_redraw_keeps_styled_or_wrapped_tail_rows() {
        // TERM-22: a space with a background, decoration, link, or wrap is not an omitted tail.
        for content in [
            &b"\x1b[5;1H\x1b[44m \x1b[0m"[..],
            &b"\x1b[5;1H\x1b[4m \x1b[0m"[..],
            &b"\x1b[5;1H\x1b]8;;https://example.test\x1b\\ \x1b]8;;\x1b\\"[..],
            &b"\x1b[4;1H           "[..],
        ] {
            let mut source = Screen::new(10, 5, 100);
            source.feed(content);
            let mut viewer = Screen::new(10, 5, 100);
            viewer.feed(b"old content");
            viewer.feed(&source.redraw(false, true));
            assert_eq!(viewer.view(), source.view());
            assert_eq!(viewer.cursor(), source.cursor());
        }
    }

    #[test]
    fn a_redraw_replaying_history_keeps_its_blank_grid_tail() {
        // TERM-33: replay still needs the whole grid to push the selected history above it.
        let mut source = Screen::new(20, 4, 100);
        for n in 0..10 {
            source.feed(format!("row-{n}\r\n").as_bytes());
        }
        source.feed(b"\x1b[H\x1b[0Jcurrent");
        let history = source.scrollback_rows();
        assert!(history > 0);
        let redraw = source.redraw(false, true);
        assert_eq!(
            redraw.iter().filter(|&&byte| byte == b'\n').count(),
            history + 3
        );
        let mut viewer = Screen::new(20, 4, 100);
        viewer.feed(&redraw);
        assert_eq!(viewer.text(100), source.text(100));
        assert_eq!(viewer.view(), source.view());
        assert_eq!(viewer.cursor(), source.cursor());
    }

    #[test]
    fn a_redraw_kept_over_the_viewer_s_scrollback_adds_no_rows_to_it() {
        let mut screen = Screen::new(20, 4, 100);
        assert!(screen.title_output().is_empty());
        for n in 0..10 {
            screen.feed(format!("line {n}\r\n").as_bytes());
        }
        let mut viewer = Screen::new(20, 4, 100);
        viewer.feed(&screen.redraw(false, true));
        let shown = viewer.text(100);
        // A reconnecting viewer that keeps its scrollback gets the visible rows only.
        viewer.feed(&screen.redraw(true, false));
        assert_eq!(
            viewer.text(100),
            shown,
            "redrawing the visible rows must not move them into the viewer's scrollback"
        );

        for (cols, rows) in [(20, 6), (24, 4)] {
            let mut viewer = Screen::new(cols, rows, 100);
            viewer.feed(&screen.redraw_in_viewport(true, true));
            let history = viewer.scrollback_rows();
            let main = viewer.text(100);
            screen.feed(b"\x1b[?1049h\x1b[H\x1b[44mold frame\x1b[0m\x1b]2;attach\x07");
            viewer.feed(b"\x1b[?1049h");
            let frame = screen.redraw_for_attach(true, false);
            assert!(frame.ends_with(&screen.title_output()));
            let attached = viewer.feed(&frame);
            assert_eq!(attached.title_change.as_deref(), Some("attach"));
            screen.feed(
                "\x1b[2;1H01234567890123456789\x1b[H\x1b[Ka\t界\x1b[?1h\x1b]2;updated\x07"
                    .as_bytes(),
            );
            let frame = screen.redraw_in_viewport_update();
            assert!(frame.ends_with(&screen.title_output()));
            let updated = viewer.feed(&frame);
            assert!(viewer.on_alternate_screen());
            assert!(viewer.application_cursor_keys());
            assert_eq!(viewer.cursor(), screen.cursor());
            assert_eq!(updated.title_change.as_deref(), Some("updated"));
            assert_eq!(viewer.text(10), vec!["a       界", "01234567890123456789"]);
            viewer.feed(b"\x1b[?1049l");
            assert_eq!(viewer.scrollback_rows(), history);
            assert_eq!(viewer.text(100), main);
            let return_to_main = b"\x1b]9;4;1;50\x07\x1b[?1049l\x1b]2;main\x07\x1b]9;4;0;0\x1b\\";
            let fed = screen.feed(return_to_main);
            assert!(fed.redraw_viewers);
            assert_eq!(fed.viewer_output, return_to_main);
            assert_eq!(fed.native_activity, b"\x1b]9;4;1;50\x07\x1b]9;4;0;0\x1b\\");
            assert_eq!(screen.title_output(), b"\x1b]2;main\x1b\\");
        }
    }

    #[test]
    fn viewer_redraws_write_the_glyph_and_a_checkpoint_keeps_the_cli_title() {
        let mut screen = Screen::new(20, 4, 100);
        screen.feed(b"\x1b]7501;?\x07");
        let mut before_title = Screen::new(20, 4, 100);
        before_title.feed(&screen.redraw_with_all_scrollback());
        assert!(before_title.set_status_glyph(Some("◑".into())).is_empty());
        assert_eq!(
            before_title.feed(b"\x1b]2;topic\x07").viewer_output,
            "\x1b]2;◑ topic\x07".as_bytes()
        );

        screen.feed(b"\x1b]2;topic\x07");
        let native = b"\x1b]2;topic\x1b\\";
        let checkpoint = screen.redraw_with_all_scrollback();

        let decorated = "\x1b]2;◑ topic\x1b\\".as_bytes();
        assert_eq!(screen.set_status_glyph(Some("◑".into())), decorated);
        assert_eq!(screen.title_output(), decorated);
        for redraw in [
            screen.redraw(false, true),
            screen.redraw_for_attach(false, true),
            screen.redraw_for_attach(true, true),
            screen.redraw_in_viewport(false, true),
            screen.redraw_in_viewport_update(),
        ] {
            assert!(redraw.ends_with(decorated));
        }
        assert_eq!(screen.redraw_with_all_scrollback(), checkpoint);
        let mut restored = Screen::new(20, 4, 100);
        let fed = restored.feed(&checkpoint);
        assert_eq!(fed.title_change.as_deref(), Some("topic"));
        restored.restore_title("topic");
        assert_eq!(restored.title_output(), native);
        assert_eq!(restored.set_status_glyph(Some("◑".into())), decorated);
        assert!(restored.feed(b"\x1b]7501;?\x07").viewer_output.is_empty());
        assert_eq!(restored.title_output(), decorated);
    }

    #[test]
    fn a_redraw_with_all_scrollback_restores_every_retained_row() {
        let mut screen = Screen::new(20, 3, 2000);
        for n in 0..1500 {
            screen.feed(format!("row-{n:04} \x1b[3{}mcolour\x1b[0m\r\n", n % 8).as_bytes());
        }
        let old_checkpoint = screen.redraw_with_all_scrollback();
        screen.restore_title("native title");
        assert!(screen.feed(b"").title_change.is_none());
        let mut recovered = Screen::new(20, 3, 2000);
        recovered.feed(&old_checkpoint);
        recovered.restore_title("native title");
        let restored_title = recovered.feed(b"\x1b[22;0t\x1b]2;temporary\x07\x1b[23;0t");
        assert_eq!(restored_title.title_change.as_deref(), Some("native title"));
        let mut copy = Screen::new(20, 3, 2000);
        let restored = copy.feed(&recovered.redraw_with_all_scrollback());
        assert_eq!(restored.title_change.as_deref(), Some("native title"));
        assert_eq!(copy.text(2000), screen.text(2000));
        assert_eq!(
            copy.text(2000).first().map(String::as_str),
            Some("row-0000 colour"),
            "the oldest retained row must come back"
        );
        assert_eq!(
            copy.redraw_with_all_scrollback(),
            screen.redraw_with_all_scrollback()
        );
    }

    /// Captures the screen state that a redraw must preserve.
    fn state(
        screen: &Screen,
    ) -> (
        Vec<u8>,
        bool,
        Vec<String>,
        kept_modes::TabStops,
        kept_modes::ModifyOtherKeys,
    ) {
        let filter = &screen.modes;
        (
            screen.redraw(false, true),
            screen.on_alternate_screen(),
            screen.text(200),
            screen.tab_stops.clone(),
            filter.modify_other_keys,
        )
    }

    /// Checks that a redraw after `prefix`, followed by the remaining output, restores the agent's
    /// state. `dirty` is the viewer's initial terminal content.
    fn assert_redraw_continuation(
        prefix: &[u8],
        suffix: &[u8],
        cols: u16,
        rows: u16,
        dirty: &[u8],
    ) {
        let mut source = Screen::new(cols, rows, 100);
        source.feed(prefix);
        // Do not redraw inside a synchronized update; the actor waits for the frame to finish.
        if source.synchronized_update_deadline().is_some() {
            return;
        }
        let mut viewer = Screen::new(cols, rows, 100);
        viewer.feed(dirty);
        viewer.feed(&source.redraw(false, true));
        let fed = source.feed(suffix);
        viewer.feed(
            if fed.redraw_viewers {
                source.redraw(false, true)
            } else {
                fed.viewer_output
            }
            .as_slice(),
        );
        let shown = |bytes: &[u8]| {
            String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(60)..]).into_owned()
        };
        assert_eq!(
            state(&viewer),
            state(&source),
            "after {:?}, then {:?}",
            shown(prefix),
            shown(suffix)
        );
        let mut whole = Screen::new(cols, rows, 100);
        whole.feed(&[prefix, suffix].concat());
        assert_eq!(
            state(&source),
            state(&whole),
            "source state differs after prefix {:?}",
            shown(prefix)
        );
    }

    /// Runs [`assert_redraw_continuation`] at every split of `stream`.
    fn assert_redraw_at_every_split(stream: &[u8], cols: u16, rows: u16, dirty: &[u8]) {
        for split in 0..=stream.len() {
            assert_redraw_continuation(&stream[..split], &stream[split..], cols, rows, dirty);
        }
    }

    #[test]
    fn redraw_preserves_state_for_continued_output() {
        let dirty: &[u8] =
            b"\x1b[>4;2m\x1b[3g\x1b[1;3H\x1bH\x1b[?1049h\x1b[33mold\x1b(0\x0e\x1b[2;3r\x1b[?\
          6h\x1b[4h\x1b]8;;http://old\x1b\\x";
        let streams: [&[u8]; 17] = [
            // The active pen must keep subsequent text red.
            b"hello \x1b[31mred \x1b[1;4;38;2;1;2;3;48;5;200mmore\x1b[0m plain",
            // Split an escape sequence or UTF-8 character.
            b"before\x1b[31mAFTER \xe4\xbd\xa0\xe5\xa5\xbd \x1b]0;title\x07 done",
            // Leave an alternate screen that the viewer never entered, then enter it again.
            b"main\x1b[?1049hALT\x1b[?1049lMAIN\x1b[?1049hagain",
            // Preserve soft wraps in the screen and scrollback, including a pending wrap at the
            // margin.
            b"0123456789abcdef\r\n0123456789",
            b"one\r\ntwo\r\n0123456789abcdefghijklmnopqrstuvwxyz\r\nend 0123456789",
            // Preserve the scrolling region and origin mode.
            b"\x1b[2;4rtop\x1b[4;1Hx\ny\nz\n\x1b[?6h\x1b[1;1Hin",
            // Preserve line-drawing charsets in G0 and G1, selected by SO and SI.
            b"\x1b(0lqqk\x1b(B \x1b)0\x0eabc\x0fdef",
            // Restore the saved cursor with its pen and charset.
            b"\x1b[3;3H\x1b[1m\x1b7\x1b[0m\x1b[5;5Hx\x1b8y",
            // Preserve insert and newline modes with wrapping disabled.
            b"abcdef\x1b[1;2H\x1b[4hXY\x1b[4l\x1b[20hl1\nl2\x1b[20l\x1b[?7l0123456789abcdef",
            // Preserve hyperlinks, including one open at the split.
            b"\x1b]8;id=1;http://a\x1b\\link\x1b]8;;\x1b\\ \x1b]8;;http://b\x1b\\open",
            // Filter terminal queries from viewer output.
            b"q\x1b[6nr\x1b[cs\x1b]11;?\x07t",
            // Preserve a synchronized update.
            b"\x1b[?2026hframe\r\nline\x1b[?2026l after",
            // Preserve tab stops after clearing, setting, and clearing them again.
            b"A\x1b[3g\tZ\r\x1b[5G\x1bH\x1b[8G\x1bH\r\tB\tC\x1b[5G\x1b[g\r\tD",
            // Apply a shift to G1 immediately, even inside a CSI sequence.
            b"\x1b)0\x1b[\x0emqq\x0fqq",
            // Preserve modifyOtherKeys through set, reset, and disable sequences.
            b"A\x1b[>4;2mB\x1b[>4mC\x1b[>4;1mD\x1b[>4nE\x1b[>4;2mF",
            // Set tab stops at the cursor position inside synchronized updates, including an update
            // that returns to the main screen.
            b"\x1b[?2026h\x1b[3g\x1b[1;6H\x1bH\x1b[?2026l\r\tZ",
            b"MAIN\x1b[?1049hALT\x1b[?2026h\x1b[?1049l\x1bH\x1b[?2026lTAIL",
        ];
        for stream in streams {
            assert_redraw_at_every_split(stream, 10, 5, b"");
            assert_redraw_at_every_split(stream, 10, 5, dirty);
        }
    }

    /// modifyOtherKeys distinguishes a level, including zero, from the terminal's initial setting
    /// and from disabled. A redraw must preserve the selected state.
    #[test]
    fn a_redraw_restores_the_modify_other_keys_state_the_program_left() {
        use kept_modes::ModifyOtherKeys::{Disabled, Initial, Level};
        let cases: [(&[u8], kept_modes::ModifyOtherKeys, &[u8]); 7] = [
            (b"", Initial, b""),
            (b"\x1b[>4;2m", Level(2), b"\x1b[>4;2m"),
            (b"\x1b[>4;0m", Level(0), b"\x1b[>4;0m"),
            (b"\x1b[>4;2m\x1b[>4m", Initial, b""),
            (b"\x1b[>4;2m\x1b[>m", Initial, b""),
            (b"\x1b[>4;2m\x1b[>4n", Disabled, b"\x1b[>4n"),
            (b"\x1b[>4;2m\x1bc", Initial, b""),
        ];
        for (written, state, restored) in cases {
            let mut screen = Screen::new(20, 4, 100);
            screen.feed(written);
            assert_eq!(
                screen.modes.modify_other_keys,
                state,
                "{}",
                String::from_utf8_lossy(written)
            );
            let redraw = screen.redraw(false, false);
            // Reset to the viewer's initial setting, then restore the CLI's selected state.
            let reset = redraw
                .windows(5)
                .position(|w| w == b"\x1b[>4m")
                .expect("redraw must reset modifyOtherKeys before restoring its state");
            let after = &redraw[reset + 5..];
            let set: Vec<&[u8]> = [&b"\x1b[>4;"[..], &b"\x1b[>4n"[..]]
                .into_iter()
                .filter(|seq| after.windows(seq.len()).any(|w| w == *seq))
                .collect();
            if restored.is_empty() {
                assert!(
                    set.is_empty(),
                    "{}: redraw must preserve the initial modifyOtherKeys setting",
                    String::from_utf8_lossy(written)
                );
            } else {
                assert!(
                    after.windows(restored.len()).any(|w| w == restored),
                    "{}: not restored",
                    String::from_utf8_lossy(written)
                );
            }
        }
    }

    /// A redraw gives a viewer the kitty keyboard flags in force on the screen in use, as the CLI
    /// left them with pushes, pops and changes, each screen keeping its own, so that a viewer that
    /// comes later encodes keys as one that saw them. The CLI's query for the flags stays
    /// unanswered and unseen, and its push reaches viewers.
    #[test]
    fn a_redraw_restores_the_kitty_keyboard_flags_the_program_left() {
        let cases: [(&[u8], u8, u8); 10] = [
            (b"", 0, 0),
            (b"\x1b[>7u", 7, 0),
            (b"\x1b[>7u\x1b[>1u\x1b[<u", 7, 0),
            (b"\x1b[>7u\x1b[<5u", 0, 0),
            (b"\x1b[=5u\x1b[>7u\x1b[<u", 5, 0),
            (b"\x1b[>1u\x1b[=4;2u", 5, 0),
            (b"\x1b[>7u\x1b[=2;3u", 5, 0),
            (b"\x1b[>7u\x1b[?1049h\x1b[>3u", 7, 3),
            (b"\x1b[>7u\x1b[?1049h\x1b[>3u\x1b[?1049l", 7, 3),
            (b"\x1b[>7u\x1b[?1049h\x1b[>3u\x1bc", 0, 0),
        ];
        for (written, main, alternate) in cases {
            let shown = String::from_utf8_lossy(written);
            let mut screen = Screen::new(20, 4, 100);
            screen.feed(written);
            let keyboard = &screen.modes.keyboard;
            assert_eq!(
                (keyboard.main(), keyboard.alternate()),
                (main, alternate),
                "{shown}"
            );
            let (in_force, viewer_in_force): (u8, fn(&Screen) -> u8) =
                if screen.on_alternate_screen() {
                    (alternate, |viewer| viewer.modes.keyboard.alternate())
                } else {
                    (main, |viewer| viewer.modes.keyboard.main())
                };
            let redraw = screen.redraw(false, false);
            let restored = format!("\x1b[={in_force};1u");
            assert!(
                redraw
                    .windows(restored.len())
                    .any(|w| w == restored.as_bytes()),
                "{shown}: {}",
                String::from_utf8_lossy(&redraw)
            );
            let mut viewer = Screen::new(20, 4, 100);
            viewer.feed(&redraw);
            assert_eq!(
                viewer_in_force(&viewer),
                in_force,
                "{shown}: a viewer of the redraw"
            );
        }
        let fed = Screen::new(20, 4, 100).feed(b"\x1b[>7u\x1b[?u");
        assert!(
            fed.query_replies.is_empty(),
            "{:?}",
            String::from_utf8_lossy(&fed.query_replies)
        );
        assert_eq!(fed.viewer_output, b"\x1b[>7u");
    }

    /// A tab-stop change inside a synchronized update must not expose a partial frame.
    #[test]
    fn a_tab_stop_inside_an_update_leaves_the_update_open() {
        let mut screen = Screen::new(20, 4, 100);
        screen.feed(b"\x1b[?2026hhalf\x1bH");
        assert!(
            screen.synchronized_update_deadline().is_some(),
            "the update must remain open after setting a tab stop"
        );
        screen.feed(b" frame\x1b[?2026l");
        assert!(screen.synchronized_update_deadline().is_none());
        assert_eq!(screen.text(1), vec!["half frame"]);
    }

    #[test]
    fn a_redraw_inside_an_unfinished_sequence_continues_correctly() {
        let long = |start: &[u8], filler: u8, count: usize| [start, &vec![filler; count]].concat();
        let cases: Vec<(Vec<u8>, &[u8])> = vec![
            // Drop an oversized string as a whole.
            (long(b"\x1b]0;", b'a', 65_540), b"TAIL\x07Z"),
            (long(b"\x1b]52;c;", b'a', 1_100_000), b"TAIL\x1b\\Z"),
            // Hold a long CSI sequence until complete.
            (long(b"\x1b[", b'0', 300), b"mZ"),
            // Apply a C0 control inside a sequence exactly once.
            (b"A\x1b[31\n".to_vec(), b"mB"),
            (b"A\x1b(\n".to_vec(), b"0q"),
            // ESC abandons the pending sequence; CAN and SUB cancel it and take effect themselves.
            (b"A\x1b[31\x1b".to_vec(), b"[32mB"),
            (b"A\x1b[3\x18".to_vec(), b"1mB"),
            (b"A\x1b[3\x1a".to_vec(), b"1mB"),
            // ESC ends a string even without ST.
            (b"A\x1b]0;t\x1b".to_vec(), b"[1mZ"),
        ];
        for (prefix, suffix) in cases {
            assert_redraw_continuation(&prefix, suffix, 40, 8, b"");
            assert_redraw_continuation(&prefix, suffix, 40, 8, b"\x1b[?1049h\x1b[33mold");
        }
    }

    /// A tab only moves the cursor, so readers and viewers get what the screen shows without it.
    /// The terminal itself keeps the tab in the blank cell it started at.
    #[test]
    fn a_tab_kept_in_a_cell_draws_nothing() {
        let cases: [(&[u8], &[u8]); 6] = [
            (b"a\tb", b"a\x1b[9Gb"),
            // To a row's end, as Antigravity moves there to erase it.
            (
                b"  Line 2 of the message\r\t\t\x1b[K\x08",
                b"  Line 2 of the message\x1b[17G\x1b[K\x08",
            ),
            // From cells that draw without a character.
            (
                b"\x1b[7m          \x1b[0m\r\tX",
                b"\x1b[7m          \x1b[0m\x1b[9GX",
            ),
            (
                b"\x1b[44;4m          \x1b[0m\r\tX",
                b"\x1b[44;4m          \x1b[0m\x1b[9GX",
            ),
            // Past a row's last drawn cell.
            (b"end\t\t", b"end\x1b[17G"),
            // In rows that scrolled out of the screen.
            (
                b"\ta\r\n\tb\r\n\tc\r\n\td\r\n\te\r\n\tf",
                b"\x1b[9Ga\r\n\x1b[9Gb\r\n\x1b[9Gc\r\n\x1b[9Gd\r\n\x1b[9Ge\r\n\x1b[9Gf",
            ),
        ];
        for (tabbed, moved) in cases {
            let shown = String::from_utf8_lossy(tabbed).into_owned();
            let screen_after = |output: &[u8]| {
                let mut screen = Screen::new(24, 4, 100);
                screen.feed(output);
                screen
            };
            let (tabbed, moved) = (screen_after(tabbed), screen_after(moved));
            assert_eq!(tabbed.view(), moved.view(), "{shown:?}");
            assert_eq!(tabbed.text(50), moved.text(50), "{shown:?}");
            assert_eq!(tabbed.read(50), moved.read(50), "{shown:?}");
            assert_eq!(
                tabbed.selection_view(0).text((1, 1), (24, 4)),
                moved.selection_view(0).text((1, 1), (24, 4)),
                "{shown:?}"
            );
            let redraws = |screen: &Screen| {
                [
                    screen.redraw(false, true),
                    screen.redraw_in_viewport(false, true),
                    screen.redraw_in_viewport_update(),
                    screen.redraw_for_attach(false, true),
                    screen.redraw_for_attach(true, true),
                    screen.redraw_scrollback_view(0),
                    screen.redraw_with_all_scrollback(),
                ]
            };
            let given = redraws(&tabbed);
            assert_eq!(given, redraws(&moved), "{shown:?}");
            for redraw in [&given[0], &given[6]] {
                let copy = screen_after(redraw);
                assert_eq!(copy.view(), tabbed.view(), "{shown:?}");
                assert_eq!(copy.text(50), tabbed.text(50), "{shown:?}");
            }
        }
    }
}
