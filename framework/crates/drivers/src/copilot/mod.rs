//! GitHub Copilot CLI.
//!
//! It is started as its program is found, and a run leaves nothing in a project or the home folder.

mod launch;
mod session;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use facade_base::model::agent::WaitKind;
use facade_base::model::error::ErrorBody;
use facade_base::system::{env_var, home_folder_in};
use facade_kernel::interface::Program;
use facade_kernel::interface::arguments::ArgsGrammar;
use facade_kernel::interface::reading::{Frame, Page, Pattern, Reading, Ready};
use facade_kernel::interface::tools::{NativeRelay, RelayOwner, Tools};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {
    /// The line, in bold, that says that the person is not signed in.
    signed_out: Pattern,
    /// The lines over and under the message input.
    input_edge: Pattern,
}

impl Program for Driver {}

impl Tools for Driver {
    /// Treats a relay without a run credential as part of this run only if Copilot started it
    /// directly.
    fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        Ok(match relay.helpers {
            [] => RelayOwner::Run,
            _ => RelayOwner::Other,
        })
    }
}

impl Reading for Driver {
    /// MSG-59. The sign-in notice stands over the input, with the folder's rows between them and no
    /// blank row. The conversation, whose scroll bar can stand alone on a row, can quote it.
    /// Without an input the notice counts on any row.
    fn shown_wait(&self, frame: &Frame) -> Option<WaitKind> {
        let page = Page::of(frame);
        let edge = |from| page.climb(from, |at| !self.input_edge.is_match(page.text(at)));
        let lower = edge(page.len().checked_sub(1));
        let over = match lower.and_then(|lower| edge(lower.checked_sub(1))) {
            Some(upper) => {
                let blank = |at: usize| matches!(page.text(at).trim(), "" | "┃");
                let top = page.climb(upper.checked_sub(1), |at| !blank(at));
                top.map_or(0, |top| top + 1)..upper
            }
            None => 0..page.len(),
        };
        let bold = |at: usize| {
            let mut shown = page.cells(at).filter(|cell| !cell.text().trim().is_empty());
            shown.all(|cell| cell.bold)
        };
        let mut notice = over.filter_map(|at| Some((at, page.matched(&self.signed_out, at)?)));
        notice
            .any(|(first, last)| (first..=last).all(bold))
            .then_some(WaitKind::Auth)
    }

    // MSG-28. Copilot reports Idle before it asks about the folder and shows its input box. Until
    // then its screen is empty or ends with its tabs or its logo.
    fn before_typing(&self, frame: &Frame) -> Ready {
        let lines = frame.lines().iter();
        let mut shown = lines
            .map(|line| line.trim_matches([' ', '│', '╰', '─', '╯']))
            .filter(|line| !line.is_empty());
        let last = shown.next_back();
        Ready::unless(last.is_none_or(|last| last == "▔▔▔▔" || shown.next().is_none()))
    }
}

/// Copilot's configuration folder: the one `--config-dir` or `COPILOT_HOME` names, or else
/// `.copilot` in the home folder, with a relative path taken from `launch_cwd`.
fn config_dir(
    grammar: &ArgsGrammar,
    launch_cwd: &Path,
    environment: &BTreeMap<String, String>,
    words: &[String],
) -> Option<PathBuf> {
    let home = || home_folder_in(environment).map(|path| launch_cwd.join(path));
    if let Some(value) = grammar
        .found(words, "--config-dir")
        .into_iter()
        .next()
        .and_then(|option| option.value)
    {
        let path = Path::new(&value);
        if let Ok(relative) = path.strip_prefix("~") {
            return home().map(|home| home.join(relative));
        }
        return Some(launch_cwd.join(path));
    }
    env_var(environment, "COPILOT_HOME")
        .filter(|path| !path.is_empty())
        .map(|path| launch_cwd.join(path))
        .or_else(|| home().map(|home| home.join(".copilot")))
}

#[cfg(test)]
mod tests {
    use facade_base::model::agent::WaitKind;
    use facade_kernel::interface::reading::{Ready, before_typing, read_wait};
    use facade_screen::Screen;
    use serde_json::{Value, json};

    use crate::test_support::recorded::view_of;
    use crate::test_support::{
        built_in, control, labeled, owns_only_direct_relays, reach, wait_on,
    };

    /// Checks that a relay without a run credential belongs to the run only if Copilot started it
    /// directly (SEC-25).
    #[test]
    fn only_a_relay_that_it_started_directly_is_the_run_s() {
        owns_only_direct_relays("copilot");
    }

    /// MSG-28. Copilot 1.0.125 at 20 and at 40 columns, up to its input box.
    #[test]
    fn msg_28_its_tabs_or_its_logo_alone_hold_startup() {
        let logo = "\r\n [Current] →\r\n\r\n ╭─╮╭─╮\r\n ╰─╯╰─╯\r\n █ ▘▝ █\r\n  ▔▔▔▔\r\n";
        let framed = "\r\n│   ▔▔▔▔   │              │\r\n│          │              │\r\n╰─────────────────────────╯";
        for (output, starting) in [
            (String::new(), true),
            ("\r\n [Current] →".into(), true),
            (logo.into(), true),
            (format!("{logo}{framed}"), true),
            (
                format!("{logo}\r\n────\r\n❯\r\n────\r\n Interact… Copilot…"),
                false,
            ),
        ] {
            let mut screen = Screen::new(40, 24, 0);
            screen.feed(output.as_bytes());
            let frame = screen.view().into();
            assert_eq!(
                before_typing(built_in("copilot"), &frame) == Ready::NotYet,
                starting,
                "{output}"
            );
        }
    }

    /// MSG-59. Copilot without a login draws a bold notice over its input, with the folder's rows
    /// between them. The same bold words in the conversation or in the draft are no wait.
    #[test]
    fn msg_59_its_sign_in_notice_counts_beside_the_input_and_a_quote_does_not() {
        let read = |screen: &Value| read_wait(built_in("copilot"), &view_of(screen).into());
        for (file, label) in [
            ("copilot", "copilot-1.0.116/login-above-wrapped-context"),
            (
                "copilot-platforms",
                "copilot-1.0.120-windows-palette/sign-in-notice",
            ),
            (
                "copilot-platforms",
                "copilot-1.0.120-windows-nocolor/sign-in-notice",
            ),
        ] {
            let screen = labeled("copilot", "input", file, label);
            assert_eq!(read(&screen), Some(WaitKind::Auth), "{label}");
        }
        let notice = "Please use /login to sign in to use Copilot";
        let bold = json!({ "cells": notice, "bold": [[0, notice.len()]] });
        for label in [
            "copilot-1.0.121-macos-colors/answered",
            "copilot-1.0.121-macos-nocolor/started",
        ] {
            let mut screen = labeled("copilot", "input", "copilot-platforms", label);
            assert_eq!(read(&screen), None, "{label}");
            screen["rows"][18] = bold.clone();
            assert_eq!(read(&screen), None, "in the conversation: {label}");
            screen["rows"][24] = bold.clone();
            assert_eq!(
                read(&screen),
                Some(WaitKind::Auth),
                "beside the input: {label}"
            );
        }
        // Without an input, only the bold words count, also where they wrap.
        let shown = |style: &str| {
            let mut screen = Screen::new(30, 10, 0);
            let words = "Please use /login to sign in\r\nto use Copilot";
            screen.feed(format!("\x1b[?25l{style}{words}").as_bytes());
            read_wait(built_in("copilot"), &screen.view().into())
        };
        assert_eq!(shown("\x1b[1m"), Some(WaitKind::Auth));
        assert_eq!(shown(""), None);
    }

    /// MSG-59, MSG-29. Copilot runs what its shell mode takes as a command, so the mode holds
    /// delivery wherever its footer names it. These footers are recorded ones with the mode, the
    /// permission or the notice before them changed.
    #[test]
    fn msg_59_copilot_s_shell_mode_is_known_by_any_footer_that_names_it() {
        let shows = |cols: u16, footer: &str| {
            let rule = "─".repeat(cols.into());
            wait_on("copilot", cols, &[&rule, "! ", &rule, footer]).is_some()
        };
        let update = " Update: v1.0.125 · next launch or /restart · ← open sidebar";
        for (cols, footer) in [
            (
                120,
                &format!("{update} · Shell · Allow All · / commands")[..],
            ),
            (40, " Shell               Copilot Fusion → …"),
            (48, " Shell · Allow All Copilot Fusion → mai-…"),
            (40, " Shell · Manual Approval Copilot Fusion"),
            (40, " Interactive · Allow All · Shell"),
            (80, " ● Working ctrl+c interrupt · Shell"),
            (80, " Interactive · Allow All · esc exit shell mode"),
        ] {
            assert!(shows(cols, footer), "{footer}");
        }
        for (cols, footer) in [
            (
                120,
                &format!("{update} · Interactive · Allow All · / commands")[..],
            ),
            (40, " Interactive         Copilot Fusion → …"),
            (48, " Plan · Allow All Copilot Fusion → mai-…"),
            (40, " Interactive · Manual Approval Copilot…"),
            (80, " ● Working ctrl+c interrupt"),
        ] {
            assert!(!shows(cols, footer), "{footer}");
        }
    }

    #[test]
    fn msg_59_how_far_from_the_bottom_its_controls_count() {
        let row = "↑/↓ to navigate · shift+tab group: recommended · ctrl+r rescan providers";
        assert_eq!(reach("copilot", row), 20);
    }

    /// MSG-59. At 80 columns, the recorded hint in Copilot's model menu spans three rows. This test
    /// uses the same hint wrapped at 60 columns so that no single row matches a control on its own.
    #[test]
    fn msg_59_its_model_menu_s_hint_counts_where_it_wraps() {
        let rows = [
            " ● Scanning Ollama · ↑/↓ to navigate · ←/→ routing profile ·",
            " shift+tab group: recommended · ctrl+x → a add · ctrl+x → m",
            " manage · enter to select · esc to cancel",
        ];
        assert_eq!(control("copilot", &rows), Some(0));
    }
}
