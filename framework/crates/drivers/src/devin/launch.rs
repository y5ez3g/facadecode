//! Devin takes the run's settings, with its session hook and tool approval, from a file of the run's
//! that `--config` names. It reads MCP servers only from its own user file and the project's files:
//! `--config` carries none, and on Windows no variable selects its configuration folder. The run's
//! server is the entry the runs in a folder share. A child of a run that an earlier build started
//! gets back the configuration folder that run replaced.
//!
//! Devin can find a `facade` server of the person's own in the project's files, in those it imports
//! from Claude Code, Cursor, OpenCode and Zed, and in its user MCP file. A run uses it, turns its
//! import off or goes without the tools.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use facade_base::files::same_path;
use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::programs::{
    encoded_powershell, on_path, powershell_word, program_name, program_of, shell_word,
};
use facade_base::system::{SYSTEM, System, env_var, remove_env_var, same_variable, set_env_var};
use facade_kernel::interface::launch::{
    FilePart, GivenTools, Launch, LaunchPlan, NoteAt, Run, RunServer,
};
use facade_kernel::interface::mcp::{RUN_TOKEN, Relay, SERVER};
use facade_kernel::interface::tools::{ProjectEntry, check_entry};
use facade_kernel::interface::{Env, Profile};
use serde_json::{Value, json};

use super::{Driver, PROJECT_ENTRY_FILE, object_at, project_entry};

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        let config_dir = self.config_dir(run.env);
        let tools = plan.give_tools(run, |relay| {
            Ok((relay, tools(run, &relay, config_dir.clone())?))
        });
        let mut settings = None;
        if let Some((relay, tools)) = tools {
            // The run's credential reaches the shared entry through Devin's environment.
            plan.env
                .own
                .insert(RUN_TOKEN.into(), relay.credential.into());
            plan.entries.tools = tools.entry;
            plan.tools = GivenTools::Injected {
                server: RunServer::Default,
                config: tools.config,
            };
            for note in tools.notes {
                plan.note(NoteAt::Warning, note);
            }
            settings = Some(tools.settings);
        }
        let hook = run
            .session_file
            .map(|file| session_hook(run, &file.to_string_lossy()));
        if (settings.is_some() || hook.is_some())
            && let Some(file) = settings_file(run, settings, hook, config_dir)
        {
            let path = run.folder.join(&file.0).to_string_lossy().into_owned();
            plan.args.settings = vec!["--config".into(), path];
            plan.files.push((FilePart::Settings, file));
            plan.captures = run.session_file.is_some();
        }
        Ok(())
    }

    fn leave_run(&self, _: &Profile, env: &mut Env, _: bool) {
        restore_config_home(self.config_home_variable(), env);
    }
}

/// Builds the command that reports the run's session to `file`. The command names the CLI and the
/// Facade home.
fn session_hook(run: &Run, file: &str) -> String {
    let cli = &run.profile().catalog.cli;
    match SYSTEM {
        System::Unix => format!(
            "{} hook session-start {} --cli {cli} --home {}",
            shell_word(run.facade),
            shell_word(file),
            shell_word(run.home),
        ),
        System::Windows => encoded_powershell(&format!(
            "& {} 'hook' 'session-start' {} '--cli' '{cli}' '--home' {}; exit $LASTEXITCODE",
            powershell_word(run.facade),
            powershell_word(file),
            powershell_word(run.home),
        )),
    }
}

/// What gives a run Facade Framework's tools.
struct Tools {
    /// The person's settings, with the tools allowed.
    settings: Value,
    /// The entry the runs in the folder share. None where `config` serves the run.
    entry: Option<ProjectEntry>,
    /// The project file whose own Facade server serves the run.
    config: Option<PathBuf>,
    notes: Vec<String>,
}

/// The tools of `run`, with the person's settings in `config_dir`.
fn tools(run: &Run, relay: &Relay, config_dir: Option<PathBuf>) -> Result<Tools, String> {
    let (mut settings, mcp) = user_settings(run.cwd, config_dir)?;
    let Source {
        file: config,
        notes,
    } = source(run, relay, mcp["mcpServers"].get(SERVER), &mut settings)?;
    hooks(&mut settings)?;
    let permissions = object_at(&mut settings, "permissions", "the user configuration")?;
    let allow = permissions.entry("allow").or_insert_with(|| json!([]));
    let allow = allow
        .as_array_mut()
        .ok_or("permissions.allow in the user configuration is not an array")?;
    let grant = json!("mcp__facade__*");
    if !allow.contains(&grant) {
        allow.push(grant);
    }
    // A Facade server the project already gives the run serves it through Devin's child MCP host;
    // otherwise the runs here share the project entry, which has to fit in its file.
    let entry = match config {
        Some(_) => None,
        None => Some(check_entry(
            project_entry(relay.program, relay.home),
            run.cwd,
        )?),
    };
    Ok(Tools {
        settings,
        entry,
        config,
        notes,
    })
}

/// Where a run started by an earlier build kept the configuration folder it replaced.
const ORIGINAL_HOME: &str = "FACADE_DEVIN_ORIGINAL_CONFIG_HOME";

/// The run's settings file, which --config names.
const RUN_SETTINGS: &str = "devin-settings.json";

fn read_object(file: &Path) -> Result<Value, String> {
    let invalid = || {
        format!(
            "{} is not a JSON object that Facade Framework can read",
            file.display()
        )
    };
    match std::fs::read_to_string(file) {
        Ok(text) => jsonc::parse(&text)
            .ok()
            .filter(Value::is_object)
            .ok_or_else(invalid),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(json!({})),
        Err(error) => Err(format!("Could not read {}: {error}", file.display())),
    }
}

/// The `SessionStart` hooks in Devin's `settings`, added where they are missing, which the run's
/// session hook joins.
fn hooks(settings: &mut Value) -> Result<&mut Vec<Value>, String> {
    let table = object_at(settings, "hooks", "the user configuration")?;
    table
        .entry("SessionStart")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| "SessionStart hooks in the user configuration are not an array".into())
}

/// A child launch from a run an earlier build started gets back the configuration folder that run
/// replaced, even if it was unset. Runs now leave it as it is. `variable` names that folder.
fn restore_config_home(variable: &str, environment: &mut BTreeMap<String, String>) {
    let Some(original) = environment.remove(ORIGINAL_HOME) else {
        return;
    };
    let Ok((overlay, original)) = serde_json::from_str::<(String, Option<String>)>(&original)
    else {
        return;
    };
    if env_var(environment, variable) != Some(&overlay) {
        return;
    }
    match original {
        Some(original) => set_env_var(environment, variable, original),
        None => remove_env_var(environment, variable),
    }
}

/// The person's settings and MCP configuration in Devin's configuration folder, `config_dir`. The
/// MCP configuration also holds the old-style servers the settings name, which it takes over.
fn user_settings(cwd: &Path, config_dir: Option<PathBuf>) -> Result<(Value, Value), String> {
    let user = config_dir.map(|path| cwd.join(path));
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
            .ok_or("mcpServers in the user configuration is not an object")?;
        let servers = object_at(&mut mcp, "mcpServers", "the user MCP configuration")?;
        for (name, entry) in legacy {
            servers.entry(name).or_insert_with(|| entry.clone());
        }
    }
    Ok((settings, mcp))
}

/// The run's settings file, by its name and text: `settings`, or else the person's own in
/// `config_dir`, with the session `hook`. None where the person's cannot be read or hold the hook.
fn settings_file(
    run: &Run,
    settings: Option<Value>,
    hook: Option<String>,
    config_dir: Option<PathBuf>,
) -> Option<(String, String)> {
    let (mut settings, name) = match settings {
        Some(settings) => (settings, RUN_SETTINGS),
        None => (
            config_dir
                .map(|path| read_object(&run.cwd.join(path).join("config.json")))
                .transpose()
                .ok()?
                .unwrap_or_else(|| json!({})),
            "config.json",
        ),
    };
    if run.unattended {
        settings["auto_update"] = json!(false);
    }
    if let Some(command) = hook {
        hooks(&mut settings).ok()?.push(json!({
            "hooks": [{ "type": "command", "command": command, "timeout": 10 }]
        }));
    }
    Some((name.into(), format!("{settings:#}\n")))
}

/// The project's local Devin settings file.
const LOCAL_SETTINGS: &str = ".devin/config.local.json";
/// The project's shared Devin settings file.
const SHARED_SETTINGS: &str = ".devin/config.json";
/// The project settings paths in lookup order.
const PROJECT_SETTINGS: [&str; 2] = [LOCAL_SETTINGS, SHARED_SETTINGS];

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

/// Where the run's server comes from, and what the launch notes say of the imports the run turned
/// off.
struct Source {
    /// The project file whose `facade` server, a Facade Framework relay, serves the run through
    /// Devin's child MCP host; none where the runs in the folder share the project entry.
    file: Option<PathBuf>,
    /// The launch notes for the imports the run turned off.
    notes: Vec<String>,
}

/// Where the run's `facade` server comes from: a project file whose `facade` server is a Facade
/// Framework relay, or else the entry the runs in the folder share. An import whose `facade` entry
/// points to another installation is turned off in the run's `settings`, with a note. A `facade`
/// server Devin would take first that the project turns off or that is the person's own, in a
/// project file or in its user MCP file (`user_server`), refuses the run.
fn source(
    run: &Run,
    relay: &Relay,
    user_server: Option<&Value>,
    settings: &mut Value,
) -> Result<Source, String> {
    let (cwd, environment) = (run.cwd, run.env);
    let mut notes = Vec::new();
    let mut active_import = None;
    // Check each folder from `cwd` up to and including the repository root. Outside a repository,
    // check only `cwd`.
    let repository = cwd
        .ancestors()
        .position(|folder| folder.join(".git").exists() || folder.join(".jj").exists());
    let projects: Vec<_> = cwd
        .ancestors()
        .take(repository.unwrap_or(0) + 1)
        .map(|folder| {
            let settings = PROJECT_SETTINGS.map(|name| jsonc::read(&folder.join(name)));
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
            let Some(config) = jsonc::read(&file) else {
                continue;
            };
            if name == PROJECT_ENTRY_FILE
                && project_entry(relay.program, relay.home)
                    .matches_value(&config["mcpServers"][SERVER])
            {
                // The entry this installation's runs in the folder share.
                return Ok(Source { file: None, notes });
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
            let Some(command) = configured.command.filter(|cmd| {
                is_relay(cmd)
                    && !(name == PROJECT_ENTRY_FILE
                        && shared_by_another_home(cmd, &config["mcpServers"][SERVER], relay))
            }) else {
                return Err(relay_conflict(
                    active_import.as_deref(),
                    format!(
                        "{} defines a {SERVER} server that does not belong to Facade Framework and takes precedence for this project",
                        file.display()
                    ),
                ));
            };
            let Some(Import { key, label, .. }) = import else {
                return Ok(Source {
                    file: Some(file),
                    notes,
                });
            };
            let Some(target) = foreign_relay(command, configured.env, relay, environment, cwd)
            else {
                return Ok(Source {
                    file: Some(file),
                    notes,
                });
            };
            // A refused launch keeps the original configuration and this first import.
            active_import.get_or_insert_with(|| {
                format!(
                    "Devin still uses the {label} import from {file:?}, whose facade entry points to another Facade Framework relay or home ({target:?})"
                )
            });
            if settings["read_config_from"].is_null() {
                settings["read_config_from"] = json!({});
            }
            object_at(settings, "read_config_from", "the user configuration")?
                .insert(key.into(), json!(false));
            notes.push(format!(
                "Devin skipped {label} imports for this run because the facade entry in {file:?} points to another Facade Framework relay or home ({target:?}). Other {label} MCP servers and rules are unavailable for this run. Please update or remove that facade entry to restore the import on the next launch."
            ));
        }
    }
    if user_server.is_some_and(|entry| !runs_relay(entry)) {
        return Err(relay_conflict(
            active_import.as_deref(),
            format!(
                "Devin's user MCP configuration defines a {SERVER} server that does not belong to Facade Framework"
            ),
        ));
    }
    Ok(Source { file: None, notes })
}

/// Whether the server `entry` runs Facade Framework's relay. The command can be a string or a list
/// whose first item names the program.
fn runs_relay(entry: &Value) -> bool {
    let command = &entry["command"];
    let program = command.as_str().or_else(|| command[0].as_str());
    program.is_some_and(is_relay)
}

/// Whether the file name of `program` identifies it as Facade Framework's relay.
fn is_relay(program: &str) -> bool {
    program_name(Path::new(program)) == "facade-mcp"
}

fn relay_conflict(active_import: Option<&str>, blocker: String) -> String {
    match active_import {
        Some(active) => format!(
            "{active}. Skipping this import would expose another conflict: {blocker}. Please point the active facade entry to this installation, or fix the other conflict before removing that entry."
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

/// SEC-42: whether `entry`, which runs `command`, is the one that the runs of another Facade home
/// share here. On Windows that entry runs `facade-mcp` itself; elsewhere it runs a shell.
fn shared_by_another_home(command: &str, entry: &Value, relay: &Relay) -> bool {
    variable(&entry["env"], "FACADE_HOME").is_some_and(|home| {
        !same_path(Path::new(relay.home), Path::new(home))
            && project_entry(command, home).matches_value(entry)
    })
}

fn foreign_relay<'a>(
    command: &'a str,
    relay_env: &'a Value,
    relay: &Relay,
    environment: &BTreeMap<String, String>,
    cwd: &Path,
) -> Option<&'a str> {
    let run_home = Path::new(relay.home);
    if let Some(home) = variable(relay_env, "FACADE_HOME").filter(|home| !home.is_empty())
        && !same_path(run_home, Path::new(home))
    {
        return Some(home);
    }
    let resolved = program_of(command, environment, &cwd.to_string_lossy());
    let resolved = if resolved == command
        && Path::new(command)
            .file_name()
            .is_some_and(|name| name == command)
    {
        let path = variable(relay_env, "PATH").or_else(|| env_var(environment, "PATH"));
        on_path(command, path, cwd).unwrap_or_else(|| PathBuf::from(command))
    } else {
        PathBuf::from(resolved)
    };
    // On Windows, Facade Framework 0.0.1 copied the launcher into the Facade home.
    let copy = run_home.join("core/bin/facade-mcp.exe");
    let ours = same_path(&resolved, Path::new(relay.program))
        || (cfg!(windows) && same_path(&resolved, &copy));
    (!ours).then_some(command)
}

/// The text of the variable `name` in a server's `env`, its name compared as the system does.
fn variable<'a>(env: &'a Value, name: &str) -> Option<&'a str> {
    let mut variables = env.as_object()?.iter();
    let (_, value) = variables.find(|(each, _)| same_variable(each, name))?;
    value.as_str()
}

#[cfg(test)]
mod tests {
    use facade_base::test_support::TestFolder;
    use facade_kernel::interface::launch::LaunchOrigin;

    use super::super::PROJECT_ENTRY_FILE;
    use super::*;
    use crate::test_support::{
        self, Server, a_child_has_no_run_token, adds_to_environment, after, describes,
        facade_server, given_file, in_run, json_of, launch_in, launch_with_server, launcher_text,
        noted_values, reports_its_session, scratch, starts_with_report, test_server, write,
    };

    /// On every system the Devin runs in a folder share one project entry, which holds no run's
    /// identity: the run's credential reaches the launcher through Devin's environment. The run
    /// keeps no configuration folder of its own, and its settings go in a file --config names.
    #[test]
    fn runs_share_a_project_entry_without_the_run_s_identity() {
        let home = TestFolder::new("rules-devin-entry");
        let cwd = home.join("project");
        std::fs::create_dir_all(&cwd).unwrap();
        let environment = BTreeMap::from([(
            "HOME".to_string(),
            home.join("home").to_string_lossy().into_owned(),
        )]);
        let folder = home.join("run");
        let token = "0123456789abcdef".repeat(4);
        let relay = Relay {
            program: "/opt/facade/bin/facade-mcp",
            credential: &token,
            agent: "a1",
            home: "/home/.facade",
            instructions: "Instructions",
        };
        let driver = Driver {
            windows_config_home: "APPDATA".into(),
        };
        let run = Run {
            cli: crate::catalog().get("devin").unwrap().unwrap(),
            program: &["devin".into()],
            words: &[],
            resume: None,
            origin: LaunchOrigin::Person,
            unattended: false,
            yolo: false,
            cwd: &cwd,
            folder: &folder,
            env: &environment,
            facade: "/opt/facade/bin/facade",
            home: "/home/.facade",
            session_file: None,
            relay: Some(relay),
        };
        let prepared = || {
            let mut plan = LaunchPlan::default();
            driver.prepare(&run, &mut plan).unwrap();
            plan
        };
        let refusal = || match prepared().tools {
            GivenTools::NotGiven(why) => why,
            given => panic!("{given:?}"),
        };
        let wired = prepared();
        let shared = project_entry(relay.program, relay.home);
        assert_eq!(wired.entries.tools, Some(shared.clone()));
        assert_eq!(shared.file, Path::new(PROJECT_ENTRY_FILE));
        let added = shared.add(Path::new("f"), None).unwrap().unwrap();
        let server_entry: Value = serde_json::from_str(&added).unwrap();
        let server_entry = &server_entry["mcpServers"][SERVER];
        assert_eq!(server_entry["env"], json!({ "FACADE_HOME": relay.home }));
        assert!(!added.contains(&token));
        let launcher = launcher_text(server_entry);
        if cfg!(windows) {
            assert_eq!(server_entry["command"], relay.program);
            assert_eq!(launcher, "--run-credential-from-env");
        } else {
            assert!(launcher.contains("facade-mcp"), "{launcher}");
        }
        assert!(!launcher.contains(&token), "{launcher}");
        assert_eq!(
            wired.env.own,
            BTreeMap::from([(RUN_TOKEN.to_string(), token.clone())])
        );
        let [(part, (_, text))] = &wired.files[..] else {
            panic!("the run has files beside its settings");
        };
        assert_eq!(*part, FilePart::Settings);
        let settings: Value = serde_json::from_str(text).unwrap();
        assert_eq!(settings["permissions"]["allow"], json!(["mcp__facade__*"]));

        // A later run in the folder shares the entry an earlier one added, beside the person's.
        let file = cwd.join(PROJECT_ENTRY_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut config: Value = serde_json::from_str(&added).unwrap();
        config["mcpServers"]["db"] = json!({ "command": "db-mcp" });
        std::fs::write(&file, config.to_string()).unwrap();
        assert_eq!(prepared().entries.tools, Some(shared));

        // A facade server of the person's own there takes precedence: the run has no tools.
        config["mcpServers"]["facade"] = json!({ "command": "their-server" });
        std::fs::write(&file, config.to_string()).unwrap();
        let why = refusal();
        assert!(why.contains("does not belong to Facade Framework"), "{why}");

        // A file Devin reads but Facade could not write back whole, as it has a comment, is left
        // as it is, and the run has no tools; Facade does not find out only as it writes.
        let commented = "{\n  // the person's note\n  \"mcpServers\": {}\n}";
        std::fs::write(&file, commented).unwrap();
        let why = refusal();
        assert!(why.contains("not a plain JSON object"), "{why}");
        assert!(
            why.contains("Facade Framework tools are unavailable for this run"),
            "{why}"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), commented);
    }

    /// START-18. The tools are part of its start.
    #[test]
    fn a_start_is_given_the_tools() {
        let tools = crate::test_support::given_tools("devin");
        assert!(tools.given(), "{tools:?}");
    }

    /// START-16. The file passed with `--config` includes a `SessionStart` hook for session
    /// reporting.
    #[test]
    fn start_16_a_start_reports_its_session() {
        reports_its_session("devin", |launch| {
            given_file(launch, "--config", "devin-settings.json")
                .is_some_and(|text| starts_with_report(&json_of(text)["hooks"], "devin"))
        });
    }

    #[test]
    fn devin_prefers_the_run_relay_to_a_command_only_cursor_entry() {
        let root = scratch("devin-side-by-side");
        let cwd = root.join("home");
        let user_config = root.join("config");
        let cursor = cwd.join(".cursor/mcp.json");
        let old = r#"{ "mcpServers": { "facade": { "command": "/legacy/core/bin/facade-mcp" } } }"#;
        write(cursor.clone(), old);
        write(
            user_config.join("devin/config.json"),
            r#"{ "theme_mode": "dark", "read_config_from": { "claude": false } }"#,
        );
        let launch = launch_in(
            &cwd,
            "devin",
            &[],
            &[
                ("HOME", cwd.to_str().unwrap()),
                ("XDG_CONFIG_HOME", user_config.to_str().unwrap()),
                ("APPDATA", user_config.to_str().unwrap()),
            ],
        );
        let setting = "devin-settings.json";
        let content = |name| {
            let (_, text) = launch.files.iter().find(|(file, _)| file == name).unwrap();
            serde_json::from_str::<Value>(text).unwrap()
        };
        assert_eq!(after(&launch, "--config"), in_run(setting));
        assert_eq!(
            content(setting)["read_config_from"],
            json!({"claude": false, "cursor": false})
        );
        assert_eq!(content(setting)["theme_mode"], "dark");
        // The run's server is the entry the Devin runs in the folder share, holding no identity.
        let entry = launch.entries.tools.as_ref().unwrap();
        assert_eq!(entry.file, Path::new(".devin/mcp_config.local.json"));
        let added = entry.add(Path::new("f"), None).unwrap().unwrap();
        let server: Value = serde_json::from_str(&added).unwrap();
        let relay = &server["mcpServers"]["facade"];
        let launcher = launcher_text(relay);
        if cfg!(windows) {
            assert_eq!(relay["command"], "/opt/facade-mcp");
            assert_eq!(launcher, "--run-credential-from-env");
        } else {
            assert!(launcher.contains("/opt/facade-mcp"), "{launcher}");
        }
        assert!(
            !added.contains(test_support::RUN_TOKEN) && !launcher.contains(test_support::RUN_TOKEN)
        );
        assert_eq!(launch.env.own["FACADE_RUN_TOKEN"], test_support::RUN_TOKEN);
        assert_eq!(launch.tools, test_support::facade_server());
        assert!(launch.uses_run_credential && launch.captures);
        assert_eq!(std::fs::read_to_string(cursor).unwrap(), old);
    }

    /// What a launch added to its CLI's environment comes out again, and what the person set
    /// stays.
    #[test]
    fn what_a_launch_added_to_the_environment_comes_out_again() {
        assert!(adds_to_environment("devin", &[("PATH", "/bin")]));
    }

    /// A child launch from a run's environment does not carry the run's credential, which a run
    /// of Devin holds in FACADE_RUN_TOKEN for a server entry that is not for the run alone.
    #[test]
    fn a_child_launch_does_not_carry_the_run_s_token() {
        a_child_has_no_run_token("devin");
    }

    /// SEC-23: the notes show the fixed values and the configuration keys that the rule names,
    /// and the subcommand that starts or resumes the CLI.
    #[test]
    fn launch_notes_show_the_values_and_keys_the_rule_names() {
        assert_eq!(
            noted_values("devin", true, false),
            [
                "Set --process-model to in-process.",
                "Set --permission-mode to dangerous.",
                "Set --respect-workspace-trust to false."
            ]
        );
    }

    /// The launch notes say what gives the run the tools and reports its session.
    #[test]
    fn the_notes_describe_the_launch() {
        for launch in describes(
            "devin",
            "--config",
            Some("devin-settings.json"),
            &[
                "Added --config.",
                "SessionStart",
                "Configured the facade MCP server",
            ],
        ) {
            assert_eq!(launch.tools, facade_server());
        }
    }

    /// A `facade` entry is this installation's where its program is the run's relay, by any path
    /// that leads to it. On Windows so is the separate copy in the run's home at `core/bin`, and
    /// nowhere is one at `framework/bin`. An entry for another home is another installation's.
    #[test]
    fn an_entry_is_this_installation_s_by_its_program_and_home() {
        let folder = TestFolder::new("rules-devin-installation");
        let name = if cfg!(windows) {
            "facade-mcp.exe"
        } else {
            "facade-mcp"
        };
        let copy = |place: &str| {
            let file = folder.join(place).join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, place).unwrap();
            file.to_string_lossy().into_owned()
        };
        let program = copy("installed");
        let (core, framework) = (copy("home/core/bin"), copy("home/framework/bin"));
        let other_core = copy("other-home/core/bin");
        let around = folder.join("installed/../installed").join(name);
        let around = around.to_string_lossy();

        let home = folder.join("home").to_string_lossy().into_owned();
        let relay = Relay {
            program: &program,
            credential: "",
            agent: "a1",
            home: &home,
            instructions: "",
        };
        let environment = BTreeMap::new();
        let is_foreign = |command: &str, env: Value| {
            foreign_relay(command, &env, &relay, &environment, &folder).is_some()
        };
        assert!(!is_foreign(&program, Value::Null));
        assert!(!is_foreign(&around, Value::Null));
        assert_eq!(is_foreign(&core, Value::Null), cfg!(not(windows)));
        assert!(is_foreign(&framework, Value::Null));
        assert!(is_foreign(&other_core, Value::Null));

        let around_home = folder.join("other-home/../home");
        assert!(!is_foreign(&program, json!({ "FACADE_HOME": home })));
        assert!(!is_foreign(&program, json!({ "FACADE_HOME": around_home })));
        assert!(!is_foreign(&program, json!({ "FACADE_HOME": "" })));
        let other_home = folder.join("other-home");
        assert!(is_foreign(&program, json!({ "FACADE_HOME": other_home })));
    }

    #[test]
    fn devin_skips_a_conflicting_import_with_other_servers_and_reports_the_source() {
        let relay = "/legacy/core/bin/facade-mcp";
        for (source, key, label, servers, entry) in [
            (
                ".cursor/mcp.json",
                "cursor",
                "Cursor",
                "mcpServers",
                json!({"command": relay}),
            ),
            (
                ".mcp.json",
                "claude",
                "Claude",
                "mcpServers",
                json!({"command": relay}),
            ),
            (
                ".claude/settings.local.json",
                "claude",
                "Claude",
                "mcpServers",
                json!({"command": relay}),
            ),
            (
                "opencode.json",
                "opencode",
                "OpenCode",
                "mcp",
                json!({"type": "local", "command": [relay]}),
            ),
            (
                ".zed/settings.json",
                "zed",
                "Zed",
                "context_servers",
                json!({"command": relay}),
            ),
        ] {
            let root = scratch("devin-mixed-import");
            let cwd = root.join("project");
            let config = cwd.join(source);
            let original = json!({servers: {
                "facade": entry, "other": { "command": "/other/echo" }
            }})
            .to_string();
            write(config.clone(), &original);
            write(cwd.join(".cursor/rules/example.mdc"), "A project rule");
            let result = launch_in(&cwd, "devin", &[], &[("HOME", cwd.to_str().unwrap())]);
            let (_, settings) = result
                .files
                .iter()
                .find(|(path, _)| path == "devin-settings.json")
                .unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(settings).unwrap()["read_config_from"],
                json!({key: false})
            );
            assert_eq!(result.tools, test_support::facade_server());
            let [note] = result.warnings.as_slice() else {
                panic!("missing import warning")
            };
            assert!(result.notes.contains(note));
            assert!(note.contains(&format!("Devin skipped {label} imports")));
            assert!(note.contains(&format!("{config:?}")));
            assert!(note.contains(relay));
            assert!(note.contains(&format!(
                "Other {label} MCP servers and rules are unavailable"
            )));
            assert!(note.contains("Please update or remove that facade entry"));
            assert_eq!(std::fs::read_to_string(config).unwrap(), original);
        }
    }

    #[test]
    fn devin_checks_the_personal_project_server_before_the_shared_one() {
        let root = scratch("devin-native-mcp-precedence");
        let (home, project, folder) = (root.join("home"), root.join("project"), root.join("run"));
        let cwd = project.join("child");
        let relay = home.join(facade_base::test_support::PROGRAMS[1]);
        let shared = project.join(".devin/mcp_config.json");
        let personal = project.join(".devin/mcp_config.local.json");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir(project.join(".jj")).unwrap();
        write(
            shared.clone(),
            r#"{"mcpServers":{"facade":{"command":"/other/mcp"}}}"#,
        );
        write(relay.clone(), "");
        let entry = json!({"mcpServers":{"facade":{"command": relay}}}).to_string();
        write(personal.clone(), &entry);
        let start = || {
            let server = Server {
                program: relay.to_str().unwrap(),
                ..test_server(&cwd, &folder)
            };
            launch_with_server("devin", &[], server, &[("HOME", home.to_str().unwrap())])
        };
        let launch = start();
        assert_eq!(launch.tools, test_support::facade_server_beside(&personal));
        assert!(launch.warnings.is_empty());
        assert_eq!(std::fs::read_to_string(&personal).unwrap(), entry);

        write(personal, r#"{"mcpServers":{"facade":{"disabled":true}}}"#);
        match start().tools {
            GivenTools::NotGiven(why) => {
                assert!(why.contains("mcp_config.local.json"), "{why}");
                assert!(why.contains("disables"), "{why}");
            }
            other => panic!("used a shadowed server beside an explicit disable: {other:?}"),
        }
    }

    /// SEC-42: the entry that another Facade home's runs share gives a run no tools and the run says
    /// why. A server that the person wrote with this installation's relay serves the run.
    #[test]
    fn sec_42_devin_leaves_the_entry_of_another_home_and_says_why() {
        let root = scratch("devin-other-home");
        let (cwd, folder) = (root.join("project"), root.join("run"));
        let relay = root.join(facade_base::test_support::PROGRAMS[1]);
        write(relay.clone(), "");
        let relay = relay.to_str().unwrap();
        let file = cwd.join(PROJECT_ENTRY_FILE);
        let start = || {
            let server = Server {
                program: relay,
                ..test_server(&cwd, &folder)
            };
            launch_with_server("devin", &[], server, &[("HOME", root.to_str().unwrap())])
        };
        let other = root.join("other-home");
        let other = project_entry(relay, other.to_str().unwrap());
        let placed = other.add(&file, None).unwrap().unwrap();
        write(file.clone(), &placed);
        let launch = start();
        let GivenTools::NotGiven(why) = launch.tools else {
            panic!("used another home's entry: {:?}", launch.tools);
        };
        assert!(why.contains("does not belong to Facade Framework"), "{why}");
        assert!(launch.entries.tools.is_none());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), placed);

        let own = json!({"mcpServers": {"facade": {"command": relay}}}).to_string();
        write(file.clone(), &own);
        assert_eq!(start().tools, test_support::facade_server_beside(&file));
    }

    #[test]
    fn devin_rechecks_the_next_source_after_disabling_an_import() {
        let root = scratch("devin-import-fallback");
        let (home, cwd, folder) = (root.join("home"), root.join("project"), root.join("run"));
        let user = root.join("config");
        let relay = home.join(facade_base::test_support::PROGRAMS[1]);
        let cursor = cwd.join(".cursor/mcp.json");
        let opencode = cwd.join("opencode.json");
        let zed = cwd.join(".zed/settings.json");
        write(relay.clone(), "");
        write(
            zed.clone(),
            r#"{"context_servers":{"facade":{"command":"/other/mcp"}}}"#,
        );
        write(
            opencode.clone(),
            &json!({"mcp":{"facade":{"command":[relay]}}}).to_string(),
        );
        write(
            cursor.clone(),
            r#"{"mcpServers":{"facade":{"command":"/legacy/facade-mcp"}}}"#,
        );
        let start = || {
            let server = Server {
                program: relay.to_str().unwrap(),
                ..test_server(&cwd, &folder)
            };
            launch_with_server(
                "devin",
                &[],
                server,
                &[
                    ("HOME", home.to_str().unwrap()),
                    ("XDG_CONFIG_HOME", user.to_str().unwrap()),
                    ("APPDATA", user.to_str().unwrap()),
                ],
            )
        };
        let launch = start();
        assert_eq!(launch.tools, test_support::facade_server_beside(&opencode));
        let [warning] = launch.warnings.as_slice() else {
            panic!("expected one warning, got {:?}", launch.warnings);
        };
        assert!(warning.contains("skipped Cursor"), "{warning}");

        let assert_conflict = |blocker: &str| {
            let launch = start();
            let GivenTools::NotGiven(reason) = launch.tools else {
                panic!("expected a blocked relay, got {:?}", launch.tools);
            };
            assert!(
                reason.contains("Devin still uses the Cursor import"),
                "{reason}"
            );
            assert!(reason.contains(&format!("{cursor:?}")), "{reason}");
            assert!(
                reason.contains("Skipping this import would expose another conflict"),
                "{reason}"
            );
            assert!(reason.contains(blocker), "{reason}");
            assert!(
                launch
                    .notes
                    .iter()
                    .all(|note| !note.contains("skipped Cursor"))
            );
            assert!(
                !launch
                    .files
                    .iter()
                    .any(|(file, _)| file.starts_with("devin-config/"))
            );
        };
        std::fs::remove_file(opencode).unwrap();
        assert_conflict(zed.to_str().unwrap());
        std::fs::remove_file(zed).unwrap();
        write(
            user.join("devin/mcp_config.json"),
            r#"{"mcpServers":{"facade":{"command":"/other/mcp"}}}"#,
        );
        assert_conflict("Devin's user MCP configuration");
    }

    /// Devin can use an imported relay from the current Facade installation.
    /// A different server using the same name still prevents Facade from giving the run its tools.
    #[test]
    fn devin_can_use_an_imported_facade_relay() {
        for name in [".mcp.json", ".cursor/mcp.json"] {
            let root = scratch(&format!("devinproject{}", name.len()));
            let (home, cwd) = (root.join("home"), root.join("project"));
            let path = cwd.join(name);
            // The installed relay has a drive and an executable suffix on Windows.
            let relay = home
                .join(".facade/framework/bin")
                .join(facade_base::test_support::PROGRAMS[1]);
            write(relay.clone(), "");
            let imported = json!({"mcpServers": {
                "facade": {"command": relay},
                "other": {"command": "/elsewhere/other-mcp"}
            }})
            .to_string();
            let folder = root.join("run");
            let launch = || {
                let server = Server {
                    program: relay.to_str().unwrap(),
                    ..test_server(&cwd, &folder)
                };
                launch_with_server("devin", &[], server, &[("HOME", home.to_str().unwrap())])
            };
            write(path.clone(), &imported);
            let available = launch();
            assert_eq!(available.tools, test_support::facade_server_beside(&path));
            assert!(available.warnings.is_empty());
            assert!(
                available
                    .notes
                    .iter()
                    .all(|note| !note.contains("Devin skipped"))
            );
            assert!(available.captures);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), imported);

            write(
                path,
                r#"{ "mcpServers": { "facade": { "command": "/elsewhere/other-mcp" } } }"#,
            );
            match &launch().tools {
                GivenTools::NotGiven(why) => assert!(why.contains(name), "{why}"),
                other => panic!("given the tools beside {name}: {other:?}"),
            }
        }
    }

    /// A server's `env` is read as the system compares names: on Windows in any case, on Unix as
    /// written.
    #[test]
    fn an_entry_s_variables_are_found_as_the_system_compares_their_names() {
        let folder = TestFolder::new("rules-devin-variable-case");
        let name = if cfg!(windows) {
            "facade-mcp.exe"
        } else {
            "facade-mcp"
        };
        let (home, bin) = (folder.join("home"), folder.join("bin"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let program = bin.join(name);
        std::fs::write(&program, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let (program, home) = (program.to_string_lossy(), home.to_string_lossy());
        let relay = Relay {
            program: &program,
            credential: "",
            agent: "a1",
            home: &home,
            instructions: "",
        };
        // An empty PATH, so that only the entry's own can find the program.
        let environment = BTreeMap::from([("PATH".to_string(), String::new())]);
        let is_foreign = |command: &str, env: Value| {
            foreign_relay(command, &env, &relay, &environment, &folder).is_some()
        };
        let other_home = folder.join("other-home");
        assert!(is_foreign(&program, json!({ "FACADE_HOME": other_home })));
        assert_eq!(
            is_foreign(&program, json!({ "Facade_Home": other_home })),
            cfg!(windows)
        );
        assert!(!is_foreign(name, json!({ "PATH": bin })));
        assert_eq!(is_foreign(name, json!({ "Path": bin })), cfg!(unix));
    }
}
