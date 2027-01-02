//! Antigravity reads MCP servers only from plugins and its global configuration. Each run
//! loads its own plugin for the relay and session hook. Only the CLI environment carries the
//! credential. Merge permissions into a run file because each key in `--settings` replaces the
//! saved value for this run.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::programs::{encoded_powershell, powershell_word, shell_word};
use facade_base::system::{SYSTEM, System, home_folder_in};
use facade_kernel::interface::arguments::{Found, without_spans};
use facade_kernel::interface::launch::{Launch, LaunchPlan, Run};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, RUN_TOKEN, Relay, SERVER};
use facade_kernel::interface::start_keys::StartKeys;
use serde_json::{Map, Value, json};

use super::{Driver, ToolStart};

impl Launch for Driver {
    fn start_keys(&self, has_tools: bool, deadline: Instant) -> Option<Box<dyn StartKeys>> {
        if !has_tools {
            return None;
        }
        Some(Box::new(ToolStart::new(self, deadline)))
    }

    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        let tools = plan.give_tools(run, Ok);
        if tools.is_none() && run.session_file.is_none() {
            return Ok(());
        }
        let mut ours = json!({});
        if let Some(relay) = tools {
            ours["permissions"] = json!({ "allow": [ALLOW_TOOLS] });
            plan.env
                .own
                .insert(RUN_TOKEN.into(), relay.credential.into());
        }
        if run.yolo {
            ours["enableTerminalSandbox"] = json!(false);
            if run.unattended {
                ours["trustedWorkspaces"] = json!([run.cwd.to_string_lossy()]);
            }
        }
        if let Some(merged) = merged(run, &ours, &plan.args.words) {
            plan.args.settings = merged.args;
            plan.args.words = merged.words;
            plan.files.push((RUN_FILE.into(), merged.text));
        }
        let hook = run.session_file.map(|file| session_command(run, file));
        plan.captures = hook.is_some();
        place_plugin(plan, plugin_files(tools, hook), run.folder);
        Ok(())
    }
}

/// The permission rule that lets every tool of the run's plugin's server run without asking:
/// Antigravity names a plugin's server `<plugin>_<server>`.
const ALLOW_TOOLS: &str = "mcp(facaderun_facade/*)";

/// What the manifest of a plugin `version` writes says of it. Facade Extension 0.1.5 takes a
/// `facade` plugin whose description begins "The Facade Code tools" for its own.
fn plugin_description(version: &str) -> String {
    format!(
        "Facade Framework {version}: start agents, send and read messages, and read or type into \
         agent terminals."
    )
}

/// Keep session reporting independent of the relay and of permission settings (START-27).
/// The relay launcher reads its credential from the environment.
fn plugin_files(relay: Option<Relay<'_>>, hook: Option<String>) -> Vec<(String, String)> {
    let manifest = json!({
        "name": PLUGIN_NAME, "description": plugin_description(&facade_base::build::version())
    });
    let mut files = vec![("plugin.json".into(), pretty(manifest))];
    if let Some(relay) = relay {
        let (launcher, args) = launcher(relay.program);
        let entry =
            json!({ "command": launcher, "args": args, "env": { "FACADE_HOME": relay.home } });
        let servers = json!({ "mcpServers": { SERVER: entry } });
        files.push(("mcp_config.json".into(), pretty(servers)));
    }
    if let Some(command) = hook {
        let handler = json!({"type":"command", "command":command, "timeout":5});
        let hooks = json!({ SERVER: { "SessionStart": [handler] } });
        files.push(("hooks.json".into(), pretty(hooks)));
    }
    files
}

/// Builds the command and arguments for launching the relay (`program`). The launcher removes the
/// run credential from the environment and passes it to the relay. Without a credential, it starts
/// the relay for a Guest.
fn launcher(program: &str) -> (String, Vec<String>) {
    if SYSTEM == System::Windows {
        return windows_launcher(program);
    }
    // Keep the token out of brace expansions that the CLI could replace before the shell runs.
    let script = format!(
        r#"token=${RUN_TOKEN}
unset {RUN_TOKEN}
if [ -n "$token" ]; then exec "$1" {RUN_CREDENTIAL_ARG} "$token"; fi
exec "$1""#,
    );
    (
        "/bin/sh".into(),
        vec!["-c".into(), script, "facade-mcp".into(), program.into()],
    )
}

/// Implements [`launcher`] on Windows. The relay inherits the launcher's handles, so MCP traffic
/// bypasses PowerShell.
fn windows_launcher(program: &str) -> (String, Vec<String>) {
    let program = powershell_word(program);
    let script = format!(
        r#"$ErrorActionPreference = 'Stop'
$token = $env:{RUN_TOKEN}
$start = [System.Diagnostics.ProcessStartInfo]::new()
$start.FileName = {program}
$start.UseShellExecute = $false
$start.EnvironmentVariables.Remove('{RUN_TOKEN}')
if ($token) {{
    if ($token -cnotmatch '^[0-9a-f]{{64}}$') {{ exit 1 }}
    $start.Arguments = "{RUN_CREDENTIAL_ARG} $token"
}}
$child = [System.Diagnostics.Process]::Start($start)
$child.WaitForExit()
exit $child.ExitCode
"#,
    );
    let command = encoded_powershell(&script);
    let mut words = command.split_ascii_whitespace().map(str::to_owned);
    let launcher = words.next().expect("encoded PowerShell names its program");
    (launcher, words.collect())
}

fn pretty(value: Value) -> String {
    format!("{value:#}\n")
}

/// The dedicated Antigravity workspace root inside one run's private folder.
const PLUGIN_ROOT: &str = "agy-plugin";

/// The name of the run's plugin: never `facade`, which a project's own plugin may hold.
const PLUGIN_NAME: &str = "facaderun";

/// The path to the run's plugin relative to the Antigravity workspace root.
const PLUGIN_FOLDER: &str = ".agents/plugins/facaderun";

/// Puts the run's plugin, `files`, in an additional workspace root in the run's private folder,
/// `run`, and nothing in the project.
fn place_plugin(plan: &mut LaunchPlan, files: Vec<(String, String)>, run: &Path) {
    let root = run.join(PLUGIN_ROOT);
    plan.args.late = vec!["--add-dir".into(), root.to_string_lossy().into_owned()];
    for (file, text) in files {
        let file = format!("{PLUGIN_ROOT}/{PLUGIN_FOLDER}/{file}");
        plan.files.push((file, text));
    }
}

/// Antigravity's settings file.
fn settings_file(environment: &BTreeMap<String, String>) -> Option<PathBuf> {
    Some(
        home_folder_in(environment)?
            .join(".gemini")
            .join("antigravity-cli")
            .join("settings.json"),
    )
}

/// The file, in the run's folder, of Antigravity's `--settings`.
const RUN_FILE: &str = "settings.json";

/// Antigravity's `--settings` with what the wiring adds merged into the person's own, and the
/// person's words without their `--settings`. The merged settings go in [`RUN_FILE`] of
/// the run's folder, and the argument names that file, so that the person's settings, which may
/// hold keys, never show on the command line. Each key of `--settings` replaces the person's
/// settings file's for the session, so: their `--settings` arguments, each JSON or a file relative
/// to the launch folder, merged in order; their permission rules, from those or else from their settings file,
/// with Facade Framework's after them; any other setting the wiring adds, as YOLO's trusted folders, merged the
/// same way into theirs. Leave title settings to Antigravity (START-28).
fn merged(run: &Run, ours: &Value, words: &[String]) -> Option<Merged> {
    // Read as Antigravity reads them: `-settings` too, and never another option's value.
    let grammar = run.profile().arguments();
    let given: Vec<_> = grammar
        .options(words)
        .filter(|option| {
            option.stands_alone() && (option.name == "--settings" || option.name == "-settings")
        })
        .collect();
    let mut overlay = Map::new();
    for value in values(&given)? {
        let text = match value.trim_start().starts_with('{') {
            true => value.to_string(),
            false => std::fs::read_to_string(run.cwd.join(value)).ok()?,
        };
        overlay.extend(jsonc::parse(&text).ok()?.as_object()?.clone());
    }
    let file = settings_file(run.env)
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| jsonc::parse(&text).ok());
    let saved = |key: &str| {
        file.as_ref()
            .and_then(|settings| settings.get(key))
            .cloned()
    };
    for (key, value) in ours.as_object()? {
        let merged = match key.as_str() {
            "permissions" => {
                let mut permissions = match overlay.remove(key) {
                    Some(Value::Object(permissions)) => permissions,
                    _ => match saved(key) {
                        Some(Value::Object(permissions)) => permissions,
                        _ => Map::new(),
                    },
                };
                let mut allow = match permissions.remove("allow") {
                    Some(Value::Array(allow)) => Value::Array(allow),
                    _ => json!([]),
                };
                jsonc::merge(&mut allow, &value["allow"]);
                permissions.insert("allow".into(), allow);
                Value::Object(permissions)
            }
            _ => {
                let mut theirs = overlay
                    .remove(key)
                    .or_else(|| saved(key))
                    .unwrap_or_else(|| value.clone());
                jsonc::merge(&mut theirs, value);
                theirs
            }
        };
        overlay.insert(key.clone(), merged);
    }
    let file = run.folder.join(RUN_FILE);
    let given = given.iter().map(|option| (option.index, option.span));
    Some(Merged {
        args: vec!["--settings".into(), file.to_string_lossy().into_owned()],
        text: format!("{:#}\n", Value::Object(overlay)),
        words: without_spans(words, given),
    })
}

/// Report the session to this run even if the CLI starts the hook in a different environment.
fn session_command(run: &Run, file: &Path) -> String {
    let (file, cli) = (file.to_string_lossy(), &run.profile().catalog.cli);
    match SYSTEM {
        System::Unix => format!(
            "{} hook session-start {} --cli {cli} --home {}",
            shell_word(run.facade),
            shell_word(&file),
            shell_word(run.home),
        ),
        System::Windows => encoded_powershell(&format!(
            "& {} 'hook' 'session-start' {} '--cli' {} '--home' {}; exit $LASTEXITCODE",
            powershell_word(run.facade),
            powershell_word(&file),
            powershell_word(cli),
            powershell_word(run.home),
        )),
    }
}

/// Returns the values of all options in `found`, or `None` if any option lacks a value.
fn values(found: &[Found]) -> Option<Vec<&str>> {
    found.iter().map(|option| option.value.as_deref()).collect()
}

/// The run's settings, merged with the person's.
struct Merged {
    args: Vec<String>,
    /// The text of [`RUN_FILE`].
    text: String,
    /// The person's words left.
    words: Vec<String>,
}

#[cfg(test)]
mod tests {
    use facade_base::model::message::MAX_MESSAGE_LINES;
    use facade_kernel::interface::launch::{CommandLine, GivenTools, plan};

    use super::*;
    use crate::test_support::{
        LaunchPolicy, MINE, OwnServer, PERSON, RUN_TOKEN, Server, YOLO_FOLDER, adds_to_environment,
        after, built_in, by_system, choice_args, chosen, given_tools, home_environment, hook,
        hooks_name_the_registered_cli, in_run, json_of, launch, launch_in, launcher_text,
        passed_settings, refused, report, reports_its_session, resume, scratch, servers, start,
        test_server, words, write, yolo_adds,
    };

    /// START-18. The tools are part of its start.
    #[test]
    fn a_start_is_given_the_tools() {
        let tools = given_tools("agy");
        assert!(tools.given(), "{tools:?}");
    }

    /// START-27, START-28. The hook belongs to the run's plugin, even when titles are disabled.
    #[test]
    fn start_27_the_session_hook_is_independent_of_the_title() {
        let title = json!({"type":"command","enabled":false,"command":"echo \"mine\""});
        let settings = json!({"title":title}).to_string();
        let agy = launch("agy", &["--settings", &settings], &[]);
        let hooks = plugin_of(&agy)
            .into_iter()
            .find(|(name, _)| name == "hooks.json");
        let (_, text) = hooks.expect("missing plugin hooks.json");
        assert_eq!(
            json_of(&text),
            json!({ "facade": { "SessionStart": [{
                "type": "command", "command": hook("agy"), "timeout": 5
            }] } })
        );
        assert_eq!(passed_settings(&agy)["title"], title);
    }

    /// START-16. The plugin names this run, including its own session file.
    #[test]
    fn start_16_a_start_reports_its_session() {
        reports_its_session("agy", |launch| {
            plugin_of(launch).iter().any(|(name, text)| {
                name == "hooks.json"
                    && json_of(text)["facade"]["SessionStart"][0]["command"] == hook("agy")
            })
        });
    }

    /// The plugin's manifest names Facade Framework and the version that wrote it, never in the
    /// words the Facade Extension takes for its own plugin's.
    #[test]
    fn the_plugin_s_manifest_names_facade_framework_and_its_version() {
        let files = plugin_files(Some(relay("/opt/facade-mcp")), None);
        let manifest: Value = serde_json::from_str(&files[0].1).unwrap();
        let description = manifest["description"].as_str().unwrap();
        assert!(
            description.starts_with(&format!(
                "Facade Framework {}: ",
                facade_base::build::version()
            )),
            "{description}"
        );
        assert!(
            !description.contains("The Facade Code tools"),
            "{description}"
        );
        assert!(
            !description.contains("Facade Code Framework"),
            "{description}"
        );
    }

    #[test]
    fn an_isolated_plugin_uses_its_own_root_without_touching_user_arguments() {
        let cli = crate::catalog().get("agy").unwrap().unwrap();
        let workspace = facade_base::test_support::TestFolder::new("rules-agy-private-plugin");
        let cwd = workspace.join("workspace with spaces");
        std::fs::create_dir_all(&cwd).unwrap();
        let run = Path::new("private run");
        let words = [
            "--settings",
            r#"{"permissions":{"deny":["mcp(facade_facade/send_message)","mcp(other/*)"]}}"#,
            "--add-dir",
            "existing extra",
            "--",
            "literal word",
        ]
        .map(str::to_owned);
        let compose = || {
            let run = Run {
                cli,
                program: &["agy".into()],
                words: &words,
                resume: None,
                unattended: false,
                yolo: false,
                cwd: &cwd,
                folder: run,
                env: &Default::default(),
                facade: "my/bin/facade",
                home: "/home/.facade",
                session_file: None,
                relay: Some(relay("my/bin/facade-mcp")),
            };
            plan(&run, || true).unwrap()
        };
        let project_plugin = cwd.join(".agents/plugins/facade");
        let extra = run.join(PLUGIN_ROOT);
        let deny = ["mcp(facade_facade/send_message)", "mcp(other/*)"];
        // A project's own facade plugin stays as it is; the run's plugin is always facaderun.
        std::fs::create_dir_all(&project_plugin).unwrap();
        std::fs::write(project_plugin.join("plugin.json"), r#"{"name":"facade"}"#).unwrap();
        {
            let folder = PLUGIN_FOLDER;
            let launch = compose();
            let plugin = plugin_files(Some(relay("my/bin/facade-mcp")), None);
            let names: Vec<_> = plugin.iter().map(|(name, _)| name.as_str()).collect();
            assert_eq!(names, ["plugin.json", "mcp_config.json"]);
            assert!(launch.command.ends_with(&[
                "--add-dir".into(),
                extra.to_string_lossy().into_owned(),
                "--".into(),
                "literal word".into()
            ]));
            assert!(
                launch
                    .command
                    .windows(2)
                    .any(|pair| pair == ["--add-dir", "existing extra"])
            );
            assert_eq!(launch.tools, GivenTools::Injected);
            let read = |name: &str| {
                serde_json::from_str::<Value>(
                    &launch.files.iter().find(|file| file.0 == name).unwrap().1,
                )
                .unwrap()
            };
            for (file, text) in plugin {
                let relative = format!("{PLUGIN_ROOT}/{folder}/{file}");
                assert!(launch.files.contains(&(relative, text)));
            }
            let permissions = &read("settings.json")["permissions"];
            assert_eq!(launch.warnings, [""; 0]);
            assert_eq!(permissions["allow"], json!(["mcp(facaderun_facade/*)"]));
            assert_eq!(permissions["deny"], json!(deny));
        }
        assert_eq!(
            std::fs::read_to_string(project_plugin.join("plugin.json")).unwrap(),
            r#"{"name":"facade"}"#
        );
    }

    /// The relay of a run, with the server `program`.
    fn relay(program: &str) -> Relay<'_> {
        Relay {
            program,
            credential: "test-credential",
            agent: "a3",
            home: "/home/.facade",
        }
    }

    /// The files of the plugin in `launch`, one of Antigravity's.
    fn plugin_of(launch: &CommandLine) -> Vec<(String, String)> {
        let name = |file: &str| {
            Some(
                file.strip_prefix("agy-plugin/.agents/plugins/facaderun/")?
                    .into(),
            )
        };
        (launch.files.iter())
            .filter_map(|(file, text)| Some((name(file)?, text.clone())))
            .collect()
    }

    /// Antigravity, a Go program, reads each option after one dash or two and a value after `=`: a
    /// reserved one is refused in every such spelling, short aliases too, unless another option
    /// takes it as its value.
    #[test]
    fn antigravity_reads_each_option_after_one_dash_or_two() {
        let spellings = [
            "-c=true",
            "-p=true",
            "-i=true",
            "--c",
            "--p",
            "--i",
            "--c=true",
            "--p=true",
            "--i=true",
            "-print=true",
            "--mode=plan",
            "-continue",
            "-sandbox=false",
            "--resume=session",
            "-resume=session",
            "-r=session",
            "--r=session",
        ];
        for arg in spellings {
            let written = arg.split('=').next().unwrap();
            assert_eq!(refused("agy", &[arg]), [format!("0:{written}")]);
        }
        // Go gives a flag that is no switch the next argument whatever it looks like: then it is
        // that flag's value
        assert!(refused("agy", &["--project", "-c=true"]).is_empty());
        assert!(refused("agy", &["-log-file", "--p"]).is_empty());
        assert!(refused("agy", &["--log-file", "--resume"]).is_empty());
        assert_eq!(refused("agy", &["-add-dir", "-i", "-i"]), ["2:-i"]);
        assert_eq!(
            refused("agy", &["-resume", "--mode", "-r", "--conversation"]),
            ["0:-resume", "2:-r"]
        );
    }

    /// The command that starts Antigravity with the run's settings and plugin, and with `given` left
    /// of the person's words.
    fn agy_command(given: &[&str]) -> Vec<String> {
        let (settings, plugin) = (in_run("settings.json"), in_run("agy-plugin"));
        let before = ["agy", "--settings", &settings];
        words(&[&before[..], given, &["--add-dir", &plugin]].concat())
    }

    #[test]
    fn antigravity_gets_the_plugin_and_its_tools_allowed_beside_the_person_s_own_rules() {
        let agy = launch("agy", &["--model", "m"], &[("HOME", "/nowhere/home")]);
        assert_eq!(agy.tools, GivenTools::Injected);
        let files = plugin_of(&launch("agy", &[], &[("HOME", "/nowhere/home")]));
        let plugin: BTreeMap<&str, Value> = files
            .iter()
            .filter(|(name, _)| name.ends_with(".json"))
            .map(|(name, text)| (name.as_str(), serde_json::from_str(text).unwrap()))
            .collect();
        let relay = &plugin["mcp_config.json"]["mcpServers"]["facade"];
        assert_eq!(relay["command"], by_system("/bin/sh", "powershell.exe"));
        assert_eq!(relay["env"], json!({ "FACADE_HOME": "/home/.facade" }));
        assert!(
            files.iter().all(|(_, text)| !text.contains(RUN_TOKEN)),
            "the plugin contains no run credential"
        );
        assert_eq!(plugin["plugin.json"]["name"], "facaderun");
        assert_eq!(
            files
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["plugin.json", "mcp_config.json", "hooks.json"]
        );
        assert_eq!(
            passed_settings(&agy),
            json!({ "permissions": { "allow": ["mcp(facaderun_facade/*)"] } })
        );
        assert_eq!(agy.command, agy_command(&["--model", "m"]));
        assert_eq!(
            agy.env.own,
            [("FACADE_RUN_TOKEN".to_owned(), RUN_TOKEN.to_owned())].into()
        );
        assert!(
            files
                .iter()
                .all(|(name, text)| name != "rules/AGENTS.md"
                    && !text.contains("You are Facade agent")),
            "no rules file with the run's instructions: {files:?}"
        );
        assert_eq!(
            agy.files.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            [
                "settings.json",
                "agy-plugin/.agents/plugins/facaderun/plugin.json",
                "agy-plugin/.agents/plugins/facaderun/mcp_config.json",
                "agy-plugin/.agents/plugins/facaderun/hooks.json",
            ],
            "its settings, then the plugin"
        );

        // `--settings` replaces each key for the session: the person's own rules go in it, from
        // their settings file, comments and all.
        let home = scratch("agysettings");
        let file = home.join(".gemini/antigravity-cli/settings.json");
        write(
            file.clone(),
            "{\n\t\"permissions\": { \"allow\": [\"command(ls)\"], \"deny\": \
             [\"mcp(other_other/*)\"], }, // mine\n\t\"theme\": \"dark\"\n}\n",
        );
        let environment = [("HOME", home.to_str().unwrap())];
        let settings = |launch: &CommandLine| passed_settings(launch);
        let own = json!({
            "permissions": {
                "allow": ["command(ls)", "mcp(facaderun_facade/*)"], "deny": ["mcp(other_other/*)"],
            },
        });
        assert_eq!(settings(&launch("agy", &[], &environment)), own);
        // Their own --settings, JSON or a file beside the run, go in it too; their permissions
        // there stand for the file's.
        let cwd = scratch("agyown");
        write(cwd.join("mine.json"), r#"{ "theme": "light" }"#);
        let passed = launch_in(
            &cwd,
            "agy",
            &[
                "--settings",
                r#"{"permissions":{"allow":["read(*)"]}}"#,
                "--settings=mine.json",
                "go",
            ],
            &environment,
        );
        assert_eq!(
            settings(&passed),
            json!({
            "permissions": { "allow": ["read(*)", "mcp(facaderun_facade/*)"] }, "theme": "light",
            })
        );
        assert_eq!(
            passed
                .command
                .iter()
                .filter(|word| word.contains("--settings"))
                .count(),
            1,
            "{:?}",
            passed.command
        );
        assert_eq!(passed.command, agy_command(&["go"]));
        // Settings Facade Framework cannot read stay as they are, without Facade Framework's rule.
        let unread = launch_in(&cwd, "agy", &["--settings", "missing.json"], &environment);
        assert_eq!(
            unread.command,
            [
                "agy",
                "--settings",
                "missing.json",
                "--add-dir",
                &in_run("agy-plugin")
            ]
        );
        assert!(
            unread.captures,
            "the plugin still reports new conversations"
        );
        assert_eq!(
            unread
                .command
                .iter()
                .filter(|word| *word == "--settings")
                .count(),
            1
        );

        let rule = built_in("agy");
        let report = report();
        let server = test_server(&cwd, report.folder());
        let environment = BTreeMap::new();
        let first = "1".repeat(64);
        let second = "2".repeat(64);
        let managed = start(
            rule,
            &[],
            Some(&report),
            Some(&Server {
                credential: &first,
                ..server
            }),
            &environment,
            PERSON,
        );
        let resumed = resume(
            rule,
            "dc2e7f8d-c453-43f5-8619-d8d49f7c7478",
            &[],
            Some(&report),
            Some(&Server {
                credential: &second,
                ..server
            }),
            &environment,
            PERSON,
        )
        .unwrap();
        assert!(managed.tools.given() && resumed.tools.given());
        let plugin = plugin_of(&managed);
        let file = |name: &str| {
            let found = plugin.iter().find(|(file, _)| file == name);
            found.unwrap().1.as_str()
        };
        let config: Value = serde_json::from_str(file("mcp_config.json")).unwrap();
        let relay = launcher_text(&config["mcpServers"]["facade"]);
        assert!(relay.contains(server.program), "{relay}");
        assert_eq!(plugin, plugin_of(&resumed));
        for (launch, credential) in [(managed, first), (resumed, second)] {
            assert_eq!(
                launch.env.own,
                [("FACADE_RUN_TOKEN".to_owned(), credential)].into()
            );
        }

        std::fs::remove_dir_all(&home).unwrap();
        std::fs::remove_dir_all(&cwd).unwrap();
    }

    /// The launcher removes the run credential from the environment and passes it to the relay.
    /// Without a credential, it starts the relay for a Guest.
    #[cfg(unix)]
    #[test]
    fn the_launcher_starts_the_relay_with_or_without_a_credential() {
        let run = |relay: &str, token: Option<&str>| {
            let (program, args) = launcher(relay);
            let mut command = std::process::Command::new(program);
            command.args(args).env_remove("FACADE_RUN_TOKEN");
            command.envs(token.map(|token| ("FACADE_RUN_TOKEN", token)));
            let output = command.output().unwrap();
            assert!(output.status.success(), "{output:?}");
            String::from_utf8(output.stdout).unwrap()
        };
        assert_eq!(run("/bin/echo", Some("ab12")), "--run-credential ab12\n");
        for token in [Some(""), None] {
            assert_eq!(run("/bin/echo", token), "\n");
            assert!(!run("/usr/bin/env", token).contains("FACADE_RUN_TOKEN"));
        }
    }

    /// Antigravity takes the longest of all the CLIs to display pasted text. It can display at most
    /// 540 lines before the delivery deadline.
    #[test]
    fn a_message_has_no_more_lines_than_antigravity_takes_in_a_delivery() {
        const { assert!(MAX_MESSAGE_LINES <= 540) };
    }

    /// An option Facade Framework sets or decides is refused in every spelling the CLI takes:
    /// alone with its value, after `=`, a short one with its value attached, an alias.
    #[test]
    fn an_option_facade_sets_or_decides_is_refused_in_every_spelling_its_cli_takes() {
        assert_eq!(
            refused("agy", &["--mode", "plan", "--sandbox"]),
            ["0:--mode", "2:--sandbox"]
        );
    }

    /// Antigravity, a Go program, reads a long option after one dash, and has it refused so too.
    #[test]
    fn one_dash_long_options_are_read_as_their_cli_reads_them() {
        assert_eq!(
            refused(
                "agy",
                &[
                    "-mode",
                    "plan",
                    "-model=x",
                    "-sandbox",
                    "-print",
                    "-continue",
                    "-c"
                ]
            ),
            [
                "0:-mode",
                "2:-model",
                "3:-sandbox",
                "4:-print",
                "5:-continue",
                "6:-c"
            ]
        );
        assert!(refused("agy", &["-add-dir", "/a"]).is_empty());
    }

    /// The CLI takes a model and an effort in its own spelling (SET-12).
    #[test]
    fn a_model_and_an_effort_go_in_the_cli_s_own_spelling() {
        assert_eq!(choice_args("agy", None, Some("high")), ["--effort", "high"]);
    }

    /// A start's own words choose a model or an effort in any spelling the CLI reads, but never
    /// inside another option's value or after the end of the options (SET-12).
    #[test]
    fn a_start_s_own_words_choose_a_model_or_an_effort_in_the_cli_s_spelling() {
        assert_eq!(chosen("agy", &["-model", "m"]), (true, false));
        assert_eq!(chosen("agy", &["--effort=high"]), (false, true));
        assert_eq!(chosen("agy", &["--project", "-model"]), (false, false));
    }

    /// What a launch added to its CLI's environment comes out again, and what the person set
    /// stays.
    #[test]
    fn what_a_launch_added_to_the_environment_comes_out_again() {
        assert!(adds_to_environment("agy", &[("PATH", "/bin")]));
    }

    /// A person's start or resume with YOLO adds the rule's work arguments and settings.
    #[test]
    fn person_yolo_adds_the_work_arguments_and_settings() {
        let settings = json!({ "enableTerminalSandbox": false });
        yolo_adds(
            "agy",
            &["--mode", "accept-edits", "--dangerously-skip-permissions"],
            Some(settings),
        );
    }

    /// Antigravity names a plugin's server after the plugin, so Facade Framework's is
    /// `facaderun_facade`, and its run is given the tools beside a `facade` server in the person's
    /// own MCP configuration, with no launch note and the person's file unchanged.
    #[test]
    fn a_facade_server_of_the_person_s_own_withholds_no_tools() {
        let own = OwnServer::new("agy");
        let file = own.home.join(".gemini/config/mcp_config.json");
        write(file.clone(), &servers("mcpServers", MINE));
        let started = launch_in(
            &own.cwd,
            "agy",
            &[],
            &[("HOME", own.home.to_str().unwrap())],
        );
        assert_eq!(started.tools, GivenTools::Injected);
        assert!(started.warnings.is_empty(), "{:?}", started.warnings);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            servers("mcpServers", MINE)
        );
    }

    #[test]
    fn the_hooks_name_the_cli_as_it_is_registered() {
        hooks_name_the_registered_cli("agy", "--cli copied");
    }

    /// Antigravity's merged settings, which may hold the person's keys, reach it in a file of the
    /// run's, and its command line names only that file (START-28).
    #[test]
    fn antigravity_s_settings_reach_it_in_a_file_of_the_run_s_never_on_its_command_line() {
        let cwd = scratch("agysecret");
        let secret = r#"{ "mcpServers": { "mine": { "env": { "TOKEN": "s3cret" } } } }"#;
        write(cwd.join("mine.json"), secret);
        let agy = launch_in(
            &cwd,
            "agy",
            &["--settings", "mine.json", "go"],
            &[("HOME", "/nowhere/home")],
        );
        assert_eq!(after(&agy, "--settings"), in_run("settings.json"));
        assert!(
            agy.command.iter().all(|word| !word.contains("s3cret")),
            "{:?}",
            agy.command
        );
        assert_eq!(
            passed_settings(&agy)["mcpServers"]["mine"]["env"]["TOKEN"],
            "s3cret"
        );
    }

    /// START-28. Do not copy a saved title into the run, replace an explicit title or enable a disabled one.
    #[test]
    fn title_settings_stay_with_antigravity() {
        let home = scratch("agytitle");
        let file = home.join(".gemini/antigravity-cli/settings.json");
        let environment = [("HOME", home.to_str().unwrap())];
        for enabled in [true, false] {
            let saved = json!({"title":{"type":"command","command":"echo mine","refresh":5,"enabled":enabled}});
            write(file.clone(), &saved.to_string());
            let run = launch("agy", &[], &environment);
            assert!(passed_settings(&run).get("title").is_none());
            let title = json!({"command":"echo \"passed\"\n","enabled":enabled});
            let settings = json!({"title":title}).to_string();
            let passed = launch("agy", &["--settings", &settings], &environment);
            assert_eq!(passed_settings(&passed)["title"], title);
            assert_eq!(std::fs::read_to_string(&file).unwrap(), saved.to_string());
        }
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// START-19. Missing settings no longer cause a loss of session reporting.
    #[test]
    fn start_19_unreadable_settings_leave_the_plugin_intact() {
        let launch = launch("agy", &["--settings", "missing-user-settings.json"], &[]);
        assert!(launch.captures);
        assert!(launch.warnings.is_empty());
        assert!(
            plugin_of(&launch)
                .iter()
                .any(|(name, _)| name == "hooks.json")
        );
    }

    /// The plugin can report sessions without adding an MCP server or overriding settings.
    #[test]
    fn a_start_without_the_tools_still_reports_its_session() {
        let agy = start(
            built_in("agy"),
            &words(&["x"]),
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        );
        assert!(agy.captures);
        assert_eq!(passed_settings(&agy), json!({}));
        assert_eq!(agy.command, agy_command(&["x"]));
        assert_eq!(
            plugin_of(&agy)
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["plugin.json", "hooks.json"]
        );
    }

    /// YOLO's run settings join the person's own: Antigravity's trusted folders are theirs, from
    /// their settings file, and the launch's, with its terminal sandbox off where they turned it
    /// on.
    #[test]
    fn yolo_s_run_settings_join_the_person_s_own() {
        let folder = Path::new(YOLO_FOLDER);
        let home = facade_base::test_support::TestFolder::new("rules-yolosettings");
        let saved = home.join(".gemini/antigravity-cli");
        std::fs::create_dir_all(&saved).unwrap();
        std::fs::write(
            saved.join("settings.json"),
            r#"{ "trustedWorkspaces": ["/mine"], "enableTerminalSandbox": true, "theme": "dark" }"#,
        )
        .unwrap();
        let agy = start(
            built_in("agy"),
            &[],
            Some(&report()),
            None,
            &home_environment(&home, &[]),
            LaunchPolicy {
                unattended: true,
                yolo: Some(folder),
            },
        );
        assert_eq!(
            passed_settings(&agy)["trustedWorkspaces"],
            json!(["/mine", YOLO_FOLDER])
        );
        assert_eq!(passed_settings(&agy)["enableTerminalSandbox"], false);
        assert!(
            passed_settings(&agy).get("theme").is_none(),
            "only what YOLO adds to goes in"
        );
    }

    /// The merge reads the person's words as Antigravity reads them (SET-11): `-settings` and
    /// `-settings=` are its `--settings`, merged into the one Facade Framework passes; and one
    /// that is another option's value is that option's, and stays.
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
        for given in [
            &["-settings", r#"{"theme":"light"}"#][..],
            &[r#"-settings={"theme":"light"}"#],
            &[r#"--settings={"theme":"light"}"#],
        ] {
            let agy = launch("agy", given, &environment);
            assert_eq!(
                (
                    passed_settings(&agy)["theme"].as_str(),
                    named(&agy, "settings")
                ),
                (Some("light"), 1),
                "{given:?}: {:?}",
                agy.command
            );
        }
        let valued = launch(
            "agy",
            &["--project", r#"-settings={"theme":"light"}"#],
            &environment,
        );
        assert!(
            passed_settings(&valued).get("theme").is_none(),
            "{:?}",
            valued.command
        );
        assert_eq!(
            valued.command,
            agy_command(&["--project", r#"-settings={"theme":"light"}"#])
        );
    }
}
