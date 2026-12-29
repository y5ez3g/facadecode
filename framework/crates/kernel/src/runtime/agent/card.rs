//! MSG-58, MSG-60, MSG-61. The person's line for the agent card, as the message box shows it: the
//! box a delivered message stored, else one learned from the person's first key on an empty
//! input; what that box shows in each complete frame, its first characters kept; and the line at
//! the person's Enter. The person's keys only tell when a line starts and ends: what they hold is
//! not read.

use std::sync::Arc;
use std::time::Duration;

use facade_kernel::interface::input_box::{CardRead, Hint, Shape};
use facade_kernel::interface::reading::Frame;
use facade_screen::VisibleCell;
use tokio::time::Instant;

/// MSG-60. The most characters of a person's line the card keeps, counted as Unicode code points.
pub(super) const CARD_CHARS: usize = 256;

/// MSG-61. How long after a line's first key a frame can show the box it went into.
const LEARN_WITHIN: Duration = Duration::from_secs(4);

/// MSG-61. The person typed a key between these frames. If the cursor advances,
/// its previous position can identify the first character even without a prompt
/// or over an unstyled hint.
fn after_key(before: &Frame, now: &Frame) -> Option<Shape> {
    let (column, row) = before.cursor;
    if row == 0
        || now.cursor.1 != row
        || now.cursor.0 <= column
        || before.rows.len() != now.rows.len()
    {
        return None;
    }
    let cells = now.rows.get(row)?;
    let at = cells.iter().position(|cell| cell.column == column)?;
    let shape = Shape::learn(now, row, at);
    if shape.left.chars().any(char::is_alphanumeric)
        || !before.lines()[row].starts_with(&shape.left)
        || cells[at].text().trim().is_empty()
        || before.rows[row].get(at)?.text() == cells[at].text()
    {
        return None;
    }
    // With a hidden cursor, allow other changes only where the key replaced a hint, or where rows
    // below this one only lost faint or colored text.
    let lost_hint = |r: usize| {
        let (old, new) = (&before.rows[r], &now.rows[r]);
        let blank = |cell: &VisibleCell| cell.text().trim().is_empty();
        r > row
            && new.iter().all(|cell| blank(cell) || old.contains(cell))
            && (old.iter())
                .all(|cell| blank(cell) || cell.dim || cell.colored || new.contains(cell))
    };
    if !now.cursor_visible
        && (0..now.rows.len()).any(|r| r != row && before.line(r) != now.line(r) && !lost_hint(r))
        && Hint::read(before).is_none()
    {
        return None;
    }
    Some(shape)
}

/// MSG-58. What the box showed in a frame, for a line after its Enter.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Showed {
    /// No box, a question, or a frame the reader did not read.
    Nothing,
    /// The box read empty.
    Empty,
    /// The text of the line for the card, or `None` if the box still shows the same text as before
    /// the line's first keystroke.
    Line(Option<String>),
    /// Text in a box whose cursor is at the start: the line, or a hint of the CLI's. Only the
    /// line's text can tell (`TypedLine::follow`).
    MaybeHint(String),
}

/// MSG-60. What the box showed of the person's line in the last complete frame.
#[derive(Debug, Default, PartialEq, Eq)]
struct Shown {
    /// What the box showed last with its start, or, where its start never showed, what it showed:
    /// its first `CARD_CHARS` characters where it showed more.
    text: String,
    /// The box holds more than `text`: `text` stays while its start is off the screen.
    fixed: bool,
    /// The box never showed the start of what it holds.
    cut: bool,
    /// All that the box showed in that frame, and whether its start was off the screen.
    read: Option<(String, bool)>,
}

impl Shown {
    /// MSG-60. Takes what a complete frame's box showed, and whether its start was off the screen.
    /// An empty box starts over, as does one that shows `CARD_CHARS` characters or fewer with its
    /// start; a box whose start no longer shows leaves what it showed last with its start.
    fn see(&mut self, read: Option<(String, bool)>) {
        let Some((text, cut)) = read else {
            *self = Self::default();
            return;
        };
        if cut && (self.fixed || !self.cut && !self.text.is_empty()) {
            self.fixed = true;
        } else {
            let mut chars = text.chars();
            self.text = chars.by_ref().take(CARD_CHARS).collect();
            self.fixed = chars.next().is_some();
            self.cut = cut;
        }
        self.read = Some((text, cut));
    }

    /// The line for the card: "…" before it where the box never showed its start, and after it
    /// where the box holds more than the kept characters. Neither counts among them.
    fn line(&self) -> Option<String> {
        if self.text.is_empty() {
            return None;
        }
        let start = if self.cut { "…" } else { "" };
        let end = if self.fixed { "…" } else { "" };
        Some(format!("{start}{}{end}", self.text))
    }

    /// MSG-58. The line, unless the box shows what it showed as `base`. The kept characters can
    /// stay the same while the person types on, so this compares all that the box showed.
    fn line_since(&self, base: &Option<(String, bool)>) -> Option<String> {
        self.line().filter(|_| self.read != *base)
    }
}

/// MSG-58, MSG-60, MSG-61. What the box showed of the person's line, the box learned where no
/// message stored one, and what the box showed before the line's first key.
#[derive(Debug, Default)]
pub(super) struct CardReader {
    shown: Shown,
    /// MSG-60. The color of the last hint seen just before a line's first key.
    hint_color: Option<u32>,
    /// MSG-61. The box learned from the person's typing, where no message stored one.
    learned: Option<Shape>,
    /// MSG-61. The complete frame the line's first key went on after, until a frame shows the box
    /// it went into, the line ends, also after its Enter, or `LEARN_WITHIN` after the key.
    before: Option<(Arc<Frame>, Instant)>,
    /// MSG-58. What the box showed before the line's first key, and whether its start was off the
    /// screen.
    base: Option<(String, bool)>,
    /// A key of the person's went on since their last Enter outside a question.
    pub(super) started: bool,
    /// MSG-58. The last frame read showed no box, or a question: an Enter then takes no line,
    /// whatever the box showed before.
    missing: bool,
}

impl CardReader {
    /// MSG-60. Whether a frame has anything for the reader: a box to read, a frame to learn the box
    /// from, or a line to follow after its Enter.
    pub(super) fn reads(&self, stored: bool, line: bool) -> bool {
        stored || line || self.learned.is_some() || self.before.is_some()
    }

    /// MSG-58, MSG-60, MSG-61. Keep the initial text for comparison and the color of the hint the
    /// key replaces. Learn the box only once.
    pub(super) fn start(&mut self, before: Option<Arc<Frame>>, hint: Option<&Hint>) {
        self.started = true;
        self.hint_color = hint.and_then(|hint| hint.color).or(self.hint_color);
        self.base = self.shown.read.clone();
        self.before = before
            .filter(|_| self.learned.is_none())
            .map(|view| (view, Instant::now() + LEARN_WITHIN));
    }

    /// The person's Enter answers a question or a menu: no box is learned across it.
    pub(super) fn answered(&mut self) {
        self.before = None;
    }

    /// MSG-58. A write into the input that is not the person's, as a message's paste or a tool's
    /// text, or the end of their input: the line so far ends unsaid, and the next key of theirs
    /// starts another. The box learned stays.
    pub(super) fn end_line(&mut self) {
        self.started = false;
        self.before = None;
        self.base = None;
        self.shown = Shown::default();
    }

    /// MSG-58. The person's Enter: whether a key of theirs went on since their last Enter, and the
    /// line the box shows in the last frame read, unless that frame showed no box or a question, or
    /// the box shows what it showed before the first of those keys.
    pub(super) fn enter(&mut self) -> (bool, Option<String>) {
        let started = std::mem::take(&mut self.started);
        let line = self.shown.line_since(&self.base).filter(|_| !self.missing);
        (started, line.filter(|_| started))
    }

    /// MSG-58, MSG-60, MSG-61. Reads the input box in a complete frame that no synchronized update
    /// can still change. If no message has stored a box, the reader can learn its shape from the
    /// person's typing. `line` indicates whether a line is awaiting confirmation after Enter. The
    /// reader never learns a box from a frame that shows a question. If the frame shows a question
    /// or no box, the reader retains the previous text but returns `Showed::Nothing`. If the person
    /// then presses Enter before the next frame, the card records no line.
    pub(super) fn frame(
        &mut self,
        stored: Option<&Shape>,
        view: &Frame,
        line: bool,
        question: bool,
    ) -> Showed {
        // MSG-61. The frame before a line's first key serves until the line ends: after its Enter,
        // until the frames tell what the CLI did with it.
        if stored.is_some()
            || !self.started && !line
            || self
                .before
                .as_ref()
                .is_some_and(|(_, until)| Instant::now() >= *until)
        {
            self.before = None;
        }
        if question {
            self.missing = true;
            return Showed::Nothing;
        }
        let pane = view.input_pane();
        let view = pane.as_ref().unwrap_or(view);
        if let Some((before, _)) = &self.before
            && let Some(shape) = Shape::typed(before, view).or_else(|| after_key(before, view))
        {
            self.base = shape.card_line(before, self.hint_color);
            self.learned = Some(shape);
            self.before = None;
        }
        let read = stored
            .or(self.learned.as_ref())
            .map_or(CardRead::Missing, |shape| {
                shape.card_read(view, self.hint_color)
            });
        self.missing = matches!(read, CardRead::Missing);
        match read {
            CardRead::Missing => Showed::Nothing,
            CardRead::Line {
                text,
                cut,
                at_start,
            } => {
                self.shown.see(Some((text, cut)));
                match self.shown.line().filter(|_| at_start) {
                    Some(text) => Showed::MaybeHint(text),
                    None => Showed::Line(self.shown.line_since(&self.base)),
                }
            }
            CardRead::Empty => {
                self.shown.see(None);
                Showed::Empty
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str, cut: bool) -> Option<(String, bool)> {
        Some((text.to_owned(), cut))
    }

    fn first(text: &str, count: usize) -> String {
        text.chars().take(count).collect()
    }

    /// MSG-60. A box that shows exactly 256 characters gives them all, with no "…". Once its start
    /// goes off the screen, the line stays what the box showed last with its start, with "…" after
    /// it, however much or little the box then shows; a box that shows its start again is followed.
    #[test]
    fn msg_60_a_start_off_the_screen_leaves_what_the_box_showed_with_it() {
        for full in ["汉".repeat(CARD_CHARS), "a short start".into()] {
            let mut shown = Shown::default();
            shown.see(read(&full, false));
            assert_eq!(shown.line(), Some(full.clone()));
            for rest in ["tail", &"b".repeat(CARD_CHARS + 1)] {
                shown.see(read(rest, true));
                assert_eq!(shown.line(), Some(format!("{full}…")));
            }
            shown.see(read("a start again", false));
            assert_eq!(shown.line(), Some("a start again".into()));
        }
    }

    /// MSG-60. Characters are code points, whatever their width. A box that shows 256 or fewer
    /// gives them all; one that shows more gives its first 256 and "…", which stay while its start
    /// is off the screen and follow the box while its start shows. A box whose start never showed
    /// gives "…" before what it shows, until it shows its start. An emptied box starts over.
    #[test]
    fn msg_60_the_card_keeps_the_first_256_characters_the_box_showed() {
        let chinese: String = "看一下这个文件".chars().cycle().take(400).collect();
        let mut shown = Shown::default();
        shown.see(read(
            "the rest of a box whose start went off the screen",
            true,
        ));
        assert_eq!(
            shown.line(),
            Some("…the rest of a box whose start went off the screen".into())
        );
        shown.see(read(&first(&chinese, CARD_CHARS), false));
        assert_eq!(shown.line(), Some(first(&chinese, CARD_CHARS)));
        shown.see(read(&first(&chinese, CARD_CHARS + 1), false));
        let kept = format!("{}…", first(&chinese, CARD_CHARS));
        assert_eq!(shown.line(), Some(kept.clone()));
        shown.see(read(&chinese, false));
        assert_eq!(shown.line(), Some(kept.clone()));
        shown.see(read(
            "the rest of a box whose start went off the screen",
            true,
        ));
        assert_eq!(shown.line(), Some(kept));
        let edited = format!("一{}", &chinese[chinese.char_indices().nth(1).unwrap().0..]);
        shown.see(read(&edited, false));
        assert_eq!(
            shown.line(),
            Some(format!("{}…", first(&edited, CARD_CHARS)))
        );
        shown.see(read("看一下", false));
        assert_eq!(shown.line(), Some("看一下".into()));
        shown.see(None);
        assert_eq!(shown.line(), None);
    }

    /// MSG-58. An Enter takes the line the box shows, but none where no key went on since the
    /// last Enter, or where the box shows what it showed before the line's first key.
    #[test]
    fn msg_58_an_enter_takes_the_line_only_where_a_key_changed_the_box() {
        let mut card = CardReader::default();
        card.shown.see(read("Ask anything", false));
        assert_eq!(card.enter(), (false, None));
        card.start(None, None);
        assert_eq!(card.enter(), (true, None));
        card.start(None, None);
        card.shown.see(read("fix the tests", false));
        assert_eq!(card.enter(), (true, Some("fix the tests".into())));
        assert_eq!(card.enter(), (false, None));
    }

    /// MSG-58. A box whose start is off the screen gives the same characters while the person types
    /// on: an Enter still takes them where the box shows other text than before the first key, and
    /// none where it shows the same.
    #[test]
    fn msg_58_a_key_that_changed_only_the_end_of_a_long_line_counts() {
        for (rest, line) in [("one two three", Some("a start…")), ("one two", None)] {
            let mut card = CardReader::default();
            card.shown.see(read("a start", false));
            card.shown.see(read("one two", true));
            card.start(None, None);
            card.shown.see(read(rest, true));
            assert_eq!(card.enter(), (true, line.map(String::from)), "{rest}");
        }
    }

    /// MSG-58. An Enter after a frame that showed no box, or a question, takes no line, though
    /// what the box showed before stays for the frames that show it again.
    #[test]
    fn msg_58_an_enter_takes_no_line_after_a_frame_with_no_box() {
        let mut card = CardReader::default();
        card.start(None, None);
        card.shown.see(read("fix the tests", false));
        card.missing = true;
        assert_eq!(card.enter(), (true, None));
        assert_eq!(card.shown.line(), Some("fix the tests".into()));
        card.start(None, None);
        card.shown.see(read("fix the docs", false));
        card.missing = false;
        assert_eq!(card.enter(), (true, Some("fix the docs".into())));
    }
}
