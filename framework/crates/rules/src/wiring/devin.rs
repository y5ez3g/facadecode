//! Devin reads its user MCP file from the platform configuration directory, including when
//! the main configuration was selected by --config. On Windows it takes that directory from no
//! variable, and --config carries no MCP servers, so there the run's server is an entry the runs
//! in a folder share in the project's personal MCP file.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use facade_base::programs::{on_path, program_of};
use facade_base::system::{SYSTEM, System, env_var};
use serde_json::{Map, Value, json};

use super::config_files::{project_folders, read_config};
use super::servers::{
    Entry, RUN_TOKEN, SERVER, agy_entry, is_server_program, runs_facade_mcp, windows_launcher,
};
use super::{MergedSettings, Server, Wiring};
use crate::config_dirs::devin_config_dir;
use crate::formats::parse_jsonc;

const CONFIG_HOME: &str = match SYSTEM {
    System::Unix => "XDG_CONFIG_HOME",
    System::Windows => "APPDATA",
};
const ORIGINAL_HOME: &str = "FACADE_DEVIN_ORIGINAL_CONFIG_HOME";
const RUN_CONFIG: &str = "devin-config";
const USER_SETTINGS: &str = "devin-config/devin/config.json";
const USER_MCP: &str = "devin-config/devin/mcp_config.json";
const LOCAL_SETTINGS: &str = ".devin/config.local.json";
const SHARED_SETTINGS: &str = ".devin/config.json";
const PROJECT_SETTINGS: [&str; 2] = [LOCAL_SETTINGS, SHARED_SETTINGS];
/// The project's personal MCP file, which holds the server a folder's runs share on Windows.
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

/// The `facade` server the runs in a folder share in [`PROJECT_ENTRY_FILE`] on Windows: a launcher
/// of `program` that takes the run's credential from Devin's environment, which Devin passes to
/// the servers it starts in-process, and starts no relay without it.
pub(super) fn shared_entry(program: &str) -> Value {
    let (command, args) = windows_launcher(program, true);
    json!({ "command": command, "args": args })
}

/// The entry the runs of `program` in a folder share on `system`: on Windows, where Devin takes its
/// configuration folder from no variable and its `--config` carries no MCP servers. None elsewhere,
/// where each run has its own configuration folder.
pub(super) fn project_entry(system: System, program: &str) -> Option<ProjectEntry> {
    (system == System::Windows)
        .then(|| ProjectEntry::new(PROJECT_ENTRY_FILE, shared_entry(program)))
}

/// A `facade` server the runs in a folder share in a project MCP file of plain JSON, under
/// `mcpServers`: Devin's [`PROJECT_ENTRY_FILE`] on Windows. It holds no run's identity. The daemon
/// keeps the file; this says what the entry looks like in its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectEntry {
    /// The file, relative to the folder the runs start in.
    pub file: PathBuf,
    server: Value,
}

impl ProjectEntry {
    pub fn new(file: impl Into<PathBuf>, server: Value) -> ProjectEntry {
        ProjectEntry {
            file: file.into(),
            server,
        }
    }

    /// The `bytes` of `file` with the entry added, None where they hold the entry already, or why
    /// the run cannot have it: a `facade` server of the person's own, or a file that is not a plain
    /// JSON object, which Facade cannot change without losing what the person wrote in it. No
    /// bytes are a file that does not exist.
    pub fn add(&self, file: &Path, bytes: Option<&[u8]>) -> Result<Option<String>, String> {
        let refused = |why: &str| {
            format!(
                "{} {why}; Facade leaves it as it is, and the run has no Facade tools",
                file.display()
            )
        };
        let mut config = match bytes {
            None => Map::new(),
            Some(bytes) => plain_object(bytes).map_err(|why| refused(&why))?,
        };
        let servers = config
            .entry("mcpServers")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| refused("has an mcpServers that is not an object"))?;
        match servers.get(SERVER) {
            // An identical entry is one this Facade home wrote for an earlier run here: its
            // launcher names this home's facade-mcp and starts no relay without a run's token,
            // so no entry of the person's own is ever the same.
            Some(theirs) if *theirs == self.server => Ok(None),
            Some(_) => Err(refused(&format!(
                "names a {SERVER} server that is not Facade's"
            ))),
            None => {
                servers.insert(SERVER.into(), self.server.clone());
                Ok(Some(format!("{:#}\n", Value::Object(config))))
            }
        }
    }

    /// Whether `bytes` hold the entry, which then this Facade home wrote: its launcher names this
    /// home's facade-mcp and starts no relay without a run's token, so no entry of the person's own
    /// is ever the same.
    pub fn is_in(&self, bytes: &[u8]) -> bool {
        plain_object(bytes).is_ok_and(|config| config["mcpServers"][SERVER] == self.server)
    }

    /// `bytes` without the entry, and whether nothing else is left in them but an empty
    /// `mcpServers`. None where they do not hold the entry, as someone changed it.
    pub fn take_out(&self, bytes: &[u8]) -> Option<(String, bool)> {
        let mut config = plain_object(bytes).ok()?;
        let servers = config.get_mut("mcpServers")?.as_object_mut()?;
        if servers.get(SERVER) != Some(&self.server) {
            return None;
        }
        servers.shift_remove(SERVER);
        let empty = servers.is_empty() && config.len() == 1;
        Some((format!("{:#}\n", Value::Object(config)), empty))
    }
}

/// `bytes` as a JSON object without comments or trailing commas, the one form Facade can write
/// back keeping all of the person's content.
fn plain_object(bytes: &[u8]) -> Result<Map<String, Value>, String> {
    match serde_json::from_slice(bytes) {
        Ok(Value::Object(config)) => Ok(config),
        _ => Err("is not a plain JSON object, which Facade could change without losing what is written in it".into()),
    }
}

/// `credential` is the run's, which a server entry the runs in a folder share takes from Devin's
/// environment.
pub(super) fn tools(
    server: &Server<'_>,
    entry: &Entry<'_>,
    credential: Option<&str>,
    environment: &BTreeMap<String, String>,
) -> Result<Wiring, String> {
    tools_on(SYSTEM, server, entry, credential, environment)
}

fn tools_on(
    system: System,
    server: &Server<'_>,
    entry: &Entry<'_>,
    credential: Option<&str>,
    environment: &BTreeMap<String, String>,
) -> Result<Wiring, String> {
    let (mut settings, mut mcp) = user_settings(server.cwd, environment)?;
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
    if let Some(shared) = project_entry(system, entry.program) {
        // A Facade server the project already gives the run serves it through Devin's child MCP
        // host; otherwise the runs here share the project entry, which has to fit in its file.
        let project_entry = match tools_config {
            Some(_) => None,
            None => {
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
        return Ok(Wiring {
            settings: Some(settings),
            env: credential
                .map(|value| vec![(RUN_TOKEN.into(), value.into())])
                .unwrap_or_default(),
            project_entry,
            tools_config,
            launch_notes,
            ..Wiring::default()
        });
    }
    let servers = object_at(&mut mcp, "mcpServers", "the user MCP configuration")?;
    servers.insert(SERVER.into(), agy_entry(entry));

    let mut config_links = Vec::new();
    if let Some(user) = devin_config_dir(environment).map(|path| server.cwd.join(path)) {
        let root = user
            .parent()
            .expect("Devin's folder has a configuration root");
        config_links.extend(config_aliases(root, Path::new(RUN_CONFIG), &["devin"])?);
        config_links.extend(config_aliases(
            &user,
            Path::new(RUN_CONFIG).join("devin").as_path(),
            &["config.json", "mcp_config.json"],
        )?);
    }
    let overlay = server
        .folder
        .join(RUN_CONFIG)
        .to_string_lossy()
        .into_owned();
    let original = serde_json::to_string(&(&overlay, env_var(environment, CONFIG_HOME)))
        .expect("a configuration directory variable is JSON");
    let config_key = environment
        .keys()
        .find(|key| config_key(key))
        .map_or(CONFIG_HOME, String::as_str);
    Ok(Wiring {
        settings: Some(settings),
        env: vec![
            (config_key.into(), overlay),
            (ORIGINAL_HOME.into(), original),
        ],
        files: vec![(USER_MCP.into(), format!("{mcp:#}\n"))],
        config_links,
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

fn config_aliases(
    source: &Path,
    destination: &Path,
    replaced: &[&str],
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let error = |error| {
        format!(
            "could not read Devin's configuration directory {} ({error})",
            source.display()
        )
    };
    let entries = match std::fs::read_dir(source) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(why) => return Err(error(why)),
    };
    let mut aliases = Vec::new();
    for entry in entries {
        let entry = entry.map_err(error)?;
        let name = entry.file_name();
        if !replaced.iter().any(|item| {
            if SYSTEM == System::Windows {
                name.to_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case(item))
            } else {
                name == *item
            }
        }) {
            aliases.push((destination.join(name), entry.path()));
        }
    }
    Ok(aliases)
}

/// Another Facade Framework run gets the original user config root, even if it was unset.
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
    let mut settings = user
        .as_ref()
        .map(|dir| read_object(&dir.join("config.json")))
        .transpose()?
        .unwrap_or_else(|| json!({}));
    let mut mcp = user
        .as_ref()
        .map(|dir| read_object(&dir.join("mcp_config.json")))
        .transpose()?
        .unwrap_or_else(|| json!({}));
    // Move old-style user entries into the run's sibling file. No migration has to write to the
    // user's config, and the current dedicated MCP settings take precedence over legacy entries.
    if let Some(legacy) = settings
        .as_object_mut()
        .expect("read_object checked")
        .remove("mcpServers")
    {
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
        Some(settings) => (settings.clone(), USER_SETTINGS),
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

    /// The script of an encoded PowerShell launcher.
    fn script(entry: &Value) -> String {
        let bytes = facade_base::base64::decode(entry["args"][3].as_str().unwrap()).unwrap();
        let (pairs, _) = bytes.as_chunks::<2>();
        String::from_utf16(
            &pairs
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap()
    }

    /// On Windows the runs in a folder share one project entry, which holds no run's identity:
    /// the run's credential reaches the relay through Devin's environment, and the launcher starts
    /// no relay without it.
    #[test]
    fn devin_on_windows_shares_a_project_entry_without_the_run_s_identity() {
        let home = TestFolder::new("rules-devin-windows-entry");
        let cwd = home.join("project");
        std::fs::create_dir_all(&cwd).unwrap();
        let environment = BTreeMap::from([(
            "HOME".to_string(),
            home.join("home").to_string_lossy().into_owned(),
        )]);
        let folder = home.join("run");
        let run_env = [("FACADE_HOME".to_string(), "/home/.facade".to_string())];
        let server = Server {
            program: "C:/facade/bin/facade-mcp.exe",
            env: &run_env,
            folder: &folder,
            instructions: "Instructions",
            cwd: &cwd,
            facade: "C:/facade/bin/facade.exe",
        };
        let entry = Entry {
            program: server.program,
            args: vec![RUN_CREDENTIAL_ARG.into(), "run-token-1".into()],
            env: &run_env,
        };
        let windows = || {
            tools_on(
                System::Windows,
                &server,
                &entry,
                Some("run-token-1"),
                &environment,
            )
        };
        let wiring = windows().unwrap();
        let shared = shared_entry(server.program);
        assert_eq!(
            wiring.project_entry,
            Some(ProjectEntry::new(PROJECT_ENTRY_FILE, shared.clone()))
        );
        assert_eq!(shared["command"], "powershell.exe");
        assert!(shared.get("env").is_none(), "{shared}");
        let launcher = script(&shared);
        assert!(
            launcher.contains("C:/facade/bin/facade-mcp.exe"),
            "{launcher}"
        );
        assert!(
            launcher.contains("if (-not $token) { exit 1 }"),
            "{launcher}"
        );
        assert!(!shared.to_string().contains("run-token-1"));
        assert_eq!(
            wiring.env,
            [(RUN_TOKEN.to_string(), "run-token-1".to_string())]
        );
        assert!(wiring.files.is_empty() && wiring.config_links.is_empty());
        assert_eq!(
            wiring.settings.unwrap()["permissions"]["allow"],
            json!(["mcp__facade__*"])
        );
        // macOS and Linux keep the private configuration root.
        let unix = tools_on(
            System::Unix,
            &server,
            &entry,
            Some("run-token-1"),
            &environment,
        )
        .unwrap();
        assert!(unix.project_entry.is_none());
        assert!(unix.files.iter().any(|(name, _)| name == USER_MCP));

        // A later run in the folder shares the entry an earlier one added, beside the person's.
        let file = cwd.join(PROJECT_ENTRY_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut config =
            json!({ "mcpServers": { "db": { "command": "db-mcp" }, "facade": shared } });
        std::fs::write(&file, config.to_string()).unwrap();
        assert_eq!(
            windows().unwrap().project_entry,
            Some(ProjectEntry::new(
                PROJECT_ENTRY_FILE,
                shared_entry(server.program)
            ))
        );

        // A facade server of the person's own there takes precedence: the run has no tools.
        config["mcpServers"]["facade"] = json!({ "command": "their-server" });
        std::fs::write(&file, config.to_string()).unwrap();
        let why = windows().map(|_| ()).unwrap_err();
        assert!(why.contains("not Facade's"), "{why}");

        // A file Devin reads but Facade could not write back whole, as it has a comment, is left
        // as it is, and the run has no tools; Facade does not find out only as it writes.
        let commented = "{\n  // the person's note\n  \"mcpServers\": {}\n}";
        std::fs::write(&file, commented).unwrap();
        let why = windows().map(|_| ()).unwrap_err();
        assert!(why.contains("not a plain JSON object"), "{why}");
        assert!(why.contains("the run has no Facade tools"), "{why}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), commented);
    }

    /// The entry goes into a file beside the person's content and comes out of it as it went in;
    /// a server of the person's own, or a file Facade could not write back whole, keeps it out.
    #[test]
    fn a_project_entry_goes_in_and_out_of_the_file_s_text() {
        let entry = ProjectEntry::new(PROJECT_ENTRY_FILE, json!({ "command": "launcher" }));
        let file = Path::new("project").join(PROJECT_ENTRY_FILE);
        let added = entry.add(&file, None).unwrap().unwrap();
        assert!(entry.is_in(added.as_bytes()));
        assert_eq!(entry.add(&file, Some(added.as_bytes())), Ok(None));
        assert!(entry.take_out(added.as_bytes()).unwrap().1);

        let theirs = r#"{"mcpServers":{"db":{"command":"db-mcp"}},"note":"mine"}"#;
        let added = entry.add(&file, Some(theirs.as_bytes())).unwrap().unwrap();
        let (rest, empty) = entry.take_out(added.as_bytes()).unwrap();
        assert!(!empty);
        assert_eq!(
            serde_json::from_str::<Value>(&rest).unwrap(),
            serde_json::from_str::<Value>(theirs).unwrap()
        );

        let changed = added.replace("launcher", "edited");
        assert!(!entry.is_in(changed.as_bytes()));
        assert!(entry.take_out(changed.as_bytes()).is_none());
        let own = r#"{"mcpServers":{"facade":{"command":"their-server"}}}"#;
        let why = entry.add(&file, Some(own.as_bytes())).unwrap_err();
        assert!(
            why.contains("not Facade's") && why.contains("no Facade tools"),
            "{why}"
        );
        for unread in [
            "{ // a comment\n}",
            "[]",
            "{\"mcpServers\": []}",
            "{\"a\": 1,}",
        ] {
            let why = entry.add(&file, Some(unread.as_bytes())).unwrap_err();
            assert!(why.starts_with(&file.display().to_string()), "{why}");
        }
    }
}
