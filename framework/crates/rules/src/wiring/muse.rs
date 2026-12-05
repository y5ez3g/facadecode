//! Muse keeps host MCP names reserved. A conflicting Facade user entry gets a separate
//! credentialed name for this run, with its own instructions and hook permissions.

use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::Path;

use facade_base::instructions::qualify_managed_tools;
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::programs::{on_path, program_of};
#[cfg(windows)]
use facade_base::start::StartCommand;
use facade_base::system::env_var;
use serde_json::{Map, Value, json};

use super::config_files::{MCP_FILE, muse_settings_file, project_files, read_config};
use super::conflicts::muse_config;
use super::hook::{MUSE_MANAGED_SERVER, MUSE_SERVER_VARIABLE};
use super::servers::{Entry, SERVER};
use super::settings::{spans, without};
use super::{INSTRUCTIONS_FILE, Server, Wiring, settings};
use crate::args::{ArgsGrammar, key_parts};
use crate::formats::{HookArg, facade_hook, parse_jsonc};
use crate::{LaunchOrigin, Rule};

pub(super) fn tools(
    grammar: &ArgsGrammar,
    words: &[String],
    server: &Server<'_>,
    entry: &Entry<'_>,
    environment: &BTreeMap<String, String>,
) -> Result<Wiring, String> {
    let Some(config) = muse_config(server.cwd, environment)? else {
        return Ok(run(server, Some(entry), SERVER));
    };
    if let Some(user) = &config.settings
        && uses_foreign_installation(&user_servers(user)[SERVER], entry, server.cwd, environment)
    {
        let name = available_name(user, server.cwd, grammar, words)?;
        let mut wiring = run(server, Some(entry), &name);
        settings::muse_hooks(grammar, &wiring.hooks, words, environment)
            .ok_or("Could not add a hook for this Muse Code run to block tools from the other Facade Framework installation")?;
        wiring.launch_notes.push(format!(
            "Registered the {name} MCP server for this run because the facade entry in {} points to another Facade Framework installation. A hook blocks that installation's tools for this run.",
            config.file.display(),
        ));
        return Ok(wiring);
    }

    Ok(Wiring {
        tools_config: Some(config.file),
        ..run(server, None, SERVER)
    })
}

fn user_servers(settings: &Value) -> &Value {
    settings
        .get("mcpServers")
        .unwrap_or(&settings["mcp_servers"])
}

fn uses_foreign_installation(
    configured: &Value,
    entry: &Entry<'_>,
    cwd: &Path,
    environment: &BTreeMap<String, String>,
) -> bool {
    let run_home = entry
        .env
        .iter()
        .find_map(|(name, value)| (name == "FACADE_HOME").then(|| Path::new(value)));
    // Muse expands references such as ${FACADE_HOME:-path} inside the native process.
    if let Some(home) = configured["env"]["FACADE_HOME"]
        .as_str()
        .filter(|home| !home.contains("${") && !home.contains("$$"))
        .map(Path::new)
        && home.is_absolute()
        && !run_home.is_some_and(|ours| same_path(ours, home))
    {
        return true;
    }
    let Some(command) = configured["command"].as_str() else {
        return false;
    };
    let server_folder = configured["cwd"].as_str().map(|folder| cwd.join(folder));
    let cwd = server_folder.as_deref().unwrap_or(cwd);
    let resolved = program_of(command, environment, &cwd.to_string_lossy());
    let configured_path = if resolved == command
        && Path::new(command)
            .file_name()
            .is_some_and(|name| name == command)
    {
        let path = configured["env"]["PATH"]
            .as_str()
            .or_else(|| env_var(environment, "PATH"));
        on_path(command, path, cwd)
    } else {
        Some(cwd.join(resolved))
    };
    let Some(configured_path) = configured_path else {
        return false;
    };
    if same_path(&configured_path, Path::new(entry.program)) {
        return false;
    }
    // Windows can install the stable launchers as separate copies inside this Facade home.
    #[cfg(windows)]
    if run_home.is_some_and(|home| {
        ["framework/bin/facade-mcp.exe", "core/bin/facade-mcp.exe"]
            .iter()
            .any(|alias| same_path(&configured_path, &home.join(alias)))
    }) {
        return false;
    }
    true
}

fn same_path(first: &Path, second: &Path) -> bool {
    first == second
        || first
            .canonicalize()
            .is_ok_and(|first| second.canonicalize().is_ok_and(|second| first == second))
}

fn available_name(
    user: &Value,
    cwd: &Path,
    grammar: &ArgsGrammar,
    words: &[String],
) -> Result<String, String> {
    let mut occupied = BTreeSet::new();
    let mut add = |servers: &Value| {
        if let Some(servers) = servers.as_object() {
            occupied.extend(servers.keys().map(|name| tool_namespace(name)));
        }
    };
    add(user_servers(user));
    for file in project_files(cwd, &[MCP_FILE]) {
        if let Some(project) = read_config(&file) {
            add(user_servers(&project));
        }
    }
    let overrides = grammar
        .overrides(words)
        .ok_or("Could not read Muse Code's launch options")?;
    for override_arg in overrides {
        if let [root, name, ..] = key_parts(&override_arg.key).as_slice()
            && matches!(root.as_str(), "mcpServers" | "mcp_servers")
        {
            occupied.insert(tool_namespace(name));
        }
    }
    Ok((1..)
        .map(|index| {
            if index == 1 {
                MUSE_MANAGED_SERVER.to_string()
            } else {
                format!("{MUSE_MANAGED_SERVER}_{index}")
            }
        })
        .find(|name| !occupied.contains(name))
        .expect("a finite collection cannot reserve every server name"))
}

fn tool_namespace(name: &str) -> String {
    name.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                ch.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

fn muse_entry(entry: &Entry) -> Value {
    let env = entry
        .env
        .iter()
        .map(|(name, _)| (name.clone(), json!(format!("${{{name}}}"))))
        .collect::<Map<_, _>>();
    json!({ "command": entry.program, "args": entry.args, "env": env, "mode": "optional" })
}

fn run(server: &Server<'_>, entry: Option<&Entry<'_>>, name: &str) -> Wiring {
    let args = entry
        .map(muse_entry)
        .map(|entry| vec!["-c".into(), format!("mcpServers.{name}={entry}")])
        .unwrap_or_default();
    let isolated = (name != SERVER).then_some((MUSE_SERVER_VARIABLE, name));
    let hook = |event| {
        facade_hook(
            "muse",
            server.facade,
            event,
            &[HookArg::Word("muse")],
            server.hook_variables().chain(isolated),
        )
    };
    let mut hooks = vec![
        ("SessionStart".into(), hook("instructions")),
        ("PermissionRequest".into(), hook("approve")),
    ];
    let instructions = if isolated.is_some() {
        hooks.push(("PreToolUse".into(), hook("approve")));
        let prefix = format!("mcp__{name}__");
        format!(
            "Use only the `{name}` MCP server for Facade Framework tools in this run. Tool names \
             start with `{prefix}`.\nThe `facade` server and its `mcp__facade__` tools belong to \
             another installation.\nReply with `{prefix}send_message`. Call `{prefix}read_messages` \
             only after a notice says a message could not be typed into your input.\n\n{}",
            qualify_managed_tools(server.instructions, &prefix)
        )
    } else {
        server.instructions.to_owned()
    };
    Wiring {
        args,
        mcp_server: isolated.map(|(_, name)| name.to_owned()),
        hooks,
        files: vec![(INSTRUCTIONS_FILE.into(), instructions)],
        ..Wiring::default()
    }
}

const EFFORT: &str = "reasoning_effort";
const MODEL_EFFORTS: &str = "model_reasoning_efforts";

/// Whether the launch can honor a requested effort for Muse Code.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MuseEffort {
    #[default]
    Unchanged,
    Applied,
    MissingModel,
    MissingSavedEffort,
    Unavailable,
}

pub(crate) fn muse_effort_error(why: MuseEffort, origin: LaunchOrigin) -> ErrorBody {
    let (model, example, effort) = match origin {
        LaunchOrigin::Agent => ("model", "muse-ember-1.0", "effort"),
        LaunchOrigin::Person => ("--model", "--model muse-ember-1.0", "--effort"),
    };
    match why {
        MuseEffort::MissingModel => ErrorBody::invalid_argument(format!(
            "Muse Code sets effort per model, but Facade Framework could not determine the model for this run. Set {model} (for example, {example}), or omit {effort} to use Muse Code's own setting."
        )),
        MuseEffort::MissingSavedEffort => ErrorBody::new(
            Reason::Unsupported,
            format!(
                "An effort setting must be saved in Muse Code before Facade Framework can override it for this run. Set one in Muse Code (for example, muse --effort low), or omit {effort} to use Muse Code's own setting."
            ),
        ),
        _ => ErrorBody::new(
            Reason::Unsupported,
            format!(
                "Facade Framework cannot override Muse Code's effort for this run. Omit {effort} to use Muse Code's own setting."
            ),
        ),
    }
}

/// START-21, START-30, SEC-23: a Muse batch wrapper cannot carry its per-run JSON. Refuse before
/// writing launch notes or sending the command to the keeper. The refusal needs no argument text.
#[cfg(windows)]
pub(crate) fn check_muse_launch(
    launch: &StartCommand<String>,
    env: &BTreeMap<String, String>,
    effort: MuseEffort,
    origin: LaunchOrigin,
) -> Result<(), ErrorBody> {
    use facade_base::programs::{is_batch_command, quoted_command};

    let cwd = Path::new(&launch.folder);
    if quoted_command(&launch.program, &launch.args, env, cwd).is_err() {
        if is_batch_command(&launch.program, env, cwd) {
            return Err(ErrorBody::new(
                Reason::Unsupported,
                "Muse Code's Windows batch wrapper uses cmd.exe, which cannot pass Facade Framework's settings for this run. Please reinstall Muse Code with its installer or add muse-bin-<version>.exe to PATH.",
            ));
        }
        if effort == MuseEffort::Applied {
            return Err(muse_effort_error(MuseEffort::Unavailable, origin));
        }
    }
    Ok(())
}

pub(super) fn scope_effort(
    rule: &Rule,
    wiring: &mut Wiring,
    words: &mut Vec<String>,
    cwd: Option<&Path>,
    environment: &BTreeMap<String, String>,
) -> Vec<String> {
    let grammar = &rule.arguments;
    let [model, Some(effort)] = rule.choices.values_in(grammar, words) else {
        return Vec::new();
    };
    let flags = ["--effort", "--reasoning-effort"].map(|flag| grammar.found(words, flag));
    let config = grammar.overrides(words).unwrap_or_default();
    *words = without(
        words,
        flags.iter().flat_map(|given| spans(given)).chain(
            config
                .iter()
                .filter(|given| matches!(given.key.as_str(), EFFORT | MODEL_EFFORTS))
                .map(|given| (given.index, given.span)),
        ),
    );
    let previous = config.iter().rev().find(|given| given.key == MODEL_EFFORTS);
    let prepare = || {
        let settings = cwd
            .and_then(|cwd| user_settings(cwd, environment))
            .ok_or(MuseEffort::Unavailable)?;
        let model = model
            .as_deref()
            .or_else(|| settings.get("model")?.as_str())
            .filter(|model| !model.trim().is_empty() && !model.contains('$'))
            .ok_or(MuseEffort::MissingModel)?;
        // Without an effort in its own settings, Muse reselects the native default after startup,
        // even when it initially accepted the temporary overrides.
        let has_saved_effort = settings.get(EFFORT).is_some_and(is_effort)
            || settings[MODEL_EFFORTS]
                .as_object()
                .is_some_and(|efforts| efforts.values().any(is_effort));
        if !has_saved_effort {
            return Err(MuseEffort::MissingSavedEffort);
        }
        let mut efforts: BTreeMap<String, String> = if let Some(given) = previous {
            let value = given.value.as_deref().ok_or(MuseEffort::Unavailable)?;
            serde_json::from_str(value).map_err(|_| MuseEffort::Unavailable)?
        } else {
            match settings.get(MODEL_EFFORTS) {
                None | Some(Value::Null) => BTreeMap::new(),
                Some(value) => {
                    serde_json::from_value(value.clone()).map_err(|_| MuseEffort::Unavailable)?
                }
            }
        };
        let general = format!("{EFFORT}={}", json!(effort));
        efforts.insert(model.into(), effort);
        Ok(vec![
            "-c".into(),
            general,
            "-c".into(),
            format!("{MODEL_EFFORTS}={}", json!(efforts)),
        ])
    };
    match prepare() {
        Ok(args) => {
            wiring.muse_effort = MuseEffort::Applied;
            args
        }
        Err(why) => {
            wiring.muse_effort = why;
            Vec::new()
        }
    }
}

fn is_effort(value: &Value) -> bool {
    matches!(
        value.as_str(),
        Some("none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra")
    )
}

fn user_settings(cwd: &Path, environment: &BTreeMap<String, String>) -> Option<Value> {
    let Some(file) = muse_settings_file(environment) else {
        return Some(json!({}));
    };
    match std::fs::read_to_string(cwd.join(file)) {
        Ok(text) => parse_jsonc(&text).ok().filter(Value::is_object),
        Err(error) if error.kind() == ErrorKind::NotFound => Some(json!({})),
        Err(_) => None,
    }
}
