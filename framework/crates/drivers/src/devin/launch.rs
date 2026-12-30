//! Devin reads the run's settings, including the session hook and tool approval, from the file
//! named by `--config`. It reads MCP servers only from its user and project files. On Windows, no
//! environment variable selects its configuration folder. Runs in the same project folder share a
//! server entry.
//!

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use facade_base::files::SharedFiles;
use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::programs::{encoded_powershell, powershell_word, shell_word};
use facade_base::system::{SYSTEM, System, env_var};
use facade_kernel::interface::launch::{Launch, LaunchPlan, Project, Run};
use serde_json::{Map, Value, json};

use super::Driver;
use super::tools::{PROJECT_FILE, add, take_out};

/// The variable that turns Devin's sandbox on.
const SANDBOX: &str = "DEVIN_SANDBOX";

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        plan.shared_files = SharedFiles::in_project(run.cwd, &[PROJECT_FILE]);
        if run.yolo && env_var(run.env, SANDBOX).is_some_and(|value| !value.is_empty()) {
            plan.env.settings.insert(SANDBOX.into(), "false".into());
        }
        let config_dir = self.config_dir(run.env);
        let tools = plan.give_tools(run, |relay| Ok((relay, tools(run, config_dir.clone())?)));
        let mut settings = None;
        if let Some((relay, settings_value)) = tools {
            plan.share_tools(&relay);
            settings = Some(settings_value);
        }
        let hook = run
            .session_file
            .map(|file| session_hook(run, &file.to_string_lossy()));
        if (settings.is_some() || hook.is_some())
            && let Some(file) = settings_file(run, settings, hook, config_dir)
        {
            let path = run.folder.join(&file.0).to_string_lossy().into_owned();
            plan.args.settings = vec!["--config".into(), path];
            plan.files.push(file);
        }
        // Without the hook, Devin still names its session in the terminal.
        plan.captures = run.session_file.is_some();
        Ok(())
    }

    fn on_start(
        &self,
        project: &Project<'_>,
        shared_tools: Option<bool>,
        files: &mut SharedFiles,
    ) -> Result<Vec<String>, String> {
        let Some(shared_tools) = shared_tools else {
            files.add(project.folder.join(PROJECT_FILE));
            return Ok(Vec::new());
        };
        if shared_tools {
            add(project)?;
        }
        Ok(Vec::new())
    }

    fn on_end(&self, project: &Project<'_>, unused: &[PathBuf]) -> Result<(), String> {
        if unused.contains(&project.folder.join(PROJECT_FILE)) {
            take_out(project)?;
        }
        Ok(())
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

/// The person's settings for `run`, with the tools allowed and its hooks, read in `config_dir`.
fn tools(run: &Run, config_dir: Option<PathBuf>) -> Result<Value, String> {
    let mut settings = user_settings(run.cwd, config_dir)?;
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
    Ok(settings)
}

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

/// The object at `key` in `value`, added where it is missing; `place` names `value` in an error.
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
        .ok_or_else(|| format!("{place} has a {key} value that is not an object"))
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

/// The person's settings in Devin's configuration folder, `config_dir`.
fn user_settings(cwd: &Path, config_dir: Option<PathBuf>) -> Result<Value, String> {
    let user = config_dir.map(|path| cwd.join(path));
    Ok(user
        .as_ref()
        .map(|dir| read_object(&dir.join("config.json")))
        .transpose()?
        .unwrap_or_else(|| json!({})))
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use facade_base::test_support::TestFolder;
    use facade_kernel::interface::launch::GivenTools;
    use facade_kernel::interface::mcp::{RUN_TOKEN, Relay, SERVER};

    use super::super::tools::shared_server;
    use super::*;
    use crate::test_support::{
        self, LaunchPolicy, PERSON, YOLO_FOLDER, adds_to_environment, after, built_in, given_file,
        in_run, json_of, launch_in, launcher_text, reports_its_session, resume, scratch, start,
        starts_with_report, write,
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
        };
        let rules: Value = serde_json::from_str(include_str!("devin.json")).unwrap();
        let driver: Driver = serde_json::from_value(rules["own"].clone()).unwrap();
        let run = Run {
            cli: crate::catalog().get("devin").unwrap().unwrap(),
            program: &["devin".into()],
            words: &[],
            resume: None,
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
        let wired = prepared();
        assert_eq!(wired.tools, GivenTools::Shared);
        let added = json!({ "mcpServers": { SERVER: shared_server(relay.program, relay.home) } });
        let server_entry = &added["mcpServers"][SERVER];
        assert_eq!(server_entry["env"], json!({ "FACADE_HOME": relay.home }));
        assert!(!added.to_string().contains(&token));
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
        let [(name, text)] = &wired.files[..] else {
            panic!("the run has files beside its settings");
        };
        assert_eq!(name, RUN_SETTINGS);
        let settings: Value = serde_json::from_str(text).unwrap();
        assert_eq!(settings["permissions"]["allow"], json!(["mcp__facade__*"]));

        // A later run in the folder shares the entry an earlier one added, beside the person's.
        let file = cwd.join(PROJECT_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut config = added;
        config["mcpServers"]["db"] = json!({ "command": "db-mcp" });
        std::fs::write(&file, config.to_string()).unwrap();
        assert_eq!(prepared().tools, GivenTools::Shared);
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

    /// START-16. The person's settings cannot be read, so there is no hook, but Devin names its
    /// session in the terminal.
    #[test]
    fn start_16_a_run_without_the_hook_reports_its_session() {
        let root = scratch("devin-no-hook");
        let config = root.join("config");
        write(config.join("devin/config.json"), "{not json");
        let folder = config.to_str().unwrap();
        let environment = [
            ("HOME", root.to_str().unwrap()),
            ("XDG_CONFIG_HOME", folder),
            ("APPDATA", folder),
        ];
        let launch = launch_in(&root, "devin", &[], &environment);
        assert!(!launch.tools.given(), "{:?}", launch.tools);
        assert!(launch.files.is_empty());
        assert!(launch.captures);
        assert_eq!(launch.warnings, [""; 0]);
    }

    /// SEC-2. With YOLO on, a start and a resume turn off the sandbox that the environment turns on.
    /// They leave the variable alone if it is empty or missing or if YOLO is off.
    #[test]
    fn sec_2_yolo_turns_off_the_sandbox_the_environment_turns_on() {
        let devin = built_in("devin");
        let on = LaunchPolicy {
            yolo: Some(Path::new(YOLO_FOLDER)),
            ..PERSON
        };
        for (own, policy, given) in [
            (Some("true"), on, Some("false")),
            (Some(""), on, None),
            (None, on, None),
            (Some("true"), PERSON, None),
        ] {
            let own = own.map(|value| (SANDBOX.to_string(), value.to_string()));
            let environment = BTreeMap::from_iter(own);
            let started = start(devin, &[], None, None, &environment, policy);
            let resumed = resume(devin, "quiet-harbor", &[], None, None, &environment, policy);
            for launch in [started, resumed.unwrap()] {
                let value = launch.env.settings.get(SANDBOX);
                assert_eq!(value.map(String::as_str), given, "{environment:?}");
            }
        }
    }

    #[test]
    fn devin_prefers_the_run_relay_to_a_command_only_cursor_entry() {
        let root = scratch("devin-side-by-side");
        let cwd = root.join("home");
        let user_config = root.join("config");
        let cursor = cwd.join(".cursor/mcp.json");
        let old =
            r#"{ "mcpServers": { "facade": { "command": "/other/framework/bin/facade-mcp" } } }"#;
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
            json!({"claude": false})
        );
        assert_eq!(content(setting)["theme_mode"], "dark");
        // The run's server is the entry the Devin runs in the folder share, holding no identity.
        let relay = shared_server("/opt/facade-mcp", "/home/.facade");
        let launcher = launcher_text(&relay);
        if cfg!(windows) {
            assert_eq!(relay["command"], "/opt/facade-mcp");
            assert_eq!(launcher, "--run-credential-from-env");
        } else {
            assert!(launcher.contains("/opt/facade-mcp"), "{launcher}");
        }
        assert!(!relay.to_string().contains(test_support::RUN_TOKEN));
        assert_eq!(launch.env.own["FACADE_RUN_TOKEN"], test_support::RUN_TOKEN);
        assert_eq!(launch.tools, GivenTools::Shared);
        assert!(launch.captures);
        assert_eq!(std::fs::read_to_string(cursor).unwrap(), old);
    }

    /// What a launch added to its CLI's environment comes out again, and what the person set
    /// stays.
    #[test]
    fn what_a_launch_added_to_the_environment_comes_out_again() {
        assert!(adds_to_environment("devin", &[("PATH", "/bin")]));
    }

    /// A `facade` server of the person's own, in the user MCP file, another project file or an
    /// import, withholds no tools and earns no launch note. The person's files stay as they are.
    /// In the file the runs share, it does (SEC-42).
    #[test]
    fn a_facade_server_of_the_person_s_own_withholds_no_tools() {
        let root = scratch("devin-own-server");
        let (home, cwd) = (root.join("home"), root.join("project"));
        std::fs::create_dir_all(&cwd).unwrap();
        let theirs = r#"{"mcpServers":{"facade":{"command":"mine"}}}"#;
        let files = [
            home.join(".config/devin/mcp_config.json"),
            cwd.join(".devin/config.json"),
            cwd.join(".mcp.json"),
            cwd.join(".cursor/mcp.json"),
        ];
        for file in &files {
            write(file.clone(), theirs);
        }
        let started = launch_in(
            &cwd,
            "devin",
            &[],
            &[
                ("HOME", home.to_str().unwrap()),
                ("XDG_CONFIG_HOME", home.join(".config").to_str().unwrap()),
                ("APPDATA", home.to_str().unwrap()),
            ],
        );
        assert_eq!(started.tools, GivenTools::Shared);
        assert!(started.warnings.is_empty(), "{:?}", started.warnings);
        for file in &files {
            assert_eq!(std::fs::read_to_string(file).unwrap(), theirs);
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
