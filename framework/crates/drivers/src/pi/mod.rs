//! Pi.

mod launch;
mod session;

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use facade_base::model::error::ErrorBody;
use facade_base::programs::{direct_command, on_path};
use facade_base::system::{SYSTEM, System, env_var};
use facade_kernel::interface::reading::{Frame, Page, Reading, Ready};
use facade_kernel::interface::tools::{NativeRelay, RelayOwner, Tools};
use facade_kernel::interface::{Env, Program};
use regex::Regex;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {}

impl Program for Driver {
    /// On Windows, Pi's installer puts the `pi.cmd` wrapper on `PATH`. The driver returns the
    /// wrapper's Node command when Facade Framework can run it directly.
    fn command(&self, found: Option<&Path>, env: &Env, folder: &Path) -> Option<Vec<String>> {
        let file = found?;
        let is_cmd = (file.extension()).is_some_and(|it| it.eq_ignore_ascii_case("cmd"));
        Some(
            (SYSTEM == System::Windows && is_cmd)
                .then(|| command(file, env, folder))
                .flatten()
                .unwrap_or_else(|| direct_command(file, env, folder)),
        )
    }
}

impl Tools for Driver {
    /// Treats a relay without a run credential as part of this run only if Pi started it directly.
    fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        Ok(match relay.helpers {
            [] => RelayOwner::Run,
            _ => RelayOwner::Other,
        })
    }
}

impl Reading for Driver {
    /// Pi downloads the tools it misses as it starts. Its message input shows and Pi reports Idle
    /// meanwhile, but an Enter only puts the line back into the input.
    fn before_typing(&self, frame: &Frame) -> Ready {
        let page = Page::of(frame);
        // Pi draws the notice dim, so an answer that quotes it is none. A terminal without dim text
        // cannot tell them apart.
        let shows_dim = (0..page.len()).any(|at| dim(&page, at));
        let downloads = |tool: &str| {
            let started = format!("{tool} not found. Downloading...");
            let ended = [
                format!("{tool} installed to"),
                format!("Warning: Failed to download {tool}:"),
            ];
            // The notices stay in the conversation: the last one for the tool counts.
            (0..page.len()).rev().find_map(|at| {
                if ended.iter().any(|words| notice(&page, at, words)) {
                    return Some(false);
                }
                let starts = notice(&page, at, &started) && (dim(&page, at) || !shows_dim);
                starts.then_some(true)
            }) == Some(true)
        };
        Ready::unless(["fd", "ripgrep"].into_iter().any(downloads))
    }
}

/// Whether line `at` shows something and all of it is dim.
fn dim(page: &Page, at: usize) -> bool {
    let mut shown = page.cells(at).filter(|cell| !cell.text().trim().is_empty());
    !page.blank(at) && shown.all(|cell| cell.dim)
}

/// Whether a notice of Pi's that starts with `words` starts on line `at`. Pi sets a notice in by one
/// space, and so each row it wraps the notice to.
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
            Some(more) if dim(page, line) == dim(page, at) => rest = more.trim_start(),
            _ => return false,
        }
    }
    false
}

/// `line` as a pattern that matches it alone.
fn literal(line: &str) -> String {
    regex::escape(line)
}

/// The line of Pi's installer that chooses its own Node, where it installed one, while that is
/// there.
const OWN_NODE: &str = r#"IF EXIST "%LOCALAPPDATA%\pi-node\current\node.exe" SET "node=%LOCALAPPDATA%\pi-node\current\node.exe""#;

/// The `pi.cmd` Pi's own installer writes (pi.dev, for Pi 1.4.0), whole, its line endings aside:
/// `node` chosen, then its own Node where it installed one; its `pi-launcher.js` beside it run
/// with every argument; and, where no Node is found, a message whose words may change. Nothing
/// else: a line of any other kind may make the wrapper run another program, Node or environment.
static WRAPPER: LazyLock<Regex> = LazyLock::new(|| {
    let mut lines = vec![
        "^@ECHO off".to_string(),
        "SETLOCAL".into(),
        r#"SET "node=node""#.into(),
        format!(
            r#"(?<own>{}\n)?"%node%" "%~dp0pi-launcher\.js" %\*"#,
            literal(OWN_NODE)
        ),
    ];
    lines.extend(
        [
            r#"SET "pi_exit_code=%ERRORLEVEL%""#,
            r#"IF "%pi_exit_code%"=="9009" ("#,
            r#"  IF "%node%"=="node" ("#,
            r#"    "%SystemRoot%\System32\where.exe" /Q node"#,
            "    IF ERRORLEVEL 1 GOTO node_missing",
            r#"  ) ELSE IF NOT EXIST "%node%" GOTO node_missing"#,
            ")",
            "EXIT /B %pi_exit_code%",
            ":node_missing",
        ]
        .map(literal),
    );
    lines.push(r"ECHO [^\n&|<>]* 1>&2".into());
    lines.push(r"EXIT /B %pi_exit_code%\n?$".into());
    Regex::new(&lines.join(r"\n")).expect("Pi's wrapper pattern is valid")
});

/// Pi's `pi.cmd`, as Pi's installer writes it: `[<node>, <its folder>\pi-launcher.js]`, with the
/// installer's own Node in `LOCALAPPDATA` where the wrapper names it and it is there, else a Node
/// program on the start's `PATH`. None for any other file, or where there is no such Node.
fn command(file: &Path, env: &Env, cwd: &Path) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(file).ok()?.replace("\r\n", "\n");
    let wrapper = WRAPPER.captures(&text)?;
    let launcher = file.parent()?.join("pi-launcher.js");
    if !launcher.is_file() {
        return None;
    }
    let own = env_var(env, "LOCALAPPDATA")
        .filter(|_| wrapper.name("own").is_some())
        .map(|local| Path::new(local).join(r"pi-node\current\node.exe"))
        .filter(|node| node.is_file());
    let node = own.or_else(|| node_on_path(env, cwd))?;
    Some(vec![word(&node), word(&launcher)])
}

/// `path` as a command's argument.
fn word(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `node` on the start's `PATH`, where it is a program of its own (`.exe` or `.com`), never a
/// version manager's `.cmd` or `.bat`.
fn node_on_path(env: &Env, cwd: &Path) -> Option<PathBuf> {
    let node = on_path("node", env_var(env, "PATH"), cwd)?;
    let extension = node.extension()?.to_string_lossy().to_ascii_lowercase();
    ["exe", "com"].contains(&extension.as_str()).then_some(node)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use facade_base::test_support::TestFolder;
    use facade_kernel::interface::reading::{Ready, before_typing};
    use facade_screen::Screen;

    use super::*;
    use crate::test_support::recorded;
    use crate::test_support::{built_in, labeled, owns_only_direct_relays, reach, wait_on};

    /// Checks that a relay without a run credential belongs to the run only if Pi started it
    /// directly (SEC-25).
    #[test]
    fn only_a_relay_that_it_started_directly_is_the_run_s() {
        owns_only_direct_relays("pi");
    }

    /// Pi's `pi.cmd` as its installer writes it, with `setup` choosing its Node.
    fn installed(setup: &str) -> String {
        format!(
            "@ECHO off\r\nSETLOCAL\r\n{setup}\r\n\"%node%\" \"%~dp0pi-launcher.js\" %*\r\nSET \"pi_exit_code=%ERRORLEVEL%\"\r\nIF \"%pi_exit_code%\"==\"9009\" (\r\n  IF \"%node%\"==\"node\" (\r\n    \"%SystemRoot%\\System32\\where.exe\" /Q node\r\n    IF ERRORLEVEL 1 GOTO node_missing\r\n  ) ELSE IF NOT EXIST \"%node%\" GOTO node_missing\r\n)\r\nEXIT /B %pi_exit_code%\r\n:node_missing\r\nECHO Pi could not find Node.js. Install Node.js 22.19.0 or newer, or rerun the installer at https://pi.dev. 1>&2\r\nEXIT /B %pi_exit_code%\r\n"
        )
    }

    const PATH_NODE: &str = "SET \"node=node\"";

    fn own_node() -> String {
        format!("{PATH_NODE}\r\n{OWN_NODE}")
    }

    /// Pi's installer wrapper runs its pi-launcher.js with the Node it chooses: its own Node in
    /// LOCALAPPDATA while that is there, else node on PATH. Another shape or choice of Node is
    /// taken for what it is.
    #[test]
    fn the_wrapper_runs_its_launcher_with_the_node_it_chooses() {
        let temp = TestFolder::new("rules-pi-wrapper");
        let (bin, local) = (temp.join("bin"), temp.join("local"));
        std::fs::create_dir_all(&bin).unwrap();
        let (wrapper, launcher) = (bin.join("pi.cmd"), bin.join("pi-launcher.js"));
        std::fs::write(&launcher, "").unwrap();
        let own = local.join(r"pi-node\current\node.exe");
        let env: BTreeMap<String, String> = [("LOCALAPPDATA".to_string(), word(&local))].into();
        let run = |text: &str| {
            std::fs::write(&wrapper, text).unwrap();
            command(&wrapper, &env, &temp)
        };
        let with_own = Some(vec![word(&own), word(&launcher)]);
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(&own, "").unwrap();
        assert_eq!(run(&installed(&own_node())), with_own);
        // LF line endings, but for one CRLF, as one machine's installer wrote it
        let mixed = installed(&own_node())
            .replace("\r\n", "\n")
            .replace("SETLOCAL\n", "SETLOCAL\r\n");
        assert_eq!(run(&mixed), with_own);
        // Its message where it finds no Node may be worded otherwise, and its last line end
        let reworded = installed(&own_node())
            .replace(
                "Install Node.js 22.19.0 or newer",
                "Install Node.js 24 or newer",
            )
            .trim_end_matches("\r\n")
            .to_string();
        assert_eq!(run(&reworded), with_own);
        // Not the file Pi's installer writes, whole: each would run something else
        let own_text = installed(&own_node());
        let launched = "\"%node%\" \"%~dp0pi-launcher.js\" %*";
        for text in [
            installed("SET \"node=C:\\Other\\node.exe\""),
            installed(&format!("{PATH_NODE}\r\nSET \"node=C:\\Other\\node.exe\"")),
            installed(&format!("{PATH_NODE}\r\nSET node=C:\\Other\\node.exe")),
            installed(&format!("{OWN_NODE}\r\n{PATH_NODE}")),
            own_text.replace(
                launched,
                &format!("IF EXIST \"%~dp0pi.exe\" \"%~dp0pi.exe\" %*\r\n{launched}"),
            ),
            own_text.replace(
                "SETLOCAL\r\n",
                "SETLOCAL\r\nSET \"PI_CODING_AGENT_DIR=C:\\elsewhere\"\r\n",
            ),
            own_text.replace("SETLOCAL\r\n", "SETLOCAL\r\nSET NODE_OPTIONS=--inspect\r\n"),
            own_text.replace("pi-launcher.js", "other.js"),
            own_text.replace("ECHO Pi could not find", "ECHO Pi could not find & calc &"),
        ] {
            assert_eq!(run(&text), None, "{text}");
        }
        // Without its launcher, nothing to run
        std::fs::remove_file(&launcher).unwrap();
        assert_eq!(run(&installed(&own_node())), None);
    }

    /// Where its own Node is not there, Pi's wrapper runs node from PATH: a Node program of its
    /// own, never a version manager's .cmd. Windows finds programs by PATHEXT.
    #[test]
    fn the_wrapper_takes_node_from_path_without_its_own() {
        if SYSTEM != System::Windows {
            return;
        }
        let temp = TestFolder::new("rules-pi-path-node");
        let (bin, nodes) = (temp.join("bin"), temp.join("nodejs"));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&nodes).unwrap();
        let (wrapper, launcher) = (bin.join("pi.cmd"), bin.join("pi-launcher.js"));
        std::fs::write(&launcher, "").unwrap();
        std::fs::write(&wrapper, installed(&own_node())).unwrap();
        let env: BTreeMap<String, String> = [
            ("Path".to_string(), word(&nodes)),
            ("PATHEXT".to_string(), ".EXE;.CMD".to_string()),
            ("LOCALAPPDATA".to_string(), word(&temp.join("local"))),
        ]
        .into();
        std::fs::write(nodes.join("node.exe"), "").unwrap();
        assert_eq!(
            built_in("pi").command(Some(&wrapper), &env, &temp),
            Some(vec![word(&nodes.join("node.exe")), word(&launcher)])
        );
        std::fs::remove_file(nodes.join("node.exe")).unwrap();
        std::fs::write(nodes.join("node.cmd"), "").unwrap();
        assert_eq!(command(&wrapper, &env, &temp), None);
    }

    #[test]
    fn msg_59_how_far_from_the_bottom_its_controls_count() {
        let row = "ctrl+s sort · ctrl+n named · ctrl+d delete · ctrl+p path (off) · ctrl+r rename";
        assert_eq!(reach("pi", row), 20);
    }

    #[test]
    fn msg_59_part_of_its_list_controls_does_not_follow_a_long_result_set() {
        for row in [
            "ctrl+s sort · ctrl+n named",
            "Shift+Tab cycles thinking levels",
        ] {
            assert!(reach("pi", row) < 20, "{row}");
        }
    }

    /// MSG-59. Dialogs that no recording holds, in the words an earlier version of the rules had
    /// for them.
    #[test]
    fn msg_59_dialogs_that_no_recording_holds() {
        let hooks =
            "Warning: Global hooks/ directory found. Hooks have been renamed to extensions.";
        for rows in [
            vec![
                "> zzz",
                "",
                "  No matching models",
                "",
                "  Escape/Ctrl+C to cancel",
            ],
            vec![hooks, "", "Press any key to continue..."],
        ] {
            assert!(wait_on("pi", 80, &rows).is_some(), "{rows:?}");
        }
    }

    /// Whether Pi still starts on a screen `cols` wide that shows `notices`, each as Pi draws it but
    /// for `\x1b[22m`, which ends the dim text, over its message input.
    fn starts(cols: u16, notices: &[&str]) -> bool {
        let mut screen = Screen::new(cols, 24, 0);
        for notice in notices {
            screen.feed(format!(" \x1b[2m{notice}\x1b[0m\r\n").as_bytes());
        }
        let rule = "─".repeat(cols.into());
        screen.feed(format!("\x1b[20;1H\x1b[2m{rule}\r\n\x1b[0m\r\n\x1b[2m{rule}").as_bytes());
        before_typing(built_in("pi"), &screen.view().into()) == Ready::NotYet
    }

    /// MSG-28. Recorded from Pi 1.5.1, which reports Idle while it downloads fd and puts the line
    /// back into its input on an Enter.
    #[test]
    fn msg_28_pi_still_starts_while_it_downloads_its_tools() {
        for (label, expected) in [
            ("pi-1.5.1/provisioning", true),
            ("pi-1.5.1/provisioning-draft", true),
            ("pi-1.5.1/provisioned-draft", false),
        ] {
            let frame = recorded::view_of(&labeled("pi", "input", "pi", label)).into();
            let starting = before_typing(built_in("pi"), &frame) == Ready::NotYet;
            assert_eq!(starting, expected, "{label}");
        }
    }

    /// MSG-28. The last notice for each tool counts, also where a narrow terminal wraps it.
    #[test]
    fn msg_28_each_tool_counts_until_its_last_notice_ends_it() {
        let mut notices = vec![
            "fd not found. Downloading...",
            "ripgrep not found. Down",
            "loading...",
            "fd installed to",
            "/private/tmp/tools/bin/fd",
        ];
        assert!(starts(80, &notices), "ripgrep is still on its way");
        notices.push("\x1b[22mWarning: Failed to down");
        notices.push("\x1b[22mload ripgrep: unavailable");
        assert!(!starts(80, &notices), "a download that failed has ended");
        notices.push("fd not found. Downloading...");
        assert!(starts(80, &notices), "fd again");

        let (missing, installed) = (notices[0], "fd installed to /private/tmp/tools/bin/fd");
        assert!(starts(12, &[missing]), "wrapped by the terminal");
        assert!(!starts(12, &[missing, installed]));
        for split in 1..installed.len() {
            let (first, rest) = installed.split_at(split);
            let notices = [missing, first.trim_end(), rest.trim_start()];
            assert!(!starts(60, &notices), "{notices:?}");
        }
    }

    /// MSG-28. An answer or a message that quotes the notice does not hold later messages.
    #[test]
    fn msg_28_the_notice_quoted_in_the_conversation_starts_nothing() {
        for quoted in [
            "\x1b[22mfd not found. Downloading...",
            "It said: fd not found. Downloading...",
            " fd not found. Downloading...",
            "fd not found. Install it first.",
        ] {
            assert!(!starts(80, &[quoted]), "{quoted}");
        }
    }
}
