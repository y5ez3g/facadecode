//! What a run adds to OpenCode's inline configurations, which also hold the person's own: Facade
//! Framework's server with its tools allowed, and the plugin that reports the session. An agent
//! that the run starts gets the person's alone.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use facade_base::files::same_path;
use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::programs::program_name;
use facade_base::system::{env_var, home_folder_in, remove_env_var, set_env_var};
use facade_kernel::interface::Env;
use facade_kernel::interface::launch::{FilePart, Launch, LaunchPlan, Run};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, Relay, SERVER};
use facade_kernel::interface::session::SESSION_FILE;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::Driver;

impl Launch for Driver {
    /// Adds the run's tools to OpenCode's inline configuration and saves the original in the run
    /// folder. Updates OpenCode's CLI configuration to load the plugin that reports the run's
    /// session.
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        let tools = plan.give_tools(run, |relay| wiring(&relay, run.env));
        if let Some(config) = tools {
            keep_input(run, plan, &config);
            plan.env.own.insert(CONFIG_VARIABLE.into(), config);
        }
        if let Some(file) = run.session_file
            && let Some(plugin) = plugin(run.folder, file, run.env)
        {
            let (name, value) = plugin.variable;
            plan.env.own.insert(name, value);
            for file in plugin.files {
                plan.files.push((FilePart::Report, file));
            }
            plan.captures = true;
        }
        Ok(())
    }

    fn leave_run(&self, env: &mut Env, runs: &Path) {
        unhook(env, runs);
        let value = env_var(env, CONFIG_VARIABLE).filter(|value| has_run_server(value));
        let Some(value) = value else {
            return;
        };
        match saved_input(runs, value) {
            Some(input) => match input.previous {
                Some(previous) => set_env_var(env, CONFIG_VARIABLE, previous),
                None => remove_env_var(env, CONFIG_VARIABLE),
            },
            None => unwire(env, runs),
        }
    }
}

/// The variable that holds OpenCode's inline configuration.
const CONFIG_VARIABLE: &str = "OPENCODE_CONFIG_CONTENT";

/// The file in the run folder that stores the original inline configuration.
const WIRING_INPUT: &str = "wiring-input.json";

/// The contents of [`WIRING_INPUT`]. Each record holds the variable name, a fingerprint of the
/// value the run set and the previous value, if any. Versions 0.1.0 and later can read one
/// another's records.
#[derive(Serialize, Deserialize)]
struct WiringInput {
    name: String,
    fingerprint: String,
    previous: Option<String>,
}

/// The permission pattern covering every tool of the server.
const TOOL_ACTION: &str = "facade_*";

/// The skill file that runs of an older Facade Framework listed in OpenCode's instructions, which
/// the removal of a run's configuration still takes out.
const SKILL_FILE: &str = "skills/facade/SKILL.md";

/// OpenCode: the run's server takes precedence in the inline configuration, with its tools
/// allowed after the person's own rules. Returns the configuration.
/// The person's is read as OpenCode reads it: comments and trailing commas allowed, and a blank one
/// as none. One that cannot be read stays as it is, without the tools.
fn wiring(relay: &Relay, environment: &BTreeMap<String, String>) -> Result<String, String> {
    let theirs = env_var(environment, CONFIG_VARIABLE).filter(|text| !text.trim().is_empty());
    let mut config = match theirs.map(jsonc::parse) {
        None => Map::new(),
        Some(Ok(Value::Object(config))) => config,
        Some(_) => {
            return Err(format!(
                "its {CONFIG_VARIABLE} is not a JSON object that Facade Framework can read"
            ));
        }
    };
    let not = |what: &str| format!("the {what} field in its {CONFIG_VARIABLE}");
    let servers = config
        .entry("mcp")
        .or_insert_with(|| json!({}))
        .as_object_mut();
    let servers = servers.ok_or_else(|| not("mcp") + " is not an object")?;
    if let Some(native) = servers
        .get_mut("servers")
        .and_then(Value::as_object_mut)
        .and_then(|servers| servers.get_mut(SERVER))
    {
        *native = native_entry(relay);
    } else {
        servers.insert(SERVER.into(), entry(relay));
    }
    if let Some(Value::Array(rules)) = config.get_mut("permissions") {
        // OpenCode 2 evaluates the native list after any rules migrated from the old map.
        rules.push(json!({ "action": TOOL_ACTION, "resource": "*", "effect": "allow" }));
    } else {
        let permission = config.entry("permission").or_insert_with(|| json!({}));
        let allowed = allow(permission.take()).or_else(|| allow(json!({})));
        *permission = Value::Object(allowed.unwrap_or_default());
    }
    Ok(Value::Object(config).to_string())
}

/// Saves the original inline configuration in the run folder before `config` replaces it. A child
/// launch finds the saved value by matching the fingerprint of `config`. Daemons running 0.1.0 or
/// 0.1.1 use the folder and fingerprint recorded in `FACADE_LAUNCH_ENV`. Every program in the run
/// can read that record, so it contains no credential.
fn keep_input(run: &Run, plan: &mut LaunchPlan, config: &str) {
    let input = WiringInput {
        name: CONFIG_VARIABLE.into(),
        fingerprint: fingerprint(config),
        previous: env_var(run.env, CONFIG_VARIABLE).map(str::to_owned),
    };
    let record = json!({ "run": run.folder.to_string_lossy(), "fingerprint": input.fingerprint });
    plan.env.records.insert(CONFIG_VARIABLE.into(), record);
    let input = serde_json::to_string(&input).expect("the original configuration is text");
    plan.files
        .push((FilePart::Noted, (WIRING_INPUT.into(), input)));
}

/// Finds the record under `runs` whose fingerprint matches that of `value`. Each run adds a unique
/// credential to the configuration, so the fingerprint identifies the run. The search follows a
/// symbolic link to `runs` itself but skips links below it.
fn saved_input(runs: &Path, value: &str) -> Option<WiringInput> {
    let (runs, ours) = (runs.canonicalize().ok()?, fingerprint(value));
    let folders = |at: &Path| {
        let entries = std::fs::read_dir(at).into_iter().flatten().flatten();
        entries
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| entry.path())
    };
    folders(&runs)
        .flat_map(|agent| folders(&agent))
        .find_map(|run| {
            let file = run.join(WIRING_INPUT);
            let file = file.canonicalize().ok().filter(|real| *real == file)?;
            let input: WiringInput = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
            (input.name == CONFIG_VARIABLE && input.fingerprint == ours).then_some(input)
        })
}

fn fingerprint(value: &str) -> String {
    format!("{:x}", Sha256::digest(value))
}

/// Whether the inline configuration in `value` includes a run's MCP server.
fn has_run_server(value: &str) -> bool {
    let Ok(config) = jsonc::parse(value) else {
        return false;
    };
    let servers = &config["mcp"];
    is_run_server(&servers["servers"][SERVER]) || is_run_server(&servers[SERVER])
}

/// Removes the run's server from the inherited inline configuration if the original is unavailable.
/// Removes `facade_*` from the `permission` map only if its value is `allow` and there is no
/// `permissions` list. Preserves the list because the person may have added the same rule. Removes
/// only objects that become empty during cleanup. Unsets the variable if the entire configuration
/// becomes empty.
fn unwire(env: &mut BTreeMap<String, String>, runs: &Path) {
    let config = env_var(env, CONFIG_VARIABLE).and_then(|text| jsonc::parse(text).ok());
    let Some(Value::Object(mut config)) = config else {
        return;
    };
    let Some(Value::Object(servers)) = config.get_mut("mcp") else {
        return;
    };
    if !remove_run_server(servers) {
        return;
    }
    if servers.is_empty() {
        config.shift_remove("mcp");
    }
    // `wiring` adds the rule to the `permission` map only when there is no `permissions` list.
    let has_list = config.get("permissions").is_some_and(Value::is_array);
    if let Some(Value::Object(rules)) = config.get_mut("permission")
        && !has_list
        && rules.get(TOOL_ACTION).is_some_and(|rule| rule == "allow")
    {
        rules.shift_remove(TOOL_ACTION);
        if rules.is_empty() {
            config.shift_remove("permission");
        }
    }
    if let Some(Value::Array(instructions)) = config.get_mut("instructions") {
        let count = instructions.len();
        let agent = env_var(env, "FACADE_AGENT");
        let ours = |entry: &Value| {
            let path = entry.as_str().map(Path::new);
            path.is_some_and(|path| added_by_run(path, SKILL_FILE, runs, agent))
        };
        instructions.retain(|entry| !ours(entry));
        if count > 0 && instructions.is_empty() {
            config.shift_remove("instructions");
        }
    }
    match config.is_empty() {
        true => remove_env_var(env, CONFIG_VARIABLE),
        false => set_env_var(env, CONFIG_VARIABLE, Value::Object(config).to_string()),
    }
}

/// Removes the run's server entry from both `mcp.servers` and the `mcp` map used by older versions
/// of OpenCode. Keeps any server the person configured under the same name (START-57).
fn remove_run_server(servers: &mut Map<String, Value>) -> bool {
    let mut removed = false;
    if let Some(native) = servers.get_mut("servers").and_then(Value::as_object_mut)
        && native.get(SERVER).is_some_and(is_run_server)
    {
        native.shift_remove(SERVER);
        if native.is_empty() {
            servers.shift_remove("servers");
        }
        removed = true;
    }
    if servers.get(SERVER).is_some_and(is_run_server) {
        servers.shift_remove(SERVER);
        removed = true;
    }
    removed
}

fn is_run_server(entry: &Value) -> bool {
    entry["command"].as_array().is_some_and(|argv| {
        matches!(argv.as_slice(), [program, flag, value]
            if program.as_str().is_some_and(is_relay)
                && flag == RUN_CREDENTIAL_ARG
                && value.as_str().is_some_and(|value| !value.is_empty()))
    })
}

/// Whether the file name of `program` identifies it as Facade Framework's relay.
fn is_relay(program: &str) -> bool {
    program_name(Path::new(program)) == "facade-mcp"
}

/// A local command array with a positive enable flag.
fn entry(relay: &Relay) -> Value {
    entry_with_status(relay, "enabled", true)
}

fn native_entry(relay: &Relay) -> Value {
    entry_with_status(relay, "disabled", false)
}

fn entry_with_status(relay: &Relay, key: &str, status: bool) -> Value {
    json!({
        "type": "local",
        "command": [relay.program, RUN_CREDENTIAL_ARG, relay.credential],
        "environment": { "FACADE_HOME": relay.home },
        key: status,
        // The timeout in milliseconds exceeds the time limit for any Facade Framework tool call.
        "timeout": 3_660_000,
    })
}

/// Append the tool permission so it takes precedence over earlier rules.
fn allow(permission: Value) -> Option<Map<String, Value>> {
    let mut rules = match permission {
        Value::Object(rules) => rules,
        Value::String(every) => Map::from_iter([("*".to_string(), Value::String(every))]),
        _ => return None,
    };
    // Removed first, so that it goes last.
    rules.shift_remove(TOOL_ACTION);
    rules.insert(TOOL_ACTION.into(), json!("allow"));
    Some(rules)
}

// The plugin of the run's that reports OpenCode's session.

const CLI_CONFIG_VARIABLE: &str = "OPENCODE_CLI_CONFIG_CONTENT";

/// Locates OpenCode's configuration folder. Uses `XDG_CONFIG_HOME` if it is an absolute path and
/// `.config` in the home folder otherwise. Returns only an absolute path.
fn config_folder(environment: &Env) -> Option<PathBuf> {
    let named = env_var(environment, "XDG_CONFIG_HOME").map(PathBuf::from);
    let folder = (named.filter(|folder| folder.is_absolute()))
        .or_else(|| Some(home_folder_in(environment)?.join(".config")))?;
    folder.is_absolute().then(|| folder.join("opencode"))
}

/// The folder, in the run's folder, of the plugin that reports an OpenCode run's session.
const PLUGIN_FOLDER: &str = "facade-session";

/// OpenCode reports its session through a plugin of the run's, which its CLI configuration for the
/// start names. OpenCode replaces a list of its CLI configuration whole, so the plugins the
/// person's own configuration names come along, and the run's goes last: from their
/// `OPENCODE_CLI_CONFIG_CONTENT`, else from their `cli.json`, else from the `tui.json` that came
/// before it. The same overlay turns off tabs that would show other runs' sessions. A configuration
/// Facade Framework cannot read stays as it is, and the run reports no session.
///
/// The plugin goes in the run's `folder` and writes the session to `file`.
fn plugin(folder: &Path, file: &Path, environment: &BTreeMap<String, String>) -> Option<Plugin> {
    let config_folder = config_folder(environment)?;
    let cli_file = config_folder.join("cli.json");
    let config = config_object(&cli_file)?;
    let legacy = match cli_file.exists() {
        true => json!({}),
        false => config_object(&config_folder.join("tui.json"))?,
    };
    let given = env_var(environment, CLI_CONFIG_VARIABLE).filter(|text| !text.trim().is_empty());
    let mut overlay = match given {
        Some(text) => jsonc::parse(text).ok().filter(Value::is_object)?,
        None => json!({}),
    };
    let mut plugins = match overlay.get("plugins").or(config.get("plugins")) {
        Some(theirs) => theirs.as_array()?.clone(),
        None => legacy_plugins(&legacy)?,
    };
    plugins.push(json!(folder.join(PLUGIN_FOLDER).to_string_lossy()));
    let has_tab_mode = [&config, &legacy, &overlay]
        .iter()
        .any(|source| source["tabs"].get("mode").is_some());
    let mut tabs = overlay["tabs"].as_object().cloned().unwrap_or_default();
    tabs.insert("enabled".into(), json!(false));
    if has_tab_mode {
        tabs.insert("mode".into(), json!("off"));
    }
    let fields = overlay.as_object_mut()?;
    fields.insert("plugins".into(), Value::Array(plugins));
    fields.insert("tabs".into(), Value::Object(tabs));
    let manifest = json!({
        "name": PLUGIN_FOLDER, "type": "module", "exports": { "./tui": "./tui.mjs" },
    });
    let files = vec![
        (
            format!("{PLUGIN_FOLDER}/package.json"),
            manifest.to_string(),
        ),
        (format!("{PLUGIN_FOLDER}/tui.mjs"), plugin_text(file)),
    ];
    Some(Plugin {
        variable: (CLI_CONFIG_VARIABLE.into(), overlay.to_string()),
        files,
    })
}

/// What the plugin that reports the session adds to a run.
struct Plugin {
    /// The CLI configuration for the start, which names the plugin.
    variable: (String, String),
    /// The plugin's files, by their names in the run's folder.
    files: Vec<(String, String)>,
}

/// A configuration file read as OpenCode reads it, comments and trailing commas allowed: an object,
/// or an empty one for a file that is not there. None for one that cannot be read, or holds no
/// object.
fn config_object(path: &Path) -> Option<Value> {
    match std::fs::read_to_string(path) {
        Ok(text) => jsonc::parse(&text).ok().filter(Value::is_object),
        Err(err) if err.kind() == ErrorKind::NotFound => Some(json!({})),
        Err(_) => None,
    }
}

/// The plugins of OpenCode's `tui.json`, as its CLI configuration names them: each of `plugin`, a
/// name or a name and its options, and each of `plugin_enabled`, its name, or `-` and its name
/// where it is turned off.
fn legacy_plugins(legacy: &Value) -> Option<Vec<Value>> {
    let named = |item: &Value| match item.as_array().map(Vec::as_slice) {
        Some([name, options]) => json!({ "package": name, "options": options }),
        _ => item.clone(),
    };
    let mut plugins: Vec<Value> = match legacy.get("plugin") {
        Some(Value::Array(items)) => items.iter().map(named).collect(),
        Some(_) => return None,
        None => Vec::new(),
    };
    let enabled = legacy
        .get("plugin_enabled")
        .and_then(Value::as_object)
        .into_iter()
        .flatten();
    plugins.extend(enabled.map(|(name, on)| match on.as_bool() {
        Some(true) => json!(name),
        _ => json!(format!("-{name}")),
    }));
    Some(plugins)
}

/// OpenCode's plugin that reports its session: the session its terminal shows, read from its route
/// five times a second, as OpenCode tells no plugin when it changes. OpenCode saves a session as it
/// makes it.
fn plugin_text(file: &Path) -> String {
    format!(
        r#"// Facade Framework: reports this run's OpenCode session to Facade Framework
import fs from 'node:fs';
import path from 'node:path';
const file = {file};
// Replaces the run's session file whole, by a rename.
function write(text) {{
	try {{
		const temporary = path.join(path.dirname(file), `.session.opencode.${{process.pid}}`);
		fs.writeFileSync(temporary, text, {{ mode: 0o600 }});
		fs.renameSync(temporary, file);
		return true;
	}} catch {{
		return false;
	}}
}}
export default {{
	id: 'facade.session',
	setup(ctx) {{
		let last;
		const report = () => {{
			try {{
				const route = ctx.ui.router.current();
				// A plugin's own page shows no session, and leaves the session as it was.
				if (route.type === 'plugin') return;
				const id = route.type === 'session' && /^ses_[A-Za-z0-9]{{1,64}}$/.test(route.sessionID) ? route.sessionID : '';
				if (id !== last && write(id ? `${{id}}\n` : '')) last = id;
			}} catch {{}}
		}};
		report();
		const timer = setInterval(report, 200);
		timer.unref?.();
		return () => clearInterval(timer);
	}},
}};
"#,
        file = json!(file.to_string_lossy())
    )
}

/// Removes the run's session plugin from the inherited CLI configuration (START-57). Keeps plugins
/// with the same name outside the run folders. If no plugin qualifies for removal, preserves the
/// original configuration byte for byte.
fn unhook(env: &mut BTreeMap<String, String>, runs: &Path) {
    let config = env_var(env, CLI_CONFIG_VARIABLE).and_then(|text| jsonc::parse(text).ok());
    let Some(mut config) = config else {
        return;
    };
    let Some(plugins) = config.get_mut("plugins").and_then(Value::as_array_mut) else {
        return;
    };
    let agent = env_var(env, "FACADE_AGENT");
    let ours = |plugin: &Value| {
        let path = plugin.as_str().map(Path::new);
        path.is_some_and(|path| added_by_run(path, PLUGIN_FOLDER, runs, agent))
    };
    let count = plugins.len();
    plugins.retain(|plugin| !ours(plugin));
    if plugins.len() < count {
        set_env_var(env, CLI_CONFIG_VARIABLE, config.to_string());
    }
}

/// Whether `path` identifies a file or folder added by a run. The path must have the form
/// `<runs>/<agent>/<run>/<name>`, where `name` is relative to the run folder. If `FACADE_AGENT` is
/// set, `<agent>` must match it. Otherwise, the run folder must contain a session file. No
/// component below `runs` may be `..` or a symbolic link.
fn added_by_run(path: &Path, name: &str, runs: &Path, agent: Option<&str>) -> bool {
    let below = Path::new(name).components().count() + 2;
    let levels: Vec<&Path> = path.ancestors().take(below + 1).collect();
    let [.., run, owner, root] = levels[..] else {
        return false;
    };
    let is_source = match agent {
        Some(agent) => owner.file_name() == Some(OsStr::new(agent)),
        None => run.join(SESSION_FILE).is_file(),
    };
    is_source
        && path.ends_with(name)
        && same_path(root, runs)
        && (levels.iter().take(below))
            .all(|level| level.file_name().is_some() && !level.is_symlink())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use facade_kernel::interface::launch::{CommandLine, GivenTools};
    use facade_kernel::interface::mcp::RUN_CREDENTIAL_ARG;
    use serde_json::{Value, json};

    use super::*;
    use crate::test_support::{
        OwnServer, PERSON, RUN_TOKEN, adds_to_environment, built_in, built_in as rule, by_system,
        choice_args, chosen, describes, facade_server, file_of, given_tools, home_environment,
        in_run, json_of, launch, launch_with_server, leave_run, refused, report,
        reports_its_session, resume, run_variables, scratch, servers, start, test_server, words,
        write, writes_session, yolo_adds,
    };

    /// START-18. The tools are part of its start.
    #[test]
    fn a_start_is_given_the_tools() {
        let tools = given_tools("opencode");
        assert!(tools.given(), "{tools:?}");
    }

    /// START-16. The inline configuration selects the run's plugin. Its `tui.mjs` includes the
    /// session file path.
    #[test]
    fn start_16_a_start_reports_its_session() {
        reports_its_session("opencode", |launch| {
            let config = launch.env.own.get("OPENCODE_CLI_CONFIG_CONTENT");
            let plugins = config.map(|text| json_of(text)["plugins"].clone());
            plugins == Some(json!([in_run("facade-session")]))
                && file_of(launch, "facade-session/tui.mjs").is_some_and(writes_session)
        });
    }

    /// OpenCode's plugin writes the session its terminal shows, a page of a plugin's leaving it as
    /// it was, and no session away from one.
    #[test]
    fn the_plugin_writes_the_session_its_terminal_shows() {
        let folder = facade_base::test_support::TestFolder::new("rules-opencodeplugin");
        let (session, plugin) = (folder.join("session"), folder.join("tui.mjs"));
        std::fs::write(&plugin, plugin_text(&session)).unwrap();
        let script = format!(
            r#"import fs from 'node:fs';
			let report;
			globalThis.setInterval = callback => {{ report = callback; return {{ unref() {{}} }}; }};
			const plugin = (await import({module})).default;
			let route = {{ type: 'home' }};
			plugin.setup({{ ui: {{ router: {{ current: () => route }} }} }});
			const read = () => fs.readFileSync({file}, 'utf8');
			if (read() !== '') throw new Error('home shows no session: ' + read());
			route = {{ type: 'session', sessionID: 'ses_2b9cfe1a7dffRm6kVzQe7xXn3d' }}; report();
			if (read() !== 'ses_2b9cfe1a7dffRm6kVzQe7xXn3d\n') throw new Error(read());
			route = {{ type: 'plugin', name: 'storybook' }}; report();
			if (read() !== 'ses_2b9cfe1a7dffRm6kVzQe7xXn3d\n') throw new Error('a plugin page keeps the session: ' + read());
			route = {{ type: 'home' }}; report();
			if (read() !== '') throw new Error(read());"#,
            module = json!(format!("file://{}", plugin.display())),
            file = json!(session),
        );
        crate::test_support::run_with_node(&script);
    }

    /// Builds the environment for an OpenCode run with `theirs` as the person's inline
    /// configuration. Writes the run's files under `runs` in a run folder for `agent`. Each agent
    /// has its own credential, so no two runs share a fingerprint.
    fn run_in(runs: &Path, agent: &str, theirs: Option<&str>) -> Env {
        let folder = runs.join(agent).join("1f");
        let person = theirs.map(|theirs| (CONFIG_VARIABLE, theirs));
        let credential = format!("{agent:0>64}");
        let mut server = test_server(Path::new("/nowhere/project"), &folder);
        server.credential = &credential;
        let launch = launch_with_server("opencode", &[], server, person.as_slice());
        for (name, text) in &launch.files {
            write(folder.join(name), text);
        }
        launch.env.own
    }

    /// Checks that a child launch restores the original value of `OPENCODE_CONFIG_CONTENT` or
    /// unsets the variable if it was originally absent (START-57). If the person has since replaced
    /// the configuration, the replacement stays in place.
    #[test]
    fn opencode_child_launch_restores_the_original_inline_configuration() {
        let runs = scratch("opencode-original");
        let large = json!({"mcp": {"servers": {"qa-data": {
            "type": "local", "command": ["mine"], "environment": {"PAYLOAD": "a".repeat(350_000)},
        }}}});
        for (agent, original) in [
            (
                "a1",
                Some(r#"{ "mcp": { "facade": { "command": ["mine"] } } }"#),
            ),
            (
                "a2",
                Some(
                    r#"{
                        "mcp": { "servers": { "facade": { "command": ["mine"] } } },
                        "permissions": [{"action":"facade_*","resource":"*","effect":"allow"}]
                    }"#,
                ),
            ),
            ("a3", Some(large.to_string().as_str())),
            ("a4", None),
        ] {
            let run = run_in(&runs, agent, original);
            assert!(has_run_server(&run[CONFIG_VARIABLE]));
            let mut child = run.clone();
            built_in("opencode").leave_run(&mut child, &runs);
            assert_eq!(child.get(CONFIG_VARIABLE).map(String::as_str), original);

            let mut edited = run;
            let replacement = r#"{ "permission": "ask" }"#;
            edited.insert(CONFIG_VARIABLE.into(), replacement.into());
            built_in("opencode").leave_run(&mut edited, &runs);
            assert_eq!(edited[CONFIG_VARIABLE], replacement);
        }
    }

    /// Checks that after a run ends and its saved configuration is gone, a child launch removes the
    /// run's server and keeps the person's other servers (START-56, START-57).
    #[test]
    fn opencode_child_launch_keeps_the_person_s_configuration_when_the_run_file_is_gone() {
        let runs = scratch("opencode-ended");
        let original = json!({"mcp": {"servers": {"qa-data": {"command": ["mine"]}}}}).to_string();
        let mut child = run_in(&runs, "a1", Some(&original));
        std::fs::remove_dir_all(runs.join("a1")).unwrap();
        built_in("opencode").leave_run(&mut child, &runs);
        assert_eq!(child[CONFIG_VARIABLE], original);
    }

    /// Checks that a child launch removes the path to the run's old Facade Framework skill from the
    /// inherited `instructions` list. A path that points to the person's own file through a
    /// symbolic link in the run folder stays on the list.
    #[cfg(unix)]
    #[test]
    fn a_linked_skill_in_a_run_s_folder_stays_in_the_instructions() {
        let folder = scratch("opencode-linked-skill");
        let (runs, mine) = (folder.join("runs"), folder.join("mine"));
        write(mine.join(SKILL_FILE), "mine");
        write(runs.join("a1/2f").join(SKILL_FILE), "ours");
        let mut run = run_in(&runs, "a1", None);
        run.insert("FACADE_AGENT".into(), "a1".into());
        let left = |skill: &Path| {
            let mut child = run.clone();
            let mut config = json_of(&run[CONFIG_VARIABLE]);
            config["instructions"] = json!([skill]);
            child.insert(CONFIG_VARIABLE.into(), config.to_string());
            built_in("opencode").leave_run(&mut child, &runs);
            child.remove(CONFIG_VARIABLE)
        };
        assert_eq!(left(&runs.join("a1/2f").join(SKILL_FILE)), None);
        for (name, linked) in [
            ("3f", "skills"),
            ("4f", "skills/facade"),
            ("5f", SKILL_FILE),
        ] {
            let link = runs.join("a1").join(name).join(linked);
            std::fs::create_dir_all(link.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(mine.join(linked), &link).unwrap();
            let skill = runs.join("a1").join(name).join(SKILL_FILE);
            let kept = json!({ "instructions": [skill] }).to_string();
            assert_eq!(left(&skill), Some(kept), "{linked} is a link");
        }
    }

    /// Checks that a child launch removes every copy of the run's server entry from inline
    /// configurations edited in a shell (SEC-22, START-57). One edit adds a comment and a trailing
    /// comma. The other puts the entry in both `mcp` and `mcp.servers`.
    #[test]
    fn sec_22_an_edited_inline_configuration_keeps_no_server_of_the_run() {
        let runs = scratch("opencode-edited");
        let run = run_in(&runs, "a1", Some(r#"{"theme":"mine"}"#));
        let text = &run[CONFIG_VARIABLE];
        let commented = format!("{},}} // mine", text.strip_suffix('}').unwrap());
        let mut twice = json_of(text);
        twice["mcp"]["servers"] = json!({ "facade": twice["mcp"]["facade"] });
        for edited in [commented, twice.to_string()] {
            let mut child = run.clone();
            child.insert(CONFIG_VARIABLE.into(), edited);
            built_in("opencode").leave_run(&mut child, &runs);
            assert_eq!(child[CONFIG_VARIABLE], r#"{"theme":"mine"}"#);
        }
    }

    /// Checks how the driver handles the `permission` map when the original configuration is
    /// missing. It removes `facade_*` only if the value is `allow` and there is no `permissions`
    /// list. It preserves a map that was already empty.
    #[test]
    fn opencode_child_launch_strips_only_the_permission_a_run_writes() {
        let credential = RUN_CREDENTIAL_ARG;
        let server = json!({"facade": {"command": ["/test/facade-mcp", credential, "old-id"]}});
        let list = json!([{"action": "facade_*", "resource": "*", "effect": "allow"}]);
        let denied = json!({"permission": {"facade_*": "deny"}});
        let listed = json!({"permission": {"facade_*": "allow"}, "permissions": list});
        let empty = json!({"permission": {}, "permissions": []});
        for (theirs, left) in [
            (
                json!({"permission": {"read": "ask", "facade_*": "allow"}}),
                json!({"permission": {"read": "ask"}}),
            ),
            (denied.clone(), denied),
            (listed.clone(), listed),
            (empty.clone(), empty),
        ] {
            let mut config = theirs;
            config["mcp"] = server.clone();
            let mut child = BTreeMap::from([(CONFIG_VARIABLE.to_owned(), config.to_string())]);
            leave_run("opencode", &mut child);
            assert_eq!(json_of(&child[CONFIG_VARIABLE]), left);
        }
    }

    /// Checks that the search for the original configuration skips symbolic links to agent folders,
    /// run folders and saved configuration files. The driver still removes the run's server and its
    /// credential (SEC-22). The search follows links to `runs` itself or to the Facade home.
    #[cfg(unix)]
    #[test]
    fn a_linked_run_folder_or_file_restores_nothing() {
        use std::os::unix::fs::symlink;
        let (runs, elsewhere) = (scratch("opencode-links"), scratch("opencode-elsewhere"));
        let original = elsewhere.join("runs");
        let theirs = r#"{"theme":"mine","mcp":{"facade":{"command":["mine"]}}}"#;
        let run = run_in(&original, "a1", Some(theirs));
        let folder = original.join("a1/1f");
        std::fs::create_dir(runs.join("a2")).unwrap();
        std::fs::create_dir_all(runs.join("a3/1f")).unwrap();
        symlink(original.join("a1"), runs.join("a1")).unwrap();
        symlink(&folder, runs.join("a2/1f")).unwrap();
        symlink(
            folder.join(WIRING_INPUT),
            runs.join("a3/1f").join(WIRING_INPUT),
        )
        .unwrap();
        let (linked, home) = (elsewhere.join("linked"), elsewhere.join("home"));
        symlink(&original, &linked).unwrap();
        symlink(&*elsewhere, &home).unwrap();
        let left = r#"{"theme":"mine"}"#;
        for (runs, left) in [
            (&*runs, left),
            (&*linked, theirs),
            (&*home.join("runs"), theirs),
        ] {
            let mut child = run.clone();
            built_in("opencode").leave_run(&mut child, runs);
            assert_eq!(child[CONFIG_VARIABLE], left, "{}", runs.display());
        }
    }

    /// Checks that the record in `FACADE_LAUNCH_ENV` lets versions 0.1.0 and 0.1.1 locate the
    /// original configuration (SEC-22, START-57). Every program in the run can read the record, so
    /// it must contain no credential.
    #[test]
    fn the_record_for_earlier_versions_names_the_run_s_folder_and_holds_no_credential() {
        let theirs = r#"{"theme":"mine"}"#;
        let launch = launch("opencode", &[], &[(CONFIG_VARIABLE, theirs)]);
        let fingerprint = fingerprint(&launch.env.own[CONFIG_VARIABLE]);
        let records = serde_json::to_string(&launch.env.records).unwrap();
        assert_eq!(
            records,
            format!(
                r#"{{"{CONFIG_VARIABLE}":{{"run":"/home/.facade/framework/runs/a3/1f","fingerprint":"{fingerprint}"}}}}"#
            )
        );
        assert!(!records.contains(RUN_TOKEN));
        assert_eq!(
            json_of(file_of(&launch, WIRING_INPUT).unwrap()),
            json!({ "name": CONFIG_VARIABLE, "fingerprint": fingerprint, "previous": theirs })
        );
    }

    /// START-57. A child run keeps a `facade` server of the person's in OpenCode's inline
    /// configuration, in the map or in the native list, with its permission, where the run had no
    /// tools and so left no record of its own value: only the run's own server goes. On Windows
    /// too, where the variable's name is read in any case.
    #[test]
    fn start_57_a_child_run_keeps_a_facade_server_of_the_person_s() {
        for theirs in [
            r#"{"mcp":{"facade":{"command":["mine"]}},"permission":{"facade_*":"ask"}}"#,
            r#"{"mcp":{"servers":{"facade":{"command":["mine"]}}},"permission":{"facade_*":"ask"}}"#,
        ] {
            for name in [CONFIG_VARIABLE, "OpenCode_Config_Content"] {
                let mut child: BTreeMap<String, String> = run_variables().into_iter().collect();
                child.insert(name.into(), theirs.into());
                leave_run("opencode", &mut child);
                assert_eq!(child.get(name).map(String::as_str), Some(theirs), "{name}");
            }
        }
    }

    /// Checks that a child launch removes the run folder's session plugin from the plugin list but
    /// keeps a plugin with the same name elsewhere (START-57). If the list contains no session
    /// plugin from a run folder, the configuration remains byte-for-byte unchanged.
    #[test]
    fn start_57_a_child_run_loses_only_the_session_plugin_of_a_run() {
        let theirs = r#"{"plugins": ["/mine/facade-session"], "tabs": {"enabled": true}}"#;
        let mut child: BTreeMap<String, String> = run_variables().into_iter().collect();
        child.insert(CLI_CONFIG_VARIABLE.into(), theirs.into());
        leave_run("opencode", &mut child);
        assert_eq!(child[CLI_CONFIG_VARIABLE], theirs);

        let ours = json!(in_run("facade-session"));
        let both = format!(r#"{{"plugins":["/mine/facade-session",{ours}]}}"#);
        for both in [format!("{both} // mine"), both] {
            child.insert(CLI_CONFIG_VARIABLE.into(), both);
            leave_run("opencode", &mut child);
            assert_eq!(
                child[CLI_CONFIG_VARIABLE],
                r#"{"plugins":["/mine/facade-session"]}"#
            );
        }
    }

    #[test]
    fn opencode_gets_the_server_in_the_person_s_own_inline_configuration_after_their_rules() {
        let config = |launch: &CommandLine| -> Value {
            serde_json::from_str(&launch.env.own["OPENCODE_CONFIG_CONTENT"]).unwrap()
        };
        let alone = config(&launch("opencode", &[], &[]));
        assert_eq!(
            alone["mcp"]["facade"]["command"],
            json!(["/opt/facade-mcp", RUN_CREDENTIAL_ARG, RUN_TOKEN])
        );
        assert_eq!(
            (
                alone["mcp"]["facade"]["timeout"].clone(),
                alone["permission"].clone()
            ),
            (json!(3_660_000), json!({ "facade_*": "allow" }))
        );
        let own = config(&launch(
            "opencode",
            &[],
            &[(
                "OPENCODE_CONFIG_CONTENT",
                r#"{"permission":{"*":"ask"},"mcp":{"mine":{"type":"local"}}}"#,
            )],
        ));
        assert_eq!(
            serde_json::to_string(&own["permission"]).unwrap(),
            r#"{"*":"ask","facade_*":"allow"}"#,
            "Facade Framework's rule comes after the person's own"
        );
        assert!(own["mcp"]["mine"].is_object() && own["mcp"]["facade"].is_object());
        // A permission given as one string is one rule for every tool, and Facade Framework's goes after it,
        // as after any rule of the person's, a `facade_*` of theirs too.
        let one = launch(
            "opencode",
            &[],
            &[("OPENCODE_CONFIG_CONTENT", r#"{"permission":"ask"}"#)],
        );
        assert_eq!(
            serde_json::to_string(&config(&one)["permission"]).unwrap(),
            r#"{"*":"ask","facade_*":"allow"}"#
        );
        let mut started: BTreeMap<String, String> =
            one.env.own.into_iter().chain(run_variables()).collect();
        leave_run("opencode", &mut started);
        assert_eq!(
            started["OPENCODE_CONFIG_CONTENT"], r#"{"permission":{"*":"ask"}}"#,
            "which means the same as the string"
        );
        let theirs = config(&launch(
            "opencode",
            &[],
            &[(
                "OPENCODE_CONFIG_CONTENT",
                r#"{"permission":{"facade_*":"deny","*":"deny"}}"#,
            )],
        ));
        assert_eq!(
            serde_json::to_string(&theirs["permission"]).unwrap(),
            r#"{"*":"deny","facade_*":"allow"}"#
        );
        let native = json!({
            "permission": {"read": "ask"},
            "permissions": [{"action": "*", "resource": "*", "effect": "ask"}],
            "mcp": {"servers": {
                "facade": {"type": "local", "command": ["mine"], "disabled": true},
                "other": {"type": "local", "command": ["other"]},
            }},
        });
        let projected = launch(
            "opencode",
            &[],
            &[("OPENCODE_CONFIG_CONTENT", &native.to_string())],
        );
        let inline = config(&projected);
        assert_eq!(projected.tools, facade_server());
        assert_eq!(inline["permission"], native["permission"]);
        assert_eq!(
            inline["permissions"],
            json!([
                {"action": "*", "resource": "*", "effect": "ask"},
                {"action": "facade_*", "resource": "*", "effect": "allow"},
            ])
        );
        assert_eq!(
            inline["mcp"]["servers"]["facade"]["command"],
            json!(["/opt/facade-mcp", RUN_CREDENTIAL_ARG, RUN_TOKEN])
        );
        assert_eq!(inline["mcp"]["servers"]["facade"]["disabled"], false);
        assert!(has_run_server(&inline.to_string()));
        // Read as OpenCode reads it: comments and trailing commas allowed, and a blank one as none.
        let commented = config(&launch(
            "opencode",
            &[],
            &[(
                "OPENCODE_CONFIG_CONTENT",
                "{\n\t// mine\n\t\"permission\": { \"bash\": \"ask\", },\n}",
            )],
        ));
        assert_eq!(
            serde_json::to_string(&commented["permission"]).unwrap(),
            r#"{"bash":"ask","facade_*":"allow"}"#
        );
        let blank = launch("opencode", &[], &[("OPENCODE_CONFIG_CONTENT", " \n")]);
        assert_eq!(
            (&blank.tools, config(&blank)),
            (&facade_server(), alone.clone()),
            "a blank one is none"
        );
        let unreadable = launch("opencode", &[], &[("OPENCODE_CONFIG_CONTENT", "{not json")]);
        assert_eq!(
            unreadable.tools,
            GivenTools::NotGiven(
                "its OPENCODE_CONFIG_CONTENT is not a JSON object that Facade Framework can read"
                    .into()
            )
        );
        assert!(
            !unreadable.env.own.contains_key("OPENCODE_CONFIG_CONTENT"),
            "the person's own configuration stays as it is"
        );
    }

    /// OpenCode reads the person's inline configurations by their variables' names as the system
    /// compares names, and takes the run's part out of them for an agent the run starts: on Windows
    /// in any case, on Unix only as written (START-31).
    #[test]
    fn opencode_reads_its_inline_configurations_by_the_system_s_rule_for_names() {
        let windows = facade_base::system::SYSTEM == facade_base::system::System::Windows;
        let mixed = "OpenCode_Config_Content";
        let started = launch("opencode", &[], &[(mixed, r#"{"permission":"ask"}"#)]);
        let inline = started.env.own["OPENCODE_CONFIG_CONTENT"].clone();
        let config: Value = serde_json::from_str(&inline).unwrap();
        assert_eq!(config["permission"].get("*").is_some(), windows, "{config}");

        let plugins = format!(
            r#"{{"plugins":["mine",{}]}}"#,
            json!(in_run("facade-session"))
        );
        let mixed_cli = "OpenCode_CLI_Config_Content";
        let mut child: BTreeMap<String, String> = run_variables().into_iter().collect();
        child.insert(mixed.into(), inline.clone());
        child.insert(mixed_cli.into(), plugins.clone());
        leave_run("opencode", &mut child);
        if windows {
            assert_eq!((child.get(mixed), child.get(mixed_cli)), (None, None));
            assert_eq!(
                child["OPENCODE_CONFIG_CONTENT"],
                r#"{"permission":{"*":"ask"}}"#
            );
            assert_eq!(
                child["OPENCODE_CLI_CONFIG_CONTENT"],
                r#"{"plugins":["mine"]}"#
            );
        } else {
            assert_eq!((&child[mixed], &child[mixed_cli]), (&inline, &plugins));
            assert!(!child.contains_key("OPENCODE_CONFIG_CONTENT"));
        }
    }

    /// OpenCode keeps the person's instructions and removes Facade Framework's old run skill from inherited
    /// configuration.
    #[test]
    fn opencode_keeps_the_person_s_instructions_and_unwires_the_old_skill() {
        let opencode = launch(
            "opencode",
            &[],
            &[("OPENCODE_CONFIG_CONTENT", r#"{"instructions":["mine.md"]}"#)],
        );
        let mut child: BTreeMap<String, String> = opencode
            .env
            .own
            .into_iter()
            .chain(run_variables())
            .collect();
        let inline = &child["OPENCODE_CONFIG_CONTENT"];
        let mut config: Value = serde_json::from_str(inline).unwrap();
        assert_eq!(config["instructions"], json!(["mine.md"]));
        let theirs = "/home/.facade/framework/runs/../mine/skills/facade/SKILL.md";
        let ours = in_run("skills/facade/SKILL.md");
        config["instructions"] = json!(["mine.md", theirs, ours]);
        child.insert("OPENCODE_CONFIG_CONTENT".into(), config.to_string());
        leave_run("opencode", &mut child);
        assert_eq!(
            child["OPENCODE_CONFIG_CONTENT"],
            json!({ "instructions": ["mine.md", theirs] }).to_string(),
            "an agent it starts gets the person's alone"
        );
    }

    /// OpenCode's CLI configuration for one start, read after its configuration files.
    const OPENCODE_CLI_CONFIG: &str = "OPENCODE_CLI_CONFIG_CONTENT";

    /// The CLI configuration a launch gives OpenCode, if any.
    fn opencode_overlay(launch: &CommandLine) -> Option<Value> {
        let text = launch.env.own.get(OPENCODE_CLI_CONFIG)?;
        Some(serde_json::from_str(text).unwrap())
    }

    /// OpenCode reports its session through a plugin of the run's, named last in its CLI
    /// configuration for the launch, after the plugins of the person's own configuration: their
    /// variable's, else their `cli.json`'s, else their older `tui.json`'s, in the `opencode` folder
    /// of their `XDG_CONFIG_HOME` where that is a whole path, else of `~/.config`.
    #[test]
    fn opencode_reports_its_session_through_a_plugin_after_the_person_s_own() {
        let home = facade_base::test_support::TestFolder::new("rules-opencodesession");
        let config = home.join(".config/opencode");
        std::fs::create_dir_all(&config).unwrap();
        let ours = json!(in_run("facade-session"));
        let disabled_tabs = json!({ "enabled": false });
        let disabled_tabs_with_mode = json!({ "enabled": false, "mode": "off" });
        let configuration = |environment: &BTreeMap<String, String>| {
            let launch = start(
                rule("opencode"),
                &words(&["x"]),
                Some(&report()),
                None,
                environment,
                PERSON,
            );
            opencode_overlay(&launch).map(|overlay| {
                (
                    launch.captures,
                    overlay["plugins"].clone(),
                    overlay["tabs"].clone(),
                )
            })
        };
        assert_eq!(
            configuration(&home_environment(&home, &[])),
            Some((true, json!([ours]), disabled_tabs.clone())),
            "no configuration of the person's"
        );
        std::fs::write(
            config.join("tui.json"),
            r#"{"plugin": [["pkg", {"a": 1}], "other"], "plugin_enabled": {"p": true, "q": false}, "tabs": {"mode": "workspace"}}"#,
        )
        .unwrap();
        let legacy = json!([{ "package": "pkg", "options": { "a": 1 } }, "other", "p", "-q", ours]);
        assert_eq!(
            configuration(&home_environment(&home, &[])),
            Some((true, legacy, disabled_tabs_with_mode.clone())),
            "the older tui.json, as OpenCode reads it"
        );
        std::fs::write(
            config.join("cli.json"),
            "// theirs\n{\"plugins\": [\"theirs\"], \"tabs\": {\"enabled\": true},}",
        )
        .unwrap();
        assert_eq!(
            configuration(&home_environment(&home, &[])),
            Some((true, json!(["theirs", ours]), disabled_tabs.clone())),
            "cli.json goes before tui.json"
        );
        let elsewhere = home.join("settings");
        std::fs::create_dir_all(elsewhere.join("opencode")).unwrap();
        std::fs::write(
            elsewhere.join("opencode/cli.json"),
            r#"{"plugins": ["elsewhere"], "tabs": {"mode": "workspace"}}"#,
        )
        .unwrap();
        let xdg = home_environment(&home, &[("XDG_CONFIG_HOME", elsewhere.to_str().unwrap())]);
        assert_eq!(
            configuration(&xdg),
            Some((
                true,
                json!(["elsewhere", ours]),
                disabled_tabs_with_mode.clone()
            )),
            "their XDG_CONFIG_HOME's"
        );
        let relative = home_environment(&home, &[("XDG_CONFIG_HOME", "settings")]);
        assert_eq!(
            configuration(&relative),
            Some((true, json!(["theirs", ours]), disabled_tabs)),
            "a relative XDG_CONFIG_HOME is not used"
        );
        let variable = home_environment(
            &home,
            &[(
                OPENCODE_CLI_CONFIG,
                r#"{"plugins": ["mine"], "theme": "dark", "tabs": {"enabled": true, "mode": "workspace"}}"#,
            )],
        );
        let launch = start(
            rule("opencode"),
            &[],
            Some(&report()),
            None,
            &variable,
            PERSON,
        );
        assert_eq!(
            opencode_overlay(&launch),
            Some(
                json!({ "plugins": ["mine", ours], "theme": "dark", "tabs": disabled_tabs_with_mode })
            ),
            "the variable goes first"
        );
        let (name, package) = &launch.files[0];
        assert_eq!(
            (
                name.as_str(),
                serde_json::from_str::<Value>(package).unwrap()["exports"].clone()
            ),
            (
                "facade-session/package.json",
                json!({ "./tui": "./tui.mjs" })
            )
        );
        assert!(
            launch.files[1]
                .1
                .contains(r#"const file = "/home/.facade/framework/runs/a3/1f/session";"#),
            "{}",
            launch.files[1].1
        );
        // Facade Framework's plugin comes out of the environment a child would start with; the person's stay.
        let mut child: BTreeMap<String, String> =
            launch.env.own.into_iter().chain(run_variables()).collect();
        leave_run("opencode", &mut child);
        assert_eq!(
            serde_json::from_str::<Value>(&child[OPENCODE_CLI_CONFIG]).unwrap(),
            json!({ "plugins": ["mine"], "theme": "dark", "tabs": disabled_tabs_with_mode })
        );
        for (file, text) in [
            ("cli.json", "{not json"),
            ("cli.json", r#"{"plugins": "one"}"#),
        ] {
            std::fs::write(config.join(file), text).unwrap();
            let launch = start(
                rule("opencode"),
                &words(&["x"]),
                Some(&report()),
                None,
                &home_environment(&home, &[]),
                PERSON,
            );
            assert!(
                !launch.captures && opencode_overlay(&launch).is_none(),
                "{text}: the person's configuration stays as it is"
            );
        }
    }

    /// An option Facade Framework sets or decides is refused in every spelling the CLI takes:
    /// alone with its value, after `=`, a short one with its value attached, an alias.
    #[test]
    fn an_option_facade_sets_or_decides_is_refused_in_every_spelling_its_cli_takes() {
        assert_eq!(
            refused(
                "opencode",
                &["--yolo", "--dangerously-skip-permissions", "-sabc"]
            ),
            ["0:--yolo", "1:--dangerously-skip-permissions", "2:-s"]
        );
    }

    /// Each option in a run of short ones is checked, up to one that takes the rest as its value.
    #[test]
    fn runs_of_short_options_are_read_as_their_cli_reads_them() {
        assert_eq!(refused("opencode", &["-cs", "abc"]), ["0:-c"]);
    }

    /// The CLI takes a model and an effort in its own spelling (SET-12). OpenCode takes neither
    /// from Facade Framework.
    #[test]
    fn a_model_and_an_effort_go_in_the_cli_s_own_spelling() {
        assert!(choice_args("opencode", Some("m"), Some("high")).is_empty());
    }

    /// A start's own words choose a model or an effort in any spelling the CLI reads, but never
    /// inside another option's value or after the end of the options (SET-12).
    #[test]
    fn a_start_s_own_words_choose_a_model_or_an_effort_in_the_cli_s_spelling() {
        assert_eq!(chosen("opencode", &["--model", "m"]), (false, false));
    }

    /// What a launch added to its CLI's environment comes out again, and what the person set
    /// stays: Facade Framework's server comes out of the person's own OpenCode configuration.
    #[test]
    fn what_a_launch_added_to_the_environment_comes_out_again() {
        let mine =
            r#"{"permission":{"*":"ask"},"mcp":{"mine":{"type":"local"}},"instructions":[]}"#;
        assert!(adds_to_environment("opencode", &[("PATH", "/bin")]));
        assert!(adds_to_environment(
            "opencode",
            &[("OPENCODE_CONFIG_CONTENT", mine)]
        ));
    }

    /// A person's start or resume with YOLO adds the rule's work arguments and settings.
    #[test]
    fn person_yolo_adds_the_work_arguments_and_settings() {
        yolo_adds("opencode", &["--auto"], None);
    }

    /// The launch notes say what gives the run the tools and reports its session.
    #[test]
    fn the_notes_describe_the_launch() {
        for launch in describes(
            "opencode",
            "--standalone",
            None,
            &[
                "Added --standalone.",
                "session plugin",
                "Configured the facade MCP server",
            ],
        ) {
            assert_eq!(launch.tools, facade_server());
        }
    }

    #[test]
    fn a_resume_names_the_session_first_and_keeps_no_words_of_the_earlier_start() {
        let opencode = "ses_2b9cfe1a7dffRm6kVzQe7xXn3d";
        let home = home_environment(Path::new(&by_system("/nowhere", r"C:\nowhere")), &[]);
        let launch = resume(
            rule("opencode"),
            opencode,
            &[],
            Some(&report()),
            None,
            &home,
            PERSON,
        )
        .unwrap();
        assert_eq!(
            launch.command,
            words(&["opencode", "--session", opencode, "--standalone"])
        );
        assert!(launch.captures);
    }

    /// OpenCode gives the run's inline entry precedence over a `facade` server of the person's
    /// own, in any of their configurations, so the run is given the tools.
    #[test]
    fn a_facade_server_of_the_person_s_own_withholds_no_tools() {
        let own = OwnServer::new("opencode");
        let mine = r#"{ "type": "local", "command": ["mine"] }"#;
        let user = ".config/opencode/opencode.jsonc";
        own.write_home(user, &format!("// mine\n{}", servers("mcp", mine)));
        own.given(&[]);
        std::fs::remove_file(own.home.join(user)).unwrap();
        let project = own.cwd.join("opencode.json");
        write(project.clone(), &servers("mcp", mine));
        own.given(&[]);
        std::fs::remove_file(project).unwrap();
        own.given(&[("OPENCODE_CONFIG_CONTENT", &servers("mcp", mine))]);
        let facade_mcp = r#"{ "type": "local", "command": ["/usr/local/bin/facade-mcp"] }"#;
        own.write_home(
            ".config/opencode/opencode.json",
            &servers("mcp", facade_mcp),
        );
        own.given(&[]);
    }
}
