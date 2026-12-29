//! Whether the input box shows a pasted message as its own draft: the message's text, wrapped and
//! indented as the CLI's rows draw it, or the placeholder the CLI draws for a paste of its size. A
//! message's submission key goes only over its own draft.

use std::borrow::Cow;
use std::ops::Range;
use std::time::Duration;

use facade_base::model::terminal::{HiddenRows, InputState};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

use super::{BoxReading, canonical_text, caret_in_paste};
use crate::{BackspaceUnit, PasteCount, PastePlaceholder, PasteRule};

impl PasteRule {
    /// The prefix one Backspace leaves when the editor's erase unit is known. ASCII has
    /// the same boundary in each unit.
    pub fn after_backspace<'a>(&self, text: &'a str) -> Option<&'a str> {
        let end = if text.is_ascii() {
            text.len().checked_sub(1)
        } else {
            match self.backspace_unit? {
                BackspaceUnit::CodePoint => code_point_backspaces(text).next(),
                unit => self.grapheme_backspaces(text, unit).next(),
            }
        }?;
        Some(&text[..end])
    }

    /// Walks the grapheme boundaries once. Only each cluster's trailing exceptions are split
    /// out as separate keys, before removing the rest of that cluster in one key.
    fn grapheme_backspaces<'a>(
        &'a self,
        text: &'a str,
        unit: BackspaceUnit,
    ) -> impl Iterator<Item = usize> + 'a {
        let singles = self.backspace_single_code_points.as_ref();
        text.grapheme_indices(unit == BackspaceUnit::Grapheme)
            .rev()
            .flat_map(move |(at, mut cluster)| {
                std::iter::from_fn(move || {
                    let (offset, ch) = cluster.char_indices().next_back()?;
                    if singles.is_some_and(|pattern| pattern.is_match(ch.encode_utf8(&mut [0; 4])))
                    {
                        cluster = &cluster[..offset];
                        Some(at + offset)
                    } else {
                        cluster = "";
                        Some(at)
                    }
                })
            })
    }
}

fn code_point_backspaces(text: &str) -> impl Iterator<Item = usize> + '_ {
    text.char_indices().rev().map(|(at, _)| at)
}

impl PasteRule {
    /// Whether the live composer shows the disclosure with its cursor after the marker. This allows
    /// a reveal gesture. The label gives no evidence of the draft's contents. Kiro draws it
    /// colored, or partly plain when no terminal answered its background query, so the caret
    /// rather than the color tells it from typed text.
    pub fn shows_tab_to_expand(&self, reading: &BoxReading) -> bool {
        let (Some(pattern), Some(line), Some(draft)) = (
            self.tab_to_expand.as_ref(),
            reading.line.as_ref(),
            reading.draft.as_deref(),
        ) else {
            return false;
        };
        reading.info.state == InputState::Draft
            && reading.info.hidden.is_none()
            && !line.rest
            && pattern.is_match(draft.trim())
            && line
                .cells
                .iter()
                .filter(|cell| !cell.text.trim().is_empty())
                .all(|cell| !cell.dim)
            && line
                .cells
                .iter()
                .position(|cell| cell.text == "▸")
                .is_some_and(|at| line.cursor == (line.start + at + 2, line.row))
    }
}

/// Whether all of `text` is visible, allowing the same whitespace differences as a normal draft.
pub fn is_full_draft(draft: &str, text: &str, hidden: Option<HiddenRows>) -> bool {
    hidden.is_none_or(|rows| rows.above == 0 && rows.below == 0) && draws_text(draft, text, None)
}

/// A paste as it was typed, and whether a Windows console draws the screen that shows it. A `&str`
/// converts to a paste on any other screen.
#[derive(Clone, Copy)]
pub struct Pasted<'a> {
    pub text: &'a str,
    /// MSG-34: the blank rows such a screen shows above a placeholder count the paste's line breaks.
    pub windows: bool,
}

impl<'a> From<&'a str> for Pasted<'a> {
    fn from(text: &'a str) -> Self {
        Self {
            text,
            windows: false,
        }
    }
}

impl<'a> From<&'a String> for Pasted<'a> {
    fn from(text: &'a String) -> Self {
        text.as_str().into()
    }
}

/// Whether `draft` is `text` alone in the input box, the CLI's placeholder for a paste of
/// `text`, or the end of `text` with parts folded into counted placeholders. `hidden` counts the draft's rows scrolled out of the input box. Never waits.
pub fn is_own_draft<'a>(
    paste: &PasteRule,
    draft: &str,
    text: impl Into<Pasted<'a>>,
    hidden: Option<HiddenRows>,
) -> bool {
    let pasted = text.into();
    draws_text(draft, pasted.text, hidden)
        || shows_paste_placeholder(paste, draft, pasted.text)
        || shows_folded_end(paste, draft, pasted, hidden)
}

/// MSG-34. Whether an input that scrolled the start of `text` out of sight shows its end with parts
/// folded into placeholders that count their characters: read backwards, `draft` is `text` up to
/// its end, and no earlier point of the typing could draw the same. On a Windows console, an
/// earlier point whose text lacks the blank rows `draft` shows above a placeholder cannot.
pub fn shows_folded_end<'a>(
    paste: &PasteRule,
    draft: &str,
    text: impl Into<Pasted<'a>>,
    hidden: Option<HiddenRows>,
) -> bool {
    let Pasted { text, windows } = text.into();
    if !hidden.is_some_and(|rows| rows.above > 0 && rows.below == 0) {
        return false;
    }
    let drawn = without_space(draft);
    let shown = canonical_text(&drawn);
    let text: Vec<char> = text.replace("\r\n", "\n").chars().collect();
    paste
        .placeholders
        .iter()
        .filter(|placeholder| placeholder.amid_text)
        .any(|placeholder| {
            let Some(weight) = placeholder.count.weight() else {
                return false;
            };
            let ends = |shown: &str, marks: &[(Range<usize>, usize)]| {
                let blank = match windows {
                    true => blank_rows_above(draft, shown, marks),
                    false => Vec::new(),
                };
                draws_end(shown, marks, &blank, &text, weight)
            };
            let whole = marks_of(placeholder, &shown);
            (!whole.is_empty() && ends(&shown, &whole))
                || after_cut_marker(&shown)
                    .is_some_and(|rest| ends(rest, &marks_of(placeholder, rest)))
        })
}

/// MSG-34: a CLI that folds a paste in runs of characters can end a run between an emoji and the
/// U+FE0F that follows it. That selector, right after the run, then shows nowhere.
const SPLIT_SELECTOR: char = '\u{fe0f}';

/// How many glyphs at the end of a draft tell how far it reads.
const PROGRESS_TAIL: usize = 32;

/// MSG-55. How far into `text` the end of a draft reads: the length of `text` up to the earliest
/// point at which the draft's last glyphs, its placeholders whole, read backwards, show it. Rows
/// above them are not read, so a glyph a console left or lost there hides no progress. Text that
/// repeats can only be taken for an earlier part of it, never a later one. A draft that is all in
/// view and folds nothing is read this way only where it is long and begins as the paste does.
pub(super) fn shown_through(
    paste: &PasteRule,
    draft: &str,
    text: &str,
    scrolled: bool,
) -> Option<usize> {
    let drawn = without_space(draft);
    let shown = canonical_text(&drawn);
    let counted = || {
        (paste.placeholders.iter())
            .filter(|placeholder| placeholder.amid_text)
            .filter_map(|placeholder| Some((placeholder, placeholder.count.weight()?)))
    };
    let cut = shown.char_indices().rev().nth(PROGRESS_TAIL - 1);
    let mut start = cut.map_or(0, |(at, _)| at);
    let mut folded = false;
    for (placeholder, _) in counted() {
        for (span, _) in marks_of(placeholder, &shown) {
            folded = true;
            if span.contains(&start) {
                start = span.start;
            }
        }
    }
    let begins = || {
        let head: String = shown.chars().take(PROGRESS_TAIL).collect();
        canonical_text(&without_space(text)).starts_with(&head)
    };
    if shown.is_empty() || !(scrolled || folded || cut.is_some() && begins()) {
        return None;
    }
    let mut tail = &shown[start..];
    // The input's top edge can cut a marker, and the glyphs read can start in what is left of it.
    if scrolled
        && let Some(rest) = after_cut_marker(&shown).filter(|rest| !rest.is_empty())
        && start < shown.len() - rest.len()
    {
        tail = rest;
    }
    let text: Vec<char> = text.replace("\r\n", "\n").chars().collect();
    let end = counted()
        .map(|(placeholder, weight)| (marks_of(placeholder, tail), weight))
        .filter(|(marks, _)| !marks.is_empty())
        .chain(std::iter::once((Vec::new(), (|_| 1) as fn(char) -> usize)))
        .filter_map(|(marks, weight)| first_end(tail, &marks, &text, weight))
        .min()?;
    Some(text[..end].iter().map(|c| c.len_utf8()).sum())
}

/// How many blank rows `draft` shows right above each placeholder of `marks`, whose places are in
/// `shown`, the end of the draft without its whitespace.
fn blank_rows_above(draft: &str, shown: &str, marks: &[(Range<usize>, usize)]) -> Vec<usize> {
    let draft = canonical_text(draft);
    // Where each character that follows blank rows stands without the whitespace.
    let (mut after_blank, mut at, mut breaks) = (Vec::new(), 0, 0_usize);
    for c in draft.chars() {
        if c.is_whitespace() {
            breaks += usize::from(c == '\n');
        } else {
            if breaks > 1 {
                after_blank.push((at, breaks - 1));
            }
            (at, breaks) = (at + c.len_utf8(), 0);
        }
    }
    let Some(before) = at.checked_sub(shown.len()) else {
        return Vec::new();
    };
    (marks.iter())
        .map(|(span, _)| {
            let found = after_blank
                .iter()
                .find(|(at, _)| *at == before + span.start);
            found.map_or(0, |&(_, rows)| rows)
        })
        .collect()
}

/// What follows the rest of a marker that the input's top edge cut: a short ASCII word and its `]`.
fn after_cut_marker(shown: &str) -> Option<&str> {
    let end = shown.find(']')?;
    let cut = &shown[..end];
    (cut.len() <= 24 && cut.chars().all(|c| c.is_ascii_alphanumeric())).then(|| &shown[end + 1..])
}

/// Where each placeholder stands in `shown`, with the number it counts.
fn marks_of(placeholder: &PastePlaceholder, shown: &str) -> Vec<(Range<usize>, usize)> {
    placeholder
        .among_text()
        .captures_iter(shown)
        .filter_map(|found| Some((found.get(0)?.range(), found.get(1)?.as_str().parse().ok()?)))
        .collect()
}

/// The earliest point of `text` up to which `shown`, whose placeholders are `marks`, shows it.
fn first_end(
    shown: &str,
    marks: &[(Range<usize>, usize)],
    text: &[char],
    weight: fn(char) -> usize,
) -> Option<usize> {
    let totals = totals(text, weight);
    (1..=text.len()).find(|&end| shows_runs_back(shown, marks, &[], text, &totals, end))
}

/// What the first `n` characters of `text` count, for each `n`.
fn totals(text: &[char], weight: fn(char) -> usize) -> Vec<usize> {
    let mut totals = Vec::with_capacity(text.len() + 1);
    totals.push(0);
    for &c in text {
        totals.push(totals[totals.len() - 1] + weight(c));
    }
    totals
}

/// Whether `shown`, whose placeholders are `marks`, ends where `text` ends and at no earlier point
/// of it. Where the whitespace it leaves out does not tell the end from an earlier point, the
/// blank rows `blank` counts above the placeholders can.
fn draws_end(
    shown: &str,
    marks: &[(Range<usize>, usize)],
    blank: &[usize],
    text: &[char],
    weight: fn(char) -> usize,
) -> bool {
    let totals = totals(text, weight);
    let ends_at = |end, blank: &[usize]| shows_runs_back(shown, marks, blank, text, &totals, end);
    let mut last = (text.iter())
        .rposition(|c| !c.is_whitespace())
        .map_or(0, |at| at + 1);
    // A run can stop short of a selector that ends the text: that point is the end, not earlier.
    if last > 0 && text[last - 1] == SPLIT_SELECTOR {
        last -= 1;
    }
    !shown.is_empty()
        && ends_at(text.len(), &[])
        && (!(1..last).any(|end| ends_at(end, &[]))
            || blank.iter().any(|&rows| rows > 0)
                && ends_at(text.len(), blank)
                && !(1..last).any(|end| ends_at(end, blank)))
}

/// Whether `shown`, read backwards, shows `text[..at]` up to `at`: its typed characters are the
/// text's last ones that are not whitespace, and each placeholder stands for the run its number
/// counts, after as many line breaks as `blank` asks for its blank rows, one more than it counts.
/// `totals[n]` is what the first `n` characters of `text` count.
fn shows_runs_back(
    shown: &str,
    marks: &[(Range<usize>, usize)],
    blank: &[usize],
    text: &[char],
    totals: &[usize],
    mut at: usize,
) -> bool {
    let typed_start = marks.last().map_or(0, |(span, _)| span.end);
    for c in shown[typed_start..].chars().rev() {
        while at > 0 && text[at - 1].is_whitespace() {
            at -= 1;
        }
        if at == 0 || text[at - 1] != c {
            return false;
        }
        at -= 1;
    }
    let Some(((span, size), rest)) = marks.split_last() else {
        return true;
    };
    let rows = blank.get(rest.len()).copied().unwrap_or(0);
    let follows_rows = |start: usize| {
        let space = text[..start].iter().rev().take_while(|c| c.is_whitespace());
        rows == 0 || space.filter(|&&c| c == '\n' || c == '\r').count() > rows
    };
    // Whether the placeholder's run ends at `end`, and what comes before it shows too.
    let run_ends = |end: usize| {
        if *size > 0
            && let Some(before) = totals[end].checked_sub(*size)
            && let Ok(start) = totals[..=end].binary_search(&before)
            && follows_rows(start)
        {
            return shows_runs_back(&shown[..span.start], rest, blank, text, totals, start);
        }
        false
    };
    loop {
        if run_ends(at) {
            return true;
        }
        if at > 0 && text[at - 1] == SPLIT_SELECTOR {
            return run_ends(at - 1);
        }
        if at == 0 || !text[at - 1].is_whitespace() {
            return false;
        }
        at -= 1;
    }
}

/// Whether the CLI draws `draft` as a placeholder for this paste's size.
pub fn shows_paste_placeholder(paste: &PasteRule, draft: &str, text: &str) -> bool {
    paste
        .placeholders
        .iter()
        .any(|placeholder| draws_placeholder(placeholder, draft, None, text, false))
}

/// Whether `draft` shows all of `text` as the CLI's placeholders, alone or among typed text, each
/// number counting the characters of its run one by one (MSG-34). A count of lines or kilobytes
/// does not tell how much of the text the CLI took.
pub(super) fn shows_counted_placeholder(paste: &PasteRule, draft: &str, text: &str) -> bool {
    paste
        .placeholders
        .iter()
        .filter(|placeholder| placeholder.count.weight().is_some())
        .any(|placeholder| draws_placeholder(placeholder, draft, None, text, false))
}

/// Whether the whole draft is one marker, with a size match when the rule gives an exact count.
pub(super) fn shows_single_placeholder(
    paste: &PasteRule,
    draft: &str,
    text: &str,
    untouched_paste: bool,
    has_paste_preview: bool,
) -> bool {
    paste
        .placeholders
        .iter()
        .filter(|placeholder| {
            !placeholder.amid_text
                && (untouched_paste || placeholder.count.is_exact())
                && (has_paste_preview || placeholder.count != PasteCount::Unmeasured)
        })
        .any(|placeholder| draws_placeholder(placeholder, draft, None, text, untouched_paste))
}

/// Whether the draft text alone identifies a paste marker, independent of its number or size: a
/// placeholder alone, or one right after a first character the CLI typed alone. A placeholder
/// among more text could be text the message itself holds, so only `shows_paste_placeholder`,
/// against the message, tells it.
pub fn is_paste_placeholder(paste: &PasteRule, draft: &str) -> bool {
    paste
        .placeholders
        .iter()
        .filter(|placeholder| placeholder.count != PasteCount::Unmeasured)
        .any(|placeholder| matches_placeholder_pattern(placeholder, draft))
}

/// MSG-39: a chip that needs separate evidence still cannot prove a literal paste.
pub(super) fn is_paste_placeholder_shape(paste: &PasteRule, draft: &str) -> bool {
    paste
        .placeholders
        .iter()
        .any(|placeholder| matches_placeholder_pattern(placeholder, draft))
}

fn matches_placeholder_pattern(placeholder: &PastePlaceholder, draft: &str) -> bool {
    let shown = placeholder_spacing(placeholder, draft);
    let shown = if placeholder.amid_text {
        let mut chars = shown.chars();
        if chars.next().is_none_or(|first| first.is_ascii()) {
            return false;
        }
        chars.as_str()
    } else {
        shown.as_str()
    };
    placeholder.pattern.is_match(shown)
}

/// Whether the complete painted input locates the end of a paste the CLI draws as it types.
pub fn shows_paste_end(reading: &BoxReading, text: &str) -> bool {
    let Some((draft, drawing)) = reading.draft.as_deref().zip(reading.paste_drawing) else {
        return false;
    };
    if reading.draft_hidden().is_some_and(|rows| rows.below != 0) {
        return false;
    }

    let (body, line_breaks) = before_final_lines(text);
    if drawing.final_line_breaks != line_breaks {
        return false;
    }
    let tail = &text[body.len()..];
    let body = canonical_text(body);
    let draft = canonical_text(draft);
    let wanted = body.graphemes(true).next_back();
    let shown = draft.graphemes(true).next_back();
    let glyph_changed = wanted != shown;

    let drawn = visible_presentation(&draft);
    let expected = visible_presentation(&body);
    let has_unicode_tail = text
        .trim_end_matches([' ', '\t'])
        .ends_with(|c: char| !c.is_ascii() && horizontal_space(c));
    if glyph_changed || has_unicode_tail {
        let mut spaces = trailing_horizontal_spaces(tail);
        if line_breaks == 0 {
            // The projection can expose blanks already drawn before a retained zero-width glyph.
            // Those are part of the drawn body, so count only the blanks the screen needs after it.
            let projected_spaces = spaces + trailing_horizontal_spaces(&expected);
            let Some(remaining) = projected_spaces.checked_sub(trailing_horizontal_spaces(&drawn))
            else {
                return false;
            };
            spaces = remaining;
        }
        if (line_breaks == 0 && spaces == 0) || drawing.final_spaces < spaces {
            return false;
        }
    }
    if glyph_changed {
        let drawn = keep_logical_lines(&drawn);
        let expected = keep_logical_lines(&expected);
        if caret_in_paste(&drawn, (0, 0), &expected).is_none() {
            return false;
        }
    }

    let drawn = without_space(&drawn);
    let text = without_space(&expected);
    let matching_bytes = drawn
        .chars()
        .rev()
        .zip(text.chars().rev())
        .take_while(|(drawn, wanted)| drawn == wanted)
        .map(|(_, wanted)| wanted.len_utf8())
        .sum::<usize>();
    if matching_bytes == 0 {
        return false;
    }
    let tail = &text[text.len() - matching_bytes..];
    if tail.is_ascii() {
        // A lost glyph can bring ASCII letters together earlier in the same paste.
        let ascii = text.chars().filter(char::is_ascii).collect::<String>();
        ascii.find(tail) == Some(ascii.len() - tail.len())
    } else {
        text.find(tail) == Some(text.len() - tail.len())
    }
}

/// Treat final horizontal padding like the logical draft summary. Count original hard breaks,
/// treating CRLF as one, so the caret at the end of the previous row cannot prove a paste.
fn before_final_lines(text: &str) -> (&str, usize) {
    let mut body = text.trim_end_matches(horizontal_space);
    let mut count = 0;
    while let Some(previous) = body
        .strip_suffix("\r\n")
        .or_else(|| body.strip_suffix(['\r', '\n']))
    {
        body = previous.trim_end_matches(horizontal_space);
        count += 1;
    }
    (body, count)
}

fn horizontal_space(c: char) -> bool {
    c.is_whitespace() && !matches!(c, '\r' | '\n')
}

fn trailing_horizontal_spaces(text: &str) -> usize {
    text.chars()
        .rev()
        .take_while(|&c| horizontal_space(c))
        .count()
}

fn keep_logical_lines(text: &str) -> String {
    text.chars()
        .filter(|c| matches!(*c, '\r' | '\n') || !c.is_whitespace())
        .collect()
}

/// Text in an observed terminal presentation. Retains layout until the caller compares it.
fn visible_presentation(text: &str) -> String {
    let mut visible = String::with_capacity(text.len());
    for glyph in text.graphemes(true) {
        let shown = glyph
            .split_once('\u{200d}')
            .map_or(glyph, |(first, _)| first);
        visible.extend(shown.chars().filter(|&c| {
            !matches!(
                c,
                '\u{00ad}'
                    | '\u{200b}'
                    | '\u{2060}'
                    | '\u{feff}'
                    | '\u{fe0e}'
                    | '\u{fe0f}'
                    | '\u{1f3fb}'..='\u{1f3ff}'
            )
        }));
    }
    visible
}

/// For recovery, whether the visible draft shows the old typed prefix followed by the CLI's
/// placeholder for the separately pasted text.
pub fn is_legacy_split_paste(paste: &PasteRule, draft: &str, prefix: &str, pasted: &str) -> bool {
    !prefix.trim().is_empty()
        && paste
            .legacy_split_prefixes
            .iter()
            .any(|known| known == prefix)
        && paste
            .placeholders
            .iter()
            .any(|placeholder| draws_placeholder(placeholder, draft, Some(prefix), pasted, false))
}

/// Whether a complete recovered box shows the original paste in a layout the rule recognizes.
pub fn is_own_recovered_draft<'a>(
    paste: &PasteRule,
    draft: &str,
    text: impl Into<Pasted<'a>>,
    hidden: Option<HiddenRows>,
) -> bool {
    let pasted = text.into();
    let text = pasted.text;
    is_own_draft(paste, draft, pasted, hidden)
        || (hidden.is_none()
            && paste.legacy_split_prefixes.iter().any(|prefix| {
                text.strip_prefix(prefix)
                    .is_some_and(|rest| is_legacy_split_paste(paste, draft, prefix, rest))
            }))
}

/// Whether `shown` is the visible end of a paste made into a previously empty input.
pub fn is_own_paste_tail(shown: &str, text: &str) -> bool {
    let shown = without_space(shown);
    !shown.is_empty() && without_space(text).ends_with(&shown)
}

/// MSG-34. Whether the rows `shown` end `text` in one place only: no earlier part of it ends the
/// same way.
pub fn is_only_paste_end(shown: &str, text: &str) -> bool {
    let shown = without_space(shown);
    let text = without_space(text);
    !shown.is_empty() && text.find(&shown) == text.len().checked_sub(shown.len())
}

/// Whether `draft` is still `seen`, the draft an earlier reading took for the paste of `text`: the
/// same placeholder, paste number included, as a later paste of the same size gets another number;
/// or `text` itself. Never waits.
pub fn is_same_draft(draft: &str, seen: &str, text: &str, hidden: Option<HiddenRows>) -> bool {
    without_space(draft) == without_space(seen) || draws_text(draft, text, hidden)
}

/// Whether `draft` shows all of `text`, alone or with other text around it. A placeholder does not,
/// nor does a draft with rows scrolled out of the input box. Never waits.
pub fn shows_whole(draft: &str, text: &str, hidden: Option<HiddenRows>) -> bool {
    hidden.is_none_or(|hidden| hidden.above == 0 && hidden.below == 0)
        && without_space(draft).contains(&without_space(text))
}

/// Whether a literal draft could still be a prefix of the paste. Wrapped whitespace can be
/// absent, and a combining mark can be gone while its base character stays.
pub fn could_be_paste_prefix(paste: &str, shown: &str) -> bool {
    let visible = |ch: &char| !ch.is_whitespace();
    let mut original = paste.chars().filter(visible);
    if shown
        .chars()
        .filter(visible)
        .all(|ch| original.next() == Some(ch))
    {
        return true;
    }
    let mut original = paste.nfd().filter(visible);
    shown
        .nfd()
        .filter(visible)
        .all(|ch| original.next() == Some(ch))
}

pub use is_full_draft as shows_original_text;

/// `draft` with the placeholders the CLI draws for pastes of `texts` given back as their text. A
/// paste of only whitespace, or one the draft shows as itself outside every placeholder a paste
/// fits, is behind none. Where the draft shows as many placeholders as there are pastes that fit
/// them, apart from each other, and each of those pastes fits the one in its turn, they take them
/// in order. Otherwise pastes that fit the same placeholders, which no other paste fits, take them
/// in order where as many show. Which paste went where is not known for any other placeholder, and
/// it stays as the CLI shows it. Never waits.
pub fn with_paste_text(paste: &PasteRule, draft: &str, texts: &[String]) -> String {
    // Where a placeholder may be: from a character that shows to a `]`, or to the draft's end
    // for typed text after a placeholder among text, by start, then by end.
    let spans: Vec<Range<usize>> = draft
        .char_indices()
        .filter(|(_, c)| !c.is_whitespace())
        .flat_map(|(start, _)| {
            draft[start..]
                .match_indices(']')
                .map(move |(close, _)| start..start + close + 1)
                .chain(std::iter::once(start..draft.len()))
        })
        .collect();
    // The placeholders each paste of more than whitespace fits, apart from each other, from the
    // draft's start.
    let places: Vec<Vec<Range<usize>>> = texts
        .iter()
        .map(|text| {
            let mut places: Vec<Range<usize>> = Vec::new();
            if text.trim().is_empty() {
                return places;
            }
            for span in &spans {
                let apart = places.last().is_none_or(|last| last.end <= span.start);
                if apart
                    && paste.placeholders.iter().any(|placeholder| {
                        draws_placeholder(placeholder, &draft[span.clone()], None, text, false)
                    })
                {
                    places.push(span.clone());
                }
            }
            places
        })
        .collect();
    // The draft outside every placeholder a paste fits.
    let mut fit: Vec<Range<usize>> = places.iter().flatten().cloned().collect();
    fit.sort_unstable_by_key(|span| span.start);
    let mut outside: Vec<Range<usize>> = Vec::new();
    let mut from = 0;
    for span in &fit {
        if span.start > from {
            outside.push(from..span.start);
        }
        from = from.max(span.end);
    }
    outside.push(from..draft.len());
    // A short paste the CLI draws as its text shows as itself there.
    let places: Vec<Vec<Range<usize>>> = places
        .into_iter()
        .zip(texts)
        .map(|(own, text)| {
            if own.is_empty() {
                return own;
            }
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            let shown = outside.iter().any(|gap| {
                let ends_row = gap.end == draft.len();
                draft[gap.clone()]
                    .char_indices()
                    .any(|(at, _)| draws_from(&draft[gap.start + at..gap.end], ends_row, &text))
            });
            if shown { Vec::new() } else { own }
        })
        .collect();
    let mut given: Vec<Option<Range<usize>>> = vec![None; texts.len()];
    // Every placeholder some paste fits, once, in the order they show.
    let mut all: Vec<Range<usize>> = places.iter().flatten().cloned().collect();
    all.sort_unstable_by_key(|span| (span.start, span.end));
    all.dedup();
    let fitting: Vec<usize> = (0..texts.len())
        .filter(|index| !places[*index].is_empty())
        .collect();
    let in_turn = fitting.len() == all.len()
        && all.windows(2).all(|pair| pair[0].end <= pair[1].start)
        && fitting
            .iter()
            .zip(&all)
            .all(|(index, span)| places[*index].contains(span));
    if in_turn {
        for (index, span) in fitting.iter().zip(&all) {
            given[*index] = Some(span.clone());
        }
    } else {
        let overlap = |a: &Range<usize>, b: &Range<usize>| a.start < b.end && b.start < a.end;
        for (index, own) in places.iter().enumerate() {
            let alike: Vec<usize> = (0..texts.len())
                .filter(|other| places[*other] == *own)
                .collect();
            let shared = places.iter().any(|other| {
                other != own
                    && other
                        .iter()
                        .any(|span| own.iter().any(|place| overlap(span, place)))
            });
            if alike.len() == own.len() && !shared {
                let rank = alike.iter().position(|other| *other == index);
                given[index] = rank.map(|rank| own[rank].clone());
            }
        }
    }
    let mut taken: Vec<(Range<usize>, &str)> = given
        .into_iter()
        .zip(texts)
        .filter_map(|(span, text)| Some((span?, text.as_str())))
        .collect();
    taken.sort_unstable_by_key(|(span, _)| span.start);
    let mut given = String::with_capacity(draft.len());
    let mut copied = 0;
    for (span, text) in &taken {
        given += &draft[copied..span.start];
        given += text;
        copied = span.end;
    }
    given + &draft[copied..]
}

/// Whether `shown` starts by drawing `text`, whose line breaks are line feeds, as rows draw typed
/// text: a row ends at a line feed of `text` or where the row wrapped, and whitespace before a
/// row's end is not drawn. `shown` ends at the end of a row where `ends_row`.
fn draws_from(shown: &str, ends_row: bool, text: &str) -> bool {
    let mut shown = shown.chars().peekable();
    let mut text = text.chars().peekable();
    while let Some(&wanted) = text.peek() {
        match shown.peek().copied() {
            Some(drawn) if drawn == wanted => {
                shown.next();
                text.next();
            }
            Some('\n') => {
                shown.next();
                while text.next_if(|&c| horizontal_space(c)).is_some() {}
                text.next_if_eq(&'\n');
            }
            None if ends_row && wanted.is_whitespace() => {
                text.next();
            }
            Some(_) | None => return false,
        }
    }
    true
}

/// How long a message's own draft shows before submission, including the wait for each line (MSG-34).
pub fn settle_time(paste: &PasteRule, text: &str) -> Duration {
    settle_time_with(paste, text, None, None)
}

/// [`settle_time`], with the supplied waits replacing the corresponding rule settings (MSG-34).
pub fn settle_time_with(
    paste: &PasteRule,
    text: &str,
    enter_ms: Option<u64>,
    line_ms: Option<u64>,
) -> Duration {
    Duration::from_millis(
        enter_ms.unwrap_or(paste.enter_ms)
            + line_count(text) as u64 * line_ms.unwrap_or(paste.line_ms),
    )
}

/// Lines end at `\n`, `\r` or `\r\n`.
fn line_count(text: &str) -> usize {
    1 + text.replace("\r\n", "\n").matches(['\n', '\r']).count()
}

/// Grok's terminal paste counts CRLF, bare CR, and Unicode line separators as LF.
fn grok_paste_text(text: &str) -> Cow<'_, str> {
    if !text.contains(['\r', '\u{2028}', '\u{2029}']) {
        return Cow::Borrowed(text);
    }
    let mut normalized = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        normalized.push(match ch {
            '\r' if chars.peek() == Some(&'\n') => continue,
            '\r' | '\u{2028}' | '\u{2029}' => '\n',
            ch => ch,
        });
    }
    Cow::Owned(normalized)
}

/// Whether the placeholder's size count, if present, matches the paste.
fn matches_count(count: PasteCount, number: Option<usize>, text: &str) -> bool {
    let one_ending = || text.replace("\r\n", "\n");
    match (count, number) {
        (PasteCount::Lines, Some(n)) => n == line_count(text),
        (PasteCount::TrimmedLines, Some(n)) => n == line_count(text.trim()),
        (PasteCount::GrokLines, Some(n)) => n == grok_paste_text(text).lines().count(),
        (PasteCount::LinesAfterFirst, Some(n)) => n == line_count(text) - 1,
        (PasteCount::SingleLine, None) => !text.contains(['\n', '\r']),
        // CLIs count either code points or UTF-16 units.
        (PasteCount::Chars, Some(n)) => {
            let text = one_ending();
            n == text.chars().count() || n == text.encode_utf16().count()
        }
        (PasteCount::UnicodeScalars, Some(n)) => n == one_ending().chars().count(),
        (PasteCount::TabExpandedScalars, Some(n)) => {
            n == one_ending()
                .chars()
                .map(|c| if c == '\t' { 4 } else { 1 })
                .sum::<usize>()
        }
        (PasteCount::Utf16, Some(n)) => n == one_ending().encode_utf16().count(),
        (PasteCount::Utf8Bytes, Some(n)) => n == one_ending().len(),
        (PasteCount::Kilobytes, Some(n)) => n == grok_paste_text(text).len() / 1000,
        (PasteCount::Megabytes, Some(n)) => n == one_ending().len() / 1_000_000,
        (PasteCount::VisibleUtf16, Some(n)) => {
            let units = one_ending()
                .chars()
                .map(|c| match c {
                    '\t' => 4,
                    '\n' | '\r' => 1,
                    c if c < ' ' => 0,
                    c => c.len_utf16(),
                })
                .sum::<usize>();
            n == units
        }
        _ => false,
    }
}

/// `text` without whitespace, as wrapping and indentation draw it differently.
fn without_space(text: &str) -> String {
    text.split_whitespace().collect()
}

/// `text` with each run of whitespace as one space.
fn single_spaced(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether `draft` shows `text` in full, or its end while rows are scrolled out above only.
fn draws_text(draft: &str, text: &str, hidden: Option<HiddenRows>) -> bool {
    let shown = without_space(&canonical_text(draft));
    let text = without_space(&canonical_text(text));
    let scrolled = hidden.filter(|hidden| hidden.above > 0 || hidden.below > 0);
    match scrolled {
        None => shown == text,
        Some(hidden) => hidden.below == 0 && !shown.is_empty() && text.ends_with(shown.as_str()),
    }
}

fn placeholder_spacing(placeholder: &PastePlaceholder, draft: &str) -> String {
    if placeholder.spaced && !placeholder.amid_text {
        single_spaced(draft)
    } else {
        without_space(draft)
    }
}

/// Whether `draft` shows the placeholder for a paste of `text`, with a visible prefix required
/// during recovery of an old split paste.
fn draws_placeholder(
    placeholder: &PastePlaceholder,
    draft: &str,
    legacy_prefix: Option<&str>,
    text: &str,
    untouched_paste: bool,
) -> bool {
    let draft = placeholder_spacing(placeholder, draft);
    let prefix = legacy_prefix
        .map(|prefix| placeholder_spacing(placeholder, prefix))
        .unwrap_or_default();
    let Some(shown) = draft.strip_prefix(prefix.as_str()) else {
        return false;
    };
    let shown = shown.trim_start();
    if placeholder.amid_text {
        return draws_amid_text(placeholder, shown, text);
    }
    let Some(found) = placeholder.pattern.captures(shown) else {
        return false;
    };
    let number = found.get(1).and_then(|size| size.as_str().parse().ok());
    found
        .get(0)
        .is_some_and(|matched| matched.as_str() == shown)
        && (matches_count(placeholder.count, number, text)
            || (untouched_paste && !placeholder.count.has_number() && number.is_none()))
}

/// Whether `shown`, a draft without its whitespace, shows `text` from its start with each run the
/// CLI folded as this placeholder, whose number counts the characters of that run exactly, in
/// order, and at least one run folded (MSG-34). The characters it shows as typed compare
/// canonically.
fn draws_amid_text(placeholder: &PastePlaceholder, shown: &str, text: &str) -> bool {
    let Some(weight) = placeholder.count.weight() else {
        return false;
    };
    let shown = canonical_text(shown);
    let marks = marks_of(placeholder, &shown);
    let text: Vec<char> = text.replace("\r\n", "\n").chars().collect();
    !marks.is_empty() && shows_runs(&shown, &marks, 0, &text, 0, weight)
}

/// Whether `shown[from..]`, whose placeholders are `marks`, shows `text[at..]`. The characters
/// before a placeholder are the text's next ones that are not whitespace. The placeholder stands
/// for the run its number counts, from there or after whitespace the draft leaves out.
fn shows_runs(
    shown: &str,
    marks: &[(Range<usize>, usize)],
    from: usize,
    text: &[char],
    mut at: usize,
    weight: fn(char) -> usize,
) -> bool {
    let typed_end = marks.first().map_or(shown.len(), |(span, _)| span.start);
    for c in shown[from..typed_end].chars() {
        while text.get(at).is_some_and(|t| t.is_whitespace()) {
            at += 1;
        }
        if text.get(at) != Some(&c) {
            return false;
        }
        at += 1;
    }
    let Some(((span, size), rest)) = marks.split_first() else {
        return text[at..].iter().all(|c| c.is_whitespace());
    };
    loop {
        if let Some(end) = run_end(text, at, *size, weight)
            && (shows_runs(shown, rest, span.end, text, end, weight)
                || (text.get(end) == Some(&SPLIT_SELECTOR)
                    && shows_runs(shown, rest, span.end, text, end + 1, weight)))
        {
            return true;
        }
        if !text.get(at).is_some_and(|c| c.is_whitespace()) {
            return false;
        }
        at += 1;
    }
}

/// Where the run of `text` from `start` ends whose characters add up to `size`.
fn run_end(text: &[char], start: usize, size: usize, weight: fn(char) -> usize) -> Option<usize> {
    let (mut total, mut end) = (0, start);
    while total < size {
        total += weight(*text.get(end)?);
        end += 1;
    }
    (size > 0 && total == size).then_some(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn console(text: &str) -> Pasted<'_> {
        Pasted {
            text,
            windows: true,
        }
    }

    fn rule(name: &str) -> &'static PasteRule {
        &crate::find(name).unwrap().unwrap().paste
    }

    #[test]
    fn a_guarded_marker_without_an_exact_size_needs_the_last_paste_write() {
        let megabytes: PasteRule = serde_json::from_value(serde_json::json!({
            "bracketed": true, "enter_ms": 0,
            "placeholders": [{"pattern": r"^\[Paste (\d+) MB\]$", "count": "megabytes", "spaced": true}]
        }))
        .unwrap();
        let single_line = "x".repeat(1234);
        let multiline = format!("Header\n{single_line}");
        let megabyte = "x".repeat(1_000_024);
        for (paste, marker, text, preview) in [
            (
                rule("claude"),
                "[Pasted text #1]",
                single_line.as_str(),
                false,
            ),
            (
                rule("claude"),
                "[Pasted text #1]",
                multiline.as_str(),
                false,
            ),
            (rule("grok"), "[Pasted: 1 KB]", single_line.as_str(), false),
            (rule("omp"), "📄 #1", multiline.as_str(), true),
            (&megabytes, "[Paste 1 MB]", megabyte.as_str(), false),
        ] {
            assert!(shows_single_placeholder(paste, marker, text, true, preview));
            assert!(!shows_single_placeholder(
                paste, marker, text, false, preview
            ));
            assert!(!shows_single_placeholder(
                paste,
                &format!("{marker}x"),
                text,
                true,
                preview,
            ));
            assert!(!shows_single_placeholder(
                paste,
                &format!("{marker} {marker}"),
                text,
                true,
                preview,
            ));
        }
        assert!(!shows_single_placeholder(
            rule("grok"),
            "[Pasted: 2 KB]",
            &single_line,
            true,
            false,
        ));
        assert!(shows_single_placeholder(
            rule("claude"),
            "[Pasted text #1 +1 lines]",
            &multiline,
            false,
            false,
        ));
        assert!(!shows_single_placeholder(
            rule("omp"),
            "📄 #1",
            &multiline,
            true,
            false,
        ));
        assert!(!is_own_draft(rule("omp"), "📄 #1", &multiline, None));
    }

    #[test]
    fn legacy_omp_paste_labels_use_their_sizes_without_previews() {
        // MSG-34, MSG-39. The old markers expose an exact line or character count.
        let omp = rule("omp");
        for (marker, text, wrong_text) in [
            (
                "[Paste #1, +2 lines]",
                "header\nbody",
                "header\nbody\nextra",
            ),
            ("[Paste #1, 6 chars]", "123456", "12345"),
        ] {
            assert!(is_own_draft(omp, marker, text, None));
            assert!(shows_single_placeholder(omp, marker, text, false, false));
            assert!(!shows_single_placeholder(
                omp, marker, wrong_text, true, false
            ));
        }
    }

    #[test]
    fn a_draft_is_its_message_s_own_when_it_shows_its_text_or_the_placeholder_for_its_size() {
        let fake = rule("fake");
        assert!(is_own_draft(fake, "hello there", "hello there", None));
        assert!(
            is_own_draft(fake, "hello\n  there", "hello there", None),
            "wrapped and indented rows show the same text"
        );
        assert!(
            !is_own_draft(fake, "hello there!", "hello there", None),
            "a person's addition makes it another draft"
        );
        assert!(is_own_draft(
            fake,
            "[Pasted text #3 +2 lines]",
            "a\nb\nc",
            None
        ));
        assert!(
            !is_own_draft(fake, "[Pasted text #3 +1 lines]", "a\nb\nc", None),
            "a paste of another size"
        );
        assert!(
            !is_own_draft(fake, "hold[Pasted text #3 +2 lines]", "a\nb\nc", None),
            "a person's text before the paste"
        );
        let scrolled = Some(HiddenRows { above: 3, below: 0 });
        assert!(
            is_own_draft(fake, "end of it", "the start\nand the end of it", scrolled),
            "only its end shows"
        );
        assert!(!is_own_draft(
            fake,
            "end of it",
            "the start\nand the end of it",
            Some(HiddenRows { above: 0, below: 1 })
        ));
    }

    #[test]
    fn an_old_split_paste_requires_its_visible_prefix_and_placeholder() {
        let claude = rule("claude");
        let prefix = "📨 Message ";
        let pasted = "m5 from command line\nhi";
        let draft = "📨 Message\n  [Pasted text #1 +1 lines]";
        assert!(is_legacy_split_paste(claude, draft, prefix, pasted));
        assert!(!is_legacy_split_paste(
            claude,
            "[Pasted text #1 +1 lines]",
            prefix,
            pasted
        ));
        assert!(!is_legacy_split_paste(
            claude,
            draft,
            prefix,
            "m5 from command line\nhi\nbye"
        ));
        assert!(!is_legacy_split_paste(
            claude,
            "📨 Message m5 from command line\nhi",
            prefix,
            pasted
        ));
        assert!(!is_own_draft(claude, draft, pasted, None));
    }

    #[test]
    fn a_placeholder_rule_alone_does_not_enable_legacy_split_pastes() {
        let fake = rule("fake");
        let prefix = "📨 Message ";
        let lines = "m1 from command line\nhi";
        assert!(is_own_draft(fake, "[Pasted text #1 +1 lines]", lines, None));
        assert!(!is_legacy_split_paste(
            fake,
            "📨 Message\n  [Pasted text #1 +1 lines]",
            prefix,
            lines
        ));
    }

    #[test]
    fn a_literal_draft_matches_its_canonically_equivalent_paste() {
        let pi = rule("pi");
        assert!(is_own_draft(pi, "h\u{e9}llo", "he\u{301}llo", None));
        assert!(is_own_draft(pi, "he\u{301}llo", "h\u{e9}llo", None));
        assert!(!is_own_draft(pi, "hello", "he\u{301}llo", None));
    }

    #[test]
    fn backspaces_use_the_established_editor_unit() {
        let pi = rule("pi");
        let code_point: PasteRule =
            serde_json::from_str(r#"{"backspace_unit":"code_point"}"#).unwrap();
        let unknown = PasteRule::default();
        assert_eq!(pi.after_backspace("e\u{301}"), Some(""));
        assert_eq!(code_point.after_backspace("e\u{301}"), Some("e"));
        assert_eq!(unknown.after_backspace("e\u{301}"), None);
        assert_eq!(unknown.after_backspace("x"), Some(""));
    }

    #[test]
    fn the_managed_editors_use_their_observed_backspace_boundaries() {
        let plain = "q\u{301}!";
        let thai = "\u{e01}\u{e48}!";
        for (cli, unit, thai_left) in [
            ("agy", BackspaceUnit::Grapheme, "\u{e01}\u{e48}"),
            ("claude", BackspaceUnit::Grapheme, "\u{e01}\u{e48}"),
            ("codex", BackspaceUnit::LegacyGrapheme, "\u{e01}\u{e48}"),
            ("muse", BackspaceUnit::Grapheme, "\u{e01}\u{e48}"),
            ("opencode", BackspaceUnit::Grapheme, "\u{e01}\u{e48}"),
            ("pi", BackspaceUnit::Grapheme, "\u{e01}\u{e48}"),
        ] {
            let paste = rule(cli);
            assert_eq!(paste.backspace_unit, Some(unit), "{cli}");
            assert_eq!(paste.after_backspace(plain), Some("q\u{301}"), "{cli}");
            assert_eq!(paste.after_backspace(thai), Some(thai_left), "{cli}");
        }
    }

    #[test]
    fn a_placeholder_counts_what_its_cli_counts() {
        let codex = rule("codex");
        assert!(is_own_draft(
            codex,
            "[Pasted Content 1004 chars]",
            &"x".repeat(1004),
            None
        ));
        assert!(
            is_own_draft(
                codex,
                "📨[Pasted Content 1004 chars]",
                &format!("📨{}", "x".repeat(1004)),
                None
            ),
            "after its first character"
        );
        let pi = rule("pi");
        assert!(
            is_own_draft(pi, "[paste #2 10 chars]", "a\tb\u{1}cdef", None),
            "a tab counts four, a control character none"
        );
        let agy = rule("agy");
        assert!(
            is_own_draft(agy, "[Pasted text #1 +3 lines]", "a\nb\nc", None),
            "every line, the first included"
        );
        let marker = "[Pasted text #12 4 chars]";
        assert!(is_own_draft(agy, marker, "a\r\n📨b", None));
        assert!(!is_own_draft(agy, marker, "a📨b", None));
        let claude = rule("claude");
        let marker = "[Pasted text #1]";
        let text = "x".repeat(1222);
        assert!(is_own_draft(claude, marker, &text, None));
        assert!(!is_own_draft(claude, marker, &(text + "\n"), None));
        let opencode = rule("opencode");
        let text = " \r\nfirst\r\nsecond\nthird\r\n ";
        assert!(is_own_draft(opencode, "[Pasted ~3 lines]", text, None));
        assert!(!is_own_draft(opencode, "[Pasted ~5 lines]", text, None));
        // MSG-34 adds the per-line wait even when the fixed wait is zero.
        assert_eq!(
            settle_time_with(agy, "a\nb\nc", None, Some(45)),
            Duration::from_millis(3 * 45)
        );
        assert_eq!(settle_time(rule("muse"), "a"), Duration::from_millis(120));
    }

    #[test]
    fn codex_paste_markers_allow_repeated_sizes_and_count_only_scalars() {
        let codex = rule("codex");
        // Codex 0.172.0 painted these labels after three equal-length pastes.
        let text = format!("🙂{}FWEND", "m".repeat(1200));
        for marker in [
            "[Pasted Content 1206 chars]",
            "[Pasted Content 1206 chars] #2",
            "[Pasted Content 1206 chars] #3",
        ] {
            assert!(is_own_draft(codex, marker, &text, None));
            assert!(shows_single_placeholder(codex, marker, &text, false, false));
        }
        assert!(!shows_single_placeholder(
            codex,
            "[Pasted Content 1206 chars] [Pasted Content 1206 chars] #2",
            &text,
            false,
            false,
        ));
        assert!(!shows_single_placeholder(
            codex,
            "[Pasted Content 1207 chars] #2",
            &text,
            false,
            false,
        ));
        assert!(!shows_single_placeholder(
            codex,
            "[Pasted Content 1206 chars] #1",
            &text,
            false,
            false,
        ));
    }

    #[test]
    fn grok_paste_sizes_follow_the_composers_line_endings() {
        let grok = rule("grok");
        let fits = |marker, text| shows_paste_placeholder(grok, marker, text);
        let fits_guarded = |marker, text, untouched_paste| {
            shows_single_placeholder(grok, marker, text, untouched_paste, false)
        };
        // Grok Build 2.0.9 painted these labels for these terminal pastes.
        let trailing_blank = "a\nb\nc\n\n";
        assert!(fits("[Pasted: 4 lines]", trailing_blank));
        assert!(!fits("[Pasted: 3 lines]", trailing_blank));
        let mixed = "a\r\nb\rc\u{2028}d\u{2029}\n";
        assert!(fits("[Pasted: 5 lines]", mixed));
        assert!(!fits("[Pasted: 4 lines]", mixed));
        assert!(fits_guarded("[Pasted: 5 lines]", mixed, false));
        assert!(!fits_guarded("[Pasted: 4 lines]", mixed, false));

        let prefix = "é".repeat(5498);
        let crlf = format!("{prefix}\r\nzz");
        assert!(fits("[Pasted: 10 KB]", &crlf));
        assert!(!fits("[Pasted: 11 KB]", &crlf));
        assert!(fits_guarded("[Pasted: 10 KB]", &crlf, true));
        assert!(!fits_guarded("[Pasted: 10 KB]", &crlf, false));
        let next_crlf = format!("{prefix}\r\nzzz");
        assert!(fits("[Pasted: 11 KB]", &next_crlf));
        let lf = format!("{prefix}é\nz");
        assert!(fits("[Pasted: 11 KB]", &lf));
        let separators = format!("{prefix}\u{2028}\u{2029}z");
        assert!(fits("[Pasted: 10 KB]", &separators));
        assert!(!fits("[Pasted: 11 KB]", &separators));
    }

    #[test]
    fn devin_single_line_paste_markers_count_utf8_bytes() {
        let devin = rule("devin");
        // Source-derived sample, pending native capture and CI package replay.
        let text = "é".repeat(2501);
        let marker = "[Pasted text #1 (5002 chars)]";
        assert!(is_own_draft(devin, marker, &text, None));
        assert!(shows_single_placeholder(devin, marker, &text, false, false));
        assert!(!shows_single_placeholder(
            devin,
            "[Pasted text #1 (2501 chars)]",
            &text,
            false,
            false,
        ));
    }

    #[test]
    fn muse_placeholder_counts_tabs_as_four_unicode_scalars() {
        let muse = rule("muse");
        let text = "first\tline\t🧪\r\nlast ";
        let marker = "[Pasted Content 24 chars]";
        assert!(shows_paste_placeholder(muse, marker, text));
        assert!(shows_paste_placeholder(
            muse,
            &format!("📨{marker}"),
            &format!("📨{text}"),
        ));
        for size in [18, 22, 25] {
            assert!(!shows_paste_placeholder(
                muse,
                &format!("[Pasted Content {size} chars]"),
                text,
            ));
        }
        // MSG-34. Muse can fold all but the final space and take that space as a typed key, which
        // no screen shows, so a count without it still stands for the message.
        assert!(shows_paste_placeholder(
            muse,
            "[Pasted Content 23 chars]",
            text
        ));
    }

    #[test]
    fn a_paste_s_placeholder_gives_back_its_text_for_each_cli() {
        let text = "first\nsecond\nthird";
        let cases = [
            ("claude", "[Pasted text #1 +2 lines]"),
            ("agy", "[Pasted text #1 +3 lines]"),
            ("muse", "[Pasted Content 18 chars]"),
            ("codex", "[Pasted Content 18 chars]"),
            ("opencode", "[Pasted ~3 lines]"),
            ("pi", "[paste #1 +3 lines]"),
        ];
        let given = |cli: &str, draft: &str, texts: &[&str]| {
            with_paste_text(
                rule(cli),
                draft,
                &texts
                    .iter()
                    .map(|text| text.to_string())
                    .collect::<Vec<_>>(),
            )
        };
        for (cli, placeholder) in cases {
            assert_eq!(
                given(cli, &format!("look at {placeholder} please"), &[text]),
                format!("look at {text} please"),
                "{cli}"
            );
            assert_eq!(
                given(cli, placeholder, &["another\npaste"]),
                placeholder,
                "{cli}: a paste of another size"
            );
        }
        let first = format!("é{}", "x".repeat(1003));
        assert_eq!(
            given("codex", "é[Pasted Content 1003 chars]", &[&first]),
            first,
            "after its first character"
        );
        assert_eq!(
            given("fake", "no placeholder here", &[text]),
            "no placeholder here"
        );
    }

    #[test]
    fn pastes_of_a_size_take_its_placeholders_in_order_where_as_many_show() {
        let texts = |texts: &[&str]| {
            texts
                .iter()
                .map(|text| text.to_string())
                .collect::<Vec<_>>()
        };
        let claude = rule("claude");
        let same = "[Pasted text #1 +1 lines] and [Pasted text #2 +1 lines]";
        assert_eq!(
            with_paste_text(claude, same, &texts(&["a\nb", "c\nd"])),
            "a\nb and c\nd"
        );
        // The person pasted the longer one after the shorter, but before it in the draft.
        let moved = "[Pasted text #2 +2 lines] then [Pasted text #1 +1 lines]";
        assert_eq!(
            with_paste_text(claude, moved, &texts(&["a\nb", "c\nd\ne"])),
            "c\nd\ne then a\nb"
        );
        // A paste's own text that looks like a placeholder is not taken for the next paste's.
        assert_eq!(
            with_paste_text(
                claude,
                same,
                &texts(&["[Pasted text #9 +1 lines]\nx", "y\nz"])
            ),
            "[Pasted text #9 +1 lines]\nx and y\nz"
        );
        // One paste that fits two placeholders, or two pastes that fit one: which went where is
        // not known, so the placeholders stay.
        assert_eq!(with_paste_text(claude, same, &texts(&["c\nd"])), same);
        let one = "[Pasted text #2 +1 lines] explain";
        assert_eq!(with_paste_text(claude, one, &texts(&["a\nb", "c\nd"])), one);
        // Claude Code shows a long paste of one line as a placeholder with no size, and a short one
        // as its text. In the first seven drafts the short paste shows as itself, as rows draw it,
        // and the long one takes the placeholder: in either order, with a space, a tab or a
        // no-break space at the short one's end that the row does not draw, also before another
        // row, where the row wraps inside it, and right after the placeholder. In the next two the
        // short paste's text shows only with other text where its space would be, or only inside
        // the placeholder, so it may be behind the placeholder, which stays. A paste of only
        // whitespace takes no placeholder, beside a long paste or alone.
        let long = "word00 lorem ipsum ".repeat(64);
        let cases: [(&str, &[&str], String); 11] = [
            (
                "[Pasted text #1] in src/main.rs",
                &[&long, "src/main.rs"],
                format!("{long} in src/main.rs"),
            ),
            (
                "src/main.rs: [Pasted text #1]",
                &["src/main.rs", &long],
                format!("src/main.rs: {long}"),
            ),
            (
                "[Pasted text #1] in src/main.rs",
                &[&long, "src/main.rs "],
                format!("{long} in src/main.rs"),
            ),
            (
                "[Pasted text #1] in src/main.rs",
                &[&long, "src/main.rs\t"],
                format!("{long} in src/main.rs"),
            ),
            (
                "[Pasted text #1] in src/main.rs\nplease",
                &[&long, "src/main.rs\u{a0}"],
                format!("{long} in src/main.rs\nplease"),
            ),
            (
                "[Pasted text #1] in src/module\n/name.rs",
                &[&long, "src/module/name.rs"],
                format!("{long} in src/module\n/name.rs"),
            ),
            ("[Pasted text #1]]]", &[&long, "]]"], format!("{long}]]")),
            (
                "[Pasted text #1] src2",
                &[&long, "src "],
                "[Pasted text #1] src2".to_string(),
            ),
            (
                "[Pasted text #1]",
                &[&long, "Pasted"],
                "[Pasted text #1]".to_string(),
            ),
            (
                "[Pasted text #1] explain",
                &[&long, " "],
                format!("{long} explain"),
            ),
            (
                "[Pasted text #1] explain",
                &[" "],
                "[Pasted text #1] explain".to_string(),
            ),
        ];
        let wrong: Vec<_> = cases
            .iter()
            .enumerate()
            .filter_map(|(case, (draft, pasted, given))| {
                let text = with_paste_text(claude, draft, &texts(pasted));
                (text != *given).then(|| (case, text.chars().take(40).collect::<String>()))
            })
            .collect();
        assert!(wrong.is_empty(), "{wrong:?}");
        // A paste of another size is still given back.
        let mixed = "[Pasted text #1 +1 lines] [Pasted text #2 +1 lines] [Pasted text #3 +2 lines]";
        assert_eq!(
            with_paste_text(claude, mixed, &texts(&["a\nb", "c\nd\ne"])),
            "[Pasted text #1 +1 lines] [Pasted text #2 +1 lines] c\nd\ne"
        );
        // Grok Build's rule fits a paste of over 10,000 bytes to a KB placeholder, and one of five
        // lines also to a lines placeholder. The test uses a KB placeholder for the large
        // five-line paste; no recording shows which placeholder Grok Build uses for it. Pastes
        // that show in the order they came take their placeholders in turn, also beside two of
        // one size. Out of that order,
        // which went where is not known: the same draft and pastes also show when the lines
        // placeholder is a paste that went with an earlier Enter the CLI ignored, and the person
        // then pasted the large text and a short one they deleted. The placeholders stay.
        let grok = rule("grok");
        let lines = "a1\na2\na3\na4\na5";
        let large = format!("b1\nb2\nb3\nb4\nb5{}", "x".repeat(10_186));
        let wide = "n".repeat(10_200);
        let two = "[Pasted: 5 lines] and [Pasted: 10 KB]";
        let three = format!("{two} and [Pasted: 10 KB]");
        let cases: [(&str, &[&str], String); 4] = [
            (two, &[lines, &large], format!("{lines} and {large}")),
            (
                "[Pasted: 10 KB] and [Pasted: 5 lines]",
                &[&large, lines],
                format!("{large} and {lines}"),
            ),
            (
                &three,
                &[lines, &large, &wide],
                format!("{lines} and {large} and {wide}"),
            ),
            (two, &[&large, lines], two.to_string()),
        ];
        let wrong: Vec<_> = cases
            .into_iter()
            .enumerate()
            .filter_map(|(case, (draft, pasted, given))| {
                let text = with_paste_text(grok, draft, &texts(pasted));
                (text != given).then(|| (case, text.chars().take(60).collect::<String>()))
            })
            .collect();
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    #[test]
    fn a_draft_shows_the_whole_of_a_text_it_holds_among_others() {
        let text = "the start\nand the end";
        assert!(shows_whole(text, text, None));
        assert!(shows_whole(
            "the start\n  and the end, typed on",
            text,
            None
        ));
        assert!(!shows_whole("the start and the", text, None));
        assert!(!shows_whole("[Pasted text #1 +1 lines]", text, None));
        let scrolled = Some(HiddenRows { above: 1, below: 0 });
        assert!(!shows_whole(text, text, scrolled));
    }

    #[test]
    fn the_same_draft_keeps_its_paste_number() {
        assert!(is_same_draft(
            "[Pasted text #3 +2 lines]",
            "[Pasted text #3 +2 lines]",
            "a\nb\nc",
            None
        ));
        assert!(
            !is_same_draft(
                "[Pasted text #4 +2 lines]",
                "[Pasted text #3 +2 lines]",
                "a\nb\nc",
                None
            ),
            "a later paste of its size"
        );
        assert!(
            is_same_draft("hello", "[Pasted text #3 +0 lines]", "hello", None),
            "its text itself"
        );
    }

    /// MSG-34: without paint, only a placeholder whose number counts characters tells that the CLI
    /// took the whole paste. Grok Build's count of lines does not.
    #[test]
    fn msg_34_only_a_count_of_characters_shows_a_counted_placeholder() {
        let text = "one\ntwo ";
        assert!(shows_counted_placeholder(
            rule("codex"),
            "[Pasted Content 8 chars]",
            text
        ));
        assert!(!shows_counted_placeholder(
            rule("codex"),
            "[Pasted Content 6 chars]",
            text
        ));
        assert!(shows_paste_placeholder(
            rule("grok"),
            "[Pasted: 2 lines]",
            text
        ));
        assert!(!shows_counted_placeholder(
            rule("grok"),
            "[Pasted: 2 lines]",
            text
        ));
    }

    /// MSG-34. Without paint, typed text and placeholders show the whole paste only where each
    /// typed character is the paste's next one and each number counts its run exactly.
    #[test]
    fn msg_34_a_counted_placeholder_can_stand_among_typed_text() {
        let text = "hello world ";
        let cases = [
            ("[Pasted Content 12 chars]", true),
            ("hel[Pasted Content 9 chars]", true),
            ("[Pasted Content 8 chars]rld", true),
            ("hel[Pasted Content 7 chars]", false),
            ("hel[Pasted Content 10 chars]", false),
            ("hex[Pasted Content 9 chars]", false),
            ("[Pasted Content 8 chars]rl", false),
        ];
        for (draft, shown) in cases {
            assert_eq!(
                shows_counted_placeholder(rule("codex"), draft, text),
                shown,
                "{draft}"
            );
        }
    }

    /// MSG-34: the one U+FE0F right after a placeholder's run need not show, read forwards over a
    /// whole draft and backwards over a scrolled one. Nothing else may be missing.
    #[test]
    fn msg_34_a_selector_a_fold_split_from_its_emoji_need_not_show() {
        let rule = crate::find("codex").unwrap().unwrap();
        let codex = &rule.paste;
        let above = Some(HiddenRows { above: 1, below: 0 });
        let (first, rest) = ("alpha beta \u{2708}", "gamma delta");
        let text = format!("{first}\u{fe0f}\n\n{rest}");
        let folded = |count: usize| format!("[Pasted Content {count} chars]");
        let run = first.chars().count();
        // The run ends before the selector, and typed text or another placeholder follows.
        let typed = format!("{}\n\n{rest}", folded(run));
        assert!(shows_paste_placeholder(codex, &typed, &text));
        let two = format!("{}\n\n{}", folded(run), folded(rest.len()));
        assert!(shows_paste_placeholder(codex, &two, &text));
        // A run one character short of the emoji leaves more than the selector out, and no glyph
        // after the selector may be missing.
        for wrong in [
            format!("{}\n\n{rest}", folded(run - 1)),
            format!("{}\n\n{}", folded(run), &rest[1..]),
        ] {
            assert!(!shows_paste_placeholder(codex, &wrong, &text), "{wrong:?}");
        }
        // Scrolled, the draft starts inside the message and reads backwards to the same selector.
        let long = format!("start of the message.{text}");
        let scrolled = format!("message.{typed}");
        assert!(shows_folded_end(codex, &scrolled, long.as_str(), above));
        let short = format!("message.{}\n\n{rest}", folded(run - 1));
        assert!(!shows_folded_end(codex, &short, long.as_str(), above));
    }

    /// MSG-34: a message can end in an emoji and its U+FE0F, and the fold of its last run can stop
    /// at the emoji. The selector then shows nowhere, with nothing after it.
    #[test]
    fn msg_34_a_selector_split_off_at_the_very_end_still_ends_the_paste() {
        let codex = &crate::find("codex").unwrap().unwrap().paste;
        let above = Some(HiddenRows { above: 1, below: 0 });
        let run = "alpha beta \u{2601}";
        let folded = format!("message.[Pasted Content {} chars]", run.chars().count());
        for end in ["\u{fe0f}", "\u{fe0f} "] {
            let text = format!("start of the message.{run}{end}");
            assert!(
                shows_folded_end(codex, &folded, text.as_str(), above),
                "{end:?}"
            );
        }
        // More after the selector is not shown, so the draft does not end the message.
        let more = format!("start of the message.{run}\u{fe0f} and more");
        assert!(!shows_folded_end(codex, &folded, more.as_str(), above));
    }

    /// MSG-55: the input's top edge can cut the marker a long draft begins with, also where the
    /// glyphs read from its end start inside what is left of that marker.
    #[test]
    fn msg_55_a_cut_marker_hides_no_progress_where_the_read_tail_starts_inside_it() {
        let codex = &crate::find("codex").unwrap().unwrap().paste;
        let text = format!("{}bravo charlie delta echo", "a".repeat(3633));
        for typed in [
            "bravo charlie",
            "bravo charlie delta",
            "bravo charlie delta echo",
        ] {
            let draft = format!("Content 3633 chars]{typed}");
            let through = text.find(typed).unwrap() + typed.len();
            assert_eq!(
                shown_through(codex, &draft, &text, true),
                Some(through),
                "{typed}"
            );
        }
    }

    /// MSG-34. Codex folds each run of keys it takes at once into `[Pasted Content N chars]` and
    /// shows the rest as typed, so a message typed with pauses shows its start, a placeholder, and
    /// perhaps typed text and another placeholder. Each number must count its run exactly.
    #[test]
    fn a_placeholder_among_typed_text_stands_for_the_run_it_counts() {
        let codex = rule("codex");
        let body: String = (1..=80)
            .map(|n| {
                format!(
                    "    step_{n:03}: value {} -> {}\n",
                    n * 37 % 101,
                    n * 53 % 97
                )
            })
            .collect();
        let text = format!("📨 Message m7 from command line\n\n```text\n{body}```\nDone.");
        let chars: Vec<char> = text.chars().collect();
        let len = chars.len();
        let typed = |range: Range<usize>| chars[range].iter().collect::<String>();
        // A box wraps and indents typed text as it likes.
        let wrapped = |range: Range<usize>| {
            let typed: Vec<char> = typed(range).chars().collect();
            typed
                .chunks(50)
                .map(|row| row.iter().collect::<String>())
                .collect::<Vec<_>>()
                .join("\n  ")
        };
        let marker = |size: usize| format!("[Pasted Content {size} chars]");
        // Splits between two characters that show, so that no whitespace can take up a count
        // that is one off.
        let split = |from: usize| {
            (from..len)
                .find(|&at| !chars[at - 1].is_whitespace() && !chars[at].is_whitespace())
                .unwrap()
        };
        let (a, b, c, d) = (split(300), split(1800), split(1900), split(700));
        let own = [
            format!("{}{}", typed(0..1), marker(len - 1)),
            format!("{}{}", wrapped(0..d), marker(len - d)),
            format!(
                "{}{}{}{}",
                typed(0..a),
                marker(b - a),
                wrapped(b..c),
                marker(len - c)
            ),
            format!(
                "{}{}{}",
                typed(0..1),
                marker(len - 41),
                typed(len - 40..len)
            ),
        ];
        fn start(shown: &str) -> String {
            shown.chars().take(30).collect()
        }
        for shown in &own {
            assert!(
                shows_paste_placeholder(codex, shown, &text),
                "{}",
                start(shown)
            );
            assert!(is_own_draft(codex, shown, &text, None), "{}", start(shown));
        }
        let other = [
            format!("{}{}", typed(0..d), marker(len - d + 1)),
            format!("{}{}", typed(0..d), marker(len - d - 1)),
            format!(
                "{}{}{}{}",
                typed(0..a),
                marker(b - a + 1),
                typed(b..c),
                marker(len - c)
            ),
            format!("{}§{}", typed(0..d - 1), marker(len - d)),
            format!("{}{}", typed(1..d), marker(len - d)),
        ];
        for shown in &other {
            assert!(
                !shows_paste_placeholder(codex, shown, &text),
                "{}",
                start(shown)
            );
            assert!(!is_own_draft(codex, shown, &text, None), "{}", start(shown));
        }

        // Only the message tells a placeholder among text from text that names one.
        assert!(is_paste_placeholder(codex, &own[0]));
        assert!(!is_paste_placeholder(codex, &own[1]));
        let naming = "Codex showed [Pasted Content 2567 chars] and stopped";
        assert!(!is_paste_placeholder(codex, naming));
        assert!(is_own_draft(codex, naming, naming, None));

        // A draft a person submits gives the folded message back.
        let submitted = format!("note {}", own[1]);
        assert_eq!(
            with_paste_text(codex, &submitted, std::slice::from_ref(&text)),
            format!("note {text}")
        );
        assert_eq!(
            with_paste_text(codex, &own[3], std::slice::from_ref(&text)),
            text
        );

        // Muse Code counts each tab as four.
        let muse = rule("muse");
        let tabbed = format!("📨 Message m8\n\n{}", "\tcolumn\tvalue\n".repeat(120));
        let rest: Vec<char> = tabbed.chars().skip(1).collect();
        let tabs = rest
            .iter()
            .map(|&c| if c == '\t' { 4 } else { 1 })
            .sum::<usize>();
        assert!(shows_paste_placeholder(
            muse,
            &format!("📨{}", marker(tabs)),
            &tabbed
        ));
        assert!(!shows_paste_placeholder(
            muse,
            &format!("📨{}", marker(rest.len())),
            &tabbed
        ));
    }

    /// MSG-34: a scrolled draft ignores whitespace, so the fold after a blank line draws as a fold
    /// two characters earlier would. On a Windows console the blank row tells them apart.
    #[test]
    fn msg_34_a_blank_row_above_a_placeholder_tells_the_end_from_an_earlier_point() {
        let codex = rule("codex");
        let run = "x".repeat(20);
        let marker = "[Pasted Content 20 chars]";
        let above = Some(HiddenRows { above: 1, below: 0 });
        let text = format!("start of it, the last line.\n\n{run}");
        let draft = format!("the last line.\n\n{marker}");
        assert!(shows_folded_end(codex, &draft, console(&text), above));
        assert!(!shows_folded_end(codex, &draft, &text, above));
        // Without a blank row, with more of them than the text has, or with one line break only.
        for rows in ["\n", "\n\n\n"] {
            let draft = format!("the last line.{rows}{marker}");
            assert!(
                !shows_folded_end(codex, &draft, console(&text), above),
                "{rows:?}"
            );
        }
        let text = format!("start of it, the last line.\n{run}");
        assert!(!shows_folded_end(codex, &draft, console(&text), above));
        // The blank row stands above the first placeholder as well, and typed text follows.
        let text = format!("start of it, the last line.\n\n{run}and the end");
        let draft = format!("the last line.\n\n{marker}and the end");
        assert!(shows_folded_end(codex, &draft, console(&text), above));
    }
}
