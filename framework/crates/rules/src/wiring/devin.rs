//! Devin reads MCP servers only from its own user file and the project's files: its --config
//! carries none, and on Windows no variable selects its configuration folder. The run's server is
//! an entry the runs in a folder share in the project's personal MCP file
//! ([`super::project_entry`]), and the run's settings, with its session hook and tool approval,
//! go in a file of the run's that --config names.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use facade_base::programs::{on_path, program_of};
use facade_base::system::{SYSTEM, System, env_var};
use serde_json::{Map, Value, json};

use super::config_files::{project_folders, read_config};
use super::project_entry::ProjectEntry;
use super::servers::{Entry, RUN_TOKEN, SERVER, is_server_program, launcher, runs_facade_mcp};
use super::{MergedSettings, Server, Wiring};
use crate::config_dirs::devin_config_dir;
use crate::formats::parse_jsonc;

const CONFIG_HOME: &str = match SYSTEM {
    System::Unix => "XDG_CONFIG_HOME",
    System::Windows => "APPDATA",
};
/// Where a run started by an earlier build kept the configuration folder it replaced.
const ORIGINAL_HOME: &str = "FACADE_DEVIN_ORIGINAL_CONFIG_HOME";
/// The run's settings file, which --config names.
const RUN_SETTINGS: &str = "devin-settings.json";
const LOCAL_SETTINGS: &str = ".devin/config.local.json";
const SHARED_SETTINGS: &str = ".devin/config.json";
const PROJECT_SETTINGS: [&str; 2] = [LOCAL_SETTINGS, SHARED_SETTINGS];
/// The project's personal MCP file, which holds the server a folder's runs share.
pub(super) const PROJECT_ENTRY_FILE: &str = ".devin/mcp_config.local.json";

#[derive(Clone, Copy)]
struct Import {
    key: &'static str,
    label: &'static str,
    servers: &'static str,
}

const CLAUDE: Import = Import {
    key: "claude",
    label: "Claude",
    servers: "mcpServers",
};
const CURSOR: Import = Import {
    key: "cursor",
    label: "Cursor",
    servers: "mcpServers",
};
const OPENCODE: Import = Import {
    key: "opencode",
    label: "OpenCode",
    servers: "mcp",
};
const ZED: Import = Import {
    key: "zed",
    label: "Zed",
    servers: "context_servers",
};

// Devin 3000.15.14 takes the nearest project folder first. Within one folder, it
// prefers native settings, then Claude, Cursor, OpenCode and Zed in this order.
// Devin migrates legacy project MCP entries at the repository root before reading
// the dedicated file for that scope.
const PROJECT_MCP: &[(&str, Option<Import>)] = &[
    (LOCAL_SETTINGS, None),
    (PROJECT_ENTRY_FILE, None),
    (SHARED_SETTINGS, None),
    (".devin/mcp_config.json", None),
    (".claude/settings.local.json", Some(CLAUDE)),
    (".claude/settings.json", Some(CLAUDE)),
    (".mcp.json", Some(CLAUDE)),
    (".cursor/mcp.json", Some(CURSOR)),
    ("opencode.json", Some(OPENCODE)),
    (".zed/settings.json", Some(ZED)),
];

fn read_object(file: &Path) -> Result<Value, String> {
    let invalid = || format!("{} is not a JSON object Facade can read", file.display());
    match std::fs::read_to_string(file) {
        Ok(text) => parse_jsonc(&text)
            .ok()
            .filter(Value::is_object)
            .ok_or_else(invalid),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(json!({})),
        Err(error) => Err(format!("could not read {} ({error})", file.display())),
    }
}

fn object_at<'a>(
    value: &'a mut Value,
    key: &str,
    place: &str,
) -> Result<&'a mut Map<String, Value>, String> {
    value
        .as_object_mut()
        .ok_or_else(|| format!("{place} is not an object"))?
        .entry(key)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| format!("{place} has a {key} that is not an object"))
}

/// The `facade` server the runs in a folder share in [`PROJECT_ENTRY_FILE`]: a launcher of
/// `program` that takes the run's credential from Devin's environment, which Devin passes to the
/// servers it starts in-process, and starts no relay without it.
pub(super) fn shared_entry(program: &str) -> Value {
    let (command, args) = launcher(program, true);
    json!({ "command": command, "args": args })
}

/// The entry the Devin runs of `program` in a folder share.
pub(super) fn project_entry(program: &str) -> ProjectEntry {
    ProjectEntry::json(PROJECT_ENTRY_FILE, shared_entry(program))
}

/// `credential` is the run's, which the entry the runs in a folder share takes from Devin's
/// environment.
pub(super) fn tools(
    server: &Server<'_>,
    entry: &Entry<'_>,
    credential: Option<&str>,
    environment: &BTreeMap<String, String>,
) -> Result<Wiring, String> {
    let (mut settings, mcp) = user_settings(server.cwd, environment)?;
    let (tools_config, launch_notes) = effective_relay(
        server.cwd,
        entry,
        environment,
        mcp["mcpServers"].get(SERVER),
        &mut settings,
    )?;
    session_start(&mut settings)?;
    let permissions = object_at(&mut settings, "permissions", "the user configuration")?;
    let allow = permissions.entry("allow").or_insert_with(|| json!([]));
    let allow = allow
        .as_array_mut()
        .ok_or("the user configuration's permissions.allow is not a list")?;
    let grant = json!("mcp__facade__*");
    if !allow.contains(&grant) {
        allow.push(grant);
    }
    // A Facade server the project already gives the run serves it through Devin's child MCP host;
    // otherwise the runs here share the project entry, which has to fit in its file.
    let project_entry = match tools_config {
        Some(_) => None,
        None => {
            let shared = project_entry(entry.program);
            let file = server.cwd.join(&shared.file);
            let bytes = match std::fs::read(&file) {
                Ok(bytes) => Some(bytes),
                Err(error) if error.kind() == ErrorKind::NotFound => None,
                Err(error) => {
                    return Err(format!("{} could not be read: {error}", file.display()));
                }
            };
            shared.add(&file, bytes.as_deref())?;
            Some(shared)
        }
    };
    Ok(Wiring {
        settings: Some(settings),
        env: credential
            .map(|value| vec![(RUN_TOKEN.into(), value.into())])
            .unwrap_or_default(),
        project_entry,
        tools_config,
        launch_notes,
        ..Wiring::default()
    })
}

fn effective_relay(
    cwd: &Path,
    entry: &Entry<'_>,
    environment: &BTreeMap<String, String>,
    user_server: Option<&Value>,
    settings: &mut Value,
) -> Result<(Option<PathBuf>, Vec<String>), String> {
    let mut notes = Vec::new();
    let mut active_import = None;
    let projects: Vec<_> = project_folders(cwd, &[".git", ".jj"])
        .map(|folder| {
            let settings = PROJECT_SETTINGS.map(|name| read_config(&folder.join(name)));
            (folder, settings)
        })
        .collect();
    let root = projects.last().map(|(folder, _)| *folder);
    let project_import_disabled = |key: &str| {
        // Separate shared and personal settings in one folder can each turn off
        // an import. A nearer explicit preference replaces the ancestor's.
        projects.iter().find_map(|(_, settings)| {
            settings
                .iter()
                .flatten()
                .filter_map(|config| config["read_config_from"][key].as_bool())
                .reduce(|a, b| a && b)
        }) == Some(false)
    };
    for (folder, _) in &projects {
        for &(name, import) in PROJECT_MCP {
            if import.is_some_and(|source| {
                settings["read_config_from"][source.key].as_bool() == Some(false)
                    || project_import_disabled(source.key)
            }) || (Some(*folder) != root && PROJECT_SETTINGS.contains(&name))
            {
                continue;
            }
            let file = folder.join(name);
            let Some(config) = read_config(&file) else {
                continue;
            };
            if name == PROJECT_ENTRY_FILE
                && config["mcpServers"][SERVER] == shared_entry(entry.program)
            {
                // The entry this installation's runs in the folder share.
                return Ok((None, notes));
            }
            let Some(configured) = ProjectServer::read(&config, import) else {
                continue;
            };
            if configured.disabled {
                return Err(relay_conflict(
                    active_import.as_deref(),
                    format!(
                        "{} disables the facade MCP server for this project",
                        file.display()
                    ),
                ));
            }
            let Some(command) = configured
                .command
                .filter(|cmd| is_server_program(Some(cmd)))
            else {
                return Err(relay_conflict(
                    active_import.as_deref(),
                    format!(
                        "{} names a {SERVER} server that is not Facade's and has project precedence",
                        file.display()
                    ),
                ));
            };
            let Some(Import { key, label, .. }) = import else {
                return Ok((Some(file), notes));
            };
            let Some(target) = foreign_relay(command, configured.env, entry, environment, cwd)
            else {
                return Ok((Some(file), notes));
            };
            // A refused launch keeps the original configuration and this first import.
            active_import.get_or_insert_with(|| {
                format!(
                    "Devin still uses the {label} import in {file:?}, where the facade entry points to another Facade relay or home ({target:?})"
                )
            });
            if settings["read_config_from"].is_null() {
                settings["read_config_from"] = json!({});
            }
            object_at(settings, "read_config_from", "the user configuration")?
                .insert(key.into(), json!(false));
            notes.push(format!(
                "Devin skipped {label} imports for this run because the facade entry in {file:?} points to another Facade relay or home ({target:?}). Other {label} MCP servers and rules are unavailable for this run. Update or remove that facade entry to restore the import."
            ));
        }
    }
    if user_server.is_some_and(|entry| !runs_facade_mcp(entry)) {
        return Err(relay_conflict(
            active_import.as_deref(),
            format!("Devin's user MCP configuration names a {SERVER} server that is not Facade's"),
        ));
    }
    Ok((None, notes))
}

fn relay_conflict(active_import: Option<&str>, blocker: String) -> String {
    match active_import {
        Some(active) => format!(
            "{active}. Skipping this import would expose another conflict. {blocker}. Point the active facade entry at this installation, or fix the next conflict and then remove the active entry."
        ),
        None => blocker,
    }
}

struct ProjectServer<'a> {
    command: Option<&'a str>,
    env: &'a Value,
    disabled: bool,
}

impl<'a> ProjectServer<'a> {
    fn read(config: &'a Value, import: Option<Import>) -> Option<Self> {
        let server =
            config[import.map_or("mcpServers", |source| source.servers)][SERVER].as_object()?;
        let opencode = import.is_some_and(|source| source.key == OPENCODE.key);
        let command = match server.get("command") {
            Some(Value::String(program)) => Some(program.as_str()),
            Some(Value::Array(words)) if opencode && words.iter().all(Value::is_string) => {
                words.first().and_then(Value::as_str)
            }
            None | Some(Value::Null) => None,
            _ => return None,
        };
        let remote = server.get("url").is_some_and(Value::is_string);
        let (env, disabled) = if opencode {
            (
                "environment",
                server.get("enabled") == Some(&Value::Bool(false)),
            )
        } else {
            ("env", server.get("disabled") == Some(&Value::Bool(true)))
        };
        Some(Self {
            command: if remote { None } else { command },
            env: server.get(env).unwrap_or(&Value::Null),
            disabled,
        })
    }
}

fn foreign_relay<'a>(
    command: &'a str,
    relay_env: &'a Value,
    entry: &Entry<'_>,
    environment: &BTreeMap<String, String>,
    cwd: &Path,
) -> Option<&'a str> {
    let run_home = entry
        .env
        .iter()
        .find_map(|(name, value)| (name == "FACADE_HOME").then(|| Path::new(value)));
    if let Some(home) = relay_env["FACADE_HOME"]
        .as_str()
        .filter(|home| !home.is_empty())
        && !run_home.is_some_and(|ours| same_path(ours, Path::new(home)))
    {
        return Some(home);
    }
    let resolved = program_of(command, environment, &cwd.to_string_lossy());
    let resolved = if resolved == command
        && Path::new(command)
            .file_name()
            .is_some_and(|name| name == command)
    {
        let path = relay_env["PATH"]
            .as_str()
            .or_else(|| env_var(environment, "PATH"));
        on_path(command, path, cwd).unwrap_or_else(|| PathBuf::from(command))
    } else {
        PathBuf::from(resolved)
    };
    if same_path(&resolved, Path::new(entry.program)) {
        return None;
    }
    // The stable Core compatibility launcher is a separate copy on Windows.
    #[cfg(windows)]
    if run_home.is_some_and(|home| same_path(&resolved, &home.join("core/bin/facade-mcp.exe"))) {
        return None;
    }
    Some(command)
}

fn same_path(first: &Path, second: &Path) -> bool {
    first == second
        || first
            .canonicalize()
            .is_ok_and(|first| second.canonicalize().is_ok_and(|second| first == second))
}

/// A child launch from a run an earlier build started gets back the configuration folder that run
/// replaced, even if it was unset. Runs now leave it as it is.
pub(super) fn restore_config_home(environment: &mut BTreeMap<String, String>) {
    let Some(original) = environment.remove(ORIGINAL_HOME) else {
        return;
    };
    let Ok((overlay, original)) = serde_json::from_str::<(String, Option<String>)>(&original)
    else {
        return;
    };
    if env_var(environment, CONFIG_HOME) != Some(&overlay) {
        return;
    }
    environment.retain(|key, _| !config_key(key));
    if let Some(original) = original {
        environment.insert(CONFIG_HOME.into(), original);
    }
}

fn config_key(key: &str) -> bool {
    match SYSTEM {
        System::Unix => key == CONFIG_HOME,
        System::Windows => key.eq_ignore_ascii_case(CONFIG_HOME),
    }
}

fn user_settings(
    cwd: &Path,
    environment: &BTreeMap<String, String>,
) -> Result<(Value, Value), String> {
    let user = devin_config_dir(environment).map(|path| cwd.join(path));
    let settings = user
        .as_ref()
        .map(|dir| read_object(&dir.join("config.json")))
        .transpose()?
        .unwrap_or_else(|| json!({}));
    let mut mcp = user
        .as_ref()
        .map(|dir| read_object(&dir.join("mcp_config.json")))
        .transpose()?
        .unwrap_or_else(|| json!({}));
    // Old-style user entries in the settings stay there, for Devin to read as it does; the dedicated
    // MCP settings take precedence over them where both name a server.
    if let Some(legacy) = settings.get("mcpServers").cloned() {
        let legacy = legacy
            .as_object()
            .ok_or("the user configuration's mcpServers is not an object")?;
        let servers = object_at(&mut mcp, "mcpServers", "the user MCP configuration")?;
        for (name, entry) in legacy {
            servers.entry(name).or_insert_with(|| entry.clone());
        }
    }
    Ok((settings, mcp))
}

pub(super) fn settings(
    wiring: &Wiring,
    words: &[String],
    cwd: &Path,
    folder: &Path,
    environment: &BTreeMap<String, String>,
) -> Option<MergedSettings> {
    let (mut settings, name) = match &wiring.settings {
        Some(settings) => (settings.clone(), RUN_SETTINGS),
        None => (
            devin_config_dir(environment)
                .map(|path| read_object(&cwd.join(path).join("config.json")))
                .transpose()
                .ok()?
                .unwrap_or_else(|| json!({})),
            "config.json",
        ),
    };
    if wiring.unattended {
        settings["auto_update"] = json!(false);
    }
    if !wiring.hooks.is_empty() {
        let starts = session_start(&mut settings).ok()?;
        for (_, command) in &wiring.hooks {
            starts.push(json!({
                "hooks": [{ "type": "command", "command": command, "timeout": 10 }]
            }));
        }
    }
    let file = folder.join(name);
    Some(MergedSettings {
        args: vec!["--config".into(), file.to_string_lossy().into_owned()],
        files: vec![(name.into(), format!("{settings:#}\n"))],
        rest: words.to_vec(),
        ..MergedSettings::default()
    })
}

fn session_start(settings: &mut Value) -> Result<&mut Vec<Value>, String> {
    let hooks = object_at(settings, "hooks", "the user configuration")?;
    hooks
        .entry("SessionStart")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| "the user configuration's SessionStart hooks are not a list".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RUN_CREDENTIAL_ARG;
    use crate::test_folder::TestFolder;

    /// On every system the Devin runs in a folder share one project entry, which holds no run's
    /// identity: the run's credential reaches the launcher through Devin's environment. The run
    /// keeps no configuration folder of its own, and its settings go in a file --config names.
    #[test]
    fn devin_runs_share_a_project_entry_without_the_run_s_identity() {
        let home = TestFolder::new("rules-devin-entry");
        let cwd = home.join("project");
        std::fs::create_dir_all(&cwd).unwrap();
        let environment = BTreeMap::from([(
            "HOME".to_string(),
            home.join("home").to_string_lossy().into_owned(),
        )]);
        let folder = home.join("run");
        let run_env = [("FACADE_HOME".to_string(), "/home/.facade".to_string())];
        let server = Server {
            program: "/opt/facade/bin/facade-mcp",
            env: &run_env,
            folder: &folder,
            instructions: "Instructions",
            cwd: &cwd,
            facade: "/opt/facade/bin/facade",
        };
        let token = "0123456789abcdef".repeat(4);
        let entry = Entry {
            program: server.program,
            args: vec![RUN_CREDENTIAL_ARG.into(), token.clone()],
            env: &run_env,
        };
        let wire = || tools(&server, &entry, Some(&token), &environment);
        let wiring = wire().unwrap();
        let shared = project_entry(server.program);
        assert_eq!(wiring.project_entry, Some(shared.clone()));
        assert_eq!(shared.file, Path::new(PROJECT_ENTRY_FILE));
        let added = shared.add(Path::new("f"), None).unwrap().unwrap();
        let server_entry: Value = serde_json::from_str(&added).unwrap();
        let server_entry = &server_entry["mcpServers"][SERVER];
        assert!(server_entry.get("env").is_none(), "{server_entry}");
        assert!(!added.contains(&token));
        assert!(added.contains("facade-mcp"));
        assert_eq!(wiring.env, [(RUN_TOKEN.to_string(), token.clone())]);
        assert!(wiring.files.is_empty() && wiring.config_links.is_empty());
        assert_eq!(
            wiring.settings.unwrap()["permissions"]["allow"],
            json!(["mcp__facade__*"])
        );

        // A later run in the folder shares the entry an earlier one added, beside the person's.
        let file = cwd.join(PROJECT_ENTRY_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut config: Value = serde_json::from_str(&added).unwrap();
        config["mcpServers"]["db"] = json!({ "command": "db-mcp" });
        std::fs::write(&file, config.to_string()).unwrap();
        assert_eq!(wire().unwrap().project_entry, Some(shared));

        // A facade server of the person's own there takes precedence: the run has no tools.
        config["mcpServers"]["facade"] = json!({ "command": "their-server" });
        std::fs::write(&file, config.to_string()).unwrap();
        let why = wire().map(|_| ()).unwrap_err();
        assert!(why.contains("not Facade's"), "{why}");

        // A file Devin reads but Facade could not write back whole, as it has a comment, is left
        // as it is, and the run has no tools; Facade does not find out only as it writes.
        let commented = "{\n  // the person's note\n  \"mcpServers\": {}\n}";
        std::fs::write(&file, commented).unwrap();
        let why = wire().map(|_| ()).unwrap_err();
        assert!(why.contains("not a plain JSON object"), "{why}");
        assert!(why.contains("the run has no Facade tools"), "{why}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), commented);
    }
}
