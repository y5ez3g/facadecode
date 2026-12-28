//! Reads a CLI's input box from the cells its screen shows. Each reader knows one layout a CLI
//! was recorded drawing. It uses the terminal cursor or a drawn cursor recognized by the rule to
//! find the input box and tell whether it is empty or holds a draft. A menu or question of the
//! CLI's own can read `interaction` when there is no input box. A rule can also recognize a
//! live notice next to its input box as `interaction`. Other unrecognized screens read `unknown`.
//! A reading comes from the screen alone and never means that input may be typed.

mod composer;
mod paste;
mod probe;

use std::borrow::Cow;
use std::ops::Range;

use facade_base::model::{
    agent::WaitKind,
    terminal::{HiddenRows, InputInfo, InputState},
};
use facade_screen::{CursorRowWrites, ScreenView, VisibleCell};
use regex::Regex;
use unicode_normalization::{UnicodeNormalization, is_nfc};

use crate::{
    ArgumentHint, BoxInput, CountedScroll, Editor, EditorBand, EditorLiveNotice, EditorRail, Frame,
    FrameSides, InputRule, Menu, MenuLinePattern, PasteRule, Prompt, Question, Scrolled,
};

pub use paste::{
    Pasted, could_be_paste_prefix, is_full_draft, is_legacy_split_paste, is_only_paste_end,
    is_own_draft, is_own_paste_tail, is_own_recovered_draft, is_paste_placeholder, is_same_draft,
    settle_time, settle_time_with, shows_folded_end, shows_original_text, shows_paste_end,
    shows_paste_placeholder, shows_whole, with_paste_text,
};
pub use probe::{ProbeVerdict, moved_input, restored, shape_of, space_taken, verdict_of};

/// Canonical composition of terminal text. A cell can hold a base character and combining marks.
pub fn canonical_text(text: &str) -> Cow<'_, str> {
    if is_nfc(text) {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.nfc().collect())
    }
}

/// Reads the input box `rule` describes from `view`. Never waits. An open synchronized update
/// reads `unknown`. A prompt-row rule can use a unique drawn cursor or the origin of a complete
/// composer. A frame or rail rule can use the hidden terminal cursor inside its complete input.
/// Other readings need an on-screen terminal cursor position, with an inverse cell there if the
/// cursor is hidden. A matching menu or question can read `interaction` if the reader cannot
/// locate the input box. An editor rule can also recognize a live notice above its input box as
/// `interaction`.
pub fn read_input(rule: &InputRule, view: &ScreenView) -> InputInfo {
    read_draft(rule, view).0
}

/// Reads the input box as [`read_input`] does, with a draft's text as its rows draw it: each row
/// after the input's margin, without trailing spaces, one line per row; for a CLI that shows a
/// long paste as a placeholder, that placeholder. Scroll marks are left out.
/// A draft whose rows the reader cannot tell apart has no text. The text stays inside Facade Framework:
/// inspect never shows it and nothing saves it.
pub fn read_draft(rule: &InputRule, view: &ScreenView) -> (InputInfo, Option<String>) {
    let read = read_box(rule, view);
    (read.info, read.draft)
}

/// An input box as its reader found it: what [`read_draft`] gives, with its first row and whether
/// that row may be a hint or a draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoxReading {
    pub info: InputInfo,
    pub draft: Option<String>,
    /// Draft row offsets where the terminal wrapped the preceding row.
    pub draft_continuations: Vec<usize>,
    /// The byte offset in the cursor's draft row and the row relative to the draft's start.
    pub draft_cursor: Option<(usize, usize)>,
    /// The reader found the input's origin in a complete box while its caret was absent.
    pub cursor_inferred: bool,
    /// The reason given by a recognized interaction, when the rule knows it.
    pub wait_kind: Option<WaitKind>,
    /// Visible text ending at the caret of a full viewport that has no scroll markers.
    /// Only a paste just made into an observed empty input can use it for confirmation.
    pub paste_tail: Option<String>,
    /// The tail's last row fills the screen's width, with the cursor on its last character.
    pub tail_fills_row: bool,
    /// The input's first row and the cursor, where the reader found the input.
    pub line: Option<InputLine>,
    /// The visible draft and its logical end were painted during this paste.
    pub paste_drawing: Option<PasteDrawing>,
    /// The caret stands on the blank row under a draft painted during this paste, where the CLI
    /// draws it once a row of input is full.
    pub caret_below: Option<CaretBelow>,
    /// A single chip in the visible draft has a complete preview box with the same number.
    pub paste_preview: bool,
    /// A complete prompt draft has unstyled text and a visible terminal cursor.
    pub plain_draft: bool,
    /// The real caret is at the end of a complete framed or prompt draft. Zero puts it after the
    /// last text. A positive count proves that many unwrapped blank rows through the caret's row.
    pub trailing_blank_rows: Option<usize>,
    /// Unknown because the only input row may be a hint or a draft. A space typed and taken back
    /// tells them apart.
    pub unsure: bool,
    /// Why the reader found the input unknown; `None` for any other state it found.
    pub unknown_cause: Option<UnknownCause>,
}

/// Why an input reads as unknown, for its sender and the log; the evidence says it in full.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnknownCause {
    /// The CLI is between frames: in a synchronized update, or it has not drawn the input again
    /// since a probe.
    Redrawing,
    /// The CLI shows that it is still getting its input ready.
    Starting,
    /// No cursor places the input: the cursor is off the screen, hidden where the CLI draws none,
    /// or the CLI draws more than one.
    NoCursor,
    /// The only text where the input starts may be a hint or a draft.
    HintOrDraft,
    /// The screen shows no input of the CLI's layout around the cursor.
    Layout,
}

/// The end of an input the CLI painted during a paste.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PasteDrawing {
    pub final_spaces: usize,
    pub final_line_breaks: usize,
}

/// A caret on the blank row under a draft's last text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaretBelow {
    /// The columns the last text's row has left before the input's right edge.
    pub room: usize,
    /// The caret's column, counted from where the input's text starts.
    pub column: usize,
}

/// The location of a one-row paste disclosure before its key was written.
#[derive(Clone, Copy)]
pub struct PasteDisclosure {
    first_row: usize,
    columns: usize,
    rows: usize,
    max_scrolled: usize,
}

impl PasteDisclosure {
    /// Marks the disclosed input's position while it is still confined to its original row.
    pub fn at(
        screen: &facade_screen::Screen,
        reading: &BoxReading,
        max_scrolled: usize,
    ) -> Option<Self> {
        let line = reading.line.as_ref().filter(|line| !line.rest)?;
        if screen.on_alternate_screen() || !screen.output_frame_complete() {
            return None;
        }
        let view = screen.view();
        // Any text already below the disclosure could later reach history with the input.
        if view.rows.iter().skip(line.row + 1).flatten().any(draws) {
            return None;
        }
        Some(Self {
            first_row: screen.scrollback_range().end + line.row,
            columns: view.cols,
            rows: view.rows.len(),
            max_scrolled,
        })
    }

    /// Reads a prompt that scrolled away while its expanded draft was drawn. The cursor must
    /// still be live. Returns its live row for the caller's output-boundary checks.
    pub fn read(
        &self,
        rule: &InputRule,
        screen: &facade_screen::Screen,
    ) -> Option<(BoxReading, usize)> {
        if !matches!(
            rule,
            InputRule::PromptRow {
                drawn_cursor: true,
                ..
            }
        ) || !screen.output_frame_complete()
        {
            return None;
        }
        let history = screen.scrollback_range();
        let above = history.end.checked_sub(self.first_row)?;
        if above == 0 || above > self.max_scrolled || self.first_row < history.start {
            return None;
        }
        let view = screen.view_with_history(above)?;
        if view.cols != self.columns || view.rows.len() != self.rows + above {
            return None;
        }
        let mut reading = read_box_for_typing(rule, &view, false);
        let line = reading.line.take()?;
        if reading.info.state != InputState::Draft || line.row >= above {
            return None;
        }
        Some((reading, line.cursor.1.checked_sub(above)?))
    }
}

impl BoxReading {
    /// A reading without captured input geometry, paste evidence or probe evidence.
    pub fn new(info: InputInfo, draft: Option<String>) -> Self {
        Self {
            info,
            draft,
            draft_continuations: Vec::new(),
            draft_cursor: None,
            cursor_inferred: false,
            wait_kind: None,
            paste_tail: None,
            tail_fills_row: false,
            line: None,
            paste_drawing: None,
            caret_below: None,
            paste_preview: false,
            plain_draft: false,
            trailing_blank_rows: None,
            unsure: false,
            unknown_cause: None,
        }
    }

    pub fn has_paste_preview(&self) -> bool {
        self.paste_preview
    }

    /// Reads the frame's writes at the caret found by the input rule. A CLI can draw its own
    /// caret in the composer while its hardware cursor stays outside the box.
    pub fn frame_writes(
        &self,
        screen: &facade_screen::Screen,
        terminal_writes: CursorRowWrites,
    ) -> CursorRowWrites {
        self.line
            .as_ref()
            .filter(|line| line.cursor.1 != usize::from(screen.cursor().1))
            .map_or(terminal_writes, |line| {
                screen.frame_row_writes(line.cursor.1)
            })
    }

    /// Joins displayed rows into a logical draft and maps the cursor to a byte offset in it.
    /// Keep the paste's line breaks and the spaces it left at wraps. Ignore horizontal padding
    /// at the very end, including the caret when the CLI draws those final paste spaces.
    /// Otherwise keep the visible text, including placeholder numbers.
    pub fn logical_draft<'a>(&'a self, paste: &'a str) -> Option<(Cow<'a, str>, usize)> {
        if self.draft_hidden().is_some() {
            return None;
        }
        let shown = self.draft.as_deref()?;
        let (byte, row) = self.draft_cursor?;
        let mut lines = shown.split('\n');
        let before = lines.by_ref().take(row).map(str::len).sum::<usize>();
        let line = lines.next()?;
        let text = paste.trim_end_matches([' ', '\t']);
        let padding = paste.len() - text.len();
        let byte = if lines.next().is_none() && byte.saturating_sub(line.len()) <= padding {
            byte.min(line.len())
        } else {
            byte
        };
        if !line.is_char_boundary(byte) {
            return None;
        }
        if let Some(at) = caret_in_paste(shown, (byte, row), text) {
            return Some((Cow::Borrowed(text), at));
        }
        // The cursor is already at a cell boundary. Map its complete prefix along with the
        // rendered rows, keeping the original logical line breaks when the paste aligns.
        let canonical_paste = canonical_text(text);
        let canonical_shown = canonical_text(shown);
        if matches!(canonical_paste, Cow::Owned(_)) || matches!(canonical_shown, Cow::Owned(_)) {
            let prefix = canonical_text(&line[..byte]);
            if canonical_shown
                .split('\n')
                .nth(row)?
                .starts_with(prefix.as_ref())
                && let Some(at) =
                    caret_in_paste(&canonical_shown, (prefix.len(), row), &canonical_paste)
            {
                return Some((canonical_paste, at));
            }
        }
        Some((Cow::Owned(shown.replace('\n', "")), before + byte))
    }

    /// Compares the whole visible text, preserving line breaks unless the terminal
    /// marked the row as a soft continuation. Application wrapping can leave explicit rows
    /// with no proof they belong to the same line.
    pub fn matches_literal_draft(&self, text: &str) -> bool {
        self.visible_draft().is_some_and(|shown| {
            canonical_text(&shown) == canonical_text(&visible_draft_text(text))
        })
    }

    /// MSG-39: this complete draft would match the original after one Backspace at its end.
    pub fn shows_draft_before_restore(&self, rule: &PasteRule, original: &str) -> bool {
        if self.info.state != InputState::Draft
            || self.unsure
            || self.cursor_inferred
            || self.draft_hidden().is_some()
            || rule.shows_tab_to_expand(self)
        {
            return false;
        }
        let Some(raw) = self.draft.as_deref() else {
            return false;
        };
        let row = raw.bytes().filter(|&byte| byte == b'\n').count();
        let last = raw.rsplit('\n').next().unwrap_or_default();
        if self.draft_cursor != Some((last.len(), row)) {
            return false;
        }
        self.visible_draft().is_some_and(|shown| {
            !is_paste_placeholder(rule, &shown)
                && rule.after_backspace(&shown).is_some_and(|remainder| {
                    canonical_text(&visible_draft_text(remainder))
                        == canonical_text(&visible_draft_text(original))
                })
        })
    }

    /// MSG-39: a whole original draft or the marker for a single terminal paste.
    /// An exact count uses the original bytes, including padding. Other markers need an
    /// untouched paste. A chip with a separate preview needs the complete preview as well.
    pub fn matches_delivery_draft(
        &self,
        rule: &PasteRule,
        text: &str,
        untouched_paste: bool,
    ) -> bool {
        let Some(shown) = self.visible_draft() else {
            return false;
        };
        (!self.has_paste_preview()
            && !is_paste_placeholder(rule, &shown)
            && canonical_text(&shown) == canonical_text(&visible_draft_text(text)))
            || paste::shows_single_placeholder(
                rule,
                &shown,
                text,
                untouched_paste,
                self.has_paste_preview(),
            )
    }

    /// MSG-39: compares the complete visible text of a paste whose first Enter is pending.
    pub fn matches_draft_ignoring_whitespace(&self, rule: &PasteRule, text: &str) -> bool {
        !self.has_paste_preview()
            && self.draft.as_deref().is_some_and(|shown| {
                !paste::is_paste_placeholder_shape(rule, shown)
                    && paste::is_full_draft(shown, text, self.draft_hidden())
            })
    }

    fn visible_draft(&self) -> Option<String> {
        let shown = self.draft.as_deref()?;
        let joined = if self.draft_continuations.is_empty() {
            Cow::Borrowed(shown)
        } else {
            let mut joined = String::with_capacity(shown.len());
            let mut continuations = self.draft_continuations.iter().peekable();
            for (row, line) in shown.split('\n').enumerate() {
                if row != 0 && continuations.next_if(|&&offset| offset == row).is_none() {
                    joined.push('\n');
                }
                joined.push_str(line);
            }
            Cow::Owned(joined)
        };
        Some(visible_draft_text(&joined))
    }

    /// The draft's rows out of sight, for telling a message's own draft: those its CLI marks, as
    /// `info.hidden` gives them, or, where the screen cut the input above its first row without a
    /// mark, one row above at least.
    pub fn draft_hidden(&self) -> Option<HiddenRows> {
        let cut = self.line.as_ref().is_some_and(|line| line.cut);
        (self.info.hidden).or(cut.then_some(HiddenRows { above: 1, below: 0 }))
    }

    /// MSG-55: how many bytes from the start of the paste `text` the draft shows typed so far, in
    /// order, with the CLI's own row wraps as [`Self::shows_literal_paste`] reads them. A draft that
    /// scrolled or folded parts of the paste, or is long and begins as it does but does not read on
    /// from there, is read from its end: the earliest point of the paste that draws its last glyphs. None where the input
    /// shows no draft, rows hidden below it, or anything else than the paste.
    pub fn typed_paste_len(&self, rule: &PasteRule, text: &str) -> Option<usize> {
        let hidden = self.draft_hidden();
        if self.info.state != InputState::Draft || hidden.is_some_and(|rows| rows.below != 0) {
            return None;
        }
        let draft = self.draft.as_deref()?;
        if hidden.is_none()
            && let Some(len) = typed_prefix_len(draft, text)
        {
            return Some(len);
        }
        paste::shown_through(rule, draft, text, hidden.is_some())
    }

    /// MSG-34: compares the whole literal paste, including the caret after its final spaces, as a
    /// byte offset in the draft's last row. The CLI may wrap the draft's rows itself, between two
    /// words or two characters.
    pub fn shows_literal_paste(&self, rule: &PasteRule, text: &str) -> bool {
        let visible = text.trim_end_matches(' ');
        let Some(draft) = self.draft.as_deref() else {
            return false;
        };
        let last_row = draft.rsplit('\n').next().unwrap_or_default();
        self.plain_draft
            && self.info.state == InputState::Draft
            && self.draft_hidden().is_none()
            && wraps_literal_text(draft, visible)
            && !is_paste_placeholder(rule, visible)
            && self.draft_cursor
                == Some((
                    last_row.len() + text.len() - visible.len(),
                    draft.bytes().filter(|&byte| byte == b'\n').count(),
                ))
    }

    /// MSG-34: whether the caret under the draft is where the CLI puts it after the paste `text`
    /// filled its last row: the spaces that end the paste take at least the row's room, and the
    /// caret is at most as far along the next row as they went past it, as a CLI can leave out
    /// the ones that did not fit. The draft shows the paste to its end, as typed text from its
    /// start unless rows are hidden above, or with placeholders of `rule` that count their
    /// characters, and has no rows hidden below. The row over the caret ends in a glyph, so a paste that ends in a line break,
    /// which puts the caret there too, never shows to its end.
    pub fn shows_full_row_end<'a>(&self, rule: &PasteRule, text: impl Into<Pasted<'a>>) -> bool {
        let pasted = text.into();
        let Some((caret, draft)) = self.caret_below.zip(self.draft.as_deref()) else {
            return false;
        };
        let text = pasted.text;
        let body = text.trim_end_matches(' ');
        let past = (text.len() - body.len()).checked_sub(caret.room);
        if past.is_none_or(|past| caret.column > past) {
            return false;
        }
        let hidden = self.draft_hidden();
        if hidden.is_some_and(|rows| rows.below != 0) {
            return false;
        }
        if paste::shows_counted_placeholder(rule, draft, text)
            || paste::shows_folded_end(rule, draft, pasted, hidden)
        {
            return true;
        }
        let body = body.replace("\r\n", "\n").replace('\r', "\n");
        let (body, draft) = (canonical_text(&body), canonical_text(draft));
        wraps_literal_text(&draft, &body)
            || (hidden.is_some()
                && body
                    .char_indices()
                    .any(|(start, _)| wraps_literal_text(&draft, &body[start..])))
    }

    /// MSG-34: whether a complete frame's draft shows all of the paste `text` as the CLI's
    /// placeholders, alone or among typed text, each number counting the characters of its run one
    /// by one. Every row must be in view, and the real caret must stand right after the draft, as a
    /// byte offset in its last row. A message whose own text reads as a placeholder never passes,
    /// as its literal draft looks the same.
    pub fn shows_counted_placeholder(&self, rule: &PasteRule, text: &str) -> bool {
        let Some(draft) = self.draft.as_deref() else {
            return false;
        };
        let last_row = draft.rsplit('\n').next().unwrap_or_default();
        self.info.state == InputState::Draft
            && self.draft_hidden().is_none()
            && !is_paste_placeholder(rule, text.trim_end_matches(' '))
            && paste::shows_counted_placeholder(rule, draft, text)
            && self.draft_cursor
                == Some((
                    last_row.len(),
                    draft.bytes().filter(|&byte| byte == b'\n').count(),
                ))
    }

    /// Whether nothing of the input was read, as in the middle of a frame. It says nothing about what
    /// the input holds.
    pub fn is_unread(&self) -> bool {
        self.info.state == InputState::Unknown && self.line.is_none()
    }
}

/// Whether `draft` shows `text` as typed, in order.
fn wraps_literal_text(draft: &str, text: &str) -> bool {
    typed_prefix_len(draft, text) == Some(text.len())
}

/// How many bytes from the start of `text` `draft` shows as typed, in order, or None where it shows
/// anything else. A row break where the text has no line break is where the CLI wrapped the row,
/// and takes the spaces it replaced, if any.
fn typed_prefix_len(draft: &str, text: &str) -> Option<usize> {
    let mut rest = text;
    for shown in draft.chars() {
        if shown == '\n' && !rest.starts_with('\n') {
            rest = rest.trim_start_matches(' ');
            continue;
        }
        rest = rest.strip_prefix(shown)?;
    }
    Some(text.len() - rest.len())
}

/// Rendered rows do not preserve trailing spaces. Keep internal line breaks and compare
/// both sides through the same normalization.
fn visible_draft_text(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(text.len());
    for (row, line) in text.split('\n').enumerate() {
        if row != 0 {
            out.push('\n');
        }
        out.push_str(line.trim_end());
    }
    out.truncate(out.trim_end_matches('\n').len());
    out
}

fn caret_in_paste(shown: &str, cursor: (usize, usize), paste: &str) -> Option<usize> {
    let mut left = paste;
    let mut caret = None;
    for (row, shown) in shown.split('\n').enumerate() {
        if row != 0 {
            let trimmed = left.trim_start_matches([' ', '\t']);
            if let Some(next) = trimmed
                .strip_prefix("\r\n")
                .or_else(|| trimmed.strip_prefix(['\r', '\n']))
            {
                left = next;
            } else if !left.starts_with(shown) {
                left = trimmed;
            }
        }
        if row == cursor.1 {
            caret = Some(paste.len() - left.len() + cursor.0);
        }
        left = left.strip_prefix(shown)?;
    }
    if left.is_empty() { caret } else { None }
}
/// An input's first row from the column its input starts at to its last cell that draws
/// something, and the cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputLine {
    pub row: usize,
    pub start: usize,
    pub cells: Vec<LineCell>,
    /// A row of the input under the first draws something.
    pub rest: bool,
    /// The screen cut the input above this row without a mark of its CLI's: the input's first rows
    /// may be out of sight.
    pub cut: bool,
    /// Column and row.
    pub cursor: (usize, usize),
}

/// One cell of an input's first row.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LineCell {
    pub text: String,
    pub dim: bool,
    pub colored: bool,
}

/// Reads the input box as [`read_draft`] does, with its first row and whether it is unsure of it.
pub fn read_box(rule: &InputRule, view: &ScreenView) -> BoxReading {
    read_box_for_typing(rule, view, false)
}

/// Reads the input for automatic delivery. A fresh input that has received no external edits
/// can try a probe where its rule allows an unstyled hint.
pub fn read_box_for_typing(
    rule: &InputRule,
    view: &ScreenView,
    untouched_input: bool,
) -> BoxReading {
    read_box_in_frame(rule, view, untouched_input, BoxPaint::None, None).0
}

enum BoxPaint<'a> {
    None,
    Paste(&'a facade_screen::Screen),
}

/// Reads the current frame with any input painting tracked from the paste's write.
pub fn read_box_for_screen(
    rule: &InputRule,
    screen: &facade_screen::Screen,
    untouched_input: bool,
) -> BoxReading {
    read_box_in_frame(
        rule,
        &screen.view(),
        untouched_input,
        paste_paint(screen),
        None,
    )
    .0
}

fn paste_paint(screen: &facade_screen::Screen) -> BoxPaint<'_> {
    if screen.observes_paint() {
        BoxPaint::Paste(screen)
    } else {
        BoxPaint::None
    }
}

/// Reads the input and its redraw evidence using the caller's input boundary. For an interaction,
/// the flag covers the menu anchor. For an unsure reading, it covers the prompt row. For a
/// complete framed input, it covers the borders, prompt and visible text. The caller observes
/// frames in output order.
pub fn read_box_with_redraw(
    rule: &InputRule,
    screen: &facade_screen::Screen,
    untouched_input: bool,
) -> (BoxReading, bool) {
    read_box_in_frame(
        rule,
        &screen.view(),
        untouched_input,
        paste_paint(screen),
        Some(screen),
    )
}

fn read_box_in_frame(
    rule: &InputRule,
    view: &ScreenView,
    untouched_input: bool,
    paint: BoxPaint<'_>,
    redraw: Option<&facade_screen::Screen>,
) -> (BoxReading, bool) {
    let sided = match rule {
        InputRule::Frame(Frame {
            sides: Some(sides),
            upper,
            lower,
            scrolled,
            ..
        }) => Some(without_sides(view, sides, upper, lower, scrolled)),
        _ => None,
    };
    let view = sided.as_ref().map_or(view, |(view, _)| view);
    let undotted = without_animation_dots(view);
    let view = undotted.as_ref().unwrap_or(view);
    let mut screen = Screen::new(view, rule.menus());
    if let Some((_, scrollbars)) = &sided {
        screen.scrollbars.clone_from(scrollbars);
    }
    let mut reading = screen.read(rule, view, untouched_input);
    let cursor = screen.cursor;
    if screen.cursor_inferred {
        reading.unsure = false;
        reading.paste_tail = None;
        reading.tail_fills_row = false;
    }
    let wrapped_cursor = reading.wrapped_padding_cursor(view, cursor);
    let caret_below = match paint {
        BoxPaint::Paste(paint) if !screen.cursor_inferred => {
            reading.caret_below(rule, view, paint, cursor)
        }
        _ => None,
    };
    let (paste_drawing, plain_draft, paste_screen) = match paint {
        BoxPaint::Paste(paint) if !screen.cursor_inferred => {
            let drawing = reading.paste_drawing(view, paint, cursor);
            let plain = matches!(rule, InputRule::Prompt(_))
                && drawing.is_none()
                && wrapped_cursor.is_none()
                && view.cursor_visible
                && cursor == view.cursor
                && paint.output_frame_complete()
                && reading.plain_draft(view, paint, cursor);
            (drawing, plain, Some(paint))
        }
        BoxPaint::Paste(_) | BoxPaint::None => (None, false, None),
    };
    let Reading {
        state,
        evidence,
        hidden,
        draft,
        draft_start,
        wait_kind,
        paste_tail,
        tail_fills_row,
        paste_preview,
        line,
        unsure,
        redraw_rows,
        cause,
        input_rows,
    } = reading;
    let info = InputInfo {
        state,
        evidence,
        mechanism: Some(rule.mechanism()),
        hidden,
    };
    let draft_continuations = draft_start
        .zip(draft.as_deref())
        .map(|((_, top), text)| {
            text.match_indices('\n')
                .enumerate()
                .filter_map(|(row, _)| {
                    let offset = row + 1;
                    (view.continues.get(top + offset) == Some(&true)).then_some(offset)
                })
                .collect()
        })
        .unwrap_or_default();
    let draft_cursor = draft_start.and_then(|(left, top)| {
        if screen.cursor_inferred {
            return None;
        }
        if let Some(cursor) = wrapped_cursor {
            return Some(cursor);
        }
        let (column, row) = cursor;
        let draft_row = row.checked_sub(top)?;
        if column < left
            || (matches!(
                rule,
                InputRule::PromptRow {
                    placeholder: None,
                    ..
                }
            ) && draft_row >= draft.as_deref()?.split('\n').count())
        {
            return None;
        }
        let before = view
            .rows
            .get(row)?
            .iter()
            .filter(|cell| (left..column).contains(&cell.column));
        Some((before.map(|cell| cell.text().len()).sum(), draft_row))
    });
    // The input's last row and what proves its blank rows. A frame's last row is the one over its
    // closing rule.
    let input = match rule {
        InputRule::Frame(_) => redraw_rows
            .as_ref()
            .and_then(|rows| Some((rows.end.checked_sub(2)?, Redrawn::Whole(rows.clone())))),
        InputRule::Prompt(_) => input_rows
            .as_ref()
            .and_then(|rows| Some((rows.end.checked_sub(1)?, Redrawn::Moved))),
        _ => None,
    };
    let trailing_blank_rows = if state == InputState::Draft
        && hidden.is_none()
        && (view.cursor_visible || screen.own_cursor(cursor.1, cursor.0))
        && let (Some(terminal), Some(draft), Some((byte, _)), Some(start), Some((last, redrawn))) = (
            paste_screen,
            draft.as_deref(),
            draft_cursor,
            draft_start,
            input,
        ) {
        screen.draft_blank_rows(draft, byte, start, last, redrawn, terminal)
    } else {
        None
    };
    let unknown_cause = (state == InputState::Unknown).then(|| match unsure {
        true => UnknownCause::HintOrDraft,
        false => cause.unwrap_or(UnknownCause::Layout),
    });
    let redrawn = redraw_rows
        .zip(redraw)
        .is_some_and(|(rows, terminal)| screen.redrew(rows, terminal));
    (
        BoxReading {
            info,
            draft,
            draft_continuations,
            draft_cursor,
            cursor_inferred: screen.cursor_inferred,
            wait_kind,
            paste_tail,
            tail_fills_row,
            line,
            paste_drawing,
            caret_below,
            paste_preview,
            plain_draft,
            trailing_blank_rows,
            unsure,
            unknown_cause,
        },
        redrawn,
    )
}

/// What shows that the CLI drew an input again after the write.
enum Redrawn {
    /// It printed every glyph of these rows, as a CLI that draws its whole frame each time.
    Whole(Range<usize>),
    /// It printed a glyph of each row of the draft's text, as a CLI that prints only the cells
    /// that change does when the input moves up a row.
    Moved,
}

/// A sided frame's upper rule, by its row, with what its scrollbar shows out of sight.
#[derive(Clone, Copy, Debug)]
struct Scrollbar {
    upper: usize,
    hidden: HiddenRows,
}

/// `view` with the sides of each sided frame blanked, as the reader of a frame without sides would
/// see it, and the frames whose scrollbar shows. A frame runs from a row the `upper` rule matches
/// down to the next row the `lower` rule matches, every row between them drawing the left side
/// where the upper rule starts and the right side where it ends. A frame that misses one of its
/// rules runs from the other one over the rows that draw both sides. A scrollbar's thumb is blanked
/// in a complete frame.
fn without_sides(
    view: &ScreenView,
    sides: &FrameSides,
    upper: &Regex,
    lower: &Regex,
    scrolled: &Scrolled,
) -> (ScreenView, Vec<Scrollbar>) {
    let mut view = view.clone();
    let mut scrollbars = Vec::new();
    let at = |row: &[VisibleCell], column: usize| row.iter().position(|cell| cell.column == column);
    // The columns where a rule row starts and ends.
    let ends = |row: &[VisibleCell]| {
        let mut drawn = row.iter().filter(|cell| draws(cell));
        Some((drawn.next()?.column, drawn.next_back()?.column))
    };
    let sided = |row: &[VisibleCell], (left, right): (usize, usize)| {
        let side = |column, glyph: &str| at(row, column).is_some_and(|i| row[i].text() == glyph);
        side(left, &sides.left) && side(right, &sides.right)
    };
    let mut closed = Vec::new();
    let mut y = 0;
    while y < view.rows.len() {
        let top = y;
        y += 1;
        if !upper.is_match(&joined(&view.rows[top])) {
            continue;
        }
        let Some((left, right)) = ends(&view.rows[top]) else {
            continue;
        };
        let bottom = (top + 1..view.rows.len())
            .find(|&row| {
                lower.is_match(&joined(&view.rows[row])) || !sided(&view.rows[row], (left, right))
            })
            .unwrap_or(view.rows.len());
        if bottom == top + 1 {
            continue;
        }
        let complete = bottom < view.rows.len() && lower.is_match(&joined(&view.rows[bottom]));
        if complete {
            closed.push(bottom);
        }
        let mut thumb = Vec::new();
        for row in top + 1..bottom {
            let cells = &mut view.rows[row];
            for column in [left, right] {
                if let Some(i) = at(cells, column) {
                    cells[i] = VisibleCell::new(" ", column, false, false, false, false);
                }
            }
            if complete
                && let Scrolled::Scrollbar {
                    thumb: glyphs,
                    inset,
                } = scrolled
                && let Some(column) = right.checked_sub(*inset)
                && let Some(i) = at(cells, column)
                && glyphs.iter().any(|glyph| glyph == cells[i].text())
            {
                cells[i] = VisibleCell::new(" ", column, false, false, false, false);
                thumb.push(row);
            }
        }
        if let (Some(&first), Some(&last)) = (thumb.first(), thumb.last()) {
            let count = |rows: usize| u32::try_from(rows).unwrap_or(u32::MAX);
            let hidden = HiddenRows {
                above: count(first - top - 1),
                below: count(bottom - last - 1),
            };
            if hidden.above > 0 || hidden.below > 0 {
                scrollbars.push(Scrollbar { upper: top, hidden });
            }
        }
        y = bottom;
    }
    // A frame without its upper rule: up from its lower rule over the rows that draw both sides.
    for bottom in 0..view.rows.len() {
        if closed.contains(&bottom) || !lower.is_match(&joined(&view.rows[bottom])) {
            continue;
        }
        let Some((left, right)) = ends(&view.rows[bottom]) else {
            continue;
        };
        let first = (0..bottom)
            .rev()
            .find(|&row| !sided(&view.rows[row], (left, right)))
            .map_or(0, |row| row + 1);
        for row in first..bottom {
            let cells = &mut view.rows[row];
            for column in [left, right] {
                if let Some(i) = at(cells, column) {
                    cells[i] = VisibleCell::new(" ", column, false, false, false, false);
                }
            }
        }
    }
    (view, scrollbars)
}

/// What a reader found, before the rule's mechanism is added.
struct Reading {
    state: InputState,
    evidence: String,
    hidden: Option<HiddenRows>,
    /// The draft as its rows draw it.
    draft: Option<String>,
    /// Column and row of the first cell of the draft.
    draft_start: Option<(usize, usize)>,
    wait_kind: Option<WaitKind>,
    paste_tail: Option<String>,
    tail_fills_row: bool,
    paste_preview: bool,
    line: Option<InputLine>,
    unsure: bool,
    /// The rows whose printed glyphs can prove the recognized menu or framed composer.
    redraw_rows: Option<Range<usize>>,
    /// Why the state is unknown, where the reader knows more than the input's layout.
    cause: Option<UnknownCause>,
    /// The rows of a complete prompt input, from its prompt row through its last row.
    input_rows: Option<Range<usize>>,
}

impl Reading {
    /// A blank soft continuation places the caret in the previous logical line's padding.
    /// A hard line or more text on the continuation has no such position.
    fn wrapped_padding_cursor(
        &self,
        view: &ScreenView,
        (column, row): (usize, usize),
    ) -> Option<(usize, usize)> {
        let ((_, top), draft) = self.draft_start.zip(self.draft.as_deref())?;
        if row <= top || column == 0 {
            return None;
        }
        let mut lines = draft.rsplit('\n');
        let last_line = lines.next()?;
        let last_offset = lines.count();
        let last_row = top + last_offset;
        let continuation = last_row + 1..=row;
        if row <= last_row
            || view.continues.get(row + 1) == Some(&true)
            || !view
                .continues
                .get(continuation.clone())?
                .iter()
                .all(|&wraps| wraps)
            || !view
                .rows
                .get(continuation)?
                .iter()
                .all(|cells| cells.iter().all(|cell| cell.text() == " "))
        {
            return None;
        }
        let trailing_cells = view
            .rows
            .get(last_row)?
            .iter()
            .rev()
            .take_while(|cell| cell.text() == " ")
            .count();
        let padding = trailing_cells + (row - last_row - 1) * view.cols + column;
        Some((last_line.len() + padding, last_offset))
    }

    fn caret_below(
        &self,
        rule: &InputRule,
        view: &ScreenView,
        screen: &facade_screen::Screen,
        (column, row): (usize, usize),
    ) -> Option<CaretBelow> {
        let (margin, sides) = match rule {
            InputRule::Prompt(prompt) => (prompt.wrap_margin?, None),
            InputRule::Frame(frame) => (frame.wrap_margin?, frame.sides.as_ref()),
            _ => return None,
        };
        let (left, _) = self.draft_start?;
        let blank = view.rows.get(row)?.iter().all(|cell| cell.text() == " ");
        if !blank || !view.cursor_visible {
            return None;
        }
        let above = row.checked_sub(1)?;
        let last = view.rows[above]
            .iter()
            .rfind(|cell| cell.column >= left && cell.text() != " ")?;
        screen.painted_at(above, last.column)?;
        let end = last.column + unicode_width::UnicodeWidthStr::width(last.text()).max(1);
        // `view` has the frame's sides blanked, so the right one is read from the screen.
        let edge = match sides {
            Some(sides) => {
                screen
                    .view()
                    .rows
                    .get(above)?
                    .iter()
                    .rfind(|cell| cell.text() == sides.right)?
                    .column
            }
            None => view.cols,
        };
        Some(CaretBelow {
            room: edge.checked_sub(margin)?.checked_sub(end)?,
            column: column.checked_sub(left)?,
        })
    }

    fn paste_drawing(
        &self,
        view: &ScreenView,
        screen: &facade_screen::Screen,
        cursor: (usize, usize),
    ) -> Option<PasteDrawing> {
        let ((start, top), draft) = self.draft_start.zip(self.draft.as_deref())?;
        let mut end = None;
        let text_rows = draft.trim_end_matches('\n').split('\n').count();
        for (index, line) in draft.split('\n').enumerate() {
            let row = top + index;
            let cells = view.rows.get(row)?;
            let mut bytes = line.len();
            // ConPTY prints only the cells a frame changes and moves over the others, blanks
            // and glyphs alike. A row of the draft needs paint from this paste on one of its
            // glyphs, and the draft's last glyph needs it to place the end (MSG-34). The tail
            // counts printed spaces separately.
            let (mut painted, mut unpainted) = (false, false);
            for cell in cells.iter().skip_while(|cell| cell.column < start) {
                if bytes == 0 {
                    break;
                }
                let text = cell.text();
                bytes = bytes.saturating_sub(text.len());
                if text != " " {
                    let order = screen.painted_at(row, cell.column);
                    painted |= order.is_some();
                    unpainted |= order.is_none();
                    end = Some((cell.column + 1, row, order));
                }
            }
            // A blank row with text under it needs no paint: it can have been that blank before
            // the paste, and ConPTY then prints nothing of it. A blank row under the text still
            // needs the paste to show it got there.
            if bytes != 0
                || (unpainted && !painted)
                || (index >= text_rows
                    && line.is_empty()
                    && screen.line_feed_at(row).is_none()
                    && !screen.has_painted(row, start..start + 1))
            {
                return None;
            }
        }
        let (column, row, order) = end?;
        painted_paste_end(view, screen, cursor, start, (column, row, order?))
    }

    fn plain_draft(
        &self,
        view: &ScreenView,
        screen: &facade_screen::Screen,
        (column, bottom): (usize, usize),
    ) -> bool {
        let Some((left, top)) = self.draft_start else {
            return false;
        };
        top <= bottom
            && column >= left
            && view.rows[bottom]
                .iter()
                .any(|cell| cell.column == column && cell.text() == " ")
            && screen.cells_are_unstyled(bottom, left..column + 1)
            && (top..bottom).all(|row| {
                let end = view.rows[row]
                    .iter()
                    .rfind(|cell| cell.column >= left && cell.text() != " ")
                    .map_or(left, |cell| cell.column + 1);
                !view.continues[row + 1] && screen.cells_are_unstyled(row, left..end)
            })
    }

    fn with_line(self, line: InputLine) -> Reading {
        Reading {
            line: Some(line),
            ..self
        }
    }

    /// The reading of an input the screen cut above its first row without a mark.
    fn cut(mut self) -> Reading {
        if let Some(line) = &mut self.line {
            line.cut = true;
        }
        self
    }
}

fn reading(state: InputState, evidence: impl Into<String>) -> Reading {
    Reading {
        state,
        evidence: evidence.into(),
        hidden: None,
        draft: None,
        draft_start: None,
        wait_kind: None,
        paste_tail: None,
        tail_fills_row: false,
        paste_preview: false,
        line: None,
        unsure: false,
        redraw_rows: None,
        cause: None,
        input_rows: None,
    }
}

fn interaction(evidence: impl Into<String>, anchor: Range<usize>) -> Reading {
    Reading {
        redraw_rows: Some(anchor),
        ..reading(InputState::Interaction, evidence)
    }
}

/// The input line of `cells`, row `row` from column `start`, `rest` saying whether the input's
/// other rows draw something.
fn line_of(
    cells: &Cells,
    row: usize,
    start: usize,
    rest: bool,
    cursor: (usize, usize),
) -> InputLine {
    let from: Vec<&VisibleCell> = cells.iter().filter(|cell| cell.column >= start).collect();
    let end = from
        .iter()
        .rposition(|cell| draws(cell))
        .map_or(0, |at| at + 1);
    InputLine {
        row,
        start,
        rest,
        cut: false,
        cursor,
        cells: from[..end]
            .iter()
            .map(|cell| LineCell {
                text: cell.text().to_owned(),
                dim: cell.dim,
                colored: cell.colored,
            })
            .collect(),
    }
}

fn unknown(evidence: impl Into<String>) -> Reading {
    reading(InputState::Unknown, evidence)
}

/// Unknown for `cause`.
fn unknown_for(cause: UnknownCause, evidence: impl Into<String>) -> Reading {
    Reading {
        cause: Some(cause),
        ..unknown(evidence)
    }
}

fn usable(evidence: impl Into<String>) -> Reading {
    reading(InputState::Usable, evidence)
}

type Cells = [VisibleCell];

/// A draft drawn on `lines`, each a row's cells after the input's margin. `marks` counts the rows
/// its CLI marks scrolled out above and below.
fn drafted(
    place: &str,
    start: (usize, usize),
    marks: (Option<u32>, Option<u32>),
    lines: &[&Cells],
) -> Reading {
    let hidden = match marks {
        (None, None) => None,
        (above, below) => Some(HiddenRows {
            above: above.unwrap_or_default(),
            below: below.unwrap_or_default(),
        }),
    };
    let scrolled = if hidden.is_some() { ", scrolled" } else { "" };
    Reading {
        hidden,
        draft: Some(draft_text(lines)),
        draft_start: Some(start),
        ..reading(
            InputState::Draft,
            format!("{place} contains text{scrolled}"),
        )
    }
}

fn draft_text(lines: &[&Cells]) -> String {
    let mut text = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        text.push_str(joined(line).trim_end());
    }
    text.truncate(text.trim_end().len());
    text
}

/// Counts printed blanks and actual line feeds after the last glyph. Soft wraps join the same
/// logical line. Earlier padding and cursor motion supply neither witness.
fn painted_paste_end(
    view: &ScreenView,
    screen: &facade_screen::Screen,
    cursor: (usize, usize),
    left: usize,
    end: (usize, usize, u32),
) -> Option<PasteDrawing> {
    let (column, row) = cursor;
    let (last_column, last_row, mut after) = end;
    if row < last_row || (row == last_row && column.saturating_add(1) < last_column) {
        return None;
    }
    let mut drawing = PasteDrawing::default();
    let mut beginning = (last_column, last_row);
    for following in last_row + 1..=row {
        if !view.continues.get(following).copied()? {
            after = screen
                .line_feed_at(following)
                .filter(|&order| order > after)?;
            drawing.final_line_breaks += 1;
            beginning = (left, following);
        }
    }
    for current in beginning.1..=row {
        let from = if current == beginning.1 {
            beginning.0
        } else {
            0
        };
        let to = if current == row {
            column + usize::from(cursor == view.cursor && screen.cursor_wrap_pending())
        } else {
            view.cols
        };
        for cell in view
            .rows
            .get(current)?
            .iter()
            .filter(|cell| (from..to).contains(&cell.column))
        {
            let Some(order) = screen
                .printed_space_at(current, cell.column)
                .filter(|&order| order > after)
            else {
                return Some(drawing);
            };
            after = order;
            drawing.final_spaces += 1;
        }
    }
    Some(drawing)
}

fn joined(cells: &Cells) -> String {
    cells.iter().map(VisibleCell::text).collect()
}

// Pi installs its downloaded programs in the agent directory's bin folder.
fn provisioning_path(path: &str, executable: &str) -> bool {
    let mut parts = path.rsplitn(3, ['/', '\\']);
    parts
        .next()
        .is_some_and(|file| file == executable || file.strip_suffix(".exe") == Some(executable))
        && parts.next() == Some("bin")
        && !path.contains("://")
}

/// A cell that draws something other than space.
fn draws(cell: &VisibleCell) -> bool {
    !cell.text().trim().is_empty()
}

fn all_space(cells: &Cells) -> bool {
    cells.iter().all(|cell| !draws(cell))
}

/// The fewest glyphs a rule across the screen has.
const RULE_GLYPHS: usize = 8;

/// A glyph of a rule a CLI draws across its screen: a horizontal line or a block element.
fn rule_glyph(glyph: char) -> bool {
    matches!(
        glyph,
        '─' | '━'
            | '┄'
            | '┅'
            | '┈'
            | '┉'
            | '╌'
            | '╍'
            | '═'
            | '╴'
            | '╶'
            | '╸'
            | '╺'
            | '╼'
            | '╾'
            | '⎯'
    ) || ('\u{2580}'..='\u{259f}').contains(&glyph)
}

/// A dot of an animation, dim or colored: Codex 0.174.0 scatters such dots over its input band
/// while its startup animation runs.
fn animation_dot(cell: &VisibleCell) -> bool {
    styled(cell) && matches!(cell.text(), "·" | "." | "•" | "∙" | "⋅")
}

/// A row of decoration only: one rule, or animation dots apart from each other. It shows nothing
/// a person or the CLI wrote, so it parts an input from what is around it as a blank row does.
/// Where its terminal's colors are unknown, Codex 0.174.0 draws a rule above and one below its
/// prompt row in place of the blank rows it draws otherwise (MSG-53).
fn decoration(cells: &Cells) -> bool {
    let drawn: Vec<&VisibleCell> = cells.iter().filter(|cell| draws(cell)).collect();
    if drawn.is_empty() {
        return false;
    }
    let rule =
        drawn.len() >= RULE_GLYPHS && drawn.iter().all(|cell| cell.text().chars().all(rule_glyph));
    let dots = drawn.iter().all(|cell| animation_dot(cell))
        && drawn
            .windows(2)
            .all(|pair| pair[1].column > pair[0].column + 1);
    rule || dots
}

/// The most rows a notice can take that a CLI shows among its own rows.
const NOTICE_ROWS: usize = 2;

/// The fewest blank cells on each side of an animation dot. A dot that parts words, as in
/// `Initializing · type to queue a message`, has one.
const DOT_GAP: usize = 2;

/// The screen without the animation dots a CLI scatters over the cursor's row after the cursor,
/// each at least `DOT_GAP` blank cells from any other glyph; `None` where it shows none. A
/// person's text stands before the cursor. Where neither the terminal nor the CLI draws the
/// cursor, its place says nothing, and the dots stay.
fn without_animation_dots(view: &ScreenView) -> Option<ScreenView> {
    let (column, row) = view.cursor;
    let cells = view.rows.get(row)?;
    let own_cursor = || {
        cells
            .iter()
            .any(|cell| cell.column == column && cell.inverse)
    };
    if !view.cursor_visible && !own_cursor() {
        return None;
    }
    let apart = |index: usize| {
        let near = index.saturating_sub(DOT_GAP)..(index + DOT_GAP + 1).min(cells.len());
        near.filter(|&other| other != index)
            .all(|other| !draws(&cells[other]))
    };
    let scattered: Vec<usize> = (0..cells.len())
        .filter(|&index| {
            cells[index].column > column && animation_dot(&cells[index]) && apart(index)
        })
        .collect();
    if scattered.is_empty() {
        return None;
    }
    let mut undotted = view.clone();
    for index in scattered {
        let cell = &mut undotted.rows[row][index];
        let background = cell.background;
        *cell = VisibleCell::new(" ", cell.column, false, false, false, false);
        cell.background = background;
    }
    Some(undotted)
}

/// Text a person or the CLI wrote, as opposed to a dim hint.
fn written(cell: &VisibleCell) -> bool {
    draws(cell) && !cell.dim
}

/// A row without what its CLI predicts or hints the person types next: drawn from the cursor on,
/// all in another color than the text before it, or dim after text that is not (MSG-56).
fn without_prediction(row: &Cells, column: usize) -> &Cells {
    let (typed, rest) = row.split_at(row.partition_point(|cell| cell.column < column));
    let predicted = typed
        .iter()
        .rev()
        .find(|cell| draws(cell))
        .is_some_and(|last| {
            rest.iter()
                .filter(|cell| draws(cell))
                .all(|cell| cell.foreground != last.foreground || cell.dim && !last.dim)
        });
    if predicted { typed } else { row }
}

/// The draft's first row up to the cursor, where the text around it is a command and its argument
/// hint as `shape` describes them (MSG-56).
fn without_argument_hint<'row>(
    row: &'row Cells,
    column: usize,
    shape: &ArgumentHint,
) -> &'row Cells {
    let (typed, rest) = row.split_at(row.partition_point(|cell| cell.column < column));
    let hinted =
        shape.command.is_match(&joined(typed)) && shape.hint.is_match(joined(rest).trim_end());
    if hinted { typed } else { row }
}

fn holds_writing(lines: &[&Cells]) -> bool {
    lines.iter().any(|line| line.iter().any(written))
}

/// Dim and colored text only, with some colored: a hint some CLIs draw where their input starts,
/// which a colored draft looks just like until a space typed and taken back tells them apart.
fn hint_like(cells: &Cells) -> bool {
    let colored = |cell: &VisibleCell| written(cell) && cell.colored;
    cells.iter().any(colored)
        && cells
            .iter()
            .filter(|cell| draws(cell))
            .all(|cell| cell.dim || colored(cell))
}

fn styled(cell: &VisibleCell) -> bool {
    cell.dim || cell.colored
}

/// Text, all of it dim or colored, as a CLI that draws its input plain writes around it.
fn styled_only(cells: &Cells) -> bool {
    cells.iter().any(draws) && cells.iter().all(|cell| !draws(cell) || styled(cell))
}

/// `row 7` or `rows 5-7`, counted from 1.
fn row_span(first: usize, last: usize) -> String {
    match first == last {
        true => format!("row {first}"),
        false => format!("rows {first}-{last}"),
    }
}

/// The number the one capture of `pattern` holds in `line`, 1 where it matches without one.
fn counted(pattern: &Regex, line: &str) -> Option<u32> {
    let found = pattern.captures(line)?;
    found
        .get(1)
        .map_or(Some(1), |number| number.as_str().parse().ok())
}

/// A complete terminal line and the screen row it starts on.
struct LogicalLine<'a> {
    row: usize,
    text: Cow<'a, str>,
}

/// The screen as the readers look at it.
struct Screen<'a> {
    cells: &'a [Vec<VisibleCell>],
    cols: usize,
    continues: &'a [bool],
    /// Each row's text.
    lines: Vec<String>,
    /// Column and row.
    cursor: (usize, usize),
    /// The composer supplies its input origin, but the CLI has not drawn a caret.
    cursor_inferred: bool,
    menus: &'a [Menu],
    /// The sided frames whose scrollbar shows.
    scrollbars: Vec<Scrollbar>,
}

impl<'a> Screen<'a> {
    fn new(view: &'a ScreenView, menus: &'a [Menu]) -> Screen<'a> {
        Screen {
            cells: &view.rows,
            cols: view.cols,
            continues: &view.continues,
            lines: view.rows.iter().map(|row| joined(row)).collect(),
            cursor: view.cursor,
            cursor_inferred: false,
            menus,
            scrollbars: Vec::new(),
        }
    }

    fn read(&mut self, rule: &InputRule, view: &ScreenView, untouched_input: bool) -> Reading {
        if view.synchronized_update {
            return unknown_for(
                UnknownCause::Redrawing,
                "the CLI is performing a synchronized screen update",
            );
        }
        if let InputRule::PromptRow {
            prompt,
            alternate_prompt,
            placeholder: Some(_),
            drawn_cursor: true,
            ..
        } = rule
            && !view.cursor_visible
        {
            let alternate = alternate_prompt.as_deref();
            let missing = || Reading {
                cause: Some(UnknownCause::NoCursor),
                ..self.elsewhere("no single cursor drawn by the CLI was found in the input box")
            };
            let Ok(drawn) = self.drawn_prompt_cursor(prompt, alternate) else {
                return missing();
            };
            let Some(cursor) = drawn else {
                return missing();
            };
            self.cursor = cursor;
        } else {
            let (column, row) = self.cursor;
            if row >= self.height() {
                return unknown_for(UnknownCause::NoCursor, "the cursor is not on the screen");
            }
            if !view.cursor_visible
                && let InputRule::Editor(editor) = rule
                && let Some(rail) = &editor.rail
                && rail.hidden_cursor_in_rail
            {
                // Copilot parks the terminal cursor even as the draft changes while unfocused.
                self.cursor_inferred = true;
                return self.in_editor_rail(editor, rail, false);
            }
            if !view.cursor_visible && !self.own_cursor(row, column) {
                if let InputRule::Frame(frame) = rule
                    && frame.hidden_cursor_in_frame
                {
                    if frame.menus_overlay_frame
                        && let Some(menu) = self.read_menu("the terminal cursor is hidden")
                    {
                        return menu;
                    }
                    return self.in_frame(frame, untouched_input, true);
                }
                if let InputRule::Frame(frame) = rule
                    && frame.drawn_background_cursor
                {
                    // TERM-56: the terminal cursor stays hidden and parked outside the frame;
                    // the CLI's drawn background caret places the input box.
                    if frame.menus_overlay_frame
                        && let Some(menu) = self.read_menu("the terminal cursor is hidden")
                    {
                        return menu;
                    }
                    if let Some(caret) = self.background_caret(frame) {
                        self.cursor = caret;
                        return self.in_frame(frame, untouched_input, false);
                    }
                    // A uniform background band merges the caret into its row: the prompt row
                    // still anchors the frame, and in_frame reads its own open-border rules.
                    if let Some(prompt_row) = self.band_merged_prompt_row(frame) {
                        self.cursor = (frame.indent + 2, prompt_row);
                        return self.in_frame(frame, untouched_input, false);
                    }
                    return self.elsewhere("no single background caret cell in the input frame");
                }
                return Reading {
                    cause: Some(UnknownCause::NoCursor),
                    ..self.elsewhere(format!(
                        "the terminal cursor is hidden and the CLI shows no cursor at row {}",
                        row + 1
                    ))
                };
            }
        }
        match rule {
            InputRule::Frame(frame) => self.in_frame(frame, untouched_input, false),
            InputRule::Prompt(prompt) => self.in_prompt(prompt),
            InputRule::Editor(editor) => self.in_editor(editor, view.cursor_visible),
            InputRule::Box(input) => self.in_box(input),
            InputRule::PromptRow {
                prompt,
                placeholder,
                ..
            } => match placeholder {
                Some(placeholder) => self.in_prompt_rows(rule, placeholder, untouched_input),
                None => self.on_prompt_row(prompt),
            },
        }
    }

    fn height(&self) -> usize {
        self.cells.len()
    }

    /// Whether the screen shows any dim text. Where it shows none, the CLI's dim text came out
    /// plain, and plainness tells nothing.
    fn shows_dim(&self) -> bool {
        self.cells
            .iter()
            .flatten()
            .any(|cell| draws(cell) && cell.dim)
    }

    fn row(&self, y: usize) -> &'a Cells {
        &self.cells[y]
    }

    /// Row `y` from cell `index` on; nothing past its end.
    fn from(&self, y: usize, index: usize) -> &'a Cells {
        self.cells[y].get(index..).unwrap_or_default()
    }

    /// The text of cell `index` of row `y`, a space past the row's end or the screen's. A row
    /// starts at column 0, so its first cells' indexes are their columns.
    fn char(&self, y: usize, index: usize) -> &str {
        match self.cells.get(y).and_then(|row| row.get(index)) {
            Some(cell) => cell.text(),
            None => " ",
        }
    }

    /// Row `y` shows nothing written: only spaces, a background, or decoration.
    fn blank(&self, y: usize) -> bool {
        let row = self.row(y);
        all_space(row) || decoration(row)
    }

    /// A wrapped row of input: two blank columns, under the prompt and its gap.
    fn wrapped(&self, y: usize) -> bool {
        self.char(y, 0) == " " && self.char(y, 1) == " "
    }

    /// The CLI draws its own cursor, an inverse cell, at `column` of row `y`.
    fn own_cursor(&self, y: usize, column: usize) -> bool {
        self.row(y)
            .iter()
            .any(|cell| cell.column == column && cell.inverse)
    }

    fn input_prompt_at(&self, frame: &Frame, y: usize) -> bool {
        let gap = frame.indent + 1;
        let glyph = self.char(y, frame.indent);
        all_space(self.row(y).get(..frame.indent).unwrap_or(self.row(y)))
            && (glyph == frame.prompt || frame.alternate_prompt.as_deref() == Some(glyph))
            && (self.char(y, gap) == frame.gap || all_space(self.from(y, gap)))
    }

    /// The unique blank cell on a non-default background that stands out from its neighbors
    /// horizontally inside a frame's input rows and side margins, where a CLI with
    /// `drawn_background_cursor` draws its caret (TERM-56). Highlighted text and full-width
    /// background bands do not qualify, and none is guessed when more than one cell qualifies.
    fn background_caret(&self, frame: &Frame) -> Option<(usize, usize)> {
        let below_rule = match &frame.scrolled {
            Scrolled::Rules(marks) => Some(&marks.below),
            _ => None,
        };
        let is_lower = |y: usize| {
            frame.lower.is_match(&self.lines[y])
                || below_rule.is_some_and(|pattern| counted(pattern, &self.lines[y]).is_some())
        };
        let mut rows: Vec<(usize, usize)> = Vec::new();
        for top in (0..self.height()).filter(|&y| frame.upper.is_match(&self.lines[y])) {
            let right = self
                .row(top)
                .iter()
                .rfind(|cell| draws(cell))
                .map_or(self.cols, |cell| cell.column);
            let bottom = (top + 1..self.height())
                .find(|&y| is_lower(y) || !self.wrapped(y))
                .unwrap_or(self.height());
            for y in top + 1..bottom {
                if self.wrapped(y) {
                    rows.push((y, right));
                }
            }
        }
        // An upper rule replaced by a blank row still leaves the prompt row itself.
        let last_margin = self.cols.saturating_sub(1);
        for y in (0..self.height()).filter(|&y| self.input_prompt_at(frame, y)) {
            rows.push((y, last_margin));
        }
        rows.sort_unstable();
        let mut carets = Vec::new();
        for (y, right) in rows {
            let cells = self.row(y);
            for (index, cell) in cells.iter().enumerate() {
                if cell.column < frame.indent + 2
                    || cell.column >= right
                    || cell.background.is_none()
                    || cell.inverse
                    || cell.text() != " "
                {
                    continue;
                }
                let left_bg = index
                    .checked_sub(1)
                    .and_then(|i| cells.get(i))
                    .and_then(|c| c.background);
                let right_bg = cells.get(index + 1).and_then(|c| c.background);
                if left_bg != cell.background && right_bg != cell.background {
                    carets.push((cell.column, y));
                }
            }
        }
        carets.sort_unstable();
        carets.dedup();
        (carets.len() == 1).then(|| carets[0])
    }

    /// The prompt row of the lowest bordered frame where most of the row's interior shares one
    /// background: a background band swallowed the caret's own color, so the prompt's start stands
    /// for an empty input and any text after it still reads as a draft (TERM-56).
    fn band_merged_prompt_row(&self, frame: &Frame) -> Option<usize> {
        let below_rule = match &frame.scrolled {
            Scrolled::Rules(marks) => Some(&marks.below),
            _ => None,
        };
        (0..self.height()).rev().find(|&y| {
            if y == 0 || !self.input_prompt_at(frame, y) {
                return false;
            }
            let bordered = frame.upper.is_match(&self.lines[y - 1])
                || (y + 1..self.height())
                    .take(2)
                    .any(|r| frame.lower.is_match(&self.lines[r]))
                || below_rule.is_some_and(|p| {
                    (y + 1..self.height())
                        .take(2)
                        .any(|r| counted(p, &self.lines[r]).is_some())
                });
            let cells = self.row(y);
            let interior: Vec<_> = cells
                .iter()
                .filter(|c| c.column >= frame.indent && c.column + 1 < self.cols)
                .collect();
            let first_bg = cells
                .iter()
                .find(|c| c.column == frame.indent + 2)
                .and_then(|c| c.background);
            let banded = first_bg
                .filter(|bg| {
                    interior
                        .iter()
                        .filter(|c| c.background == Some(*bg))
                        .count()
                        * 2
                        > interior.len()
                })
                .is_some();
            bordered && banded
        })
    }

    /// MSG-36, MSG-37: where the caret ends a complete draft whose last row is `last`, `Some(0)`
    /// with the caret after its last text, or the count of the rows from the last text through
    /// the caret's row, each without a glyph or a wrap, with the caret at its start and the input
    /// `redrawn` in this frame; otherwise `None`.
    fn draft_blank_rows(
        &self,
        draft: &str,
        byte: usize,
        (left, first): (usize, usize),
        last: usize,
        redrawn: Redrawn,
        terminal: &facade_screen::Screen,
    ) -> Option<usize> {
        let (column, row) = self.cursor;
        if row != last {
            return None;
        }
        let mut lines = draft.rsplit('\n');
        let last_line = lines.next()?;
        let last_text_row = first + lines.count();
        match row.checked_sub(last_text_row)? {
            0 => (byte >= last_line.len()).then_some(0),
            blank_rows
                if column == left
                    && (last_text_row + 1..=row).all(|row| {
                        self.continues.get(row) == Some(&false)
                            && self.from(row, left).iter().all(|cell| cell.text() == " ")
                    })
                    && match redrawn {
                        Redrawn::Whole(rows) => self.redrew(rows, terminal),
                        Redrawn::Moved => (first..=last_text_row)
                            .filter(|&row| self.row(row).iter().any(draws))
                            .all(|row| self.reprinted(row, terminal)),
                    } =>
            {
                Some(blank_rows)
            }
            _ => None,
        }
    }

    /// Whether this frame printed a glyph of row `row` after the write.
    fn reprinted(&self, row: usize, terminal: &facade_screen::Screen) -> bool {
        self.row(row)
            .iter()
            .any(|cell| draws(cell) && terminal.frame_printed_cell(row, cell.column))
    }

    fn redrew(&self, rows: Range<usize>, terminal: &facade_screen::Screen) -> bool {
        let mut drawn = false;
        for row in rows {
            for cell in self.row(row).iter().filter(|cell| draws(cell)) {
                if !terminal.frame_printed_cell(row, cell.column) {
                    return false;
                }
                drawn = true;
            }
        }
        drawn
    }

    fn cursor_at(&self, column: usize, row: usize) -> bool {
        self.cursor == (column, row)
    }

    fn logical_lines(&self) -> Vec<LogicalLine<'_>> {
        let mut lines: Vec<LogicalLine<'_>> = Vec::with_capacity(self.lines.len());
        for (row, text) in self.lines.iter().enumerate() {
            if self.continues.get(row) == Some(&true) {
                // A continuation at the top begins outside the visible screen.
                if let Some(line) = lines.last_mut() {
                    line.text.to_mut().push_str(text);
                }
            } else {
                lines.push(LogicalLine {
                    row,
                    text: Cow::Borrowed(text),
                });
            }
        }
        lines
    }

    /// The last logical line consumed by a menu pattern starting at `start`.
    fn menu_line_end(
        &self,
        pattern: &MenuLinePattern,
        lines: &[LogicalLine<'_>],
        start: usize,
    ) -> Option<usize> {
        let first = lines.get(start)?.text.as_ref();
        let wrapped = match pattern {
            MenuLinePattern::Regex(regex) => {
                return regex.is_match(first.trim_end_matches(' ')).then_some(start);
            }
            MenuLinePattern::Wrapped(wrapped) => wrapped,
        };
        let prefix = wrapped
            .prefix
            .find(first)
            .filter(|prefix| prefix.start() == 0)?;
        let first_text = first[prefix.end()..].trim_end_matches(' ');
        if first_text.is_empty() && prefix.as_str().trim().is_empty() {
            return None;
        }
        let mut expected = wrapped.text.strip_prefix(first_text)?;
        let mut end = start;
        // The display boundary determines the end, even after consuming the expected text.
        for (index, line) in lines.iter().enumerate().skip(start + 1) {
            let Some((indent, fragment)) = line.text.split_at_checked(wrapped.indent) else {
                break;
            };
            let fragment = fragment.trim_end_matches(' ');
            if fragment.is_empty()
                || indent.bytes().any(|byte| byte != b' ')
                || wrapped.stop_at_dim && self.dim_line(lines, index)
            {
                break;
            }
            // Word wrapping omits the space at a word boundary and can also split a word.
            expected = expected
                .strip_prefix(' ')
                .unwrap_or(expected)
                .strip_prefix(fragment)?;
            end = index;
        }
        expected.is_empty().then_some(end)
    }

    /// Every drawn cell of this logical line is dim, including its terminal continuations.
    fn dim_line(&self, lines: &[LogicalLine<'_>], index: usize) -> bool {
        let start = lines[index].row;
        let end = lines
            .get(index + 1)
            .map_or(self.cells.len(), |line| line.row);
        self.cells[start..end]
            .iter()
            .flatten()
            .filter(|cell| draws(cell))
            .all(|cell| cell.dim)
    }

    /// All screen rows of a menu or question's anchor, including continuations.
    fn menu_rows(&self, menu: &Menu, lines: &[LogicalLine<'_>]) -> Option<Range<usize>> {
        lines.iter().enumerate().find_map(|(start, line)| {
            let end = self.menu_line_end(&menu.selected, lines, start)?;
            if let Some(not) = &menu.not_selected
                && not.is_match(line.text.trim_end_matches(' '))
            {
                return None;
            }
            let after = end + 1;
            let next_fits = menu
                .next
                .as_ref()
                .is_none_or(|next| self.menu_line_end(next, lines, after).is_some());
            let hint_fits = menu.hint.as_ref().is_none_or(|hint| {
                (after..lines.len())
                    .take(hint.within.unwrap_or_else(|| lines.len() - after))
                    .any(|start| self.menu_line_end(&hint.pattern, lines, start).is_some())
            });
            (next_fits && hint_fits)
                .then(|| line.row..lines.get(after).map_or(self.height(), |line| line.row))
        })
    }

    /// No input box where the cursor is, because of `why`: `interaction` while a menu or question
    /// of the CLI's own shows, otherwise `unknown`.
    fn elsewhere(&self, why: impl Into<String>) -> Reading {
        let why = why.into();
        self.read_menu(&why).unwrap_or_else(|| unknown(why))
    }

    fn read_menu(&self, why: &str) -> Option<Reading> {
        if self.menus.is_empty() {
            return None;
        }
        let lines = self.logical_lines();
        for menu in self.menus {
            let Some(anchor) = self.menu_rows(menu, &lines) else {
                continue;
            };
            let what = match (&menu.selected, &menu.next) {
                (MenuLinePattern::Wrapped(_), _) => "a menu",
                (_, Some(_)) => "a selected menu item",
                (_, None) => "a question",
            };
            return Some(Reading {
                wait_kind: menu.wait_kind,
                ..interaction(
                    format!("{why}; the CLI shows {what} at row {}", anchor.start + 1),
                    anchor,
                )
            });
        }
        None
    }

    /// Reads the box after the prompt and its gap up to row `end`, with the first row for a probe.
    fn after_prompt(
        &self,
        prompt: usize,
        end: usize,
        what: &str,
        scrolled: Option<&CountedScroll>,
        probe_unstyled_hint: bool,
        column: usize,
    ) -> Reading {
        // The input's own rows hold nothing at all: a rule a person typed is text.
        let rest_blank = (prompt + 1..end).all(|y| all_space(self.row(y)));
        let line = line_of(self.row(prompt), prompt, column, !rest_blank, self.cursor);
        self.prompt_reading(prompt, end, what, scrolled, probe_unstyled_hint, column)
            .with_line(line)
    }

    fn prompt_reading(
        &self,
        prompt: usize,
        end: usize,
        what: &str,
        scrolled: Option<&CountedScroll>,
        probe_unstyled_hint: bool,
        column: usize,
    ) -> Reading {
        let place = format!("{what} at {}", row_span(prompt + 1, end));
        // Wrapped rows start under the first input cell.
        let lines: Vec<&Cells> = (prompt..end).map(|y| self.from(y, column)).collect();
        let first = self.from(prompt, column);
        let rest_blank = (prompt + 1..end).all(|y| all_space(self.row(y)));
        let at_start = self.cursor_at(column, prompt);
        let first_holds_writing = first.iter().any(written);
        if at_start
            && rest_blank
            && (hint_like(first) || probe_unstyled_hint && first_holds_writing)
        {
            return Reading {
                unsure: true,
                ..unknown(format!(
                    "{place} shows text at the start of the input; it may be a hint or a draft"
                ))
            };
        }
        if first_holds_writing || (prompt + 1..end).any(|y| holds_writing(&[self.row(y)])) {
            let (above, below) = match scrolled {
                Some(scrolled) if lines.len() > 1 => (
                    counted(&scrolled.above, joined(lines[0]).trim()),
                    counted(&scrolled.below, joined(lines[lines.len() - 1]).trim()),
                ),
                _ => (None, None),
            };
            let from = usize::from(above.is_some());
            let to = lines.len() - usize::from(below.is_some());
            return drafted(
                &place,
                (column, prompt + from),
                (above, below),
                &lines[from..to],
            );
        }
        if !rest_blank {
            return unknown(format!(
                "{place} contains dim text below the prompt row that is not a hint"
            ));
        }
        if !at_start {
            return unknown(format!(
                "{place} is empty, but the cursor is not at the start of the input"
            ));
        }
        match all_space(first) {
            true => usable(format!("{place} is empty")),
            false => usable(format!("{place} is empty except for its dim hint")),
        }
    }

    /// A draft whose scroll marks are outside the given input cells.
    fn scrolled_draft(
        &self,
        first: usize,
        what: &str,
        marks: (Option<u32>, Option<u32>),
        lines: &[&Cells],
        column: usize,
    ) -> Reading {
        let place = format!("{what} at {}", row_span(first + 1, first + lines.len()));
        let rest = lines[1..].iter().any(|line| !all_space(line));
        drafted(&place, (column, first), marks, lines).with_line(line_of(
            lines[0],
            first,
            column,
            rest,
            self.cursor,
        ))
    }

    /// What shows of an input whose other rows do not, `lines` from row `first`: `draft` where the last
    /// of them is the cursor's row with the cursor behind its text, as a paste leaves it, and no menu
    /// shows; otherwise `none`.
    fn as_pasted(
        &self,
        none: Reading,
        first: usize,
        lines: &[&Cells],
        draft: impl FnOnce() -> Reading,
    ) -> Reading {
        let (column, cursor_row) = self.cursor;
        let behind_text =
            (self.row(cursor_row).iter()).all(|cell| cell.column < column || !draws(cell));
        let pasted = first + lines.len() == cursor_row + 1 && behind_text && holds_writing(lines);
        match none.state {
            InputState::Unknown if pasted => draft(),
            _ => none,
        }
    }

    /// `frame`: input between two rules, with a prompt row unless it scrolled out.
    fn in_frame(
        &self,
        frame: &Frame,
        untouched_input: bool,
        hidden_hardware_caret: bool,
    ) -> Reading {
        let (cursor_column, cursor_row) = self.cursor;
        let missing = || {
            self.elsewhere(format!(
                "no input frame around the cursor at row {}",
                cursor_row + 1
            ))
        };
        let column = frame.indent + 2;
        if hidden_hardware_caret && !(column..self.cols).contains(&cursor_column) {
            return missing();
        }
        let blank_prefix = |y, width| all_space(self.row(y).get(..width).unwrap_or(self.row(y)));
        let wrapped = |y| blank_prefix(y, column);
        let prompt_at = |y: usize| self.input_prompt_at(frame, y);
        let (row_marks, rule_marks) = match &frame.scrolled {
            Scrolled::Rows(marks) => (Some(marks), None),
            Scrolled::Rules(marks) => (None, Some(marks)),
            Scrolled::LastColumn { .. } | Scrolled::Unmarked(_) | Scrolled::Scrollbar { .. } => {
                (None, None)
            }
        };
        // Up from the cursor over wrapped rows to the prompt, or to the upper rule over a draft that
        // scrolled.
        let upper = (0..=cursor_row)
            .rev()
            .find(|&y| prompt_at(y) || !wrapped(y))
            .and_then(|y| {
                if prompt_at(y) {
                    y.checked_sub(1)
                } else {
                    Some(y)
                }
            });
        let Some(upper) = upper else {
            return missing();
        };
        let first = upper + 1;
        if first > cursor_row {
            return missing();
        }
        let upper_at = frame.upper.is_match(&self.lines[upper]);
        let prompt_in_frame = upper_at && prompt_at(first);
        // MSG-53. A frame can miss one of its rules where the cursor places it: a caret that shows,
        // or the hidden cursor on the prompt row of a CLI that keeps it where typing goes. A blank
        // or decorated row then stands over the prompt row, and the lower rule bounds the input.
        let anchored = !hidden_hardware_caret || cursor_row == first;
        let open_top = !upper_at && anchored && prompt_at(first) && self.blank(upper);
        let above = rule_marks.and_then(|marks| counted(&marks.above, &self.lines[upper]));
        // A complete frame must identify both rules and its prompt when the CLI hides the caret.
        let unmarked = !hidden_hardware_caret
            && frame.scrolls_unmarked
            && above.is_none()
            && upper_at
            && !prompt_in_frame;
        if !(prompt_in_frame || open_top || !hidden_hardware_caret && (above.is_some() || unmarked))
        {
            return missing();
        }
        // Down over wrapped rows to the lower rule.
        let below_at =
            |y: usize| rule_marks.and_then(|marks| counted(&marks.below, &self.lines[y]));
        let lower_at = |y: usize| {
            frame.lower.is_match(&self.lines[y]) || !hidden_hardware_caret && below_at(y).is_some()
        };
        let lower = (first + 1..self.height())
            .find(|&y| lower_at(y) || !wrapped(y))
            .filter(|&y| lower_at(y));
        // Without the lower rule, the input runs from the prompt row over the set-in rows that hold
        // text. The first blank or not set-in row stands for the rule, and only the CLI's footer
        // may stand from there down.
        let open_end = || {
            (first + 1..self.height())
                .find(|&y| self.blank(y) || !wrapped(y))
                .filter(|&end| self.footer_only(end))
        };
        let open_bottom = lower.is_none() && prompt_in_frame && anchored;
        let Some(lower) = lower.or_else(|| open_bottom.then(open_end).flatten()) else {
            return missing();
        };
        if hidden_hardware_caret && cursor_row >= lower {
            return missing();
        }
        let partial = open_top || open_bottom;
        if partial && let Some(menu) = self.read_menu("the input frame is missing a line") {
            return menu;
        }
        // Claude Code 2.1.332 ends its footer with the notice, or the row above the frame when the
        // footer has no room.
        let ends_with_notice = |text: &str, y: usize| {
            self.lines.get(y).is_some_and(|line| {
                line.trim_end_matches(' ')
                    .strip_suffix(text)
                    .is_some_and(|before| before.is_empty() || before.ends_with(' '))
            })
        };
        if let Some(notice) = &frame.notice
            && let Some(row) = [Some(lower + 1), upper.checked_sub(1)]
                .into_iter()
                .flatten()
                .find(|&y| ends_with_notice(&notice.text, y))
        {
            return Reading {
                wait_kind: Some(notice.wait_kind),
                ..reading(
                    InputState::Interaction,
                    format!(
                        "the CLI shows a notice by the input frame at row {}",
                        row + 1
                    ),
                )
            };
        }
        let below = below_at(lower);
        let (above, below) = match self.scrollbars.iter().find(|bar| bar.upper == upper) {
            Some(bar) => (Some(bar.hidden.above), Some(bar.hidden.below)),
            None => (above, below),
        };
        if above.is_some() || below.is_some() || unmarked {
            let lines: Vec<&Cells> = (first..lower).map(|y| self.from(y, column)).collect();
            let draft =
                || self.scrolled_draft(first, "the input frame", (above, below), &lines, column);
            return match unmarked && below.is_none() {
                true => self.as_pasted(missing(), first, &lines, || draft().cut()),
                false => draft(),
            };
        }
        let framed = |reading: Reading| Reading {
            redraw_rows: if reading.unsure {
                Some(first..first + 1)
            } else {
                matches!(reading.state, InputState::Usable | InputState::Draft)
                    .then_some(upper..lower + 1)
            },
            ..reading
        };
        if let Some(hint) = &frame.dim_cursor_hint
            && lower == first + 1
            && self.cursor_at(column, first)
        {
            let cells = self.from(first, column);
            let dim_after_cursor = cells.split_first().is_some_and(|(cursor, rest)| {
                cursor.column == column
                    && cursor.inverse
                    && draws(cursor)
                    && rest
                        .iter()
                        .all(|cell| !draws(cell) || cell.dim && !cell.inverse)
            });
            if dim_after_cursor && joined(cells).trim_end() == hint.as_str() {
                let line = line_of(self.row(first), first, column, false, self.cursor);
                return framed(
                    usable(format!(
                        "the input frame at row {} shows its dim hint",
                        first + 1
                    ))
                    .with_line(line),
                );
            }
        }
        if let Some(mode) = &frame.placeholder {
            let one_row = lower == first + 1;
            let footer = self
                .lines
                .get(lower + 1)
                .is_some_and(|line| mode.footer.is_match(line));
            let shown = joined(self.from(first, column));
            let shown = shown.trim_end();
            if one_row && footer && mode.texts.iter().any(|text| names_mode(shown, text)) {
                let place = format!("the input frame at row {}", first + 1);
                return framed(match self.cursor_at(column, first) {
                    true => usable(format!(
                        "{place} shows its mode placeholder above a footer indicating empty input"
                    )),
                    false => unknown(format!(
                        "{place} shows its mode placeholder, but the cursor is not at the start of \
                         the input"
                    )),
                });
            }
        }
        // MSG-56: the rows under the cursor's row that each show one of the CLI's suggestions, down
        // to the lower rule, are no part of the draft.
        let end = match &frame.suggestion {
            Some(suggestion) => (cursor_row + 1..lower)
                .find(|&y| {
                    (y..lower).all(|y| suggestion.is_match(joined(self.from(y, column)).trim_end()))
                })
                .unwrap_or(lower),
            None => lower,
        };
        let input = self.after_prompt(
            first,
            end,
            "the input frame",
            row_marks,
            untouched_input && frame.probe_unstyled_hint,
            column,
        );
        // The CLI shows over the box that it is still preparing the input: its mark on a whole
        // row, then its own rows down to the upper rule. Blank and decorated rows, and a notice
        // of up to `NOTICE_ROWS` rows, may stand among them; a mark further up is the
        // transcript's.
        let whole = |y: usize| {
            self.continues.get(y) != Some(&true) && self.continues.get(y + 1) != Some(&true)
        };
        let preparing = || {
            let Some((mark, own)) = frame.waiting_above.split_first() else {
                return false;
            };
            let mut others = 0;
            for y in (0..upper).rev() {
                let row = self.lines[y].trim_end_matches(' ');
                if whole(y) && mark.is_match(row) {
                    return true;
                }
                if self.blank(y) || whole(y) && own.iter().any(|pattern| pattern.is_match(row)) {
                    continue;
                }
                others += 1;
                if others > NOTICE_ROWS {
                    return false;
                }
            }
            false
        };
        if (input.unsure || input.state == InputState::Usable) && preparing() {
            return unknown_for(
                UnknownCause::Starting,
                "the CLI is still preparing the input frame",
            );
        }
        framed(input)
    }

    /// `prompt`: a prompt row above a model line, or a scrolled input without the model line.
    fn in_prompt(&self, rule: &Prompt) -> Reading {
        let cursor_row = self.cursor.1;
        let missing_model = || {
            self.elsewhere(
                "no model line with a blank row above it was found at the bottom of the screen",
            )
        };
        let Some(bottom) = (0..self.height()).rev().find(|&y| !self.blank(y)) else {
            return missing_model();
        };
        let wraps_at = |y: usize| {
            let rows = rule.wrapped_model_line.as_ref().zip(self.lines.get(y + 1));
            rows.is_some_and(|(pattern, next)| {
                pattern.is_match(&format!("{}\n{next}", self.lines[y].trim_end()))
            })
        };
        let model_at =
            |y: usize| y >= 2 && (rule.model_line.is_match(&self.lines[y]) || wraps_at(y));
        let model = [Some(bottom), bottom.checked_sub(1)]
            .into_iter()
            .flatten()
            .find(|&y| model_at(y))
            .filter(|&y| self.blank(y - 1))
            .or_else(|| {
                let has_hint = rule
                    .wrapped_footer_hint
                    .as_ref()
                    .is_some_and(|hint| hint.is_match(self.lines[bottom].trim_end()));
                let footer_end = bottom + usize::from(!has_hint);
                // A draft can hide the hint. The colored model label still anchors the footer.
                (0..footer_end)
                    .rev()
                    .take_while(|&y| self.wrapped(y) && !self.blank(y))
                    .last()
                    .filter(|&y| {
                        model_at(y)
                            && self.blank(y - 1)
                            && (has_hint || self.row(y).get(2).is_some_and(|cell| cell.colored))
                    })
            });
        // The input ends before the blank row above the model line, or after the last row with text.
        let last = model.map_or(bottom, |model| model - 2);
        let end = last + 1;
        let prompt_at = |y: usize| {
            let glyph = self.char(y, 0);
            (glyph == rule.prompt || rule.alternate_prompt.as_deref() == Some(glyph))
                && self.char(y, 1) == " "
        };
        let start = cursor_row.min(last);
        let prompt = (0..=start)
            .rev()
            .find(|&y| prompt_at(y) || !(self.wrapped(y) || all_space(self.row(y))))
            .filter(|&y| prompt_at(y));
        let Some(prompt) = prompt else {
            if model.is_none() {
                return missing_model();
            }
            return self.elsewhere("no prompt row was found above the cursor in the input");
        };
        let marked = |y: usize, mark: &str| {
            self.row(y)
                .last()
                .is_some_and(|cell| cell.column + 1 == self.cols && cell.dim && cell.text() == mark)
        };
        let (above, below) = match &rule.scrolled {
            Scrolled::LastColumn { above, below } if model.is_none() => {
                (marked(prompt, above), marked(last, below))
            }
            _ => (false, false),
        };
        if model.is_none() && !above && !below {
            return self.without_model_line(prompt, prompt_at, missing_model());
        }
        // The upward scroll mark anchors trailing blank draft rows when the model line is gone.
        let end = if above && !below && self.cursor.0 >= 2 {
            end.max(cursor_row + 1)
        } else {
            end
        };
        if !(prompt..end).contains(&cursor_row) {
            return if model.is_some() {
                self.elsewhere(format!(
                    "the cursor at row {} is not in the input above the model line",
                    cursor_row + 1
                ))
            } else {
                missing_model()
            };
        }
        let stranger = (cursor_row + 1..end).find(|&y| !self.wrapped(y) && !all_space(self.row(y)));
        if let Some(y) = stranger {
            return self.elsewhere(format!(
                "row {} below the cursor is not part of the input",
                y + 1
            ));
        }
        if model.is_some() {
            return Reading {
                input_rows: Some(prompt..end),
                ..self.after_prompt(prompt, end, "the input", None, false, 2)
            };
        }
        let lines: Vec<&Cells> = (prompt..end)
            .map(|y| {
                let row = self.row(y);
                let marked = (y == prompt && above) || (y == last && below);
                row.get(2..row.len() - usize::from(marked))
                    .unwrap_or_default()
            })
            .collect();
        self.scrolled_draft(
            prompt,
            "the input",
            (above.then_some(1), below.then_some(1)),
            &lines,
            2,
        )
    }

    /// A prompt input whose CLI left its model line out, as one does where a draft does not fit
    /// with it, from row `prompt`: a draft where its last row is the cursor's and holds text, and
    /// only blank rows are under it but for the screen's last, where the CLI keeps its status, and no
    /// menu shows; otherwise `none`. An empty input keeps its model line.
    fn without_model_line(
        &self,
        prompt: usize,
        prompt_at: impl Fn(usize) -> bool,
        none: Reading,
    ) -> Reading {
        let cursor_row = self.cursor.1;
        let under = cursor_row + 1;
        let status = |y: usize| y > under && y + 1 == self.height() && !prompt_at(y);
        let alone = (under..self.height()).all(|y| self.blank(y) || status(y));
        if prompt > cursor_row || self.blank(cursor_row) || !alone {
            return none;
        }
        let lines: Vec<&Cells> = (prompt..under).map(|y| self.from(y, 2)).collect();
        self.as_pasted(none, prompt, &lines, || {
            self.scrolled_draft(prompt, "the input", (None, None), &lines, 2)
        })
    }

    /// `editor`: rows under a status band, beside a rail, or between two rules.
    fn in_editor(&self, rule: &Editor, cursor_visible: bool) -> Reading {
        if let Some(rail) = &rule.rail {
            return self.in_editor_rail(rule, rail, cursor_visible);
        }
        let (column, cursor_row) = self.cursor;
        let limit = match &rule.scrolled {
            Scrolled::Unmarked(height) => Some(height.visible_rows(self.height(), rule.most_rows)),
            _ => None,
        };
        if let Some(limit) = limit {
            if let Some(band) = &rule.band
                && let Some(reading) =
                    self.in_editor_band(band, cursor_visible, limit + 1, rule.composer.as_deref())
            {
                return reading;
            }
            if let Some(composer) = &rule.composer
                && let Some(band) = &rule.band
                && let Some(reading) =
                    self.in_composer(composer, &band.prompt, cursor_visible, limit)
            {
                return reading;
            }
        }
        let tallest = (self.height() as f64 * rule.most_share).floor() as usize;
        let tallest = limit.unwrap_or_else(|| tallest.max(rule.most_rows));
        // The rule that closes a notice in the transcript is not the editor's.
        let upper = (0..cursor_row)
            .rev()
            .find(|&y| rule.upper.is_match(&self.lines[y]))
            .filter(|&y| {
                rule.question
                    .as_ref()
                    .is_none_or(|question| !self.closes_transcript_notice(question, y))
            });
        let lower = (cursor_row..self.height()).find(|&y| rule.lower.is_match(&self.lines[y]));
        let rules = upper
            .zip(lower)
            .filter(|(upper, lower)| (1..=tallest).contains(&(lower - upper - 1)));
        let open = match rules {
            Some(_) => None,
            None => self.open_editor(rule, upper, cursor_row),
        };
        let Some((upper, lower)) = rules.or(open) else {
            let none = self.elsewhere(format!(
                "no editor between two separator lines was found around the cursor at row {}",
                cursor_row + 1
            ));
            return self.cut_editor(rule, upper, lower, none);
        };
        let partial = open.is_some();
        if partial && let Some(menu) = self.read_menu("the editor is missing a line") {
            return menu;
        }
        let place = format!("the editor at {}", row_span(upper + 2, lower));
        if let Some(question) = &rule.question
            && let Some((row, certain)) = self.question_row(question, upper, lower)
        {
            return match certain {
                true => interaction(
                    format!("{place} is for a CLI question shown at row {}", row + 1),
                    row..row + 1,
                ),
                false => unknown(format!(
                    "{place} may be for a CLI question, based on row {} above its footer",
                    row + 1
                )),
            };
        }
        let cursor_in_editor =
            self.own_cursor(cursor_row, column) || (rule.hardware_cursor && cursor_visible);
        if cursor_row == lower || !cursor_in_editor {
            return unknown(format!(
                "{place} has no editor cursor at the terminal cursor's position, row {}",
                cursor_row + 1
            ));
        }
        if self.editor_is_provisioning(rule, upper) {
            return unknown_for(
                UnknownCause::Starting,
                format!("the CLI is still preparing tools above {place}"),
            );
        }
        let lines: Vec<&Cells> = (upper + 1..lower).map(|y| self.row(y)).collect();
        if limit == Some(lines.len()) {
            let at = self
                .row(cursor_row)
                .partition_point(|cell| cell.column < column);
            return self.full_editor(lower, at, lines, &place);
        }
        let marks = match &rule.scrolled {
            Scrolled::Rules(marks) => (
                counted(&marks.above, &self.lines[upper]),
                counted(&marks.below, &self.lines[lower]),
            ),
            _ => (None, None),
        };
        self.editor_reading(upper + 1, 0, &lines, &place, marks, column <= 3)
    }

    /// The rows of an editor that misses one of its rules, a blank row standing in its place. With
    /// no upper rule, the editor is the cursor's row right over the lower rule, under blank rows up
    /// to what the CLI drew itself: a rule, styled text, text set in from the editor's first column
    /// as the transcript is, or the screen's top. With no lower rule, only an empty editor reads:
    /// the cursor's empty row right under the upper rule, over a blank row and only the CLI's
    /// footer. A draft's rows there are no different from the footer's.
    fn open_editor(
        &self,
        rule: &Editor,
        upper: Option<usize>,
        cursor_row: usize,
    ) -> Option<(usize, usize)> {
        let above = cursor_row.checked_sub(1)?;
        let under = cursor_row + 1;
        if under < self.height()
            && rule.lower.is_match(&self.lines[under])
            && all_space(self.row(above))
        {
            let own = (0..above)
                .rev()
                .find(|&y| !all_space(self.row(y)))
                .is_none_or(|y| {
                    let row = self.row(y);
                    decoration(row)
                        || styled_only(row)
                        || row
                            .iter()
                            .find(|cell| draws(cell))
                            .is_some_and(|cell| cell.column > 0)
                });
            return own.then_some((above, under));
        }
        (upper == Some(above)
            && all_space(self.row(cursor_row))
            && under < self.height()
            && all_space(self.row(under))
            && self.footer_only(under))
        .then_some((above, under))
    }

    /// Whether only the CLI's footer stands from row `from` down, under an input that misses its
    /// lower rule: at most one block of rows that show something, with blank rows around it. More
    /// blocks could hold the rest of a draft whose next line is empty.
    fn footer_only(&self, from: usize) -> bool {
        let blocks = (from..self.height())
            .filter(|&y| !self.blank(y) && (y == from || self.blank(y - 1)))
            .count();
        blocks <= 1
    }

    fn editor_is_provisioning(&self, rule: &Editor, upper: usize) -> bool {
        if rule.provisioning.is_empty() {
            return false;
        }
        let mut lines = self.logical_lines();
        lines.truncate(lines.partition_point(|line| line.row < upper));
        // The CLI keeps the notices in its transcript. The newest notice for each tool
        // says whether it is still downloading.
        rule.provisioning.iter().any(|tool| {
            (0..lines.len()).rev().find_map(|index| {
                let notice = &lines[index..];
                if self.provisioning_installed(notice, &tool.installed, &tool.executable)
                    || self.provisioning_suffix(notice, &tool.failed).is_some()
                {
                    return Some(false);
                }
                (self
                    .provisioning_suffix(notice, &tool.downloading)
                    .is_some_and(|(_, suffix)| suffix.is_empty())
                    && (!self.shows_dim() || self.logical_text_cells(&lines[index]).all(styled)))
                .then_some(true)
            }) == Some(true)
        })
    }

    fn provisioning_installed(
        &self,
        lines: &[LogicalLine<'_>],
        prefix: &str,
        executable: &str,
    ) -> bool {
        let Some((last, suffix)) = self.provisioning_suffix(lines, prefix) else {
            return false;
        };
        if last == 0 {
            return !suffix.is_empty();
        }
        let Some(style) = self.provisioning_style(&lines[last]) else {
            return false;
        };
        let mut path = suffix.to_owned();
        for line in &lines[last + 1..] {
            if provisioning_path(&path, executable) {
                return true;
            }
            let Some(fragment) = self.provisioning_continuation(line, style) else {
                return false;
            };
            path.push_str(fragment);
        }
        provisioning_path(&path, executable)
    }

    /// Pi also wraps notices itself, adding a margin to every row and dropping the space at a
    /// word break. Match the prefix and return its suffix and final logical row.
    fn provisioning_suffix<'line>(
        &self,
        lines: &'line [LogicalLine<'_>],
        mut prefix: &str,
    ) -> Option<(usize, &'line str)> {
        let (first, rest) = lines.split_first()?;
        let fragment = first.text.trim_end_matches(' ').strip_prefix(' ')?;
        if let Some(suffix) = fragment.strip_prefix(prefix) {
            return Some((0, suffix));
        }
        prefix = prefix.strip_prefix(fragment)?.trim_start_matches(' ');
        let style = self.provisioning_style(first)?;
        for (index, line) in rest.iter().enumerate() {
            let fragment = self.provisioning_continuation(line, style)?;
            if let Some(suffix) = fragment.strip_prefix(prefix) {
                return Some((index + 1, suffix));
            }
            prefix = prefix.strip_prefix(fragment)?.trim_start_matches(' ');
        }
        None
    }

    fn provisioning_continuation<'line>(
        &self,
        line: &'line LogicalLine<'_>,
        style: (u32, bool, bool, bool),
    ) -> Option<&'line str> {
        let fragment = line.text.trim_end_matches(' ').strip_prefix(' ')?;
        (!fragment.starts_with(' ') && self.provisioning_style(line) == Some(style))
            .then_some(fragment)
    }

    fn logical_text_cells(&self, line: &LogicalLine<'_>) -> impl Iterator<Item = &VisibleCell> {
        let following = self
            .continues
            .iter()
            .skip(line.row + 1)
            .take_while(|&&continues| continues)
            .count();
        self.cells[line.row..=line.row + following]
            .iter()
            .flatten()
            .filter(|cell| draws(cell))
    }

    fn provisioning_style(&self, line: &LogicalLine<'_>) -> Option<(u32, bool, bool, bool)> {
        let mut styles = self
            .logical_text_cells(line)
            .map(|cell| (cell.foreground, cell.dim, cell.bold, cell.inverse));
        let first = styles.next()?;
        styles.all(|style| style == first).then_some(first)
    }

    fn in_editor_rail(&self, rule: &Editor, rail: &EditorRail, cursor_visible: bool) -> Reading {
        let (column, cursor_row) = self.cursor;
        let missing = || self.elsewhere("no complete interactive input box around the cursor");
        if !cursor_visible && !rail.hidden_cursor_in_rail {
            return missing();
        }

        let (bounds, start, end) = if self.char(cursor_row, 0) == "┃" {
            (
                self.editor_rail_bounds(cursor_row),
                2,
                self.cols.saturating_sub(1),
            )
        } else {
            let start = unicode_width::UnicodeWidthStr::width(rail.fallback_prompt.as_str());
            (
                self.editor_fallback_bounds(rule, rail, cursor_row, start),
                start,
                self.cols.saturating_sub(3),
            )
        };
        // MSG-53. A box that misses a border reads only where the caret shows.
        let bounds = bounds.filter(|&(_, _, partial)| !partial || cursor_visible);
        let Some((upper, lower, partial)) = bounds else {
            return missing();
        };
        let first = upper + 1;
        let limit = (self.height().saturating_sub(4) / 2).max(3);
        if !(start..end).contains(&column) || lower - first > limit {
            return missing();
        }

        // The rail can also enclose shell input, so both layouts need a recognized mode footer.
        let Some(footer) = self.lines.get(lower + 1) else {
            return missing();
        };
        if !rail.footer.is_match(footer)
            && rail
                .working_footer
                .as_ref()
                .is_none_or(|pattern| !pattern.is_match(footer))
        {
            return missing();
        }
        if footer
            .split(" · ")
            .any(|segment| rail.other_modes.iter().any(|mode| mode == segment.trim()))
        {
            return missing();
        }
        let hidden = (!cursor_visible).then_some("the terminal cursor is hidden");
        let open = partial.then_some("the input box is missing a border");
        if let Some(why) = hidden.or(open)
            && let Some(menu) = self.read_menu(why)
        {
            return menu;
        }

        let mut lines = Vec::new();
        for row in first..lower {
            let cells = self.row(row);
            let from = cells.partition_point(|cell| cell.column < start);
            let to = cells.partition_point(|cell| cell.column < end);
            if !all_space(&cells[to..]) {
                return missing();
            }
            lines.push(&cells[from..to]);
        }
        // The cursor's row among them. Where the lower border is missing, the cursor can stand
        // under them, on the blank row that takes the border's place (MSG-53).
        let cursor_line = cursor_row
            .checked_sub(first)
            .filter(|&row| row < lines.len());
        // MSG-56: text drawn from the cursor on in another color than the text before it, or dim
        // after text that is not, is no part of the draft.
        if let Some(row) = cursor_line {
            lines[row] = without_prediction(lines[row], column);
            // A rule can also describe a command's argument hint drawn in the typed text's own
            // style, after that command at the start of the draft.
            if row == 0
                && let Some(hint) = &rail.argument_hint
            {
                lines[row] = without_argument_hint(lines[row], column, hint);
            }
        }
        let place = format!("the editor at {}", row_span(first + 1, lower));
        let notice = rail
            .live_notice
            .as_ref()
            .filter(|notice| self.editor_live_notice(notice, upper));
        if let Some(notice) = notice {
            return Reading {
                wait_kind: notice.wait_kind,
                ..reading(
                    InputState::Interaction,
                    format!("the CLI shows a live notice above {place}"),
                )
            };
        }
        if lines.len() == limit {
            let at = cursor_line.map_or(0, |row| {
                lines[row].partition_point(|cell| cell.column < column)
            });
            return self.full_editor(lower, at, lines, &place);
        }
        self.editor_reading(first, start, &lines, &place, (None, None), column == start)
    }

    /// The notice on whole rows anywhere above the upper rule, however many rows stand between.
    fn editor_live_notice(&self, notice: &EditorLiveNotice, upper: usize) -> bool {
        (0..upper).any(|bottom| self.editor_notice_ends_at(&notice.text, bottom))
    }

    fn editor_notice_text(&self, row: usize) -> Option<&str> {
        let cells = self.cells.get(row)?;
        if !self.editor_notice_row_complete(row) {
            return None;
        }
        let last = cells.iter().rposition(|cell| cell.text() != " ")?;
        let literal = &cells[..=last];
        // Copilot still draws the notice in bold with --no-color.
        let colored = literal[0].colored;
        (literal[0].column == 0
            && literal
                .iter()
                .all(|cell| cell.bold && cell.colored == colored))
        .then(|| self.lines[row].trim_end_matches(' '))
    }

    /// The notice's text ends on row `bottom`: all of it there, or its last words there and the
    /// words before them on the rows right above, each row holding whole words.
    fn editor_notice_ends_at(&self, text: &str, bottom: usize) -> bool {
        let mut remaining = text;
        for row in (0..=bottom).rev() {
            let Some(shown) = self.editor_notice_text(row) else {
                return false;
            };
            let Some(prefix) = remaining.strip_suffix(shown) else {
                return false;
            };
            if prefix.is_empty() {
                return true;
            }
            let Some(unmatched) = prefix.strip_suffix(' ') else {
                return false;
            };
            remaining = unmatched;
        }
        false
    }

    fn editor_notice_row_complete(&self, row: usize) -> bool {
        self.continues
            .get(row..=row + 1)
            .is_some_and(|wraps| wraps == [false, false])
    }

    /// The rows of the rail's box around the cursor row, between its two caps, and whether one cap
    /// is missing. A blank row then stands in its place (MSG-53).
    fn editor_rail_bounds(&self, cursor_row: usize) -> Option<(usize, usize, bool)> {
        let interior = |row| {
            self.row(row).first().is_some_and(|cell| {
                cell.column == 0 && cell.text() == "┃" && cell.colored && self.char(row, 1) == " "
            })
        };
        if !interior(cursor_row) {
            return None;
        }
        let upper = (0..cursor_row).rev().find(|&row| !interior(row))?;
        let lower = (cursor_row + 1..self.height()).find(|&row| !interior(row))?;
        let cap = |row, glyph, fill| {
            let cells = self.row(row);
            cells.len() == self.cols
                && cells.iter().enumerate().all(|(column, cell)| {
                    cell.column == column
                        && cell.colored
                        && cell.text() == if column == 0 { glyph } else { fill }
                })
        };
        match (cap(upper, "╻", "▄"), cap(lower, "╹", "▀")) {
            (true, true) => Some((upper, lower, false)),
            (true, false) => self.blank(lower).then_some((upper, lower, true)),
            (false, true) => self.blank(upper).then_some((upper, lower, true)),
            (false, false) => None,
        }
    }

    /// The rows of the input box around the prompt row, between its two borders, and whether one
    /// border is missing. A blank row then stands in its place; the prompt row bounds the input
    /// from above, and the input's rows from below where the lower border is missing.
    fn editor_fallback_bounds(
        &self,
        rule: &Editor,
        rail: &EditorRail,
        cursor_row: usize,
        start: usize,
    ) -> Option<(usize, usize, bool)> {
        let border = |row, pattern: &Regex| {
            self.row(row)
                .iter()
                .map(|cell| cell.column)
                .eq(0..self.cols)
                && pattern.is_match(&self.lines[row])
        };
        let wrapped = |row| {
            self.row(row).get(..start).is_some_and(|cells| {
                cells
                    .iter()
                    .enumerate()
                    .all(|(column, cell)| cell.column == column && cell.text() == " ")
            })
        };
        // Up from the cursor over wrapped rows to the prompt row, and down from it.
        let first = (0..=cursor_row).rev().find(|&row| !wrapped(row))?;
        if !self.lines[first].starts_with(&rail.fallback_prompt) {
            return None;
        }
        let upper = first.checked_sub(1)?;
        let below = (first + 1..self.height()).find(|&row| !wrapped(row));
        match (
            border(upper, &rule.upper),
            below.filter(|&row| border(row, &rule.lower)),
        ) {
            (true, Some(lower)) => Some((upper, lower, false)),
            (false, Some(lower)) => self.blank(upper).then_some((upper, lower, true)),
            (true, None) => {
                let end = below.unwrap_or(self.height());
                let last = (first..end).rev().find(|&row| !self.blank(row))?;
                (last + 1 < end).then_some((upper, last + 1, true))
            }
            (false, None) => None,
        }
    }

    /// Once the status and prompt identify a band, declines any incomplete input box there.
    fn in_editor_band(
        &self,
        band: &EditorBand,
        cursor_visible: bool,
        limit: usize,
        composer: Option<&crate::EditorComposer>,
    ) -> Option<Reading> {
        let (column, cursor_row) = self.cursor;
        let first = (1..=cursor_row).rev().find(|&row| {
            self.lines[row].starts_with(&band.prompt) && band.top.is_match(&self.lines[row - 1])
        })?;
        let incomplete = || Some(self.elsewhere("the editor area has no complete input box"));
        let start = unicode_width::UnicodeWidthStr::width(band.prompt.as_str());
        let split_row = |row| {
            let cells = self.row(row);
            cells.split_at(cells.partition_point(|cell| cell.column < start))
        };
        let status_text = self
            .row(first - 1)
            .iter()
            .skip_while(|cell| cell.text() != " ")
            .nth(1);
        let (prompt, _) = split_row(first);
        if !cursor_visible
            || !(start..self.cols).contains(&column)
            || !status_text.is_some_and(|cell| cell.colored && draws(cell))
            || !prompt.iter().all(|cell| cell.colored)
        {
            return incomplete();
        }

        // The painted margin identifies continuation rows even when their input is blank.
        let end = (first + 1..self.height())
            .find(|&row| {
                let (gutter, _) = split_row(row);
                gutter.len() != start
                    || !gutter.iter().all(|cell| cell.colored && cell.text() == " ")
            })
            .unwrap_or_else(|| self.height());
        // Under the band: decoration, or blank rows without the painted margin.
        let under_band = |row: usize| {
            decoration(self.row(row))
                || all_space(self.row(row)) && !split_row(row).0.iter().any(|cell| cell.colored)
        };
        if cursor_row >= end || end - first > limit || !(end..self.height()).all(under_band) {
            return incomplete();
        }

        let place = format!("the editor at {}", row_span(first + 1, end));
        let mut lines: Vec<&Cells> = (first..end).map(|row| split_row(row).1).collect();
        let editor_row = match lines.as_slice() {
            [row] => Some(*row),
            _ => None,
        };
        let typed = &mut lines[cursor_row - first];
        if end == first + 1
            && let Some(hint) = composer.map(|composer| composer.hint.as_str())
        {
            *typed = composer::without_hint(typed, column, start, self.cols, hint);
        }
        *typed = without_prediction(typed, column);
        if lines.len() == limit {
            let at = split_row(cursor_row)
                .1
                .partition_point(|cell| cell.column < column);
            return Some(self.full_editor(end, at, lines, &place));
        }
        let reading = self.editor_reading(
            first,
            start,
            &lines,
            &place,
            (None, None),
            column <= start + composer::NEAR_START,
        );
        Some(self.with_paste_preview(composer, editor_row, reading))
    }

    fn full_editor(&self, end: usize, at: usize, mut lines: Vec<&Cells>, place: &str) -> Reading {
        let mut reading = unknown(format!(
            "{place} fills the visible area and may contain rows hidden by scrolling"
        ));
        let last_row = lines.len() - 1;
        let last = lines[last_row];
        let at = at.min(last.len());
        let ahead = last[at..].iter().any(written);
        // A last row that fills the screen's width can keep the cursor on its last character,
        // which can be two columns wide.
        let mut rest = last[at..].iter().filter(|cell| written(cell));
        let fills = matches!((rest.next(), rest.next()), (Some(cell), None)
            if cell.column == self.cursor.0
                && cell.column + unicode_width::UnicodeWidthStr::width(cell.text()).max(1)
                    == self.cols);
        if self.cursor.1 + 1 == end && (fills || !ahead) && holds_writing(&lines) {
            if !fills {
                lines[last_row] = &last[..at];
            }
            reading.paste_tail = Some(draft_text(&lines));
            reading.tail_fills_row = fills;
        }
        reading
    }

    /// The row that shows that the editor between these rules may answer a question of the CLI's,
    /// and whether it shows that for certain: its keys under it; or, where they are out of sight, the
    /// rule over the question, a blank row, the question and a blank row over it, for certain where
    /// the footer is cut too, as the CLI cuts its footer first. Over a whole footer, an extension's
    /// rows under the question or a footer of more rows may have taken the keys' place, and the CLI's
    /// own input may stand under such rows as well.
    fn question_row(
        &self,
        question: &Question,
        upper: usize,
        lower: usize,
    ) -> Option<(usize, bool)> {
        let shown = |y: usize| y < self.height() && !self.blank(y);
        let keys = lower + 2;
        if !shown(lower + 1) && shown(keys) && question.keys.is_match(&self.lines[keys]) {
            return Some((keys, true));
        }
        // The rule over the question, a blank row, then the question. Rows that a notice or a rule
        // adds between the question and the editor are passed over.
        let asked = |top: usize| top + 2 < upper && !shown(top + 1) && shown(top + 2);
        let top = (0..upper)
            .rev()
            .filter(|&y| question.top.is_match(&self.lines[y]))
            .find(|&y| asked(y))?;
        if self.closes_transcript_notice(question, top) {
            return None;
        }
        let footer = (1..=question.footer_rows).all(|row| shown(lower + row));
        // A rule on the screen's first row may close something above the screen, such as a notice
        // in the transcript. Over a whole footer it is no question's: a question that reaches the
        // first row has had the footer cut (MSG-53).
        if top == 0 && footer {
            return None;
        }
        Some((top, !footer && top > 0))
    }

    /// Whether the rule at `rule_row` closes a notice in the CLI's transcript: the rows from the
    /// rule before it, or from the screen's first row, match `transcript_notice` (TERM-56, MSG-29).
    /// Pi's package notice can leave its closing rule above a reply even after its first rows
    /// scroll out of view.
    fn closes_transcript_notice(&self, question: &Question, rule_row: usize) -> bool {
        let Some(notice) = &question.transcript_notice else {
            return false;
        };
        let first = (0..rule_row)
            .rev()
            .find(|&y| question.top.is_match(&self.lines[y]))
            .unwrap_or(0);
        notice.is_match(&self.lines[first..rule_row].join("\n"))
    }

    /// A draft in an editor the screen has no room for, otherwise `none`. The CLI keeps the cursor's
    /// row: it leaves out the rows after it, the lower rule with them, then the rows before it, the
    /// upper rule with them, or the editor's first rows lie above the screen's top. Only the rows that
    /// are the editor's however much was left out are read, and never as an empty input: an empty
    /// editor always has its room.
    fn cut_editor(
        &self,
        rule: &Editor,
        upper: Option<usize>,
        lower: Option<usize>,
        none: Reading,
    ) -> Reading {
        let (column, cursor_row) = self.cursor;
        let Some(least_rows) = rule.least_rows else {
            return none;
        };
        let under = cursor_row + 1;
        // The editor ends with the cursor's row: over its lower rule, the CLI's footer or the
        // screen's end.
        let ends = match lower {
            Some(lower) => lower == under && upper.is_none(),
            None => under == self.height() || styled_only(self.row(under)),
        };
        let kept = under.saturating_sub(least_rows);
        let upper = upper.filter(|&upper| upper >= kept);
        let first = upper.map_or(kept, |upper| upper + 1);
        let lines: Vec<&Cells> = (first..under).map(|y| self.row(y)).collect();
        let plain = lines
            .iter()
            .all(|line| !line.iter().any(|cell| draws(cell) && styled(cell)));
        if !ends || !plain || !self.own_cursor(cursor_row, column) {
            return none;
        }
        self.as_pasted(none, first, &lines, || {
            let above = match (upper, &rule.scrolled) {
                (Some(upper), Scrolled::Rules(marks)) => counted(&marks.above, &self.lines[upper]),
                _ => None,
            };
            let place = format!(
                "the partially visible editor at {}",
                row_span(first + 1, under)
            );
            let rest = lines[1..].iter().any(|line| !all_space(line));
            let line = line_of(lines[0], first, 0, rest, self.cursor);
            let draft = drafted(&place, (0, first), (above, None), &lines).with_line(line);
            match upper {
                Some(_) => draft,
                None => draft.cut(),
            }
        })
    }

    fn editor_reading(
        &self,
        first: usize,
        start: usize,
        lines: &[&Cells],
        place: &str,
        marks: (Option<u32>, Option<u32>),
        near_start: bool,
    ) -> Reading {
        let column = self.cursor.0;
        // One row, with the cursor in its first columns and nothing drawn before it.
        let at_start = lines.len() == 1
            && near_start
            && !lines[0]
                .iter()
                .any(|cell| cell.column < column && draws(cell));
        let reading = if at_start && hint_like(lines[0]) {
            Reading {
                unsure: true,
                // A complete redraw of this row is live evidence, as for a prompt row's hint.
                redraw_rows: Some(first..first + 1),
                ..unknown(format!(
                    "{place} shows colored text at the start of the input; it may be a hint or a draft"
                ))
            }
        } else if holds_writing(lines) {
            drafted(place, (start, first), marks, lines)
        } else if lines.len() > 1 || !near_start {
            unknown(format!(
                "{place} is empty, but the cursor is not at the start of the input"
            ))
        } else {
            usable(format!("{place} is empty"))
        };
        let rest = lines[1..].iter().any(|line| !all_space(line));
        reading.with_line(line_of(lines[0], first, start, rest, self.cursor))
    }

    /// `box`: rows that start with a bar, above a half-block border.
    fn in_box(&self, rule: &BoxInput) -> Reading {
        let (column, cursor_row) = self.cursor;
        let missing = || {
            self.elsewhere(format!(
                "no input box around the cursor at row {}",
                cursor_row + 1
            ))
        };
        let Some(bar) = self.row(cursor_row).iter().position(draws) else {
            return missing();
        };
        let gap_width = if self.cols < rule.narrow_below { 1 } else { 2 };
        let text_from = bar + 1 + gap_width;
        // A row that starts with the bar.
        let barred = |y: usize| self.char(y, bar) == rule.bar && all_space(&self.row(y)[..bar]);
        let border = (cursor_row + 1..self.height()).find(|&y| !barred(y));
        // OpenCode can draw a sidebar beside the box. The border's edge ends where the box does.
        let right = border
            .filter(|&border| self.char(border, bar) == rule.corner)
            .and_then(|border| {
                let row = self.row(border);
                let from = row.partition_point(|cell| cell.column <= bar);
                row[from..]
                    .iter()
                    .take_while(|cell| cell.text() == rule.edge)
                    .last()
                    .map(|cell| cell.column + 1)
            })
            .unwrap_or(self.cols);
        // The cells of row `y` within the box, from `column`. Text beyond the border counts as
        // the sidebar's only where a blank column parts it from the box.
        let within = |y: usize, column: usize| {
            let cells = self.from(y, column);
            let blank = |at: usize| {
                cells
                    .iter()
                    .find(|cell| cell.column == at)
                    .is_none_or(|cell| cell.text() == " ")
            };
            match right > 0 && blank(right - 1) && blank(right) {
                true => &cells[..cells.partition_point(|cell| cell.column < right)],
                false => cells,
            }
        };
        // A row of the box: the bar, then its interior gap.
        let inside =
            |y: usize| barred(y) && (bar + 1..text_from).all(|column| self.char(y, column) == " ");
        // A row of the box with nothing after its bar.
        let gap = |y: usize| barred(y) && all_space(within(y, bar + 1));
        if !inside(cursor_row) || column < text_from {
            return missing();
        }
        // Under the text, a blank box row, then the box's last row over the border. Where the screen
        // ends within the box, the blank row is the last thing looked for. The bar on every row
        // bounds the box, so a blank row may stand where the border is missing.
        let under = cursor_row + 1;
        let pad = match border {
            Some(border) => border.checked_sub(2).filter(|&pad| {
                (self.char(border, bar) == rule.corner && self.char(border, bar + 1) == rule.edge
                    || self.blank(border))
                    && pad > cursor_row
                    && gap(pad)
                    && inside(border - 1)
                    && !all_space(within(border - 1, text_from))
            }),
            None => (under == self.height() || gap(under)).then_some(under),
        };
        let Some(pad) = pad else {
            return missing();
        };
        // Up from the cursor over the box's text rows to the blank row that opens it.
        let top = (0..cursor_row)
            .rev()
            .find(|&y| gap(y) || !inside(y))
            .filter(|&y| gap(y));
        let Some(top) = top else {
            return missing();
        };
        if let Some(border) = border
            && let Some(footer) = &rule.interaction_footer
            && footer.is_match(joined(within(border - 1, text_from)).trim_end())
        {
            return interaction(
                format!("the input box shows an interactive mode at row {border}"),
                border - 1..border + 1,
            );
        }
        let place = format!("the input box at {}", row_span(top + 2, pad));
        if top > 0 && inside(top - 1) {
            return match gap(top - 1) {
                true => unknown(format!(
                    "{place} has a border from another element directly above it"
                )),
                false => reading(
                    InputState::Draft,
                    format!("{place} contains text above an empty line"),
                ),
            };
        }
        let lines: Vec<&Cells> = (top + 1..pad).map(|y| within(y, text_from)).collect();
        let placeholder = lines.len() == 1 && rule.placeholder.is_match(&joined(lines[0]));
        let drafted = || drafted(&place, (text_from, top + 1), (None, None), &lines);
        if border.is_none() {
            return match placeholder {
                true => missing(),
                false => self.as_pasted(missing(), top + 1, &lines, drafted),
            };
        }
        let empty = |tail: &str| match lines.len() == 1 && self.cursor_at(text_from, top + 1) {
            true => usable(format!("{place} is empty{tail}")),
            false => unknown(format!(
                "{place} is empty, but the cursor is not at the start of the input"
            )),
        };
        if placeholder {
            empty(" except for its placeholder")
        } else if holds_writing(&lines) {
            drafted()
        } else {
            empty("")
        }
    }

    /// Finds the prompt row and its input start for a cursor on that row or a wrapped row.
    fn prompt_row_at(
        &self,
        (column, row): (usize, usize),
        prompt: &str,
        alternate: Option<&str>,
    ) -> Option<(usize, usize)> {
        for y in (0..=row).rev() {
            let line = self.lines[y].trim_start_matches(' ');
            let indent = self.lines[y].len() - line.len();
            if let Some(marker) = std::iter::once(prompt)
                .chain(alternate)
                .find(|marker| line.starts_with(marker) || line == marker.trim_end())
            {
                let start = indent + unicode_width::UnicodeWidthStr::width(marker);
                return (column >= start
                    && (y + 1..=row).all(|next| self.wrapped_under_prompt(next, start)))
                .then_some((y, start));
            }
            if indent == 0 && !line.is_empty() {
                break;
            }
        }
        None
    }

    fn wrapped_under_prompt(&self, row: usize, start: usize) -> bool {
        self.row(row).iter().take(start).all(|cell| !draws(cell))
    }

    fn drawn_prompt_cursor(
        &self,
        prompt: &str,
        alternate: Option<&str>,
    ) -> Result<Option<(usize, usize)>, ()> {
        let mut candidates = self
            .cells
            .iter()
            .enumerate()
            .flat_map(|(row, cells)| {
                cells
                    .iter()
                    .filter(|cell| cell.inverse)
                    .map(move |cell| (cell.column, row))
            })
            .filter(|&cursor| self.prompt_row_at(cursor, prompt, alternate).is_some());
        let cursor = candidates.next();
        match candidates.next() {
            None => Ok(cursor),
            Some(_) => Err(()),
        }
    }

    /// Reads an input box with a prompt row and any wrapped rows under it.
    /// `rule` is a prompt-row rule with `placeholder`.
    fn in_prompt_rows(
        &self,
        rule: &InputRule,
        placeholder: &Regex,
        untouched_input: bool,
    ) -> Reading {
        let InputRule::PromptRow {
            prompt,
            alternate_prompt,
            unready_hint,
            submission_hint,
            plain_hints,
            ..
        } = rule
        else {
            unreachable!("a prompt-row rule");
        };
        let (prompt, alternate) = (prompt.as_str(), alternate_prompt.as_deref());
        let unready_hint = unready_hint.as_deref();
        // The submission hint, where the CLI can draw its hints plain.
        let plain_hints = plain_hints.then_some(submission_hint.as_deref()).flatten();
        let Some((y, start)) = self.prompt_row_at(self.cursor, prompt, alternate) else {
            return self.elsewhere("no native prompt around the cursor");
        };
        let row = self.cursor.1;
        let end = self.prompt_rows_end(row, start);
        let first = self.from(y, start);
        // A plain hint follows the blank drawn caret, which a draft's first letter would fill.
        let plain_caret =
            plain_hints.is_some() && first.first().is_some_and(|caret| caret.text() == " ");
        if y + 1 == end
            && self.cursor_at(start, y)
            && unready_hint.is_some_and(|pattern| pattern.is_match(joined(first).trim()))
            && (plain_caret || hint_like(first))
        {
            return unknown_for(
                UnknownCause::Starting,
                format!(
                    "the prompt at row {} shows a hint while its input is unavailable",
                    y + 1
                ),
            );
        }
        let mut probe_unstyled_hint = false;
        let hint_at_cursor = |pattern: &Regex| {
            y + 1 == end && self.cursor_at(start, y) && pattern.is_match(joined(first).trim())
        };
        if hint_at_cursor(placeholder) {
            if first
                .iter()
                .filter(|cell| draws(cell))
                .all(|cell| cell.dim || cell.inverse)
            {
                return usable(format!("the prompt at row {} shows its hint", y + 1))
                    .with_line(line_of(self.row(y), y, start, false, self.cursor));
            }
            probe_unstyled_hint = untouched_input;
        }
        // A plain hint then reads as a colored hint does, and a probe tells it from a draft.
        if let Some(submission) = plain_hints
            && plain_caret
            && (hint_at_cursor(placeholder) || hint_at_cursor(submission))
        {
            probe_unstyled_hint = true;
        }
        let reading = self.after_prompt(y, end, "the prompt", None, probe_unstyled_hint, start);
        Reading {
            redraw_rows: reading.unsure.then_some(y..y + 1),
            ..reading
        }
    }

    fn prompt_rows_end(&self, row: usize, start: usize) -> usize {
        // A row of decoration shows nothing a person wrote, so it ends the input as a blank row does
        // (MSG-53).
        (row + 1..self.height())
            .find(|&next| {
                !self.wrapped_under_prompt(next, start)
                    || !self.from(next, start).iter().any(written)
                    || decoration(self.row(next))
            })
            .unwrap_or_else(|| self.height())
    }

    /// `prompt_row`: the last prompt and its continuation rows, when the cursor locates them.
    fn on_prompt_row(&self, prompt: &str) -> Reading {
        let Some(y) = self.lines.iter().rposition(|line| line.starts_with(prompt)) else {
            return unknown("no row starts with the prompt");
        };
        let place = format!("the prompt at row {}", y + 1);
        let tail = &self.lines[y][prompt.len()..];
        let (cursor_column, cursor_row) = self.cursor;
        let start = unicode_width::UnicodeWidthStr::width(prompt) + 1;
        if tail.starts_with([' ', '\u{a0}'])
            && cursor_row >= y
            && cursor_column >= start
            && (y + 1..=cursor_row).all(|row| self.wrapped_under_prompt(row, start))
        {
            let end = self.prompt_rows_end(cursor_row, start);
            if end > y + 1 {
                return self.after_prompt(y, end, "the prompt row", None, false, start);
            }
        }
        let typed = tail.trim();
        if typed.is_empty() {
            return usable(format!("{place} is empty"));
        }
        let start = self.lines[y].len() - tail.trim_start().len();
        let mut bytes = 0;
        let column = self.row(y).iter().find(|cell| {
            let at = bytes;
            bytes += cell.text().len();
            at == start
        });
        let draft_start = column.map(|cell| (cell.column, y));
        let reading = Reading {
            draft: Some(typed.to_owned()),
            draft_start,
            ..reading(InputState::Draft, format!("{place} contains text"))
        };
        if let Some((start, _)) = draft_start {
            reading.with_line(line_of(self.row(y), y, start, false, self.cursor))
        } else {
            reading
        }
    }
}

/// Whether `shown` names the mode placeholder `text`: all of it, or cut short with an ellipsis,
/// but never before the mode's name.
fn names_mode(shown: &str, text: &str) -> bool {
    if shown == text {
        return true;
    }
    let Some(kept) = shown.strip_suffix("...") else {
        return false;
    };
    let shown_chars = shown.chars().count();
    let name_end = text.find(':').unwrap_or(0);
    text.starts_with(kept) && shown_chars > name_end + 4 && shown_chars < text.chars().count()
}
