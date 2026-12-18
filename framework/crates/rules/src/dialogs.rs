//! MSG-30, MSG-59. A CLI's own dialog controls and classified waits on a complete screen.

use regex::{RegexSet, RegexSetBuilder};
use serde::{Deserialize, Deserializer};

/// The bottom of the screen: this many rows, the last with text the lowest. The row below a stored
/// box stands in it (MSG-33), and so does a dialog's key hint or a search or sign-in notice, which
/// count only rows with text (MSG-59).
pub(crate) const BOTTOM_ROWS: usize = 6;

/// The keyboard instructions and notices that show a CLI's dialogs: case-insensitive regular
/// expressions, each for a whole row without the spaces around it.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Dialogs {
    /// Controls, looked for in the last six nonblank rows.
    #[serde(default, deserialize_with = "patterns")]
    controls: RegexSet,
    /// Search and sign-in notices, looked for in the same rows.
    #[serde(default, deserialize_with = "patterns")]
    search_or_sign_in: RegexSet,
    /// Complete list controls, looked for above any number of results.
    #[serde(default, deserialize_with = "patterns")]
    list_controls: RegexSet,
}

fn patterns<'de, D: Deserializer<'de>>(deserializer: D) -> Result<RegexSet, D::Error> {
    RegexSetBuilder::new(Vec::<String>::deserialize(deserializer)?)
        .case_insensitive(true)
        .build()
        .map_err(serde::de::Error::custom)
}

/// The lowest of `lines` that shows one of the rule's dialog controls or notices.
pub fn dialog_row<'a>(
    rule: &Rule,
    lines: impl DoubleEndedIterator<Item = &'a str> + ExactSizeIterator,
) -> Option<usize> {
    rule.dialogs.on_rows(lines)
}

impl Dialogs {
    /// Complete list controls may sit above any number of results. Other controls far
    /// above the footer can already be part of a previous conversation.
    pub(crate) fn on_rows<'a>(
        &self,
        lines: impl DoubleEndedIterator<Item = &'a str> + ExactSizeIterator,
    ) -> Option<usize> {
        self.controls(lines, None)
    }

    /// Returns the index of the first row of the lowest matching control or notice. Each string in
    /// `lines` holds one screen row. A row with a visible cursor never continues the row above it
    /// (MSG-59).
    pub(crate) fn on_screen(&self, view: &ScreenView, lines: &[String]) -> Option<usize> {
        let cursor = view.cursor_visible.then_some(view.cursor.1);
        self.controls(lines.iter().map(String::as_str), cursor)
    }

    fn controls<'a>(
        &self,
        lines: impl DoubleEndedIterator<Item = &'a str> + ExactSizeIterator,
        cursor: Option<usize>,
    ) -> Option<usize> {
        use unicode_width::UnicodeWidthStr;
        let mut wrapped = Vec::<String>::new();
        let mut below = None;
        lines
            .enumerate()
            .rev()
            .filter(|(_, line)| !line.trim().is_empty())
            .enumerate()
            .find_map(|(offset, (row, line))| {
                let text = line.trim();
                let second = below.replace(row);
                if self.list_controls.is_match(text)
                    || offset < BOTTOM_ROWS
                        && (self.controls.is_match(text) || self.search_or_sign_in.is_match(text))
                {
                    return Some(row);
                }
                // MSG-59. A blank row or a cursor on the next input line separates two
                // independent fragments even if together they would describe a menu.
                // Beyond the bottom rows, extend only a word wrap: the first
                // word below would not have fitted on the preceding row.
                if second != Some(row + 1)
                    || cursor == second
                    || offset >= BOTTOM_ROWS
                        && wrapped.first().is_some_and(|rest| {
                            let word = rest.split_whitespace().next().unwrap_or_default();
                            fits_after(line, line.trim_end().width(), word, line.width())
                        })
                {
                    wrapped.clear();
                }
                for rest in &mut wrapped {
                    let (a, b) = match (text.strip_suffix('│'), rest.strip_prefix('│')) {
                        (Some(a), Some(b)) => (a.trim_end(), b.trim_start()),
                        _ => (text, rest.as_str()),
                    };
                    *rest = format!("{a} {b}");
                    if [&self.controls, &self.search_or_sign_in, &self.list_controls]
                        .iter()
                        .any(|patterns| patterns.is_match(rest))
                    {
                        return Some(row);
                    }
                }
                if offset < BOTTOM_ROWS {
                    wrapped.push(text.to_owned());
                }
                None
            })
    }
}

use crate::state::{Page, fits_after, input_edge};
use crate::{Pattern, Rule};
use facade_base::model::agent::WaitKind;
use facade_screen::{BlockKind, ScreenView};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Wait {
    selected: Pattern,
    next: Option<Pattern>,
    hint: Option<Hint>,
    wait_kind: WaitKind,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Hint {
    pattern: Pattern,
    within: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SignIn {
    text: String,
    bold: bool,
}

impl Wait {
    pub(super) fn problem(&self) -> Option<String> {
        if matches!(self.wait_kind, WaitKind::Unknown | WaitKind::Unrecognized) {
            return Some("a menu needs a recognized wait kind".into());
        }
        self.hint
            .as_ref()
            .is_some_and(|h| h.within == Some(0))
            .then(|| "a menu hint's within must be positive".into())
    }

    fn visible(&self, page: &Page) -> bool {
        (0..page.len()).any(|at| {
            let Some(last) = page.matched(&self.selected, at) else {
                return false;
            };
            let mut below = last + 1..page.len();
            (self.next.as_ref()).is_none_or(|next| {
                (below.clone().next()).is_some_and(|at| page.matched(next, at).is_some())
            }) && self.hint.as_ref().is_none_or(|hint| {
                (below.by_ref().take(hint.within.unwrap_or(usize::MAX)))
                    .any(|at| page.matched(&hint.pattern, at).is_some())
            })
        })
    }
}

impl SignIn {
    fn visible(&self, view: &ScreenView, lines: &[String]) -> bool {
        // Sign-in instructions can wrap at word boundaries. A bold notice must be
        // uniformly styled, including on terminals with colors turned off.
        let mut rest = self.text.as_str();
        let page = Page::of(view);
        let input = input_edge(&page, false);
        // The logical line that the row is part of.
        let mut at = 0;
        for (index, (row, line)) in view.rows.iter().zip(lines).enumerate() {
            if index > 0 && !view.continues[index] {
                at += 1;
            }
            let text = line.trim_end();
            if text.is_empty()
                || input.is_some_and(|input| !beside_input(&page, input, at))
                || self.bold
                    && row
                        .iter()
                        .take_while(|cell| cell.column < text.chars().count())
                        .any(|cell| !cell.bold || cell.colored != row[0].colored)
            {
                rest = &self.text;
                continue;
            }
            if text == rest || !self.bold && text.ends_with(rest) {
                return true;
            }
            rest = rest
                .strip_prefix(text)
                .and_then(|s| s.strip_prefix(' '))
                .unwrap_or(&self.text);
        }
        false
    }
}

/// MSG-59. Whether line `at` is one that the CLI draws beside its message input, whose prompt sign
/// line `input` starts with: right above it with no blank line between, or below the lower edge of
/// its frame. The other lines are the conversation and the draft, which can quote a notice. A line
/// that shows only the conversation's scroll bar, at the right edge, counts as blank.
fn beside_input(page: &Page, input: usize, at: usize) -> bool {
    if at < input {
        let blank = |line: usize| {
            page.blank(line) || page.indented(line) && page.text(line).trim_start() == "┃"
        };
        return !(at..input).any(blank);
    }
    let lower_edge = page
        .cursor
        .and_then(|(line, _)| (line..page.len()).find(|&edge| page.frame_edge(edge)));
    lower_edge.is_some_and(|edge| at > edge)
}

/// The wait that a block, reported or read from the screen, is.
pub fn wait_kind(kind: BlockKind) -> WaitKind {
    match kind {
        BlockKind::Auth => WaitKind::Auth,
        BlockKind::Question => WaitKind::Question,
        BlockKind::Permission => WaitKind::Permission,
    }
}

/// MSG-30, MSG-59. The wait every row of the screen shows: a sign-in notice, one of the rule's
/// waits, a screen its state evidence reads as blocked, or its dialog controls. A program without a
/// rule shows none.
pub fn read_wait(rule: Option<&Rule>, view: &ScreenView) -> Option<WaitKind> {
    let rule = rule?;
    let lines = row_texts(view);
    if rule
        .sign_in
        .as_ref()
        .is_some_and(|notice| notice.visible(view, &lines))
    {
        return Some(WaitKind::Auth);
    }
    if !rule.waits.is_empty() {
        let page = Page::of(view);
        if let Some(wait) = rule.waits.iter().find(|wait| wait.visible(&page)) {
            return Some(wait.wait_kind);
        }
    }
    if let Some(kind) = crate::state::read_block(rule, view) {
        return Some(wait_kind(kind));
    }
    rule.dialogs
        .on_screen(view, &lines)
        .map(|_| WaitKind::Unknown)
}

/// The text of each row of the screen, with its trailing spaces.
pub(crate) fn row_texts(view: &ScreenView) -> Vec<String> {
    view.rows
        .iter()
        .map(|row| row.iter().map(|cell| cell.text()).collect())
        .collect()
}
