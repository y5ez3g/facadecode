//! MSG-30, MSG-59. A CLI's own dialog controls and notices on screens without a recognized input.

use regex::{RegexSet, RegexSetBuilder};
use serde::{Deserialize, Deserializer};

use crate::Rule;

/// The bottom of the screen: this many rows, the last with text the lowest. The row below a stored
/// box stands in it (MSG-33), and so does a dialog's key hint or a search or sign-in notice, which
/// count only rows with text (MSG-59).
pub(crate) const BOTTOM_ROWS: usize = 6;

/// The keyboard instructions and notices that show a CLI's dialogs: case-insensitive regular
/// expressions, each for a whole row without the spaces around it.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dialogs {
    /// Controls, looked for in the last six nonblank rows.
    #[serde(default, deserialize_with = "patterns")]
    controls: RegexSet,
    /// Search and sign-in notices, looked for in the same rows.
    #[serde(default, deserialize_with = "patterns")]
    search_or_sign_in: RegexSet,
}

fn patterns<'de, D: Deserializer<'de>>(deserializer: D) -> Result<RegexSet, D::Error> {
    RegexSetBuilder::new(Vec::<String>::deserialize(deserializer)?)
        .case_insensitive(true)
        .build()
        .map_err(serde::de::Error::custom)
}

impl Dialogs {
    /// A control or notice can sit above a wrapped footer. One further up can already be part
    /// of a previous conversation.
    pub(crate) fn anchor(&self, lines: &[String]) -> Option<usize> {
        self.on_rows(lines.iter().map(String::as_str))
    }

    pub(crate) fn on_rows<'a>(
        &self,
        lines: impl DoubleEndedIterator<Item = &'a str> + ExactSizeIterator,
    ) -> Option<usize> {
        lines
            .enumerate()
            .rev()
            .filter(|(_, line)| !line.trim().is_empty())
            .take(BOTTOM_ROWS)
            .find_map(|(row, line)| {
                let text = line.trim();
                (self.controls.is_match(text) || self.search_or_sign_in.is_match(text))
                    .then_some(row)
            })
    }
}

/// The lowest of `lines` that shows one of the rule's dialog controls or notices.
pub fn dialog_row(rule: &Rule, lines: &[String]) -> Option<usize> {
    rule.input.dialogs().anchor(lines)
}
