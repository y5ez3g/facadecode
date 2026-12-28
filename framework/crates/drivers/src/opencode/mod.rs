//! OpenCode.

mod launch;
mod session;

use std::path::Path;
use std::sync::LazyLock;

use facade_base::model::error::ErrorBody;
use facade_base::process::executable;
use facade_base::programs::has_native_executable_header;
use facade_kernel::interface::reading::{
    BaseState, CapturePattern, Frame, FrameReading, Page, Pattern, Reading, ScreenState,
    StateSource,
};
use facade_kernel::interface::tools::{NativeRelay, RelayOwner, Tools};
use facade_kernel::interface::{Profile, Program};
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
    error: CapturePattern,
    /// The summary under a turn that produced nothing.
    summary: Pattern,
}

// OpenCode's 1.x line is not supported. A launch is refused on it when its version is known,
// from the installation's package metadata or the program's version command.
impl Program for Driver {
    fn version_probe(
        &self,
        _: &Profile,
        command: &[String],
        args: &[String],
    ) -> Result<Option<Vec<String>>, String> {
        probe(command, args)
    }

    fn check_version(&self, output: &str) -> Result<(), String> {
        check(output)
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
    fn reads_frame(&self, _: &Profile, _: StateSource, base: Option<BaseState>) -> bool {
        matches!(base, Some(BaseState::Idle | BaseState::Done))
    }

    fn read_frame(&self, _: &Profile, frame: &Frame) -> FrameReading {
        FrameReading::Correct(self.failed_turn(&Page::of(frame)))
    }
}

// OpenCode's version, from its installation's package metadata or its version command.

/// The version named by an OpenCode installation or printed by its version command.
static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([0-9]+)\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.-]+)?$")
        .expect("the version pattern is valid")
});

/// Checks the package metadata of the OpenCode that `command` starts, or returns its version command.
fn probe(command: &[String], launch_args: &[String]) -> Result<Option<Vec<String>>, String> {
    // The last word is the program, also where Node runs it.
    let executable = Path::new(command.last().map_or("", String::as_str));
    let real = executable
        .canonicalize()
        .unwrap_or_else(|_| executable.into());
    let version = real.ancestors().skip(1).take(2).find_map(|folder| {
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
    if let Some(version) = version {
        check(&version)?;
        return Ok(None);
    }
    // A script can use these arguments to select which OpenCode it launches. Its own
    // version would not establish the version of that selection.
    if !launch_args.is_empty() && !has_native_executable_header(&real) {
        return Ok(None);
    }
    let mut words = command.to_vec();
    words.push("--version".into());
    words.extend_from_slice(launch_args);
    Ok(Some(words))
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
    fn failed_turn(&self, page: &Page) -> Option<ScreenState> {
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
        let opening = error.capture(page.text(begin))?;
        let mut words = vec![opening];
        words.extend((begin + 1..=end).map(|at| page.text(at).trim()));
        Some(ScreenState::Error(words.join(" ")))
    }
}

#[cfg(test)]
mod tests {
    use facade_base::model::error::Reason;
    use facade_base::test_support::TestFolder;
    use facade_kernel::interface::input_box::{
        Landing, Shape, new_symbol, plain_landing, text_on_other_rows,
    };
    use facade_kernel::interface::reading::{self, Frame};
    use facade_screen::Screen;
    use serde_json::json;

    use super::*;
    use crate::test_support::{edited, entry, reach, recorded, wait_on};

    fn shown(cols: u16, rows: u16, output: &str) -> Option<ScreenState> {
        let mut screen = Screen::new(cols, rows, 100);
        screen.feed(output.as_bytes());
        let cli = crate::catalog().get("opencode").unwrap().unwrap();
        match reading::read_frame(cli, &screen.view().into()) {
            FrameReading::Correct(state) => state,
            other => panic!("{other:?}"),
        }
    }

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
    fn last_turn(turn: &str) -> Option<ScreenState> {
        let output = format!(
            " • New session\r\n\r\n  ┃\r\n  ┃  say hi\r\n  ┃\r\n\r\n{turn}\r\n\r\n  ┃\r\n  ┃\r\n  \
             ┃  Build · m1 Stand-in\r\n  ╹{}\r\n  /work/probe  shift+tab agents  ctrl+p commands",
            "▀".repeat(60)
        );
        shown(80, 24, &output)
    }

    #[test]
    fn a_failed_turn_is_its_error_and_nothing_else_is() {
        let failed = |words: &str| Some(ScreenState::Error(words.into()));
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
            assert_eq!(last_turn(turn), state, "{case}");
        }
    }

    /// MSG-48. When the screen is read. The base is the state before a correction, so that a
    /// corrected screen is read again.
    #[test]
    fn msg_48_the_screen_corrects_a_report_of_a_turn_s_end() {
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
        let cli = crate::catalog().get("opencode").unwrap().unwrap();
        for source in [
            StateSource::Unreported,
            StateSource::Screen,
            StateSource::Reports,
        ] {
            for base in bases.map(Some).into_iter().chain([None]) {
                let expected = matches!(base, Some(Idle | Done));
                let read = reading::reads_frame(cli, source, base);
                assert_eq!(read, expected, "{source:?} {base:?}");
            }
        }
        // A screen that shows nothing known takes a correction back.
        assert_eq!(shown(80, 24, ""), None);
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
        let started = [program.to_str().unwrap().to_owned()];
        for (name, version) in [("another-package", "1.19.6"), ("opencode-ai", "unknown")] {
            std::fs::write(
                &manifest,
                serde_json::json!({ "name": name, "version": version }).to_string(),
            )
            .unwrap();
            let command = entry.launch_version_probe(&started, &[]).unwrap().unwrap();
            assert_eq!(command.last().map(String::as_str), Some("--version"));
        }
        let options = entry
            .launch_options(None, None, &["--channel=current".into()])
            .unwrap();
        assert!(
            entry
                .launch_version_probe(&started, &options.args)
                .unwrap()
                .is_none()
        );
        let native_header = if cfg!(windows) { b"MZ\0\0" } else { b"\x7fELF" };
        std::fs::write(&program, native_header).unwrap();
        let options = entry
            .launch_options(
                None,
                None,
                &["--model".into(), "provider/qa-control".into()],
            )
            .unwrap();
        let command = entry
            .launch_version_probe(&started, &options.args)
            .unwrap()
            .unwrap();
        assert!(command.ends_with(&[
            "--version".into(),
            "--model".into(),
            "provider/qa-control".into(),
        ]));
        std::fs::write(&manifest, br#"{"name":"@opencode/cli","version":"2.1.4"}"#).unwrap();
        assert!(entry.launch_version_probe(&started, &[]).unwrap().is_none());
        std::fs::write(&manifest, br#"{"name":"opencode-ai","version":"1.19.6"}"#).unwrap();
        let refusal = entry
            .launch_version_probe(&started, &options.args)
            .unwrap_err();
        assert_eq!(refusal.data.reason, Reason::Unsupported);
        assert_eq!(refusal.data.entry.as_deref(), Some("oc"));
        assert!(refusal.message.contains("OpenCode 2.x or later"));
        assert!(entry.check_launch_version("1.19.6\n").is_err());
        assert!(entry.check_launch_version("opencode v1.19.6\r\n").is_err());
        for report in [
            "opencode v2.1.4",
            "version 1.19.6",
            "1.19.6\nextra output",
            "",
        ] {
            assert!(entry.check_launch_version(report).is_ok(), "{report:?}");
        }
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
        let missing = opencode.resolve_program(&home, &env).unwrap_err();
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
            opencode.resolve_program(&home, &env).unwrap(),
            bin.join("opencode")
        );
        let codex = select(&defaults, "codex", &home, &env).unwrap();
        let other = codex.resolve_program(&home, &env).unwrap_err();
        assert_eq!(other.data.reason, Reason::NotFound);

        let on_path = empty.join("opencode");
        std::fs::write(&on_path, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&on_path, PermissionsExt::from_mode(0o755)).unwrap();
        assert_eq!(opencode.resolve_program(&home, &env).unwrap(), on_path);
    }

    /// The error pattern has the one capture that starts the error's words.
    #[test]
    fn an_own_section_that_cannot_be_used_is_refused() {
        let refused = edited("opencode", "/own/error", Some(json!("^ {5}Error: .+$"))).unwrap_err();
        assert!(
            refused.contains("must contain exactly one capture group"),
            "{refused}"
        );
    }
}
