//! OpenCode.

mod launch;
mod session;

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use facade_base::model::error::ErrorBody;
use facade_base::process::executable;
use facade_base::programs::runnable;
use facade_base::system::home_folder_in;
use facade_kernel::interface::reading::{CliState, Frame, Page, Pattern, Reading};
use facade_kernel::interface::tools::{NativeRelay, RelayOwner, Tools};
use facade_kernel::interface::{Env, Program};
use regex::Regex;
use serde::Deserialize;

/// What OpenCode draws over its input box, by which a turn whose model call failed is read.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {
    /// The corner of the input box.
    corner: String,
    /// The edge that follows the corner.
    edge: String,
    /// What starts a line of the input box.
    bar: String,
    /// The line that begins a failed turn's error; its one capture starts the error's words.
    error: Pattern,
    /// The summary under a turn that produced nothing.
    summary: Pattern,
}

// OpenCode's 1.x line is not supported. A launch is refused on it when its version is known,
// from the installation's package metadata or the program's version command.
impl Program for Driver {
    /// Looks for OpenCode in `~/.opencode/bin` because the installer can put it there without
    /// adding the folder to `PATH`.
    fn installed(&self, env: &Env) -> Option<PathBuf> {
        let file = home_folder_in(env)?.join(".opencode/bin/opencode");
        runnable(&file).then_some(file)
    }

    fn check_version(
        &self,
        command: &[String],
        words: &[String],
        ask: &dyn Fn(&[String]) -> Option<String>,
    ) -> Result<(), String> {
        version(command, words, ask).map_or(Ok(()), |version| check(&version))
    }
}

// A run of OpenCode writes nothing into the person's projects or configuration.
impl Tools for Driver {
    /// Checks that a second process running the OpenCode executable started the relay. OpenCode
    /// sessions share the relay, so each call must identify its session in the metadata. The
    /// recorded ID must be in canonical form.
    fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        let image = |process| executable(process).ok().flatten();
        let hosted = matches!(relay.helpers, [host]
            if image(host).is_some_and(|host| image(relay.cli) == Some(host)));
        if !hosted {
            return Ok(RelayOwner::Other);
        }
        let named = (relay.meta).and_then(|meta| meta.get("ai.opencode/sessionID")?.as_str());
        let own = (relay.session).filter(|id| session::session_id(id).as_deref() == Some(*id));
        Ok(if own.is_some() && named == own {
            RelayOwner::Run
        } else {
            RelayOwner::OtherSession
        })
    }
}

// OpenCode reports a turn whose model call failed as a turn that ended. The error it draws right
// above the turn's summary, at the end of the conversation over the input box, turns that report
// into an error with the error's words. The patterns guard every version: a layout drawn otherwise
// stops matching and reads nothing.
impl Reading for Driver {
    fn state(&self, frame: &Frame, reported: Option<&CliState>) -> Option<CliState> {
        match reported {
            Some(CliState::Idle | CliState::Done) => self.failed_turn(&Page::of(frame)),
            _ => None,
        }
    }
}

// OpenCode's version, from its installation's package metadata or its version command.

/// The version named by an OpenCode installation or printed by its version command.
static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([0-9]+)\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.-]+)?$")
        .expect("the version pattern is valid")
});

/// Returns the OpenCode version from the package metadata for `command` if available. Otherwise,
/// requests the output of `--version` unless a script could use the launch arguments to select a
/// different version. Returns `None` if the command is skipped or fails.
fn version(
    command: &[String],
    launch_args: &[String],
    ask: &dyn Fn(&[String]) -> Option<String>,
) -> Option<String> {
    // The last word is the program, also where Node runs it.
    let executable = Path::new(command.last().map_or("", String::as_str));
    let real = executable
        .canonicalize()
        .unwrap_or_else(|_| executable.into());
    let installed = real.ancestors().skip(1).take(2).find_map(|folder| {
        let file = folder.join("package.json");
        if !file.is_file() {
            return None;
        }
        let content = std::fs::read(file).ok()?;
        let package: serde_json::Value = serde_json::from_slice(&content).ok()?;
        let name = package.get("name")?.as_str()?;
        let version = package.get("version")?.as_str()?;
        (matches!(name, "opencode-ai" | "@opencode/cli") && VERSION.is_match(version))
            .then(|| version.to_string())
    });
    if installed.is_some() {
        return installed;
    }
    // A script can use these arguments to select which OpenCode it launches. Its own
    // version would not establish the version of that selection.
    if !launch_args.is_empty() && !has_native_executable_header(&real) {
        return None;
    }
    let mut words = command.to_vec();
    words.push("--version".into());
    words.extend_from_slice(launch_args);
    ask(&words)
}

/// Whether the resolved file has a native executable header, including a universal Mach-O.
fn has_native_executable_header(path: &Path) -> bool {
    let mut header = [0; 4];
    if File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .is_err()
    {
        return false;
    }
    if cfg!(windows) {
        return header.starts_with(b"MZ");
    }
    matches!(
        &header,
        b"\x7fELF"
            | b"\xcf\xfa\xed\xfe"
            | b"\xfe\xed\xfa\xcf"
            | b"\xca\xfe\xba\xbe"
            | b"\xbe\xba\xfe\xca"
            | b"\xca\xfe\xba\xbf"
            | b"\xbf\xba\xfe\xca"
    )
}

/// Refuses the unsupported OpenCode 1.x line when its launch version is known.
fn check(output: &str) -> Result<(), String> {
    let output = output.trim();
    let version = output
        .strip_prefix("opencode v")
        .or_else(|| output.strip_prefix("opencode "))
        .unwrap_or(output);
    if VERSION
        .captures(version)
        .is_some_and(|parts| &parts[1] == "1")
    {
        return Err(format!(
            "OpenCode {version} is not supported. Facade Framework requires OpenCode 2.x or later. If installed through npm, please run npm uninstall -g opencode-ai, then npm install -g @opencode/cli."
        ));
    }
    Ok(())
}

impl Driver {
    /// The last turn's error, at the end of the conversation over the input box. Its words run from
    /// the line that begins the error down to the line just over the turn's summary, with no blank
    /// line in between.
    fn failed_turn(&self, page: &Page) -> Option<CliState> {
        let (bar, error) = (self.bar.as_str(), &self.error);
        let border = [self.corner.as_str(), self.edge.as_str()].concat();
        let leads_with = |at: usize, start: &str| page.text(at).trim_start().starts_with(start);
        let box_bottom = (0..page.len()).rfind(|&at| leads_with(at, &border))?;
        let box_top = page.climb(box_bottom.checked_sub(1), |at| leads_with(at, bar))?;
        let summary = page.climb(Some(box_top), |at| page.blank(at))?;
        // A turn that produced words shows a rate there, and its summary does not match.
        if !self.summary.is_match(page.text(summary)) {
            return None;
        }
        let end = page.climb(summary.checked_sub(1), |at| page.blank(at))?;
        let begin = (0..=end)
            .rev()
            .take_while(|&at| !page.blank(at))
            .find(|&at| error.is_match(page.text(at)))?;
        if !page.whole(begin) {
            return None;
        }
        let opening = error.captures(page.text(begin))?.get(1)?.as_str();
        let mut words = vec![opening];
        words.extend((begin + 1..=end).map(|at| page.text(at).trim()));
        Some(CliState::Error {
            text: Some(words.join(" ")),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use facade_base::model::error::Reason;
    use facade_base::test_support::TestFolder;
    use facade_kernel::interface::input_box::{
        Landing, Shape, new_symbol, plain_landing, text_on_other_rows,
    };
    use facade_kernel::interface::reading::{self, Frame};
    use facade_screen::Screen;
    use serde_json::json;

    use super::*;
    use crate::test_support::{
        built_in, entry, reach, read_over, read_state, recorded, wait_on, words,
    };

    /// MSG-59. The shell mode is known by its name in the box, however many spaces stand before it, or
    /// by the footer right under the box. A draft that goes on after the word, an agent named after
    /// it and an earlier box over the current one are no mode.
    #[test]
    fn msg_59_the_shell_mode_is_known_with_any_spacing() {
        let cli = crate::catalog().get("opencode").unwrap().unwrap();
        let edge = " ╹▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀";
        let model = " ┃ Hy4.1 flash Fr…";
        let ask = " ┃ Ask anything…";
        for (rows, holds) in [
            (vec![" ┃", " ┃ Shell", edge, " /…/pla…  esc shell"], true),
            (vec![" ┃", " ┃   Shell", edge, " /…/plain"], true),
            (vec![" ┃", " ┃ Shell     Context", edge, " /…/plain"], true),
            (vec![" ┃", " ┃ Shell", " /…/plain"], true),
            (vec![" ┃", " ┃ She…", edge, " /…/pla…  esc shell"], true),
            (
                vec![" ┃", " ┃ …", edge, " /work   esc exit shell mode"],
                true,
            ),
            (vec![" ┃", " ┃ …", edge, " /w  esc shell  /work"], true),
            (
                vec![" ┃", " ┃ Shell script", " ┃", model, edge, " /w"],
                false,
            ),
            (vec![" ┃ press esc shell", " ┃", model, edge, " /w"], false),
            (
                vec![" ┃ Shell", edge, " ┃", ask, " ┃", model, edge, " /w"],
                false,
            ),
            (vec![" ┃", " ┃ Shell · Hy4.1", edge, " /…/plain"], false),
        ] {
            let mut screen = Screen::new(40, 30, 0);
            screen.feed(format!("\x1b[?25l{}", rows.join("\r\n")).as_bytes());
            let wait = reading::read_wait(cli, &screen.view().into());
            assert_eq!(wait.is_some(), holds, "{rows:?}");
        }
    }

    /// MSG-29, MSG-33. A recorded run at 125×30: a first message on OpenCode's start screen, the
    /// session beside a sidebar, and a person's line with two line breaks after it. Every row of
    /// the box starts with its border. A symbol lands in the start screen's empty box, but beside
    /// text on the empty line under the person's: with no box stored, and with the start screen's,
    /// which the session does not show.
    #[test]
    fn msg_33_a_symbol_under_a_recorded_draft_lands_beside_text() {
        let log = std::fs::read(recorded::case("opencode", "agent/opencode-m8.log")).unwrap();
        let mut rest = log.strip_prefix(b"facade screen log\n").unwrap();
        let mut screen = Screen::new(125, 30, 0);
        let mut frames = Vec::new();
        while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
            let head = std::str::from_utf8(&rest[..end]).unwrap();
            let size: usize = head.strip_prefix("output ").unwrap().parse().unwrap();
            let (output, after) = rest[end + 1..].split_at(size);
            screen.feed(output);
            frames.push(Frame::from(screen.view()));
            rest = &after[1..];
        }

        // The start screen, the session, the person's line, and each line break after it.
        let draft = |frame: usize| {
            let (column, row) = frames[frame].cursor;
            text_on_other_rows(&frames[frame], (row, column))
        };
        let shown = [11, 33, 51, 52, 53].map(draft);
        assert_eq!(shown, [false, false, false, true, true]);

        let symbol = |frame: usize| {
            new_symbol(&frames[frame - 1], &frames[frame], "📨").expect("the symbol shows")
        };
        let landing = |frame: usize, stored: bool| {
            plain_landing(&frames[frame - 1], &frames[frame], symbol(frame), stored)
        };
        assert_eq!(landing(12, false), Landing::Empty);
        let (row, cell) = symbol(12);
        let stored = Shape::learn(&frames[12], row, cell);
        assert_eq!(stored.find(&frames[54]), None);
        for stored in [false, true] {
            assert_eq!(landing(54, stored), Landing::Text, "{stored}");
        }
    }

    /// OpenCode's screen with `turn` as its conversation's last turn, over its input box.
    fn last_turn(turn: &str) -> String {
        format!(
            " • New session\r\n\r\n  ┃\r\n  ┃  say hi\r\n  ┃\r\n\r\n{turn}\r\n\r\n  ┃\r\n  ┃\r\n  \
             ┃  Build · m1 Stand-in\r\n  ╹{}\r\n  /work/probe  shift+tab agents  ctrl+p commands",
            "▀".repeat(60)
        )
    }

    fn shown(output: &str) -> Option<CliState> {
        let mut screen = Screen::new(80, 24, 100);
        screen.feed(output.as_bytes());
        read_state(built_in("opencode"), &screen.view().into())
    }

    #[test]
    fn a_failed_turn_is_its_error_and_nothing_else_is() {
        let failed = |words: &str| {
            Some(CliState::Error {
                text: Some(words.into()),
            })
        };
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
            assert_eq!(shown(&last_turn(turn)), state, "{case}");
        }
    }

    /// MSG-48. The screen can correct a report of `Idle` or `Done` to `Error`.
    #[test]
    fn msg_48_the_screen_corrects_a_report_of_a_turn_s_end() {
        let failed = last_turn("     Error: the first part\r\n\r\n     Build · m1 · 113ms");
        let over = read_over("opencode", &failed);
        assert_eq!(over, [Some(CliState::Idle), Some(CliState::Done)]);
        // A screen that shows nothing known takes a correction back.
        assert_eq!(shown(""), None);
    }

    #[test]
    fn the_recorded_screens_show_every_state_it_reads() {
        let shown = ["error", "none"];
        assert_eq!(crate::test_support::expected("opencode"), shown);
    }

    // OpenCode's dialogs on its screens.

    #[test]
    fn msg_59_how_far_from_the_bottom_its_controls_count() {
        for (row, rows) in [
            ("Open editor  ctrl+x e", 6),
            ("View all integrations ctrl+a", 6),
            ("┃   View all integrations ctrl+a", 6),
            ("┃ View all integrations ctrl+a  Filter ctrl+f", 20),
        ] {
            assert_eq!(reach("opencode", row), rows, "{row}");
        }
    }

    /// MSG-59, MSG-29. OpenCode's sidebar shows its words on the rows of the message input, also
    /// beside the words that tell its shell mode or its permission question.
    #[test]
    fn msg_59_opencode_s_box_is_read_beside_its_sidebar() {
        let edge = format!("  ╹{}", "▀".repeat(88));
        let shows = |row: &str, beside: &str| {
            let row = format!("  ┃  {row:<88}{beside}");
            wait_on("opencode", 131, &["  ┃", "  ┃", "  ┃", &row, &edge, "  ~"]).is_some()
        };
        let asks = "Allow once   Always allow   Reject             ctrl+f fullscreen  ⇆ select  enter confirm";
        for beside in ["", "~/Code/project", "src/index.ts            +12 -3"] {
            assert!(shows("Shell", beside), "{beside}");
            assert!(shows(asks, &format!("  {beside}")), "{beside}");
            assert!(
                !shows("Build auto · Big Pickle OpenCode", beside),
                "{beside}"
            );
        }
    }

    /// MSG-59. Dialogs that no recording holds, in the words an earlier version of the rules had
    /// for them.
    #[test]
    fn msg_59_dialogs_that_no_recording_holds() {
        let title = "              Themes                                          esc";
        let over = "  ┃  Ask      Sessions                       esc     ▀▀▀▀▀▀▀▀";
        let search = "              Search";
        for rows in [
            vec![title, "", search, "", "              One"],
            vec![over, "", search],
        ] {
            assert!(wait_on("opencode", 80, &rows).is_some(), "{rows:?}");
        }
        // OpenCode's footers name the key without a dialog.
        for footer in [
            "  ⬝⬝⬝⬝■■■■ esc interrupt                    ctrl+p commands",
            "  /work/probe                                esc exit shell mode",
        ] {
            assert_eq!(wait_on("opencode", 80, &["  ┃", footer]), None, "{footer}");
        }
    }

    #[test]
    fn opencode_checks_its_own_package_before_asking_the_program() {
        let folder = TestFolder::new("opencode-version");
        let program = folder.join("opencode");
        std::fs::write(&program, b"#!/bin/sh\n").unwrap();
        let manifest = folder.join("package.json");
        let entry = entry("oc", r#"{"oc":{"type":"opencode"}}"#);
        let started = words(&[program.to_str().unwrap()]);
        // Simulate a launch with arguments `given` and use `answer` as the version command's
        // output. Return the command the driver requested, if any, and the result of the launch
        // check.
        let start = |given: &[&str], answer: &str| {
            let asked = RefCell::new(None);
            let checked = entry.check_version(&started, &words(given), &|command| {
                asked.replace(Some(command.to_vec()));
                Some(answer.to_owned())
            });
            (asked.take(), checked)
        };
        let described = |name: &str, version: &str| {
            let package = json!({ "name": name, "version": version });
            std::fs::write(&manifest, package.to_string()).unwrap();
        };
        for (name, version) in [("another-package", "1.19.6"), ("opencode-ai", "unknown")] {
            described(name, version);
            let (asked, checked) = start(&[], "2.1.4");
            assert_eq!(asked.unwrap().last().unwrap(), "--version");
            assert_eq!(checked, Ok(()));
        }
        assert_eq!(start(&["--channel=current"], "1.19.6"), (None, Ok(())));
        let native_header = if cfg!(windows) { b"MZ\0\0" } else { b"\x7fELF" };
        std::fs::write(&program, native_header).unwrap();
        let given = ["--model", "provider/qa-control"];
        let (asked, _) = start(&given, "2.1.4");
        assert!(
            asked
                .unwrap()
                .ends_with(&words(&["--version", given[0], given[1]]))
        );
        for refused in ["1.19.6\n", "opencode v1.19.6\r\n"] {
            assert!(start(&[], refused).1.is_err(), "{refused:?}");
        }
        for answer in [
            "opencode v2.1.4",
            "version 1.19.6",
            "1.19.6\nextra output",
            "",
        ] {
            assert_eq!(start(&[], answer).1, Ok(()), "{answer:?}");
        }
        described("@opencode/cli", "2.1.4");
        assert_eq!(start(&[], "1.19.6"), (None, Ok(())));
        described("opencode-ai", "1.19.6");
        let (asked, checked) = start(&given, "2.1.4");
        assert_eq!(asked, None);
        let refusal = checked.unwrap_err();
        assert_eq!(refusal.data.reason, Reason::Unsupported);
        assert_eq!(refusal.data.entry.as_deref(), Some("oc"));
        assert!(refusal.message.contains("OpenCode 2.x or later"));
    }

    /// OpenCode's installer leaves it in `~/.opencode/bin`, which a login shell without a terminal
    /// may never put on the `PATH`; it is found there, and only it.
    #[cfg(unix)]
    #[test]
    fn opencode_is_found_in_its_own_install_folder_when_the_path_lacks_it() {
        use std::collections::BTreeMap;
        use std::os::unix::fs::PermissionsExt;

        use facade_kernel::interface::entries::select;

        use crate::test_support::entries;

        let home = TestFolder::new("opencode-home");
        let empty = home.join("empty");
        std::fs::create_dir(&empty).unwrap();
        let env = BTreeMap::from([
            ("HOME".into(), home.to_str().unwrap().into()),
            ("PATH".into(), empty.to_str().unwrap().into()),
        ]);
        let defaults = entries("{}");
        let opencode = select(&defaults, "opencode", &home, &env).unwrap();
        let missing = opencode.find_program(&home, &env, None).unwrap_err();
        assert_eq!(missing.data.reason, Reason::NotFound);
        assert!(
            missing
                .message
                .contains("opencode was not found on the terminal's PATH"),
            "{}",
            missing.message
        );

        let bin = home.join(".opencode/bin");
        std::fs::create_dir_all(&bin).unwrap();
        for name in ["opencode", "codex"] {
            let file = bin.join(name);
            std::fs::write(&file, b"#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&file, PermissionsExt::from_mode(0o755)).unwrap();
        }
        assert_eq!(
            opencode.find_program(&home, &env, None).unwrap(),
            bin.join("opencode")
        );
        let codex = select(&defaults, "codex", &home, &env).unwrap();
        let other = codex.find_program(&home, &env, None).unwrap_err();
        assert_eq!(other.data.reason, Reason::NotFound);

        let on_path = empty.join("opencode");
        std::fs::write(&on_path, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&on_path, PermissionsExt::from_mode(0o755)).unwrap();
        assert_eq!(opencode.find_program(&home, &env, None).unwrap(), on_path);
    }
}
