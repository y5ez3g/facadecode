//! Configures the MCP server and session hook that Grok Build runs share in a project. Neither
//! entry names a run, so the hook checks its process ancestry to identify the run.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use facade_base::files::replace_file;
use facade_base::model::error::ErrorBody;
use facade_base::process::{
    ProcessIdentity, environment, executable, own_identity, parent_identity,
};
use facade_base::programs::{encoded_powershell, powershell_word, program_name, shell_word};
use facade_base::service::{Service, live_holder};
use facade_base::system::{SYSTEM, System, env_var};
use facade_kernel::interface::hooks::{Hook, HookOutcome, session_start};
use facade_kernel::interface::launch::Project;
use facade_kernel::interface::mcp::{RUN_TOKEN, launcher};
use facade_kernel::interface::session::SessionChange;
use facade_kernel::interface::tools::{NativeRelay, RelayOwner, Tools};
use serde_json::{Value, json};

use super::Driver;

impl Tools for Driver {
    /// Accepts a session report from the shared project hook only if the hook's nearest Grok Build
    /// ancestor is the CLI process that the keeper started (LIFE-48).
    fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
        let outcome = session_start(hook);
        if outcome.session == SessionChange::Ignore || !hook.folder.is_some_and(below_the_run_s_cli)
        {
            return HookOutcome::default();
        }
        outcome
    }

    /// Treats a relay without a run credential as part of this run only if Grok Build started it
    /// directly.
    fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        Ok(match relay.helpers {
            [] => RelayOwner::Run,
            _ => RelayOwner::Other,
        })
    }
}

/// The project configuration file that holds the shared server entry.
pub(super) const PROJECT_FILE: &str = ".grok/config.toml";

/// The session hook file shared by Grok Build runs in the same project folder. Facade Framework
/// supplies the entire file.
pub(super) const HOOK_FILE: &str = ".grok/hooks/facade.json";

/// Builds the TOML table for the relay `program` in the Facade home `home`. Grok Build passes each
/// server only the environment variables listed in its table. The table therefore references
/// [`RUN_TOKEN`] in Grok Build's environment.
fn server_table(program: &str, home: &str) -> String {
    let (command, args) = launcher(program);
    let args: Vec<String> = args.iter().map(|arg| toml_string(arg)).collect();
    format!(
        "[mcp_servers.facade]\ncommand = {}\nargs = [{}]\nenv = {{ {RUN_TOKEN} = \"${{{RUN_TOKEN}}}\", FACADE_HOME = {} }}\n",
        toml_string(&command),
        args.join(", "),
        toml_string(home),
    )
}

/// Quotes `text` as a JSON string and escapes DEL (U+007F), which TOML forbids as a literal
/// character in a string.
fn toml_string(text: &str) -> String {
    Value::from(text).to_string().replace('\u{7f}', "\\u007F")
}

/// Returns the current server table and the version written by 0.1.0 and 0.1.1. Runs started by
/// those versions may still use the older table (SEC-42, START-67).
fn server_tables(project: &Project<'_>) -> [String; 2] {
    [project.home, "${FACADE_HOME}"].map(|home| server_table(project.facade_mcp, home))
}

/// Adds the shared server entry to the project file if it is missing. On failure, leaves the file
/// unchanged and returns `Err` with the reason.
pub(super) fn add_server(project: &Project<'_>) -> Result<(), String> {
    let file = project.folder.join(PROJECT_FILE);
    if file.is_symlink() {
        return Err(format!(
            "{} is a symbolic link. The link was left unchanged. Facade Framework tools are unavailable for this run",
            file.display()
        ));
    }
    let bytes = read(&file).map_err(|error| could_not_read(&file, &error))?;
    let added = with_server(bytes.as_deref(), project).map_err(|why| {
        format!(
            "{} {why}. The configuration was left unchanged. Facade Framework tools are unavailable for this run",
            file.display()
        )
    })?;
    added.map_or(Ok(()), |text| write(&file, &text))
}

/// Tries to remove both the shared server entry and the shared session hook, even if removing one
/// of them fails.
pub(super) fn take_out(project: &Project<'_>, unused: &[PathBuf]) -> Result<(), String> {
    let server = unused
        .contains(&project.folder.join(PROJECT_FILE))
        .then(|| take_out_server(project));
    let hook = unused
        .contains(&project.folder.join(HOOK_FILE))
        .then(|| take_out_hook(project));
    let failed: Vec<String> = [server, hook]
        .into_iter()
        .flatten()
        .filter_map(Result::err)
        .collect();
    match failed.is_empty() {
        true => Ok(()),
        false => Err(failed.join("; ")),
    }
}

/// Removes the shared server entry and preserves the person's settings. Deletes the file if it
/// contained only the shared entry.
fn take_out_server(project: &Project<'_>) -> Result<(), String> {
    let file = project.folder.join(PROJECT_FILE);
    if file.is_symlink() {
        return Ok(());
    }
    let bytes = read(&file).map_err(|error| {
        format!(
            "could not read {} to take the facade server out of it: {error}",
            file.display()
        )
    })?;
    let Some(rest) = bytes.and_then(|bytes| without_server(&bytes, project)) else {
        return Ok(());
    };
    let changed = match rest {
        Rest::Text(text) => replace_file(&file, text.as_bytes()),
        Rest::Nothing => delete(project, PROJECT_FILE),
    };
    changed.map_err(|error| {
        format!(
            "could not take the facade server out of {}: {error}",
            file.display()
        )
    })
}

/// Appends the shared server table to the file contents in `bytes`, or builds a new file if `bytes`
/// is `None`. Returns `Ok(None)` if the table is already present.
fn with_server(
    bytes: Option<&[u8]>,
    project: &Project<'_>,
) -> Result<Option<String>, &'static str> {
    let [table, _] = server_tables(project);
    let Some(bytes) = bytes else {
        return Ok(Some(table));
    };
    let text = std::str::from_utf8(bytes).map_err(|_| "is not valid UTF-8 text for TOML")?;
    let config: toml::Table = text.parse().map_err(|_| "is not valid TOML")?;
    if let Some(theirs) = shared_server(&config) {
        let ours = server_tables(project);
        return match ours.iter().any(|ours| is_table(theirs, ours)) {
            true => Ok(None),
            false => Err(
                "defines a facade server that does not match this Facade Framework installation",
            ),
        };
    }
    let added = format!("{text}\n{table}");
    // TOML forbids adding a subtable to an inline table such as `mcp_servers = {}`.
    match added.parse::<toml::Table>() {
        Ok(_) => Ok(Some(added)),
        Err(_) => Err("has an mcp_servers structure that Facade Framework cannot extend"),
    }
}

/// What remains of the project file after removing the shared server table.
#[derive(Debug, PartialEq)]
enum Rest {
    /// The contents to keep. The file may have been empty before the driver added the table.
    Text(String),
    /// The file contained only the shared server table.
    Nothing,
}

/// Returns what remains of `bytes` after removing the shared server table. Returns `None` if the
/// table is missing or cannot be removed without changing other settings.
fn without_server(bytes: &[u8], project: &Project<'_>) -> Option<Rest> {
    let text = std::str::from_utf8(bytes).ok()?;
    let config: toml::Table = text.parse().ok()?;
    let theirs = shared_server(&config)?;
    let table = (server_tables(project).into_iter()).find(|ours| is_table(theirs, ours))?;
    if text == table {
        return Some(Rest::Nothing);
    }
    let rest = match without_text(text, &table) {
        Some(rest) => rest,
        // Grok Build reformatted the file. Remove the table by key.
        None => match without_key(text)? {
            rest if rest.trim().is_empty() => return Some(Rest::Nothing),
            rest => rest,
        },
    };
    lacks_only_the_server(&rest, config).then_some(Rest::Text(rest))
}

fn shared_server(config: &toml::Table) -> Option<&toml::Value> {
    config.get("mcp_servers")?.get("facade")
}

/// Whether `theirs` has the same values as the server table in `ours`.
fn is_table(theirs: &toml::Value, ours: &str) -> bool {
    (ours.parse::<toml::Table>()).is_ok_and(|ours| shared_server(&ours) == Some(theirs))
}

/// Removes `table` from `text` and drops the preceding newline if possible. Returns `None` if the
/// table's text differs. Uses the parser to locate the table because a string elsewhere in the file
/// may contain the same text.
fn without_text(text: &str, table: &str) -> Option<String> {
    let document = toml_edit::Document::parse(text).ok()?;
    let server = document.get("mcp_servers")?.get("facade")?;
    let (before, rest) = text.split_at_checked(server.span()?.start)?;
    let after = rest.strip_prefix(table)?;
    let kept = before.strip_suffix('\n').filter(|kept| {
        // Keep the newline if removing it would join the person's last line to text added after the
        // table.
        after.is_empty() || kept.is_empty() || kept.ends_with('\n')
    });
    Some(format!("{}{after}", kept.unwrap_or(before)))
}

/// Removes the server table, its subtables and the comments immediately above them from `text`.
/// Preserves the layout of the other settings and the file's line endings if they are consistent.
fn without_key(text: &str) -> Option<String> {
    let mut document: toml_edit::DocumentMut = text.parse().ok()?;
    (document.get_mut("mcp_servers")?.as_table_like_mut()?).remove("facade")?;
    // The serializer writes `\n` outside strings.
    let rest = document.to_string();
    let windows = text.matches("\r\n").count();
    Some(match windows > 0 && windows == text.matches('\n').count() {
        true => rest.replace("\r\n", "\n").replace('\n', "\r\n"),
        false => rest,
    })
}

/// Whether `rest` contains exactly the settings in `config` except for the shared server. An empty
/// `mcp_servers` table may remain. Compare debug representations because NaN does not equal itself.
fn lacks_only_the_server(rest: &str, mut config: toml::Table) -> bool {
    let Ok(mut rest) = rest.parse::<toml::Table>() else {
        return false;
    };
    let gone = shared_server(&rest).is_none();
    for config in [&mut rest, &mut config] {
        if let Some(toml::Value::Table(servers)) = config.get_mut("mcp_servers") {
            servers.remove("facade");
            if servers.is_empty() {
                config.remove("mcp_servers");
            }
        }
    }
    gone && format!("{rest:?}") == format!("{config:?}")
}

/// LIFE-48. Builds the session hook shared by all Grok Build runs in the project. The command names
/// no run. The hook checks the nearest Grok Build ancestor before updating the run's session file.
/// Versions 0.1.0 and 0.1.1 omitted the Facade home.
fn hook(facade: &str, home: Option<&str>) -> Value {
    let command = match SYSTEM {
        System::Unix => {
            let home = home.map(|home| format!(" --home {}", shell_word(home)));
            let (facade, home) = (shell_word(facade), home.unwrap_or_default());
            format!("{facade} hook session-start --cli grok{home}")
        }
        System::Windows => {
            let home = home.map(|home| format!(" '--home' {}", powershell_word(home)));
            let (facade, home) = (powershell_word(facade), home.unwrap_or_default());
            encoded_powershell(&format!(
                "& {facade} 'hook' 'session-start' '--cli' 'grok'{home}; exit $LASTEXITCODE"
            ))
        }
    };
    json!({ "hooks": { "SessionStart": [{ "hooks": [{ "type": "command", "command": command }] }] } })
}

/// Whether `bytes` holds the JSON value of the shared session hook.
fn is_hook(bytes: &[u8], project: &Project<'_>) -> bool {
    serde_json::from_slice::<Value>(bytes).is_ok_and(|theirs| {
        let homes = [Some(project.home), None];
        homes
            .iter()
            .any(|home| theirs == hook(project.facade, *home))
    })
}

/// Creates the shared hook file if it is missing. On failure, returns `Err` explaining why the run
/// cannot track session changes.
pub(super) fn add_hook(project: &Project<'_>) -> Result<(), String> {
    let file = project.folder.join(HOOK_FILE);
    if let Some(link) = link_to(&file) {
        return Err(format!(
            "The path {} contains a symbolic link. The link was left unchanged.",
            link.display()
        ));
    }
    match read(&file).map_err(|error| could_not_read(&file, &error))? {
        None => write(
            &file,
            &format!("{:#}\n", hook(project.facade, Some(project.home))),
        ),
        Some(bytes) if is_hook(&bytes, project) => Ok(()),
        Some(_) => Err(format!(
            "The existing file at {} does not match the required session hook configuration. The file was left unchanged.",
            file.display()
        )),
    }
}

/// Removes the shared hook file if its JSON value still matches the shared hook.
fn take_out_hook(project: &Project<'_>) -> Result<(), String> {
    let file = project.folder.join(HOOK_FILE);
    if link_to(&file).is_some() {
        return Ok(());
    }
    let bytes =
        read(&file).map_err(|error| format!("could not read {}: {error}", file.display()))?;
    if !bytes.is_some_and(|bytes| is_hook(&bytes, project)) {
        return Ok(());
    }
    delete(project, HOOK_FILE)
        .map_err(|error| format!("could not remove {}: {error}", file.display()))
}

/// Returns the first symbolic link found when checking `file` and then its parent folders up to but
/// excluding the project root.
fn link_to(file: &Path) -> Option<&Path> {
    let levels = Path::new(HOOK_FILE).components().count();
    file.ancestors().take(levels).find(|path| path.is_symlink())
}

/// Reads the bytes of `file`. Returns `Ok(None)` if the file is missing.
fn read(file: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match fs::read(file) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn could_not_read(file: &Path, error: &std::io::Error) -> String {
    format!("Could not read {}: {error}", file.display())
}

/// Writes `text` to `file`, creating any missing parent folders.
fn write(file: &Path, text: &str) -> Result<(), String> {
    file.parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| replace_file(file, text.as_bytes()))
        .map_err(|error| format!("{} could not be written: {error}", file.display()))
}

/// Deletes the project file `file`, then removes empty parent folders inside the project. Stops at
/// symbolic links because Windows can delete a link even when its target is not empty.
fn delete(project: &Project<'_>, file: &str) -> std::io::Result<()> {
    fs::remove_file(project.folder.join(file))?;
    let folders = Path::new(file).ancestors().skip(1);
    for folder in folders.take_while(|folder| folder.parent().is_some()) {
        let folder = project.folder.join(folder);
        if folder.is_symlink() || fs::remove_dir(folder).is_err() {
            break;
        }
    }
    Ok(())
}

/// START-17, LIFE-48. The hook's inherited agent selects a candidate folder. Check it against
/// the agent the keeper launched in this home, including for hooks that omit --home.
fn below_the_run_s_cli(folder: &Path) -> bool {
    // The shell resolved framework/runs/<agent>/<run> before reading the report.
    let Some(agent) = folder.parent() else {
        return false;
    };
    let Some(name) = agent.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let Some(framework) = agent.ancestors().nth(2) else {
        return false;
    };
    let Ok(Some(keeper)) = live_holder(framework, Service::Keeper) else {
        return false;
    };
    let Ok(mut child) = own_identity() else {
        return false;
    };
    let parents = std::iter::from_fn(|| {
        child = parent_identity(&child).ok().flatten()?;
        Some(child.clone())
    });
    nearest_is_the_run_s(
        name,
        &keeper,
        parents,
        |process| executable(process).ok().flatten(),
        |process| {
            let env = environment(process).ok().flatten()?;
            env_var(&env, "FACADE_AGENT").map(str::to_owned)
        },
    )
}

/// Walk from the hook's parent to the exact keeper. Only its direct child's launch environment
/// identifies the agent. A closer copy of that executable or a program named grok is a nested
/// CLI, even when the installer gave the managed executable a version-specific name.
fn nearest_is_the_run_s(
    agent: &str,
    keeper: &ProcessIdentity,
    parents: impl IntoIterator<Item = ProcessIdentity>,
    image: impl Fn(&ProcessIdentity) -> Option<PathBuf>,
    launched_as: impl FnOnce(&ProcessIdentity) -> Option<String>,
) -> bool {
    let mut below: Vec<(ProcessIdentity, PathBuf)> = Vec::new();
    for process in parents {
        if process == *keeper {
            let Some((cli, own)) = below.pop() else {
                return false;
            };
            return below
                .iter()
                .all(|(_, path)| *path != own && program_name(path) != "grok")
                && launched_as(&cli).as_deref() == Some(agent);
        }
        let Some(path) = image(&process) else {
            return false;
        };
        below.push((process, path));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        built_in, by_system, clean_project, link_folder, owns_only_direct_relays, project,
        reporting, scratch, start_project, write,
    };

    /// Checks that a relay without a run credential belongs to the run only if Grok Build started it
    /// directly (SEC-25).
    #[test]
    fn only_a_relay_that_it_started_directly_is_the_run_s() {
        owns_only_direct_relays("grok");
    }

    /// Returns the shared server table used in these tests.
    fn table() -> String {
        server_table("/opt/facade-mcp", "/home/.facade")
    }

    /// START-39, SEC-42, LIFE-48. Grok Build runs in the same folder share a server table appended
    /// to the person's settings and a hook in a separate file. After the last run ends, cleanup
    /// preserves the original file byte for byte and removes files and folders created for the
    /// runs.
    #[test]
    fn the_server_and_the_hook_go_in_and_come_out() {
        let grok = built_in("grok");
        for theirs in [
            None,
            Some(""),
            Some("# mine\n[mcp_servers]\n"),
            Some("model = \"m\" # no final line break"),
            Some("[mcp_servers.db]\r\ncommand = \"db\"\r\n"),
        ] {
            let folder = scratch("grok-in-and-out");
            let (project, file) = (project(&folder), folder.join(PROJECT_FILE));
            if let Some(theirs) = theirs {
                write(file.clone(), theirs);
            }
            assert_eq!(start_project(grok, &project, false), Ok(Vec::new()));
            assert_eq!(fs::read_to_string(&file).ok().as_deref(), theirs);
            for _ in 0..2 {
                assert_eq!(start_project(grok, &project, true), Ok(Vec::new()));
            }
            let expected = theirs.map_or(table(), |theirs| format!("{theirs}\n{}", table()));
            assert_eq!(fs::read_to_string(&file).unwrap(), expected);
            let hooks: Value =
                serde_json::from_slice(&fs::read(folder.join(HOOK_FILE)).unwrap()).unwrap();
            assert_eq!(
                hooks["hooks"]["SessionStart"][0]["hooks"][0]["command"],
                reporting("grok", "session-start", &[])
            );
            // The daemon cleans up again at each start. By then the file is the person's alone.
            for _ in 0..2 {
                assert_eq!(clean_project(grok, &project), Ok(()));
                assert_eq!(fs::read_to_string(&file).ok().as_deref(), theirs);
                assert!(!folder.join(".grok/hooks").exists());
                assert_eq!(folder.join(".grok").exists(), theirs.is_some());
            }
        }
    }

    /// Grok Build passes the server only the environment variables listed in its table (START-67).
    #[test]
    fn the_table_names_the_home_and_passes_the_credential_on() {
        let table: toml::Table = table().parse().unwrap();
        let env = &shared_server(&table).unwrap()["env"];
        assert_eq!(env["FACADE_HOME"].as_str(), Some("/home/.facade"));
        assert_eq!(
            env["FACADE_RUN_TOKEN"].as_str(),
            Some("${FACADE_RUN_TOKEN}")
        );
        assert_eq!(env.as_table().unwrap().len(), 2);
    }

    /// SEC-42, START-69. When the project folder is the person's home folder, Grok Build reformats
    /// the project file as it saves its settings. The driver still recognizes the shared server
    /// table and removes only that table. The other settings stay as Grok Build saved them.
    #[test]
    fn the_table_that_grok_build_saved_in_its_own_layout_is_still_the_shared_one() {
        let saved = toml::to_string_pretty(&table().parse::<toml::Table>().unwrap()).unwrap();
        assert!(saved.contains("[mcp_servers.facade.env]"), "{saved}");
        let settings = "[cli]\nchannel = \"unified\"\n\n[[cli.sources]]\nurl = \"https://a\"\n\n\
            [[cli.sources]]\nurl = \"https://b\"\n\n[ui]\npermission_mode = \"ask\"\n";
        let db = "[mcp_servers.db]\ncommand = \"db\"\n";
        let grok = built_in("grok");
        for (text, left) in [
            (format!("{settings}\n{saved}"), Some(settings.to_owned())),
            (
                format!("{settings}\n{saved}\n{db}"),
                Some(format!("{settings}\n{db}")),
            ),
            (saved.clone(), None),
        ] {
            let folder = scratch("grok-saved");
            let (project, file) = (project(&folder), folder.join(PROJECT_FILE));
            write(file.clone(), &text);
            assert_eq!(start_project(grok, &project, true), Ok(Vec::new()));
            assert_eq!(fs::read_to_string(&file).unwrap(), text);
            assert_eq!(clean_project(grok, &project), Ok(()));
            assert_eq!(fs::read_to_string(&file).ok(), left);
        }
    }

    /// START-39. With either LF or CRLF line endings, cleanup removes the server table and leaves
    /// identical text inside a string untouched.
    #[test]
    fn the_table_goes_from_its_own_place_beside_a_string_that_repeats_it() {
        let mut lines: Vec<_> = table().lines().map(String::from).collect();
        lines[1..].reverse();
        let reversed = format!("{}\n", lines.join("\n"));
        let notes = format!("[notes]\nexample = '''\n{}'''\n", table());
        let folder = scratch("grok-repeated");
        for table in [table(), reversed] {
            for (text, rest) in [
                (format!("{table}\n{notes}"), format!("\n{notes}")),
                (format!("{notes}\n{table}"), notes.clone()),
                (
                    format!("{notes}\n{table}\n[after]\nx = 1\n"),
                    format!("{notes}\n[after]\nx = 1\n"),
                ),
            ] {
                for end in ["\n", "\r\n"] {
                    let [text, rest] = [&text, &rest].map(|text| text.replace('\n', end));
                    let left = without_server(text.as_bytes(), &project(&folder));
                    assert_eq!(left, Some(Rest::Text(rest)), "{text}");
                }
            }
        }
        // The person added text after the table. The last line before the table originally had no
        // newline.
        let text = format!("model = \"m\"\n{}[after]\nx = 1\n", table());
        let left = without_server(text.as_bytes(), &project(&folder));
        let rest = "model = \"m\"\n[after]\nx = 1\n".to_owned();
        assert_eq!(left, Some(Rest::Text(rest)));
    }

    /// SEC-42, START-67. A new run reuses the server table and session hook that 0.1.1 wrote. The
    /// table references `${FACADE_HOME}` and the hook omits the home path. The driver removes both
    /// entries after the last run ends.
    #[test]
    fn start_67_a_new_run_shares_what_0_1_1_wrote() {
        let server = by_system(
            r#"command = "/bin/sh"
args = ["-c", "token=$FACADE_RUN_TOKEN\nunset FACADE_RUN_TOKEN\ncase $token in *[!0-9a-f]*) exit 1;; ????????????????????????????????????????????????????????????????) ;; *) exit 1;; esac\nif [ -n \"$token\" ]; then exec \"$1\" --run-credential \"$token\"; fi\nexec \"$1\"", "facade-mcp", "/opt/facade-mcp"]"#,
            r#"command = "/opt/facade-mcp"
args = ["--run-credential-from-env"]"#,
        );
        let theirs = "model = \"m\"\n";
        let config = format!(
            "{theirs}\n[mcp_servers.facade]\n{server}\nenv = {{ FACADE_RUN_TOKEN = \
             \"${{FACADE_RUN_TOKEN}}\", FACADE_HOME = \"${{FACADE_HOME}}\" }}\n"
        );
        let command = by_system(
            "'/opt/facade' hook session-start --cli grok",
            &encoded_powershell(
                "& '/opt/facade' 'hook' 'session-start' '--cli' 'grok'; exit $LASTEXITCODE",
            ),
        );
        let hook = json!({ "hooks": { "SessionStart": [{ "hooks": [
            { "type": "command", "command": command },
        ] }] } });
        let grok = built_in("grok");
        let folder = scratch("grok-0-1-1");
        let project = project(&folder);
        let files = [PROJECT_FILE, HOOK_FILE].map(|file| folder.join(file));
        let before = [config, format!("{hook:#}\n")];
        for (file, text) in files.iter().zip(&before) {
            write(file.clone(), text);
        }
        assert_eq!(start_project(grok, &project, true), Ok(Vec::new()));
        assert_eq!(
            [0, 1].map(|at| fs::read_to_string(&files[at]).unwrap()),
            before
        );
        assert_eq!(clean_project(grok, &project), Ok(()));
        assert_eq!(fs::read_to_string(&files[0]).unwrap(), theirs);
        assert!(!folder.join(".grok/hooks").exists());
    }

    /// START-69, SEC-42. If the driver cannot add the server table, it leaves the file unchanged
    /// and returns the reason. This includes a file with an edited table. The driver still adds the
    /// session hook (LIFE-48).
    #[test]
    fn a_file_that_cannot_take_the_table_stays_as_it_is() {
        let grok = built_in("grok");
        let theirs =
            "defines a facade server that does not match this Facade Framework installation";
        let closed = "has an mcp_servers structure that Facade Framework cannot extend";
        let changed = table().replace("/home/.facade", "/home/another");
        for (text, why) in [
            (changed.as_bytes(), theirs),
            (b"[mcp_servers.facade]\ncommand = \"mine\"\n", theirs),
            (b"mcp_servers = {}\n", closed),
            (b"mcp_servers = 1\n", closed),
            (b"model = ", "is not valid TOML"),
            (b"model = \"\xff\"\n", "is not valid UTF-8 text for TOML"),
        ] {
            let folder = scratch("grok-refused");
            let (project, file) = (project(&folder), folder.join(PROJECT_FILE));
            fs::create_dir(folder.join(".grok")).unwrap();
            fs::write(&file, text).unwrap();
            let why = format!(
                "{} {why}. The configuration was left unchanged. Facade Framework tools are unavailable for this run",
                file.display()
            );
            assert_eq!(start_project(grok, &project, true), Err(why));
            assert_eq!(start_project(grok, &project, false), Ok(Vec::new()));
            assert!(folder.join(HOOK_FILE).is_file());
            assert_eq!(clean_project(grok, &project), Ok(()));
            assert!(!folder.join(HOOK_FILE).exists());
            assert_eq!(fs::read(&file).unwrap(), text);
        }
    }

    /// START-19, LIFE-48. If the driver cannot add the hook, the run keeps its tools. The launch
    /// notes explain why Facade Framework cannot track session changes for this run.
    #[test]
    fn a_hook_that_cannot_go_in_costs_only_the_session_tracking() {
        let grok = built_in("grok");
        for case in ["theirs", "a folder", "a link", "a link to its folder"] {
            let folder = scratch("grok-hook-refused");
            let (project, file) = (project(&folder), folder.join(HOOK_FILE));
            let hooks = file.parent().unwrap();
            fs::create_dir_all(hooks).unwrap();
            let why = match case {
                "theirs" => {
                    fs::write(&file, "{\"note\":\"mine\"}").unwrap();
                    format!(
                        "The existing file at {} does not match the required session hook configuration. The file was left unchanged.",
                        file.display()
                    )
                }
                "a folder" => {
                    fs::create_dir(&file).unwrap();
                    could_not_read(&file, &fs::read(&file).unwrap_err())
                }
                _ => {
                    let link = match case {
                        "a link" => &*file,
                        _ => hooks,
                    };
                    let theirs = folder.join("theirs");
                    fs::create_dir(&theirs).unwrap();
                    let _ = fs::remove_dir(link);
                    link_folder(&theirs, link);
                    // The driver must still recognize the link after its target folder is deleted.
                    fs::remove_dir(&theirs).unwrap();
                    format!(
                        "The path {} contains a symbolic link. The link was left unchanged.",
                        link.display()
                    )
                }
            };
            let noted =
                format!("Facade Framework will not track CLI session changes for this run: {why}");
            assert_eq!(
                start_project(grok, &project, true),
                Ok(vec![noted]),
                "{case}"
            );
            let config = folder.join(PROJECT_FILE);
            assert_eq!(fs::read_to_string(&config).unwrap(), table());
            let cleaned = match case {
                "a folder" => Err(format!(
                    "could not read {}: {}",
                    file.display(),
                    fs::read(&file).unwrap_err()
                )),
                _ => Ok(()),
            };
            assert_eq!(clean_project(grok, &project), cleaned, "{case}");
            assert!(!config.exists());
            match case {
                "theirs" => assert_eq!(fs::read(&file).unwrap(), b"{\"note\":\"mine\"}"),
                "a folder" => assert!(file.is_dir()),
                "a link" => assert!(file.is_symlink()),
                _ => assert!(hooks.is_symlink()),
            }
        }
    }

    /// START-69. Cleanup preserves the project folder even if it is named `.grok` and ends up
    /// empty. It also preserves a `.grok` symbolic link inside the project even if its target ends
    /// up empty.
    #[test]
    fn a_link_and_the_project_itself_stay() {
        let grok = built_in("grok");
        let outer = scratch("grok-linked-folder");
        let (folder, theirs) = (outer.join(".grok"), outer.join("theirs"));
        for made in [&folder, &theirs] {
            fs::create_dir(made).unwrap();
        }
        let project = project(&folder);
        start_project(grok, &project, true).unwrap();
        assert_eq!(clean_project(grok, &project), Ok(()));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);

        let link = folder.join(".grok");
        link_folder(&theirs, &link);
        start_project(grok, &project, true).unwrap();
        assert_eq!(fs::read_dir(&theirs).unwrap().count(), 1);
        assert_eq!(clean_project(grok, &project), Ok(()));
        assert!(link.is_symlink());
        assert_eq!(fs::read_dir(&theirs).unwrap().count(), 0);
    }

    /// START-69. If the project file is a symbolic link, the driver leaves the link and its target
    /// intact, even if the target already contains the shared server table.
    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_the_file_stays() {
        let grok = built_in("grok");
        for theirs in ["model = \"mine\"\n", &table()] {
            let folder = scratch("grok-link");
            let (project, file) = (project(&folder), folder.join(PROJECT_FILE));
            let target = folder.join("theirs.toml");
            write(target.clone(), theirs);
            fs::create_dir(folder.join(".grok")).unwrap();
            std::os::unix::fs::symlink(&target, &file).unwrap();
            let why = format!(
                "{} is a symbolic link. The link was left unchanged. Facade Framework tools are unavailable for this run",
                file.display()
            );
            let (started, ended) = (
                start_project(grok, &project, true),
                clean_project(grok, &project),
            );
            assert!(file.is_symlink(), "the link to {theirs:?} is gone");
            assert_eq!(fs::read_to_string(target).unwrap(), theirs);
            assert_eq!((started, ended), (Err(why), Ok(())));
        }
    }

    /// START-69. If a linked folder points into another project, cleanup leaves that project's
    /// shared hook file intact.
    #[test]
    fn a_hook_behind_a_link_stays() {
        let grok = built_in("grok");
        for linked in [".grok", ".grok/hooks"] {
            let (ours, theirs) = (scratch("grok-ours"), scratch("grok-theirs"));
            assert_eq!(
                start_project(grok, &project(&theirs), false),
                Ok(Vec::new())
            );
            let link = ours.join(linked);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            link_folder(&theirs.join(linked), &link);
            let ended = clean_project(grok, &project(&ours));
            assert!(
                theirs.join(HOOK_FILE).is_file(),
                "cleanup deleted the file reached through {linked}"
            );
            assert!(link.is_symlink(), "cleanup deleted the link {linked}");
            assert_eq!(ended, Ok(()));
        }
    }

    #[cfg(unix)]
    #[test]
    fn sec_43_the_server_starts_only_with_a_run_s_credential() {
        crate::test_support::starts_only_a_run_s_relay("grok", PROJECT_FILE, "/mcp_servers/facade");
    }

    /// START-17, LIFE-48. The nearest CLI must be the keeper's child for the selected agent.
    #[test]
    fn a_shared_session_hook_counts_only_right_below_the_run_s_cli() {
        let process = |pid, birth: &str| ProcessIdentity {
            pid,
            birth: birth.into(),
        };
        let keeper = process(10, "keeper");
        let cli = process(20, "run");
        let shell = process(30, "shell");
        let nested = process(40, "nested");
        let wrapper = process(50, "wrapper");
        let reused_keeper = process(10, "later");
        let reused_cli = process(20, "later");
        // Grok Build's installer names the program after its version.
        let installed = "/home/.grok/downloads/agent-host-2.0.25-macos-aarch64";
        for own in [installed, "/tools/grok", "/tools/facade-fakecli"] {
            let reports = |agent: &str, parents: &[&ProcessIdentity]| {
                nearest_is_the_run_s(
                    agent,
                    &keeper,
                    parents.iter().copied().cloned(),
                    |parent| {
                        Some(PathBuf::from(match parent.pid {
                            // An upgrade can replace the live keeper's executable on Linux.
                            10 => "/home/.facade/framework/bin/.keeper/facade (deleted)",
                            20 | 70 => own,
                            30 => "/bin/sh",
                            40 => "/other/grok",
                            50 => "/home/.facade/framework/bin/facade",
                            60 => "/sbin/launchd",
                            _ => return None,
                        }))
                    },
                    |child| (*child == cli).then(|| "a1".to_owned()),
                )
            };
            assert!(reports("a1", &[&cli, &keeper]), "{own}");
            assert!(reports("a1", &[&shell, &cli, &keeper]), "{own}");
            // The hook's own facade can have a parent of the same name.
            assert!(reports("a1", &[&wrapper, &cli, &keeper]));
            assert!(!reports("a1", &[&cli, &wrapper]));
            assert!(!reports("a2", &[&shell, &cli, &keeper]));
            assert!(!reports("a1", &[&shell, &cli, &reused_keeper]));
            assert!(!reports("a1", &[&shell, &reused_cli, &keeper]));
            // A Grok Build started from the same installation or another.
            let copy = process(70, "copy");
            assert!(!reports("a1", &[&copy, &shell, &cli, &keeper]));
            assert!(!reports("a1", &[&nested, &shell, &cli, &keeper]));
            assert!(!reports("a1", &[&shell, &cli, &process(60, "init")]));
            assert!(!reports("a1", &[&process(80, "unreadable"), &cli, &keeper]));
            assert!(!reports("a1", &[&keeper]));
            assert!(!reports("a1", &[]));
        }
    }
}
