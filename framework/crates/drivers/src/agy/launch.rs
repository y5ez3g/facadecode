//! What a run of Antigravity adds: a plugin with the tools, which it reads from a workspace root in
//! the run's private folder, and settings in a file of the run's that `--settings` names. The plugin
//! holds no credential: the run's variables reach its server through the CLI's environment. Its
//! rules file gives the model the run's instructions, as Antigravity puts the rules of its plugins
//! in the prompt and only saves the instructions of an MCP server (START-27). Its tools are allowed for the run by the settings, beside the person's own rules.
//! Antigravity reads MCP servers only from plugins and its global configuration, and names a
//! plugin's server `<plugin>_<server>`, so the run's is `facade_facade`.
//! Antigravity overrides the saved value of each key in `--settings` for the session, so the
//! driver first merges the run's settings with the person's settings.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::programs::{encoded_powershell, powershell_word, shell_word};
use facade_base::system::{SYSTEM, System, home_folder_in};
use facade_kernel::interface::arguments::{Found, without_spans};
use facade_kernel::interface::launch::{FilePart, Launch, LaunchPlan, NoteAt, Run};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, RUN_TOKEN, Relay, SERVER};
use serde_json::{Map, Value, json};

use super::{Driver, PLUGIN_FOLDER, PLUGIN_ROOT};

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        let tools = plan.give_tools(run, Ok);
        let mut ours = None;
        if let Some(relay) = tools {
            ours = Some(json!({ "permissions": { "allow": [ALLOW_TOOLS] } }));
            plan.env
                .own
                .insert(RUN_TOKEN.into(), relay.credential.into());
        }
        if run.yolo {
            let ours = ours.get_or_insert_with(|| json!({}));
            ours["enableTerminalSandbox"] = json!(false);
            if run.unattended {
                ours["trustedWorkspaces"] = json!([run.cwd.to_string_lossy()]);
            }
        }
        if (tools.is_some() || run.session_file.is_some())
            && let Some(merged) = merged(run, ours.as_ref(), &plan.args.words)
        {
            plan.args.settings = merged.args;
            plan.args.words = merged.words;
            let file = (RUN_FILE.into(), merged.text);
            plan.files.push((FilePart::Settings, file));
            plan.captures = run.session_file.is_some();
        }
        if let Some(relay) = tools {
            let naming = naming(run.cwd);
            let files = plugin_files(naming.name, &relay);
            place_plugin(plan, &naming, files, run.folder);
        }
        Ok(())
    }
}

/// The permission rule that lets every tool of the run's plugin's server run without asking:
/// Antigravity names a plugin's server `<plugin>_<server>`.
const ALLOW_TOOLS: &str = "mcp(facade_facade/*)";

/// What the manifest of a plugin `version` writes says of it. Facade Extension 0.1.5 takes a
/// `facade` plugin whose description begins "The Facade Code tools" for its own.
fn plugin_description(version: &str) -> String {
    format!(
        "Facade Framework {version}: start agents, send and read messages, and read or type into \
         agent terminals."
    )
}

/// The files of Antigravity's plugin called `name`, each its name in the plugin's folder and its
/// text: its manifest, which names this version; the MCP configuration of Facade Framework's
/// server, which names its Facade home (START-67); and the run's instructions, as its rules. The
/// launcher takes the current run's relay credential from the CLI's environment, so the files hold
/// no credential.
fn plugin_files(name: &str, relay: &Relay) -> Vec<(String, String)> {
    let (launcher, args) = launcher(relay.program);
    let entry = json!({ "command": launcher, "args": args, "env": { "FACADE_HOME": relay.home } });
    let manifest =
        json!({ "name": name, "description": plugin_description(&facade_base::build::version()) });
    let servers = json!({ "mcpServers": { SERVER: entry } });
    vec![
        ("plugin.json".into(), pretty(manifest)),
        ("mcp_config.json".into(), pretty(servers)),
        (RULES_FILE.into(), relay.instructions.into()),
    ]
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

/// The plugin's rules, which Antigravity puts in the prompt as they are.
const RULES_FILE: &str = "rules/AGENTS.md";

fn pretty(value: Value) -> String {
    format!("{value:#}\n")
}

/// Puts the run's plugin, `files`, in an additional workspace root in the run's private folder,
/// `run`, and nothing in the project.
fn place_plugin(plan: &mut LaunchPlan, naming: &Naming, files: Vec<(String, String)>, run: &Path) {
    let (name, folder) = (naming.name, naming.folder);
    let root = run.join(PLUGIN_ROOT);
    plan.args.late = vec!["--add-dir".into(), root.to_string_lossy().into_owned()];
    plan.args.late_noted = true;
    plan.note(NoteAt::End, format!(
        "Added --add-dir {} so Antigravity loads the Facade Framework plugin from this run's private folder.",
        root.display()
    ));
    if let Some((theirs, filter)) = &naming.skips {
        plan.note(NoteAt::End, format!(
            "Wrote {} in this run's private folder to exclude the facade plugin at {}. The existing plugin was left unchanged. Facade Framework removes the filter when the run ends.",
            filter.0,
            theirs.display()
        ));
        plan.files.push((FilePart::Noted, filter.clone()));
    }
    for (file, text) in files {
        let relative = format!("{PLUGIN_ROOT}/{folder}/{file}");
        plan.note(NoteAt::End, format!(
            "Wrote {relative} in this run's private folder for the plugin. Facade Framework removes this file when the run ends."
        ));
        plan.files.push((FilePart::Noted, (relative, text)));
    }
    if naming.skips.is_some()
        && let Some((_, (_, text))) =
            (plan.files.iter_mut()).find(|(_, (file, _))| file == RUN_FILE)
    {
        let (renamed, applied) = rename_rules(text, name);
        *text = renamed;
        if applied {
            plan.note(NoteAt::End, format!("Applied this run's Facade Framework MCP permissions to the {name}_facade server in its private settings."));
        }
    }
    plan.note(NoteAt::End, format!(
        "Added the {name}_facade MCP server for this run's Facade Framework tools. Antigravity reads MCP servers only from plugins and global configuration. It prefixes a plugin's server name with the plugin name."
    ));
}

const OTHER_NAME: &str = "facaderun";
const OTHER_FOLDER: &str = ".agents/plugins/facaderun";

/// The name of the run's plugin, and where it goes.
struct Naming {
    /// The run's plugin name, chosen to avoid a conflict with the project's plugin.
    name: &'static str,
    /// The plugin's folder in the run's workspace root.
    folder: &'static str,
    /// The project's own plugin, and the file in the run's folder, with its text, that skips it.
    skips: Option<(PathBuf, (String, String))>,
}

/// How the run's plugin is named beside what `project` holds. A project can hold a `facade` plugin of
/// its own, such as the Facade Extension's or the one Facade Framework 0.0.1 placed. The run's plugin
/// then takes another name, so that Antigravity loads it while a discovery manifest in its root skips
/// the project's, which stays as it is.
fn naming(project: &Path) -> Naming {
    let theirs = project.join(PLUGIN_FOLDER);
    if !theirs.exists() {
        return Naming {
            name: SERVER,
            folder: PLUGIN_FOLDER,
            skips: None,
        };
    }
    let filter = format!("{PLUGIN_ROOT}/.agents/plugins.json");
    let text = pretty(json!({ "exclude": [SERVER] }));
    Naming {
        name: OTHER_NAME,
        folder: OTHER_FOLDER,
        skips: Some((theirs, (filter, text))),
    }
}

/// The run's `settings` with each permission rule for the `facade` plugin's server also given to
/// the server of the plugin called `name`, and whether that added a rule.
fn rename_rules(settings: &str, name: &str) -> (String, bool) {
    let mut document: Value =
        serde_json::from_str(settings).expect("Facade's Antigravity settings");
    let mut applied = false;
    let permissions = document
        .get_mut("permissions")
        .and_then(Value::as_object_mut);
    let rules = permissions
        .into_iter()
        .flat_map(|permissions| permissions.values_mut());
    for rules in rules.filter_map(Value::as_array_mut) {
        let aliases: Vec<_> = rules
            .iter()
            .filter_map(Value::as_str)
            .filter_map(|rule| rule.strip_prefix("mcp(facade_facade/"))
            .map(|pattern| json!(format!("mcp({name}_facade/{pattern}")))
            .collect();
        for alias in aliases {
            if !rules.contains(&alias) {
                rules.push(alias);
                applied = true;
            }
        }
    }
    (pretty(document), applied)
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
/// same way into theirs; and their title settings, from both, with the title command of the run's
/// session report, which runs their own title command after it with the same input. None where
/// something of theirs cannot be read, or their title command cannot go through Antigravity's shell.
fn merged(run: &Run, ours: Option<&Value>, words: &[String]) -> Option<Merged> {
    // Read as Antigravity reads them: `-settings` too, and never another option's value.
    let given = run.profile().arguments().found(words, "--settings");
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
    let saved_object = |key: &str| match saved(key) {
        Some(Value::Object(object)) => object,
        _ => Map::new(),
    };
    let ours = ours.and_then(Value::as_object);
    for (key, value) in ours.into_iter().flatten() {
        let merged = match key.as_str() {
            "permissions" => {
                let mut permissions = match overlay.remove(key) {
                    Some(Value::Object(permissions)) => permissions,
                    _ => saved_object(key),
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
    if let Some(session_file) = run.session_file {
        let mut title = saved_object("title");
        if let Some(Value::Object(given)) = overlay.remove("title") {
            title.extend(given);
        }
        let enabled = title.get("enabled") != Some(&json!(false));
        let theirs = title
            .get("command")
            .and_then(Value::as_str)
            .filter(|_| enabled);
        // A title command cmd.exe cannot carry stays with Antigravity. As with settings Facade Framework
        // cannot read, Facade Framework adds nothing to the run's settings and gets no session this way.
        if SYSTEM == System::Windows
            && theirs.is_some_and(|command| command.contains(['"', '\r', '\n']))
        {
            return None;
        }
        let command = title_command(run, session_file, theirs);
        title.insert("type".into(), json!("command"));
        title.insert("enabled".into(), json!(true));
        title.insert("command".into(), json!(command));
        overlay.insert("title".into(), Value::Object(title));
    }
    let file = run.folder.join(RUN_FILE);
    let given = given.iter().map(|option| (option.index, option.span));
    Some(Merged {
        args: vec!["--settings".into(), file.to_string_lossy().into_owned()],
        text: format!("{:#}\n", Value::Object(overlay)),
        words: without_spans(words, given),
    })
}

/// Builds the title command that reports the run's session to `file`. The command names the CLI and
/// the Facade home and includes the person's title command `theirs`, if any.
fn title_command(run: &Run, file: &Path, theirs: Option<&str>) -> String {
    let (file, cli) = (file.to_string_lossy(), &run.profile().catalog.cli);
    match SYSTEM {
        System::Unix => format!(
            "{} hook title {} {}--cli {cli} --home {}",
            shell_word(run.facade),
            shell_word(&file),
            theirs
                .map(|theirs| shell_word(theirs) + " ")
                .unwrap_or_default(),
            shell_word(run.home),
        ),
        System::Windows => encoded_powershell(&format!(
            "& {} 'hook' 'title' {} {}'--cli' '{cli}' '--home' {}; exit $LASTEXITCODE",
            powershell_word(run.facade),
            powershell_word(&file),
            theirs
                .map(|theirs| powershell_word(theirs) + " ")
                .unwrap_or_default(),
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
    use facade_base::model::error::Reason;
    use facade_base::model::message::MAX_MESSAGE_LINES;
    use facade_kernel::interface::environment::remove_run_environment;
    use facade_kernel::interface::launch::{CommandLine, LaunchOrigin, plan};

    use super::super::tests::{agy_command, title_hook, title_hook_before};
    use super::*;
    use crate::test_support::{
        LaunchPolicy, MINE, OwnServer, PERSON, RUN_TOKEN, SESSION, Server, YOLO_FOLDER,
        a_child_has_no_run_token, adds_to_environment, after, built_in, by_system, choice_args,
        chosen, describes, entry, entry_problems, facade_server, given_file, given_tools,
        home_environment, hooks_name_the_registered_cli, in_run, json_of, launch, launch_in,
        launcher_text, noted_values, passed_settings, problem_at, refused, report, reporting,
        reports_its_session, resume, scratch, servers, start, test_server, words, write, yolo_adds,
    };

    /// START-18. The tools are part of its start.
    #[test]
    fn a_start_is_given_the_tools() {
        let tools = given_tools("agy");
        assert!(tools.given(), "{tools:?}");
    }

    /// START-16. The title command in `settings.json` calls `facade hook title` with the session
    /// file.
    #[test]
    fn start_16_a_start_reports_its_session() {
        reports_its_session("agy", |launch| {
            given_file(launch, "--settings", "settings.json").is_some_and(|text| {
                json_of(text)["title"]["command"] == reporting("agy", "title", &[SESSION])
            })
        });
    }

    /// The plugin's manifest names Facade Framework and the version that wrote it, never in the
    /// words the Facade Extension takes for its own plugin's.
    #[test]
    fn the_plugin_s_manifest_names_facade_framework_and_its_version() {
        let files = plugin_files(SERVER, &relay("/opt/facade-mcp"));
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
                origin: LaunchOrigin::Person,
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
        let filter = format!("{PLUGIN_ROOT}/.agents/plugins.json");
        let project_plugin = cwd.join(".agents/plugins/facade");
        let extra = run.join(PLUGIN_ROOT);
        let deny = [
            "mcp(facade_facade/send_message)",
            "mcp(other/*)",
            "mcp(facaderun_facade/send_message)",
        ];
        for (theirs, name, folder) in [
            (false, SERVER, ".agents/plugins/facade"),
            (true, "facaderun", ".agents/plugins/facaderun"),
        ] {
            if theirs {
                // A project's own facade plugin stays as it is, and the run's takes another name.
                std::fs::create_dir_all(&project_plugin).unwrap();
                std::fs::write(project_plugin.join("plugin.json"), r#"{"name":"facade"}"#).unwrap();
            }
            let launch = compose();
            let plugin = plugin_files(name, &relay("my/bin/facade-mcp"));
            let names: Vec<_> = plugin.iter().map(|(name, _)| name.as_str()).collect();
            assert_eq!(names, ["plugin.json", "mcp_config.json", "rules/AGENTS.md"]);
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
            assert!(launch.uses_run_credential);
            assert_eq!(naming(&cwd).name, name);
            let read = |name: &str| {
                serde_json::from_str::<Value>(
                    &launch.files.iter().find(|file| file.0 == name).unwrap().1,
                )
                .unwrap()
            };
            for (file, text) in plugin {
                let relative = format!("{PLUGIN_ROOT}/{folder}/{file}");
                assert!(launch.files.contains(&(relative.clone(), text)));
                assert!(
                    launch
                        .notes
                        .iter()
                        .any(|note| note.contains(&relative) && note.contains("when the run ends"))
                );
            }
            let server = format!("{name}_facade");
            assert!(launch.notes.iter().any(|note| {
                note.contains(&format!("Added the {server} MCP server"))
                    && note.contains("only from plugins and global configuration")
            }));
            let permissions = &read("settings.json")["permissions"];
            let skips = launch.notes.iter().any(|note| {
                note.contains("to exclude the facade plugin")
                    && note.contains(&project_plugin.to_string_lossy().to_string())
            });
            if theirs {
                assert_eq!(read(&filter), json!({"exclude": ["facade"]}));
                assert!(skips);
                assert_eq!(
                    permissions["allow"],
                    json!(["mcp(facade_facade/*)", "mcp(facaderun_facade/*)"])
                );
                assert_eq!(permissions["deny"], json!(deny));
            } else {
                assert!(launch.files.iter().all(|(file, _)| *file != filter));
                assert!(!skips);
                assert_eq!(permissions["allow"], json!(["mcp(facade_facade/*)"]));
                assert_eq!(permissions["deny"], json!(deny[..2]));
                assert!(
                    !cwd.join(".agents").exists(),
                    "nothing written in the project"
                );
            }
            assert!(
                launch
                    .notes
                    .iter()
                    .all(|note| !note.contains("test-credential"))
            );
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
            instructions: "Instructions",
        }
    }

    /// The files of the plugin in `launch`, one of Antigravity's.
    fn plugin_of(launch: &CommandLine) -> Vec<(String, String)> {
        let name = |file: &str| {
            Some(
                file.strip_prefix("agy-plugin/.agents/plugins/facade/")?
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
        let expected = [
            "0:-c",
            "0:-p",
            "0:-i",
            "0:-c",
            "0:-p",
            "0:-i",
            "0:-c",
            "0:-p",
            "0:-i",
            "0:--print",
            "0:--mode",
            "0:--continue",
            "0:--sandbox",
            "0:--resume",
            "0:--resume",
            "0:-r",
            "0:-r",
        ];
        for (arg, expected) in spellings.iter().zip(expected) {
            assert_eq!(refused("agy", &[arg]), [expected], "{arg}");
        }
        // Go gives a flag that is no switch the next argument whatever it looks like: then it is
        // that flag's value
        assert!(refused("agy", &["--project", "-c=true"]).is_empty());
        assert!(refused("agy", &["-log-file", "--p"]).is_empty());
        assert!(refused("agy", &["--log-file", "--resume"]).is_empty());
        assert_eq!(refused("agy", &["-add-dir", "-i", "-i"]), ["2:-i"]);
        assert_eq!(
            refused("agy", &["-resume", "--mode", "-r", "--conversation"]),
            ["0:--resume", "2:-r"]
        );
    }

    /// Antigravity prints its help or version and exits before a managed session can start. Its
    /// rule's `exits` options are refused wherever they stand among a start's words and in an
    /// entry's `args`. `--version=false` gives the flag a value, and the session starts.
    #[test]
    fn antigravity_s_help_and_version_are_refused_before_a_managed_session() {
        let agy = entry("agy", r#"{"agy": {}}"#);
        for (words, option) in [
            (&["--help"][..], "--help"),
            (&["--project", "--help"], "--help"),
            (&["--help=mcp"], "--help"),
            (&["-h"], "-h"),
            (&["-version"], "-version"),
            (&["--", "--version"], "--version"),
        ] {
            let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
            let refusal = agy.launch_options(None, None, &words).unwrap_err();
            assert_eq!(refusal.data.reason, Reason::InvalidArgument, "{words:?}");
            assert_eq!(
                refusal.message,
                format!(
                    "Antigravity's {option} exits before a managed agent can start. Run Antigravity \
                     directly for this output."
                )
            );
        }
        assert!(
            agy.launch_options(None, None, &["--version=false".into()])
                .is_ok()
        );
        assert_eq!(
            entry_problems("agy", r#"{"args": ["--version"]}"#),
            [problem_at(
                28,
                "clis.agy.args[0] uses --version, which exits before a managed session can start"
            )]
        );
        let codex = entry("codex", r#"{"codex": {}}"#);
        assert!(codex.launch_options(None, None, &["--help".into()]).is_ok());
    }

    #[test]
    fn antigravity_gets_the_plugin_and_its_tools_allowed_beside_the_person_s_own_rules() {
        let agy = launch("agy", &["--model", "m"], &[("HOME", "/nowhere/home")]);
        assert_eq!(agy.tools, facade_server());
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
        assert_eq!(plugin["plugin.json"]["name"], "facade");
        assert_eq!(
            files
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["plugin.json", "mcp_config.json", "rules/AGENTS.md"]
        );
        let title = json!({ "type": "command", "enabled": true, "command": title_hook() });
        assert_eq!(
            passed_settings(&agy),
            json!({ "permissions": { "allow": ["mcp(facade_facade/*)"] }, "title": title })
        );
        assert_eq!(agy.command, agy_command(&["--model", "m"]));
        assert_eq!(
            agy.env.own,
            [("FACADE_RUN_TOKEN".to_owned(), RUN_TOKEN.to_owned())].into()
        );
        assert_eq!(
            files[2],
            (
                "rules/AGENTS.md".to_string(),
                "You are Facade agent #a3.".to_string()
            ),
            "START-27: the run's instructions, which Antigravity puts in the prompt"
        );
        assert_eq!(
            agy.files.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            [
                "settings.json",
                "agy-plugin/.agents/plugins/facade/plugin.json",
                "agy-plugin/.agents/plugins/facade/mcp_config.json",
                "agy-plugin/.agents/plugins/facade/rules/AGENTS.md",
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
                "allow": ["command(ls)", "mcp(facade_facade/*)"], "deny": ["mcp(other_other/*)"],
            },
            "title": title,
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
                "permissions": { "allow": ["read(*)", "mcp(facade_facade/*)"] }, "theme": "light",
                "title": title,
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
        assert!(!unread.captures, "and reports no session");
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
        assert!(managed.uses_run_credential && resumed.uses_run_credential);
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
            let mut environment = launch.env.own;
            assert_eq!(
                environment,
                [("FACADE_RUN_TOKEN".to_owned(), credential)].into()
            );
            remove_run_environment(rule, &mut environment);
            assert!(environment.is_empty());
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
                "0:--mode",
                "2:--model",
                "3:--sandbox",
                "4:--print",
                "5:--continue",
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

    /// A child launch from a run's environment does not carry the run's credential, which a run
    /// of Antigravity holds in FACADE_RUN_TOKEN for a server entry that is not for the run alone.
    #[test]
    fn a_child_launch_does_not_carry_the_run_s_token() {
        a_child_has_no_run_token("agy");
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

    /// SEC-23: the notes show the fixed values and the configuration keys that the rule names,
    /// and the subcommand that starts or resumes the CLI.
    #[test]
    fn launch_notes_show_the_values_and_keys_the_rule_names() {
        assert_eq!(
            noted_values("agy", true, false),
            ["Set --mode to accept-edits."]
        );
    }

    /// The launch notes say what gives the run the tools and reports its session.
    #[test]
    fn the_notes_describe_the_launch() {
        for launch in describes(
            "agy",
            "--settings",
            Some("settings.json"),
            &[
                "Added --settings.",
                "title command",
                "Configured the facade MCP server",
                "Configured the CLI to allow Facade Framework tools",
            ],
        ) {
            assert_eq!(launch.tools, facade_server());
        }
    }

    /// Antigravity names a plugin's server after the plugin, so Facade Framework's is
    /// `facade_facade`, and its run is given the tools beside a `facade` server in the person's
    /// own MCP configuration.
    #[test]
    fn a_facade_server_of_the_person_s_own_withholds_no_tools() {
        let own = OwnServer::new("agy");
        own.write_home(
            ".gemini/config/mcp_config.json",
            &servers("mcpServers", MINE),
        );
        own.given(&[]);
    }

    #[test]
    fn the_hooks_name_the_cli_as_it_is_registered() {
        hooks_name_the_registered_cli("agy", "--cli copied");
    }

    #[test]
    fn its_server_gives_the_run_no_instructions() {
        assert!(built_in("agy").instructs_by_hook());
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

    /// Antigravity reports its conversation through the title command of its `--settings`, whose
    /// input names the conversation it shows. The person's own title settings stay, and their own
    /// title command, where it is on, runs after Facade Framework's with the same input: from their
    /// `--settings`, or else their settings file.
    #[test]
    fn antigravity_reports_its_conversation_through_its_title_command_and_runs_the_person_s_own() {
        let home = scratch("agytitle");
        let file = home.join(".gemini/antigravity-cli/settings.json");
        let environment = [("HOME", home.to_str().unwrap())];
        let title = |launch: &CommandLine| passed_settings(launch)["title"].clone();
        write(
            file.clone(),
            r#"{ "title": { "type": "command", "command": "echo mine", "refresh": 5 } }"#,
        );
        let theirs = title_hook_before(" 'echo mine'");
        assert_eq!(
            title(&launch("agy", &[], &environment)),
            json!({ "type": "command", "enabled": true, "command": theirs, "refresh": 5 })
        );
        let passed = launch(
            "agy",
            &["--settings", r#"{ "title": { "command": "echo passed" } }"#],
            &environment,
        );
        assert_eq!(
            title(&passed)["command"],
            title_hook_before(" 'echo passed'"),
            "theirs for the session goes first"
        );
        write(
            file,
            r#"{ "title": { "type": "command", "command": "echo off", "enabled": false } }"#,
        );
        assert_eq!(
            title(&launch("agy", &[], &environment))["command"],
            title_hook(),
            "a title command they turned off stays off"
        );
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn notes_do_not_claim_hooks_for_unreadable_settings() {
        let launch = launch("agy", &["--settings", "missing-user-settings.json"], &[]);
        let notes = launch.notes.join("\n");
        assert!(!launch.captures);
        assert!(!notes.contains("Added --settings."));
        assert!(!notes.contains("title command"));
        assert!(!notes.contains("Configured the CLI to allow Facade Framework tools"));
        assert!(notes.contains("could not add CLI session reporting"));
    }

    /// Without Facade Framework's tools, a run still reports its session, through the settings
    /// the tools go in.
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
        let settings =
            json!({ "title": { "type": "command", "enabled": true, "command": title_hook() } });
        assert_eq!(passed_settings(&agy), settings);
        assert_eq!(
            (agy.command, agy.captures),
            (
                words(&["agy", "--settings", &in_run("settings.json"), "x"]),
                true
            )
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
                origin: LaunchOrigin::Agent,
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
