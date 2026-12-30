//! Codex.

mod launch;
mod session;

use facade_base::model::error::ErrorBody;
use facade_kernel::interface::Program;
use facade_kernel::interface::history::uuid;
use facade_kernel::interface::reading::{CliState, Frame, Page, Pattern, Reading};
use facade_kernel::interface::tools::{NativeRelay, RelayOwner, Tools};
use serde::Deserialize;

/// What shows that a turn has finished while its commands still run in the background.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {
    /// What starts the input line.
    prompt: String,
    /// The line that names the model and the folder.
    model_line: Pattern,
    /// A line that may stand under the model line.
    hints: Pattern,
    /// The dim line that counts the commands in the background; its capture is the count.
    background_count: Pattern,
    /// That line in full.
    background_footer: Footer,
    /// The dim summary of the finished turn, above that line.
    worked: Pattern,
}

/// Stands for the count in a [`Footer`].
const COUNT: &str = "${count}";
/// Stands there for a plural's ending: `s`, or nothing for one.
const PLURAL: &str = "${s}";

/// The line that counts the commands in the background, with `${count}` for the count and `${s}`
/// for a plural's ending.
#[derive(Deserialize)]
#[serde(try_from = "String")]
struct Footer(String);

impl TryFrom<String> for Footer {
    type Error = String;

    fn try_from(text: String) -> Result<Footer, String> {
        let rest = text.replace(COUNT, "").replace(PLURAL, "");
        if text.matches(COUNT).count() != 1 || rest.contains("${") {
            return Err(format!(
                "background_footer must contain {COUNT} exactly once. The only other allowed \
                 placeholder is {PLURAL}"
            ));
        }
        Ok(Footer(text))
    }
}

impl Program for Driver {}

impl Tools for Driver {
    /// Checks the thread ID in each call's metadata because all threads in a Codex process share
    /// one relay. The recorded ID must be a canonical UUID.
    fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        if !relay.helpers.is_empty() {
            return Ok(RelayOwner::Other);
        }
        let named = relay.meta.and_then(|meta| meta.get("sessionId")?.as_str());
        let own = relay.session.filter(|id| uuid(id).as_deref() == Some(*id));
        Ok(if own.is_some() && named == own {
            RelayOwner::Run
        } else {
            RelayOwner::OtherSession
        })
    }
}

// `working` is reported while commands left in the background outlive the turn. A finished turn
// above the input prompt narrows that report to idle.
impl Reading for Driver {
    fn state(
        &self,
        frame: &Frame,
        reported: Option<&CliState>,
        _written: Option<&dyn Fn(usize) -> bool>,
    ) -> Option<CliState> {
        match reported {
            Some(CliState::Working) => self.finished_turn(&Page::of(frame)),
            _ => None,
        }
    }
}

impl Driver {
    /// Idle when, from the bottom up, the screen has the model line (under it at most its hints),
    /// a blank line, the input, the dim count of commands still running in the background drawn
    /// just as the CLI draws it, and over that the dim summary of a finished turn.
    fn finished_turn(&self, page: &Page) -> Option<CliState> {
        let blank = |at: usize| page.blank(at);
        let bottom = page.climb(page.len().checked_sub(1), blank)?;
        let model = match self.hints.is_match(page.text(bottom)) {
            true => bottom.checked_sub(1)?,
            false => bottom,
        };
        let spaced = model >= 2 && page.blank(model - 1);
        if !spaced || !self.model_line.is_match(page.text(model)) {
            return None;
        }
        let prompt = page.climb(Some(model - 2), |at| blank(at) || page.indented(at))?;
        let typed = page.text(prompt).strip_prefix(self.prompt.as_str())?;
        if !typed.is_empty() && !typed.starts_with(' ') {
            return None;
        }
        let footer = page.climb(prompt.checked_sub(1), blank)?;
        let shown = page.text(footer);
        let count = self.background_count.captures(shown)?.get(1)?.as_str();
        let width = page.cells(footer).last().map_or(0, |cell| cell.column + 1);
        if !dim(page, footer) || !self.background_footer.is_drawn(count, shown, width) {
            return None;
        }
        let summary = page
            .climb(footer.checked_sub(1), blank)
            .filter(|&at| page.whole(at))?;
        let worked = dim(page, summary) && self.worked.is_match(page.text(summary));
        worked.then_some(CliState::Idle)
    }
}

/// Whether line `at` shows something and all of it is dim.
fn dim(page: &Page, at: usize) -> bool {
    let mut shown = page.cells(at).filter(|cell| !cell.text().trim().is_empty());
    !page.blank(at) && shown.all(|cell| cell.dim)
}

impl Footer {
    /// Whether `shown` is this line with `count` filled in, whole or cut off at the screen's right
    /// edge.
    fn is_drawn(&self, count: &str, shown: &str, width: usize) -> bool {
        let ending = if count == "1" { "" } else { "s" };
        let full = self.0.replace(COUNT, count).replace(PLURAL, ending);
        let cut: String = full.chars().take(width).collect();
        shown == full || shown == cut.trim_end()
    }
}

#[cfg(test)]
mod tests {
    use facade_base::model::agent::WaitKind;
    use facade_kernel::interface::reading::startup;
    use facade_screen::Screen;
    use serde_json::json;

    use super::*;
    use crate::test_support::{
        breaks_lines_with, built_in, control, edited, read_over, read_state, wait_on,
    };

    fn shown(cols: u16, rows: u16, output: &str) -> Option<CliState> {
        let mut screen = Screen::new(cols, rows, 100);
        screen.feed(output.as_bytes());
        read_state(built_in("codex"), &screen.view().into())
    }

    /// Codex's finished turn: its summary, the count of commands still running, its input, its
    /// model line and its hints, with the summary and the count drawn dim where asked.
    fn finished_screen(summary_dim: bool, count_dim: bool) -> String {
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
    fn a_finished_turn_is_drawn_dim() {
        let finished =
            |summary_dim, count_dim| shown(80, 12, &finished_screen(summary_dim, count_dim));
        assert_eq!(finished(true, true), Some(CliState::Idle));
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

    /// MSG-48. The screen can correct a report of `Working` to `Idle`.
    #[test]
    fn msg_48_the_screen_corrects_a_report_of_work() {
        let over = read_over("codex", &finished_screen(true, true));
        assert_eq!(over, [Some(CliState::Working)]);
        // A screen that shows nothing known takes a correction back.
        assert_eq!(shown(80, 24, ""), None);
    }

    #[test]
    fn the_recorded_screens_show_every_state_it_reads() {
        let shown = ["idle", "none"];
        assert_eq!(crate::test_support::expected("codex"), shown);
    }

    /// MSG-30. A control that no other CLI draws.
    #[test]
    fn msg_30_its_own_control_is_a_dialog_s() {
        assert_eq!(control("codex", &["Enter continue · Esc skip"]), Some(0));
    }

    /// MSG-59. The hints of the questions that Codex 0.180.0 can ask before it starts or resumes a
    /// conversation, as its source code draws them: whether to trust the folder, which folder to
    /// resume in and whether to unarchive the conversation. They name Ctrl+C as macOS, Linux or
    /// Windows does. The combinations below that Codex does not draw are no hints, nor is a hint
    /// that follows other text on its row.
    #[test]
    fn msg_59_the_hints_of_its_startup_questions_are_waits() {
        let wait = |row: &str| wait_on("codex", 80, &["", row]);
        let mut hints = vec!["enter continue · esc cancel".to_string()];
        for quit in ["⌃c", "^c", "ctrl+c"] {
            hints.push(format!("enter continue · esc back · {quit} quit"));
            hints.push(format!("enter continue · esc use session · {quit} quit"));
            assert_eq!(wait(&format!("  {quit} again to quit")), None, "{quit}");
        }
        for hint in hints {
            assert_eq!(
                wait(&format!("  {hint}")),
                Some(WaitKind::Unknown),
                "{hint}"
            );
            assert_eq!(wait(&format!("• {hint}")), None, "{hint}");
        }
        for other in [
            "enter select · esc back · ^c quit",
            "enter select · esc use session · ⌃c quit",
            "enter continue · esc use session",
            "enter select · esc cancel",
        ] {
            assert_eq!(wait(&format!("  {other}")), None, "{other}");
        }
        // Codex wraps the longest hint in a terminal 40 columns wide.
        let wrapped = ["  enter continue · esc use session ·", "  ⌃c quit"];
        assert_eq!(wait_on("codex", 40, &wrapped), Some(WaitKind::Unknown));
    }

    /// MSG-59. The question about switching models, as Codex 0.180.0's source code draws it. It
    /// offers the current model only while that model is available. The name of Ctrl+C is the one
    /// for macOS, Linux or Windows. The hint for scrolling starts with the same keys but asks
    /// nothing.
    #[test]
    fn msg_59_the_question_about_switching_models_is_a_wait() {
        let question = ["  Meet a newer model", ""];
        let answers = ["› 1. Try new model", "  2. Use existing model", ""];
        for quit in ["⌃c", "^c", "ctrl+c"] {
            for (verb, answers) in [("confirm", &answers[..]), ("continue", &[][..])] {
                let hint = format!("  enter/esc {verb} · {quit} quit");
                let rows = [&question[..], answers, &[hint.as_str()]].concat();
                let wait = wait_on("codex", 80, &rows);
                assert_eq!(wait, Some(WaitKind::Unknown), "{hint}");
            }
        }
        let scrolled = [
            "› Ask Codex to do anything",
            "",
            "  model · /work",
            "  enter/esc latest · ? shortcuts",
        ];
        assert_eq!(wait_on("codex", 80, &scrolled), None);
    }

    /// SEC-4. The rule finds the answer that keeps the current model, and takes it for selected
    /// only with the marker in front of it. Codex offers no such answer once the model is no longer
    /// available, so nothing is pressed then.
    #[test]
    fn sec_4_codex_keeps_its_model_when_it_asks_about_a_newer_one() {
        let question = startup(built_in("codex")).question.as_ref().unwrap();
        let found = |rows: &[&str]| {
            [&question.shown, &question.answer, &question.selected]
                .map(|pattern| rows.iter().any(|row| pattern.is_match(row)))
        };
        let opened = ["› 1. Try new model", "  2. Use existing model"];
        assert_eq!(found(&opened), [true, true, false]);
        let moved = ["  1. Try new model", "› 2. Use existing model"];
        assert_eq!(found(&moved), [true, true, true]);
        assert_eq!(found(&["  enter/esc continue · ⌃c quit"]), [false; 3]);
    }

    #[test]
    fn a_console_line_break_goes_as_the_key_the_rule_names() {
        breaks_lines_with("codex", "Shift+Enter");
    }

    #[test]
    fn an_own_section_that_cannot_be_used_is_refused() {
        let footer = json!("${count} background terminal${n}");
        let refused = edited("codex", "/own/background_footer", Some(footer)).unwrap_err();
        let problem = "The only other allowed placeholder is ${s}";
        assert!(refused.contains(problem), "{refused}");
    }
}
