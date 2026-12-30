//! What a run adds to Muse Code's options: its server under a name of its own, and the hooks that
//! approve its tools and report its session, after the person's own hooks in one `-c hooks=`
//! argument.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::programs::{encoded_powershell, powershell_word, program_name, shell_word};
use facade_base::system::{SYSTEM, System, env_var, home_folder_in};
use facade_kernel::interface::arguments::{ArgsGrammar, Written, without_spans};
use facade_kernel::interface::launch::{Launch, LaunchPlan, Run, Setting};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, Relay};
use serde_json::{Value, json};

use super::tools::hook_command_words;
use super::{Driver, MANAGED_ALIAS, MANAGED_SERVER};

impl Launch for Driver {
    /// The tools; the hook at a session's start, which reports the session; and the run's hooks
    /// after the person's own.
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        let mut hooks = Vec::new();
        if let Some(tools) = plan.give_tools(run, |relay| Ok(tools(run, &relay))) {
            plan.args.tools = tools.args;
            hooks = tools.hooks;
        }
        let start_hook = run.session_file.map(|file| start_hook(run, file));
        let reports = start_hook.is_some();
        hooks.extend(start_hook.map(|hook| ("SessionStart".into(), hook)));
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
            "model" => Some(Setting::Model {
                key: key.to_owned(),
                value: string(),
            }),
            "reasoning_effort" => Some(Setting::Effort {
                key: key.to_owned(),
                value: string(),
            }),
            _ => (MANAGED.iter().any(|own| same_or_nested(own, key)))
                .then(|| Setting::Managed(key.to_owned())),
        }
    }
}

/// Options for overriding Muse Code settings, as in `-c key=value`.
const CONFIG: [&str; 2] = ["-c", "--config"];

/// The configuration keys that Facade Framework sets for a run.
const MANAGED: [&str; 2] = ["mcpServers.facade_managed", "model"];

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

/// Builds the session start command that reports the session to `file`.
fn start_hook(run: &Run, file: &Path) -> String {
    let args = ["--cli", &run.profile().catalog.cli];
    hook(run, "session-start", Some(file), &args, None)
}

/// Builds the command `facade hook <event> [<file>] <args> --home <home>`. Muse Code omits the
/// run's variables from the hook's environment, so the command sets `FACADE_AGENT` when available
/// and passes the name of the run's MCP server if `server` gives it.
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
    /// The argument that registers the run's server.
    args: Vec<String>,
    /// The hook that approves the run's tools, and its command.
    hooks: Vec<(String, String)>,
}

/// The run's tools: its server under [`MANAGED_ALIAS`] and the hook that approves them, which
/// carries that name (START-29).
fn tools(run: &Run, relay: &Relay) -> RunTools {
    let server = format!("mcpServers.{MANAGED_ALIAS}={}", entry(relay));
    let cli = &run.profile().catalog.cli;
    let approve = hook(run, "approve", None, &[cli], Some(MANAGED_ALIAS));
    RunTools {
        args: vec!["-c".into(), server],
        hooks: vec![("PermissionRequest".into(), approve)],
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

/// START-21, SEC-23: a Muse batch wrapper cannot carry its per-run JSON. Refuse before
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
            facade_base::model::error::Reason::Unsupported,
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

/// Locates Muse Code's settings file. Uses `XDG_CONFIG_HOME` if it is an absolute path and
/// `.config` in the home folder otherwise.
fn settings_file(environment: &BTreeMap<String, String>) -> Option<PathBuf> {
    let config = env_var(environment, "XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .or_else(|| Some(home_folder_in(environment)?.join(".config")))?;
    Some(config.join("muse").join("settings.json"))
}

#[cfg(test)]
mod tests {
    use facade_kernel::interface::launch::{CommandLine, GivenTools};

    use super::*;
    use crate::test_support::{
        PERSON, RUN_TOKEN, adds_to_environment, built_in, by_system, choice_args, chosen, config,
        given_tools, home_environment, hook, hooks_name_the_registered_cli, launch, launch_in,
        refused, report, reports_its_session, resume, scratch, start, words, write, yolo_adds,
    };

    /// START-18. The tools are part of its start.
    #[test]
    fn a_start_is_given_the_tools() {
        let tools = given_tools("muse");
        assert!(tools.given(), "{tools:?}");
    }

    /// A Muse Code hook for this run, including the variables Muse Code omits.
    fn muse_hook(unix_args: &str, windows_args: &str) -> String {
        by_system(
            &format!("FACADE_AGENT='a3' '/opt/facade' hook {unix_args} --home '/home/.facade'"),
            &encoded_powershell(&format!(
                "$env:FACADE_AGENT='a3'; & '/opt/facade' 'hook' {windows_args} '--home' '/home/.facade'; exit $LASTEXITCODE"
            )),
        )
    }

    fn muse_session_hook() -> String {
        muse_hook(
            "session-start '/home/.facade/framework/runs/a3/1f/session' --cli muse",
            "'session-start' '/home/.facade/framework/runs/a3/1f/session' '--cli' 'muse'",
        )
    }

    /// START-16, START-5. The `hooks` override configures one `SessionStart` hook, which reports the
    /// run's session. The server gives the run its instructions: the hook holds no `--instructions`.
    #[test]
    fn start_16_a_start_reports_its_session() {
        reports_its_session("muse", |launch| {
            let starts = &config(launch, "hooks")["SessionStart"];
            starts.as_array().is_some_and(|starts| starts.len() == 1)
                && starts[0]["hooks"][0]["command"] == *muse_session_hook()
        });
    }

    #[test]
    fn start_29_only_whole_groups_of_old_muse_hooks_are_removed() {
        let guest = json!({"command": "FACADE_HOME='/h' '/a b/facade' hook turn-end --cli muse"});
        let approve = json!({"command": "'/opt/facade' hook approve muse"});
        assert!(guest_group(&json!({"hooks": [guest, approve]})));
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
        assert_eq!(muse.tools, GivenTools::Injected);
        let entry = json!({
            "command": "/opt/facade-mcp", "args": [RUN_CREDENTIAL_ARG, RUN_TOKEN],
            "env": { "FACADE_HOME": "${FACADE_HOME}" }, "mode": "optional",
        });
        assert_eq!(
            config(&muse, "mcpServers.facade_managed"),
            entry,
            "START-67: Muse Code takes only a whole reference to its own variable"
        );
        for (name, value) in config(&muse, "mcpServers.facade_managed")["env"]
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
        let starts = hook(&muse_session_hook());
        let approves = hook(&by_system(
            "FACADE_AGENT='a3' FACADE_MUSE_MANAGED_SERVER='facade_managed' '/opt/facade' hook approve muse --home '/home/.facade'",
            &encoded_powershell(
                "$env:FACADE_AGENT='a3'; $env:FACADE_MUSE_MANAGED_SERVER='facade_managed'; & '/opt/facade' 'hook' 'approve' 'muse' '--home' '/home/.facade'; exit $LASTEXITCODE",
            ),
        ));
        assert_eq!(
            config(&muse, "hooks"),
            json!({ "SessionStart": [starts], "PermissionRequest": [approves] }),
            "Facade Framework's tools approved where Muse Code would ask, and one hook that reports \
             the session"
        );
        assert_eq!(
            muse.command[muse.command.len() - 2..],
            ["--model", "m"],
            "the person's words come last"
        );
        assert!(
            muse.files.is_empty(),
            "no instructions file: {:?}",
            muse.files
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
            unread.tools == GivenTools::Injected
                && !unread.command.iter().any(|word| word.starts_with("hooks=")),
            "{:?}",
            unread.command
        );
        assert!(!unread.captures, "and reports no session");
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A chosen effort arrives as `--effort`, at a start and at a resume. Nothing of the person's
    /// settings is read for it: no saved effort and no model is needed, and no `-c` effort
    /// override is added.
    #[test]
    fn a_chosen_effort_arrives_as_effort_at_a_start_and_a_resume() {
        let home = scratch("muse-effort-option");
        let prefs = home.join(".config/muse/settings.json");
        let saved = json!({
            "model_reasoning_efforts": {"other-model": "medium"},
            "reasoning_effort": "low"
        })
        .to_string();
        write(prefs.clone(), &saved);
        let env = [("HOME", home.to_str().unwrap())];
        let chosen = words(&["--effort", "high"]);
        let arrives = |launch: &CommandLine| {
            launch
                .command
                .windows(2)
                .any(|pair| pair == ["--effort", "high"])
                && !launch
                    .command
                    .iter()
                    .any(|word| word.contains("reasoning_effort"))
        };
        let started = launch("muse", &["--effort", "high"], &env);
        assert!(arrives(&started), "{:?}", started.command);
        let resumed = resume(
            built_in("muse"),
            "86da4482-2bae-4a45-b193-a5664c19826a",
            &chosen,
            Some(&report()),
            None,
            &home_environment(&home, &[]),
            PERSON,
        )
        .unwrap();
        assert!(arrives(&resumed), "{:?}", resumed.command);
        assert_eq!(std::fs::read_to_string(&prefs).unwrap(), saved);
        // With no settings file of its own and no model, the effort still arrives: nothing is
        // read for it.
        let bare_home = home.join("bare");
        let bare = launch(
            "muse",
            &["--effort", "high"],
            &[("HOME", bare_home.to_str().unwrap())],
        );
        assert!(arrives(&bare), "{:?}", bare.command);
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
                    "mcpServers.facade_managed={}",
                    "-c",
                    r#"model="x""#,
                    "-c",
                    r#"theme="dark""#
                ]
            ),
            ["0:mcpServers.facade_managed", "2:model"]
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
        use crate::test_support::{Asked, Server, test_server};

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

    /// A `facade` server of the person's own, in user settings or a project MCP file, whatever
    /// it points to or whether it is unreadable, withholds no tools and earns no launch note.
    /// The run's server is always `facade_managed`, and the person's files stay as they are.
    #[test]
    fn a_facade_server_of_the_person_s_own_withholds_no_tools() {
        let root = scratch("muse-own-server");
        let (home, repository) = (root.join("home"), root.join("repository"));
        let cwd = repository.join("app");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(repository.join(".git")).unwrap();
        let environment = [("HOME", home.to_str().unwrap())];
        let settings = home.join(".config/muse/settings.json");
        let project_file = cwd.join(".mcp.json");
        let given = |label: &str| {
            let launched = launch_in(&cwd, "muse", &[], &environment);
            assert_eq!(launched.tools, GivenTools::Injected, "{label}");
            assert!(
                launched.warnings.is_empty(),
                "{label}: {:?}",
                launched.warnings
            );
            assert_eq!(
                config(&launched, "mcpServers.facade_managed")["command"],
                "/opt/facade-mcp",
                "{label}"
            );
            assert!(
                config(&launched, "hooks").get("PreToolUse").is_none(),
                "{label}: no block hook is configured"
            );
        };
        let foreign = json!({ "mcpServers": { "facade": {
            "command": root.join("old/framework/bin/facade-mcp"),
            "env": { "FACADE_HOME": root.join("old") }
        } } })
        .to_string();
        write(settings.clone(), &foreign);
        given("another installation's server in user settings");
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), foreign);
        write(
            settings.clone(),
            r#"{ "mcpServers": { "facade": { "command": "mine", "enabled": false } } }"#,
        );
        given("a disabled server in user settings");
        write(
            project_file.clone(),
            r#"{ "mcpServers": { "facade": { "command": "mine" } } }"#,
        );
        given("a project server");
        write(project_file.clone(), "{ \"mcpServers\": {}, }");
        given("a project file Muse Code cannot load");
        assert_eq!(
            std::fs::read_to_string(&project_file).unwrap(),
            "{ \"mcpServers\": {}, }"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
