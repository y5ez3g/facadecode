//! What a CLI's screen shows of its state, for the CLIs whose own reports leave it out. OpenCode
//! reports a turn whose model call failed as a turn that ended, so its screen gives the error;
//! Codex reports `working` while commands it started in the background run on after its turn, so
//! its screen says when the turn ended; some Muse Code builds send no reports, so its screen is
//! read until it reports.
//!
//! Each reader knows only the layout its CLI was recorded drawing, and works on logical lines:
//! rows joined by a soft wrap count as one line, rows a line break separates never do. A line that
//! began above the screen, and text in the input, are never evidence.

use std::ops::Range;

use facade_screen::{BlockKind, ScreenView, VisibleCell};
use unicode_width::UnicodeWidthStr;

pub(crate) mod data;
use crate::dialogs::{Dialogs, row_texts};
use crate::{Pattern, Rule};
use data::{BackgroundCorrection, ComposerStatus, FrameTranscript, StateRule, TurnError};

/// What a CLI's screen shows it doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScreenState {
    Working,
    Idle,
    /// Waiting for the person.
    Blocked(BlockKind),
    /// Its last turn failed, with the CLI's own words.
    Error(String),
}

/// Stands for the count in a background correction's footer.
pub(crate) const COUNT: &str = "${count}";
/// Stands for a plural's ending in a background correction's footer: `s`, or nothing for one.
pub(crate) const PLURAL: &str = "${s}";

/// Reads `rule`'s screen evidence of the CLI's state from `view`. None when the rule has no screen
/// evidence, or the screen shows nothing that evidence recognizes.
pub fn read_state(rule: &Rule, view: &ScreenView) -> Option<ScreenState> {
    let state = rule.status.as_ref()?;
    // The rows are the ones from before the update the CLI is drawing.
    if matches!(state, StateRule::Composer(_)) && view.synchronized_update {
        return None;
    }
    shown_state(rule, state, view)
}

/// MSG-30. What the person is asked for where `rule`'s state evidence reads the frame as blocked.
/// Like every wait it is read from the rows that show, also while an update holds the next ones.
pub(crate) fn read_block(rule: &Rule, view: &ScreenView) -> Option<BlockKind> {
    let state = rule.status.as_ref()?;
    match shown_state(rule, state, view)? {
        ScreenState::Blocked(kind) => Some(kind),
        ScreenState::Working | ScreenState::Idle | ScreenState::Error(_) => None,
    }
}

fn shown_state(rule: &Rule, state: &StateRule, view: &ScreenView) -> Option<ScreenState> {
    match state {
        StateRule::Composer(status) => composer_state(view, status, &rule.dialogs),
        StateRule::TurnError(turn) => failed_turn(&Page::of(view), turn),
        StateRule::BackgroundCorrection(correction) => finished_turn(&Page::of(view), correction),
        StateRule::FrameTranscript(transcript) => {
            let page = Page::of(view);
            match transcript_rows(&page, transcript, true) {
                Some((upper, _)) => over_frame(&page, upper, transcript),
                None => instead_of_frame(&page, transcript),
            }
        }
        _ => None,
    }
}

/// MSG-28. Returns `true` if the screen shows that the CLI is still downloading a tool listed in
/// its rule, regardless of the state the CLI reports.
pub fn still_starting(rule: &Rule, view: &ScreenView) -> bool {
    if rule.provisioning.is_empty() {
        return false;
    }
    let page = Page::of(view);
    // The CLI draws the notice dim, so an answer that quotes it is none. A terminal without dim
    // text cannot tell them apart.
    let shows_dim = page.lines.iter().any(|line| line.dim);
    rule.provisioning.iter().any(|tool| {
        // The notices stay in the conversation: the last one for the tool counts.
        (0..page.len()).rev().find_map(|at| {
            if [&tool.installed, &tool.failed]
                .iter()
                .any(|words| notice(&page, at, words))
            {
                return Some(false);
            }
            let starts = notice(&page, at, &tool.downloading) && (page.lines[at].dim || !shows_dim);
            starts.then_some(true)
        }) == Some(true)
    })
}

/// Checks whether a notice beginning with `words` starts on line `at`. The CLI indents each line of
/// the notice by one space, including continuation lines.
fn notice(page: &Page, at: usize, words: &str) -> bool {
    let mut rest = words;
    for line in at..page.len() {
        let row = page.text(line).strip_prefix(' ');
        let Some(row) = row.filter(|row| !row.is_empty() && !row.starts_with(' ')) else {
            return false;
        };
        if row.starts_with(rest) {
            return true;
        }
        match rest.strip_prefix(row) {
            Some(more) if page.lines[line].dim == page.lines[at].dim => rest = more.trim_start(),
            _ => return false,
        }
    }
    false
}

/// MSG-48. The state that the screen shows around the message input. A working line counts on the
/// input's edge, as in the hint of an empty input, or above it. Sign-in and approval screens take
/// its place, so their cues count only where no input shows.
fn composer_state(
    view: &ScreenView,
    status: &ComposerStatus,
    dialogs: &Dialogs,
) -> Option<ScreenState> {
    let page = Page::of(view);
    let texts = || page.lines.iter().map(|line| line.text.as_str());
    let shows = |lines: Range<usize>, patterns: &[Pattern]| {
        lines.filter(|&at| page.whole(at)).any(|at| {
            patterns
                .iter()
                .any(|pattern| pattern.is_match(page.text(at)))
        })
    };
    let starting = (status.starting.as_ref())
        .is_some_and(|starting| texts().any(|text| starting.is_match(text)));
    let asks = |patterns: &[Pattern]| {
        (0..page.len()).filter(|&at| page.whole(at)).any(|at| {
            patterns
                .iter()
                .any(|pattern| page.matched(pattern, at).is_some())
        })
    };
    let edge = input_edge(&page, status.framed).filter(|&edge| {
        !starting
            && dialogs
                .on_screen(view, &row_texts(view))
                .is_none_or(|control| control < page.lines[edge].row)
    });
    match edge {
        Some(edge) if shows(0..edge + 1, &status.working) => Some(ScreenState::Working),
        Some(_) => Some(ScreenState::Idle),
        None if asks(&status.authentication) => Some(ScreenState::Blocked(BlockKind::Auth)),
        None if asks(&status.permission) => Some(ScreenState::Blocked(BlockKind::Permission)),
        None => None,
    }
}

/// MSG-48. Returns the index of the logical line that marks the input. One frame is enough, even
/// before anyone types. For framed inputs, uses the lowest line that contains only a frame border.
/// Otherwise, looks for a prompt sign to the left of the cursor column, starting on the cursor's
/// line and working up through any continuation lines. The CLI may hide the cursor or leave it on
/// the lower border while drawing the input.
pub(crate) fn input_edge(page: &Page, framed: bool) -> Option<usize> {
    if framed {
        return page.climb(page.len().checked_sub(1), |at| !page.frame_edge(at));
    }
    let (line, column) = page.cursor?;
    let prompt = |at: usize| page.prompt_sign(at).is_some_and(|sign| sign < column);
    let goes_on = |at: usize| page.blank(at) || page.indented(at) || page.frame_edge(at);
    page.climb(Some(line), |at| !prompt(at) && goes_on(at))
        .filter(|&at| prompt(at))
}

/// `turn_error`: the last turn's error, at the end of the conversation over the input box. Its
/// words run from the line that begins the error down to the line just over the turn's summary,
/// with no blank line in between.
fn failed_turn(page: &Page, turn: &TurnError) -> Option<ScreenState> {
    let border = [turn.corner.as_str(), turn.edge.as_str()].concat();
    let leads_with = |at: usize, start: &str| page.text(at).trim_start().starts_with(start);
    let box_bottom = (0..page.len()).rfind(|&at| leads_with(at, &border))?;
    let box_top = page.climb(box_bottom.checked_sub(1), |at| leads_with(at, &turn.bar))?;
    let summary = page.climb(Some(box_top), |at| page.blank(at))?;
    if !turn.summary.is_match(page.text(summary)) {
        return None;
    }
    let end = page.climb(summary.checked_sub(1), |at| page.blank(at))?;
    let begin = (0..=end)
        .rev()
        .take_while(|&at| !page.blank(at))
        .find(|&at| turn.error.is_match(page.text(at)))?;
    if !page.whole(begin) {
        return None;
    }
    let opening = turn.error.captures(page.text(begin))?.get(1)?.as_str();
    let mut words = vec![opening];
    words.extend((begin + 1..=end).map(|at| page.text(at).trim()));
    Some(ScreenState::Error(words.join(" ")))
}

/// `background_correction`: idle when, from the bottom up, the screen has the model line (under
/// it at most its hints), a blank line, the input, the dim count of commands still running in the
/// background drawn just as the CLI draws it, and over that the dim summary of a finished turn.
fn finished_turn(page: &Page, correction: &BackgroundCorrection) -> Option<ScreenState> {
    let blank = |at: usize| page.blank(at);
    let bottom = page.climb(page.len().checked_sub(1), blank)?;
    let model = match correction.hints.is_match(page.text(bottom)) {
        true => bottom.checked_sub(1)?,
        false => bottom,
    };
    let spaced = model >= 2 && page.blank(model - 1);
    if !spaced || !correction.model_line.is_match(page.text(model)) {
        return None;
    }
    let prompt = page.climb(Some(model - 2), |at| blank(at) || page.indented(at))?;
    if !is_prompt(page.text(prompt), &correction.prompt, " ") {
        return None;
    }
    let footer = page.climb(prompt.checked_sub(1), blank)?;
    let shown = page.text(footer);
    let count = correction.background.captures(shown)?.get(1)?.as_str();
    if !page.lines[footer].dim || !is_drawn_footer(&correction.footer, count, shown, page.width) {
        return None;
    }
    let summary = page
        .climb(footer.checked_sub(1), blank)
        .filter(|&at| page.whole(at))?;
    let worked = page.lines[summary].dim && correction.worked.is_match(page.text(summary));
    worked.then_some(ScreenState::Idle)
}

/// Whether `shown` is the footer `template` with `count` filled in, whole or cut off at the
/// screen's right edge.
fn is_drawn_footer(template: &str, count: &str, shown: &str, width: usize) -> bool {
    let ending = if count == "1" { "" } else { "s" };
    let full = template.replace(COUNT, count).replace(PLURAL, ending);
    let cut: String = full.chars().take(width).collect();
    shown == full || shown == cut.trim_end()
}

impl FrameTranscript {
    /// MSG-48. An answer can redraw the prompt before the model footer.
    pub fn answer_rows(&self, view: &ScreenView) -> Option<[usize; 3]> {
        let (upper, lower) = transcript_rows(&Page::of(view), self, false)?;
        let mut rows = (0..view.rows.len()).filter(|&i| i == 0 || !view.continues[i]);
        Some([rows.nth(upper)?, rows.next()?, rows.nth(lower - upper - 2)?])
    }
}

/// The upper rule of a whole input frame. A frame is, from the bottom up: its footer, the only line
/// with text under it; its lower rule; blank or indented lines; its prompt line; its upper rule.
fn transcript_rows(
    page: &Page,
    transcript: &FrameTranscript,
    need_footer: bool,
) -> Option<(usize, usize)> {
    for lower in (2..page.len()).rev() {
        if !transcript.lower.is_match(page.text(lower)) {
            continue;
        }
        let under: Vec<&str> = (lower + 1..page.len())
            .filter(|&at| !page.blank(at))
            .map(|at| page.text(at))
            .collect();
        let footed = matches!(under.as_slice(), [footer] if transcript.footer.is_match(footer));
        let Some(prompt) = (1..lower).rfind(|&at| !page.blank(at) && !page.indented(at)) else {
            continue;
        };
        let upper = prompt - 1;
        if (!need_footer || footed)
            && is_prompt(page.text(prompt), &transcript.prompt, &transcript.gap)
            && transcript.upper.is_match(page.text(upper))
        {
            return Some((upper, lower));
        }
    }
    None
}

/// `frame_transcript` over a whole frame whose upper rule is line `upper`. Working while the
/// working line stands over it, with at most the rows hung under it, a usage warning and queued
/// input between; idle under the CLI's header, a question it answered, the last line of an earlier
/// conversation, or an answer whose start scrolled above the screen.
fn over_frame(page: &Page, upper: usize, transcript: &FrameTranscript) -> Option<ScreenState> {
    // A usage warning wider than the screen goes on over as many rows as the CLI wrapped it onto:
    // under its first line, each line that holds the rest of the line over it. Queued input may
    // stand right under the warning and is never part of it.
    let warning = |at: usize| {
        let mut line = at;
        while !transcript.usage.is_match(page.text(line)) {
            if transcript.queued.is_match(page.text(line)) || !page.wraps_on(line) {
                return false;
            }
            line -= 1;
        }
        true
    };
    let passable = |at: usize| page.blank(at) || warning(at);
    let mut nearest = page.climb(upper.checked_sub(1), passable);
    let queue = page.climb(nearest, |at| {
        page.indented(at) || page.text(at).starts_with(&transcript.queue_continuation)
    });
    let queued = matches!(queue, Some(at) if transcript.queued.is_match(page.text(at)));
    if queued {
        nearest = page.climb(queue.and_then(|at| at.checked_sub(1)), passable);
    }
    let nearest = nearest.filter(|&at| page.whole(at))?;
    let answer = |at: usize| page.lines[at].bold && page.text(at).starts_with(&transcript.answer);
    // A working line with its mark squeezed out fills its row to the screen's right edge.
    let squeezed = |at: usize| {
        let pattern = transcript.squeezed_working.as_ref();
        pattern.is_some_and(|pattern| pattern.is_match(page.text(at)))
            && page.lines[at].end >= page.width
    };
    let working =
        |at: usize| (transcript.working.is_match(page.text(at)) || squeezed(at)) && !answer(at);
    // Right under its working line, the CLI can hang indented rows, as the summary of what it is
    // thinking about, or a detail row that starts as the rest of queued input does, with indented
    // rows under it: a hook that runs, a running command's hint, or the start of its output.
    let over_hung = page
        .climb(Some(nearest), |at| page.indented(at))
        .and_then(|at| {
            let detail = page.text(at).starts_with(&transcript.queue_continuation);
            at.checked_sub(usize::from(detail))
        });
    if over_hung.is_some_and(|at| page.whole(at) && working(at)) {
        return Some(ScreenState::Working);
    }
    if queued {
        return None;
    }
    let text = page.text(nearest);
    let resting = [&transcript.header, &transcript.trust]
        .into_iter()
        .chain(&transcript.sign_in)
        .any(|pattern| pattern.is_match(text));
    if resting {
        return Some(ScreenState::Idle);
    }
    // MSG-48: an answer taller than the screen leaves only its indented lines over the frame, its
    // marker scrolled away, and no working line stands over the frame.
    let Some(start) = page.climb(Some(nearest), |at| page.indented(at) || page.blank(at)) else {
        return Some(ScreenState::Idle);
    };
    if !page.whole(start) {
        return None;
    }
    let marked =
        (transcript.idle_marks.iter()).any(|mark| page.text(start).starts_with(mark.as_str()));
    (marked || answer(start)).then_some(ScreenState::Idle)
}

/// `frame_transcript` with no whole frame: waiting for the person while the CLI asks them to sign
/// in or to trust the workspace. Part of a frame on the screen means such a question is left from
/// before.
fn instead_of_frame(page: &Page, transcript: &FrameTranscript) -> Option<ScreenState> {
    let shows = |pattern: &Pattern| (0..page.len()).any(|at| page.matched(pattern, at).is_some());
    let part_of_frame = page.lines.iter().any(|line| {
        transcript.upper.is_match(&line.text)
            || is_prompt(&line.text, &transcript.prompt, &transcript.gap)
    });
    if part_of_frame {
        None
    } else if transcript.sign_in.iter().all(shows) {
        Some(ScreenState::Blocked(BlockKind::Auth))
    } else if shows(&transcript.trust) {
        Some(ScreenState::Blocked(BlockKind::Permission))
    } else {
        None
    }
}

/// Whether `text` is a prompt line: the prompt, alone or followed by `gap`.
fn is_prompt(text: &str, prompt: &str, gap: &str) -> bool {
    match text.strip_prefix(prompt) {
        Some(rest) => rest.is_empty() || rest.starts_with(gap),
        None => false,
    }
}

/// The screen as logical lines, from the top.
pub(crate) struct Page {
    lines: Vec<Line>,
    /// The top line began above the screen, so its start is not known.
    cut_at_top: bool,
    width: usize,
    /// The line the terminal's cursor is on, visible or hidden, and its column in that line.
    pub(crate) cursor: Option<(usize, usize)>,
    cursor_visible: bool,
}

/// One logical line.
struct Line {
    /// The screen row it starts on.
    row: usize,
    /// What it shows, without trailing spaces.
    text: String,
    /// Its first cell is drawn bold.
    bold: bool,
    /// It shows something, and every cell from its first character to its last is drawn dim.
    dim: bool,
    /// The column just right of its last character, on the row it ends on.
    end: usize,
}

impl Page {
    pub(crate) fn of(view: &ScreenView) -> Page {
        // Each line's first row, its cells and where it ends.
        let mut joined: Vec<(usize, Vec<&VisibleCell>, usize)> =
            Vec::with_capacity(view.rows.len());
        let mut cursor = None;
        // How many rows the line has over the current one.
        let mut over = 0;
        for (at, (row, &continues)) in view.rows.iter().zip(&view.continues).enumerate() {
            let end = row
                .iter()
                .rfind(|cell| !cell.text().trim().is_empty())
                .map_or(0, |cell| cell.column + cell.text().width().max(1));
            match joined.last_mut() {
                Some((_, line, last)) if continues => {
                    line.extend(row);
                    *last = end;
                    over += 1;
                }
                _ => {
                    joined.push((at, row.iter().collect(), end));
                    over = 0;
                }
            }
            if at == view.cursor.1 {
                cursor = Some((joined.len() - 1, over * view.cols + view.cursor.0));
            }
        }
        Page {
            lines: joined
                .iter()
                .map(|(row, cells, end)| Line::of(*row, cells, *end))
                .collect(),
            cut_at_top: view.continues.first().copied().unwrap_or(false),
            width: view.cols,
            cursor,
            cursor_visible: view.cursor_visible,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.lines.len()
    }

    pub(crate) fn text(&self, at: usize) -> &str {
        &self.lines[at].text
    }

    pub(crate) fn blank(&self, at: usize) -> bool {
        self.lines[at].text.is_empty()
    }

    pub(crate) fn indented(&self, at: usize) -> bool {
        self.lines[at].text.starts_with("  ")
    }

    /// Whether line `at` shows the upper or lower edge of a frame and nothing else: a horizontal
    /// line, with or without a corner at either end.
    pub(crate) fn frame_edge(&self, at: usize) -> bool {
        let text = self.lines[at].text.trim_start();
        let text = text.strip_prefix(corner).unwrap_or(text);
        let text = text.strip_suffix(corner).unwrap_or(text);
        !text.is_empty() && text.chars().all(horizontal)
    }

    /// The column of the prompt sign that line `at` starts with: after spaces alone, one character
    /// that is neither a letter, a digit nor a braille pattern, as spinners draw, with a space or
    /// nothing after it.
    fn prompt_sign(&self, at: usize) -> Option<usize> {
        let text = &self.lines[at].text;
        let mut shown = text.trim_start().chars();
        let sign = (shown.next())
            .filter(|c| !c.is_alphanumeric() && !matches!(c, '\u{2800}'..='\u{28ff}'));
        let alone = shown.next().is_none_or(char::is_whitespace);
        (sign.is_some() && alone).then(|| text.chars().take_while(|c| c.is_whitespace()).count())
    }

    /// Whether all of line `at` is on the screen.
    fn whole(&self, at: usize) -> bool {
        !(at == 0 && self.cut_at_top)
    }

    /// Whether line `at` holds the rest of the line over it, wrapped at a word: the line over it
    /// reaches so far right that this line's first word would not have fit after it and a space,
    /// with the margin on the right that the line over it has on the left. A line that is blank,
    /// follows a blank one or is indented by more than that space holds no rest.
    fn wraps_on(&self, at: usize) -> bool {
        let Some(over) = at.checked_sub(1).filter(|&over| !self.blank(over)) else {
            return false;
        };
        let text = self.text(at);
        let rest = text.strip_prefix(' ').unwrap_or(text);
        match rest.split(' ').next() {
            Some(word) if !word.is_empty() => {
                !fits_after(self.text(over), self.lines[over].end, word, self.width)
            }
            _ => false,
        }
    }

    /// The last line of the text that `pattern` matches from line `at` on: that line alone, or with
    /// the lines under it that its text wraps onto at words. A visible cursor on a line keeps it
    /// apart from the line over it.
    pub(crate) fn matched(&self, pattern: &Pattern, at: usize) -> Option<usize> {
        if pattern.is_match(self.text(at)) {
            return Some(at);
        }
        let mut text = self.text(at).to_owned();
        for last in at + 1..self.len() {
            let apart = self.cursor_visible && self.cursor.is_some_and(|(line, _)| line == last);
            if apart || !self.wraps_on(last) {
                break;
            }
            text.push(' ');
            text.push_str(self.text(last).trim_start());
            if pattern.is_match(&text) {
                return Some(last);
            }
        }
        None
    }

    /// The nearest line at or over `from` that `skip` does not skip; None past the top.
    fn climb(&self, from: Option<usize>, skip: impl Fn(usize) -> bool) -> Option<usize> {
        (0..=from?).rev().find(|&at| !skip(at))
    }
}

/// MSG-59. Whether `word` and a space before it fit after `line`, which ends at column `end`, on a
/// screen of `width` columns. A CLI that indents a line keeps the same margin on its right.
pub(crate) fn fits_after(line: &str, end: usize, word: &str, width: usize) -> bool {
    let margin = line.len() - line.trim_start_matches(' ').len();
    end + 1 + word.width() + margin <= width
}

impl Line {
    fn of(row: usize, cells: &[&VisibleCell], end: usize) -> Line {
        let drawn: Vec<usize> = (0..cells.len())
            .filter(|&at| !cells[at].text().trim().is_empty())
            .collect();
        let (text, dim) = match (drawn.first(), drawn.last()) {
            (Some(&first), Some(&last)) => (
                cells[..=last].iter().map(|cell| cell.text()).collect(),
                cells[first..=last].iter().all(|cell| cell.dim),
            ),
            _ => (String::new(), false),
        };
        Line {
            row,
            text,
            bold: cells.first().is_some_and(|cell| cell.bold),
            dim,
            end,
        }
    }
}

fn horizontal(c: char) -> bool {
    matches!(c, '─' | '━' | '┄' | '┅' | '┈' | '┉' | '╌' | '╍' | '═')
}

fn corner(c: char) -> bool {
    matches!(c, '┌'..='┛' | '╒'..='╝' | '╭'..='╰')
}

#[cfg(test)]
mod tests {
    use facade_screen::Screen;
    use serde_json::json;

    use super::*;
    use crate::{find, rule_file};

    fn view(cols: u16, rows: u16, output: &str) -> ScreenView {
        let mut screen = Screen::new(cols, rows, 100);
        screen.feed(output.as_bytes());
        screen.view()
    }

    fn state_of(cli: &str, view: &ScreenView) -> Option<ScreenState> {
        read_state(find(cli).unwrap().unwrap(), view)
    }

    fn composer(framed: bool, output: &str) -> Option<ScreenState> {
        let status = json!({
            "framed": framed, "starting": "^Starting", "working": ["^\\* Working"],
            "authentication": ["^Sign in$"], "permission": ["^Allow\\?$"],
        });
        let dialogs = json!({ "controls": ["^enter select · esc cancel$"] });
        composer_state(
            &view(40, 24, output),
            &serde_json::from_value(status).unwrap(),
            &serde_json::from_value(dialogs).unwrap(),
        )
    }

    /// MSG-59. A line indented on the left keeps the same margin on the right, so a word that would
    /// only fit in that margin wraps.
    #[test]
    fn msg_59_a_wrapped_line_keeps_its_margin_on_the_right() {
        for (text, wraps) in [
            (" enter select\r\n esc", true),
            (" enter selec\r\n esc", false),
            ("enter select\r\nesc", false),
            ("enter selects\r\nesc", false),
            ("enter selects.\r\nesc", true),
        ] {
            assert_eq!(Page::of(&view(17, 4, text)).wraps_on(1), wraps, "{text:?}");
        }
    }

    /// MSG-48. A sign-in or approval cue counts where it wraps at words. Lines that end early, that a
    /// blank line parts or that the cursor is on are texts of their own.
    #[test]
    fn msg_48_a_cue_may_wrap_at_words() {
        let status = json!({
            "framed": true, "authentication": ["^Sign in to go on$"],
            "permission": ["^Trust this workspace\\?$"],
        });
        let status = serde_json::from_value(status).unwrap();
        let blocked = |kind| Some(ScreenState::Blocked(kind));
        for (output, state) in [
            (
                "Trust this\r\nworkspace?\r\n",
                blocked(BlockKind::Permission),
            ),
            (
                "Trust this\r\n workspace?\x1b[?25l",
                blocked(BlockKind::Permission),
            ),
            ("Sign in to\r\ngo on\r\n", None),
            ("Sign in to go\r\non\r\n", blocked(BlockKind::Auth)),
            ("Trust this\r\nworkspace?", None),
            ("Trust this\r\n\r\nworkspace?\r\n", None),
            ("Trust\r\nthis\r\nworkspace?\r\n", None),
        ] {
            let read = composer_state(&view(14, 8, output), &status, &Dialogs::default());
            assert_eq!(read, state, "{output:?}");
        }
    }

    #[test]
    fn msg_48_a_framed_input_shows_the_state_at_any_distance() {
        let far = "text\r\n".repeat(18);
        for (output, state) in [
            ("answer\r\n────\r\n> ", Some(ScreenState::Idle)),
            ("answer\r\n╭──╮\r\n│> │", Some(ScreenState::Idle)),
            ("* Working\r\n────\r\n> ", Some(ScreenState::Working)),
            (
                &format!("* Working\r\n{far}────\r\n> "),
                Some(ScreenState::Working),
            ),
            ("────\r\n> \r\n* Working", Some(ScreenState::Idle)),
            ("* Working\r\n> ", None),
            ("Starting\r\n────\r\n> ", None),
            (&format!("Starting\r\n{far}────\r\n> "), None),
            ("Sign in", Some(ScreenState::Blocked(BlockKind::Auth))),
            ("Allow?", Some(ScreenState::Blocked(BlockKind::Permission))),
            (
                &format!("Allow?\r\n{far}"),
                Some(ScreenState::Blocked(BlockKind::Permission)),
            ),
            ("Allow?\r\n────\r\n> ", Some(ScreenState::Idle)),
            ("────\r\n> One\r\nEnter select · Esc cancel", None),
            ("plain text", None),
            ("", None),
        ] {
            assert_eq!(composer(true, output), state, "{output:?}");
        }
    }

    #[test]
    fn msg_48_an_unframed_input_is_the_line_the_cursor_is_on() {
        let far = "text\r\n".repeat(18);
        for (output, state) in [
            ("answer\r\n> ", Some(ScreenState::Idle)),
            ("answer\r\n> \x1b[?25l", Some(ScreenState::Idle)),
            (
                "answer\r\n> one\r\n  two\r\n\r\n  ",
                Some(ScreenState::Idle),
            ),
            ("> \r\n────\x1b[2D", Some(ScreenState::Idle)),
            (&format!("* Working\r\n{far}> "), Some(ScreenState::Working)),
            ("* Working\x1b[1;3H", Some(ScreenState::Working)),
            ("> \r\n* Working\x1b[1;3H", Some(ScreenState::Idle)),
            ("> \r\nStarting\x1b[1;3H", None),
            // The cursor is elsewhere, or not right of the sign.
            ("> \r\nanswer", None),
            (
                "Allow?\r\n> Yes\r\n  No\r\n",
                Some(ScreenState::Blocked(BlockKind::Permission)),
            ),
            ("Allow?\r\n> ", Some(ScreenState::Idle)),
            ("> One\r\nEnter select · Esc cancel\x1b[1;3H", None),
            // MSG-59. The cursor on the lower part of a wrapped control parts the two.
            (
                "> One\r\n  Enter select ·\r\n  Esc cancel",
                Some(ScreenState::Idle),
            ),
            ("> One\r\n  Enter select ·\r\n  Esc cancel\x1b[?25l", None),
        ] {
            assert_eq!(composer(false, output), state, "{output:?}");
        }
    }

    #[test]
    fn a_status_rule_carries_all_the_screen_evidence_its_mechanism_needs() {
        let codex = rule_file("codex");
        let codex_rule: serde_json::Value = serde_json::from_str(codex).unwrap();
        let mut framed: serde_json::Value = serde_json::from_str(rule_file("claude")).unwrap();
        framed["status"] = codex_rule["status"].clone();
        let error = |cli: &str, file: &str| Rule::parse(cli, file).unwrap_err();
        assert!(Rule::parse("claude", &framed.to_string()).is_ok());
        framed["status"].as_object_mut().unwrap().remove("prompt");
        assert!(error("claude", &framed.to_string()).contains("missing field"));
        let swapped = rule_file("muse").replace(
            "\"mechanism\": \"frame_transcript\"",
            "\"mechanism\": \"background_correction\"",
        );
        assert!(error("muse", &swapped).contains("unknown field"));
        let wrong = codex.replace("background terminal${s}", "background terminal${n}");
        assert!(error("codex", &wrong).contains("nothing else"));
        let uncounted = codex.replace(
            "^ {2}([1-9]\\\\d*) background",
            "^ {2}[1-9]\\\\d* background",
        );
        assert!(error("codex", &uncounted).contains("one capture"));
    }

    /// OpenCode's screen with `turn` as its conversation's last turn, over its input box.
    fn opencode(turn: &str) -> Option<ScreenState> {
        let output = format!(
            " • New session\r\n\r\n  ┃\r\n  ┃  say hi\r\n  ┃\r\n\r\n{turn}\r\n\r\n  ┃\r\n  ┃\r\n  \
             ┃  Build · m1 Stand-in\r\n  ╹{}\r\n  /work/probe  shift+tab agents  ctrl+p commands",
            "▀".repeat(60)
        );
        state_of("opencode", &view(80, 24, &output))
    }

    #[test]
    fn opencode_s_failed_turn_is_its_error_and_nothing_else_is() {
        let failed = |words: &str| Some(ScreenState::Error(words.into()));
        let cases = [
            (
                "     Error: stand-in model: recorded, not answered\r\n\r\n     Build · m1 · 113ms",
                failed("stand-in model: recorded, not answered"),
                "a failed turn",
            ),
            (
                "     Error: the first part\r\n     and the rest\r\n\r\n     Build · Claude Opus · \
                 1m 5s",
                failed("the first part and the rest"),
                "an error over two lines",
            ),
            (
                "     hi\r\n\r\n     Build · m1 · 23ms · 100.0 tok/s",
                None,
                "a turn that produced words shows its rate",
            ),
            (
                "     Error: the tests fail\r\n\r\n     Build · m1 · 2.5s · 42.0 tok/s",
                None,
                "an answer that begins with Error:",
            ),
            (
                "     Build · m1 · 3.0s · interrupted",
                None,
                "an interrupted turn",
            ),
            (
                "     Error: old\r\n\r\n     Build · m1 · 1ms\r\n  ┃\r\n  ┃  again\r\n  ┃\r\n\r\n     \
                 hi\r\n\r\n     Build · m1 · 5ms · 9.0 tok/s",
                None,
                "only the last turn counts",
            ),
            (
                "     Error: old\r\n\r\n     an answer\r\n\r\n     Build · m1 · 5ms",
                None,
                "an answer's summary without its rate, an older error above it",
            ),
        ];
        for (turn, state, case) in cases {
            assert_eq!(opencode(turn), state, "{case}");
        }
    }

    /// Codex's finished turn: its summary, the count of commands still running, its input, its
    /// model line and its hints, with the summary and the count drawn dim where asked.
    fn codex_finished(summary_dim: bool, count_dim: bool) -> String {
        let dim = |on: bool, text: &str| match on {
            true => format!("\x1b[2m{text}\x1b[22m"),
            false => text.to_string(),
        };
        let summary = dim(summary_dim, "  Worked for 3s • 12:50 PM");
        let count = dim(
            count_dim,
            "  1 background terminal running · /ps to view · /stop to close",
        );
        format!(
            "• Done.\r\n\r\n{summary}\r\n\r\n{count}\r\n\r\n› Ask Codex to do anything\r\n\r\n  \
             model · /work\r\n  ? for shortcuts"
        )
    }

    #[test]
    fn codex_s_finished_turn_is_drawn_dim() {
        let finished = |summary_dim, count_dim| {
            state_of(
                "codex",
                &view(80, 12, &codex_finished(summary_dim, count_dim)),
            )
        };
        assert_eq!(finished(true, true), Some(ScreenState::Idle));
        assert_eq!(
            finished(true, false),
            None,
            "a count not drawn dim is not Codex's"
        );
        assert_eq!(
            finished(false, true),
            None,
            "a summary not drawn dim is not Codex's"
        );
    }

    const MUSE_IDLE: &str =
        "  Muse Code 1.4.14\r\n\r\n────────\r\n❯ \r\n────────\r\n  model · effort · folder";

    #[test]
    fn a_clipped_line_above_muse_s_frame_is_no_evidence() {
        let working = "◈ Thinking (3s · esc to interrupt)\r\n────────\r\n❯ \r\n────────\r\n  model \
                       · effort · folder";
        assert_eq!(
            state_of("muse", &view(40, 8, MUSE_IDLE)),
            Some(ScreenState::Idle)
        );
        assert_eq!(
            state_of("muse", &view(40, 8, working)),
            Some(ScreenState::Working)
        );
        // The working line continues a row scrolled out above: its beginning is not known.
        let clipped = format!("{}{working}", "x".repeat(40));
        assert_eq!(state_of("muse", &view(40, 5, &clipped)), None);
        assert_eq!(
            state_of("claude", &view(40, 8, MUSE_IDLE)),
            None,
            "Claude Code's state is its own reports"
        );
    }

    #[test]
    fn only_rows_muse_wrapped_from_its_usage_warning_count_as_the_warning() {
        let read = |above: &str, warning: &str, under: &str| {
            let output = format!(
                "{above}\r\n\r\n{warning}\r\n{under}\r\n────────\r\n❯ \r\n────────\r\n  model · \
                 effort · folder"
            );
            state_of("muse", &view(37, 12, &output))
        };
        let working = "◈ Thinking (3s · esc to interrupt)";
        // It reaches column 36 of 37: the next word, even one character, does not fit.
        let full = "⚠ Usage running low · week: 21% left";
        assert_eq!(
            read(working, full, "· resets 4:00 PM · /usage"),
            Some(ScreenState::Working)
        );
        assert_eq!(
            read(working, full, " · resets 4:00 PM · /usage"),
            Some(ScreenState::Working),
            "the space Muse wrapped may begin the rest"
        );
        assert_eq!(
            read(working, full, "  · resets 4:00 PM"),
            None,
            "an indented line is not the rest"
        );
        assert_eq!(
            read(working, "⚠ Usage running low", "· week: 21% left"),
            None,
            "the rest's first word would have fit on the warning's row"
        );
        // Queued input right under the warning is not its rest: over an answer, it is no evidence.
        assert_eq!(
            read(working, full, "◆ Queued input"),
            Some(ScreenState::Working)
        );
        assert_eq!(read("• Hello.", full, "◆ Queued input"), None);
        assert_eq!(read("• Hello.", full, ""), Some(ScreenState::Idle));
    }

    #[test]
    fn muse_s_working_line_cut_short_is_working_and_an_answer_never_is() {
        let read = |over: &str| {
            let output = format!("{over}\r\n\r\n────────\r\n❯ \r\n────────\r\n  m · e · f");
            state_of("muse", &view(30, 8, &output))
        };
        assert_eq!(
            read("◆ Double checking (3s · esc to"),
            Some(ScreenState::Working)
        );
        assert_eq!(
            read("◇ Thinking (12s · esc to inter"),
            Some(ScreenState::Working)
        );
        assert_eq!(
            read("◈ Thinking (1m 5s · esc to int"),
            Some(ScreenState::Working)
        );
        // An answer starts with the same mark drawn bold, whatever its words.
        assert_eq!(
            read("\x1b[1m◆\x1b[22m Waited (3s · esc to"),
            Some(ScreenState::Idle)
        );
        assert_eq!(read("\x1b[1m◆\x1b[22m OK"), Some(ScreenState::Idle));
        assert_eq!(
            read("◆ send_message(to=a1) · faca"),
            None,
            "a tool call is no working line"
        );
    }

    #[test]
    fn a_page_joins_soft_wraps_and_knows_bold_starts_dim_text_and_a_cut_top_line() {
        let page = Page::of(&view(
            8,
            4,
            "\x1b[1m◆\x1b[22m answer wraps\r\n\x1b[2m  dim\x1b[22m  \r\n\x1b[2mdim\x1b[22m x",
        ));
        let read: Vec<(&str, bool, bool)> = page
            .lines
            .iter()
            .map(|line| (line.text.as_str(), line.bold, line.dim))
            .collect();
        assert_eq!(
            read,
            [
                ("◆ answer wraps", true, false),
                ("  dim", false, true),
                ("dim x", false, false)
            ]
        );
        assert!(!page.cut_at_top);
        assert_eq!(page.width, 8);
        let page = Page::of(&view(4, 2, "abcdefghij"));
        assert!(page.cut_at_top, "the first line began above the screen");
        let texts: Vec<&str> = page.lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["efghij"]);
    }
}
