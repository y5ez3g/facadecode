//! Grok Build.
//!
//! The runs in a folder share Facade Framework's MCP server, as
//! `[mcp_servers.facade]` in the project's `.grok/config.toml`, and the hook that reports their
//! sessions. Grok Build has no option that gives one run a server, and a private `GROK_HOME` would
//! move its sign-in, sessions, trust and memory with it. The server's entry holds no run's identity:
//! its `env` names the Facade home and passes the run's credential through from Grok Build's
//! environment, which gives a server none of its variables otherwise, and its launcher starts no relay without a
//! run's credential. Grok Build gives a variable that is not set as the literal `${…}` text, which
//! the launcher takes as none.
//!
//! Grok Build is started as its program is found, and its own reports are taken as they are.

mod launch;
mod session;

use std::path::Path;

use facade_kernel::rules::catalog::{Profile, Program, Registration};
use facade_kernel::rules::mcp::{RUN_TOKEN, SERVER};
use facade_kernel::rules::project::{
    Project, ProjectEntries, ProjectEntry, RecoveredProject, shared,
};
use facade_kernel::rules::reading::Reading;
use facade_kernel::rules::session::{HookArg, HookHost, hook_command};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Driver {}

pub(super) const REGISTRATION: Registration =
    Registration::new::<Driver>("grok", include_str!("grok.json"));

impl Program for Driver {}

impl Reading for Driver {}

impl Project for Driver {
    fn recover(
        &self,
        profile: &Profile,
        _: Option<&Path>,
        program: &str,
        host: HookHost<'_>,
    ) -> RecoveredProject {
        RecoveredProject {
            entries: ProjectEntries {
                tools: host.home.map(|home| project_entry(program, home)),
                session: Some(session_entry(profile, host)),
            },
            uses_legacy_project: false,
        }
    }
}

/// The project file that holds the server the runs in a folder share.
const PROJECT_ENTRY_FILE: &str = ".grok/config.toml";

/// Where the project file holds the server the runs in a folder share.
const TABLE: &[&str] = &["mcp_servers", SERVER];

/// The `[mcp_servers.facade]` table the runs of `program` in a folder share. Grok Build gives a
/// project server only the variables its table lists, so the table passes the run's credential as a
/// reference to Grok Build's own, `${NAME}`, beside the Facade home. Earlier versions passed the
/// home as a reference too.
fn project_entry(program: &str, home: &str) -> ProjectEntry {
    shared(program, home, |mut server, home| {
        server["env"] = json!({
            RUN_TOKEN: format!("${{{RUN_TOKEN}}}"),
            "FACADE_HOME": home.unwrap_or("${FACADE_HOME}"),
        });
        ProjectEntry::toml(PROJECT_ENTRY_FILE, TABLE, server)
    })
}

/// LIFE-48: one native hook shared by the runs in the project. Its command holds no run identity;
/// the hook verifies the closest CLI process before resolving the current run's session file.
fn session_entry(profile: &Profile, host: HookHost<'_>) -> ProjectEntry {
    let entry = |host| {
        let args = [HookArg::Word("--cli"), HookArg::Word(&profile.catalog.cli)];
        let command = hook_command(profile, host, "session-start", &args, []);
        ProjectEntry::session_hook(
            ".grok/hooks/facade.json",
            json!({ "hooks": { "SessionStart": [{ "hooks": [{
                "type": "command", "command": command,
            }] }] } }),
        )
    };
    entry(host).or_earlier([entry(HookHost { home: None, ..host })])
}

#[cfg(test)]
mod tests {
    use facade_base::model::agent::WaitKind;
    use facade_base::terminal::KeyRecord;
    use facade_kernel::rules::config::toml_string;
    use facade_kernel::rules::reading::{ScreenState, read_wait};
    use facade_kernel::rules::typing;
    use facade_kernel::rules::typing::LineBreakKey;

    use super::*;
    use crate::test_support::recorded;
    use crate::test_support::{
        breaks_lines_with, built_in, expected, labeled, read_state, runs_its_name_on_path, written,
    };

    /// SEC-42, START-67: the table names the home. A table that an earlier version left in a
    /// project, with a reference to the variable, is this home's too and comes out byte for byte.
    #[test]
    fn start_67_the_project_table_names_the_home_and_knows_what_earlier_versions_wrote() {
        let entry = project_entry("/opt/facade/bin/facade-mcp", "/home/.facade");
        let file = Path::new(PROJECT_ENTRY_FILE);
        let written = std::iter::once((entry.clone(), "/home/.facade"));
        for (entry, home) in written.chain(entry.earlier().map(|one| (one, "${FACADE_HOME}"))) {
            let value = entry.value();
            let args: Vec<String> = value["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|arg| toml_string(arg.as_str().unwrap()))
                .collect();
            let before = format!(
                "[mcp_servers.facade]\ncommand = {}\nargs = [{}]\nenv = {{ FACADE_RUN_TOKEN = \
                 \"${{FACADE_RUN_TOKEN}}\", FACADE_HOME = \"{home}\" }}\n",
                toml_string(value["command"].as_str().unwrap()),
                args.join(", "),
            );
            assert_eq!(entry.add(file, None), Ok(Some(before.clone())));
            let theirs = "model = \"m\"\n";
            let left = format!("{theirs}\n{before}");
            assert_eq!(
                entry.take_out(left.as_bytes()),
                Some((theirs.to_owned(), false))
            );
        }
    }

    /// A start screen and a question form show no state.
    #[test]
    fn the_recorded_screens_show_every_state_it_reads() {
        let shown = [
            "blocked:auth",
            "blocked:permission",
            "idle",
            "none",
            "working",
        ];
        assert_eq!(expected("grok"), shown);
    }

    /// Grok Build 1.0.104 draws its `Help improve Grok` notice, and the messages it has queued,
    /// between its spinner row and its box. 40 columns wide they put the spinner row 10 and 13 rows
    /// over the box's prompt row. A row in the conversation, which starts five columns in or more, is
    /// no spinner row even when it ends in `[stop]`. Where no box shows, as under a question form, no
    /// spinner row counts, and the question is what reads.
    #[test]
    fn the_spinner_row_is_read_at_any_distance_above_the_box() {
        let cli = built_in("grok");
        let screen = |folder: &str, label: &str| labeled("grok", folder, "grok", label);
        let state = |screen: &serde_json::Value| {
            written(read_state(cli, &recorded::view_of(screen).into()))
        };
        for label in [
            "grok-1.0.104-windows-40/working",
            "grok-1.0.104-windows-40/working-queued",
        ] {
            assert_eq!(state(&screen("state", label)), "working", "{label}");
        }

        // The turn is over, and the conversation quotes the spinner row seven and five columns in.
        let done = screen("state", "grok-1.0.104-windows-120/done");
        let mut quoted = done.clone();
        quoted["rows"][27] =
            serde_json::json!({ "cells": "       \\ Waiting for…   0.0s ↓1.81k [stop]" });
        quoted["rows"][12] =
            serde_json::json!({ "cells": "     / Thinking…      2.1s ↓2.25k [stop]" });
        assert_eq!(state(&done), "idle");
        assert_eq!(state(&quoted), "idle");

        // Grok Build draws a row three columns in that ends in `[stop]` only while it works, and it
        // redraws its whole screen, so no such row stays once a turn is over; none does in the runs
        // recorded. The reader takes one even at the top of the screen for the spinner row.
        let mut far = done.clone();
        far["rows"][2] = serde_json::json!({ "cells": "   / Thinking…      2.1s ↓2.25k [stop]" });
        assert_eq!(state(&far), "working");

        for label in [
            "grok-1.0.104-windows-120/ask-question",
            "grok-1.0.104-windows-40/ask-question",
        ] {
            assert_eq!(state(&screen("input", label)), "none", "{label}");
        }
    }

    /// MSG-48. The terminal's short layout has a narrower margin. Both captures start at launch.
    #[test]
    fn msg_48_grok_is_idle_at_both_terminal_heights() {
        let cli = built_in("grok");
        for (cols, rows) in [(129, 16), (120, 30)] {
            let file = format!("dialogs/grok-2.0.21-ready-{cols}x{rows}.json");
            let data = std::fs::read(recorded::case("grok", &file)).unwrap();
            let data: serde_json::Value = serde_json::from_slice(&data).unwrap();
            let mut screen = facade_screen::Screen::new(cols, rows, 0);
            let output = data["output"].as_str().unwrap().as_bytes();
            let mut start = 0;
            let mut check = |end, expected| {
                screen.feed(&output[start..end]);
                start = end;
                assert!(screen.output_frame_complete(), "{file} at byte {end}");
                assert_eq!(
                    read_state(cli, &screen.view().into()),
                    expected,
                    "{file} at byte {end}"
                );
            };
            if rows == 16 {
                // Ends of recorded writes 7, 9, 31 and 32.
                check(3944, None); // Welcome with the resume shortcut
                check(5847, None); // Starting the session
                check(14049, None); // Last spinner
                check(14141, Some(ScreenState::Idle));
            }
            check(output.len(), Some(ScreenState::Idle));
        }
    }

    /// MSG-30, MSG-48. Grok Build 2.0.13 puts its question form in place of the message box. The form
    /// needs both its choices and a row under them, option z or the navigation hint, so neither alone
    /// is taken for a question. Narrow terminals cut the submit hint.
    #[test]
    fn msg_30_a_question_form_needs_its_choices_and_its_submit_hint() {
        let cli = built_in("grok");
        let form = labeled(
            "grok",
            "input",
            "grok-2.0.13-question",
            "grok-2.0.13/ask-question",
        );
        let wait = |screen: &serde_json::Value| read_wait(cli, &recorded::view_of(screen).into());
        assert_eq!(wait(&form), Some(WaitKind::Question));
        for parts in [&["(○)"][..], &["z (○)", "↑/↓ navigate"]] {
            let mut partial = form.clone();
            let mut removed = 0;
            for row in partial["rows"].as_array_mut().unwrap() {
                let cells = row["cells"].as_str().unwrap();
                if parts.iter().any(|part| cells.contains(part)) {
                    row["cells"] = "".into();
                    removed += 1;
                }
            }
            assert!(removed >= parts.len(), "{parts:?}");
            assert_eq!(wait(&partial), None, "without {parts:?}");
        }
    }

    #[test]
    fn the_native_name_uses_its_default_program_on_path() {
        runs_its_name_on_path("grok");
    }

    /// Grok Build's own footer on Windows reads "Alt+Enter:newline".
    #[test]
    fn a_console_line_break_goes_as_the_key_the_rule_names() {
        breaks_lines_with("grok", LineBreakKey::AltEnter, KeyRecord::ALT_ENTER);
        // The typist tests type into Grok Build with these settings.
        let grok = &typing::rule(built_in("grok")).windows;
        assert_eq!(
            (grok.per_char_ms, grok.records_above_bmp, grok.line_break),
            (3, true, Some(LineBreakKey::AltEnter))
        );
    }
}
