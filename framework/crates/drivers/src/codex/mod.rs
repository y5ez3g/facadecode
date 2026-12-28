//! Codex.

mod launch;
mod session;

use facade_base::model::error::ErrorBody;
use facade_kernel::interface::history::uuid;
use facade_kernel::interface::reading::{
    BaseState, CapturePattern, Frame, FrameReading, Page, Pattern, Reading, ScreenState,
    StateSource,
};
use facade_kernel::interface::tools::{NativeRelay, RelayOwner, Tools};
use facade_kernel::interface::{Profile, Program};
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
    background_count: CapturePattern,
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
    fn reads_frame(&self, _: &Profile, _: StateSource, base: Option<BaseState>) -> bool {
        base == Some(BaseState::Working)
    }

    fn read_frame(&self, _: &Profile, frame: &Frame) -> FrameReading {
        FrameReading::Correct(self.finished_turn(&Page::of(frame)))
    }
}

impl Driver {
    /// Idle when, from the bottom up, the screen has the model line (under it at most its hints),
    /// a blank line, the input, the dim count of commands still running in the background drawn
    /// just as the CLI draws it, and over that the dim summary of a finished turn.
    fn finished_turn(&self, page: &Page) -> Option<ScreenState> {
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
        let count = self.background_count.capture(shown)?;
        if !page.dim(footer) || !self.background_footer.is_drawn(count, shown, page.width()) {
            return None;
        }
        let summary = page
            .climb(footer.checked_sub(1), blank)
            .filter(|&at| page.whole(at))?;
        let worked = page.dim(summary) && self.worked.is_match(page.text(summary));
        worked.then_some(ScreenState::Idle)
    }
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
    use facade_base::terminal::KeyRecord;
    use facade_kernel::interface::reading;
    use facade_kernel::interface::typing::LineBreakKey;
    use facade_screen::Screen;
    use serde_json::json;

    use super::*;
    use crate::test_support::{breaks_lines_with, control, edited};

    fn shown(cols: u16, rows: u16, output: &str) -> Option<ScreenState> {
        let mut screen = Screen::new(cols, rows, 100);
        screen.feed(output.as_bytes());
        let cli = crate::catalog().get("codex").unwrap().unwrap();
        match reading::read_frame(cli, &screen.view().into()) {
            FrameReading::Correct(state) => state,
            other => panic!("{other:?}"),
        }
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

    /// MSG-48. When the screen is read. The base is the state before a correction, so that a
    /// corrected screen is read again.
    #[test]
    fn msg_48_the_screen_corrects_a_report_of_work() {
        use BaseState::{Asked, Blocked, Done, Error, Idle, TakenBack, Unrecognized, Working};
        let bases = [
            Idle,
            Working,
            Done,
            Blocked,
            Error,
            Asked,
            TakenBack,
            Unrecognized,
        ];
        let cli = crate::catalog().get("codex").unwrap().unwrap();
        for source in [
            StateSource::Unreported,
            StateSource::Screen,
            StateSource::Reports,
        ] {
            for base in bases.map(Some).into_iter().chain([None]) {
                let expected = base == Some(Working);
                let read = reading::reads_frame(cli, source, base);
                assert_eq!(read, expected, "{source:?} {base:?}");
            }
        }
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

    #[test]
    fn a_console_line_break_goes_as_the_key_the_rule_names() {
        breaks_lines_with("codex", LineBreakKey::ShiftEnter, KeyRecord::SHIFT_ENTER);
    }

    #[test]
    fn an_own_section_that_cannot_be_used_is_refused() {
        for (path, value, problem) in [
            (
                "/own/background_footer",
                json!("${count} background terminal${n}"),
                "The only other allowed placeholder is ${s}",
            ),
            (
                "/own/background_count",
                json!("^ {2}[1-9]"),
                "own.background_count: \"^ {2}[1-9]\" must contain exactly one capture group",
            ),
        ] {
            let refused = edited("codex", path, Some(value)).unwrap_err();
            assert!(refused.contains(problem), "{path}: {refused}");
        }
    }
}
