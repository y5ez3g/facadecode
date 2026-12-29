//! Tracks the input box across frames and reads its contents (MSG-29, MSG-33, MSG-35). The typist
//! decides what to write and when.
//!
//! The state reader in [`reading`](crate::interface::reading) can locate an input box before anyone
//! types. To deliver a message, the typist must know where the message symbol appeared and whether
//! the box contains a draft. [`Shape::learn`] records the text to the left of the symbol and the
//! rows above and below it. [`Shape::find`] matches that text against later frames to locate the
//! same box.
//!
//! For the agent card, [`Shape::typed`] can also learn the shape of an empty box by comparing
//! frames before and after the person's first keystroke.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use facade_screen::VisibleCell;
use serde::{Deserialize, Serialize};

use crate::interface::reading::{BOTTOM_ROWS, Frame};

/// The reader ignores whitespace. Two rows match if twice the length of their longest common
/// subsequence is at least this percentage of their combined lengths (MSG-33). All CLIs use the
/// same threshold.
const MATCH_PERCENT: usize = 50;

/// A run of this many visible characters from the message prevents the reader from treating the box
/// as clear unless its text exactly matches the text saved before the first symbol (MSG-35).
///
/// All CLIs use this threshold. In the drivers crate, `tests/input_box.rs` checks that after
/// delivery the recorded input box contains no run of this length or longer from the message.
pub const MESSAGE_RUN_LENGTH: usize = 8;

/// What the symbol showed of the box when it first appeared in it (MSG-33).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shape {
    /// The row's text before the symbol.
    pub left: String,
    /// The text of the row right above the symbol's row.
    pub above: String,
    /// The text of the row right below the symbol's row.
    pub below: String,
}

impl Shape {
    /// MSG-33. What the box shows around the symbol at this row and cell.
    pub fn learn(view: &Frame, row: usize, cell: usize) -> Shape {
        Shape {
            left: cells_text(&view.rows[row][..cell]),
            above: row
                .checked_sub(1)
                .map_or_else(String::new, |r| view.line(r).to_owned()),
            below: view.line(row + 1).to_owned(),
        }
    }

    /// MSG-61. The box a person's first key on an empty input showed in, by the frame before the
    /// key and a later one with as many rows: the row the later frame shows the terminal's cursor
    /// on, where that row changed, and where the cursor is hidden the only row they show
    /// differently, below the screen's top row. Its cells at the start that both frames draw alike
    /// are the left text, up to where the earlier frame's cursor stood if it showed on that row.
    /// The left text holds a character other than a space and no letter or digit, as a prompt and
    /// the box's edges do, not a draft; in the earlier frame only the box's edges, faint or colored
    /// cells follow it, an empty box or its hint, and in the later one text does. None where the
    /// cursor shows on a row that did not change, as when other output draws first, or where it is
    /// hidden and several rows changed, as a status can: a later frame can tell.
    pub fn typed(before: &Frame, now: &Frame) -> Option<Shape> {
        if before.rows.len() != now.rows.len() {
            return None;
        }
        let changed = |row: usize| before.line(row) != now.line(row);
        let row = if now.cursor_visible {
            let row = now.cursor.1;
            if row >= now.rows.len() || !changed(row) {
                return None;
            }
            row
        } else {
            let mut rows = (0..now.rows.len()).filter(|&row| changed(row));
            match (rows.next(), rows.next()) {
                (Some(row), None) => row,
                _ => return None,
            }
        };
        if row == 0 {
            return None;
        }
        let (was, is) = (&before.rows[row], &now.rows[row]);
        let mut same = was.iter().zip(is).take_while(|(a, b)| a == b).count();
        if before.cursor_visible && before.cursor.1 == row {
            let at = was
                .iter()
                .position(|cell| cell.column >= before.cursor.0)
                .unwrap_or(was.len());
            if at > same {
                return None;
            }
            same = at;
        }
        let shape = Shape::learn(now, row, same);
        if shape.left.trim().is_empty() || has_word(&shape.left) {
            return None;
        }
        let empty = was[same..]
            .iter()
            .all(|cell| shape.edge_cell(cell) || cell.dim || cell.colored);
        let typed = is[same..].iter().any(|cell| !shape.edge_cell(cell));
        (empty && typed).then_some(shape)
    }

    /// MSG-33. Search from the bottom for a row with the stored prefix and a matching upper edge.
    /// Use the nearest matching lower edge if it lies within the bottom window defined by
    /// `BOTTOM_ROWS`. This keeps a multiline draft inside the box and the footer outside it.
    /// If both candidate edges start with the same nonblank prefix as the text rows, use
    /// [`Self::whole`] to find the full extent of the box.
    pub fn find(&self, view: &Frame) -> Option<Site> {
        let last = last_text(view)?;
        (1..=last)
            .rev()
            .filter(|&first| self.starts(view, first) && alike(view.line(first - 1), &self.above))
            .find_map(|first| {
                (first + 1..=last + 1)
                    .find(|&row| alike(view.line(row), &self.below))
                    .filter(|&below| below + BOTTOM_ROWS > last)
                    .map(|below| Site { first, below })
            })
            .and_then(|site| self.whole(view, site))
    }

    /// MSG-33. When every row starts with the stored prefix, a blank line in the draft can look
    /// like either edge of the box. Check the consecutive rows with that prefix. Return `None` if
    /// the first row does not match the stored upper edge, as can happen when the top of the box
    /// scrolls off the screen. Use the last row that matches the stored lower edge as the bottom of
    /// the box.
    fn whole(&self, view: &Frame, site: Site) -> Option<Site> {
        let marked = |row: &usize| !self.left.trim().is_empty() && self.starts(view, *row);
        if !marked(&(site.first - 1)) || !marked(&site.below) {
            return Some(site);
        }
        let above = (0..site.first).rev().take_while(marked).last()?;
        let below = (site.below..view.rows.len())
            .take_while(marked)
            .filter(|&row| alike(view.line(row), &self.below))
            .last()?;
        alike(view.line(above), &self.above).then_some(Site {
            first: above + 1,
            below,
        })
    }

    /// MSG-29. The box's text without its edges, its rows separated by line feeds.
    pub fn text(&self, view: &Frame, site: &Site) -> String {
        let rows: Vec<String> = site
            .rows()
            .map(|row| self.inner(view, row, row == site.first))
            .collect();
        rows.join("\n").trim_end().to_owned()
    }

    /// MSG-29. Text when the terminal's cursor shows in the box past the end of the left text.
    /// Otherwise empty or what may be a hint, by whether the box shows any text: with the cursor
    /// right after the left text, hidden, or elsewhere. Hidden, it cannot tell spaces typed.
    pub fn content(&self, view: &Frame, site: &Site) -> Content {
        let (column, row) = view.cursor;
        if view.cursor_visible && site.rows().contains(&row) {
            let cells = &view.rows[site.first];
            let start = self.left_cells(cells).and_then(|left| cells.get(left));
            if row > site.first || start.is_some_and(|start| column > start.column) {
                return Content::Text;
            }
        }
        if visible(&self.text(view, site)).next().is_none() {
            Content::Empty
        } else {
            Content::MaybeHint
        }
    }

    /// MSG-33. Where a symbol at this row and cell landed, by the box this shape finds: in an empty
    /// box when it stands right after the left text, where the cursor of an empty box stands, and
    /// nothing after it in the box has a letter or digit. Marks or spaces before it are a draft.
    pub fn landing(&self, view: &Frame, (row, cell): (usize, usize)) -> Landing {
        let Some(site) = (self.find(view)).filter(|site| site.rows().contains(&row)) else {
            return Landing::Outside;
        };
        let right_after_left =
            row == site.first && cells_text(&view.rows[row][..cell]) == self.left;
        if !right_after_left {
            return Landing::Text;
        }
        // The symbol itself is the message's first character, which can be a letter.
        let after = cells_text(&view.rows[row][cell + 1..]);
        let mut below = site.rows().skip(1).map(|row| self.inner(view, row, false));
        if has_word(&after) || below.any(|text| has_word(&text)) {
            Landing::Text
        } else {
            Landing::Empty
        }
    }

    /// MSG-35. Returns the box text before the first symbol, including any hint. An empty box
    /// yields an empty string. A missing box yields `None`.
    pub fn hint(&self, before: &Frame) -> Option<String> {
        Some(self.text(before, &self.find(before)?))
    }

    /// MSG-35. The box must be visible and show no draft. An exact match for the original box text
    /// counts as clear. Otherwise, the first symbol or a run of `MESSAGE_RUN_LENGTH` visible
    /// characters from the message rules out a clear box.
    pub fn cleared(&self, view: &Frame, message: &str, hint: Option<&str>) -> bool {
        let Some(site) = self.find(view) else {
            return false;
        };
        self.content(view, &site) != Content::Text
            && (hint == Some(self.text(view, &site).as_str()) || !self.shows(view, &site, message))
    }

    /// MSG-39. Whether the box shows the whole message and no other visible character.
    pub fn holds_only(&self, view: &Frame, message: &str) -> bool {
        self.find(view)
            .is_some_and(|site| visible(&self.text(view, &site)).eq(visible(message)))
    }

    /// MSG-58, MSG-60. What the box shows of a person's line: missing where no box shows, and
    /// empty where the box shows its start and reads empty, or nothing is left of it once faint
    /// cells are left out, as a CLI draws its hints faint, and colored ones too where the
    /// terminal's cursor does not show past the left text, as some draw them in a color.
    pub fn card_read(&self, view: &Frame) -> CardRead {
        let Some((site, cut)) = self.card_site(view) else {
            return CardRead::Missing;
        };
        // A box whose start is off the screen shows the cursor in it.
        let content = if cut {
            Content::Text
        } else {
            self.content(view, &site)
        };
        if content == Content::Empty {
            return CardRead::Empty;
        }
        let text = self.card_text(view, &site, cut, content == Content::MaybeHint);
        let empty = visible(&text).next().is_none();
        if empty && (!cut || self.starts_elsewhere(view, site.first)) {
            CardRead::Empty
        } else {
            CardRead::Line { text, cut }
        }
    }

    /// MSG-60. What the box shows of a person's line, and whether its start is off the screen:
    /// None where `card_read` finds no line.
    pub fn card_line(&self, view: &Frame) -> Option<(String, bool)> {
        match self.card_read(view) {
            CardRead::Line { text, cut } => Some((text, cut)),
            CardRead::Missing | CardRead::Empty => None,
        }
    }

    fn starts(&self, view: &Frame, row: usize) -> bool {
        view.rows
            .get(row)
            .is_some_and(|cells| cells_text(cells).starts_with(&self.left))
    }

    /// A row of the box without its edges: the left text on the first row, the edge characters
    /// starting the others, and those ending each.
    fn inner(&self, view: &Frame, row: usize, first: bool) -> String {
        let text = cells_text(&view.rows[row]);
        let text = if first {
            text.strip_prefix(&self.left).unwrap_or(&text)
        } else {
            text.trim_start_matches(|c| self.edge(c))
        };
        text.trim_end_matches(|c| self.edge(c)).to_owned()
    }

    /// Characters of the box's own edges: spaces, and those of the left text that are neither
    /// letters nor digits, as a right border repeats the left one.
    fn edge(&self, c: char) -> bool {
        c.is_whitespace() || !c.is_alphanumeric() && self.left.contains(c)
    }

    /// Whether the cell is empty or contains only edge characters.
    fn edge_cell(&self, cell: &VisibleCell) -> bool {
        cell.text().chars().all(|c| self.edge(c))
    }

    /// Returns the number of cells that make up the stored prefix, or `None` if the row does not
    /// start with it.
    fn left_cells(&self, cells: &[VisibleCell]) -> Option<usize> {
        let mut text = String::new();
        for (index, cell) in cells.iter().enumerate() {
            if text == self.left {
                return Some(index);
            }
            text.push_str(cell.text());
        }
        (text == self.left).then_some(cells.len())
    }

    /// MSG-35, MSG-36. Whether the box shows the message's symbol or `MESSAGE_RUN_LENGTH`
    /// characters of its text in a row, whitespace left out.
    fn shows(&self, view: &Frame, site: &Site, message: &str) -> bool {
        let shown: Vec<char> = visible(&self.text(view, site)).collect();
        if visible(message)
            .next()
            .is_some_and(|symbol| shown.contains(&symbol))
        {
            return true;
        }
        // The box holds a screen at most, and the message can be long.
        let runs: HashSet<&[char]> = shown.windows(MESSAGE_RUN_LENGTH).collect();
        if runs.is_empty() {
            return false;
        }
        // A box without the symbol mostly shows the message's end.
        let sent: Vec<char> = visible(message).collect();
        let mut sent = sent.windows(MESSAGE_RUN_LENGTH).rev();
        sent.any(|run| runs.contains(run))
    }

    /// MSG-60. Locate the person's line and tell whether its start is off the screen.
    fn card_site(&self, view: &Frame) -> Option<(Site, bool)> {
        let cursor = view.cursor.1;
        let below = cursor + 1;
        if let Some(mut site) = self.find(view) {
            // A prompt learned on the last row can reappear below the input in a status
            // line. Prefer the input containing the cursor, keeping all its rows.
            if self.below.is_empty()
                && view.cursor_visible
                && below < site.first
                && let Some(first) = (1..=cursor)
                    .rfind(|&row| self.starts(view, row) && view.line(row - 1) == self.above)
            {
                site = Site {
                    first,
                    below: site.first - 1,
                };
            }
            return Some((site, false));
        }
        if !view.cursor_visible
            || self.below.trim().is_empty()
            || below >= view.rows.len()
            || !alike(view.line(below), &self.below)
        {
            return None;
        }
        let first = (1..=cursor)
            .rev()
            .find(|&row| alike(view.line(row - 1), &self.above))
            .unwrap_or(0);
        Some((Site { first, below }, !self.starts(view, first)))
    }

    /// Whether a row starts with what the left text shows, in whatever column: a CLI can move its
    /// box, as from the middle of the screen to its edge, and the box then still shows its start.
    fn starts_elsewhere(&self, view: &Frame, row: usize) -> bool {
        let mut shown = visible(view.line(row));
        visible(&self.left).all(|c| shown.next() == Some(c))
    }

    /// MSG-60. The box's rows without its edges or faint cells, and with `plain` without colored
    /// ones either. A row that the terminal wrapped goes on into the next from that row's first
    /// column, keeping the spaces it ends with, and so does a row whose text, faint cells left
    /// out, reaches the box's right edge or the screen's, with nothing between; other rows are
    /// joined by a space. Rows under the first leave out the spaces and edge characters before the
    /// column where the first row's text starts, so that a space starting a row that goes on from
    /// the one above is kept, and keep any other character there; in a box whose start is off the
    /// screen, edge characters and spaces starting each row are left out.
    fn card_text(&self, view: &Frame, site: &Site, cut: bool, plain: bool) -> String {
        let mut text = String::new();
        let mut wraps = false;
        let start = (!cut)
            .then(|| {
                let cells = &view.rows[site.first];
                cells[self.left_cells(cells).unwrap_or(0)..]
                    .iter()
                    .find(|cell| !cell.text().trim().is_empty())
                    .map(|cell| cell.column)
            })
            .flatten();
        let continues = |row: usize| view.continues.get(row).copied().unwrap_or(false);
        for row in site.rows() {
            let cells = &view.rows[row];
            let first = row == site.first && !cut;
            let wrapped = row > site.first && continues(row);
            let skip = match start {
                _ if first => self.left_cells(cells).unwrap_or(0),
                _ if wrapped => 0,
                Some(column) => cells
                    .iter()
                    .position(|cell| cell.column >= column || !self.edge_cell(cell))
                    .unwrap_or(cells.len()),
                None => 0,
            };
            let shown: String = cells[skip..]
                .iter()
                .map(|cell| {
                    if cell.dim || plain && cell.colored {
                        " "
                    } else {
                        cell.text()
                    }
                })
                .collect();
            let inner = if first || start.is_some() || wrapped {
                shown.as_str()
            } else {
                shown.trim_start_matches(|c| self.edge(c))
            };
            let inner = if row + 1 < site.below && continues(row + 1) {
                inner
            } else {
                inner.trim_end_matches(|c| self.edge(c))
            };
            if row > site.first && !text.is_empty() && !inner.is_empty() && !wrapped && !wraps {
                text.push(' ');
            }
            text.push_str(inner);
            wraps = self.fills(view, cells);
        }
        text.trim().to_owned()
    }

    /// Whether a row's text, faint cells left out, reaches the box's right edge, or the screen's
    /// where the box has none: up to the edge's first character, or the screen's last column.
    fn fills(&self, view: &Frame, cells: &[VisibleCell]) -> bool {
        let Some(last) = cells
            .iter()
            .rposition(|cell| !cell.dim && !self.edge_cell(cell))
        else {
            return false;
        };
        let end = last + 1;
        let border = cells[end..]
            .iter()
            .find(|cell| !cell.text().trim().is_empty() && self.edge_cell(cell))
            .map_or(view.cols, |cell| cell.column);
        let reach = cells.get(end).map_or(view.cols, |next| next.column);
        reach >= border
    }
}

/// Where a box stands in a screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    /// The box's first row, which starts with the left text.
    pub first: usize,
    /// The row below the box.
    pub below: usize,
}

impl Site {
    /// The rows of the box.
    pub fn rows(&self) -> Range<usize> {
        self.first..self.below
    }
}

/// What a box holds, as the screen tells it (MSG-29).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content {
    /// No text, and the terminal's cursor, if it shows in the box, right after the left text.
    Empty,
    /// Text the terminal's cursor stands before, or text in a box that the cursor does not show
    /// in: a CLI's hint goes when a character is typed, and a person's text stays.
    MaybeHint,
    /// The terminal's cursor past the end of the left text, even after spaces only.
    Text,
}

/// Where a symbol written into the input showed (MSG-33).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landing {
    /// Alone in an empty box.
    Empty,
    /// Beside text in a box.
    Text,
    /// Elsewhere.
    Outside,
}

/// MSG-58, MSG-60. What a box shows of a person's line in a frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardRead {
    /// No box shows.
    Missing,
    /// The box reads empty, or nothing is left of it once faint and hint cells are left out.
    Empty,
    /// The line, `cut` where its start is off the screen: such a line can show no text, as where
    /// its last rows are empty.
    Line {
        /// The visible part of the person's line.
        text: String,
        /// Whether the start of the line has scrolled off the screen.
        cut: bool,
    },
}

/// The characters that make out a text: those that are not whitespace or presentation selectors.
pub fn visible(text: &str) -> impl DoubleEndedIterator<Item = char> + '_ {
    text.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '\u{fe0e}' | '\u{fe0f}'))
}

/// MSG-33. Returns the row and cell index of the new symbol in `now`, or `None` if no symbol
/// qualifies.
///
/// Skip rows whose text appeared anywhere in `before` because output can scroll. Prefer a symbol
/// immediately before the visible cursor unless the visible cursor already followed a symbol at the
/// same row and column in `before`. Otherwise, search from bottom to top and from right to left for
/// the first symbol that `Symbol::may_be` cannot match to any earlier symbol.
pub fn new_symbol(before: &Frame, now: &Frame, symbol: &str) -> Option<(usize, usize)> {
    let known: HashSet<&str> = (0..before.rows.len()).map(|row| before.line(row)).collect();
    let old = Symbol::all(before, symbol);
    let shown: Vec<Symbol> = Symbol::all(now, symbol)
        .into_iter()
        .filter(|symbol| !known.contains(now.line(symbol.row)))
        .collect();
    let typed = |symbol: &&Symbol| {
        symbol.followed
            && !old
                .iter()
                .any(|was| was.followed && was.place() == symbol.place())
    };
    let new = |symbol: &&Symbol| !old.iter().any(|was| symbol.may_be(was));
    let found = shown
        .iter()
        .find(typed)
        .or_else(|| shown.iter().rev().find(new))?;
    Some((found.row, found.cell))
}

/// One occurrence of a message symbol in a frame.
struct Symbol {
    row: usize,
    /// Its index in the row's cells.
    cell: usize,
    column: usize,
    /// The text to the right of the symbol on this row.
    after: String,
    /// Whether the visible cursor is immediately after the symbol.
    followed: bool,
}

impl Symbol {
    /// Returns all occurrences of `symbol` in `view`, ordered by row and then by cell.
    fn all(view: &Frame, symbol: &str) -> Vec<Symbol> {
        let rows = view.rows.iter().enumerate();
        rows.flat_map(|(row, cells)| {
            let shows = move |cell: &usize| cells[*cell].text() == symbol;
            (0..cells.len()).filter(shows).map(move |cell| Symbol {
                row,
                cell,
                column: cells[cell].column,
                after: cells_text(&cells[cell + 1..]),
                followed: view.cursor_visible
                    && cells
                        .get(cell + 1)
                        .is_some_and(|next| (next.column, row) == view.cursor),
            })
        })
        .collect()
    }

    fn place(&self) -> (usize, usize) {
        (self.row, self.column)
    }

    /// MSG-33. Checks whether this could be the same symbol as `was` in the earlier frame. At the
    /// same row and column, assume a match unless a letter or digit appeared to the right before
    /// and none does now. This can happen when the symbol replaces a hint or the box moves to the
    /// row of an old message. At different positions, the text to the right must contain a letter
    /// or digit in both frames and pass the similarity check in `alike`.
    fn may_be(&self, was: &Symbol) -> bool {
        let (before, now) = (has_word(&was.after), has_word(&self.after));
        let stays = self.place() == was.place() && (now || !before);
        stays || before && now && alike(&was.after, &self.after)
    }
}

/// MSG-33. Whether a symbol written after `before` was taken back in `now`: no symbol shows that
/// `before` did not, and the row it showed on shows again what that row, or the cursor's row,
/// showed in `before`.
pub fn restored(before: &Frame, now: &Frame, row: usize, symbol: &str) -> bool {
    new_symbol(before, now, symbol).is_none()
        && [row, before.cursor.1]
            .into_iter()
            .any(|was| before.line(was) == now.line(row))
}

/// MSG-33. Where a symbol landed with no box to compare. It stands where an empty box shows it
/// when nothing on its row has a letter or digit, a blank or the row's start comes right before
/// it, and the rows right above and below it are each at least half like the rows that were right
/// above and below the cursor's row before it was written: a box that output above it pushed down
/// keeps the rows beside it. A box's left part ends in a blank or at the row's start, while a
/// draft can be marks alone, such as a `/` that opened a list of commands.
///
/// This comparison ignores braille characters. A CLI can draw moving dots around an empty box and
/// clear them on the first keystroke.
///
/// When the symbol replaces a wrapped hint, the box can shrink. A status line that looks like part
/// of the hint can stay in place. The row below the symbol may therefore match any row counted by
/// [`hint_rows`] or the first row after them. If the text from the cursor to the end of its row
/// contained a letter or digit and now appears alone on the row below the symbol, treat it as a
/// draft. The symbol may have pushed the first word onto the next row. Text on another row of a box
/// that draws its left border on every row also counts as a draft ([`text_on_other_rows`]).
///
/// The first box may appear high on the screen at startup. `stored` is `true` if the caller has
/// stored a box but cannot find it in the current frame. In that case, the last row with text must
/// be at most `BOTTOM_ROWS` rows below the symbol.
pub fn plain_landing(
    before: &Frame,
    now: &Frame,
    (row, cell): (usize, usize),
    stored: bool,
) -> Landing {
    let cells = &now.rows[row];
    if has_word(&cells_text(&cells[..cell])) || has_word(&cells_text(&cells[cell + 1..])) {
        return Landing::Text;
    }
    if cell
        .checked_sub(1)
        .is_some_and(|left| !cells[left].text().trim().is_empty())
    {
        return Landing::Text;
    }
    let next = cells.get(cell + 1).map_or(now.cols, |next| next.column);
    if text_on_other_rows(now, (row, next)) {
        return Landing::Text;
    }
    let hint = after_cursor(before);
    let under = now.rows.get(row + 1).map_or(&[][..], Vec::as_slice);
    let texts = |cells| shown(cells).map(VisibleCell::text);
    if has_word(&cells_text(hint)) && texts(hint).eq(texts(under)) {
        return Landing::Text;
    }
    let typed = before.cursor.1;
    let same = |was: usize, is: usize| {
        let is_dot = |c: char| matches!(c, '\u{2800}'..='\u{28ff}');
        let [was, is] = [before.line(was), now.line(is)].map(|row| row.replace(is_dot, ""));
        alike(&was, &is)
    };
    let above = typed > 0 && row > 0 && same(typed - 1, row - 1);
    let below = (typed + 1..=typed + 1 + hint_rows(before)).any(|was| same(was, row + 1));
    let deep = stored && last_text(now).is_some_and(|last| last >= row + 1 + BOTTOM_ROWS);
    if above && below && !deep {
        Landing::Empty
    } else {
        Landing::Outside
    }
}

/// MSG-33. Counts the rows below the cursor's row that may be part of a wrapped hint. Returns zero
/// unless the cursor's row contains a letter or digit at or to the right of the cursor. Otherwise,
/// it counts consecutive rows with text starting just below the cursor's row, regardless of color.
pub fn hint_rows(view: &Frame) -> usize {
    if !has_word(&cells_text(after_cursor(view))) {
        return 0;
    }
    let below = &view.rows[view.cursor.1 + 1..];
    let has_text = |cells: &&Vec<VisibleCell>| shown(cells).next().is_some();
    below.iter().take_while(has_text).count()
}

/// The cells of the cursor's row, starting at the cursor.
fn after_cursor(view: &Frame) -> &[VisibleCell] {
    let (column, row) = view.cursor;
    let cells = view.rows.get(row).map_or(&[][..], Vec::as_slice);
    &cells[cells.partition_point(|cell| cell.column < column)..]
}

/// MSG-29, MSG-33. Checks for draft text on other rows of the box containing `(row, column)`, where
/// the next character would appear. The rows immediately above and below an empty line in a draft
/// can look just like the edges of an empty box.
///
/// The left border identifies consecutive rows whose first visible character is the same
/// box-drawing or block character in the same column. The background color just inside the border
/// on `row` sets the width to check, so text in a sidebar does not count. The last row without text
/// below `row` marks the lower edge. The CLI may display its status below that edge.
///
/// Text above `row` always counts inside the box. Text between `row` and the lower edge counts only
/// if there is no text at or beyond `column` on `row`. A hint there can wrap onto a second row.
pub fn text_on_other_rows(view: &Frame, (row, column): (usize, usize)) -> bool {
    let cells = |row: usize| view.rows.get(row).into_iter().flatten();
    let first = |row: usize| cells(row).find(|cell| visible(cell.text()).next().is_some());
    let Some(border) = first(row).filter(|cell| {
        cell.column < column && visible(cell.text()).next().is_some_and(is_box_drawing)
    }) else {
        return false;
    };
    let mut inside = cells(row)
        .skip_while(|cell| cell.column <= border.column)
        .peekable();
    let background = inside.peek().and_then(|cell| cell.background);
    let end = inside
        .take_while(|cell| cell.background == background)
        .last()
        .map_or(border.column, |cell| cell.column);
    let bordered = |row: &usize| {
        first(*row).is_some_and(|cell| (cell.column, cell.text()) == (border.column, border.text()))
    };
    let text_from = |row: usize, start: usize| {
        cells(row)
            .filter(|cell| (start..=end).contains(&cell.column))
            .any(shows_text)
    };
    let text = |row: usize| text_from(row, border.column);
    if (0..row).rev().take_while(bordered).any(text) {
        return true;
    }
    let below: Vec<usize> = (row + 1..view.rows.len()).take_while(bordered).collect();
    let edge = below.iter().rposition(|&row| !text(row)).unwrap_or(0);
    !text_from(row, column) && below[..edge].iter().any(|&row| text(row))
}

/// Box-drawing and block characters, which a CLI draws a border with.
fn is_box_drawing(c: char) -> bool {
    ('\u{2500}'..='\u{259f}').contains(&c)
}

/// Whether the cell contains a visible character other than a border.
fn shows_text(cell: &VisibleCell) -> bool {
    visible(cell.text()).any(|c| !is_box_drawing(c))
}

fn shown(cells: &[VisibleCell]) -> impl Iterator<Item = &VisibleCell> {
    cells.iter().filter(|cell| shows_text(cell))
}

/// Compares characters in order, ignoring layout space. Keeps only the previous row of the LCS.
fn alike(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let [a, b] = [a, b].map(|s| s.chars().filter(|c| !c.is_whitespace()).collect::<Vec<_>>());
    let enough = |common: usize| 200 * common >= MATCH_PERCENT * (a.len() + b.len());
    // Rejects an impossible match by character counts before computing the LCS.
    let mut unused = HashMap::new();
    for c in &a {
        *unused.entry(c).or_insert(0usize) += 1;
    }
    let mut take = |c| unused.get_mut(c).filter(|n| **n > 0).map(|n| *n -= 1);
    if !enough(b.iter().filter_map(&mut take).count()) {
        return false;
    }
    let mut common = vec![0; b.len() + 1];
    for x in &a {
        let mut corner = 0;
        for (j, y) in b.iter().enumerate() {
            let up = common[j + 1];
            common[j + 1] = if x == y {
                corner + 1
            } else {
                up.max(common[j])
            };
            corner = up;
        }
    }
    enough(common[b.len()])
}

/// The last row with text.
fn last_text(view: &Frame) -> Option<usize> {
    (0..view.rows.len())
        .rev()
        .find(|&row| !view.line(row).is_empty())
}

fn cells_text(cells: &[VisibleCell]) -> String {
    cells.iter().map(VisibleCell::text).collect()
}

fn has_word(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

#[cfg(test)]
mod tests {

    use facade_screen::Screen;

    use super::*;

    const SYMBOL: &str = "📨";

    /// A screen of these rows, with the cursor where `‸` stands.
    fn view(rows: &[&str]) -> Frame {
        let mut screen = Screen::new(60, rows.len() as u16, 0);
        screen.feed(rows.join("\r\n").replace('‸', "").as_bytes());
        let (row, left) = rows
            .iter()
            .enumerate()
            .find_map(|(row, line)| Some((row, line.split_once('‸')?.0)))
            .expect("the cursor");
        screen.feed(format!("\x1b[{};1H{left}", row + 1).as_bytes());
        screen.view().into()
    }

    fn drafted(rows: &[&str]) -> bool {
        let view = view(rows);
        let (column, row) = view.cursor;
        text_on_other_rows(&view, (row, column))
    }

    /// MSG-29, MSG-33. In a box that draws its left border on every row, text on another row than
    /// the cursor's is a draft. An empty box, the CLI's status under the box's lower edge and text
    /// outside the box are not.
    #[test]
    fn msg_29_text_on_another_row_of_a_box_with_a_left_border_is_a_draft() {
        // A blank row inside the border is the box's edge above and below.
        let padded = |rows: &[&str]| {
            let status = ["  ┃", "  ┃  Build · model", "  ╹▀▀▀▀▀▀▀▀"];
            drafted(&[&["answer", "", "  ┃"][..], rows, &status].concat())
        };
        assert!(!padded(&["  ┃  ‸"]), "an empty box");
        assert!(!padded(&["  ┃", "  ┃  ‸"]), "blank lines alone");
        for draft in [
            &["  ┃  half a line", "  ┃  ‸"][..],
            &["  ┃  half a line", "  ┃", "  ┃", "  ┃  ‸"],
            &["  ┃  one", "  ┃  ‸", "  ┃  two"],
            &["  ┃  ‸", "  ┃  half a line"],
            &["  ┃  ‸", "  ┃", "  ┃  half a line"],
            &["  ┃  !!!", "  ┃  ‸"],
            &["  ┃  🙂", "  ┃  ‸"],
            &["  ┃  one", "  ┃  two‸"],
        ] {
            assert!(padded(draft), "{draft:?}");
        }
        // In a narrow window, an empty box's hint can take two rows.
        assert!(!padded(&[
            "  ┃  ‸Ask anything…",
            "  ┃  \"Fix broken tests\""
        ]));
        // The border's rows are the text's alone, with lines above and below the box.
        for (rows, draft) in [
            (&["╻▄▄▄▄▄▄", "┃ ‸", "╹▀▀▀▀▀▀"][..], false),
            (&["╻▄▄▄▄▄▄", "┃ half a line", "┃ ‸", "╹▀▀▀▀▀▀"], true),
            (&["┌───────┐", "│ > ‸   │", "└─ model ─┘"], false),
            (
                &["┌───────┐", "│ > half│", "│   ‸   │", "└─ model ─┘"],
                true,
            ),
        ] {
            assert_eq!(drafted(rows), draft, "{rows:?}");
        }
        // Text above the box: past a row without the border, or behind another one.
        for above in ["", "┃", "  │"] {
            let rows = ["  ┃  an earlier message", above, "  ┃", "  ┃  ‸", "  ┃"];
            assert!(!drafted(&rows), "{above:?}");
        }
        // A prompt is no border: the row above can hold an earlier line.
        assert!(!drafted(&["❯ an earlier line", "❯ ‸", ""]));
        assert!(!drafted(&["half a line", "‸", ""]));
    }

    /// MSG-33. The box ends where the background behind its border does: words beside it, as in a
    /// sidebar, are not its text, while a part of its text can have a background of its own.
    #[test]
    fn msg_33_words_beside_a_box_with_a_left_border_are_not_its_text() {
        let row = |text: &str, beside: &str| {
            format!("  ┃\x1b[48;5;236m  {text:<30}\x1b[m \x1b[48;5;234m {beside:<20}\x1b[m")
        };
        let label = format!("\x1b[48;5;220m[Pasted ~3 lines]\x1b[48;5;236m{:13}", "");
        for (above, draft) in [("", false), ("half a line", true), (label.as_str(), true)] {
            let rows = [
                row("", "Context"),
                row(above, "MCP"),
                row("‸", ""),
                row("", "facade"),
                row("Build · model", "2.5.1"),
            ];
            let rows = rows.each_ref().map(String::as_str);
            assert_eq!(drafted(&rows), draft, "{above:?}");
        }
    }

    /// MSG-33. A symbol on an empty line of such a draft landed beside text, whether a box is
    /// stored that does not show or none is.
    #[test]
    fn msg_33_a_symbol_on_an_empty_line_of_a_draft_landed_beside_text() {
        let edge = ["  ┃", "  ┃  Build · model", "  ╹▀▀▀▀▀▀▀▀"];
        for (line, landing) in [
            (&["  ┃"][..], Landing::Empty),
            (&["  ┃", "  ┃  half a line"], Landing::Text),
            (&["  ┃", "  ┃  half a line", "  ┃"], Landing::Text),
        ] {
            let rows =
                |last: &'static str| view(&[&["answer", ""][..], line, &[last], &edge].concat());
            let (before, now) = (rows("  ┃  ‸"), rows("  ┃  📨‸"));
            let spot = new_symbol(&before, &now, SYMBOL).expect("the symbol");
            for stored in [false, true] {
                assert_eq!(
                    plain_landing(&before, &now, spot, stored),
                    landing,
                    "{line:?}"
                );
            }
        }
    }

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

    /// MSG-29, MSG-33. OpenCode draws the left border on every row of the box, including the top
    /// and bottom edges. Blank lines anywhere in the draft, even several at the end, belong to the
    /// same box.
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

    /// MSG-33. A wrapped hint can start with a faint row and continue on a plain row. When the
    /// symbol replaces both rows, the reader still recognizes the empty box. Two similar cases give
    /// different results. If a list disappears below a search field with no hint, the symbol is
    /// outside the box. If the symbol pushes the first word of a draft onto the next row, it is
    /// beside text.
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
            // The cursor was at the start of a draft whose first word is too wide to stay beside
            // the symbol.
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
        // Moving an unchanged row up or down does not make its final symbol new. In the second
        // case, the cursor stays just after the symbol in the person's draft.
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
        // The visible cursor immediately follows the new symbol in both cases. An old symbol
        // occupied the same position in the first case and preceded the same words in the second.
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

    /// MSG-33. Editing the text around an old symbol can move it to another row or column. The
    /// reader must still recognize it as an old symbol so the typist does not send Backspace.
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

    /// MSG-33. With the cursor hidden, the text to the right helps distinguish a new symbol from an
    /// old one, even if the old symbol occupied the same position or the text around it changes in
    /// the same frame.
    #[test]
    fn msg_33_a_new_symbol_is_found_beside_old_ones_with_the_cursor_hidden() {
        let hidden = |above: &[&str], draft: &str, below: &[&str]| {
            screen(40, &ruled(above, draft, below), "")
        };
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

    /// A screen `cols` wide and `rows` high after a CLI wrote `bytes`.
    fn fed(cols: u16, rows: u16, bytes: &str) -> Frame {
        let mut screen = Screen::new(cols, rows, 0);
        screen.feed(bytes.as_bytes());
        screen.view().into()
    }

    /// A box with Claude Code's prompt, between two rules as wide as the box.
    fn between_rules(width: usize) -> Shape {
        Shape {
            left: "❯ ".into(),
            above: "─".repeat(width),
            below: "─".repeat(width),
        }
    }

    /// MSG-61. Where the cursor shows, the box is learned from its row once that row changed: a row
    /// of other output that changes first is not the box, and a later frame where the cursor's row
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

    /// MSG-60. A row the terminal wrapped goes on from the next row's first column, with the space
    /// it wrapped on.
    #[test]
    fn msg_60_a_row_the_terminal_wrapped_goes_on_from_its_first_column() {
        let view = fed(14, 8, "─\x1b[9b\r\n❯ abcdefghijk XYZ\r\n─\x1b[9b\x1b[3;4H");
        assert!(view.continues[2]);
        assert_eq!(
            between_rules(10).card_line(&view),
            Some(("abcdefghijk XYZ".into(), false))
        );
    }

    /// MSG-60. Under the first row, only spaces and the box's edges before the column where the
    /// first row's text starts are left out.
    #[test]
    fn msg_60_rows_under_the_first_keep_text_before_its_column() {
        let view = fed(
            30,
            8,
            "─\x1b[29b\r\n❯     first\r\n  second\r\n─\x1b[29b\x1b[3;9H",
        );
        assert_eq!(
            between_rules(30).card_line(&view),
            Some(("first second".into(), false))
        );
    }

    /// MSG-60. A row goes on into the next with nothing between only where its text, faint cells
    /// left out, reaches the last column; a row one column short is joined by a space.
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
            between_rules(10)
                .card_line(&fed(14, 8, &bytes))
                .expect("a line")
                .0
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
}
