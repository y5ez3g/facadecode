//! Builds command-line overrides for Codex's MCP server, session hook and unattended launch
//! settings. Codex takes its other options as they are given. If Codex's merged configuration
//! disables the `facade` server or the driver cannot identify it as a Facade Framework server, the
//! launch continues without Facade Framework tools.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use facade_base::files::real_path;
use facade_base::model::error::ErrorBody;
use facade_base::programs::{encoded_powershell, powershell_word, program_name, shell_word};
use facade_base::system::{SYSTEM, System, env_var, home_folder_in};
use facade_kernel::interface::arguments::{ArgsGrammar, Written, without_spans};
use facade_kernel::interface::config::toml_string;
use facade_kernel::interface::launch::{Launch, LaunchPlan, Run, Setting};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, Relay, SERVER};
use serde_json::json;
use sha2::{Digest, Sha256};

use super::Driver;

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        let tools = plan.give_tools(run, |relay| match refusal(run) {
            Some(reason) => Err(reason),
            None => Ok(server_overrides(&relay)),
        });
        plan.args.tools = tools.unwrap_or_default();
        let grammar = run.profile().arguments();
        if let Some(file) = run.session_file
            && let hook = session_hook(run, &file.to_string_lossy())
            && let Some((args, words)) = hooks(grammar, &plan.args.words, &hook, SYSTEM)
        {
            plan.args.report = args;
            plan.args.words = words;
            plan.captures = true;
        }
        if run.unattended {
            plan.args.late = unattended_overrides(run);
        }
        Ok(())
    }

    fn setting(&self, option: &str, value: Option<&str>) -> Option<Setting> {
        let text = value.filter(|_| CONFIG.contains(&option))?;
        let (key, value) = key_and_value(text);
        match key {
            "" => None,
            "model" => Some(Setting::Model(value.and_then(config_string))),
            "model_reasoning_effort" => Some(Setting::Effort(value.and_then(config_string))),
            _ => (MANAGED.iter().any(|own| same_or_nested(own, key)))
                .then(|| Setting::Managed(key.to_owned())),
        }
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

/// Options for overriding Codex settings, as in `-c key=value`.
const CONFIG: [&str; 2] = ["-c", "--config"];

/// The configuration keys that Facade Framework sets for a run.
const MANAGED: [&str; 8] = [
    "check_for_update_on_startup",
    "projects",
    "mcp_servers.facade",
    "mcp_optional_startup_grace_ms",
    "approval_policy",
    "sandbox_mode",
    "model",
    "model_reasoning_effort",
];

/// The replacement for each model Codex retires. Unattended runs with YOLO on accept these
/// replacements automatically.
const MIGRATIONS: &str = "notice.model_migrations={ \"gpt-5.6-sol\" = \"gpt-6-sol\", \
                          \"gpt-5.6-terra\" = \"gpt-6-sol\", \"gpt-5.6-luna\" = \"gpt-6-luna\", \
                          \"gpt-5.5\" = \"gpt-6-sol\" }";

/// Returns overrides that skip the update check for unattended launches. With YOLO on, they also
/// mark the folder as trusted and accept model migrations.
fn unattended_overrides(run: &Run) -> Vec<String> {
    let mut overrides = vec!["check_for_update_on_startup=false".to_owned()];
    if run.yolo {
        let folder = real_path(run.cwd).unwrap_or_else(|_| run.cwd.to_owned());
        let folder = toml_string(&folder_key(&folder.to_string_lossy()));
        overrides.push(format!(
            "projects={{ {folder} = {{ trust_level = \"trusted\" }} }}"
        ));
        overrides.push(MIGRATIONS.to_owned());
    }
    let flagged = overrides.into_iter().flat_map(|text| ["-c".into(), text]);
    flagged.collect()
}

/// Returns the key Codex uses for `folder` in `projects`. On Windows, it converts ASCII letters to
/// lowercase.
fn folder_key(folder: &str) -> String {
    match SYSTEM {
        System::Windows => folder.to_ascii_lowercase(),
        System::Unix => folder.to_owned(),
    }
}

/// A Codex `-c key=value` override, including its argument index and the number of arguments it
/// spans.
struct Override {
    index: usize,
    span: usize,
    key: String,
    value: Option<String>,
}

/// Returns configuration overrides in the order they appear in `words`. Accepts all forms Codex
/// recognizes, including `-chooks=` and `--config=hooks=`, and skips other options' values. Returns
/// `None` if an override lacks an argument, as with a trailing `-c`.
fn overrides(grammar: &ArgsGrammar, words: &[String]) -> Option<Vec<Override>> {
    let given = grammar
        .options(words)
        .filter(|option| option.written != Written::Run && CONFIG.contains(&option.name.as_str()));
    let read = given.map(|option| {
        let text = option.value?;
        let (key, value) = key_and_value(&text);
        Some(Override {
            index: option.index,
            span: option.span,
            key: key.to_owned(),
            value: value.map(str::to_owned),
        })
    });
    read.collect()
}

/// Splits an override at the first `=`. Returns the trimmed key and the value, if any.
fn key_and_value(text: &str) -> (&str, Option<&str>) {
    match text.split_once('=') {
        Some((key, value)) => (key.trim(), Some(value)),
        None => (text.trim(), None),
    }
}

/// Whether keys `a` and `b` are the same or one lies below the other, so setting either sets the
/// other.
fn same_or_nested(a: &str, b: &str) -> bool {
    let (a, b) = (key_parts(a), key_parts(b));
    a.iter().zip(&b).all(|(left, right)| left == right)
}

/// The parts of a configuration key: `mcp_servers."a.b".command` is `mcp_servers`, `a.b`,
/// `command`.
fn key_parts(key: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut part = String::new();
    let mut quote = None;
    for char in key.chars() {
        match quote {
            Some(open) if char == open => quote = None,
            Some(_) => part.push(char),
            None if char == '"' || char == '\'' => quote = Some(char),
            None if char == '.' => parts.push(std::mem::take(&mut part).trim().to_owned()),
            None => part.push(char),
        }
    }
    parts.push(part.trim().to_owned());
    parts
}

/// Returns the string Codex reads from an override's `value`. Codex accepts a TOML string or a
/// plain word that would need quotes in TOML.
fn config_string(value: &str) -> Option<String> {
    match toml::from_str::<toml::Table>(&format!("value={value}")) {
        Ok(table) => table.get("value")?.as_str().map(str::to_owned),
        Err(_) => {
            let word = value.trim();
            let plain = |c: char| c.is_ascii_alphanumeric() || "_.:/@+-".contains(c);
            word.chars().all(plain).then(|| word.to_owned())
        }
    }
}

/// `-c` overrides with the server, its tools approved in advance, and a 10-second server startup
/// grace period for the first model request.
fn server_overrides(relay: &Relay) -> Vec<String> {
    let credential = toml_string(relay.credential);
    let args = format!("[{},{credential}]", toml_string(RUN_CREDENTIAL_ARG));
    let env = format!("{{\"FACADE_HOME\"={}}}", toml_string(relay.home));
    let table = [
        ("command", toml_string(relay.program)),
        ("args", args),
        ("env", env),
        ("startup_timeout_sec", "30".into()),
        // The timeout in seconds exceeds the time limit for any Facade Framework tool call.
        ("tool_timeout_sec", "3660".into()),
        ("default_tools_approval_mode", "\"approve\"".into()),
    ];
    table
        .into_iter()
        .map(|(key, value)| format!("mcp_servers.{SERVER}.{key}={value}"))
        .chain(["mcp_optional_startup_grace_ms=10000".to_string()])
        .flat_map(|value| ["-c".to_string(), value])
        .collect()
}

/// Codex reads `-c hooks=...` and `-c hooks.<key>=...` overrides into one layer, and trusts a hook
/// in it only where the layer's `state` holds the SHA-256 of the hook's definition at its group's
/// place. The person's hook overrides are merged into one `hooks` table with Facade Framework's group added
/// last to `SessionStart`, and its trust recorded, so every other hook keeps its own. Gives the
/// arguments, and the words that are left.
fn hooks(
    grammar: &ArgsGrammar,
    words: &[String],
    hook: &str,
    system: System,
) -> Option<(Vec<String>, Vec<String>)> {
    let mut hooks = toml::Table::new();
    let mut taken = Vec::new();
    let overrides = overrides(grammar, words)?.into_iter();
    for given in overrides.filter(|given| given.key == "hooks" || given.key.starts_with("hooks.")) {
        let parsed: toml::Table =
            toml::from_str(&format!("value={}", given.value.as_deref()?)).ok()?;
        let value = parsed.get("value")?.clone();
        match given.key.strip_prefix("hooks.") {
            Some(path) => set_path(&mut hooks, path, value)?,
            None => hooks = value.as_table()?.clone(),
        }
        taken.push((given.index, given.span));
    }
    let mut groups = match hooks.remove("SessionStart") {
        Some(toml::Value::Array(groups)) => groups,
        Some(_) => return None,
        None => Vec::new(),
    };
    let mut state = match hooks.remove("state") {
        Some(toml::Value::Table(state)) => state,
        _ => toml::Table::new(),
    };
    // Codex hashes the definition as it reads it, in this form.
    let definition = json!({
        "event_name": "session_start",
        "hooks": [{ "async": false, "command": hook, "timeout": 5, "type": "command" }],
    });
    let digest = Sha256::digest(definition.to_string().as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let mut trust = toml::Table::new();
    trust.insert("enabled".into(), toml::Value::Boolean(true));
    trust.insert(
        "trusted_hash".into(),
        toml::Value::String(format!("sha256:{hex}")),
    );
    // Codex uses a synthetic path rooted at a literal C:\ on Windows, whatever the run's drive.
    let source = match system {
        System::Unix => "/<session-flags>/config.toml",
        System::Windows => r"C:\<session-flags>\config.toml",
    };
    let place = format!("{source}:session_start:{}:0", groups.len());
    state.insert(place, toml::Value::Table(trust));
    let mut ours = toml::Table::new();
    ours.insert("type".into(), "command".into());
    ours.insert("command".into(), hook.into());
    ours.insert("timeout".into(), toml::Value::Integer(5));
    let mut group = toml::Table::new();
    group.insert(
        "hooks".into(),
        toml::Value::Array(vec![toml::Value::Table(ours)]),
    );
    groups.push(group.into());
    hooks.insert("SessionStart".into(), groups.into());
    hooks.insert("state".into(), state.into());
    let inline = inline_toml(&hooks.into())?;
    Some((
        vec!["-c".into(), format!("hooks={inline}")],
        without_spans(words, taken.iter().copied()),
    ))
}

/// Sets `value` at a dotted `path` in `table`, replacing anything on the way that is not a table.
/// None for a path with quotes or an empty key, which Facade Framework does not read.
fn set_path(table: &mut toml::Table, path: &str, value: toml::Value) -> Option<()> {
    let keys: Vec<&str> = path.split('.').map(str::trim).collect();
    if keys
        .iter()
        .any(|key| key.is_empty() || key.contains(['"', '\'']))
    {
        return None;
    }
    let (last, parents) = keys.split_last()?;
    let mut at = table;
    for key in parents {
        let next = at.entry(*key).or_insert_with(|| toml::Table::new().into());
        if !next.is_table() {
            *next = toml::Table::new().into();
        }
        at = next.as_table_mut()?;
    }
    at.insert(last.to_string(), value);
    Some(())
}

/// Codex merges a named MCP table field by field, layer over layer: its configuration, the
/// selected profile, then each `.codex/config.toml` from the project's root down to the folder it
/// starts in, where the project is trusted. Its project root is the nearest Git checkout.
fn refusal(run: &Run) -> Option<String> {
    let (cwd, environment) = (run.cwd, run.env);
    let folder = env_var(environment, "CODEX_HOME")
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(home_folder_in(environment)?.join(".codex")))?;
    let options = run.profile().arguments().options(run.words);
    let profile = options
        .filter(|option| matches!(option.name.as_str(), "--profile" | "-p"))
        .last()
        .and_then(|option| {
            let name = option.value?;
            (Path::new(&name).file_name()? == OsStr::new(&name))
                .then(|| folder.join(format!("{name}.config.toml")))
        });
    let resolved_home = real_path(&folder).ok();
    let base_file = folder.join("config.toml");
    let configs: Vec<_> = std::iter::once(base_file.clone())
        .chain(profile)
        .filter_map(|file| Some((read_config(&file)?, file)))
        .collect();
    let root = cwd.ancestors().find(|dir| git_checkout(dir)).unwrap_or(cwd);
    // The run trusts its startup folder itself; else a folder's own entry decides, then the root's.
    let trust = |dir: &Path| {
        if run.yolo && run.unattended && dir == cwd {
            return Some("trusted");
        }
        real_path(dir)
            .ok()
            .as_deref()
            .into_iter()
            .chain([dir])
            .find_map(|path| {
                let key = folder_key(&path.to_string_lossy());
                configs.iter().rev().find_map(|(config, _)| {
                    let projects = config.get("projects")?.as_table()?;
                    let project = projects.get(&key).or_else(|| {
                        projects
                            .iter()
                            .find_map(|(name, entry)| (folder_key(name) == key).then_some(entry))
                    })?;
                    project.get("trust_level")?.as_str()
                })
            })
    };
    let root_trust = trust(root);
    let mut projects = Vec::new();
    for dir in cwd.ancestors().take_while(|dir| dir.starts_with(root)) {
        if trust(dir).or(root_trust) != Some("trusted") {
            continue;
        }
        let dot_codex = dir.join(".codex");
        if dot_codex == folder
            || resolved_home
                .as_ref()
                .is_some_and(|home| real_path(&dot_codex).is_ok_and(|path| &path == home))
        {
            continue;
        }
        let file = dot_codex.join("config.toml");
        if let Some(config) = read_config(&file) {
            projects.push((config, file));
        }
    }
    let user_layers = configs.iter();
    let project_layers = projects.iter().rev();
    let layers = user_layers
        .chain(project_layers)
        .map(|(config, file)| (config, file.as_path()));
    refusal_in(&base_file, layers)
}

/// Reads one layer of Codex's configuration. Returns `None` if the file is missing, unreadable or
/// invalid TOML.
fn read_config(file: &Path) -> Option<toml::Table> {
    std::fs::read_to_string(file).ok()?.parse().ok()
}

/// Why the server that `layers` merge into is not Facade's, or is turned off.
fn refusal_in<'a>(
    base_file: &Path,
    layers: impl Iterator<Item = (&'a toml::Table, &'a Path)>,
) -> Option<String> {
    let mut source = None;
    let mut fields = None::<BTreeMap<_, _>>;
    for (config, file) in layers {
        let Some(servers) = config.get("mcp_servers") else {
            continue;
        };
        let Some(servers) = servers.as_table() else {
            source = None;
            fields = None;
            continue;
        };
        let Some(entry) = servers.get(SERVER) else {
            continue;
        };
        let Some(table) = entry.as_table() else {
            source = Some(file);
            fields = None;
            continue;
        };
        if fields.is_none() {
            source = Some(file);
        }
        // An upper command or enabled flag replaces that field. An omitted URL stays in effect.
        fields.get_or_insert_with(BTreeMap::new).extend(
            table
                .iter()
                .map(|(key, value)| (key.as_str(), (file, value))),
        );
    }
    let source = source?;
    let Some(fields) = fields else {
        return Some(foreign_server(source));
    };
    let foreign = fields.get("url").or_else(|| {
        fields
            .get("command")
            .filter(|(_, value)| !value.as_str().is_some_and(is_relay))
    });
    if let Some((file, _)) = foreign {
        return Some(foreign_server(file));
    }
    if source == base_file && !fields.contains_key("command") {
        return Some(foreign_server(source));
    }
    fields
        .get("enabled")
        .filter(|(_, value)| value.as_bool() == Some(false))
        .map(|(file, _)| {
            format!(
                "{} disables the {SERVER} server. {LEFT_AS_IT_IS}",
                file.display()
            )
        })
}

/// Whether the file name of `program` identifies it as Facade Framework's relay.
fn is_relay(program: &str) -> bool {
    program_name(Path::new(program)) == "facade-mcp"
}

/// Explains why Facade Framework leaves the `facade` server in `file` unchanged and provides no
/// tools for this run.
fn foreign_server(file: &Path) -> String {
    format!(
        "{} defines a {SERVER} server that does not belong to Facade Framework. {LEFT_AS_IT_IS}",
        file.display()
    )
}

/// What every refusal of a server of the person's own ends with.
const LEFT_AS_IT_IS: &str =
    "The configuration was left unchanged. Facade Framework tools are unavailable for this run";

/// Whether `dir` holds a Git checkout: a `.git` folder with its `HEAD`, or a linked worktree's
/// `.git` file.
fn git_checkout(dir: &Path) -> bool {
    let git = dir.join(".git");
    if git.is_dir() {
        git.join("HEAD").exists()
    } else {
        git.exists()
    }
}

/// `value` as one inline TOML value. None for a date or time, which Facade Framework does not carry
/// over.
fn inline_toml(value: &toml::Value) -> Option<String> {
    let text = match value {
        toml::Value::String(text) => toml_string(text),
        toml::Value::Integer(number) => number.to_string(),
        toml::Value::Float(number) if number.is_nan() => "nan".into(),
        toml::Value::Float(number) => format!("{number:?}"),
        toml::Value::Boolean(flag) => flag.to_string(),
        toml::Value::Datetime(_) => return None,
        toml::Value::Array(items) => {
            let items: Vec<String> = items.iter().map(inline_toml).collect::<Option<_>>()?;
            format!("[{}]", items.join(","))
        }
        toml::Value::Table(table) => {
            let entries: Vec<String> = table
                .iter()
                .map(|(key, item)| Some(format!("{}={}", toml_string(key), inline_toml(item)?)))
                .collect::<Option<_>>()?;
            format!("{{{}}}", entries.join(","))
        }
    };
    Some(text)
}

#[cfg(test)]
mod tests {
    use facade_base::texts::instructions::{Creator, ManagedRun, for_connection, for_managed};
    use facade_kernel::interface::environment::RunVariables;
    use facade_kernel::interface::launch::{CommandLine, GivenTools};
    use facade_kernel::interface::tools::ProjectEntries;

    use super::*;
    use crate::test_support::{
        ID, OwnServer, PERSON, RUN_TOKEN, SessionReport, adds_to_environment, built_in,
        built_in as rule, by_system, choice_args, chosen, describes, facade_server, given_tools,
        hook, hooks_word, launch, launch_in, noted_values, refused, report, reports_its_session,
        resume, resumes_the_recorded_session, scratch, start, starts_with_report, words, write,
        yolo_adds,
    };

    /// MCP-2. Before loading the tools, Codex shows only the first line of the server's
    /// instructions, up to 250 characters. The line fits even with Codex's prefix on the tool name.
    #[test]
    fn the_first_line_of_the_instructions_fits_in_what_codex_shows() {
        let run = ManagedRun {
            folder: "/work",
            machine: "devbox",
            creator: Some(Creator::CommandLine),
            yolo: true,
        };
        let managed = for_managed("a3@devbox", &run);
        let managed = managed.replace("send_message", "mcp__facade__send_message");
        let first = managed.lines().next().unwrap();
        assert!(
            first.contains("mcp__facade__send_message(to=<address>, reply_to=its message number)")
        );
        assert!(first.ends_with("After sending, end your turn."));
        let guest = for_connection();
        for line in [first, guest.lines().next().unwrap()] {
            assert!(line.chars().count() <= 250, "{line}");
        }
    }

    /// On Windows, Codex uses lowercase folder names as keys in `projects`.
    #[test]
    fn a_folder_s_key_is_in_lowercase_on_windows() {
        let folder = r"C:\Work\App";
        assert_eq!(folder_key(folder), by_system(folder, r"c:\work\app"));
    }

    /// START-18. The tools are part of its start.
    #[test]
    fn a_start_is_given_the_tools() {
        let tools = given_tools("codex");
        assert!(tools.given(), "{tools:?}");
    }

    /// START-16. The TOML override sets up a `SessionStart` hook to report the run's session.
    #[test]
    fn start_16_a_start_reports_its_session() {
        reports_its_session("codex", |launch| {
            let hooks = hooks_word(launch).and_then(|word| word.parse::<toml::Table>().ok());
            hooks.is_some_and(|table| starts_with_report(&json!(table)["hooks"], "codex"))
        });
    }

    #[test]
    fn the_hook_trust_names_its_session_flags_layer_on_each_system() {
        let codex = crate::catalog().get("codex").unwrap().unwrap();
        for (system, key) in [
            (
                System::Unix,
                "/<session-flags>/config.toml:session_start:0:0",
            ),
            (
                System::Windows,
                r"C:\<session-flags>\config.toml:session_start:0:0",
            ),
        ] {
            let (args, _) = hooks(
                codex.profile().arguments(),
                &[],
                "facade hook session-start session",
                system,
            )
            .unwrap();
            let parsed: toml::Table = toml::from_str(&args[1]).unwrap();
            let state = parsed["hooks"]["state"].as_table().unwrap();
            assert_eq!(state.keys().map(String::as_str).collect::<Vec<_>>(), [key]);
            assert_eq!(state[key]["enabled"].as_bool(), Some(true));
        }
    }

    /// Codex's own hash of a hook definition, written out by hand.
    fn trusted(hook: &str) -> String {
        let definition = format!(
            r#"{{"event_name":"session_start","hooks":[{{"async":false,"command":{},"timeout":5,"type":"command"}}]}}"#,
            json!(hook)
        );
        format!(
            "sha256:{}",
            Sha256::digest(definition.as_bytes())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        )
    }

    fn codex_table(launch: &CommandLine) -> toml::Table {
        let at = launch
            .command
            .iter()
            .position(|word| word.starts_with("hooks="))
            .expect("a hooks override");
        assert_eq!(launch.command[at - 1], "-c");
        toml::from_str::<toml::Table>(&launch.command[at].replacen("hooks=", "hooks = ", 1))
            .unwrap()["hooks"]
            .as_table()
            .unwrap()
            .clone()
    }

    #[test]
    fn codex_trusts_its_session_start_hook_by_the_hash_at_its_group_s_place() {
        let launch = start(
            rule("codex"),
            &words(&["--model", "gpt-6"]),
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        );
        assert_eq!(launch.command[..2], words(&["codex", "--no-daemon"]));
        assert_eq!(launch.command[4..], words(&["--model", "gpt-6"]));
        let hooks = codex_table(&launch);
        assert_eq!(
            hooks.keys().collect::<Vec<_>>(),
            ["SessionStart", "state"],
            "only a session-start hook is added"
        );
        let group = &hooks["SessionStart"].as_array().unwrap()[0]["hooks"][0];
        assert_eq!(
            (
                group["command"].as_str(),
                group["timeout"].as_integer(),
                group["type"].as_str()
            ),
            (Some(hook("codex").as_str()), Some(5), Some("command"))
        );
        let key = by_system(
            "/<session-flags>/config.toml:session_start:0:0",
            r"C:\<session-flags>\config.toml:session_start:0:0",
        );
        let trust = &hooks["state"][&key];
        assert_eq!(
            (trust["enabled"].as_bool(), trust["trusted_hash"].as_str()),
            (Some(true), Some(trusted(&hook("codex")).as_str()))
        );
    }

    #[test]
    fn codex_merges_the_person_s_hook_overrides_and_keeps_every_other_word_in_order() {
        let given = words(&[
            "-c",
            "hooks.SessionStart=[{hooks=[{type=\"command\",command=\"mine\"}]}]",
            "--model",
            "gpt-6",
            "--config=hooks.Stop=[{hooks=[{type=\"command\",command=\"stop\"}]}]",
            "-chooks.state.\"x\"=1",
            "-c",
            "model_reasoning_effort=\"high\"",
            "--",
            "-c",
            "hooks={}",
        ]);
        let launch = start(
            rule("codex"),
            &given,
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        );
        assert!(
            !launch.captures,
            "a quoted key is not read, so nothing is taken"
        );
        assert_eq!(launch.command[2..], given[..]);
        let given: Vec<String> = given
            .into_iter()
            .filter(|word| !word.contains("\"x\""))
            .collect();
        let launch = start(
            rule("codex"),
            &given,
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        );
        assert!(launch.captures);
        assert_eq!(
            launch.command[4..],
            words(&[
                "--model",
                "gpt-6",
                "-c",
                "model_reasoning_effort=\"high\"",
                "--",
                "-c",
                "hooks={}"
            ])
        );
        let hooks = codex_table(&launch);
        let groups = hooks["SessionStart"].as_array().unwrap();
        assert_eq!(
            groups[0]["hooks"][0]["command"].as_str(),
            Some("mine"),
            "the person's group stays first"
        );
        assert_eq!(
            groups[1]["hooks"][0]["command"].as_str(),
            Some(hook("codex").as_str())
        );
        assert_eq!(
            hooks["Stop"].as_array().unwrap()[0]["hooks"][0]["command"].as_str(),
            Some("stop")
        );
        let key = by_system(
            "/<session-flags>/config.toml:session_start:1:0",
            r"C:\<session-flags>\config.toml:session_start:1:0",
        );
        let trust = &hooks["state"][&key];
        assert_eq!(
            trust["trusted_hash"].as_str(),
            Some(trusted(&hook("codex")).as_str()),
            "Facade Framework's group is trusted at its own place"
        );
        assert!(
            hooks["state"]
                .get(by_system(
                    "/<session-flags>/config.toml:session_start:0:0",
                    r"C:\<session-flags>\config.toml:session_start:0:0",
                ))
                .is_none(),
            "the person's group is not trusted by Facade Framework"
        );
    }

    #[test]
    fn codex_hook_settings_facade_cannot_read_start_unchanged_without_a_hook() {
        for given in [
            words(&["-c", "hooks=[1]"]),
            words(&["-c", "hooks.SessionStart={a=1}"]),
            words(&["-c", "hooks.SessionStart=[{"]),
            words(&["-c", "hooks"]),
            words(&["-c", "hooks.at=1979-05-27T07:32:00Z"]),
            words(&["-c"]),
        ] {
            let launch = start(
                rule("codex"),
                &given,
                Some(&report()),
                None,
                &BTreeMap::new(),
                PERSON,
            );
            assert!(!launch.captures, "{given:?}");
            assert_eq!(
                launch.command[2..],
                given[..],
                "the person's words stay as they were"
            );
        }
    }

    #[test]
    fn a_hook_command_s_text_stays_one_word_and_one_toml_string() {
        assert_eq!(shell_word("/a b/it's"), "'/a b/it'\\''s'");
        let report = SessionReport {
            facade: "/x\\\"y\n\u{1}",
            file: Path::new("/s"),
            cwd: Path::new("/"),
        };
        // This path exercises quoting for POSIX hooks.
        if SYSTEM == System::Windows {
            return;
        }
        let hooks = codex_table(&start(
            rule("codex"),
            &[],
            Some(&report),
            None,
            &BTreeMap::new(),
            PERSON,
        ));
        assert_eq!(
            hooks["SessionStart"][0]["hooks"][0]["command"].as_str(),
            Some(
                format!(
                    "{} hook session-start '/s' --cli codex --home '/home/.facade'",
                    shell_word(report.facade)
                )
                .as_str()
            )
        );
        assert_eq!(
            inline_toml(&toml::Value::Float(1.0)).unwrap(),
            "1.0",
            "a float stays a float"
        );
    }

    #[test]
    fn codex_gets_overrides_with_its_tools_approved_and_a_longer_wait_for_the_server() {
        let launch = launch("codex", &["fix it"], &[]);
        let overrides: Vec<&str> = launch
            .command
            .iter()
            .enumerate()
            .filter(|(at, _)| *at > 0 && launch.command[at - 1] == "-c")
            .map(|(_, word)| word.as_str())
            .collect();
        assert!(
            overrides.contains(&r#"mcp_servers.facade.command="/opt/facade-mcp""#),
            "{overrides:?}"
        );
        assert!(
            overrides.contains(&r#"mcp_servers.facade.env={"FACADE_HOME"="/home/.facade"}"#),
            "{overrides:?}"
        );
        let relay_args =
            format!(r#"mcp_servers.facade.args=["{RUN_CREDENTIAL_ARG}","{RUN_TOKEN}"]"#);
        for wanted in [
            relay_args.as_str(),
            "mcp_servers.facade.tool_timeout_sec=3660",
            r#"mcp_servers.facade.default_tools_approval_mode="approve""#,
            "mcp_optional_startup_grace_ms=10000",
        ] {
            assert!(overrides.contains(&wanted), "{wanted} in {overrides:?}");
        }
        assert_eq!(launch.command.last().map(String::as_str), Some("fix it"));
    }

    #[test]
    fn codex_s_session_hook_only_reports_the_session() {
        let command = |launch: &CommandLine| {
            let setting = launch
                .command
                .iter()
                .find(|word| word.starts_with("hooks="))
                .cloned()
                .unwrap_or_default();
            let table: toml::Table = toml::from_str(&setting).unwrap();
            let command = &table["hooks"]["SessionStart"][0]["hooks"][0]["command"];
            command.as_str().unwrap().to_owned()
        };
        let codex = launch("codex", &["fix it"], &[]);
        let without_tools = start(
            built_in("codex"),
            &words(&["fix it"]),
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        );
        assert_eq!(command(&codex), hook("codex"));
        assert_eq!(command(&without_tools), hook("codex"));
    }

    /// An option Facade Framework sets or decides is refused in every spelling the CLI takes:
    /// alone with its value, after `=`, a short one with its value attached, an alias.
    #[test]
    fn an_option_facade_sets_or_decides_is_refused_in_every_spelling_its_cli_takes() {
        assert_eq!(refused("codex", &["--yolo"]), ["0:--yolo"]);
        assert_eq!(
            refused("codex", &["--sandbox", "read-only", "--search"]),
            ["0:--sandbox"]
        );
        assert_eq!(refused("codex", &["--sandbox=read-only"]), ["0:--sandbox"]);
        assert_eq!(refused("codex", &["-s", "danger-full-access"]), ["0:-s"]);
        assert_eq!(refused("codex", &["-sread-only"]), ["0:-s"]);
        assert_eq!(
            refused("codex", &["-m", "gpt-5", "--model=gpt-5", "-mgpt-5"]),
            ["0:-m", "2:--model", "3:-m"]
        );
        assert_eq!(
            refused(
                "codex",
                &["--not-so-yolo", "--approve-for-me", "-C", "/elsewhere"]
            ),
            ["0:--not-so-yolo", "1:--approve-for-me", "2:-C"]
        );
    }

    /// Each option in a run of short ones is checked, up to one that takes the rest as its value.
    /// The last choice of a model among them wins, in any spelling.
    #[test]
    fn runs_of_short_options_are_read_as_their_cli_reads_them() {
        assert_eq!(refused("codex", &["-xs", "read-only"]), ["0:-s"]);
        assert!(refused("codex", &["-pwork", "-pmy-model"]).is_empty());
        let model = |args: &[&str]| built_in("codex").values_in(&words(args))[0].clone();
        let config = r#"model="gpt-config""#;
        assert_eq!(
            model(&["-mgpt-first", "-xm", "gpt-saved", "-c", config]).as_deref(),
            Some("gpt-saved")
        );
        assert_eq!(model(&["-c", config]).as_deref(), Some("gpt-config"));
    }

    /// In an entry's `args`, Facade Framework rejects overrides of keys it manages, their parent
    /// keys and any keys nested under them. This applies to all forms of `-c` and `--config`,
    /// including `-c` grouped with another short option, whether or not the key is quoted.
    /// Unrelated keys are allowed.
    #[test]
    fn a_configuration_override_of_a_key_facade_sets_is_refused() {
        assert_eq!(refused("codex", &["-c", r#"model="gpt-5""#]), ["0:model"]);
        assert_eq!(
            refused("codex", &["--config=model_reasoning_effort=high"]),
            ["0:model_reasoning_effort"]
        );
        assert_eq!(
            refused("codex", &["-csandbox_mode=read-only"]),
            ["0:sandbox_mode"]
        );
        assert_eq!(refused("codex", &["-xc", "model=x"]), ["0:model"]);
        assert_eq!(refused("codex", &["-xcmodel=x"]), ["0:model"]);
        assert_eq!(
            refused(
                "codex",
                &["-c", r#"projects."/repo".trust_level="trusted""#]
            ),
            [r#"0:projects."/repo".trust_level"#]
        );
        assert_eq!(
            refused("codex", &["-c", "mcp_servers={}"]),
            ["0:mcp_servers"]
        );
        assert_eq!(
            refused("codex", &["-c", r#"mcp_servers."facade".command="x""#]),
            [r#"0:mcp_servers."facade".command"#]
        );
        let theirs = [
            "-c",
            r#"model_provider="qwen""#,
            "-c",
            r#"mcp_servers.other.command="x""#,
            "--config",
            r#"model_providers.qwen.base_url="https://example.com""#,
        ];
        assert!(refused("codex", &theirs).is_empty());
    }

    /// An argument that is no option's value is a task, a file or a folder to the CLI, refused -
    /// the end of the options, Facade Framework's to place, and every one after it too; an option
    /// Facade Framework does not know takes the next argument as its value, and a list option
    /// every one up to the next option.
    #[test]
    fn an_argument_that_is_no_option_s_value_is_refused() {
        assert_eq!(refused("codex", &["fix the bug"]), ["0:positional"]);
        assert!(refused("codex", &["--a-later-option", "resume"]).is_empty());
        assert_eq!(refused("codex", &["--search", "resume"]), ["1:positional"]);
        assert_eq!(
            refused("codex", &["--profile", "resume", "more"]),
            ["2:positional"]
        );
        assert_eq!(
            refused("codex", &["-", "--", "--search", "x"]),
            ["0:positional", "1:--", "2:positional", "3:positional"]
        );
        assert!(refused("codex", &["--image", "a.png", "b.png"]).is_empty());
    }

    /// A refused argument is said by its place and option or key, never a value that may be a secret.
    #[test]
    fn a_refused_argument_is_said_by_its_place_never_its_value() {
        let args = words(&["-c", "model=\"sk-secret\"", "sk-positional"]);
        assert_eq!(
            built_in("codex").problems_at(&args, "clis.codex.args"),
            [
                (
                    0,
                    "clis.codex.args[0] sets model, which Facade Framework manages. Remove this \
                     argument"
                        .into()
                ),
                (
                    2,
                    "clis.codex.args[2] is not an option. Facade Framework supplies the task and \
                     working folder; args accepts only options and their values"
                        .into()
                ),
            ]
        );
    }

    /// The CLI takes a model and an effort in its own spelling (SET-12).
    #[test]
    fn a_model_and_an_effort_go_in_the_cli_s_own_spelling() {
        assert_eq!(
            choice_args("codex", Some("gpt-5"), Some("high")),
            ["--model", "gpt-5", "-c", r#"model_reasoning_effort="high""#]
        );
    }

    /// A start's own words choose a model or an effort in any spelling the CLI reads, but never
    /// inside another option's value or after the end of the options (SET-12).
    #[test]
    fn a_start_s_own_words_choose_a_model_or_an_effort_in_the_cli_s_spelling() {
        assert_eq!(chosen("codex", &["-m", "gpt-b"]), (true, false));
        assert_eq!(chosen("codex", &["--model=gpt-b"]), (true, false));
        assert_eq!(chosen("codex", &["-mgpt-b"]), (true, false));
        assert_eq!(chosen("codex", &["-xm", "gpt-b"]), (true, false));
        assert_eq!(chosen("codex", &["-c", r#"model="gpt-b""#]), (true, false));
        assert_eq!(chosen("codex", &["-xc", "model=gpt-b"]), (true, false));
        assert_eq!(
            chosen("codex", &["-xcmodel_reasoning_effort=high"]),
            (false, true)
        );
        assert_eq!(
            chosen("codex", &["-cmodel_reasoning_effort=high"]),
            (false, true)
        );
        assert_eq!(
            chosen(
                "codex",
                &["--config=model_reasoning_effort=high", "--search"]
            ),
            (false, true)
        );
        assert_eq!(
            chosen("codex", &["-c", r#"model_provider="qwen""#]),
            (false, false)
        );
        assert_eq!(
            chosen("codex", &["-i", "a.png", "b.png", "-m", "x"]),
            (true, false)
        );
    }

    /// What a launch added to its CLI's environment comes out again, and what the person set
    /// stays. This launch adds nothing.
    #[test]
    fn what_a_launch_added_to_the_environment_comes_out_again() {
        assert!(!adds_to_environment("codex", &[("PATH", "/bin")]));
    }

    /// A person's start or resume with YOLO adds the rule's work arguments and settings.
    #[test]
    fn person_yolo_adds_the_work_arguments_and_settings() {
        yolo_adds(
            "codex",
            &["--dangerously-bypass-approvals-and-sandbox"],
            None,
        );
    }

    /// SEC-23: the notes show the fixed values and the configuration keys that the rule names,
    /// and the subcommand that starts or resumes the CLI.
    #[test]
    fn launch_notes_show_the_values_and_keys_the_rule_names() {
        assert_eq!(
            noted_values("codex", true, true),
            [
                "Selected the resume subcommand.",
                "Set hooks with -c.",
                "Set check_for_update_on_startup with -c.",
                "Set projects with -c.",
                "Set notice.model_migrations with -c."
            ]
        );
    }

    /// START-64: a resume leaves out of the saved words the session they chose, as an earlier
    /// version saved them, and names the recorded session once, with the rule's resume arguments.
    #[test]
    fn a_resume_leaves_out_the_session_the_saved_words_chose() {
        resumes_the_recorded_session(
            "codex",
            &["-m", "gpt-5", "resume", ID],
            "resume",
            &["-m", "gpt-5"],
        );
    }

    /// The launch notes say what gives the run the tools and reports its session.
    #[test]
    fn the_notes_describe_the_launch() {
        for launch in describes(
            "codex",
            "--no-daemon",
            None,
            &[
                "Added --no-daemon.",
                "SessionStart",
                "Configured the facade MCP server",
            ],
        ) {
            assert_eq!(launch.tools, facade_server());
        }
    }

    #[test]
    fn a_start_runs_the_program_the_rule_s_arguments_the_hook_then_the_person_s_words() {
        let launch = start(
            rule("codex"),
            &words(&["--model", "gpt-6", "fix it"]),
            None,
            None,
            &BTreeMap::new(),
            PERSON,
        );
        let launched = CommandLine {
            command: words(&["codex", "--no-daemon", "--model", "gpt-6", "fix it"]),
            env: RunVariables::default(),
            files: Vec::new(),
            entries: ProjectEntries::default(),
            captures: false,
            new_session: None,
            tools: GivenTools::NotInjected,
            uses_run_credential: false,
            notes: vec!["Added --no-daemon.".into()],
            warnings: Vec::new(),
        };
        assert!(launch == launched, "{:?}", launch.command);
    }

    #[test]
    fn a_resume_names_the_session_first_and_keeps_no_words_of_the_earlier_start() {
        let session = "86da4482-2bae-4a45-b193-a5664c19826a";
        let launch = resume(
            rule("codex"),
            session,
            &[],
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        )
        .unwrap();
        assert_eq!(
            &launch.command[..4],
            words(&["codex", "resume", session, "--no-daemon"]).as_slice()
        );
        assert_eq!(
            (
                launch.command[4].as_str(),
                launch.command.len(),
                launch.captures
            ),
            ("-c", 6, true)
        );
    }

    /// What Codex's `facade` server is, as its layers stack: the run's tools, else why not.
    fn codex_tools(cwd: &Path, given: &[&str], home: &Path) -> GivenTools {
        launch_in(cwd, "codex", given, &[("HOME", home.to_str().unwrap())]).tools
    }

    /// Codex stacks the selected profile's file over its configuration. A profile whose `facade`
    /// server runs another program leaves the run without Facade Framework's tools and names the
    /// profile; without that profile the run is given them.
    #[test]
    fn codex_withholds_the_tools_beside_a_facade_server_of_the_selected_profile() {
        let root = scratch("codexprofile");
        let (home, cwd) = (root.join("home"), root.join("project"));
        std::fs::create_dir_all(&cwd).unwrap();
        write(
            home.join(".codex/config.toml"),
            "[mcp_servers.facade]\ncommand = \"/usr/local/bin/facade-mcp\"\n",
        );
        let profile = home.join(".codex").join("work.config.toml");
        write(
            profile.clone(),
            "[mcp_servers.facade]\ncommand = \"mine\"\n",
        );
        let refusal = format!(
            "{} defines a facade server that does not belong to Facade Framework. The configuration was \
             left unchanged. Facade Framework tools are unavailable for this run",
            profile.display()
        );
        for given in [&["--profile", "work"][..], &["-p", "work"]] {
            assert_eq!(
                codex_tools(&cwd, given, &home),
                GivenTools::NotGiven(refusal.clone()),
                "{given:?}"
            );
        }
        assert_eq!(codex_tools(&cwd, &[], &home), facade_server());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Codex reads a trusted project's `.codex/config.toml` files, from the Git checkout's root down
    /// to the folder it starts in, over its own configuration. A `facade` server there that runs
    /// another program leaves the run without the tools and names the file; an untrusted project's
    /// files are not read.
    #[test]
    fn codex_withholds_the_tools_beside_a_facade_server_of_a_trusted_project() {
        let root = scratch("codextrusted");
        let (home, repository) = (root.join("home"), root.join("repository"));
        let cwd = repository.join("app");
        std::fs::create_dir_all(&cwd).unwrap();
        write(repository.join(".git/HEAD"), "ref: refs/heads/main\n");
        let project = repository.join(".codex").join("config.toml");
        write(
            project.clone(),
            "[mcp_servers.facade]\ncommand = \"mine\"\n",
        );
        let trust = |level: &str| {
            let key = json!(repository.to_string_lossy());
            let text = format!("[projects.{key}]\ntrust_level = \"{level}\"\n");
            write(home.join(".codex/config.toml"), &text);
        };
        trust("trusted");
        assert_eq!(
            codex_tools(&cwd, &[], &home),
            GivenTools::NotGiven(format!(
                "{} defines a facade server that does not belong to Facade Framework. The configuration \
                 was left unchanged. Facade Framework tools are unavailable for this run",
                project.display()
            ))
        );
        trust("untrusted");
        assert_eq!(codex_tools(&cwd, &[], &home), facade_server());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A conflicting `facade` server of the person's own, in any configuration the CLI reads,
    /// leaves the run without Facade Framework's tools, says why, and stays as it is. One that
    /// runs `facade-mcp` is Facade Framework's own.
    #[test]
    fn a_facade_server_of_the_person_s_own_withholds_tools_only_where_it_conflicts() {
        let own = OwnServer::new("codex");
        own.write_home(
            ".codex/config.toml",
            "model = \"m\"\n\n[mcp_servers.facade]\ncommand = \"mine\"\n",
        );
        own.refused(&[], "config.toml");
        own.write_home(
            ".codex/config.toml",
            "[mcp_servers.facade]\ncommand = \"/usr/local/bin/facade-mcp\"\n",
        );
        own.given(&[]);
    }
}
