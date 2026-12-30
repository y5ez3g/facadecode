//! Muse Code.

mod launch;
mod session;
mod tools;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

use facade_base::model::agent::WaitKind;
use facade_base::programs::direct_command;
use facade_base::system::{SYSTEM, System, env_var};
use facade_kernel::interface::reading::{CliState, Frame, Page, Pattern, Reading};
use facade_kernel::interface::{Env, Program};
use regex::Regex;
use serde::Deserialize;

/// What Muse Code draws around its input frame, by which its screen is read.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {
    /// A line shown while the CLI works.
    working: NonEmpty<Pattern>,
    /// What starts the input line.
    prompt: String,
    /// What follows the prompt before text.
    gap: String,
    /// The upper edge of the input frame.
    upper: Pattern,
    /// The lower edge of the input frame.
    lower: Pattern,
    /// The one line under the frame, which completes it.
    frame_footer: Pattern,
    /// The working line without its mark, which counts only where it reaches the screen's right
    /// edge.
    squeezed_working: Pattern,
    /// A usage warning, which may stand between the working line and the frame.
    usage: Pattern,
    /// Queued input, which may stand there too.
    queued: Pattern,
    /// What starts the further lines of queued input, or a detail row under the working line.
    queue_continuation: String,
    /// The header above the frame of a new conversation.
    header: Pattern,
    /// What starts the line above an idle frame.
    idle_marks: NonEmpty<String>,
    /// What starts an answer, drawn bold.
    answer: String,
    /// The sign-in choices, all of which show while the CLI waits for a sign-in.
    sign_in: NonEmpty<Pattern>,
    /// The question whether to trust the workspace.
    trust: Pattern,
}

/// The name of the run's MCP server. Muse Code does not start with two servers of one name. Versions
/// 0.1.0 and 0.1.1 used this name only beside another installation's `facade` server, with a number
/// after it where it was taken too.
const MANAGED_ALIAS: &str = "facade_managed";

/// The environment variable that tells the approval hook the name of the run's MCP server. A run
/// that 0.1.0 or 0.1.1 started can lack it, and its server is `facade`.
const MANAGED_SERVER: &str = "FACADE_MUSE_MANAGED_SERVER";

// Muse Code's installer puts a batch wrapper on PATH; the native program it runs stands in its
// place.
impl Program for Driver {
    fn command(&self, found: Option<&Path>, env: &Env, folder: &Path) -> Option<Vec<String>> {
        let file = found?;
        let is_cmd = (file.extension()).is_some_and(|it| it.eq_ignore_ascii_case("cmd"));
        Some(
            (SYSTEM == System::Windows && is_cmd)
                .then(|| command(file, env))
                .flatten()
                .unwrap_or_else(|| direct_command(file, env, folder)),
        )
    }
}

// Some Muse Code builds send no state reports, so its screen is read until it reports, around its
// input frame: working while its working line stands above the frame, idle in its known resting
// layout, and waiting for the person while a sign-in or trust question stands in place of the
// frame.
impl Reading for Driver {
    fn state(
        &self,
        frame: &Frame,
        reported: Option<&CliState>,
        written: Option<&dyn Fn(usize) -> bool>,
    ) -> Option<CliState> {
        match reported {
            None => Some(self.shown_state(frame).unwrap_or(CliState::Unrecognized)),
            // MSG-48. The question may have ended a reply. Only the prompt and both borders
            // drawn together after the report can establish that. The footer may arrive later.
            Some(CliState::Blocked {
                kind: Some(WaitKind::Question),
                ..
            }) => {
                let written = written?;
                let page = Page::of(frame);
                let (upper, lower) = self.frame_rows(&page, false)?;
                let mut rows = (0..frame.rows.len()).filter(|&i| i == 0 || !frame.continues[i]);
                (rows.nth(upper).is_some_and(written)
                    && rows.next().is_some_and(written)
                    && rows.nth(lower - upper - 2).is_some_and(written)
                    && self.over_frame(&page, upper) == Some(CliState::Idle))
                .then_some(CliState::Done)
            }
            Some(_) => None,
        }
    }
}

// The batch wrapper that Muse Code's installer puts on PATH, and the native program it runs.

/// The line of Muse Code's installer's wrapper that runs its script with every argument.
static WRAPPER_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)-File\s+"%~dp0\.muse-launcher\.ps1"\s+%\*"#)
        .expect("Muse Code's wrapper pattern is valid")
});

/// A version of Muse Code as its installer names it in `.muse-version`.
static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\d+\.\d+\.\d+-R\d+(?:\.\d+)?$").expect("Muse Code's version pattern is valid")
});

/// Muse Code's installer's wrapper: the native program its script would run,
/// `muse-bin-<version>.exe` beside it, for the version `.muse-version` names, where the channel
/// the installer chose (`.muse-channel`, else `muse-stable`) is the one `MUSE_CHANNEL` asks for.
/// None for any other file.
fn command(file: &Path, env: &BTreeMap<String, String>) -> Option<Vec<String>> {
    if !WRAPPER_LINE.is_match(&std::fs::read_to_string(file).ok()?) {
        return None;
    }
    let folder = file.parent()?;
    let script = std::fs::read_to_string(folder.join(".muse-launcher.ps1")).ok()?;
    if !script.contains("function Get-ActiveBinary")
        || !script.contains(r#""muse-bin-$version.exe""#)
    {
        return None;
    }
    let version = std::fs::read_to_string(folder.join(".muse-version")).ok()?;
    let version = version.trim();
    if !VERSION.is_match(version) {
        return None;
    }
    let chosen = std::fs::read_to_string(folder.join(".muse-channel"));
    let chosen = chosen.as_deref().map_or("muse-stable", str::trim);
    let asked = env_var(env, "MUSE_CHANNEL")
        .map(str::trim)
        .filter(|channel| !channel.is_empty())
        .unwrap_or("muse-stable");
    let program = folder.join(format!("muse-bin-{version}.exe"));
    (chosen == asked && program.is_file()).then(|| vec![program.to_string_lossy().into_owned()])
}

impl Driver {
    fn shown_state(&self, frame: &Frame) -> Option<CliState> {
        let page = Page::of(frame);
        match self.frame_rows(&page, true) {
            Some((upper, _)) => self.over_frame(&page, upper),
            None => self.instead_of_frame(&page),
        }
    }

    /// The borders of the input box. From the bottom up, the box has a footer, the only
    /// line with text under it; its lower rule; blank or indented lines; its prompt line; its upper
    /// rule.
    fn frame_rows(&self, page: &Page, need_footer: bool) -> Option<(usize, usize)> {
        let (top, bottom) = (&self.upper, &self.lower);
        let (mark, gap) = (self.prompt.as_str(), self.gap.as_str());
        let last = &self.frame_footer;
        for lower in (2..page.len()).rev() {
            if !bottom.is_match(page.text(lower)) {
                continue;
            }
            let under: Vec<&str> = (lower + 1..page.len())
                .filter(|&at| !page.blank(at))
                .map(|at| page.text(at))
                .collect();
            let footed = matches!(under.as_slice(), [footer] if last.is_match(footer));
            let Some(prompt) = (1..lower).rfind(|&at| !page.blank(at) && !page.indented(at)) else {
                continue;
            };
            let upper = prompt - 1;
            if (!need_footer || footed)
                && is_prompt(page.text(prompt), mark, gap)
                && top.is_match(page.text(upper))
            {
                return Some((upper, lower));
            }
        }
        None
    }

    /// The state over a whole frame whose upper rule is line `upper`. Working while the working
    /// line stands over it, with at most the rows hung under it, a usage warning and queued input
    /// between; idle under the CLI's header, a question it answered, the last line of an earlier
    /// conversation, or an answer whose start scrolled above the screen.
    fn over_frame(&self, page: &Page, upper: usize) -> Option<CliState> {
        let (usage, queued_input) = (&self.usage, &self.queued);
        let continuation = self.queue_continuation.as_str();
        let bold_mark = self.answer.as_str();
        // A usage warning wider than the screen goes on over as many rows as the CLI wrapped it
        // onto: under its first line, each line that holds the rest of the line over it. Queued
        // input may stand right under the warning and is never part of it.
        let warning = |at: usize| {
            let mut line = at;
            while !usage.is_match(page.text(line)) {
                if queued_input.is_match(page.text(line)) || !page.wraps_on(line) {
                    return false;
                }
                line -= 1;
            }
            true
        };
        let passable = |at: usize| page.blank(at) || warning(at);
        let mut nearest = page.climb(upper.checked_sub(1), passable);
        let queue = page.climb(nearest, |at| {
            page.indented(at) || page.text(at).starts_with(continuation)
        });
        let queued = matches!(queue, Some(at) if queued_input.is_match(page.text(at)));
        if queued {
            nearest = page.climb(queue.and_then(|at| at.checked_sub(1)), passable);
        }
        let nearest = nearest.filter(|&at| page.whole(at))?;
        let bold = |at: usize| page.cells(at).next().is_some_and(|cell| cell.bold);
        let answer = |at: usize| bold(at) && page.text(at).starts_with(bold_mark);
        // A working line with its mark squeezed out fills its row to the screen's right edge.
        let to_edge = |at: usize| page.cells(at).last().is_some_and(|cell| cell.text() != " ");
        let squeezed = |at: usize| self.squeezed_working.is_match(page.text(at)) && to_edge(at);
        let shows_working = |at: usize| {
            let mut patterns = self.working.iter();
            patterns.any(|pattern| pattern.is_match(page.text(at)))
        };
        let working = |at: usize| (shows_working(at) || squeezed(at)) && !answer(at);
        // Right under its working line, the CLI can hang indented rows, as the summary of what it
        // is thinking about, or a detail row that starts as the rest of queued input does, with
        // indented rows under it: a hook that runs, a running command's hint, or the start of its
        // output.
        let over_hung = page
            .climb(Some(nearest), |at| page.indented(at))
            .and_then(|at| {
                let detail = page.text(at).starts_with(continuation);
                at.checked_sub(usize::from(detail))
            });
        if over_hung.is_some_and(|at| page.whole(at) && working(at)) {
            return Some(CliState::Working);
        }
        if queued {
            return None;
        }
        let text = page.text(nearest);
        let resting = [&self.header, &self.trust]
            .into_iter()
            .chain(self.sign_in.iter())
            .any(|pattern| pattern.is_match(text));
        if resting {
            return Some(CliState::Idle);
        }
        // MSG-48: an answer taller than the screen leaves only its indented lines over the frame,
        // its marker scrolled away, and no working line stands over the frame.
        let Some(start) = page.climb(Some(nearest), |at| page.indented(at) || page.blank(at))
        else {
            return Some(CliState::Idle);
        };
        if !page.whole(start) {
            return None;
        }
        let marked =
            (self.idle_marks.iter()).any(|mark| page.text(start).starts_with(mark.as_str()));
        (marked || answer(start)).then_some(CliState::Idle)
    }

    /// The state with no whole frame: waiting for the person while the CLI asks them to sign in or
    /// to trust the workspace. Part of a frame on the screen means such a question is left from
    /// before.
    fn instead_of_frame(&self, page: &Page) -> Option<CliState> {
        let (top, mark, gap) = (&self.upper, self.prompt.as_str(), self.gap.as_str());
        let shows =
            |pattern: &Pattern| (0..page.len()).any(|at| page.matched(pattern, at).is_some());
        let part_of_frame = page
            .texts()
            .any(|text| top.is_match(text) || is_prompt(text, mark, gap));
        if part_of_frame {
            None
        } else if self.sign_in.iter().all(shows) {
            Some(CliState::waits(WaitKind::Auth))
        } else if shows(&self.trust) {
            Some(CliState::waits(WaitKind::Permission))
        } else {
            None
        }
    }
}

/// Whether `text` is a prompt line: the prompt, alone or followed by `gap`.
fn is_prompt(text: &str, prompt: &str, gap: &str) -> bool {
    match text.strip_prefix(prompt) {
        Some(rest) => rest.is_empty() || rest.starts_with(gap),
        None => false,
    }
}

/// Require at least one pattern or marker per list. An empty sign-in list would make `all` succeed
/// even without a sign-in prompt.
#[derive(Deserialize)]
#[serde(try_from = "Vec<T>")]
struct NonEmpty<T>(Vec<T>);

impl<T> TryFrom<Vec<T>> for NonEmpty<T> {
    type Error = &'static str;

    fn try_from(items: Vec<T>) -> Result<NonEmpty<T>, &'static str> {
        if items.is_empty() {
            return Err("working, idle_marks and sign_in must each contain at least one item");
        }
        Ok(NonEmpty(items))
    }
}

impl<T> NonEmpty<T> {
    fn iter(&self) -> std::slice::Iter<'_, T> {
        self.0.iter()
    }
}

#[cfg(test)]
mod tests {
    use facade_base::model::agent::WaitKind;
    use facade_base::test_support::TestFolder;
    use facade_kernel::interface::reading::{CliState, state};
    use facade_screen::Screen;
    use serde_json::json;

    use super::*;
    use crate::test_support::recorded;
    use crate::test_support::{
        breaks_lines_with, built_in, edited, expected, read_over, read_state, wait_on,
        waits_without_its_composer, written,
    };

    /// Muse Code's installer's wrapper starts its selected native version, never another
    /// channel's or an arbitrary wrapper's.
    #[test]
    fn the_wrapper_starts_its_selected_native_program() {
        let temp = TestFolder::new("rules-muse-wrapper");
        let (wrapper, program) = (
            temp.join("muse.cmd"),
            temp.join("muse-bin-1.4.14-R7309.1.exe"),
        );
        std::fs::write(&wrapper, "@echo off\r\n\"%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -NoProfile -ExecutionPolicy Bypass -File \"%~dp0.muse-launcher.ps1\" %*\r\nexit /b %ERRORLEVEL%\r\n").unwrap();
        std::fs::write(
            temp.join(".muse-launcher.ps1"),
            "function Get-ActiveBinary { $binary = Join-Path $Dir \"muse-bin-$version.exe\" }",
        )
        .unwrap();
        std::fs::write(temp.join(".muse-version"), "1.4.14-R7309.1\n").unwrap();
        std::fs::write(&program, "native").unwrap();
        let none = BTreeMap::new();
        assert_eq!(
            command(&wrapper, &none),
            Some(vec![program.to_string_lossy().into_owned()])
        );
        let canary: BTreeMap<String, String> =
            [("MUSE_CHANNEL".to_string(), "muse-canary".to_string())].into();
        assert_eq!(command(&wrapper, &canary), None);
        std::fs::write(&wrapper, "@echo off\r\nmy-own-launcher %*\r\n").unwrap();
        assert_eq!(command(&wrapper, &none), None);
    }

    fn shown(cols: u16, rows: u16, output: &str) -> Option<CliState> {
        let mut screen = Screen::new(cols, rows, 100);
        screen.feed(output.as_bytes());
        read_state(built_in("muse"), &screen.view().into())
    }

    const IDLE: &str =
        "  Muse Code 1.4.14\r\n\r\n────────\r\n❯ \r\n────────\r\n  model · effort · folder";

    #[test]
    fn a_clipped_line_above_muse_s_frame_is_no_evidence() {
        let working = "◈ Thinking (3s · esc to interrupt)\r\n────────\r\n❯ \r\n────────\r\n  model \
                       · effort · folder";
        assert_eq!(shown(40, 8, IDLE), Some(CliState::Idle));
        assert_eq!(shown(40, 8, working), Some(CliState::Working));
        // The working line continues a row scrolled out above: its beginning is not known.
        let clipped = format!("{}{working}", "x".repeat(40));
        assert_eq!(shown(40, 5, &clipped), None);
    }

    /// MSG-48. A few minutes after its answer, Muse Code 1.4.28 adds a recap over its frame, whose
    /// mark is not bold as an answer's is. A line of the same look with other words is no evidence.
    #[test]
    fn msg_48_muse_is_idle_under_its_recap() {
        let read = |last: &str| {
            let output = format!(
                "❯ Reply with one word.\r\n\r\n\x1b[1m◆ \x1b[mReceived\r\n\r\n{last}\r\n\r\n── Voice \
                 input (Alt+V to start) ────────\r\n❯ \r\n{}\r\n  model · effort · folder",
                "─".repeat(40)
            );
            shown(80, 20, &output)
        };
        let recap = "◆ Recap: The goal is to acknowledge the message. The next action is to wait\r\n         \
                     for further instructions.";
        assert_eq!(read(recap), Some(CliState::Idle));
        assert_eq!(
            read(&format!(
                "{recap}\r\n\r\n◈ Thinking (3s · esc to interrupt)"
            )),
            Some(CliState::Working)
        );
        assert_eq!(read("◆ Something else"), None);
    }

    #[test]
    fn only_rows_muse_wrapped_from_its_usage_warning_count_as_the_warning() {
        let read = |above: &str, warning: &str, under: &str| {
            let output = format!(
                "{above}\r\n\r\n{warning}\r\n{under}\r\n────────\r\n❯ \r\n────────\r\n  model · \
                 effort · folder"
            );
            shown(37, 12, &output)
        };
        let working = "◈ Thinking (3s · esc to interrupt)";
        // It reaches column 36 of 37: the next word, even one character, does not fit.
        let full = "⚠ Usage running low · week: 21% left";
        assert_eq!(
            read(working, full, "· resets 4:00 PM · /usage"),
            Some(CliState::Working)
        );
        assert_eq!(
            read(working, full, " · resets 4:00 PM · /usage"),
            Some(CliState::Working),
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
            Some(CliState::Working)
        );
        assert_eq!(read("• Hello.", full, "◆ Queued input"), None);
        assert_eq!(read("• Hello.", full, ""), Some(CliState::Idle));
    }

    #[test]
    fn a_working_line_cut_short_is_working_and_an_answer_never_is() {
        let read = |over: &str| {
            let output = format!("{over}\r\n\r\n────────\r\n❯ \r\n────────\r\n  m · e · f");
            shown(30, 8, &output)
        };
        assert_eq!(
            read("◆ Double checking (3s · esc to"),
            Some(CliState::Working)
        );
        assert_eq!(
            read("◇ Thinking (12s · esc to inter"),
            Some(CliState::Working)
        );
        assert_eq!(
            read("◈ Thinking (1m 5s · esc to int"),
            Some(CliState::Working)
        );
        // An answer starts with the same mark drawn bold, whatever its words.
        assert_eq!(
            read("\x1b[1m◆\x1b[22m Waited (3s · esc to"),
            Some(CliState::Idle)
        );
        assert_eq!(read("\x1b[1m◆\x1b[22m OK"), Some(CliState::Idle));
        assert_eq!(
            read("◆ send_message(to=a1) · faca"),
            None,
            "a tool call is no working line"
        );
    }

    /// MSG-48. Until Muse Code reports its state, the driver returns a state even for an empty
    /// frame.
    #[test]
    fn msg_48_the_screen_gives_the_state_until_the_cli_reports() {
        let question = CliState::waits(WaitKind::Question);
        assert_eq!(read_over("muse", IDLE), [Some(question), None]);
        assert_eq!(read_over("muse", ""), [None]);
        // A screen that shows nothing known leaves no state.
        assert_eq!(shown(80, 24, ""), None);
    }

    /// MSG-48. Muse Code reports a question also when it ends a reply with one. The turn has ended
    /// where its input shows at rest. Over any other recorded screen the question waits.
    #[test]
    fn a_question_that_ends_its_answer_is_a_finished_turn() {
        let cli = built_in("muse");
        for screen in recorded::screens("muse", "state", "muse") {
            let frame: Frame = recorded::view_of(&screen).into();
            let wait = CliState::waits(WaitKind::Question);
            assert_eq!(state(cli, &frame, Some(&wait), None), None, "an old screen");
            let written = |_: usize| true;
            let rests = screen["expect"] == "idle";
            let question = state(cli, &frame, Some(&wait), Some(&written));
            assert_eq!(
                question,
                rests.then_some(CliState::Done),
                "{}",
                screen["label"]
            );
            let permission = CliState::waits(WaitKind::Permission);
            assert_eq!(state(cli, &frame, Some(&permission), Some(&written)), None);
        }
    }

    // Muse Code's state on recorded screens, and on screens made from their rows.

    #[test]
    fn the_recorded_screens_show_every_state_it_reads() {
        let shown = ["blocked:auth", "blocked:permission", "idle", "working"];
        assert_eq!(expected("muse"), shown);
    }

    /// MSG-48: Muse Code 1.4.25 prints what `/usage` shows as a card in the conversation, over a live
    /// input box. With the card's bottom border right over the frame, it waits for the person and reads
    /// as idle; an answer or a working line after the card reads as it does anywhere else.
    #[test]
    fn msg_48_muse_s_usage_card_reads_idle() {
        let cli = built_in("muse");
        let screens = recorded::screens("muse", "state", "muse");
        for (name, state) in [
            ("win32/usage-card", CliState::Idle),
            ("darwin/usage-card-over-a-draft", CliState::Idle),
            ("darwin/answer-after-a-usage-card", CliState::Idle),
            ("darwin/working-after-a-usage-card", CliState::Working),
        ] {
            let label = format!("muse-1.4.25-{name}");
            let screen = screens
                .iter()
                .find(|screen| screen["label"] == label.as_str())
                .unwrap();
            let read = read_state(cli, &recorded::view_of(screen).into());
            assert_eq!(read, Some(state), "{label}");
        }
    }

    /// The reading after each output record of the daemon screen log `log` from `cases/state`,
    /// recorded at `cols` by `rows`, with the screen's top row.
    fn replay_states(cli: &str, log: &str, (cols, rows): (u16, u16)) -> Vec<(String, String)> {
        let data = std::fs::read(recorded::case(cli, &format!("state/{log}"))).unwrap();
        let cli = built_in(cli);
        let mut rest = data
            .strip_prefix(b"facade screen log\n".as_slice())
            .unwrap();
        let mut screen = facade_screen::Screen::new(cols, rows, 0);
        let mut readings = Vec::new();
        while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
            let length = std::str::from_utf8(&rest[..end]).unwrap();
            let length = length.strip_prefix("output ").unwrap().parse().unwrap();
            let (bytes, after) = rest[end + 1..].split_at(length);
            screen.feed(bytes);
            rest = &after[1..];
            let view = Frame::from(screen.view());
            let top = view.rows[0].iter().map(|cell| cell.text()).collect();
            readings.push((written(read_state(cli, &view)), top));
        }
        readings
    }

    /// MSG-48: Muse Code 1.4.25 on Windows, 131 columns wide, reasoned about a question. It hung a line
    /// that summed up its thought, indented, under its working line, and the screen read as nothing, so
    /// the agent showed no work while it worked.
    #[test]
    fn a_working_line_counts_over_the_summary_of_its_thought() {
        let readings = replay_states("muse", "muse-1.4.25-win32-thinking-summary.log", (131, 40));
        let first_work = readings
            .iter()
            .position(|(read, _)| read == "working")
            .unwrap();
        let idle = 1 + readings
            .iter()
            .rposition(|(read, _)| read != "idle")
            .unwrap();
        let wrong: Vec<_> = (first_work..idle)
            .filter(|&at| readings[at].0 != "working")
            .collect();
        assert!(
            idle < readings.len(),
            "the finished turn does not read idle"
        );
        assert!(
            wrong.is_empty(),
            "records not working after the first: {wrong:?}"
        );
    }

    /// MSG-48: Muse Code 1.4.25 on Windows at 120 by 30, recorded in a stress run, counted from 1 to
    /// 300 as asked. Its answer outgrew the screen, so only indented lines stood over the frame and the
    /// answer's `◆ ` marker had scrolled away. The working line stood over the frame until the turn
    /// ended, and the frame without it read as nothing, so the agent stayed Unknown.
    #[test]
    fn an_answer_taller_than_the_screen_reads_idle_once_its_working_line_goes() {
        let readings = replay_states("muse", "muse-1.4.25-win32-long-answer.log", (120, 30));
        let scrolled = |top: &str| top.trim().parse::<u32>().is_ok();
        let first_work = readings.iter().position(|(read, _)| read == "working");
        let idle = readings
            .iter()
            .rposition(|(read, _)| read != "idle")
            .unwrap()
            + 1;
        assert!(first_work.is_some_and(|work| work < idle));
        assert!(
            readings[first_work.unwrap()..idle]
                .iter()
                .all(|(read, _)| read == "working" || read == "none"),
            "nothing in the turn reads idle"
        );
        assert!(
            readings[..idle]
                .iter()
                .any(|(read, top)| read == "working" && scrolled(top)),
            "the working line over the same tall answer reads working"
        );
        assert!(idle < readings.len() && readings[idle..].iter().all(|(_, top)| scrolled(top)));
    }

    /// Muse Code 1.4.25 on Windows, recorded at 120 by 30 and at 40 by 40 while it worked: right under
    /// its working line it hangs a detail row that starts with `└`, for a hook that runs, a running
    /// command's hint, or the start of the command's output with indented rows under it. Each reads as
    /// working. Made from those rows, not recorded: the working line right over a `└` row reads as
    /// working, and with a blank row between them as nothing; a command's result row reads as nothing,
    /// with or without its output under it and with a working line left above it; and an answer that
    /// quotes a working line over a `└` row reads as idle.
    #[test]
    fn a_working_line_reads_over_the_detail_row_under_it() {
        let cli = built_in("muse");
        let screens = recorded::screens("muse", "state", "muse");
        for name in [
            "working-line-over-a-session-start-hook",
            "working-line-over-a-prompt-hook",
            "running-command-over-a-tool-hook",
            "running-command-over-its-background-hint",
            "running-command-over-its-output",
            "working-line-over-a-stop-hook",
            "working-line-over-a-stop-hook-40-cols",
            "running-command-over-its-background-hint-40-cols",
        ] {
            let label = format!("muse-1.4.25-win32/{name}");
            let screen = screens
                .iter()
                .find(|screen| screen["label"] == label.as_str())
                .unwrap();
            let read = read_state(cli, &recorded::view_of(screen).into());
            assert_eq!(read, Some(CliState::Working), "{label}");
        }
        let border = "─".repeat(120);
        let read = |transcript: &str| {
            let mut screen = facade_screen::Screen::new(120, 30, 0);
            screen.feed(
                format!(
                    "\r\n  Muse Code 1.4.25\r\n\r\n{transcript}\r\n\r\n{border}\r\n❯ \r\n{border}\r\n  \
                     muse-ember-1.0 · none · C:\\scratch\\work · Launch overrides"
                )
                .as_bytes(),
            );
            read_state(cli, &screen.view().into())
        };
        let working = "◇ Working (6s · esc to interrupt)";
        let hook = "└ Hooks running · Stop · 0s";
        assert_eq!(
            read(&format!("{working}\r\n{hook}")),
            Some(CliState::Working)
        );
        assert_eq!(read(&format!("{working}\r\n\r\n{hook}")), None);
        let thinking = "◇ Thinking (6s · esc to interrupt)";
        let ran = "◆ Ran command · Print each addition step · ✓ · 1.1s · ctrl+o";
        let output = "└ … +40 lines\r\n  step 41 : 1517\r\n  step 42 : 1554";
        assert_eq!(read(&format!("{thinking}\r\n{ran}")), None);
        assert_eq!(read(&format!("{thinking}\r\n{ran}\r\n{output}")), None);
        assert_eq!(
            read(
                "\x1b[1m◆\x1b[22m It printed:\r\n  ◇ Working (6s · esc to interrupt)\r\n  └ Hooks running · Stop · 0s"
            ),
            Some(CliState::Idle)
        );
    }

    /// Muse Code 1.4.25 on Windows, recorded at 40 by 40 while a command ran for 10 seconds: once its
    /// time took a second digit, the running command's line was wider than the screen even with its
    /// words shortened, and Muse squeezed out the mark at its start, with and without the hint under
    /// it. Both read as working. Made from that line, not recorded, none of these reads as working: a
    /// finished turn's answer that quotes it on its first line, on a line of its own short of the
    /// screen's right edge, or indented as Muse indents an answer's text; the person's own message
    /// ending the same way and filling its row, while Muse waits for them, right over the frame or over
    /// a `└` row; and a command's result row.
    #[test]
    fn a_running_command_reads_as_working_with_its_mark_squeezed_out() {
        let cli = built_in("muse");
        let screens = recorded::screens("muse", "state", "muse");
        for name in [
            "running-command-without-its-mark-over-its-hint-40-cols",
            "running-command-without-its-mark-40-cols",
        ] {
            let label = format!("muse-1.4.25-win32/{name}");
            let screen = screens
                .iter()
                .find(|screen| screen["label"] == label.as_str())
                .unwrap();
            let read = read_state(cli, &recorded::view_of(screen).into());
            assert_eq!(read, Some(CliState::Working), "{label}");
        }
        let read = |cols: usize, transcript: &str| {
            let border = "─".repeat(cols);
            let mut screen = facade_screen::Screen::new(cols as u16, 24, 0);
            screen.feed(
                format!(
                    "\r\n  Muse Code 1.4.25\r\n\r\n{transcript}\r\n\r\n{border}\r\n❯ \r\n{border}\r\n  \
                     muse-ember-… · none · Launch overrides"
                )
                .as_bytes(),
            );
            read_state(cli, &screen.view().into())
        };
        let line = "Run … — running (10s · esc to interrupt)";
        assert_eq!(read(40, line), Some(CliState::Working));
        let answer = "\x1b[1m◆\x1b[22m It showed:";
        assert_eq!(read(120, &format!("{answer} {line}")), Some(CliState::Idle));
        assert_eq!(read(120, &format!("{answer}\r\n{line}")), None);
        assert_eq!(
            read(120, &format!("{answer}\r\n  {line}")),
            Some(CliState::Idle)
        );
        let message = "❯ Run — running (10s · esc to interrupt)";
        assert_eq!(read(40, message), Some(CliState::Idle));
        assert_eq!(
            read(40, &format!("{message}\r\n└ Hooks running · Stop · 0s")),
            None
        );
        assert_eq!(read(40, "◆ Ran command · Run sleep com… · ✓ · 11s"), None);
    }

    /// A CLI may move its cursor by tabs. One over a blank cell leaves it blank, and the screen reads as
    /// it did.
    #[test]
    fn a_tab_over_blank_cells_changes_no_state() {
        let cli = built_in("muse");
        let border = "─".repeat(60);
        let state = |moved: &str| {
            let mut screen = facade_screen::Screen::new(60, 10, 0);
            screen.feed(
                format!(
                    "\r\n  Muse Code 1.4.25\r\n\r\n{border}\r\n❯ \r\n{border}\r\n  \
                     muse-example-1.0 · /work/probe · Launch overrides\
                     \x1b[2;1H{moved}\x1b[7;1H{moved}\x1b[5;3H"
                )
                .as_bytes(),
            );
            read_state(cli, &screen.view().into())
        };
        assert_eq!(state(""), Some(CliState::Idle));
        assert_eq!(state("\t"), Some(CliState::Idle));
    }

    #[test]
    fn msg_30_a_screen_its_status_patterns_read_as_blocked_is_a_wait() {
        let border = "─".repeat(60);
        let frame = format!("{border}\r\n❯ \r\n{border}\r\n  model · effort · folder");
        let sign_in = " Log in with browser\r\n Set an API key";
        waits_without_its_composer("muse", sign_in, WaitKind::Auth, &frame);
        waits_without_its_composer(
            "muse",
            "Do you trust this workspace?",
            WaitKind::Permission,
            &frame,
        );
    }

    /// MSG-59. Dialogs that no recording holds, in the words an earlier version of the rules had
    /// for them.
    #[test]
    fn msg_59_dialogs_that_no_recording_holds() {
        let theme = "  ↑↓ move · enter save · esc go back";
        let rows = ["  Theme", "", "⟩ Dark", "  Light", "", theme];
        assert!(wait_on("muse", 80, &rows).is_some());
    }

    #[test]
    fn a_console_line_break_goes_as_the_key_the_rule_names() {
        breaks_lines_with("muse", "Shift+Enter");
    }

    /// Muse Code needs a working pattern, an idle marker and a sign-in pattern.
    #[test]
    fn an_own_section_that_cannot_be_used_is_refused() {
        for path in ["/own/working", "/own/idle_marks", "/own/sign_in"] {
            let refused = edited("muse", path, Some(json!([]))).unwrap_err();
            let key = path[1..].replace('/', ".");
            let problem = "working, idle_marks and sign_in must each contain at least one item";
            assert!(
                refused.contains(&format!(": {key}: {problem}")),
                "{path}: {refused}"
            );
        }
    }
}
