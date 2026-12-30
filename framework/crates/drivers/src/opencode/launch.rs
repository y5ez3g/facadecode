//! What a run adds to OpenCode's inline configurations, which also hold the person's own: Facade
//! Framework's server with its tools allowed, and the plugin that reports the session. An agent
//! that the run starts gets the person's alone.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use facade_base::files::same_path;
use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::system::{env_var, home_folder_in};
use facade_kernel::interface::Env;
use facade_kernel::interface::launch::{Launch, LaunchPlan, Run};
use facade_kernel::interface::mcp::{RUN_TOKEN, Relay, SERVER, launcher};
use serde_json::{Map, Value, json};

use super::Driver;

impl Launch for Driver {
    /// Adds the run's tools to OpenCode's inline configuration, and the plugin that reports the
    /// run's session to its CLI configuration, both as settings that a child launch undoes.
    /// OpenCode starts its servers with its own environment, so the server finds its credential in
    /// `FACADE_RUN_TOKEN` there and the inline configuration holds none.
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        let tools = plan.give_tools(run, |relay| {
            Ok((wiring(&relay, run.env)?, relay.credential.to_owned()))
        });
        if let Some(file) = run.session_file
            && let Some(plugin) = plugin(run.folder, file, run.env)
        {
            let (name, value) = plugin.variable;
            plan.env.settings.insert(name, value);
            plan.files.extend(plugin.files);
            plan.captures = true;
        }
        if let Some((config, credential)) = tools {
            plan.env.own.insert(RUN_TOKEN.into(), credential);
            plan.env.settings.insert(CONFIG_VARIABLE.into(), config);
        }
        Ok(())
    }
}

/// The variable that holds OpenCode's inline configuration.
const CONFIG_VARIABLE: &str = "OPENCODE_CONFIG_CONTENT";

/// The permission pattern covering every tool of the server.
const TOOL_ACTION: &str = "facade_*";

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

/// A local command array with a positive enable flag.
fn entry(relay: &Relay) -> Value {
    entry_with_status(relay, "enabled", true)
}

fn native_entry(relay: &Relay) -> Value {
    entry_with_status(relay, "disabled", false)
}

fn entry_with_status(relay: &Relay, key: &str, status: bool) -> Value {
    let (program, arguments) = launcher(relay.program);
    let mut command = vec![json!(program)];
    command.extend(arguments.iter().map(|argument| json!(argument)));
    json!({
        "type": "local",
        "command": command,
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
    // Another run's session plugin reports that run's session, never this one's.
    let own = folder.join(PLUGIN_FOLDER);
    let runs = folder.parent().and_then(|agent| agent.parent());
    plugins.retain(|plugin| {
        let Some(path) = plugin.as_str().map(Path::new) else {
            return true;
        };
        path == own || !runs.is_some_and(|runs| added_by_run(path, PLUGIN_FOLDER, runs))
    });
    plugins.push(json!(own.to_string_lossy()));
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

/// Whether `path` identifies a file or folder added by a run. The path must have the form
/// `<runs>/<agent>/<run>/<name>`, where `name` is relative to the run folder. No component below
/// `runs` may be `..` or a symbolic link.
fn added_by_run(path: &Path, name: &str, runs: &Path) -> bool {
    let below = Path::new(name).components().count() + 2;
    let levels: Vec<&Path> = path.ancestors().take(below + 1).collect();
    let [.., _, _, root] = levels[..] else {
        return false;
    };
    path.ends_with(name)
        && same_path(root, runs)
        && (levels.iter().take(below))
            .all(|level| level.file_name().is_some() && !level.is_symlink())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use facade_kernel::interface::environment::restore_settings;
    use facade_kernel::interface::launch::{CommandLine, GivenTools};
    use facade_kernel::interface::mcp::launcher;
    use serde_json::{Value, json};

    use super::*;
    use crate::test_support::{
        OwnServer, PERSON, RUN_TOKEN, SessionReport, adds_to_environment, applied,
        built_in as rule, by_system, choice_args, chosen, file_of, given_tools, home_environment,
        in_run, json_of, launch, refused, report, reports_its_session, restored_child, resume,
        run_variables, scratch, servers, start, test_server, words, write, writes_session,
        yolo_adds,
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
            let config = launch.env.settings.get("OPENCODE_CLI_CONFIG_CONTENT");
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
    /// configuration, with the launch applied to it. Writes the run's files under `runs` in a run
    /// folder for `agent`.
    fn run_in(runs: &Path, agent: &str, theirs: Option<&str>) -> Env {
        let folder = runs.join(agent).join("1f");
        let person = theirs.map(|theirs| (CONFIG_VARIABLE, theirs));
        let base = home_environment(runs, person.as_slice());
        let credential = format!("{agent:0>64}");
        let mut server = test_server(Path::new("/nowhere/project"), &folder);
        server.credential = &credential;
        let file = folder.join("session");
        let session = SessionReport {
            file: &file,
            ..report()
        };
        let cli = rule("opencode");
        let launch = start(cli, &[], Some(&session), Some(&server), &base, PERSON);
        for (name, text) in &launch.files {
            write(folder.join(name), text);
        }
        applied(&base, launch.env)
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
            let given = run.get(CONFIG_VARIABLE).map(String::as_str);
            assert_ne!(given, original, "the run adds its server");
            let mut child = run.clone();
            restore_settings(&mut child);
            assert_eq!(child.get(CONFIG_VARIABLE).map(String::as_str), original);

            let mut edited = run;
            let replacement = r#"{ "permission": "ask" }"#;
            edited.insert(CONFIG_VARIABLE.into(), replacement.into());
            restore_settings(&mut edited);
            assert_eq!(edited[CONFIG_VARIABLE], replacement);
        }
    }

    /// Checks that after a run ends, a child launch restores the person's configuration from the
    /// record in its own environment; no run file is read (START-57).
    #[test]
    fn opencode_child_launch_keeps_the_person_s_configuration_when_the_run_file_is_gone() {
        let runs = scratch("opencode-ended");
        let original = json!({"mcp": {"servers": {"qa-data": {"command": ["mine"]}}}}).to_string();
        let mut child = run_in(&runs, "a1", Some(&original));
        std::fs::remove_dir_all(runs.join("a1")).unwrap();
        restore_settings(&mut child);
        assert_eq!(child[CONFIG_VARIABLE], original);
    }

    /// Checks that a child launch unsets an inline configuration whose record in
    /// `FACADE_LAUNCH_ENV` it cannot read, as an earlier version's run left it: its credentialed
    /// server entry reaches nobody (SEC-22, START-57).
    #[test]
    fn sec_22_a_child_launch_unsets_a_configuration_whose_record_it_cannot_read() {
        let runs = scratch("opencode-edited");
        let run = run_in(&runs, "a1", Some(r#"{"theme":"mine"}"#));
        let mut child = run.clone();
        child.insert(
            "FACADE_LAUNCH_ENV".into(),
            json!({ CONFIG_VARIABLE: { "run": runs.join("a1/1f"), "fingerprint": "old" } })
                .to_string(),
        );
        restore_settings(&mut child);
        assert!(!child.contains_key(CONFIG_VARIABLE), "{child:?}");
    }

    /// Checks that the run's credential reaches its server through `FACADE_RUN_TOKEN` in the
    /// run's own environment, never in the inline configuration or its records (SEC-22,
    /// START-57). The inline configuration the launch adds is a setting, recorded with the
    /// person's previous value. Every program in the run can read the record, so it holds no
    /// credential.
    #[test]
    fn the_run_s_credential_reaches_its_server_through_the_token_variable() {
        let theirs = r#"{"theme":"mine"}"#;
        let launch = launch("opencode", &[], &[(CONFIG_VARIABLE, theirs)]);
        assert_eq!(
            launch.env.own.get("FACADE_RUN_TOKEN").map(String::as_str),
            Some(RUN_TOKEN)
        );
        assert!(launch.env.records.is_empty());
        assert!(!launch.env.settings[CONFIG_VARIABLE].contains(RUN_TOKEN));
        let restored = restored_child(
            &BTreeMap::from([(CONFIG_VARIABLE.to_owned(), theirs.to_owned())]),
            launch.env,
        );
        assert_eq!(restored[CONFIG_VARIABLE], theirs);
    }

    /// START-57. A child run keeps a `facade` server of the person's in OpenCode's inline
    /// configuration, in the map or in the native list, with its permission, where the run had no
    /// tools and so added no setting of its own. On Windows too, where the variable's name is
    /// read in any case.
    #[test]
    fn start_57_a_child_run_keeps_a_facade_server_of_the_person_s() {
        for theirs in [
            r#"{"mcp":{"facade":{"command":["mine"]}},"permission":{"facade_*":"ask"}}"#,
            r#"{"mcp":{"servers":{"facade":{"command":["mine"]}}},"permission":{"facade_*":"ask"}}"#,
        ] {
            for name in [CONFIG_VARIABLE, "OpenCode_Config_Content"] {
                let mut child: BTreeMap<String, String> = run_variables().into_iter().collect();
                child.insert(name.into(), theirs.into());
                restore_settings(&mut child);
                assert_eq!(child.get(name).map(String::as_str), Some(theirs), "{name}");
            }
        }
    }

    /// Checks that a run leaves another run's session plugin out of its CLI configuration,
    /// and keeps the person's own plugins in order (START-57).
    #[test]
    fn start_57_a_run_leaves_out_another_run_s_session_plugin() {
        let other = "/home/.facade/framework/runs/a2/1f/facade-session";
        let theirs = format!(r#"{{"plugins":["/mine/facade-session","{other}"]}}"#);
        let home = scratch("opencode-other-run");
        let environment = home_environment(&home, &[(CLI_CONFIG_VARIABLE, &theirs)]);
        let cli = rule("opencode");
        let launch = start(cli, &[], Some(&report()), None, &environment, PERSON);
        let overlay = opencode_overlay(&launch).unwrap();
        assert_eq!(
            overlay["plugins"],
            json!(["/mine/facade-session", in_run("facade-session")])
        );
    }

    #[test]
    fn opencode_gets_the_server_in_the_person_s_own_inline_configuration_after_their_rules() {
        let config = |launch: &CommandLine| -> Value {
            serde_json::from_str(&launch.env.settings["OPENCODE_CONFIG_CONTENT"]).unwrap()
        };
        let alone = config(&launch("opencode", &[], &[]));
        let (program, arguments) = launcher("/opt/facade-mcp");
        let mut expected = vec![json!(program)];
        expected.extend(arguments.iter().map(|argument| json!(argument)));
        assert_eq!(alone["mcp"]["facade"]["command"], json!(expected));
        assert_eq!(
            alone["mcp"]["facade"]["environment"],
            json!({ "FACADE_HOME": "/home/.facade" }),
            "OpenCode does not fill in a variable's name here, and passes its own environment on"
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
        let mut base: Env = run_variables().into_iter().collect();
        base.insert(
            "OPENCODE_CONFIG_CONTENT".into(),
            r#"{"permission":"ask"}"#.into(),
        );
        let started = restored_child(&base, one.env);
        assert_eq!(
            started["OPENCODE_CONFIG_CONTENT"],
            r#"{"permission":"ask"}"#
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
        assert_eq!(projected.tools, GivenTools::Injected);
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
            json!(expected)
        );
        assert_eq!(inline["mcp"]["servers"]["facade"]["disabled"], false);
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
            (&GivenTools::Injected, alone.clone()),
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
            !unreadable
                .env
                .settings
                .contains_key("OPENCODE_CONFIG_CONTENT"),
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
        let inline = started.env.settings["OPENCODE_CONFIG_CONTENT"].clone();
        let config: Value = serde_json::from_str(&inline).unwrap();
        assert_eq!(config["permission"].get("*").is_some(), windows, "{config}");

        let plugins = format!(
            r#"{{"plugins":["mine",{}]}}"#,
            json!(in_run("facade-session"))
        );
        let mixed_cli = "OpenCode_CLI_Config_Content";
        let base: Env = [
            (mixed.to_owned(), inline.clone()),
            (mixed_cli.to_owned(), plugins.clone()),
        ]
        .into_iter()
        .collect();
        let child = restored_child(&base, started.env);
        if windows {
            assert_eq!((child.get(mixed), child.get(mixed_cli)), (None, None));
            assert_eq!(child["OPENCODE_CONFIG_CONTENT"], r#"{"permission":"ask"}"#);
            assert_eq!(child["OPENCODE_CLI_CONFIG_CONTENT"], plugins);
        } else {
            assert_eq!((&child[mixed], &child[mixed_cli]), (&inline, &plugins));
            assert!(!child.contains_key("OPENCODE_CONFIG_CONTENT"));
            assert!(!child.contains_key("OPENCODE_CLI_CONFIG_CONTENT"));
        }
    }

    /// OpenCode keeps the person's instructions both for this run and for any agent it starts.
    #[test]
    fn opencode_keeps_the_person_s_instructions() {
        let opencode = launch(
            "opencode",
            &[],
            &[("OPENCODE_CONFIG_CONTENT", r#"{"instructions":["mine.md"]}"#)],
        );
        let mut base: Env = run_variables().into_iter().collect();
        base.insert(
            "OPENCODE_CONFIG_CONTENT".into(),
            r#"{"instructions":["mine.md"]}"#.into(),
        );
        let child = restored_child(&base, opencode.env);
        assert_eq!(
            child["OPENCODE_CONFIG_CONTENT"], r#"{"instructions":["mine.md"]}"#,
            "an agent it starts gets the person's alone"
        );
    }

    /// OpenCode's CLI configuration for one start, read after its configuration files.
    const OPENCODE_CLI_CONFIG: &str = "OPENCODE_CLI_CONFIG_CONTENT";

    /// The CLI configuration a launch gives OpenCode, if any.
    fn opencode_overlay(launch: &CommandLine) -> Option<Value> {
        let text = launch.env.settings.get(OPENCODE_CLI_CONFIG)?;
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
        // A child launch restores the person's own CLI configuration variables: this run added
        // none of its own here, so the variable is absent and the person's files apply.
        let base: Env = run_variables().into_iter().collect();
        let child = restored_child(&base, launch.env);
        assert!(!child.contains_key(OPENCODE_CLI_CONFIG), "{child:?}");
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
