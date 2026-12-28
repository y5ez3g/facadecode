//! A headless terminal: the screen Facade Framework keeps for each agent.
//!
//! Everything the CLI writes goes through [`Screen::feed`]. The screen answers the terminal
//! queries it can, passes the rest of the output on for viewers with every query taken out, and
//! reports what the CLI said about its status ([`StatusEvent`]).
//!
//! A viewer joining late gets [`Screen::redraw`]: cells and styles, wraps, both cursors, pen,
//! charsets and modes, including the ones alacritty keeps private (scrolling region, tab stops,
//! active charset, modifyOtherKeys, kitty keyboard flags), which the screen follows itself. After
//! that the viewer takes [`ParsedOutput::viewer_output`], or a new redraw whenever
//! [`ParsedOutput::redraw_viewers`] asks for one.
//!
//! Reading: [`Screen::view`] for the visible cells and cursor, [`Screen::read`] and
//! [`Screen::text`] for the last lines. For a CLI started again in the same terminal,
//! [`Screen::leave_for_restart`] and [`Screen::reset_for_restart`] give an empty screen and a fresh
//! terminal's modes.
//!
//! Alacritty keeps the newest scrollback rows, up to 100. The screen stores older rows in compact
//! form using the rest of the 2 MiB scrollback budget. Readers see the same content wherever a row
//! is stored.

#![warn(missing_docs, unreachable_pub)]

mod compact;
mod kept_modes;
mod mouse;
mod program_status;
mod read;
mod redraw;
mod resize;
mod restart;
mod scrollback;
mod selection;
mod sequences;
mod store;
mod terminal;
mod units;
mod view;

pub use program_status::{BlockKind, ReportedState, StatusEvent, StatusReport};
pub use read::LastLines;
pub use selection::SelectionView;
pub use view::{ScreenView, VisibleCell};

use std::time::Instant;

use alacritty_terminal::term::TermMode;

use kept_modes::{KeptModes, TabStops};
use scrollback::Scrollback;
use sequences::{CursorRestore, Mark, TitleNegotiation, title_has_text};
use terminal::{Size, Terminal};
use units::Splitter;

/// How many scrollback rows a redraw for a newly opened viewer replays at most.
const REDRAW_SCROLLBACK_ROWS: usize = 1000;

/// How many scrollback rows alacritty itself holds, as full cells. Any older ones are kept compact.
const SHORT_HISTORY: usize = 100;

/// Colors supplied for replies to OSC 4, 10, 11 and 12 queries. An omitted color gets no reply.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueryColors {
    /// The default text color queried by OSC 10.
    pub foreground: Option<[u8; 3]>,
    /// The default background color queried by OSC 11.
    pub background: Option<[u8; 3]>,
    /// The cursor color queried by OSC 12.
    pub cursor: Option<[u8; 3]>,
    /// The first 16 indexed colors.
    pub ansi: [Option<[u8; 3]>; 16],
}

/// What one call to [`Screen::feed`] produced.
#[derive(Debug, Default)]
pub struct ParsedOutput {
    /// The screen's replies to terminal queries, for the CLI's input.
    pub query_replies: Vec<u8>,
    /// The title the CLI set, if it set one; empty when it reset the title.
    pub title_change: Option<String>,
    /// Output applied by this call wrote or erased cells on the cursor's current row.
    pub cursor_row_cells_written: bool,
    /// The output for viewers: whole characters and sequences, with the status glyph in titles
    /// and queries taken out.
    pub viewer_output: Vec<u8>,
    /// The complete OSC 9;4 activity sequences in this batch's viewer output, in order.
    pub native_activity: Vec<u8>,
    /// Viewers need a redraw rather than `viewer_output`: the CLI went back to the main screen,
    /// which a viewer may have kept differently.
    pub redraw_viewers: bool,
    /// What the CLI said about its status, in order. These sequences never reach viewers.
    pub status: Vec<StatusEvent>,
}

/// What a complete frame wrote on the cursor's row or another requested row.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CursorRowWrites {
    /// The frame wrote no cells on the tracked row.
    None,
    /// The input was drawn in a frame that began before the marked boundary.
    Earlier,
    /// The frame began after the marked input boundary and wrote to the tracked row.
    Current,
}

/// A status report or a complete frame. [`Screen::feed_observing`] sends these events to the
/// observer in output order.
pub enum FeedEvent<'a> {
    /// A status event in the CLI's output.
    Status {
        /// The event, such as a status report or a terminal reset.
        event: &'a StatusEvent,
        /// The byte offset of the sequence relative to the start of this feed. A negative offset means the sequence
        /// began in an earlier feed. A full terminal reset has no offset (`None`).
        start: Option<i64>,
        /// The report arrived inside an open synchronized update.
        sync_open: bool,
    },
    /// The screen after a complete frame and the [`CursorRowWrites`] value for that frame.
    Frame(&'a Screen, CursorRowWrites),
}

type FeedObserver<'a> = dyn FnMut(FeedEvent<'_>) + 'a;

fn frame_writes(written: bool, earlier: bool) -> CursorRowWrites {
    match (written, earlier) {
        (true, true) => CursorRowWrites::Earlier,
        (true, false) => CursorRowWrites::Current,
        (false, _) => CursorRowWrites::None,
    }
}

#[derive(Default, PartialEq, Eq)]
enum TimedOutUpdate {
    #[default]
    None,
    ClearOnRead,
    AwaitingClose,
}

/// One agent's terminal, without a window. It only computes; the one time it uses is the deadline
/// alacritty puts on a synchronized update.
pub struct Screen {
    terminal: Terminal,
    status_glyph: Option<String>,
    title_negotiation: TitleNegotiation,
    deferred_status_title: bool,
    earlier_frame: bool,
    timed_out_update: TimedOutUpdate,
    awaiting_sync_end: bool,
    cursor_restore: CursorRestore,
    awaiting_cursor_restore: bool,
    splitter: Splitter,
    modes: KeptModes,
    tab_stops: TabStops,
    scrollback: Scrollback,
    narrow_selector: bool,
}

impl Screen {
    /// A `cols` by `rows` terminal whose reads see up to `scrollback` rows above the screen.
    pub fn new(cols: u16, rows: u16, scrollback: usize) -> Self {
        let size = Size::new(cols, rows);
        Self::with_scrollback(size, Scrollback::with_default_split(scrollback, size.cols))
    }

    /// Creates a screen for a viewer to replay the output of [`Screen::redraw`] and any subsequent
    /// output. It keeps up to 1,000 rows of scrollback, the most a redraw can include.
    pub fn for_viewer(cols: u16, rows: u16) -> Self {
        Self::new(cols, rows, REDRAW_SCROLLBACK_ROWS)
    }

    fn with_scrollback(size: Size, scrollback: Scrollback) -> Self {
        Screen {
            terminal: Terminal::new(size, scrollback.in_alacritty, scrollback.feed()),
            status_glyph: None,
            title_negotiation: TitleNegotiation::default(),
            deferred_status_title: false,
            earlier_frame: false,
            timed_out_update: TimedOutUpdate::None,
            awaiting_sync_end: false,
            cursor_restore: CursorRestore::default(),
            awaiting_cursor_restore: false,
            splitter: Splitter::default(),
            modes: KeptModes::default(),
            narrow_selector: false,
            tab_stops: TabStops::new(size.cols),
            scrollback,
        }
    }

    /// TERM-45: from now on, where `narrow`, the screen counts as the CLI that draws it does:
    /// U+FE0F leaves a one-column emoji one column wide, and a flag's two letters take one cell.
    pub fn set_narrow_selector(&mut self, narrow: bool) {
        self.narrow_selector = narrow;
        self.terminal.term.set_selector_keeps_width(narrow);
    }

    /// Whether the screen counts as `set_narrow_selector(true)` asks, which a client that replays
    /// its redraws and output must do too.
    pub fn narrow_selector(&self) -> bool {
        self.narrow_selector
    }

    /// Sets the colors used to reply to subsequent OSC 4, 10, 11 and 12 queries.
    pub fn set_colors(&mut self, colors: QueryColors) {
        self.terminal.colors = colors;
    }

    /// Sets or clears the status glyph. When the glyph changes and the title is eligible,
    /// returns the title sequence viewers need now. This may repeat the title viewers already see.
    /// During a synchronized update the title sequence follows the output that closes it.
    pub fn set_status_glyph(&mut self, glyph: Option<String>) -> Vec<u8> {
        let glyph = glyph.and_then(|mut glyph| {
            glyph.retain(|ch| !ch.is_control());
            (!glyph.is_empty()).then_some(glyph)
        });
        if self.status_glyph == glyph {
            return Vec::new();
        }
        self.status_glyph = glyph;
        if self.synchronized_update_deadline().is_some() {
            self.deferred_status_title = true;
            return Vec::new();
        }
        self.status_title_output()
    }

    fn take_deferred_status_title(&mut self) -> Vec<u8> {
        if !self.deferred_status_title || self.synchronized_update_deadline().is_some() {
            return Vec::new();
        }
        self.deferred_status_title = false;
        self.status_title_output()
    }

    fn status_title_output(&self) -> Vec<u8> {
        if self.title_negotiation == TitleNegotiation::Eligible {
            self.title_output()
        } else {
            Vec::new()
        }
    }

    /// Seeds the native title saved alongside a checkpoint's redraw, keeping the eligibility
    /// recovered from that redraw.
    pub fn restore_title(&mut self, title: &str) {
        self.terminal.restore_title(title);
    }

    /// What the scrollback takes in memory.
    pub fn scrollback_bytes(&self) -> usize {
        self.scrollback.bytes(&self.terminal)
    }

    /// How many scrollback rows are kept.
    pub fn scrollback_rows(&self) -> usize {
        self.scrollback.rows(&self.terminal)
    }

    /// The number of columns.
    pub fn cols(&self) -> u16 {
        self.size().cols as u16
    }

    /// The number of rows.
    pub fn rows(&self) -> u16 {
        self.size().rows as u16
    }

    fn size(&self) -> Size {
        let grid = self.terminal.grid();
        Size {
            cols: alacritty_terminal::grid::Dimensions::columns(grid),
            rows: alacritty_terminal::grid::Dimensions::screen_lines(grid),
        }
    }

    /// Takes output the CLI wrote.
    pub fn feed(&mut self, bytes: &[u8]) -> ParsedOutput {
        self.feed_with(bytes, None)
    }

    /// Takes output and lets a reader see each complete frame, including changes away from the
    /// cursor row.
    pub fn feed_observing(
        &mut self,
        bytes: &[u8],
        observe: &mut dyn FnMut(FeedEvent<'_>),
    ) -> ParsedOutput {
        self.feed_with(bytes, Some(observe))
    }

    fn feed_with(
        &mut self,
        bytes: &[u8],
        mut observe: Option<&mut FeedObserver<'_>>,
    ) -> ParsedOutput {
        self.terminal.reset_damage();
        if observe.is_none() {
            self.discard_cursor_restore();
        }
        if observe.is_none() || self.timed_out_update == TimedOutUpdate::ClearOnRead {
            self.discard_timed_out_update();
        }
        let earlier_sync = self.earlier_frame && self.is_drawing();
        let rows = self.rows();
        let filtered = sequences::filter(
            &mut self.splitter,
            &mut self.modes,
            bytes,
            rows,
            self.terminal.title.as_deref().is_some_and(title_has_text),
            &mut self.title_negotiation,
            self.status_glyph.as_deref(),
            observe.is_some(),
            &mut self.cursor_restore,
        );
        // TERM-57. The new run does not close an update that the run before it left open.
        if filtered.sync_ended_at.is_some() || filtered.restarted {
            self.awaiting_sync_end = false;
        }
        let mut earlier_through = if earlier_sync {
            filtered.sync_ended_at
        } else if self.earlier_frame {
            filtered.carried_unit_ended_at
        } else {
            None
        };
        let mut status = Vec::new();
        let mut left_alternate = false;
        let mut parsed_to = 0;
        let mut new_frame = false;
        // alacritty parses up to each mark, so that the screen sees its state right there.
        for (at, start, mark) in filtered.marks {
            let on_alternate = self.on_alternate_screen();
            let sync_open = self.synchronized_update_deadline().is_some();
            let begins_update = mark == Mark::BeginSync && !sync_open;
            self.parse_output(bytes, parsed_to, at, &mut earlier_through, &mut observe);
            parsed_to = at;
            if (begins_update
                || matches!(
                    mark,
                    Mark::Status(StatusEvent::Report(_) | StatusEvent::ShellPrompt)
                ))
                && let Some(observe) = observe.as_deref_mut()
            {
                if self.timed_out_update != TimedOutUpdate::AwaitingClose
                    && !self.is_drawing()
                    && self.terminal.cells_written_since_input_boundary()
                {
                    new_frame |= self.observe_frame(observe, self.earlier_frame);
                }
                self.timed_out_update = TimedOutUpdate::None;
                self.terminal.mark_input_boundary();
            }
            // A tab stop goes where the cursor is: the frame an open synchronized update holds back
            // is drawn first, and the update opened again after, so that a redraw still waits.
            let tab_stop = matches!(mark, Mark::SetTabStop | Mark::ClearTabStop);
            let held_frame = tab_stop && self.synchronized_update_deadline().is_some();
            if held_frame {
                self.terminal.end_update();
            }
            left_alternate |= on_alternate && !self.on_alternate_screen();
            match mark {
                Mark::BeginSync => {}
                Mark::EndSync => {
                    if !self.is_drawing()
                        && let Some(observe) = &mut observe
                    {
                        self.discard_timed_out_update();
                        new_frame |= self.observe_frame(observe, self.earlier_frame);
                        self.terminal.reset_damage();
                        self.awaiting_cursor_restore = sync_open
                            && !self.terminal.has(TermMode::SHOW_CURSOR)
                            && self.terminal.cells_written_since_input_boundary();
                        if !self.awaiting_cursor_restore {
                            self.terminal.mark_input_boundary();
                        }
                    }
                }
                Mark::CursorRestored => {
                    if self.awaiting_cursor_restore
                        && self.terminal.has(TermMode::SHOW_CURSOR)
                        && let Some(observe) = &mut observe
                    {
                        new_frame |= self.observe_frame(observe, self.earlier_frame);
                    }
                    self.finish_cursor_restore();
                }
                Mark::DiscardCursorRestore => self.finish_cursor_restore(),
                Mark::SwitchScreen => self.discard_timed_out_update(),
                Mark::Reset => {
                    self.discard_timed_out_update();
                    self.tab_stops = TabStops::new(self.size().cols);
                    if let Some(observe) = observe.as_deref_mut() {
                        self.terminal.mark_input_boundary();
                        observe(FeedEvent::Status {
                            event: &StatusEvent::Reset,
                            start,
                            sync_open: self.synchronized_update_deadline().is_some(),
                        });
                    }
                    status.push(StatusEvent::Reset);
                }
                Mark::SetTabStop => self.set_tab_stop(true),
                Mark::ClearTabStop => self.set_tab_stop(false),
                Mark::ClearAllTabStops => self.tab_stops.clear_all(),
                Mark::Status(event) => {
                    if event == StatusEvent::Asked {
                        // Queued with alacritty's replies, so that they keep the queries' order.
                        self.terminal.reply(program_status::STATUS_REPLY);
                    }
                    if let Some(observe) = observe.as_deref_mut() {
                        observe(FeedEvent::Status {
                            event: &event,
                            start,
                            sync_open: self.synchronized_update_deadline().is_some(),
                        });
                    }
                    status.push(event);
                }
            }
            if held_frame {
                self.terminal.reopen_update();
            }
        }
        let on_alternate = self.on_alternate_screen();
        self.parse_output(
            bytes,
            parsed_to,
            bytes.len(),
            &mut earlier_through,
            &mut observe,
        );
        left_alternate |= on_alternate && !self.on_alternate_screen();
        if let Some(observe) = observe
            && !self.is_drawing()
            && !self.has_unfinished_unit()
            && !self.awaiting_cursor_restore
            && self.timed_out_update != TimedOutUpdate::AwaitingClose
        {
            self.observe_frame(observe, self.earlier_frame);
        }
        let requests = self.terminal.take_requests();
        let mut viewer_output = filtered.viewer_output;
        viewer_output.extend(self.take_deferred_status_title());
        ParsedOutput {
            query_replies: requests.replies,
            title_change: requests.title,
            cursor_row_cells_written: self.take_input_drawing() || new_frame,
            viewer_output,
            native_activity: filtered.native_activity,
            redraw_viewers: left_alternate,
            status,
        }
    }

    /// Marks the point at which the caller sends input. A frame already in progress counts as
    /// having started before that input.
    pub fn mark_input_boundary(&mut self) {
        self.discard_timed_out_update();
        self.discard_cursor_restore();
        self.earlier_frame = self.is_drawing() || self.has_unfinished_unit();
        if !self.earlier_frame {
            self.terminal.mark_input_boundary();
        }
    }

    fn discard_cursor_restore(&mut self) {
        self.cursor_restore = CursorRestore::default();
        self.finish_cursor_restore();
    }

    fn discard_timed_out_update(&mut self) {
        if std::mem::take(&mut self.timed_out_update) != TimedOutUpdate::None {
            self.terminal.mark_input_boundary();
        }
    }

    fn finish_cursor_restore(&mut self) {
        if std::mem::take(&mut self.awaiting_cursor_restore) {
            self.terminal.mark_input_boundary();
        }
    }

    /// Whether this frame belongs on the current side of the caller's input boundary.
    pub fn frame_follows_input_boundary(&self) -> bool {
        !self.earlier_frame
    }

    /// Classifies cell writes on a viewport row while observing the current frame.
    pub fn frame_row_writes(&self, row: usize) -> CursorRowWrites {
        frame_writes(
            self.terminal.term.row_cells_written_in_scope(row),
            self.earlier_frame,
        )
    }

    fn observe_frame(&self, observe: &mut FeedObserver<'_>, earlier: bool) -> bool {
        let writes = self.cursor_row_writes(earlier);
        observe(FeedEvent::Frame(self, writes));
        writes == CursorRowWrites::Current
    }

    fn cursor_row_writes(&self, earlier: bool) -> CursorRowWrites {
        frame_writes(
            self.terminal.cursor_row_written_since_input_boundary(),
            earlier,
        )
    }

    /// Parse any earlier frame up to its boundary before counting the later cell writes.
    fn parse_output(
        &mut self,
        bytes: &[u8],
        mut start: usize,
        end: usize,
        earlier_through: &mut Option<usize>,
        observe: &mut Option<&mut FeedObserver<'_>>,
    ) {
        if let Some(boundary) = earlier_through.take_if(|boundary| *boundary <= end) {
            self.terminal.parse(&bytes[start..boundary]);
            if !self.terminal.holds_output_back() {
                if let Some(observe) = observe {
                    self.observe_frame(observe, true);
                }
                self.earlier_frame = false;
                self.terminal.reset_damage();
                self.terminal.mark_input_boundary();
            }
            start = boundary;
        }
        self.terminal.parse(&bytes[start..end]);
    }

    fn take_input_drawing(&mut self) -> bool {
        if self.earlier_frame {
            self.mark_input_boundary();
            return false;
        }
        self.terminal.cursor_row_cells_written()
    }

    fn set_tab_stop(&mut self, stop: bool) {
        let column = self.terminal.grid().cursor.point.column.0;
        self.tab_stops.set(column, stop);
    }

    /// Ends an open synchronized update, and gives what the output it held back produced.
    pub fn end_synchronized_update(&mut self) -> ParsedOutput {
        self.end_update(false)
    }

    /// TERM-57, MSG-32, MSG-35. Makes the timed-out update visible without counting its writes
    /// toward a new frame. The display timeout alone does not let automatic delivery proceed.
    pub fn end_synchronized_update_retaining_input(&mut self) -> ParsedOutput {
        self.end_update(true)
    }

    fn end_update(&mut self, retain_input: bool) -> ParsedOutput {
        self.terminal.reset_damage();
        self.discard_cursor_restore();
        self.timed_out_update = if retain_input && !self.earlier_frame && self.is_drawing() {
            TimedOutUpdate::AwaitingClose
        } else {
            TimedOutUpdate::ClearOnRead
        };
        let on_alternate = self.on_alternate_screen();
        if self.synchronized_update_deadline().is_some() {
            self.awaiting_sync_end = true;
            self.terminal.end_update();
        }
        let requests = self.terminal.take_requests();
        ParsedOutput {
            query_replies: requests.replies,
            title_change: requests.title,
            cursor_row_cells_written: self.take_input_drawing(),
            viewer_output: self.take_deferred_status_title(),
            redraw_viewers: on_alternate && !self.on_alternate_screen(),
            ..ParsedOutput::default()
        }
    }

    /// The latest an open synchronized update can end, or None without one. A redraw waits for
    /// it, so that it shows the held-back output.
    pub fn synchronized_update_deadline(&self) -> Option<Instant> {
        self.terminal.update_deadline()
    }

    /// Whether an open synchronized update holds a frame back: what shows is the one before it. An
    /// update opened after a frame, with nothing in it yet, holds none.
    pub fn is_drawing(&self) -> bool {
        self.terminal.holds_output_back()
    }

    /// Whether a checkpoint taken now holds the whole state: the main screen shows, nothing is
    /// half-written and no synchronized update is open. The checkpoint's redraw followed by the
    /// later output then rebuilds the screen.
    pub fn at_clean_point(&self) -> bool {
        !self.on_alternate_screen() && self.output_frame_complete()
    }

    /// Whether no control sequence or synchronized update is open, even if it holds no text yet.
    pub fn output_frame_complete(&self) -> bool {
        !self.has_unfinished_unit() && self.synchronized_update_deadline().is_none()
    }

    /// MSG-35. A viewer timeout can expose an intermediate frame before the CLI closes it.
    pub fn awaiting_sync_end(&self) -> bool {
        self.awaiting_sync_end
    }

    /// Whether output has stopped inside a character, escape sequence or string.
    pub fn has_unfinished_unit(&self) -> bool {
        self.splitter.is_inside_unit()
    }

    /// MSG-33. The program enabled bracketed paste during this run and it is now off.
    pub fn paste_suspended(&self) -> bool {
        self.modes.used_paste && !self.bracketed_paste()
    }

    /// Whether pasted text must be bracketed.
    pub fn bracketed_paste(&self) -> bool {
        self.terminal.has(TermMode::BRACKETED_PASTE)
    }

    /// Whether cursor keys, Home and End send their application (SS3) sequences: DECCKM is on.
    pub fn application_cursor_keys(&self) -> bool {
        self.terminal.has(TermMode::APP_CURSOR)
    }

    /// Whether the CLI is on the alternate screen.
    pub fn on_alternate_screen(&self) -> bool {
        self.terminal.on_alternate()
    }

    /// The cursor, as column and row of the visible screen.
    pub fn cursor(&self) -> (u16, u16) {
        let point = self.terminal.grid().cursor.point;
        let row = point.line.0.max(0);
        (point.column.0 as u16, row as u16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Screen {
        /// Whether this frame printed the cell after the caller's input boundary, across reads.
        fn frame_printed_cell(&self, row: usize, column: usize) -> bool {
            self.frame_follows_input_boundary()
                && self.terminal.term.frame_printed_cell(row, column)
        }
    }

    #[test]
    fn replies_to_device_queries_pass_none_on_and_guess_no_colour() {
        let mut screen = Screen::new(20, 5, 0);
        let fed = screen.feed(b"a\x1b[cb\x1b[6nc\x1b]11;?\x07d");
        let replies = String::from_utf8_lossy(&fed.query_replies);
        assert!(
            replies.contains("\x1b[?") && replies.contains("R"),
            "expected device-attribute and cursor-position replies: {replies:?}"
        );
        assert!(
            !replies.contains("]11;"),
            "colour queries must receive no reply without a viewer theme"
        );
        assert_eq!(
            fed.viewer_output, b"abcd",
            "queries must not reach viewers and cause duplicate replies"
        );
    }

    #[test]
    fn indexed_color_replies_keep_the_query_order_and_terminator() {
        let mut screen = Screen::new(20, 5, 0);
        let mut colors = QueryColors::default();
        colors.ansi[0] = Some([0x11, 0x22, 0x33]);
        colors.ansi[15] = Some([0xaa, 0xbb, 0xcc]);
        screen.set_colors(colors);
        let fed = screen.feed(b"a\x1b]4;15;?\x1b\\b\x1b]4;7;?\x07c\x1b]4;0;?\x07d\x1b[c");
        assert_eq!(
            fed.query_replies,
            b"\x1b]4;15;rgb:aaaa/bbbb/cccc\x1b\\\x1b]4;0;rgb:1111/2222/3333\x07\x1b[?6c",
        );
        assert_eq!(fed.viewer_output, b"abcd");
    }

    #[test]
    fn only_applied_cell_writes_count_on_the_cursor_row() {
        let mut screen = Screen::new(80, 24, 0);
        assert!(
            !screen
                .feed(b"\x1b]2;first title\x07")
                .cursor_row_cells_written
        );
        assert!(screen.feed(b"input").cursor_row_cells_written);
        assert!(!screen.feed(b"\x1b[1;6H").cursor_row_cells_written);
        assert!(
            !screen
                .feed(b"\x1b7\x1b[7;1Hprogress\x1b8")
                .cursor_row_cells_written
        );
        assert!(!screen.feed(b"\x1b]2;next").cursor_row_cells_written);
        assert!(!screen.feed(b" title\x07").cursor_row_cells_written);
        assert!(!screen.feed(b"\x1b[?2026h\x1b[2K").cursor_row_cells_written);
        assert!(screen.feed(b"\x1b[?2026l").cursor_row_cells_written);
        assert!(screen.feed(b"\x1b[2K").cursor_row_cells_written);
        assert!(!screen.feed(b"\x1b[?2026hframe").cursor_row_cells_written);
        assert!(screen.end_synchronized_update().cursor_row_cells_written);
    }

    #[test]
    fn printed_glyphs_follow_frames_and_input_boundaries_across_reads() {
        let mut screen = Screen::new(16, 5, 0);
        screen.feed(b"ab");
        screen.feed(b"cd");
        assert!((0..4).all(|column| screen.frame_printed_cell(0, column)));

        screen.mark_input_boundary();
        screen.feed(b"ef");
        assert!((0..4).all(|column| !screen.frame_printed_cell(0, column)));
        let mut frames = Vec::new();
        screen.feed_observing(b"gh\x1b[?2026hij\x1b[?2026lkl", &mut |event| {
            if let FeedEvent::Frame(screen, _) = event {
                frames.push(
                    (0..12)
                        .filter(|&column| screen.frame_printed_cell(0, column))
                        .collect::<Vec<_>>(),
                );
            }
        });
        assert_eq!(frames, [vec![4, 5, 6, 7], vec![8, 9], vec![10, 11]]);
    }

    #[test]
    fn input_frames_and_reports_keep_their_output_order() {
        let mut screen = Screen::new(40, 5, 0);
        let mut observed = Vec::new();
        let mut observe = |event: FeedEvent<'_>| match event {
            FeedEvent::Status { .. } => observed.push(String::from("status")),
            FeedEvent::Frame(screen, CursorRowWrites::Current) => {
                observed.push(screen.text(1).join("\n"))
            }
            FeedEvent::Frame(_, _) => {}
        };
        let parsed = screen.feed_observing(
            b"old\x1b]7501;state=idle\x07\x1b[?2026h\r\x1b[2Kdraft\x1b[?2026l\
          \x1b[?2026h\r\x1b[2Kempty\x1b[?2026l",
            &mut observe,
        );
        assert!(parsed.cursor_row_cells_written);
        assert_eq!(observed, ["old", "status", "draft", "empty"]);
    }

    #[test]
    fn only_completed_frames_can_follow_a_report() {
        let mut screen = Screen::new(40, 5, 0);
        let mut observed = Vec::new();
        let mut observe = |event: FeedEvent<'_>| match event {
            FeedEvent::Status { .. } => observed.push(String::from("status")),
            FeedEvent::Frame(screen, CursorRowWrites::Current) => {
                observed.push(screen.text(1).join("\n"))
            }
            FeedEvent::Frame(_, _) => {}
        };
        let parsed = screen.feed_observing(b"old\x1b]7501;state=idle\x07\x1b[1;2H", &mut observe);
        assert!(
            parsed.cursor_row_cells_written,
            "the report does not erase write evidence"
        );
        screen.feed_observing(
            b"\x1b[?2026h\r\x1b[2Knew\x1b]7501;state=idle\x07",
            &mut observe,
        );
        screen.feed_observing(b"\x1b[?2026l", &mut observe);
        assert_eq!(observed, ["old", "status", "status", "new"]);
    }

    #[test]
    fn a_cursor_restored_after_sync_retains_the_frames_writes_across_reads() {
        let output = b"\x1b[?2026h\x1b[?25l\x1b[2;1Heditor\x1b[4;1H\x1b[?2026l\x1b[2;7H\x1b[?25h";
        for split in 0..=output.len() {
            let mut screen = Screen::new(20, 5, 0);
            let mut restored = 0;
            let mut viewer_output = Vec::new();
            for chunk in [&output[..split], &output[split..]] {
                let parsed = screen.feed_observing(chunk, &mut |event| {
                    if let FeedEvent::Frame(screen, CursorRowWrites::Current) = event
                        && screen.view().cursor_visible
                    {
                        assert_eq!(screen.cursor(), (6, 1));
                        assert!(screen.frame_printed_cell(1, 0));
                        restored += 1;
                    }
                });
                viewer_output.extend(parsed.viewer_output);
            }
            assert_eq!(restored, 1, "output split at {split}");
            assert_eq!(viewer_output, output);
        }
    }

    #[test]
    fn a_cursor_reveal_does_not_reuse_writes_across_output_or_input_boundaries() {
        let frame = b"\x1b[?2026h\x1b[?25l\x1b[2;1Heditor\x1b[4;1H\x1b[?2026l";
        let restore = b"\x1b[2;7H\x1b[?25h";
        for (between, input) in [
            (b"\x1b]7501;state=idle\x07".as_slice(), false),
            (b"\x1b[3;1Hnew".as_slice(), false),
            (b"".as_slice(), true),
        ] {
            let mut screen = Screen::new(20, 5, 0);
            let mut observe = |event: FeedEvent<'_>| {
                if let FeedEvent::Frame(screen, _) = event
                    && screen.cursor() == (6, 1)
                {
                    assert!(!screen.frame_printed_cell(1, 0));
                }
            };
            screen.feed_observing(frame, &mut observe);
            if input {
                screen.mark_input_boundary();
            }
            screen.feed_observing(&[between, restore].concat(), &mut observe);
            assert!(screen.view().cursor_visible);
        }
    }

    #[test]
    fn rows_of_a_timed_out_update_never_count_as_a_frame() {
        for boundary in ["none", "new frame", "input", "reset", "resize"] {
            let mut screen = Screen::new(20, 5, 0);
            let mut observe = |event: FeedEvent<'_>| {
                if let FeedEvent::Frame(_, writes) = event {
                    assert!(writes != CursorRowWrites::Current, "{boundary}");
                }
            };
            screen.feed_observing(
                b"\x1b[?2026h\x1b[?25l\x1b[2;1H\x1b[2K\x1b[4;1H",
                &mut observe,
            );
            screen.end_synchronized_update_retaining_input();
            screen.feed_observing(b"\x1b[2;1H\x1b[?25h", &mut observe);
            match boundary {
                "new frame" => {
                    screen.feed_observing(b"\x1b[?2026h", &mut observe);
                }
                "input" => screen.mark_input_boundary(),
                "reset" => {
                    screen.feed_observing(b"\x1bc", &mut observe);
                }
                "resize" => screen.resize(21, 5),
                _ => {}
            }
            screen.feed_observing(b"\x1b[?2026l", &mut observe);
        }
    }

    #[test]
    fn a_synchronized_update_is_one_frame() {
        let mut screen = Screen::new(20, 5, 0);
        screen.feed(b"\x1b[?2026hhalf");
        assert!(screen.synchronized_update_deadline().is_some());
        assert_eq!(
            screen.text(5),
            Vec::<String>::new(),
            "a synchronized update must not draw a partial frame"
        );
        screen.feed(b" frame\x1b[?2026l");
        assert!(screen.synchronized_update_deadline().is_none());
        assert_eq!(screen.text(5), vec!["half frame"]);
    }

    /// An update that begins across reads, behind the end of another, holds no frame back while
    /// nothing is in it.
    #[test]
    fn an_empty_update_that_begins_across_reads_holds_no_frame_back() {
        let mut screen = Screen::new(20, 5, 0);
        screen.feed(b"one\x1b[?2026h\x1b[Htwo");
        screen.feed(b"\x1b[?2026l\x1b[?202");
        screen.feed(b"6h");
        assert_eq!(screen.text(5), vec!["two"]);
        assert!(screen.synchronized_update_deadline().is_some());
        assert!(!screen.is_drawing(), "the new update holds nothing yet");
    }

    #[test]
    fn a_compound_start_holds_output_through_a_later_start() {
        let output = b"\x1b[?25;2026h\x1b[Htwo\x1b[?2026h";
        for cut in 0..=output.len() {
            let mut screen = Screen::new(20, 5, 0);
            screen.feed(b"one");
            screen.feed(&output[..cut]);
            screen.feed(&output[cut..]);
            assert_eq!(screen.text(5), vec!["one"], "cut at {cut}");
            assert!(screen.is_drawing(), "cut at {cut}");
        }
    }

    /// However a CLI's output comes in pieces, an update that holds nothing yet holds no frame
    /// back, and one that holds output does.
    #[test]
    fn an_update_holds_a_frame_back_however_its_output_comes_in_pieces() {
        let empty = b"one\x1b[?2026h\x1b[Htwo\x1b[?2026l\x1b[?2026h".as_slice();
        let held = b"one\x1b[?2026h\x1b[Htwo\x1b[?2026l\x1b[?2026h\x1b[Hthree".as_slice();
        for (output, drawing) in [(empty, false), (held, true)] {
            for cut in 0..=output.len() {
                let mut screen = Screen::new(20, 5, 0);
                screen.feed(&output[..cut]);
                screen.feed(&output[cut..]);
                assert_eq!(screen.text(5), vec!["two"], "cut at {cut}");
                assert!(
                    screen.synchronized_update_deadline().is_some(),
                    "cut at {cut}"
                );
                assert_eq!(screen.is_drawing(), drawing, "cut at {cut}");
            }
        }
    }

    /// A CLI may open its next update as it ends one: the frame it drew shows until output comes.
    #[test]
    fn an_update_with_nothing_in_it_holds_no_frame_back() {
        let mut screen = Screen::new(20, 5, 0);
        screen.feed(b"one\x1b[?2026h");
        assert!(screen.synchronized_update_deadline().is_some());
        assert!(!screen.is_drawing() && !screen.view().synchronized_update);
        screen.feed(b"");
        assert!(!screen.is_drawing());
        screen.feed(b"\x1b[Htwo");
        assert!(screen.is_drawing() && screen.view().synchronized_update);
        assert_eq!(screen.text(5), vec!["one"]);
        screen.feed(b"!\x1b[?2026l\x1b[?2026h");
        assert!(screen.synchronized_update_deadline().is_some() && !screen.is_drawing());
        assert_eq!(screen.text(5), vec!["two!"]);
        // Another start behind output that is held back opens none anew.
        screen.feed(b"\x1b[Hthree\x1b[?2026h");
        assert!(screen.is_drawing());
        screen.feed(b"\x1b[?2026l");
        assert!(!screen.is_drawing());
        assert_eq!(screen.text(5), vec!["three"]);
        // A tab stop shows the frame up to it: the update opened again goes on with that frame.
        screen.feed(b"\x1b[?2026h\x1b[Hfour\x1bH");
        assert!(screen.synchronized_update_deadline().is_some() && screen.is_drawing());
    }

    #[test]
    fn term_57_only_the_terminal_can_close_a_timed_out_frame_for_delivery() {
        let mut screen = Screen::new(20, 5, 0);
        screen.feed(b"\x1b[?2026hvisible");
        screen.end_synchronized_update();
        assert_eq!(screen.text(5), vec!["visible"]);
        assert!(screen.awaiting_sync_end());
        screen.feed(b"more");
        assert!(screen.awaiting_sync_end());
        screen.feed(b"\x1b[?2026l");
        assert!(!screen.awaiting_sync_end());
    }

    #[test]
    fn a_new_synchronized_frame_survives_the_old_frame_ending_in_the_same_read() {
        for split in [true, false] {
            let mut screen = Screen::new(20, 5, 0);
            screen.feed(b"> hello\x1b[?2026h\x1b7\x1b[3;1H*\x1b8");
            let close = b"\x1b[?2026l";
            let frame = b"\x1b[?2026h\r\x1b[K> hel\x1b[?2026l";
            if split {
                screen.feed(close);
                screen.feed(frame);
            } else {
                screen.feed(&[close.as_slice(), frame].concat());
            }
            assert_eq!(screen.view().cursor, (5, 0));
            assert_eq!(screen.view().rows[2][0].text(), "*");
            assert!(screen.text(5)[0].starts_with("> hel"));
            assert!(!screen.awaiting_sync_end());
        }
    }

    #[test]
    fn frame_writes_follow_printed_rows_through_scrolling() {
        for (scroll, row) in [
            (&b"\x1b[4;1H\n\x1b[2;4H"[..], 1),
            (&b"\x1b[1;1H\x1bM\x1b[4;4H"[..], 3),
        ] {
            for fresh in [false, true] {
                let mut screen = Screen::new(8, 4, 0);
                screen.feed(b"\x1b[3;3Hx");
                screen.mark_input_boundary();
                if fresh {
                    screen.feed(b"\x1b[3;3Hx");
                }
                screen.feed(scroll);
                let view = screen.view();
                assert_eq!(view.rows[row][2].text(), "x");
                assert_eq!(
                    screen.frame_row_writes(row) == crate::CursorRowWrites::Current,
                    fresh
                );
                assert_eq!(screen.frame_printed_cell(row, 2), fresh);
            }
        }
    }

    #[test]
    fn a_clean_point_is_the_main_screen_between_units_outside_a_synchronized_update() {
        let mut screen = Screen::new(20, 4, 100);
        assert!(screen.at_clean_point());
        for (unfinished, rest) in [
            (&b"\x1b[3"[..], &b"1m"[..]),
            (b"\xe2\x82", b"\xac"),
            (b"\x1b]0;title", b"\x07"),
            (b"\x1b[?2026hframe", b"\x1b[?2026l"),
            (b"\x1b[?1049h", b"\x1b[?1049l"),
        ] {
            screen.feed(unfinished);
            assert!(!screen.at_clean_point(), "{unfinished:?}");
            screen.feed(rest);
            assert!(screen.at_clean_point(), "{unfinished:?}{rest:?}");
        }
    }

    /// A CLI measures an emoji with a skin tone or a zero width joiner sequence as one glyph two
    /// columns wide, as kitty, WezTerm and Ghostty draw it. The screen keeps the whole sequence in
    /// one wide cell, so the CLI's cursor and its text agree; other widths stay as they were.
    #[test]
    fn an_emoji_sequence_takes_the_columns_of_one_emoji() {
        let cases = [
            ("👋🏽", 2, "skin tone"),
            ("👨\u{200d}👩\u{200d}👧", 2, "zero width joiners"),
            (
                "👩\u{200d}❤\u{fe0f}\u{200d}👨",
                2,
                "a joined emoji with a presentation selector",
            ),
            ("🧪", 2, "a single emoji"),
            ("🇨🇳", 2, "a flag"),
            ("中", 2, "a CJK character"),
            ("e\u{301}", 1, "a combining accent"),
        ];
        for (text, width, what) in cases {
            let mut screen = Screen::new(20, 3, 0);
            screen.feed(format!("{text}|").as_bytes());
            assert_eq!(screen.cursor(), (width + 1, 0), "{what}");
            assert_eq!(screen.text(1), vec![format!("{text}|")], "{what}");
            let view = screen.selection_view(0);
            assert_eq!(
                view.text((1, 1), (20, 1)),
                format!("{text}|"),
                "{what}: copy"
            );
            let mut copy = Screen::new(20, 3, 0);
            copy.feed(&screen.redraw(false, true));
            assert_eq!(copy.text(1), screen.text(1), "{what}: redraw");
            assert_eq!(copy.cursor(), screen.cursor(), "{what}: redraw");
        }

        // A joiner after a letter or a modifier after a letter joins nothing.
        let mut screen = Screen::new(20, 3, 0);
        screen.feed("a\u{200d}👩|".as_bytes());
        assert_eq!(screen.cursor(), (4, 0));
        let mut screen = Screen::new(20, 3, 0);
        screen.feed("a🏽|".as_bytes());
        assert_eq!(screen.cursor(), (4, 0));
    }

    /// TERM-45: for a CLI that draws it so, U+FE0F leaves the emoji one column wide, while a skin
    /// tone still widens it.
    #[test]
    fn term_45_a_screen_for_a_cli_that_draws_it_so_keeps_a_selected_emoji_narrow() {
        for (emoji, narrow, after) in [
            ("✈\u{fe0f}", true, 1),
            ("✈\u{fe0f}", false, 2),
            ("1\u{fe0f}\u{20e3}", true, 1),
            ("✌\u{1f3fd}", true, 2),
            ("😀", true, 2),
        ] {
            let mut screen = Screen::new(20, 2, 0);
            screen.set_narrow_selector(narrow);
            screen.feed(format!("{emoji}x").as_bytes());
            let view = screen.view();
            let x = view.rows[0].iter().find(|cell| cell.text() == "x").unwrap();
            assert_eq!(x.column, after, "{emoji:?} narrow {narrow}");
        }
    }

    /// TERM-45: a CLI that redraws only what changed counts the cell after a selected emoji as the
    /// emoji's, so on its screen the selector clears an old character there and leaves the cursor.
    #[test]
    fn term_45_a_narrow_selected_emoji_clears_an_old_character_after_it() {
        let row = |narrow: bool, old: &str, redraw: &str| -> String {
            let mut screen = Screen::new(12, 2, 0);
            screen.set_narrow_selector(narrow);
            screen.feed(old.as_bytes());
            screen.feed(redraw.as_bytes());
            let view = screen.view();
            view.rows[0].iter().map(|cell| cell.text()).collect()
        };
        // A flag's two letters take a cell each. The emoji drawn over the first leaves out the
        // second.
        let flag = "a \u{1f1e7}\u{1f1f7} bc";
        assert_eq!(
            row(true, flag, "\x1b[1;3H\u{2601}\u{fe0f}\x1b[1;6Hbc").trim_end(),
            "a \u{2601}\u{fe0f}  bc"
        );
        // What the CLI writes there right after still shows, with the cursor next to the emoji.
        assert_eq!(
            row(true, "abcdef", "\x1b[1;2H\u{2601}\u{fe0f}X").trim_end(),
            "a\u{2601}\u{fe0f}Xdef"
        );
        // A two-column character that starts there goes with both its cells.
        assert_eq!(
            row(true, "a \u{6f22}z", "\x1b[1;2H\u{2601}\u{fe0f}").trim_end(),
            "a\u{2601}\u{fe0f}  z"
        );
        // An emoji that is two columns wide by itself keeps what follows it.
        assert_eq!(
            row(true, "abcdef", "\x1b[1;2H\u{1f600}\u{fe0f}").trim_end(),
            "a\u{1f600}\u{fe0f}def"
        );
        // A screen that widens covers the cell with the emoji, as before.
        assert_eq!(
            row(false, "abcdef", "\x1b[1;2H\u{2601}\u{fe0f}").trim_end(),
            "a\u{2601}\u{fe0f}def"
        );
    }

    /// TERM-45: a CLI that draws a flag as one character two columns wide redraws it as one, so on
    /// its screen the two letters share a cell, and writing over either column takes the whole
    /// flag.
    #[test]
    fn term_45_a_screen_for_such_a_cli_keeps_a_flag_in_one_cell() {
        let (br, pl) = ("\u{1f1e7}\u{1f1f7}", "\u{1f1f5}\u{1f1f1}");
        // The row's characters that are not blank, each with its column.
        let shown = |narrow: bool, writes: &[&str]| -> Vec<(usize, String)> {
            let mut screen = Screen::new(10, 2, 0);
            screen.set_narrow_selector(narrow);
            for bytes in writes {
                screen.feed(bytes.as_bytes());
            }
            let view = screen.view();
            view.rows[0]
                .iter()
                .filter(|cell| !cell.text().trim().is_empty())
                .map(|cell| (cell.column, cell.text().to_string()))
                .collect()
        };
        let at = |cells: &[(usize, &str)]| -> Vec<(usize, String)> {
            cells
                .iter()
                .map(|&(column, text)| (column, text.to_string()))
                .collect()
        };
        let flags = format!("a{br}{pl}z");
        assert_eq!(
            shown(true, &[&flags]),
            at(&[(0, "a"), (1, br), (3, pl), (5, "z")])
        );
        // Without it each letter has a cell of its own.
        assert_eq!(shown(false, &[&flags])[1], (1, "\u{1f1e7}".to_string()));
        // A letter written over either column leaves the other blank.
        for (column, x) in [("\x1b[1;2Hx", 1), ("\x1b[1;3Hx", 2)] {
            assert_eq!(
                shown(true, &[&flags, column]),
                at(&[(0, "a"), (x, "x"), (3, pl), (5, "z")])
            );
        }
        // As Codex redraws an emoji one column before a flag: it writes past the two columns it
        // counts as the emoji's, and the flag leaves both its cells.
        let redraw = "\x1b[1;2H\u{2601}\u{fe0f}\x1b[1;5Hd";
        assert_eq!(
            shown(true, &[&format!("a {br}b"), redraw]),
            at(&[(0, "a"), (1, "\u{2601}\u{fe0f}"), (4, "d")])
        );
        // A third letter does not join a whole flag.
        assert_eq!(
            shown(true, &[&format!("{br}\u{1f1f5}z")]),
            at(&[(0, br), (2, "\u{1f1f5}"), (3, "z")])
        );
    }

    /// TERM-45: only a flag's two letters written one after the other widen a cell, so a joiner
    /// between them leaves a screen that does not count flags so as it was.
    #[test]
    fn term_45_a_joiner_between_two_flag_letters_widens_no_cell() {
        let mut screen = Screen::new(10, 2, 0);
        screen.feed("\u{1f1fa}\u{200d}\u{1f1f8}x".as_bytes());
        let view = screen.view();
        let x = view.rows[0].iter().find(|cell| cell.text() == "x").unwrap();
        assert_eq!(x.column, 1);
    }

    /// TERM-45: the cell cleared after a narrow emoji is blank. The CLI printed nothing there, so
    /// it takes none of the style the emoji was written in, and a mark on an old space goes too.
    #[test]
    fn term_45_the_cell_cleared_after_a_narrow_emoji_takes_no_text_style() {
        for old in ["abcdef", "ab \u{301}def"] {
            let mut screen = Screen::new(12, 2, 0);
            screen.set_narrow_selector(true);
            screen.feed(old.as_bytes());
            screen.feed("\x1b[1;2H\x1b[4;7;9m\u{2601}\u{fe0f}\x1b[0m".as_bytes());
            use alacritty_terminal::index::{Column, Line};
            let cell = &screen.terminal.term.grid()[Line(0)][Column(2)];
            assert!(crate::read::is_blank(cell), "{old:?}: {cell:?}");
        }
    }

    /// U+FE0F turns a one-column emoji character into a color emoji two columns wide, as the CLIs
    /// measure it and kitty, WezTerm and Ghostty draw it. The screen widens that cell. A skin tone
    /// on a one-column emoji character widens it too, and the joined sequences built on them stay
    /// in it.
    #[test]
    fn a_presentation_selector_widens_a_one_column_emoji() {
        let cases = [
            ("❤\u{fe0f}", 2, "a heart"),
            ("⚠\u{fe0f}", 2, "a warning sign"),
            ("✔\u{fe0f}", 2, "a check mark"),
            ("➡\u{fe0f}", 2, "an arrow"),
            ("✌🏽", 2, "a skin tone on a one-column hand"),
            ("❤\u{fe0f}\u{200d}🔥", 2, "a joined heart"),
            ("🏳\u{fe0f}\u{200d}🌈", 2, "a joined flag"),
            ("1\u{fe0f}\u{20e3}", 2, "a keycap"),
            ("❤", 1, "a heart without the selector"),
            ("❤\u{fe0e}", 1, "a heart with the text selector"),
            ("a\u{fe0f}", 1, "a letter with the selector"),
        ];
        for (text, width, what) in cases {
            let mut screen = Screen::new(20, 3, 0);
            screen.feed(format!("{text}|").as_bytes());
            assert_eq!(screen.cursor(), (width + 1, 0), "{what}");
            assert_eq!(screen.text(1), vec![format!("{text}|")], "{what}");
            let view = screen.selection_view(0);
            assert_eq!(
                view.text((1, 1), (20, 1)),
                format!("{text}|"),
                "{what}: copy"
            );
            let mut copy = Screen::new(20, 3, 0);
            copy.feed(&screen.redraw(false, true));
            assert_eq!(copy.text(1), screen.text(1), "{what}: redraw");
            assert_eq!(copy.cursor(), screen.cursor(), "{what}: redraw");
        }
    }

    /// A widened emoji follows the rules of a wide character at the right margin.
    #[test]
    fn a_widened_emoji_keeps_to_the_margins() {
        // In the last column, the emoji moves to the next row like a wide character that does not
        // fit.
        let mut screen = Screen::new(10, 3, 0);
        screen.feed("123456789❤\u{fe0f}|".as_bytes());
        assert_eq!(screen.cursor(), (3, 1));
        assert_eq!(screen.text(2), vec!["123456789❤\u{fe0f}|"]);
        let view = screen.selection_view(0);
        assert_eq!(view.text((1, 1), (10, 2)), "123456789❤\u{fe0f}|");
        let mut copy = Screen::new(10, 3, 0);
        copy.feed(&screen.redraw(false, true));
        assert_eq!(copy.text(2), screen.text(2));
        assert_eq!(copy.cursor(), screen.cursor());

        // In the column before the last, it fills the row and the next character wraps.
        let mut screen = Screen::new(10, 3, 0);
        screen.feed("12345678❤\u{fe0f}|".as_bytes());
        assert_eq!(screen.cursor(), (1, 1));
        assert_eq!(screen.text(2), vec!["12345678❤\u{fe0f}|"]);

        // Without automatic wrapping, an emoji in the last column stays one column wide.
        let mut screen = Screen::new(10, 3, 0);
        screen.feed("\x1b[?7l123456789❤\u{fe0f}".as_bytes());
        assert_eq!(screen.cursor(), (9, 0));
        assert_eq!(screen.text(1), vec!["123456789❤\u{fe0f}"]);

        // Its second column clears a wide character it overwrites.
        let mut screen = Screen::new(10, 3, 0);
        screen.feed("中中\rx❤\u{fe0f}|".as_bytes());
        assert_eq!(screen.cursor(), (4, 0));
        assert_eq!(screen.text(1), vec!["x❤\u{fe0f}|"]);
    }
}
