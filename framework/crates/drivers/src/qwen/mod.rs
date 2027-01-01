//! Qwen Code. It reports its state over OSC 7501. Its dialogs and shell mode hold delivery even when
//! the last report was idle (MSG-59).

mod launch;
mod session;

use std::path::{Path, PathBuf};

use facade_base::model::agent::WaitKind;
use facade_base::system::{env_var, home_folder_in};
use facade_kernel::interface::hooks::{Hook, HookOutcome, session_start};
use facade_kernel::interface::reading::{Frame, Reading, Ready};
use facade_kernel::interface::tools::Tools;
use facade_kernel::interface::{Env, Program};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {}

impl Program for Driver {}

impl Tools for Driver {
    /// Ignores the hooks of a Qwen Code that the agent started in its shell. It inherits the run's
    /// settings, and a nonempty `QWEN_CODE` tells it from the run's own.
    fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
        if env_var(hook.env, "QWEN_CODE").is_some_and(|value| !value.is_empty()) {
            return HookOutcome::default();
        }
        session_start(hook)
    }
}

impl Reading for Driver {
    /// MSG-28. Qwen Code reports idle before it draws its input box. Until then, a spinner with a few
    /// words, such as "Initializing...", is the last line of the screen. While it works, the spinner is
    /// above the box.
    ///
    /// MSG-33. While its terminal does not have the focus, Qwen Code hides its cursor, so nothing
    /// shows where a message would go. The report that the focus is back brings the cursor into the
    /// input again.
    fn before_typing(&self, frame: &Frame) -> Ready {
        let mut lines = frame.lines().iter().rev().map(|line| line.trim());
        let starting = lines
            .find(|line| !line.is_empty())
            .is_none_or(|line| line.starts_with(|sign| matches!(sign, '⠁'..='⣿')));
        if !starting && !frame.cursor_visible {
            return Ready::After("\x1b[I");
        }
        Ready::unless(starting)
    }

    /// MSG-59. In shell mode, the sign of the input box is `!`. A sign starts in the column of the
    /// box's borders, and text starts further right, in the box and in the conversation. So the
    /// box's sign is the last row over its lower border that starts in the border's column. In a low
    /// window without the lower border, it is right under the upper one.
    fn shown_wait(&self, frame: &Frame) -> Option<WaitKind> {
        let column = |row: &str| row.len() - row.trim_start().len();
        let border = |row: &str| row.trim().starts_with('─') && row.trim().ends_with('─');
        let rows = frame.lines();
        let last = rows.iter().rposition(|row| border(row))?;
        let own = |row: &String| !row.trim().is_empty() && column(row) == column(&rows[last]);
        let over = rows[..last].iter().rposition(own);
        // The list of shortcuts opens under a whole box and starts with `!` too.
        let whole = over.is_some_and(|at| at > 0 && border(&rows[at - 1]));
        let under = (!whole).then_some(last + 1);
        let mut signs = over.into_iter().chain(under).filter_map(|at| rows.get(at));
        let shell = |row: &String| row.split_whitespace().next() == Some("!");
        signs.any(shell).then_some(WaitKind::Unknown)
    }
}

/// The folder of the person's settings: the one `QWEN_HOME` names, else `~/.qwen`.
fn config_dir(env: &Env, cwd: &Path) -> Option<PathBuf> {
    let named = env_var(env, "QWEN_HOME").and_then(|path| folder(path, env, cwd));
    named.or_else(|| Some(home_folder_in(env)?.join(".qwen")))
}

/// The folder that `path` names. It starts at the home after `~`, else at `cwd` unless it is
/// absolute. None where `path` is blank.
fn folder(path: &str, env: &Env, cwd: &Path) -> Option<PathBuf> {
    let path = path.trim();
    let below_home = (path.strip_prefix('~'))
        .filter(|rest| rest.is_empty() || rest.starts_with(['/', '\\']))
        .map(|rest| rest.trim_start_matches(['/', '\\']));
    match (below_home, home_folder_in(env)) {
        (Some(rest), Some(home)) => Some(home.join(rest)),
        _ => (!path.is_empty()).then(|| cwd.join(path)),
    }
}

#[cfg(test)]
mod tests {
    use facade_kernel::interface::reading::{Ready, before_typing, read_wait};
    use facade_kernel::interface::session::SessionChange;
    use facade_screen::Screen;
    use serde_json::json;

    use super::WaitKind;
    use crate::test_support::{ID, built_in, on_hook};

    /// START-17. A nested run's hook leaves the run's recorded session unchanged.
    #[test]
    fn start_17_a_nested_run_reports_no_session() {
        let input = json!({ "hook_event_name": "SessionStart", "session_id": ID }).to_string();
        let reported = |variables: &[(&str, &str)]| {
            on_hook("qwen", "session-start", &input, variables).session
        };
        assert_eq!(reported(&[("QWEN_CODE", "1")]), SessionChange::Ignore);
        for run in [&[][..], &[("QWEN_CODE", "")]] {
            assert!(matches!(reported(run), SessionChange::Set(_)), "{run:?}");
        }
    }

    /// MSG-28. The spinner of a start has nothing below it, and that of a turn has the input box.
    #[test]
    fn msg_28_a_spinner_on_the_last_line_holds_startup() {
        let rule = "─".repeat(76);
        for (screen, starting) in [
            (String::new(), true),
            ("  ➜ app\r\n  ⠋ Initializing...\r\n\r\n".into(), true),
            ("  ⠋ 正在初始化...".into(), true),
            (
                format!("  ⠋ (3s · esc to cancel)\r\n  {rule}\r\n  >\r\n  {rule}"),
                false,
            ),
            (
                format!("  {rule}\r\n  >   Type your message\r\n  {rule}\r\n  ➜ app"),
                false,
            ),
        ] {
            let mut view = Screen::new(80, 24, 0);
            view.feed(screen.as_bytes());
            let frame = view.view().into();
            assert_eq!(
                before_typing(built_in("qwen"), &frame) == Ready::NotYet,
                starting,
                "{screen}"
            );
        }
    }

    /// MSG-33. Qwen Code hides its cursor while its terminal does not have the focus.
    #[test]
    fn msg_33_a_hidden_cursor_needs_the_focus_before_a_message() {
        let rule = "─".repeat(76);
        let input = format!("  {rule}\r\n  >   Type your message\r\n  {rule}\r\n  ➜ app");
        for (screen, ready) in [
            (input.clone(), Ready::Yes),
            (format!("{input}\x1b[?25l"), Ready::After("\x1b[I")),
            ("  ⠋ Initializing...\x1b[?25l".into(), Ready::NotYet),
        ] {
            let mut view = Screen::new(80, 24, 0);
            view.feed(screen.as_bytes());
            let frame = view.view().into();
            assert_eq!(before_typing(built_in("qwen"), &frame), ready, "{screen}");
        }
    }

    /// MSG-59. While a dialog is open, a line with `❯` takes the input's place, in every language.
    #[test]
    fn msg_59_a_dialog_shell_mode_and_the_sign_in_page_hold_delivery() {
        let rule = "─".repeat(76);
        let footer = "➜ app · git:(main) · qwen3.8-flash";
        for (screen, holds) in [
            (format!("  {rule}\r\n  ❯\r\n  {rule}"), true),
            (format!("  {rule}\r\n  ❯ a draft\r\n  {rule}"), true),
            (format!("  {rule}\r\n  ❯ {rule}"), true),
            (
                format!("  {rule}\r\n  !   Type your message\r\n  {rule}\r\n  {footer}"),
                true,
            ),
            (
                format!("  {rule}\r\n  ! ls\r\n  {rule}\r\n  {footer}"),
                true,
            ),
            // A low window cuts off the lower border.
            (format!("  {rule}\r\n  ! ls"), true),
            (format!("  > a message\r\n  {rule}\r\n  ! ls"), true),
            // The upper border can name the session. The footer takes more rows in a narrow window.
            (
                format!(
                    "  {} notes ──\r\n  ! ls\r\n  {rule}{}",
                    "─".repeat(67),
                    "\r\n  ➜ app".repeat(7)
                ),
                true,
            ),
            (
                "  │ https://qwenlm.github.io/docs/tos-privacy/   │\r\n  └───┘".into(),
                true,
            ),
            ("  │ Enter 提交，Esc 返回      │\r\n  └───┘".into(), true),
            (
                format!("  {rule}\r\n  >   Type your message\r\n  {rule}\r\n  {footer}"),
                false,
            ),
            (
                format!("  {rule}\r\n  *   Type your message\r\n  {rule}\r\n  {footer}"),
                false,
            ),
            // The list of shortcuts, which `?` opens, starts under the box.
            (
                format!(
                    "  {rule}\r\n  *   Type your message\r\n  {rule}\r\n  ! for shell mode    \
                     ctrl+c to quit\r\n  / for commands      ctrl+j for newline ⏎"
                ),
                false,
            ),
            // The conversation quotes the signs.
            (
                format!("  ❯ npm test\r\n  ! ls\r\n\r\n  {rule}\r\n  >\r\n  {rule}"),
                false,
            ),
            // So do a message in the conversation and one in the input box. The lower border names
            // the approval mode or is plain.
            (
                format!(
                    "  > 📨 Message m1 from command line\r\n    !   Initialize the array\r\n  \
                     {rule}\r\n  * 📨 Message m2 from command line\r\n    \
                     !   Initialize the array\r\n    \
                     ! [rejected] main -> main (fetch first)\r\n  \
                     {} YOLO mode (tab to cycle) ──\r\n  {footer}",
                    "─".repeat(47)
                ),
                false,
            ),
            (
                format!(
                    "  {rule}\r\n  > 📨 Message m1 from command line\r\n    \
                     ! [rejected] main -> main (fetch first)\r\n  {rule}\r\n  {footer}"
                ),
                false,
            ),
        ] {
            let mut view = Screen::new(80, 24, 0);
            // The cursor is in the input, on the second row.
            view.feed(format!("{screen}\x1b[2;5H").as_bytes());
            let wait = read_wait(built_in("qwen"), &view.view().into());
            assert_eq!(wait, holds.then_some(WaitKind::Unknown), "{screen}");
        }
    }
}
