//! Kimi Code reports its state over OSC 7501. Dialogs and shell mode hold delivery even
//! when the last report was idle (MSG-59).

mod launch;
mod session;
mod tools;

use facade_kernel::interface::Program;
use facade_kernel::interface::reading::{Frame, Reading};
use facade_kernel::interface::tools::Tools;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {}

impl Program for Driver {}

impl Tools for Driver {}

impl Reading for Driver {
    // MSG-28. Before the input box shows, the screen is empty or holds only a spinner with its words,
    // such as "Preparing Kimi Code…" or "Restoring session…". The words can take several rows.
    fn still_starting(&self, frame: &Frame) -> bool {
        let lines: Vec<_> = frame.lines().iter().map(|line| line.trim()).collect();
        let shown = lines.join("\n");
        let shown = shown.trim();
        shown.is_empty()
            || shown.starts_with(|c| matches!(c, '⠁'..='⣿'))
                && shown.ends_with('…')
                && !shown.contains("\n\n")
    }
}

#[cfg(test)]
mod tests {
    use crate::test_support::{built_in, labeled, recorded::view_of, replays};
    use facade_base::model::agent::WaitKind;
    use facade_kernel::interface::reading::{read_wait, still_starting};
    use facade_screen::Screen;

    #[test]
    fn msg_28_an_empty_screen_or_a_lone_spinner_holds_startup() {
        let cli = built_in("kimi");
        let mut screen = labeled(
            "kimi",
            "state",
            "kimi",
            "kimi-2.10.2/fullscreen-restoring-session",
        );
        assert!(still_starting(cli, &view_of(&screen).into()));
        screen["rows"][1]["cells"] = "another line".into();
        assert!(!still_starting(cli, &view_of(&screen).into()));
        for (output, starting) in [
            ("", true),
            ("\r\n ⠋ Preparing Kimi Code…", true),
            ("\r\n ⠋ Preparing Kimi\r\n Code…", true),
            ("\r\n Preparing Kimi Code…", false),
            ("\r\n ⠋ Preparing Kimi Code…\r\n\r\n Model: K3.2…", false),
            ("\r\n ⠋ Working…\r\n ╭──╮\r\n │ >│\r\n ╰──╯", false),
        ] {
            let mut screen = Screen::new(80, 24, 0);
            screen.feed(output.as_bytes());
            assert_eq!(
                still_starting(cli, &screen.view().into()),
                starting,
                "{output:?}"
            );
        }
    }

    #[test]
    fn msg_59_shell_mode_and_dialogs_hold_delivery() {
        let cli = built_in("kimi");
        for (label, wait) in [
            ("shell-mode", Some(WaitKind::Unknown)),
            ("session-picker", Some(WaitKind::Question)),
            ("permission-write-down", Some(WaitKind::Permission)),
            // The menus that open while the person types a command or a file name. Their text in the
            // input box holds messages (MSG-29), and a paste opens no menu.
            ("slash-menu", None),
            ("at-menu", None),
            ("after-first-turn", None),
            ("typed-draft", None),
        ] {
            let screen = labeled(
                "kimi",
                "input",
                "kimi",
                &format!("kimi-2.10.2/fullscreen-{label}"),
            );
            assert_eq!(read_wait(cli, &view_of(&screen).into()), wait, "{label}");
        }
    }

    #[test]
    fn start_64_resume_drops_the_old_prompt_and_session() {
        replays(
            "kimi",
            &[
                (
                    &["--session", "old", "--model", "kept", "-p", "once"],
                    &["--model", "kept"],
                ),
                (&["-c", "--prompt=once"], &[]),
            ],
        );
    }
}
