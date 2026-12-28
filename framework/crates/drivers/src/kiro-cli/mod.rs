//! Kiro.
//!
//! Its runs in one project share the `facade` agent, with the hook that reports their sessions. The
//! agent files that earlier versions placed, one for each run, are retired.

mod launch;
mod session;

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use facade_base::files::{ReadError, directory_entries, read_small};
use facade_base::model::error::ErrorBody;
use facade_base::process::executable;
use facade_base::programs::{encoded_powershell, powershell_word, program_name, shell_word};
use facade_base::system::{SYSTEM, System, env_var, home_folder_in};
use facade_kernel::interface::history::Folder;
use facade_kernel::interface::hooks::{Hook, HookHost, HookOutcome, session_start};
use facade_kernel::interface::mcp::SERVER;
use facade_kernel::interface::reading::Reading;
use facade_kernel::interface::tools::{
    NativeRelay, ProjectEntries, ProjectEntry, RecoveredProject, RelayOwner, Tools, shared_entry,
};
use facade_kernel::interface::{Env, Profile, Program};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {}

impl Program for Driver {}

impl Tools for Driver {
    /// Requires `FACADE_RUN` to point to the run's folder when the hook command names the CLI. Kiro
    /// runs in the same project share a hook whose command names no run. The driver skips the
    /// `FACADE_RUN` check for commands from Facade Framework 0.1.0 or 0.1.1 that omit the CLI's
    /// name. Those versions did not set `FACADE_RUN` for Kiro (START-36).
    fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
        let named = env_var(hook.env, RUN_FOLDER).and_then(|run| fs::canonicalize(run).ok());
        if hook.names_cli && (named.is_none() || named.as_deref() != hook.folder) {
            return HookOutcome::default();
        }
        session_start(hook)
    }

    fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        let image = |process| executable(process).ok().flatten();
        let images: Vec<_> = relay.helpers.iter().map(image).collect();
        Ok(if start_relay(&images) {
            RelayOwner::Run
        } else {
            RelayOwner::Other
        })
    }

    /// A run that an earlier version gave an agent file of its own does not use the shared one.
    fn recover(
        &self,
        profile: &Profile,
        run: Option<&Path>,
        program: &str,
        host: HookHost<'_>,
    ) -> RecoveredProject {
        if run.is_some_and(holds_note) {
            return RecoveredProject::default();
        }
        RecoveredProject {
            entries: ProjectEntries {
                tools: host
                    .home
                    .map(|home| project_entry(profile, program, host.facade, home)),
                session: None,
            },
            uses_legacy_project: false,
        }
    }
}

impl Reading for Driver {}

/// Whether `images` lists exactly the two helpers Kiro uses to start a relay, `bun` followed by
/// `node`.
fn start_relay(images: &[Option<PathBuf>]) -> bool {
    let names = images
        .iter()
        .map(|image| image.as_deref().map(program_name));
    names.eq([Some("bun".into()), Some("node".into())])
}

/// The environment variable that identifies the run's folder for Kiro's shared hook (START-36).
const RUN_FOLDER: &str = "FACADE_RUN";

const PROFILE: &str = "facade";
const PROJECT_ENTRY_FILE: &str = ".kiro/agents/facade.json";

/// The whole JSON profile used for this CLI's shared agent.
fn whole(file: impl Into<PathBuf>, value: Value) -> ProjectEntry {
    ProjectEntry::profile(
        file,
        value,
        "is an existing Kiro agent profile that does not match this Facade Framework installation",
        concat!(
            "Added the shared facade agent profile at .kiro/agents/facade.json where it was ",
            "missing. Kiro reads agent profiles from its own and the project's folders. Sessions ",
            "launched outside Facade Framework can see this profile, but its MCP server starts ",
            "only in a Facade Framework run. After the last run using it in this folder ends, ",
            "Facade Framework removes the file it added if it has not been changed.",
        ),
    )
}

/// SEC-42, SEC-43: the project agent is the same for every run in this folder. The launcher
/// reads the run's credential from its environment. Kiro gives the model the relay's instructions.
fn project_entry(cli: &Profile, program: &str, facade: &str, home: &str) -> ProjectEntry {
    shared_entry(program, home, |server, home| {
        let hook = session_hook(&cli.catalog.cli, facade, home);
        whole(
            PROJECT_ENTRY_FILE,
            json!({
                "name": PROFILE,
                "description": "Facade",
                "tools": ["@builtin", "@mcp"],
                "includeMcpJson": true,
                "includePowers": true,
                "mcpServers": { SERVER: server },
                "permissions": { "rules": [
                    { "capability": "mcp", "match": ["facade/*"], "effect": "allow" },
                ] },
                "hooks": [{
                    "name": "facade-session",
                    "trigger": "SessionStart",
                    "action": { "type": "command", "command": hook },
                }],
            }),
        )
        .selected_by(cli.tools.entry_args.clone())
    })
}

/// Builds the command that reports a session. If `home` is `None`, builds the command used by
/// earlier versions. It names neither the CLI nor the Facade home, so the hook looks up the CLI in
/// the agent's record.
fn session_hook(cli: &str, facade: &str, home: Option<&str>) -> String {
    match SYSTEM {
        System::Unix => {
            let named = home.map(shell_word);
            let named = named.map(|home| format!(" --cli {cli} --home {home}"));
            let (facade, named) = (shell_word(facade), named.unwrap_or_default());
            format!("{facade} hook session-start{named}")
        }
        System::Windows => {
            let named = home.map(powershell_word);
            let named = named.map(|home| format!(" '--cli' '{cli}' '--home' {home}"));
            let (facade, named) = (powershell_word(facade), named.unwrap_or_default());
            let script = format!("& {facade} 'hook' 'session-start'{named}; exit $LASTEXITCODE");
            encoded_powershell(&script)
        }
    }
}

/// The record, in a run's folder, of the agent file that a version before the shared entry gave the
/// run (START-36, SEC-42).
const NOTE: &str = "workspace-file.json";

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
struct Note {
    workspace: PathBuf,
    relative: PathBuf,
    digest: Vec<u8>,
    bytes: u64,
}

/// Whether `run`, a run's folder, holds the record of an agent file of its own.
fn holds_note(run: &Path) -> bool {
    run.join(NOTE).is_file()
}

/// Removes an agent file the run still owns, and the folders it leaves empty. User edits and
/// substituted paths are left alone.
fn retire(run: &Path) -> io::Result<()> {
    let note_path = run.join(NOTE);
    let data = match fs::read(&note_path) {
        Ok(data) => data,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let note: Note = serde_json::from_slice(&data)?;
    let path = match target(&note.workspace, &note.relative) {
        Ok(path) => path,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::InvalidInput
            ) =>
        {
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    for candidate in [&path.with_extension("json.tmp"), &path] {
        remove_matching(candidate, &note)?;
    }
    let folders = note.relative.components().count() - 1;
    for folder in path.ancestors().skip(1).take(folders) {
        // Another file keeps its folder.
        if fs::remove_dir(folder).is_err() {
            break;
        }
    }
    remove_if_present(&note_path)
}

fn remove_matching(path: &Path, note: &Note) -> io::Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if !meta.is_file() || meta.len() != note.bytes {
        return Ok(());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(note.bytes + 1)
        .read_to_end(&mut bytes)?;
    if Sha256::digest(&bytes).as_slice() == note.digest {
        remove_if_present(path)?;
    }
    Ok(())
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Every config parent must still be inside the same canonical workspace.
fn target(workspace: &Path, relative: &Path) -> io::Result<PathBuf> {
    if workspace.canonicalize()? != workspace {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "workspace path changed",
        ));
    }
    let unsafe_path =
        || io::Error::new(io::ErrorKind::InvalidInput, "unsafe workspace config path");
    let mut path = workspace.to_path_buf();
    let mut parts = relative.components().peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else {
            return Err(unsafe_path());
        };
        path.push(name);
        if parts.peek().is_none() {
            return Ok(path);
        }
        if !fs::symlink_metadata(&path)?.is_dir() || path.canonicalize()? != path {
            return Err(unsafe_path());
        }
    }
    Err(unsafe_path())
}

/// The folder of the person's Kiro configuration and sessions: `KIRO_HOME`, or `.kiro` in `home`.
fn config_dir(home: Option<&Path>, env: &BTreeMap<String, String>) -> Option<PathBuf> {
    let override_path = env_var(env, "KIRO_HOME").map(|path| Path::new(path.trim()));
    override_path
        .filter(|path| {
            path.is_absolute()
                && path.parent().is_some()
                && home.is_none_or(|home| !home.starts_with(path))
        })
        .map(Path::to_path_buf)
        .or_else(|| home.map(|home| home.join(".kiro")))
}

/// What Kiro V3 keeps of a session beside its transcript.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    id: String,
    title: Option<String>,
    agent_mode: Option<String>,
    workspace_paths: Vec<PathBuf>,
    parent_execution_id: Option<String>,
    last_modified_at: Option<String>,
    created_at: Option<String>,
}

fn metadata_in(root: &Path, scope: &Folder<'_>) -> Result<Vec<(PathBuf, Meta)>, ReadError> {
    let mut result = Vec::new();
    let sessions = root.join("sessions");
    for bucket in directory_entries(&sessions, |name| {
        name.len() == 16 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
    })? {
        for session in directory_entries(&bucket, |name| {
            session::session_id(name).as_deref() == Some(name) && scope.includes_id(name)
        })? {
            // The file may be incomplete while Kiro is writing it.
            let meta = read_small(&session.join("session.json"), 1024 * 1024)?
                .and_then(|bytes| serde_json::from_slice::<Meta>(&bytes).ok());
            let Some(meta) = meta else {
                continue;
            };
            if session.file_name().and_then(|name| name.to_str()) == Some(meta.id.as_str())
                && meta.parent_execution_id.is_none()
                && meta.workspace_paths.iter().any(|path| scope.matches(path))
            {
                result.push((session, meta));
            }
        }
    }
    Ok(result)
}

fn profile(root: &Path, scope: &Folder<'_>) -> Result<Option<String>, ReadError> {
    for (_, meta) in metadata_in(root, scope)? {
        if let Some(mode) = meta.agent_mode {
            return Ok(Some(mode));
        }
    }
    Ok(None)
}

/// Looks up the profile associated with a saved Kiro session in this folder.
fn saved_profile(folder: &Path, environment: &Env, id: &str) -> Option<String> {
    let home = home_folder_in(environment).map(|home| folder.join(home));
    let root = config_dir(home.as_deref(), environment)?;
    profile(&root, &Folder::new(folder, Some(id)))
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use facade_base::model::agent::WaitKind;
    use facade_base::model::error::Reason;
    use facade_base::test_support::TestFolder;
    use facade_kernel::interface::launch::Launch;
    use facade_kernel::interface::reading::{CliState, Pattern, read_wait, startup};
    use facade_kernel::interface::session::SessionChange;
    use facade_screen::Screen;

    use super::*;
    use crate::test_support::recorded::{self, view_of};
    use crate::test_support::{
        ID, built_in, control, labeled, program_on_path, reach, read_state, runs_its_name_on_path,
        waits_without_its_composer, written,
    };

    /// Checks that Kiro's shared hook requires `FACADE_RUN` to point to the run's folder when the
    /// command names the CLI. If a command from 0.1.0 or 0.1.1 omits the CLI's name, the hook
    /// records the session even when `FACADE_RUN` is unset (START-36).
    #[test]
    fn start_36_the_shared_hook_reports_only_to_the_run_its_environment_names() {
        let folder = TestFolder::new("kiro-hook");
        let [run, other, missing] = ["run", "other", "missing"].map(|name| folder.join(name));
        fs::create_dir_all(&run).unwrap();
        fs::create_dir_all(&other).unwrap();
        let found = fs::canonicalize(&run).unwrap();
        let input = json!({ "hook_event_name": "SessionStart", "session_id": ID }).to_string();
        for (names_cli, named, reports) in [
            (true, Some(&run), true),
            (true, Some(&other), false),
            (true, Some(&missing), false),
            (true, None, false),
            (false, None, true),
        ] {
            let env = named.map(|run| (RUN_FOLDER.into(), run.to_str().unwrap().into()));
            let outcome = built_in("kiro-cli").on_hook(&Hook {
                event: "session-start",
                names_cli,
                input: input.as_bytes(),
                env: &env.into_iter().collect(),
                folder: Some(&found),
                run_process: &|| None,
                instructions: None,
            });
            let reported = matches!(outcome.session, SessionChange::Set(_));
            assert_eq!(reported, reports, "names the CLI: {names_cli}, {named:?}");
        }
    }

    /// Checks that the relay belongs to the run only when Kiro's `bun` starts `node` and that
    /// `node` process starts the relay (SEC-25).
    #[test]
    fn a_relay_is_the_run_s_only_below_kiro_s_own_helpers() {
        let started_by = |names: &[Option<&str>]| {
            let images: Vec<_> = names.iter().map(|name| name.map(PathBuf::from)).collect();
            start_relay(&images)
        };
        let (bun, node) = (Some("/kiro/bun"), Some("/kiro/node"));
        assert!(started_by(&[bun, node]));
        for others in [
            &[][..],
            &[bun],
            &[node],
            &[node, bun],
            &[bun, None],
            &[bun, node, Some("/bin/sh")],
        ] {
            assert!(!started_by(others), "{others:?}");
        }
    }

    #[test]
    fn a_retired_agent_file_leaves_the_workspace_as_it_was() {
        let folder = TestFolder::new("kiro-placed");
        let (run, workspace) = (folder.join("run"), folder.join("workspace"));
        fs::create_dir_all(&run).unwrap();
        fs::create_dir_all(&workspace).unwrap();
        let contents = b"{\"name\":\"facade-0123456789abcdef\"}";
        let note = Note {
            workspace: workspace.canonicalize().unwrap(),
            relative: PathBuf::from(".kiro/agents/facade-0123456789abcdef-0000000000000001.json"),
            digest: Sha256::digest(contents).to_vec(),
            bytes: contents.len() as u64,
        };
        let file = workspace.join(&note.relative);
        let place = || {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, contents).unwrap();
            fs::write(run.join(NOTE), serde_json::to_vec(&note).unwrap()).unwrap();
        };

        place();
        assert!(file.is_file());
        retire(&run).unwrap();
        assert!(!workspace.join(".kiro").exists());
        assert!(workspace.is_dir());

        let own = workspace.join(".kiro/agents/own.json");
        fs::create_dir_all(own.parent().unwrap()).unwrap();
        fs::write(&own, "{}").unwrap();
        place();
        retire(&run).unwrap();
        assert!(own.is_file() && !file.exists());
    }

    /// A run with an agent file of its own uses no shared entry, so it holds none after a restart.
    #[test]
    fn a_run_with_an_agent_file_of_its_own_recovers_no_shared_entry() {
        let run = TestFolder::new("kiro-recover");
        let cli = crate::catalog().get("kiro-cli").unwrap().unwrap();
        let recover = |run: Option<&Path>| {
            let host = HookHost {
                facade: "/opt/facade",
                home: Some("/home/.facade"),
            };
            Driver {}.recover(cli.profile(), run, "/opt/facade-mcp", host)
        };
        let shared = recover(None);
        assert!(shared.entries.tools.is_some());
        assert_eq!(recover(Some(&run)), shared);
        fs::write(run.join(NOTE), "{}").unwrap();
        assert_eq!(recover(Some(&run)), RecoveredProject::default());
    }

    #[test]
    fn a_record_that_cannot_be_read_fails_the_end_of_its_run() {
        let run = TestFolder::new("kiro-end-run");
        assert_eq!(Driver {}.end_run(&run), Ok(()));
        fs::write(run.join(NOTE), "{").unwrap();
        let why = Driver {}.end_run(&run).unwrap_err();
        let start = format!("could not retire the workspace file of {}: ", run.display());
        assert!(why.starts_with(&start) && why.len() > start.len(), "{why}");
        assert!(run.join(NOTE).is_file(), "kept for another try");
    }

    #[test]
    fn start_13_kiro_finds_its_trust_warning_wrapped_in_a_narrow_terminal() {
        let cli = built_in("kiro-cli");
        let question = startup(cli).trust.as_ref().unwrap();
        let shows = |screen: &serde_json::Value, pattern: &Pattern| {
            view_of(screen).rows.iter().any(|row| {
                let text: String = row.iter().map(|cell| cell.text()).collect();
                pattern.is_match(text.trim_end())
            })
        };
        let reads = |screen: &serde_json::Value| read_wait(cli, &view_of(screen).into());
        let mut wrong = Vec::new();

        let recorded_screen = labeled(
            "kiro-cli",
            "input",
            "kiro-cli-platforms",
            "kiro-cli-3.8.2-macos-text-40/question",
        );
        let mut accepting = recorded_screen.clone();
        accepting["rows"][29] = serde_json::json!({ "cells": "   No, exit" });
        accepting["rows"][30] = serde_json::json!({ "cells": " ❯ Yes, I accept" });
        accepting["cursor"]["y"] = 30.into();
        for (name, screen, selected) in [
            ("the recorded screen", &recorded_screen, false),
            (
                "the recorded screen with the trusting answer selected",
                &accepting,
                true,
            ),
        ] {
            let reading = reads(screen);
            let found = [&question.shown, &question.answer, &question.selected]
                .map(|pattern| shows(screen, pattern));
            if reading.is_none() || found != [true, true, selected] {
                wrong.push(format!(
                    "{name}: {reading:?}; question, trusting answer, its selection found: {found:?}",
                ));
            }
        }

        // `text` as its first line stands where the terminal wraps it after one of its words, from
        // `shortest` on, and whole.
        fn cuts<'a>(text: &'a str, shortest: &str) -> Vec<&'a str> {
            text.match_indices(' ')
                .map(|(at, _)| &text[..at])
                .chain([text])
                .filter(|cut| cut.len() >= shortest.len())
                .collect()
        }
        let heading = "Warning: Kiro is running in trust all tools mode";
        let paragraph = "By proceeding, you confirm that you understand the risks and accept \
                         responsibility for all actions taken during this session.";
        for line in cuts(heading, "Warning: Kiro is running")
            .into_iter()
            .chain(cuts(paragraph, "By proceeding, you confirm"))
        {
            if !question.shown.is_match(&format!(" {line}")) {
                wrong.push(format!("{line:?} is not taken for the question"));
            }
        }
        let footer = "esc to cancel · ↑↓ to navigate · ↵ to select";
        for line in cuts(footer, "esc to cancel") {
            if line.chars().count() + 2 > 40 {
                continue;
            }
            let mut screen = recorded_screen.clone();
            screen["rows"][33] = serde_json::json!({ "cells": format!("  {line}") });
            let rest = footer[line.len()..].trim_start();
            screen["rows"][34] = serde_json::json!({ "cells": format!("   {rest}") });
            let reading = reads(&screen);
            if reading.is_none() {
                wrong.push(format!("the footer cut to {line:?}: {reading:?}",));
            }
        }

        for line in [
            " Warning: Kiro is running in a sandbox",
            " Warning: Kiro is running in trust all tools mode for now",
            " Note: Warning: Kiro is running in trust all tools mode",
            " By proceeding, you confirm that you accept the terms",
        ] {
            if question.shown.is_match(line) {
                wrong.push(format!("{line:?} is taken for the question"));
            }
        }
        for line in [
            "  esc to cancel the request",
            "  press esc to cancel · ↑↓ to navigate",
        ] {
            let mut screen = recorded_screen.clone();
            screen["rows"][33] = serde_json::json!({ "cells": line });
            screen["rows"][34] = serde_json::json!({ "cells": "" });
            let reading = reads(&screen);
            if reading.is_some() {
                wrong.push(format!("the footer replaced by {line:?}: {reading:?}",));
            }
        }
        let screens: Vec<_> = recorded::screens("kiro-cli", "input", "kiro-cli")
            .into_iter()
            .chain(recorded::screens("kiro-cli", "input", "kiro-cli-platforms"))
            .collect();
        for screen in &screens {
            let found = [&question.shown, &question.answer].map(|pattern| shows(screen, pattern));
            if found[0] != found[1] {
                wrong.push(format!(
                    "{}: question, trusting answer found: {found:?}",
                    screen["label"]
                ));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} wrong:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    #[test]
    fn msg_59_wrapped_controls_do_not_join_history_to_a_live_input_hint() {
        let mut screen = Screen::new(40, 6, 0);
        let kiro = built_in("kiro-cli");
        screen.feed("  esc to cancel ·\r\n   ↵ to select\r".as_bytes());
        let view = screen.view();
        assert!(view.cursor_visible);
        assert_eq!(view.cursor.1, 1);
        assert_eq!(read_wait(kiro, &view.into()), None);
        screen.feed(b"\x1b[?25l");
        let view = screen.view().into();
        assert_eq!(read_wait(kiro, &view), Some(WaitKind::Unknown));
        screen.feed(b"\r\n1\r\n2");
        assert_eq!(
            read_wait(kiro, &screen.view().into()),
            Some(WaitKind::Unknown)
        );
        screen.feed(b"\r\n3\r\n4\r\n5");
        assert_eq!(read_wait(kiro, &screen.view().into()), None);
        assert_eq!(
            control("kiro-cli", &["esc to cancel ·", "", "↵ to select"]),
            None
        );
    }

    #[test]
    fn msg_59_how_far_from_the_bottom_its_controls_count() {
        for (row, rows) in [
            ("esc to cancel · ↵ to select", 6),
            ("You are not logged in. Login now?", 6),
        ] {
            assert_eq!(reach("kiro-cli", row), rows, "{row}");
        }
    }

    /// MSG-48. Its trust question shows at any height, and the input is the line its hidden cursor
    /// is in. Neither the choices of a question nor the spinner of a launch is one.
    #[test]
    fn msg_48_the_recorded_screens_show_their_state() {
        for (label, state) in [
            (
                "kiro-cli-3.8.2-macos-nocolor-120/question",
                "blocked:permission",
            ),
            (
                "kiro-cli-3.8.1-linux-nocolor-120/question-login",
                "blocked:auth",
            ),
            ("kiro-cli-3.8.2-macos-nocolor-80/started", "idle"),
            ("kiro-cli-3.8.2-macos-nocolor-120/draft-multiline", "idle"),
            ("kiro-cli-3.8.2-macos-nocolor-120/menu", "none"),
        ] {
            let screen = labeled("kiro-cli", "input", "kiro-cli-platforms", label);
            let frame = view_of(&screen).into();
            assert_eq!(
                written(read_state(built_in("kiro-cli"), &frame)),
                state,
                "{label}"
            );
        }
        for (file, label, state) in [
            ("kiro-cli", "kiro-3.6.2/work-hint", "working"),
            ("kiro-cli", "kiro-3.6.2/ready-after-work", "idle"),
            (
                "kiro-cli-platforms",
                "kiro-cli-3.8.2-macos-nocolor-120/working",
                "working",
            ),
            (
                "kiro-cli-platforms",
                "kiro-cli-3.8.2-macos-colors-120/working",
                "working",
            ),
            (
                "kiro-cli-platforms",
                "kiro-cli-3.8.2-macos-nocolor-120/empty-after-answer",
                "idle",
            ),
        ] {
            let frame = view_of(&labeled("kiro-cli", "input", file, label)).into();
            assert_eq!(
                written(read_state(built_in("kiro-cli"), &frame)),
                state,
                "{label}"
            );
        }
        // While it writes its answer, only the hint of its empty input says that it works.
        let mut answering = labeled("kiro-cli", "input", "kiro-cli", "kiro-3.6.2/work-hint");
        for row in answering["rows"].as_array_mut().unwrap() {
            if row["cells"].to_string().contains("Thinking...") {
                *row = serde_json::json!({ "cells": "• 2" });
            }
        }
        let frame = view_of(&answering).into();
        assert_eq!(
            read_state(built_in("kiro-cli"), &frame),
            Some(CliState::Working)
        );

        let mut screen = Screen::new(120, 30, 0);
        screen.feed("⠋ Launching...".as_bytes());
        let frame = screen.view().into();
        assert_eq!(read_state(built_in("kiro-cli"), &frame), None);
    }

    #[test]
    fn msg_30_a_screen_its_status_patterns_read_as_blocked_is_a_wait() {
        waits_without_its_composer(
            "kiro-cli",
            " Trust this workspace?",
            WaitKind::Permission,
            "› ",
        );
    }

    /// Its former name `kiro` names no CLI.
    #[test]
    fn the_native_name_uses_its_default_program_on_path() {
        let folder = runs_its_name_on_path("kiro-cli");
        assert_eq!(
            program_on_path("kiro", "{}", &folder),
            Err(Reason::NotFound)
        );
    }
}
