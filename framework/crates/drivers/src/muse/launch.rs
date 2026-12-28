//! What a run adds to Muse Code's options: Facade Framework's server, or a `facade` server of the
//! person's that serves the run, with the run's instructions, the hooks that approve its tools and
//! report its session, after the person's own hooks in one `-c hooks=` argument. A `facade` server
//! of another installation gives the run's another name. Muse Code saves an effort it is started
//! with, so a run's effort goes to it as temporary overrides of the saved ones, and a launch that
//! cannot carry them is refused.
//! If Muse Code cannot start with both the existing `facade` server and the run's server,
//! the launch continues without Facade Framework tools.

use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use facade_base::files::same_path;
use facade_base::jsonc;
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::programs::{
    encoded_powershell, on_path, powershell_word, program_name, program_of, shell_word,
};
use facade_base::system::{SYSTEM, System, env_var, same_variable};
use facade_kernel::interface::arguments::{ArgsGrammar, Written, without_spans};
use facade_kernel::interface::launch::{
    FilePart, GivenTools, INSTRUCTIONS_FILE, Launch, LaunchOrigin, LaunchPlan, NoteAt, Run,
    RunServer, Setting,
};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, Relay, SERVER};
use serde_json::{Value, json};

use super::tools::hook_command_words;
use super::{Driver, MANAGED_ALIAS, MANAGED_SERVER, settings_file};

impl Launch for Driver {
    /// The tools, by where the run's `facade` server comes from; the hook at a session's start,
    /// which reports the session and gives the model the run's instructions; the effort, kept to
    /// this run; and the run's hooks after the person's own.
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        let mut hooks = Vec::new();
        if let Some(tools) = plan.give_tools(run, |relay| tools(run, &relay)) {
            plan.args.tools = tools.args;
            let instructions = (INSTRUCTIONS_FILE.into(), tools.instructions);
            plan.files.push((FilePart::Tools, instructions));
            plan.tools = GivenTools::Injected {
                server: tools.server,
                config: tools.config,
            };
            if let Some(note) = tools.note {
                plan.note(NoteAt::Warning, note);
            }
            hooks = tools.hooks;
        }
        let start_hook = (run.session_file).map(|file| start_hook(run, file, plan.tools.given()));
        let reports = start_hook.is_some();
        hooks.extend(start_hook.map(|hook| ("SessionStart".into(), hook)));
        // The person's settings are read where the run has the tools, reports its session or has
        // YOLO on.
        let reads = run.relay.is_some() || reports || run.yolo;
        let effort = scope_effort(run, &mut plan.args.words, reads.then_some(run.cwd));
        plan.args.late = effort.map_err(|why| scoped_effort_error(why, run.origin))?;
        let grammar = run.profile().arguments();
        if !hooks.is_empty()
            && let Some((args, words)) = settings(grammar, &hooks, &plan.args.words, run.env)
        {
            plan.args.settings = args;
            plan.args.words = words;
            plan.captures = reports;
        }
        #[cfg(windows)]
        check_wrapper(run, plan)?;
        Ok(())
    }

    fn setting(&self, option: &str, value: Option<&str>) -> Option<Setting> {
        let text = value.filter(|_| CONFIG.contains(&option))?;
        let (key, value) = key_and_value(text);
        let string = || serde_json::from_str(value?).ok();
        match key {
            "" => None,
            "model" => Some(Setting::Model(string())),
            EFFORT => Some(Setting::Effort(string())),
            _ => (MANAGED.iter().any(|own| same_or_nested(own, key)))
                .then(|| Setting::Managed(key.to_owned())),
        }
    }
}

/// Options for overriding Muse Code settings, as in `-c key=value`.
const CONFIG: [&str; 2] = ["-c", "--config"];

/// The configuration keys that Facade Framework sets for a run.
const MANAGED: [&str; 4] = ["mcpServers.facade", "model", EFFORT, MODEL_EFFORTS];

/// A Muse Code `-c key=value` override, including its argument index and the number of arguments it
/// spans.
struct Override {
    index: usize,
    span: usize,
    key: String,
    value: Option<String>,
}

/// Returns configuration overrides in the order they appear in `words`. Accepts all forms Muse Code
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

/// The parts of a configuration key: `mcpServers."a.b".command` is `mcpServers`, `a.b`, `command`.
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

/// Builds the session start command that reports the session to `file`. If `instructs` is true, the
/// hook also supplies the run's managed instructions to the model (START-5).
fn start_hook(run: &Run, file: &Path, instructs: bool) -> String {
    let args = ["--cli", &run.profile().catalog.cli, "--instructions"];
    let args = &args[..if instructs { 3 } else { 2 }];
    hook(run, "session-start", Some(file), args, None)
}

/// Builds the command `facade hook <event> [<file>] <args> --home <home>`. Muse Code omits the
/// run's variables from the hook's environment, so the command sets `FACADE_AGENT` when available
/// and passes any alternate MCP server name supplied in `server`.
fn hook(
    run: &Run,
    event: &str,
    file: Option<&Path>,
    args: &[&str],
    server: Option<&str>,
) -> String {
    let agent = (run.relay.as_ref()).map(|relay| ("FACADE_AGENT", relay.agent));
    let server = server.map(|name| (MANAGED_SERVER, name));
    let variables = agent.into_iter().chain(server);
    let file = file.map(Path::to_string_lossy);
    match SYSTEM {
        System::Unix => {
            let set = |(name, value)| format!("{name}={} ", shell_word(value));
            let variables: String = variables.map(set).collect();
            let file = file.map(|file| shell_word(&file) + " ").unwrap_or_default();
            let (facade, home) = (shell_word(run.facade), shell_word(run.home));
            let args = args.join(" ");
            format!("{variables}{facade} hook {event} {file}{args} --home {home}")
        }
        System::Windows => {
            let set = |(name, value)| format!("$env:{name}={}; ", powershell_word(value));
            let variables: String = variables.map(set).collect();
            let words = [run.facade, "hook", event].into_iter();
            let words = words.chain(file.as_deref()).chain(args.iter().copied());
            let words = words.chain(["--home", run.home]).map(powershell_word);
            let words = words.collect::<Vec<_>>().join(" ");
            encoded_powershell(&format!("{variables}& {words}; exit $LASTEXITCODE"))
        }
    }
}

/// What the run's tools add to its launch.
struct RunTools {
    /// The argument that registers the run's server, where the run has one of its own.
    args: Vec<String>,
    /// The server that gives the run its tools.
    server: RunServer,
    /// The person's configuration file whose `facade` server serves the run.
    config: Option<PathBuf>,
    /// The hooks that approve the run's tools, each an event and its command.
    hooks: Vec<(String, String)>,
    /// The run's instructions.
    instructions: String,
    /// Why the run's server takes another name.
    note: Option<String>,
}

/// The run's tools, by where its `facade` tools come from.
fn tools(run: &Run, relay: &Relay) -> Result<RunTools, String> {
    match server_choice(run, relay)? {
        ServerChoice::Added => Ok(server(run, relay, true, SERVER)),
        ServerChoice::Reused(file) => Ok(RunTools {
            server: RunServer::Reused,
            config: Some(file),
            ..server(run, relay, false, SERVER)
        }),
        ServerChoice::Renamed { name, file } => {
            let mut tools = server(run, relay, true, &name);
            let grammar = run.profile().arguments();
            settings(grammar, &tools.hooks, run.words, run.env)
                .ok_or("Could not add a hook for this Muse Code run to block tools from the other Facade Framework installation")?;
            tools.note = Some(format!(
                "Registered the {name} MCP server for this run because the facade entry in {} points to another Facade Framework installation. A hook blocks that installation's tools for this run.",
                file.display(),
            ));
            Ok(tools)
        }
    }
}

/// START-67: Muse Code refuses to start on a value in a server's `env` that is not one whole
/// `${NAME}` of a variable set in its own environment, which holds the run's home (START-1).
fn entry(relay: &Relay) -> Value {
    json!({
        "command": relay.program,
        "args": [RUN_CREDENTIAL_ARG, relay.credential],
        "env": { "FACADE_HOME": "${FACADE_HOME}" },
        "mode": "optional",
    })
}

/// Configures the run's tools to use the MCP server named `name`. If `added` is true, the run
/// registers the server itself.
fn server(run: &Run, relay: &Relay, added: bool, name: &str) -> RunTools {
    let entry = || format!("mcpServers.{name}={}", entry(relay));
    let args = added.then(|| vec!["-c".into(), entry()]);
    let renamed = (name != SERVER).then_some(name);
    let approve = hook(run, "approve", None, &[&run.profile().catalog.cli], renamed);
    let mut hooks = vec![("PermissionRequest".into(), approve.clone())];
    let instructions = if renamed.is_some() {
        hooks.push(("PreToolUse".into(), approve));
        let prefix = format!("mcp__{name}__");
        format!(
            "Use only the `{name}` MCP server for Facade Framework tools in this run. Tool names \
             start with `{prefix}`.\nThe `facade` server and its `mcp__facade__` tools belong to \
             another installation.\nReply with `{prefix}send_message`. Call `{prefix}read_messages` \
             only after a notice says a message could not be typed into your input.\n\n{}",
            with_tool_names(relay.instructions, &prefix)
        )
    } else {
        relay.instructions.to_owned()
    };
    RunTools {
        args: args.unwrap_or_default(),
        server: renamed.map_or(RunServer::Default, |name| RunServer::Named(name.into())),
        config: None,
        hooks,
        instructions,
        note: None,
    }
}

/// Adds Muse Code's `prefix` to the tool names in the managed `instructions`. Leaves the last line,
/// which describes the run, unchanged.
fn with_tool_names(instructions: &str, prefix: &str) -> String {
    let Some((told, facts)) = instructions.rsplit_once('\n') else {
        return instructions.to_owned();
    };
    let tools = ["send_message", "read_messages", "start_agent"].into_iter();
    let told = tools.fold(told.to_owned(), |text, tool| {
        text.replace(tool, &format!("{prefix}{tool}"))
    });
    format!("{told}\n{facts}")
}

// The run's effort goes to Muse Code as temporary overrides of the efforts it saved, and a launch
// that cannot carry them is refused.

const EFFORT: &str = "reasoning_effort";

const MODEL_EFFORTS: &str = "model_reasoning_efforts";

/// Why Muse Code cannot keep an effort choice to this run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UnscopedEffort {
    /// The run's model is not known.
    MissingModel,
    /// Muse Code's settings hold no effort for the run's to override.
    MissingSavedEffort,
    /// Muse Code's settings, or an override the person gave, cannot be read.
    Unavailable,
}

/// The arguments that keep the effort the person or agent chose to this run, none where they chose
/// none, or why Muse Code cannot keep it there.
fn scope_effort(
    run: &Run,
    words: &mut Vec<String>,
    cwd: Option<&Path>,
) -> Result<Vec<String>, UnscopedEffort> {
    let [model, Some(effort)] = run.cli.values_in(words) else {
        return Ok(Vec::new());
    };
    let grammar = run.profile().arguments();
    let flags = ["--effort", "--reasoning-effort"].map(|flag| grammar.found(words, flag));
    let config = overrides(grammar, words).unwrap_or_default();
    let flagged = flags
        .iter()
        .flatten()
        .map(|given| (given.index, given.span));
    let configured = config
        .iter()
        .filter(|given| matches!(given.key.as_str(), EFFORT | MODEL_EFFORTS))
        .map(|given| (given.index, given.span));
    *words = without_spans(words, flagged.chain(configured));
    let previous = config.iter().rev().find(|given| given.key == MODEL_EFFORTS);
    let prepare = || {
        let settings = cwd
            .and_then(|cwd| user_settings(cwd, run.env))
            .ok_or(UnscopedEffort::Unavailable)?;
        let model = model
            .as_deref()
            .or_else(|| settings.get("model")?.as_str())
            .filter(|model| !model.trim().is_empty() && !model.contains('$'))
            .ok_or(UnscopedEffort::MissingModel)?;
        // Without an effort in its own settings, Muse reselects the native default after startup,
        // even when it initially accepted the temporary overrides.
        let has_saved_effort = settings.get(EFFORT).is_some_and(is_effort)
            || settings[MODEL_EFFORTS]
                .as_object()
                .is_some_and(|efforts| efforts.values().any(is_effort));
        if !has_saved_effort {
            return Err(UnscopedEffort::MissingSavedEffort);
        }
        let mut efforts: BTreeMap<String, String> = if let Some(given) = previous {
            let value = given.value.as_deref().ok_or(UnscopedEffort::Unavailable)?;
            serde_json::from_str(value).map_err(|_| UnscopedEffort::Unavailable)?
        } else {
            match settings.get(MODEL_EFFORTS) {
                None | Some(Value::Null) => BTreeMap::new(),
                Some(value) => serde_json::from_value(value.clone())
                    .map_err(|_| UnscopedEffort::Unavailable)?,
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
    prepare()
}

fn is_effort(value: &Value) -> bool {
    matches!(
        value.as_str(),
        Some("none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra")
    )
}

fn scoped_effort_error(why: UnscopedEffort, origin: LaunchOrigin) -> ErrorBody {
    let (model, example, effort) = match origin {
        LaunchOrigin::Agent => ("model", "muse-ember-1.0", "effort"),
        LaunchOrigin::Person => ("--model", "--model muse-ember-1.0", "--effort"),
    };
    match why {
        UnscopedEffort::MissingModel => ErrorBody::invalid_argument(format!(
            "Muse Code sets effort per model, but Facade Framework could not determine the model for this run. Set {model} (for example, {example}), or omit {effort} to use Muse Code's own setting."
        )),
        UnscopedEffort::MissingSavedEffort => ErrorBody::new(
            Reason::Unsupported,
            format!(
                "An effort setting must be saved in Muse Code before Facade Framework can override it for this run. Set one in Muse Code (for example, muse --effort low), or omit {effort} to use Muse Code's own setting."
            ),
        ),
        UnscopedEffort::Unavailable => ErrorBody::new(
            Reason::Unsupported,
            format!(
                "Facade Framework cannot override Muse Code's effort for this run. Omit {effort} to use Muse Code's own setting."
            ),
        ),
    }
}

/// START-21, START-30, SEC-23: a Muse batch wrapper cannot carry its per-run JSON. Refuse before
/// writing launch notes or sending the command to the keeper. The refusal needs no argument text.
/// Windows can pass the full argument list to any other program a run can start.
#[cfg(windows)]
fn check_wrapper(run: &Run, plan: &LaunchPlan) -> Result<(), ErrorBody> {
    let command = plan.command(run);
    let extension = Path::new(&command[0]).extension().unwrap_or_default();
    let is_wrapper = extension.eq_ignore_ascii_case("cmd") || extension.eq_ignore_ascii_case("bat");
    let quoted =
        || facade_base::programs::quoted_command(&command[0], &command[1..], run.env, run.cwd);
    if is_wrapper && quoted().is_err() {
        return Err(ErrorBody::new(
            Reason::Unsupported,
            "Muse Code's Windows batch wrapper uses cmd.exe, which cannot pass Facade Framework's settings for this run. Please reinstall Muse Code with its installer or add muse-bin-<version>.exe to PATH.",
        ));
    }
    Ok(())
}

// The `-c hooks=` argument that puts the run's hooks after the person's own, without Facade
// Framework's old guest hooks.

/// Muse Code's `-c hooks=` with Facade Framework's hooks `ours`, each an event and its command, after the
/// person's own: those of their own `-c hooks=` argument, or else their settings file's. Facade Framework's
/// guest hooks among them are left out: Muse Code would run them in the run without its
/// `FACADE_AGENT`, and they would take the run's session for a guest's. Returns the argument and
/// the person's words left. None where the person's hooks cannot be read.
fn settings(
    grammar: &ArgsGrammar,
    ours: &[(String, String)],
    words: &[String],
    environment: &BTreeMap<String, String>,
) -> Option<(Vec<String>, Vec<String>)> {
    let given: Vec<_> = overrides(grammar, words)?
        .into_iter()
        .filter(|given| given.key == "hooks")
        .collect();
    let mut hooks = match given.as_slice() {
        [] => match settings_file(environment).map(std::fs::read_to_string) {
            Some(Ok(text)) => jsonc::parse(&text)
                .ok()?
                .get("hooks")
                .cloned()
                .unwrap_or(json!({})),
            Some(Err(err)) if err.kind() != ErrorKind::NotFound => return None,
            _ => json!({}),
        },
        [given] => serde_json::from_str(given.value.as_deref()?).ok()?,
        _ => return None,
    };
    let events = hooks.as_object_mut()?;
    events.retain(|_, groups| {
        let Some(list) = groups.as_array_mut().filter(|list| !list.is_empty()) else {
            return true;
        };
        list.retain(|group| !guest_group(group));
        !list.is_empty()
    });
    for (event, command) in ours {
        let group = json!({ "hooks": [{ "type": "command", "command": command, "timeout": 5 }] });
        let groups = events.entry(event.as_str()).or_insert_with(|| json!([]));
        groups.as_array_mut()?.push(group);
    }
    let rest = without_spans(words, given.iter().map(|given| (given.index, given.span)));
    Some((vec!["-c".into(), format!("hooks={hooks}")], rest))
}

/// START-29. Keep a group intact if even one command belongs to the person.
fn guest_group(group: &Value) -> bool {
    group["hooks"].as_array().is_some_and(|hooks| {
        !hooks.is_empty()
            && hooks
                .iter()
                .all(|hook| hook["command"].as_str().is_some_and(guest_hook))
    })
}

/// Earlier installations used a shell command or encoded PowerShell, with an optional Facade home.
fn guest_hook(command: &str) -> bool {
    let Some(words) = hook_command_words(command) else {
        return false;
    };
    let words = match words.as_slice() {
        [first, rest @ ..] if first.starts_with("FACADE_HOME=") => rest,
        other => other,
    };
    let command: Vec<_> = words.iter().map(String::as_str).collect();
    match command.as_slice() {
        [program, "hook", "approve", "muse"]
        | [
            program,
            "hook",
            "session-start" | "prompt" | "turn-end" | "idle" | "session-end",
            "--cli",
            "muse",
        ] => program_name(Path::new(program)) == "facade",
        _ => false,
    }
}

/// The person's Muse Code settings, read as Muse Code reads them: an empty object where there is no
/// settings file, none where it cannot be read.
fn user_settings(cwd: &Path, environment: &BTreeMap<String, String>) -> Option<Value> {
    let Some(file) = settings_file(environment) else {
        return Some(json!({}));
    };
    match std::fs::read_to_string(cwd.join(file)) {
        Ok(text) => jsonc::parse(&text).ok().filter(Value::is_object),
        Err(error) if error.kind() == ErrorKind::NotFound => Some(json!({})),
        Err(_) => None,
    }
}

/// Where the run's `facade` tools come from.
enum ServerChoice {
    /// No configuration names a `facade` server: the run adds its own.
    Added,
    /// The `facade` server that this configuration file names serves the run.
    Reused(PathBuf),
    /// The person's settings, in `file`, name a `facade` server of another installation: the run's
    /// server takes `name`, and a hook blocks the other installation's tools.
    Renamed { name: String, file: PathBuf },
}

/// Where the run's `facade` tools come from, by the `facade` server that Muse Code's settings or a
/// project MCP file names, or why the run cannot start with them.
fn server_choice(run: &Run, relay: &Relay) -> Result<ServerChoice, String> {
    let (cwd, environment) = (run.cwd, run.env);
    let Some(source) = source(cwd, environment)? else {
        return Ok(ServerChoice::Added);
    };
    if let Some(user) = &source.settings
        && uses_foreign_installation(&user_servers(user)[SERVER], relay, cwd, environment)
    {
        let grammar = run.profile().arguments();
        let name = available_name(user, cwd, grammar, run.words)?;
        return Ok(ServerChoice::Renamed {
            name,
            file: source.file,
        });
    }
    Ok(ServerChoice::Reused(source.file))
}

/// The configuration file that names the `facade` server Muse Code would use.
struct Source {
    file: PathBuf,
    /// User settings if they provide the selected server. A project entry supplies its own config.
    settings: Option<Value>,
}

/// The configuration that supplies the effective Facade Framework server.
fn source(cwd: &Path, environment: &BTreeMap<String, String>) -> Result<Option<Source>, String> {
    let mut settings_server = None;
    let named = |file: &Path| {
        format!(
            "{} defines a {SERVER} server that conflicts with the Facade Framework server. Muse \
             Code cannot start with both servers. The configuration was left unchanged",
            file.display()
        )
    };
    if let Some(file) = settings_file(environment)
        && let Some(settings) = jsonc::read(&file)
        && let Some(entry) = settings
            .get("mcpServers")
            .or_else(|| settings.get("mcp_servers"))
            .and_then(|servers| servers.get(SERVER))
    {
        if !entry["command"].as_str().is_some_and(is_relay) {
            return Err(named(&file));
        }
        if entry["enabled"] == false {
            return Err(format!("{} disables the {SERVER} server", file.display()));
        }
        settings_server = Some(Source {
            file,
            settings: Some(settings),
        });
    }
    let mut project_server = None;
    for file in project_files(cwd) {
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                continue;
            }
            Err(err) => {
                let file = file.display();
                return Err(format!(
                    "Could not read {file}: {err}. The file was left unchanged"
                ));
            }
        };
        match project_config(&text) {
            Ok(config) => {
                if let Some(entry) = config["mcpServers"].get(SERVER) {
                    if !entry["command"].as_str().is_some_and(is_relay) {
                        return Err(named(&file));
                    }
                    if entry["enabled"] == false {
                        return Err(format!("{} disables the {SERVER} server", file.display()));
                    }
                    project_server.get_or_insert(Source {
                        file,
                        settings: None,
                    });
                }
            }
            Err(why) => {
                return Err(format!(
                    "{} {why}. Muse Code cannot start with the Facade Framework server while this \
                     project MCP file cannot be loaded. The file was left unchanged",
                    file.display()
                ));
            }
        }
    }
    Ok(project_server.or(settings_server))
}

/// Whether the file name of `program` identifies it as Facade Framework's relay.
fn is_relay(program: &str) -> bool {
    program_name(Path::new(program)) == "facade-mcp"
}

/// Lists the project MCP files Muse Code can read from `cwd`, nearest first.
fn project_files(cwd: &Path) -> impl Iterator<Item = PathBuf> {
    // Check each folder from `cwd` up to and including the repository root. Outside a repository,
    // check only `cwd`.
    let repository = cwd
        .ancestors()
        .position(|folder| folder.join(".git").exists());
    let folders = cwd.ancestors().take(repository.unwrap_or(0) + 1);
    folders.map(|folder| folder.join(".mcp.json"))
}

/// A project MCP file's `text` as Muse Code loads it, or why it cannot: text that is not plain JSON
/// (a byte order mark, a comment, a trailing comma, or nothing), no JSON object, an `mcpServers`
/// that is no object, or a server in it with neither or both of the `command` and `url` strings.
fn project_config(text: &str) -> Result<Value, String> {
    let config: Value = serde_json::from_str(text)
        .map_err(|_| "is not valid plain JSON, as required by Muse Code".to_string())?;
    if !config.is_object() {
        return Err("does not have a JSON object at the root".into());
    }
    match config.get("mcpServers") {
        None => {}
        Some(Value::Object(servers)) => {
            for (name, server) in servers {
                match (server["command"].is_string(), server["url"].is_string()) {
                    (true, true) => {
                        return Err(format!(
                            "defines server {name:?} with both a command string and a url string"
                        ));
                    }
                    (false, false) => {
                        return Err(format!(
                            "defines server {name:?} without a command string or a url string"
                        ));
                    }
                    _ => {}
                }
            }
        }
        Some(_) => return Err("has an mcpServers value that is not a JSON object".into()),
    }
    Ok(config)
}

fn user_servers(settings: &Value) -> &Value {
    settings
        .get("mcpServers")
        .unwrap_or(&settings["mcp_servers"])
}

fn uses_foreign_installation(
    configured: &Value,
    relay: &Relay,
    cwd: &Path,
    environment: &BTreeMap<String, String>,
) -> bool {
    let run_home = Path::new(relay.home);
    // Muse expands references such as ${FACADE_HOME:-path} inside the native process.
    if let Some(home) = server_variable(configured, "FACADE_HOME")
        .filter(|home| !home.contains("${") && !home.contains("$$"))
        .map(Path::new)
        && home.is_absolute()
        && !same_path(run_home, home)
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
        let path = server_variable(configured, "PATH").or_else(|| env_var(environment, "PATH"));
        on_path(command, path, cwd)
    } else {
        Some(cwd.join(resolved))
    };
    let Some(configured_path) = configured_path else {
        return false;
    };
    // The launchers in the Facade home are copies on Windows. On other systems they are links that
    // `same_path` follows.
    let is_copy = || {
        let mut folders = ["framework/bin", "core/bin"].iter();
        folders.any(|bin| same_path(&configured_path, &run_home.join(bin).join("facade-mcp.exe")))
    };
    !same_path(&configured_path, Path::new(relay.program)) && !(cfg!(windows) && is_copy())
}

/// Returns the string value of the variable named `name` in the server's `env` (START-29).
/// On Windows, the driver ignores ASCII case in variable names. On Unix, it matches them exactly.
fn server_variable<'a>(configured: &'a Value, name: &str) -> Option<&'a str> {
    configured["env"]
        .as_object()?
        .iter()
        .find(|(each, _)| same_variable(each, name))
        .and_then(|(_, value)| value.as_str())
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
    for file in project_files(cwd) {
        if let Some(project) = jsonc::read(&file) {
            add(user_servers(&project));
        }
    }
    let overrides = overrides(grammar, words).ok_or("Could not read Muse Code's launch options")?;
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
                MANAGED_ALIAS.to_string()
            } else {
                format!("{MANAGED_ALIAS}_{index}")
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

#[cfg(test)]
mod tests {
    use facade_base::texts::instructions::{Creator, ManagedRun, for_managed};
    use facade_kernel::interface::launch::CommandLine;

    use super::super::tests::{muse_hook, muse_session_hook, muse_start_hook};
    use super::*;
    use crate::test_support::{
        PERSON, RUN_TOKEN, Server, adds_to_environment, built_in, by_system, choice_args, chosen,
        config, describes, facade_server, given_tools, hook, hooks_name_the_registered_cli, launch,
        launch_in, launch_with_server, noted_values, recorded, refusal, refused, report,
        reports_its_session, scratch, server_named, start, test_server, words, write, yolo_adds,
    };

    /// The managed instructions use Muse Code's tool names. The line that describes the run stays
    /// unchanged.
    #[test]
    fn the_instructions_name_the_tools_as_muse_code_does() {
        let run = ManagedRun {
            folder: "/tmp/send_message",
            machine: "devbox",
            creator: Some(Creator::CommandLine),
            yolo: true,
        };
        let instructions = for_managed("a3@devbox", &run);
        let named = with_tool_names(&instructions, "mcp__facade_managed__");
        for tool in [
            "mcp__facade_managed__send_message(to=<address>, reply_to=its message number)",
            "mcp__facade_managed__start_agent",
        ] {
            assert!(named.contains(tool), "{named}");
        }
        let (_, facts) = instructions.rsplit_once('\n').unwrap();
        assert!(facts.contains("/tmp/send_message"), "{facts}");
        assert!(named.ends_with(&format!("\n{facts}")), "{named}");
    }

    /// START-18. The tools are part of its start.
    #[test]
    fn a_start_is_given_the_tools() {
        let tools = given_tools("muse");
        assert!(tools.given(), "{tools:?}");
    }

    /// START-16, START-5. The `hooks` override configures one `SessionStart` hook, which reports the
    /// run's session and gives the instructions.
    #[test]
    fn start_16_a_start_reports_its_session() {
        reports_its_session("muse", |launch| {
            let starts = &config(launch, "hooks")["SessionStart"];
            starts.as_array().is_some_and(|starts| starts.len() == 1)
                && starts[0]["hooks"][0]["command"] == *muse_start_hook()
        });
    }

    #[test]
    fn start_29_only_whole_groups_of_old_muse_hooks_are_removed() {
        let guest = json!({"command": "FACADE_HOME='/h' '/a b/facade' hook turn-end --cli muse"});
        let approve = json!({"command": "'/opt/facade' hook approve muse"});
        let cmd = json!({"command": r#"set "FACADE_HOME=/h" && @"/new/facade" hook turn-end --cli muse"#});
        assert!(guest_group(&json!({"hooks": [guest, approve, cmd]})));
        assert!(!guest_group(&json!({"hooks": []})));
        for other in [
            "/opt/facade hook prompt --cli claude",
            "/opt/notfacade hook prompt --cli muse",
            "/opt/facade hook prompt --cli muse; echo x",
            "/opt/facade hook prompt --cli muse extra",
            "/opt/facade hook other --cli muse",
            "/opt/facade hook approve --cli muse",
            "/opt/facade hook approve claude",
        ] {
            assert!(
                !guest_group(&json!({"hooks": [guest, {"command": other}]})),
                "{other}"
            );
        }
    }

    #[test]
    fn muse_reads_native_config_choices_with_a_native_launch_flag() {
        let muse = built_in("muse");
        let config = [r#"model="muse-ember-1.0""#, r#"reasoning_effort="max""#];
        assert_eq!(
            muse.values_in(&words(&["-c", config[0], "-c", config[1]])),
            [Some("muse-ember-1.0".into()), Some("max".into())]
        );
        assert_eq!(
            muse.values_in(&words(&[
                "--effort", "minimal", "-c", config[0], "-c", config[1]
            ])),
            [Some("muse-ember-1.0".into()), Some("minimal".into())]
        );
    }

    #[test]
    fn muse_code_gets_an_optional_server_for_the_run_and_hooks_with_its_environment() {
        let muse = launch("muse", &["--model", "m"], &[("HOME", "/nowhere/home")]);
        assert_eq!(muse.tools, facade_server());
        let entry = json!({
            "command": "/opt/facade-mcp", "args": [RUN_CREDENTIAL_ARG, RUN_TOKEN],
            "env": { "FACADE_HOME": "${FACADE_HOME}" }, "mode": "optional",
        });
        assert_eq!(
            config(&muse, "mcpServers.facade"),
            entry,
            "START-67: Muse Code takes only a whole reference to its own variable"
        );
        for (name, value) in config(&muse, "mcpServers.facade")["env"]
            .as_object()
            .unwrap()
        {
            assert_eq!(value, &json!(format!("${{{name}}}")), "{name}");
        }
        let hook = |command: &str| {
            json!({
                "hooks": [{ "type": "command", "command": command, "timeout": 5 }],
            })
        };
        let starts = hook(&muse_start_hook());
        let approves = hook(&muse_hook("approve muse", "'approve' 'muse'"));
        assert_eq!(
            config(&muse, "hooks"),
            json!({ "SessionStart": [starts], "PermissionRequest": [approves] }),
            "Facade Framework's tools approved where Muse Code would ask, and one hook that reports \
             the session and gives the instructions"
        );
        assert_eq!(
            muse.command[muse.command.len() - 2..],
            ["--model", "m"],
            "the person's words come last"
        );
        let given = [(
            INSTRUCTIONS_FILE.to_string(),
            "You are Facade agent #a3.".to_string(),
        )];
        assert_eq!(
            muse.files, given,
            "the run's instructions, which the hook gives"
        );
        assert!(muse.env.own.is_empty(), "nothing else, written nowhere");

        // The person's own hooks stay, before Facade Framework's: those of their settings file, comments and
        // all, or else those they pass.
        let home = scratch("musehooks");
        let theirs = json!({ "hooks": [{ "type": "command", "command": "mine" }] });
        write(
            home.join(".config/muse/settings.json"),
            &format!(
                "{{\n\t// mine\n\t\"hooks\": {{ \"SessionStart\": [{theirs}], \"Stop\": \
                 [{theirs}], }},\n}}\n"
            ),
        );
        let environment = [("HOME", home.to_str().unwrap())];
        let given = config(&launch("muse", &[], &environment), "hooks");
        assert_eq!(
            given,
            json!({
                "SessionStart": [theirs, starts], "Stop": [theirs],
                "PermissionRequest": [approves],
            })
        );
        let passed = launch(
            "muse",
            &[
                "-c",
                &format!("hooks={}", json!({ "Stop": [theirs] })),
                "go",
            ],
            &environment,
        );
        assert_eq!(
            config(&passed, "hooks"),
            json!({
                "Stop": [theirs], "SessionStart": [starts], "PermissionRequest": [approves],
            })
        );
        assert_eq!(
            passed
                .command
                .iter()
                .filter(|word| word.starts_with("hooks="))
                .count(),
            1,
            "theirs taken in: {:?}",
            passed.command
        );
        assert_eq!(passed.command.last().unwrap(), "go");
        // Hooks Facade Framework cannot read stay as they are, for Muse Code to say what is wrong: the run
        // then has no hook of Facade Framework's.
        let twice = launch("muse", &["-c", "hooks={}", "-c", "hooks={}"], &environment);
        assert_eq!(
            twice
                .command
                .iter()
                .filter(|word| word.starts_with("hooks="))
                .count(),
            2
        );
        write(home.join(".config/muse/settings.json"), "{ \"hooks\": ");
        let unread = launch("muse", &[], &environment);
        assert!(
            unread.tools == facade_server()
                && !unread.command.iter().any(|word| word.starts_with("hooks=")),
            "{:?}",
            unread.command
        );
        assert!(!unread.captures, "and reports no session");
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn muse_uses_a_temporary_effort_for_the_requested_or_saved_model() {
        let home = scratch("muse-effort");
        let xdg = home.join("settings");
        let prefs = xdg.join("muse/settings.json");
        let saved = json!({
            "model": "native-default",
            "reasoning_effort": "low",
            "model_reasoning_efforts": {"native-default": "low", "other-model": "medium"}
        })
        .to_string();
        write(prefs.clone(), &saved);
        let env = [
            ("HOME", home.to_str().unwrap()),
            ("XDG_CONFIG_HOME", xdg.to_str().unwrap()),
        ];

        let explicit = launch("muse", &["--model", "explicit", "--effort", "high"], &env);
        assert_eq!(config(&explicit, "reasoning_effort"), json!("high"));
        assert_eq!(
            config(&explicit, "model_reasoning_efforts"),
            json!({"explicit": "high", "native-default": "low", "other-model": "medium"})
        );
        assert!(!explicit.command.iter().any(|word| word == "--effort"));

        let default = launch("muse", &["--reasoning-effort=minimal"], &env);
        assert_eq!(config(&default, "reasoning_effort"), json!("minimal"));
        assert_eq!(
            config(&default, "model_reasoning_efforts"),
            json!({"native-default": "minimal", "other-model": "medium"})
        );
        assert!(
            !default
                .command
                .iter()
                .any(|word| word.starts_with("--model"))
        );
        assert!(default.env.own.is_empty());
        assert_eq!(std::fs::read_to_string(&prefs).unwrap(), saved);

        let legacy = launch(
            "muse",
            &[
                "--model",
                "explicit",
                "-c",
                r#"reasoning_effort="low""#,
                "-c",
                "model_reasoning_efforts={}",
            ],
            &env,
        );
        assert_eq!(
            config(&legacy, "model_reasoning_efforts"),
            json!({"explicit": "low"})
        );
        let per_model_only =
            r#"{"model":"native-default","model_reasoning_efforts":{"other":"low"}}"#;
        write(prefs.clone(), per_model_only);
        let model_effort = launch("muse", &["--effort", "minimal"], &env);
        assert_eq!(
            config(&model_effort, "model_reasoning_efforts"),
            json!({"native-default": "minimal", "other": "low"})
        );
        assert_eq!(std::fs::read_to_string(&prefs).unwrap(), per_model_only);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn muse_refuses_effort_when_no_model_can_be_determined() {
        let home = scratch("muse-effort-default");
        let refusal = refusal(
            "muse",
            &["--effort", "high"],
            &[("HOME", home.to_str().unwrap())],
        );
        assert!(
            refusal.message.contains("could not determine the model"),
            "{}",
            refusal.message
        );
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn muse_does_not_treat_temporary_or_empty_effort_as_a_saved_choice() {
        let home = scratch("muse-effort-cold");
        let prefs = home.join(".config/muse/settings.json");
        let env = [("HOME", home.to_str().unwrap())];
        for saved in [
            json!({}),
            json!({"model_reasoning_efforts": {}, "reasoning_effort": null}),
        ] {
            let saved = saved.to_string();
            write(prefs.clone(), &saved);
            let refusal = refusal(
                "muse",
                &[
                    "--model",
                    "chosen",
                    "--effort",
                    "minimal",
                    "-c",
                    r#"model_reasoning_efforts={"chosen":"low"}"#,
                ],
                &env,
            );
            assert!(
                refusal
                    .message
                    .starts_with("An effort setting must be saved in Muse Code"),
                "{}",
                refusal.message
            );
            let ordinary = launch("muse", &["--model", "chosen"], &env);
            assert!(!ordinary.command.iter().any(|word| word.contains(EFFORT)));
            assert_eq!(std::fs::read_to_string(&prefs).unwrap(), saved);
        }
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// An option Facade Framework sets or decides is refused in every spelling the CLI takes:
    /// alone with its value, after `=`, a short one with its value attached, an alias.
    #[test]
    fn an_option_facade_sets_or_decides_is_refused_in_every_spelling_its_cli_takes() {
        assert_eq!(
            refused(
                "muse",
                &["--disable-sandbox", "--approval-mode", "yolo", "-w"]
            ),
            ["0:--disable-sandbox", "1:--approval-mode", "3:-w"]
        );
    }

    /// An option that would leave a run without Facade Framework's tools or session hooks, or
    /// decide its approvals, is refused too.
    #[test]
    fn an_option_that_would_leave_a_run_without_facade_s_tools_or_decide_its_approvals_is_refused()
    {
        assert_eq!(
            refused(
                "muse",
                &[
                    "--permission-profile",
                    "strict",
                    "--approval-judge",
                    "off",
                    "--disable-write"
                ]
            ),
            ["0:--permission-profile", "2:--approval-judge"]
        );
    }

    /// Each option in a run of short ones is checked, up to one that takes the rest as its value.
    #[test]
    fn runs_of_short_options_are_read_as_their_cli_reads_them() {
        assert_eq!(refused("muse", &["-wc"]), ["0:-w"]);
    }

    /// In an entry's `args`, Facade Framework rejects overrides of managed keys and keys nested
    /// under them. This applies to all forms of `-c` and `--config`, including `-c` grouped with
    /// another short option. Unrelated keys are allowed.
    #[test]
    fn a_configuration_override_of_a_key_facade_sets_is_refused() {
        assert_eq!(
            refused(
                "muse",
                &[
                    "-c",
                    "mcpServers.facade={}",
                    "-c",
                    r#"model="x""#,
                    "-c",
                    r#"theme="dark""#
                ]
            ),
            ["0:mcpServers.facade", "2:model"]
        );
        assert_eq!(refused("muse", &["-xc", r#"model="x""#]), ["0:model"]);
        assert_eq!(refused("muse", &[r#"-xcmodel="x""#]), ["0:model"]);
    }

    /// The CLI takes a model and an effort in its own spelling (SET-12). Muse Code's native
    /// effort option applies to the selected model.
    #[test]
    fn a_model_and_an_effort_go_in_the_cli_s_own_spelling() {
        assert_eq!(
            choice_args("muse", Some("muse-ember-1.0"), Some("minimal")),
            ["--model", "muse-ember-1.0", "--effort", "minimal"]
        );
        assert_eq!(
            choice_args("muse", Some("muse-ember-1.0"), Some("max")),
            ["--model", "muse-ember-1.0", "--effort", "max"]
        );
    }

    /// A start's own words choose a model or an effort in any spelling the CLI reads, but never
    /// inside another option's value or after the end of the options (SET-12).
    #[test]
    fn a_start_s_own_words_choose_a_model_or_an_effort_in_the_cli_s_spelling() {
        assert_eq!(
            chosen("muse", &["--reasoning-effort", "high"]),
            (false, true)
        );
        assert_eq!(
            chosen("muse", &["--effort=high", "-c", r#"model="m""#]),
            (true, true)
        );
        assert_eq!(chosen("muse", &["-xc", r#"model="m""#]), (true, false));
    }

    /// What a launch added to its CLI's environment comes out again, and what the person set
    /// stays. This launch adds nothing.
    #[test]
    fn what_a_launch_added_to_the_environment_comes_out_again() {
        assert!(!adds_to_environment("muse", &[("PATH", "/bin")]));
    }

    /// A person's start or resume with YOLO adds the rule's work arguments and settings.
    #[test]
    fn person_yolo_adds_the_work_arguments_and_settings() {
        yolo_adds("muse", &["--disable-approval", "--disable-sandbox"], None);
    }

    /// SEC-23: the notes show the fixed values and the configuration keys that the rule names,
    /// and the subcommand that starts or resumes the CLI.
    #[test]
    fn launch_notes_show_the_values_and_keys_the_rule_names() {
        assert_eq!(
            noted_values("muse", true, true),
            ["Selected the resume subcommand.", "Set hooks with -c."]
        );
    }

    /// The launch notes say what gives the run the tools and reports its session.
    #[test]
    fn the_notes_describe_the_launch() {
        for launch in describes(
            "muse",
            "-c",
            Some(INSTRUCTIONS_FILE),
            &[
                "Set mcpServers.facade with -c.",
                "PermissionRequest",
                "Configured the facade MCP server",
            ],
        ) {
            assert_eq!(launch.tools, facade_server());
        }
    }

    /// Without Facade Framework's tools, a run still reports its session, through the settings
    /// the tools go in.
    #[test]
    fn a_start_without_the_tools_still_reports_its_session() {
        let muse = start(
            built_in("muse"),
            &words(&["x"]),
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        );
        let hooks = json!({
            "SessionStart": [{ "hooks": [{ "type": "command", "command": hook("muse"), "timeout": 5 }] }],
        });
        assert_eq!(
            (muse.command, muse.captures),
            (words(&["muse", "-c", &format!("hooks={hooks}"), "x"]), true)
        );
    }

    /// A batch wrapper cannot pass the JSON settings for tools or hooks. If `facade-mcp` is missing
    /// and the person's hooks are unreadable, the command includes neither set of JSON arguments,
    /// so the wrapper can start Muse Code.
    #[cfg(windows)]
    #[test]
    fn a_batch_wrapper_starts_a_run_that_has_neither_tools_nor_hooks() {
        use crate::test_support::Asked;

        let folder = scratch("muse-wrapper");
        let (wrapper, relay) = (folder.join("muse.cmd"), folder.join("facade-mcp.exe"));
        write(wrapper.clone(), "@exit /b 1\r\n");
        let program = wrapper.to_str().unwrap();
        let config = folder.to_str().unwrap();
        let env = BTreeMap::from([("XDG_CONFIG_HOME".to_owned(), config.to_owned())]);
        let server = Server {
            program: relay.to_str().unwrap(),
            ..test_server(&folder, &folder)
        };
        let asked = Asked {
            cli: built_in("muse"),
            resume: None,
            words: &[],
            session: Some(&report()),
            server: Some(&server),
            env: &env,
            policy: PERSON,
        };
        let compose = |settings: &str| {
            write(folder.join("muse").join("settings.json"), settings);
            asked.compose_from(program, || relay.is_file())
        };
        let unreadable = r#"{"hooks":[]}"#;
        let started = compose(unreadable).unwrap();
        assert_eq!(started.command, [program]);
        assert!(!started.tools.given() && !started.captures);
        assert!(compose("{}").is_err());
        write(relay.clone(), "");
        assert!(compose(unreadable).is_err());
    }

    /// The merge reads the person's words as Muse Code reads them (SET-11): `-chooks=` is its `-c
    /// hooks=`.
    #[test]
    fn the_merges_read_the_person_s_words_as_their_cli_reads_them() {
        let environment = [("HOME", "/nowhere/home")];
        let named = |launch: &CommandLine, name: &str| {
            launch
                .command
                .iter()
                .filter(|word| word.trim_start_matches('-').starts_with(name))
                .count()
        };
        let theirs = json!({ "hooks": [{ "type": "command", "command": "mine" }] });
        let muse = launch(
            "muse",
            &[&format!("-chooks={}", json!({ "Stop": [theirs] })), "go"],
            &environment,
        );
        assert_eq!(
            config(&muse, "hooks")["Stop"],
            json!([theirs]),
            "{:?}",
            muse.command
        );
        assert_eq!(
            (
                named(&muse, "chooks"),
                muse.command.last().map(String::as_str)
            ),
            (0, Some("go")),
            "theirs taken in: {:?}",
            muse.command
        );
    }

    #[test]
    fn the_hooks_name_the_cli_as_it_is_registered() {
        hooks_name_the_registered_cli("muse", "hook approve copied");
    }

    #[test]
    fn a_hook_gives_the_run_its_instructions() {
        assert!(built_in("muse").instructs_by_hook());
    }

    /// The tools of a run that uses the server of the person's own in `config`.
    fn served_by(config: &Path) -> GivenTools {
        GivenTools::Injected {
            server: RunServer::Reused,
            config: Some(config.into()),
        }
    }

    #[test]
    fn muse_code_gives_the_run_its_own_server_when_user_settings_point_elsewhere() {
        let root = scratch("muse-foreign-server");
        let settings = root.join("muse/settings.json");
        let old = json!({
            "schema_version": 1,
            "mcpServers": {
                "facade": {
                    "command": root.join("old/framework/bin/facade-mcp"),
                    "args": ["--guest", "muse"],
                    "env": { "FACADE_HOME": root.join("old") },
                    "mode": "optional"
                },
                "facade-managed": { "command": "another-mcp" }
            }
        });
        let original = format!("{old:#}\n");
        write(settings.clone(), &original);
        let env = [("XDG_CONFIG_HOME", root.to_str().unwrap())];
        let run = launch("muse", &["--model", "m"], &env);
        assert_eq!(run.tools, server_named("facade_managed_2"));
        assert!(
            run.uses_run_credential,
            "the foreign relay cannot identify this run"
        );
        assert_eq!(
            config(&run, "mcpServers.facade_managed_2"),
            json!({
                "command": "/opt/facade-mcp", "args": [RUN_CREDENTIAL_ARG, RUN_TOKEN],
                "env": { "FACADE_HOME": "${FACADE_HOME}" }, "mode": "optional"
            })
        );
        let hooks = config(&run, "hooks");
        assert_eq!(hooks["PreToolUse"].as_array().unwrap().len(), 1);
        assert_eq!(hooks["PermissionRequest"].as_array().unwrap().len(), 1);
        let instructions = &run
            .files
            .iter()
            .find(|(path, _)| path == INSTRUCTIONS_FILE)
            .unwrap()
            .1;
        assert!(instructions.contains(
            "Use only the `facade_managed_2` MCP server for Facade Framework tools in this run"
        ));
        assert!(instructions.contains("`mcp__facade__` tools belong to another installation"));
        assert!(instructions.contains("`mcp__facade_managed_2__send_message`"));
        assert!(instructions.contains("`mcp__facade_managed_2__read_messages`"));
        assert!(run.notes.iter().any(|note| {
            note.contains("another Facade Framework installation") && note.contains("settings.json")
        }));
        assert!(!run.notes.join("\n").contains(RUN_TOKEN));
        assert!(run.env.own.is_empty());
        assert_eq!(std::fs::read_to_string(settings).unwrap(), original);
        let occupied = launch(
            "muse",
            &[
                "--model",
                "m",
                "-c",
                r#"mcpServers."facade_managed_2".enabled=false"#,
            ],
            &env,
        );
        assert!(occupied.uses_run_credential);
        assert!(
            occupied
                .command
                .iter()
                .any(|word| word.starts_with("mcpServers.facade_managed_3="))
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Muse Code takes a `facade` server of the person's settings that runs a stable launcher of the
    /// run's Facade home, `framework/bin` or `core/bin`, for the run's own installation on Windows,
    /// where those are copies of the run's program, and on Unix for another installation's.
    #[test]
    fn muse_code_takes_the_launchers_of_the_run_s_home_for_its_own_only_on_windows() {
        let windows = facade_base::system::SYSTEM == facade_base::system::System::Windows;
        let root = scratch("muse-launchers");
        let env = [("XDG_CONFIG_HOME", root.to_str().unwrap())];
        let program = if windows {
            "facade-mcp.exe"
        } else {
            "facade-mcp"
        };
        for folder in ["framework/bin", "core/bin"] {
            let command = format!("/home/.facade/{folder}/{program}");
            let settings = json!({ "mcpServers": { "facade": { "command": command } } });
            write(root.join("muse/settings.json"), &settings.to_string());
            let run = launch("muse", &["--model", "m"], &env);
            let expected = match windows {
                true => served_by(&root.join("muse/settings.json")),
                false => server_named("facade_managed"),
            };
            assert_eq!(run.tools, expected, "{command}");
            assert_eq!(run.uses_run_credential, !windows, "{command}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// On Windows, the driver treats `Facade_Home` as `FACADE_HOME` (START-29).
    /// Here it points to a different Facade home, so the driver registers the run's server
    /// as `facade_managed`. On Unix, `Facade_Home` is a separate variable, so the driver
    /// reuses the configured server.
    #[test]
    fn start_29_muse_code_reads_the_home_a_person_s_server_sets_by_the_system_s_rule_for_names() {
        let windows = facade_base::system::SYSTEM == facade_base::system::System::Windows;
        let root = scratch("muse-server-home");
        let settings = json!({ "mcpServers": { "facade": {
            "command": "/opt/facade-mcp", "env": { "Facade_Home": root.join("other") }
        } } });
        write(root.join("muse/settings.json"), &settings.to_string());
        let env = [("XDG_CONFIG_HOME", root.to_str().unwrap())];
        let run = launch("muse", &["--model", "m"], &env);
        let expected = match windows {
            true => server_named("facade_managed"),
            false => served_by(&root.join("muse/settings.json")),
        };
        assert_eq!(run.tools, expected);
        assert_eq!(run.uses_run_credential, windows);
        let renamed = |word: &String| word.starts_with("mcpServers.facade_managed=");
        assert_eq!(run.command.iter().any(renamed), windows);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// On Windows, the driver uses the server's `Path` to resolve `facade-mcp` and finds
    /// another installation's relay (START-29). On Unix, `Path` and `PATH` are distinct,
    /// so the driver uses the run's `PATH` and finds this installation's relay.
    #[test]
    fn start_29_muse_code_reads_the_path_a_person_s_server_sets_by_the_system_s_rule_for_names() {
        let windows = facade_base::system::SYSTEM == facade_base::system::System::Windows;
        let root = scratch("muse-server-path");
        let (own, other) = (root.join("own"), root.join("other"));
        let program = format!("facade-mcp{}", std::env::consts::EXE_SUFFIX);
        for folder in [&own, &other] {
            let file = folder.join(&program);
            write(file.clone(), "");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&file, PermissionsExt::from_mode(0o755)).unwrap();
            }
        }
        let settings = json!({ "mcpServers": { "facade": {
            "command": "facade-mcp", "env": { "Path": other }
        } } });
        write(root.join("muse/settings.json"), &settings.to_string());
        let own_program = own.join(&program);
        let env = [
            ("XDG_CONFIG_HOME", root.to_str().unwrap()),
            ("PATH", own.to_str().unwrap()),
        ];
        let run = launch_with_server(
            "muse",
            &["--model", "m"],
            Server {
                program: own_program.to_str().unwrap(),
                ..test_server(Path::new("/nowhere/project"), report().folder())
            },
            &env,
        );
        let expected = match windows {
            true => server_named("facade_managed"),
            false => served_by(&root.join("muse/settings.json")),
        };
        assert_eq!(run.tools, expected);
        assert_eq!(run.uses_run_credential, windows);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Where the person's settings hold Facade Framework's guest entry, beside which Muse Code would refuse a
    /// run's own server, that entry serves the run: the run adds no server, and carries none of
    /// Facade Framework's guest hooks, which Muse Code would run with none of the run's variables.
    #[test]
    fn muse_code_s_run_is_served_by_facade_s_guest_entry_where_the_settings_hold_it() {
        let home = scratch("museguest");
        // START-29. The user files written by the former guest commands on each platform.
        let system = by_system("unix", "windows");
        let settings = recorded::case("muse", &format!("session/muse-guest-{system}.json"));
        let settings = std::fs::read_to_string(settings).unwrap();
        let file = home.join(".config/muse/settings.json");
        write(file.clone(), &settings);
        let environment = [("HOME", home.to_str().unwrap())];
        let run = launch("muse", &["go"], &environment);
        assert_eq!(run.tools, served_by(&file));
        assert!(!run.uses_run_credential);
        assert!(
            !run.command
                .iter()
                .any(|word| word.starts_with("mcpServers")),
            "no server of the run's own: {:?}",
            run.command
        );
        let hooks = config(&run, "hooks");
        assert_eq!(
            hooks["SessionStart"].as_array().unwrap().len(),
            1,
            "one hook for the run's instructions and session report: {hooks}"
        );
        assert_eq!(
            hooks["PermissionRequest"].as_array().unwrap().len(),
            1,
            "the run's approval alone: {hooks}"
        );
        assert_eq!(hooks.as_object().unwrap().len(), 2, "{hooks}");
        let mut relative_command: Value = serde_json::from_str(&settings).unwrap();
        let configured = &mut relative_command["mcpServers"]["facade"];
        configured["command"] = json!("./facade-mcp");
        configured["cwd"] = json!("/opt");
        write(file.clone(), &relative_command.to_string());
        let relative = launch("muse", &["go"], &environment);
        assert_eq!(relative.tools, served_by(&file));
        assert!(!relative.uses_run_credential);
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// Muse Code refuses to run with Facade Framework's server beside a `facade` server of the person's
    /// settings or of a project MCP file it reads - in each folder up to the top of the run's
    /// repository - and beside a project MCP file it cannot load. Such a run is not given the
    /// tools, and no file is changed.
    #[test]
    fn muse_code_is_not_given_the_tools_beside_a_facade_server_of_its_own_or_a_project_file_it_cannot_load()
     {
        let root = scratch("museconflicts");
        let (home, repository) = (root.join("home"), root.join("repository"));
        let cwd = repository.join("app");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(repository.join(".git")).unwrap();
        let environment = [("HOME", home.to_str().unwrap())];
        let refused = |expected: &str| {
            let launch = launch_in(&cwd, "muse", &[], &environment);
            match &launch.tools {
                GivenTools::NotGiven(why) => {
                    assert!(why.contains(expected), "{why}");
                    assert!(
                        !launch
                            .command
                            .iter()
                            .any(|word| word.contains("mcpServers"))
                    );
                    assert_eq!(
                        config(&launch, "hooks"),
                        json!({
                            "SessionStart": [{ "hooks": [{
                                "type": "command", "command": muse_session_hook(), "timeout": 5
                            }] }]
                        })
                    );
                }
                other => panic!("given the tools beside {expected}: {other:?}"),
            }
        };
        let server = r#"{ "mcpServers": { "facade": { "command": "other-mcp" } } }"#;
        write(
            home.join(".config/muse/settings.json"),
            &format!("// mine\n{server}"),
        );
        refused("settings.json defines a facade server");
        std::fs::remove_file(home.join(".config/muse/settings.json")).unwrap();
        for (file, text, expected) in [
            (cwd.join(".mcp.json"), server, "defines a facade server"),
            (
                repository.join(".mcp.json"),
                server,
                "defines a facade server",
            ),
            (
                cwd.join(".mcp.json"),
                "{ \"mcpServers\": {}, }",
                "is not valid plain JSON",
            ),
            (
                cwd.join(".mcp.json"),
                "\u{feff}{}",
                "is not valid plain JSON",
            ),
            (
                cwd.join(".mcp.json"),
                "[]",
                "does not have a JSON object at the root",
            ),
            (
                cwd.join(".mcp.json"),
                r#"{ "mcpServers": [] }"#,
                "has an mcpServers value that is not a JSON object",
            ),
            (
                cwd.join(".mcp.json"),
                r#"{ "mcpServers": { "mine": { "args": [] } } }"#,
                "defines server \"mine\" without a command string or a url string",
            ),
        ] {
            write(file.clone(), text);
            refused(expected);
            assert_eq!(
                std::fs::read_to_string(&file).unwrap(),
                text,
                "Facade Framework changes nothing"
            );
            std::fs::remove_file(&file).unwrap();
        }
        write(
            cwd.join(".mcp.json"),
            r#"{ "mcpServers": { "mine": { "url": "http://localhost" } } }"#,
        );
        assert_eq!(
            launch_in(&cwd, "muse", &[], &environment).tools,
            facade_server(),
            "the person's other servers are no conflict"
        );
        // Outside a repository, Muse Code reads the run's own folder alone.
        std::fs::remove_dir_all(repository.join(".git")).unwrap();
        write(repository.join(".mcp.json"), server);
        assert_eq!(
            launch_in(&cwd, "muse", &[], &environment).tools,
            facade_server()
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
