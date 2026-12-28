use std::path::PathBuf;

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

use super::*;
use crate::formats::{encoded_powershell, encoded_powershell_words, launcher_text, shell_words};
use facade_base::system::{SYSTEM, System};

/// Antigravity's title command for the runs of these tests, which reports their session.
const TITLE: &str = "'/opt/facade' hook title '/home/.facade/framework/runs/a3/1f/session'";

/// `unix` on Unix, `windows` on Windows.
fn by_system(unix: &str, windows: &str) -> String {
    match SYSTEM {
        System::Unix => unix,
        System::Windows => windows,
    }
    .to_string()
}

/// A Muse Code hook for this run, including the variables Muse Code omits.
fn muse_hook(unix_args: &str, windows_args: &str) -> String {
    by_system(
        &format!("FACADE_AGENT='a3' FACADE_HOME='/home/.facade' '/opt/facade' hook {unix_args}"),
        &encoded_powershell(&format!(
            "$env:FACADE_AGENT='a3'; $env:FACADE_HOME='/home/.facade'; & '/opt/facade' 'hook' {windows_args}; exit $LASTEXITCODE"
        )),
    )
}

fn muse_session_hook() -> String {
    muse_hook(
        "session-start '/home/.facade/framework/runs/a3/1f/session'",
        "'session-start' '/home/.facade/framework/runs/a3/1f/session'",
    )
}

/// [`TITLE`] for the shell Antigravity runs it with.
fn title_hook() -> String {
    by_system(
        TITLE,
        &encoded_powershell(
            "& '/opt/facade' 'hook' 'title' '/home/.facade/framework/runs/a3/1f/session'; exit $LASTEXITCODE",
        ),
    )
}

/// `name` in the run folder of these tests, as the system joins it.
fn in_run(name: &str) -> String {
    Path::new("/home/.facade/framework/runs/a3/1f")
        .join(name)
        .to_string_lossy()
        .into_owned()
}
use crate::find;
use crate::{
    INSTRUCTIONS_FILE, RUN_CREDENTIAL_ARG, SKILL_FILE, Server, guest_entry_serves_run,
    runs_start_guest_entry,
};

const RUN_TOKEN: &str = "3333333333333333333333333333333333333333333333333333333333333333";

/// Where the runs of these tests report their session.
fn report() -> crate::SessionReport<'static> {
    let (file, cwd) = (
        std::path::Path::new("/home/.facade/framework/runs/a3/1f/session"),
        std::path::Path::new("/nowhere/project"),
    );
    crate::SessionReport {
        facade: "/opt/facade",
        file,
        cwd,
    }
}

fn words(line: &[&str]) -> Vec<String> {
    line.iter().map(|word| word.to_string()).collect()
}

/// Starts `cli` with Facade Framework's server, in an environment holding `environment`.
fn launch(cli: &str, given: &[&str], environment: &[(&str, &str)]) -> CommandLine {
    launch_in(Path::new("/nowhere/project"), cli, given, environment)
}

/// Starts `cli` in `cwd` with Facade Framework's server, in an environment holding `environment`.
fn launch_in(cwd: &Path, cli: &str, given: &[&str], environment: &[(&str, &str)]) -> CommandLine {
    let env = run_variables();
    let folder = PathBuf::from("/home/.facade/framework/runs/a3/1f");
    launch_with_server(cli, given, test_server(cwd, &folder, &env), environment)
}

fn launch_with_server(
    cli: &str,
    given: &[&str],
    server: Server<'_>,
    environment: &[(&str, &str)],
) -> CommandLine {
    let mut environment: BTreeMap<String, String> = environment
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    // The home a test names is the CLIs' home on either system.
    if let Some(home) = environment.get("HOME").cloned() {
        environment.entry("USERPROFILE".into()).or_insert(home);
    }
    start_managed_launch_command(
        find(cli).unwrap().unwrap(),
        &words(given),
        Some(&report()),
        Some(&ManagedServer {
            server,
            args: &words(&[RUN_CREDENTIAL_ARG, RUN_TOKEN]),
        }),
        &environment,
        PERSON,
    )
}

fn test_server<'a>(cwd: &'a Path, folder: &'a Path, env: &'a [(String, String)]) -> Server<'a> {
    Server {
        program: "/opt/facade-mcp",
        env,
        folder,
        instructions: "You are Facade agent #a3.",
        cwd,
        facade: "/opt/facade",
    }
}

/// The variables of the run, which Facade Framework sets in its CLI's environment besides what the launch
/// adds.
fn run_variables() -> [(String, String); 2] {
    [
        ("FACADE_AGENT".to_string(), "a3".to_string()),
        ("FACADE_HOME".to_string(), "/home/.facade".to_string()),
    ]
}

fn after<'a>(launch: &'a CommandLine, word: &str) -> &'a str {
    &launch.command[launch
        .command
        .iter()
        .position(|each| each == word)
        .unwrap_or_else(|| panic!("no {word} in {:?}", launch.command))
        + 1]
}

#[test]
fn claude_gets_a_server_file_of_the_run_its_tools_allowed_and_no_project_facade_server() {
    let launch = launch("claude", &["--model", "opus"], &[]);
    assert_eq!(launch.tools, Tools::Injected);
    assert_eq!(after(&launch, "--mcp-config"), in_run("mcp.json"));
    assert_eq!(after(&launch, "--allowedTools"), "mcp__facade");
    assert!(!launch.command.iter().any(|word| word == "--plugin-dir"));
    assert_eq!(
        launch.command[launch.command.len() - 2..],
        words(&["--model", "opus"]),
        "the person's words come last"
    );
    let (name, text) = &launch.files[0];
    assert_eq!(name, "mcp.json");
    let config: Value = serde_json::from_str(text).unwrap();
    assert_eq!(
        config["mcpServers"]["facade"],
        json!({
            "type": "stdio", "command": "/opt/facade-mcp", "args": [RUN_CREDENTIAL_ARG, RUN_TOKEN],
            "env": { "FACADE_HOME": "/home/.facade" },
        })
    );
    let settings: Value = serde_json::from_str(after(&launch, "--settings")).unwrap();
    assert_eq!(settings["disabledMcpjsonServers"], json!(["facade"]));
    assert!(
        launch
            .launch_notes
            .iter()
            .any(|note| note.contains("a same-name entry in the project or a parent folder"))
    );
    let own = launch_with_settings(r#"{"disabledMcpjsonServers":["mine"],"model":"opus"}"#);
    assert_eq!(
        (own["disabledMcpjsonServers"].clone(), own["model"].clone()),
        (json!(["mine", "facade"]), json!("opus")),
        "the person's list keeps its own"
    );
}

fn launch_with_settings(own: &str) -> Value {
    serde_json::from_str(after(
        &launch("claude", &["--settings", own], &[]),
        "--settings",
    ))
    .unwrap()
}

/// Claude Code's `--mcp-config` and `--allowedTools` take every value up to the next option:
/// the person's words never come right after them, so a prompt stays the prompt and never
/// becomes an allowed tool.
#[test]
fn claude_s_options_that_take_many_values_never_take_the_person_s_words() {
    let values = |launch: &CommandLine, option: &str| -> Vec<String> {
        let at = launch
            .command
            .iter()
            .position(|word| word == option)
            .unwrap_or_else(|| panic!("no {option} in {:?}", launch.command));
        launch.command[at + 1..]
            .iter()
            .take_while(|word| !word.starts_with('-'))
            .cloned()
            .collect()
    };
    let started = launch("claude", &["fix the bug"], &[]);
    assert_eq!(
        values(&started, "--allowedTools"),
        ["mcp__facade"],
        "{:?}",
        started.command
    );
    assert_eq!(values(&started, "--mcp-config").len(), 1);
    assert_eq!(started.command.last().unwrap(), "fix the bug");
    // Without the hook's options after them, as where the person's own settings cannot be read,
    // they go after the person's words, before a `--` of theirs.
    let unread = launch(
        "claude",
        &["--settings", "{not json", "fix the bug", "--", "-a prompt"],
        &[],
    );
    assert_eq!(
        values(&unread, "--allowedTools"),
        ["mcp__facade"],
        "{:?}",
        unread.command
    );
    let at = |word: &str| unread.command.iter().position(|each| each == word).unwrap();
    assert!(
        at("fix the bug") < at("--mcp-config") && at("--allowedTools") < at("--"),
        "{:?}",
        unread.command
    );
    assert_eq!(unread.command.last().unwrap(), "-a prompt");

    let separate = launch(
        "claude",
        &[
            "--mcp-config=first.json",
            "--mcp-config",
            "second.json",
            "third.json",
            "--",
            "-a prompt",
        ],
        &[],
    );
    assert!(
        separate.command.ends_with(&words(&[
            "--mcp-config=first.json",
            "--mcp-config",
            "second.json",
            "third.json",
            "--mcp-config",
            &in_run("mcp.json"),
            "--",
            "-a prompt",
        ])),
        "{:?}",
        separate.command
    );
    assert_eq!(values(&separate, "--allowedTools"), ["mcp__facade"]);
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
    let relay_args = format!(r#"mcp_servers.facade.args=["{RUN_CREDENTIAL_ARG}","{RUN_TOKEN}"]"#);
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
fn opencode_gets_the_server_in_the_person_s_own_inline_configuration_after_their_rules() {
    let config = |launch: &CommandLine| -> Value {
        serde_json::from_str(
            &launch
                .env
                .iter()
                .find(|(name, _)| name == "OPENCODE_CONFIG_CONTENT")
                .unwrap()
                .1,
        )
        .unwrap()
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
        one.env.into_iter().chain(run_variables()).collect();
    find("opencode")
        .unwrap()
        .unwrap()
        .remove_wiring_environment(&mut started);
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
    assert_eq!(projected.tools, Tools::Injected);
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
    assert!(crate::is_wiring_env_value(
        "OPENCODE_CONFIG_CONTENT",
        &inline.to_string(),
    ));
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
        (&Tools::Injected, alone.clone()),
        "a blank one is none"
    );
    let unreadable = launch("opencode", &[], &[("OPENCODE_CONFIG_CONTENT", "{not json")]);
    assert_eq!(
        unreadable.tools,
        Tools::NotGiven(
            "its OPENCODE_CONFIG_CONTENT is not a JSON object that Facade Framework can read"
                .into()
        )
    );
    assert!(
        !unreadable
            .env
            .iter()
            .any(|(name, _)| name == "OPENCODE_CONFIG_CONTENT"),
        "the person's own configuration stays as it is"
    );
}

#[test]
fn pi_gets_an_extension_of_the_run_that_registers_the_server_and_its_instructions() {
    let launch = launch("pi", &[], &[]);
    assert_eq!(after(&launch, "-e"), in_run("facade-pi.mjs"));
    let (name, text) = &launch.files[0];
    assert_eq!(name, "facade-pi.mjs");
    let entry = text
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix(r#"pi.registerMcpServer("facade", "#)?
                .strip_suffix(");")
        })
        .unwrap();
    let mut entry: Value = serde_json::from_str(entry).unwrap();
    assert!(
        entry
            .as_object_mut()
            .unwrap()
            .remove("description")
            .is_some_and(|description| description.is_string())
    );
    assert_eq!(
        entry,
        json!({
            "command": "/opt/facade-mcp",
            "args": [RUN_CREDENTIAL_ARG, RUN_TOKEN],
            "env": { "FACADE_HOME": "/home/.facade" },
            "exposure": "deferred",
            "timeout": 3660,
        })
    );
    assert!(
        text.contains(
            r#"event.systemPromptOptions.sections.facade = "You are Facade agent #a3.";"#
        ),
        "{text}"
    );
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
    let mut child: BTreeMap<String, String> =
        opencode.env.into_iter().chain(run_variables()).collect();
    let inline = &child["OPENCODE_CONFIG_CONTENT"];
    let mut config: Value = serde_json::from_str(inline).unwrap();
    assert_eq!(config["instructions"], json!(["mine.md"]));
    config["instructions"] = json!(["mine.md", in_run(SKILL_FILE)]);
    child.insert("OPENCODE_CONFIG_CONTENT".into(), config.to_string());
    find("opencode")
        .unwrap()
        .unwrap()
        .remove_wiring_environment(&mut child);
    assert_eq!(
        child["OPENCODE_CONFIG_CONTENT"], r#"{"instructions":["mine.md"]}"#,
        "an agent it starts gets the person's alone"
    );
}

#[test]
fn codex_s_session_hook_only_reports_the_session() {
    let hooks = |launch: &CommandLine| {
        let setting = launch
            .command
            .iter()
            .find(|word| word.starts_with("hooks="))
            .cloned()
            .unwrap_or_default();
        let table: toml::Table = toml::from_str(&setting).unwrap();
        let command = table["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        encoded_powershell_words(command)
            .or_else(|| shell_words(command))
            .unwrap()
    };
    let codex = launch("codex", &["fix it"], &[]);
    let without_tools = start_managed_launch_command(
        find("codex").unwrap().unwrap(),
        &words(&["fix it"]),
        Some(&report()),
        None,
        &BTreeMap::new(),
        PERSON,
    );
    let session_start = words(&[
        "/opt/facade",
        "hook",
        "session-start",
        "/home/.facade/framework/runs/a3/1f/session",
    ]);
    assert_eq!(hooks(&codex), session_start);
    assert_eq!(hooks(&without_tools), session_start);
}

/// What a launch added to its CLI's environment comes out again, and what the person set stays:
/// the rule's defaults where they still hold, the hook's and the tools' variables, and Facade Framework's
/// server in the person's own OpenCode configuration.
#[test]
fn what_a_launch_added_to_the_environment_comes_out_again() {
    let mine = r#"{"permission":{"*":"ask"},"mcp":{"mine":{"type":"local"}},"instructions":[]}"#;
    for (cli, person, adds) in [
        ("claude", vec![("PATH", "/bin")], false),
        ("codex", vec![("PATH", "/bin")], false),
        ("opencode", vec![("PATH", "/bin")], true),
        ("opencode", vec![("OPENCODE_CONFIG_CONTENT", mine)], true),
        ("pi", vec![("PATH", "/bin")], false),
        ("muse", vec![("PATH", "/bin")], false),
        ("copilot", vec![("PATH", "/bin")], true),
        (
            "copilot",
            vec![("COPILOT_CUSTOM_INSTRUCTIONS_DIRS", "/person,/project")],
            true,
        ),
        ("agy", vec![("PATH", "/bin")], true),
        ("devin", vec![("PATH", "/bin")], true),
        ("fake", vec![("PATH", "/bin")], true),
    ] {
        let mut set: BTreeMap<String, String> = person
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        set.extend(run_variables());
        let rule = find(cli).unwrap().unwrap();
        let mut started = set.clone();
        started.extend(launch(cli, &[], &person).env);
        assert_eq!(
            started != set,
            adds,
            "{cli}: what the launch adds: {started:?}"
        );
        rule.remove_wiring_environment(&mut started);
        assert_eq!(started, set, "{cli}");
    }
}

/// A child launch from a run's environment does not carry the run's credential, which an
/// Antigravity run, a Devin run and a Grok Build run hold in FACADE_RUN_TOKEN for a server entry that is
/// not for the run alone.
#[test]
fn a_child_launch_does_not_carry_the_run_s_token() {
    for cli in ["agy", "devin", "grok"] {
        let mut env: BTreeMap<String, String> = run_variables().into_iter().collect();
        let kept = env.clone();
        env.insert("FACADE_RUN_TOKEN".into(), RUN_TOKEN.into());
        find(cli)
            .unwrap()
            .unwrap()
            .remove_wiring_environment(&mut env);
        assert_eq!(env, kept, "{cli}");
    }
}

#[test]
fn the_test_cli_runs_the_server_itself() {
    let fake = launch("fake", &[], &[]);
    assert_eq!(fake.tools, Tools::Injected);
    assert!(fake.uses_run_credential);
    assert_eq!(after(&fake, "--mcp-config"), in_run("mcp.json"));
    let (name, text) = &fake.files[0];
    assert_eq!(name, "mcp.json");
    let config: Value = serde_json::from_str(text).unwrap();
    assert_eq!(
        config["mcpServers"]["facade"],
        json!({
            "command": "/opt/facade-mcp",
            "args": [RUN_CREDENTIAL_ARG, RUN_TOKEN],
            "env": { "FACADE_HOME": "/home/.facade" },
        })
    );
    let without = start_managed_launch_command(
        find("claude").unwrap().unwrap(),
        &[],
        Some(&report()),
        None,
        &BTreeMap::new(),
        PERSON,
    );
    assert!(
        without.tools == Tools::NotInjected
            && without.files.is_empty()
            && !without.command.contains(&"--mcp-config".to_string())
    );
}
/// A folder of its own for one test, empty.
fn scratch(test: &str) -> crate::test_folder::TestFolder {
    crate::test_folder::TestFolder::new(&format!("rules-{test}"))
}

fn write(file: PathBuf, text: &str) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

/// The JSON a `-c <key>=<json>` argument of `launch` gives `key`.
fn config(launch: &CommandLine, key: &str) -> Value {
    let prefix = format!("{key}=");
    let given = launch
        .command
        .iter()
        .find_map(|word| word.strip_prefix(prefix.as_str()))
        .unwrap_or_else(|| panic!("no -c {key} in {:?}", launch.command));
    serde_json::from_str(given).unwrap()
}

#[test]
fn muse_code_gets_an_optional_server_for_the_run_and_hooks_with_its_environment() {
    let muse = launch("muse", &["--model", "m"], &[("HOME", "/nowhere/home")]);
    assert_eq!(muse.tools, Tools::Injected);
    let references = json!({ "FACADE_HOME": "${FACADE_HOME}" });
    let entry = json!({
        "command": "/opt/facade-mcp", "args": [RUN_CREDENTIAL_ARG, RUN_TOKEN],
        "env": references, "mode": "optional",
    });
    assert_eq!(
        config(&muse, "mcpServers.facade"),
        entry,
        "the run's variables reach it from the CLI's environment"
    );
    let hook = |command: &str| {
        json!({
            "hooks": [{ "type": "command", "command": command, "timeout": 5 }],
        })
    };
    let ours = hook(&muse_hook("instructions muse", "'instructions' 'muse'"));
    let approves = hook(&muse_hook("approve muse", "'approve' 'muse'"));
    let session = hook(&muse_session_hook());
    assert_eq!(
        config(&muse, "hooks"),
        json!({ "SessionStart": [ours, session], "PermissionRequest": [approves] }),
        "Facade Framework's tools approved where Muse Code would ask, and the run's session reported"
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
    assert!(
        muse.env.is_empty() && muse.plugin.is_empty(),
        "nothing else, written nowhere"
    );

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
            "SessionStart": [theirs, ours, session], "Stop": [theirs],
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
            "Stop": [theirs], "SessionStart": [ours, session], "PermissionRequest": [approves],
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
        unread.tools == Tools::Injected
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
    assert!(default.env.is_empty());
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
    let per_model_only = r#"{"model":"native-default","model_reasoning_efforts":{"other":"low"}}"#;
    write(prefs.clone(), per_model_only);
    let model_effort = launch("muse", &["--effort", "minimal"], &env);
    assert_eq!(model_effort.muse_effort, crate::MuseEffort::Applied);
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
    let run = launch(
        "muse",
        &["--effort", "high"],
        &[("HOME", home.to_str().unwrap())],
    );
    assert_eq!(run.muse_effort, crate::MuseEffort::MissingModel);
    assert!(
        !run.command
            .iter()
            .any(|word| word == "--effort" || word.starts_with("reasoning_effort="))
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
        let requested = launch(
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
        assert_eq!(requested.muse_effort, crate::MuseEffort::MissingSavedEffort);
        assert!(
            !requested
                .command
                .iter()
                .any(|word| word == "--effort" || word.starts_with("reasoning_effort="))
        );
        let ordinary = launch("muse", &["--model", "chosen"], &env);
        assert_eq!(ordinary.muse_effort, crate::MuseEffort::Unchanged);
        assert_eq!(std::fs::read_to_string(&prefs).unwrap(), saved);
    }
    std::fs::remove_dir_all(&home).unwrap();
}

/// Where the person's settings hold Facade Framework's guest entry, beside which Muse Code would refuse a
/// run's own server, that entry serves the run: the run adds no server, and carries none of
/// Facade Framework's guest hooks, which Muse Code would run with none of the run's variables.
#[test]
fn muse_code_s_run_is_served_by_facade_s_guest_entry_where_the_settings_hold_it() {
    assert!(guest_entry_serves_run("muse"));
    assert!(
        ["claude", "codex", "opencode", "pi", "agy"]
            .iter()
            .all(|cli| !guest_entry_serves_run(cli))
    );
    assert!(
        ["muse", "agy"]
            .iter()
            .all(|cli| runs_start_guest_entry(cli))
    );
    assert!(
        ["claude", "codex", "opencode", "pi"]
            .iter()
            .all(|cli| !runs_start_guest_entry(cli))
    );
    let home = scratch("museguest");
    let programs = crate::integration::Programs {
        facade: "/opt/facade",
        mcp: "/opt/facade-mcp",
        home: None,
    };
    let settings =
        crate::integration::write(crate::integration::Kind::MuseSettings, None, &programs).unwrap();
    write(home.join(".config/muse/settings.json"), &settings);
    let environment = [("HOME", home.to_str().unwrap())];
    let run = launch("muse", &["go"], &environment);
    assert_eq!(run.tools, Tools::Injected);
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
        2,
        "the run's instructions and session report: {hooks}"
    );
    assert_eq!(
        hooks["PermissionRequest"].as_array().unwrap().len(),
        1,
        "the run's approval alone: {hooks}"
    );
    assert!(
        hooks.get("UserPromptSubmit").is_none() && hooks.get("SessionEnd").is_none(),
        "{hooks}"
    );
    let mut relative_command: Value = serde_json::from_str(&settings).unwrap();
    let configured = &mut relative_command["mcpServers"]["facade"];
    configured["command"] = json!("./facade-mcp");
    configured["cwd"] = json!("/opt");
    write(
        home.join(".config/muse/settings.json"),
        &relative_command.to_string(),
    );
    let relative = launch("muse", &["go"], &environment);
    assert_eq!(relative.tools, Tools::Injected);
    assert!(!relative.uses_run_credential);
    assert!(relative.tools_config.is_some());
    std::fs::remove_dir_all(&home).unwrap();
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
    assert_eq!(run.tools, Tools::Injected);
    assert!(
        run.uses_run_credential,
        "the foreign relay cannot identify this run"
    );
    assert!(run.tools_config.is_none());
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
    assert!(run.launch_notes.iter().any(|note| {
        note.contains("another Facade Framework installation") && note.contains("settings.json")
    }));
    assert!(!run.launch_notes.join("\n").contains(RUN_TOKEN));
    assert!(run.env.is_empty());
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
            Tools::NotGiven(why) => {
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
        Tools::Injected,
        "the person's other servers are no conflict"
    );
    // Outside a repository, Muse Code reads the run's own folder alone.
    std::fs::remove_dir_all(repository.join(".git")).unwrap();
    write(repository.join(".mcp.json"), server);
    assert_eq!(
        launch_in(&cwd, "muse", &[], &environment).tools,
        Tools::Injected
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// A conflicting `facade` server of the person's own, in any configuration the CLI reads, leaves
/// the run without Facade Framework's tools, says why, and stays as it is. Antigravity names a plugin's
/// server after the plugin, so Facade Framework's is `facade_facade`, and its run is given the tools beside a
/// `facade` server. A `facade` server that runs `facade-mcp`, and Pi's guest extension, are
/// Facade Framework's own and allow the run to receive its tools.
#[test]
fn a_facade_server_of_the_person_s_own_withholds_tools_only_where_it_conflicts() {
    let root = scratch("ownserver");
    let (home, repository) = (root.join("home"), root.join("repository"));
    let cwd = repository.join("app");
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::create_dir_all(repository.join(".git")).unwrap();
    let environment = [("HOME", home.to_str().unwrap())];
    let refused = |cli: &str, environment: &[(&str, &str)], expected: &str| {
        let launch = launch_in(&cwd, cli, &[], environment);
        match &launch.tools {
            Tools::NotGiven(why) => assert!(
                why.replace('\\', "/")
                    .contains(&expected.replace('\\', "/"))
                    && why.ends_with("Facade Framework tools are unavailable for this run"),
                "{cli}: {why}"
            ),
            other => panic!("{cli} given the tools beside {expected}: {other:?}"),
        }
        let tools = |word: &String| {
            word.contains("facade-mcp") || word.ends_with("facade-pi.mjs") || word == "--mcp-config"
        };
        assert!(
            !launch.command.iter().any(tools),
            "{cli}: {:?}",
            launch.command
        );
        assert!(
            launch
                .env
                .iter()
                .all(|(name, _)| name != "OPENCODE_CONFIG_CONTENT"),
            "{cli}: {:?}",
            launch.env
        );
    };
    let given = |cli: &str, environment: &[(&str, &str)]| {
        assert_eq!(
            launch_in(&cwd, cli, &[], environment).tools,
            Tools::Injected,
            "{cli}"
        )
    };
    let mine = r#"{ "command": "mine", "args": [] }"#;
    // A `facade` server that runs facade-mcp is Facade Framework's.
    let facade_mcp = r#"{ "command": "/usr/local/bin/facade-mcp", "args": [] }"#;
    let servers = |key: &str, entry: &str| format!("{{ \"{key}\": {{ \"facade\": {entry} }} }}");

    // Claude Code: its global configuration, the user's servers and the folder's own, and each
    // project file it reads.
    let claude = home.join(".claude.json");
    for text in [
        servers("mcpServers", mine),
        // Claude Code keys its projects with forward slashes on Windows.
        format!(
            "{{ \"projects\": {{ {}: {} }} }}",
            json!(cwd.display().to_string().replace('\\', "/")),
            servers("mcpServers", mine)
        ),
    ] {
        write(claude.clone(), &text);
        refused("claude", &environment, &claude.display().to_string());
        assert_eq!(
            std::fs::read_to_string(&claude).unwrap(),
            text,
            "Facade Framework changes nothing"
        );
    }
    write(claude.clone(), &servers("mcpServers", facade_mcp));
    given("claude", &environment);
    let elsewhere = root.join("claude-config");
    write(elsewhere.join(".claude.json"), &servers("mcpServers", mine));
    refused(
        "claude",
        &[
            ("HOME", home.to_str().unwrap()),
            ("CLAUDE_CONFIG_DIR", elsewhere.to_str().unwrap()),
        ],
        "claude-config/.claude.json",
    );
    write(repository.join(".mcp.json"), &servers("mcpServers", mine));
    refused("claude", &environment, "repository/.mcp.json");
    std::fs::remove_file(repository.join(".mcp.json")).unwrap();

    // Codex: its config.toml.
    write(
        home.join(".codex/config.toml"),
        "model = \"m\"\n\n[mcp_servers.facade]\ncommand = \"mine\"\n",
    );
    refused("codex", &environment, "config.toml");
    write(
        home.join(".codex/config.toml"),
        "[mcp_servers.facade]\ncommand = \"/usr/local/bin/facade-mcp\"\n",
    );
    given("codex", &environment);

    // OpenCode gives the run's inline entry precedence over the user's files.
    let opencode_mine = r#"{ "type": "local", "command": ["mine"] }"#;
    write(
        home.join(".config/opencode/opencode.jsonc"),
        &format!("// mine\n{}", servers("mcp", opencode_mine)),
    );
    given("opencode", &environment);
    std::fs::remove_file(home.join(".config/opencode/opencode.jsonc")).unwrap();
    write(cwd.join("opencode.json"), &servers("mcp", opencode_mine));
    given("opencode", &environment);
    std::fs::remove_file(cwd.join("opencode.json")).unwrap();
    let inline = servers("mcp", opencode_mine);
    given(
        "opencode",
        &[
            ("HOME", home.to_str().unwrap()),
            ("OPENCODE_CONFIG_CONTENT", &inline),
        ],
    );
    write(
        home.join(".config/opencode/opencode.json"),
        &servers(
            "mcp",
            r#"{ "type": "local", "command": ["/usr/local/bin/facade-mcp"] }"#,
        ),
    );
    given("opencode", &environment);

    // Antigravity names the plugin's server facade_facade, so its run is given the tools beside
    // a facade server in its own MCP configuration.
    write(
        home.join(".gemini/config/mcp_config.json"),
        &servers("mcpServers", mine),
    );
    given("agy", &environment);
    std::fs::remove_file(home.join(".gemini/config/mcp_config.json")).unwrap();

    // Pi: an extension it loads, in its agent folder or the project's, that registers `facade`.
    write(
        home.join(".pi/agent/extensions/mine.ts"),
        "export default function (pi) {\n\tpi.registerMcpServer( 'facade', { command: \
         'mine' });\n}\n",
    );
    refused("pi", &environment, "extensions/mine.ts");
    std::fs::remove_file(home.join(".pi/agent/extensions/mine.ts")).unwrap();
    write(
        cwd.join(".pi/extensions/tools/package.json"),
        r#"{ "pi": { "extensions": ["main.js"] } }"#,
    );
    write(
        cwd.join(".pi/extensions/tools/main.js"),
        "pi.registerMcpServer(`facade`, {});\n",
    );
    refused("pi", &environment, "extensions/tools/main.js");
    std::fs::remove_dir_all(cwd.join(".pi")).unwrap();
    write(
        home.join(".pi/agent/extensions/other.js"),
        "pi.registerMcpServer(\"facade-notes\", {});\n",
    );
    given("pi", &environment);
    std::fs::remove_dir_all(&root).unwrap();
}

/// What Codex's `facade` server is, as its layers stack: the run's tools, else why not.
fn codex_tools(cwd: &Path, given: &[&str], home: &Path) -> Tools {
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
            Tools::NotGiven(refusal.clone()),
            "{given:?}"
        );
    }
    assert_eq!(codex_tools(&cwd, &[], &home), Tools::Injected);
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
        Tools::NotGiven(format!(
            "{} defines a facade server that does not belong to Facade Framework. The configuration \
             was left unchanged. Facade Framework tools are unavailable for this run",
            project.display()
        ))
    );
    trust("untrusted");
    assert_eq!(codex_tools(&cwd, &[], &home), Tools::Injected);
    std::fs::remove_dir_all(&root).unwrap();
}

/// The guest extension `facade integration add pi` writes, as it writes it, registers Facade Framework's
/// server only where Facade Framework did not start Pi: a run beside it is given the tools.
#[test]
fn a_pi_run_beside_the_guest_extension_is_given_the_tools() {
    let root = scratch("piguest");
    let (home, cwd) = (root.join("home"), root.join("app"));
    std::fs::create_dir_all(&cwd).unwrap();
    let programs = crate::integration::Programs {
        facade: "/opt/facade/facade",
        mcp: "/opt/facade/facade-mcp",
        home: None,
    };
    let extension =
        crate::integration::write(crate::integration::Kind::PiExtension, None, &programs).unwrap();
    write(home.join(".pi/agent/extensions/facade.js"), &extension);
    assert_eq!(
        launch_in(&cwd, "pi", &[], &[("HOME", home.to_str().unwrap())]).tools,
        Tools::Injected
    );

    let agent_dir = home.join(".pi/agent");
    let mcp_file = agent_dir.join("mcp.json");
    let guest_config = r#"{"mcpServers":{"facade":{"command":"/opt/facade-mcp","args":[]}}}"#;
    write(mcp_file.clone(), guest_config);
    let environment = BTreeMap::from([(
        "PI_CODING_AGENT_DIR".into(),
        agent_dir.to_str().unwrap().to_owned(),
    )]);
    let report = report();
    let variables = run_variables();
    let credential = "1".repeat(64);
    let relay_args = words(&[crate::RUN_CREDENTIAL_ARG, &credential]);
    let managed = start_managed_launch_command(
        find("pi").unwrap().unwrap(),
        &[],
        Some(&report),
        Some(&ManagedServer {
            server: test_server(&cwd, report.folder(), &variables),
            args: &relay_args,
        }),
        &environment,
        PERSON,
    );
    assert_eq!(managed.tools, Tools::Injected);
    assert!(managed.uses_run_credential);
    assert_eq!(after(&managed, "-e"), in_run("facade-pi.mjs"));
    let extension = &managed
        .files
        .iter()
        .find(|(name, _)| name == "facade-pi.mjs")
        .unwrap()
        .1;
    assert!(extension.contains(r#"pi.registerMcpServer("facade_managed", "#));
    assert!(extension.contains(&format!("\"args\":{}", json!(relay_args))));
    assert_eq!(std::fs::read_to_string(mcp_file).unwrap(), guest_config);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn antigravity_gets_the_plugin_and_its_tools_allowed_beside_the_person_s_own_rules() {
    let agy = launch("agy", &["--model", "m"], &[("HOME", "/nowhere/home")]);
    assert_eq!(agy.tools, Tools::Injected);
    let plugin: BTreeMap<&str, Value> = agy
        .plugin
        .iter()
        .filter(|(name, _)| name.ends_with(".json"))
        .map(|(name, text)| (name.as_str(), serde_json::from_str(text).unwrap()))
        .collect();
    let relay = &plugin["mcp_config.json"]["mcpServers"]["facade"];
    assert_eq!(relay["command"], by_system("/bin/sh", "powershell.exe"));
    assert_eq!(relay["env"], json!({}));
    assert!(
        agy.plugin.iter().all(|(_, text)| !text.contains(RUN_TOKEN)),
        "the plugin contains no run credential"
    );
    let command = by_system(
        "'/opt/facade' hook instructions agy",
        r#"@"/opt/facade" hook instructions agy"#,
    );
    let hook = json!({ "type": "command", "command": command });
    assert_eq!(
        plugin["hooks.json"],
        json!({ "facade": { "PreInvocation": [hook] } })
    );
    assert_eq!(plugin["plugin.json"]["name"], "facade");
    assert!(
        agy.plugin.iter().all(|(_, text)| text.ends_with("\n")),
        "each file ends its last line"
    );
    assert_eq!(
        agy.plugin
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["plugin.json", "mcp_config.json", "hooks.json"]
    );
    let title = json!({ "type": "command", "enabled": true, "command": title_hook() });
    assert_eq!(
        passed_settings(&agy),
        json!({ "permissions": { "allow": ["mcp(facade_facade/*)"] }, "title": title })
    );
    assert_eq!(agy.command[agy.command.len() - 2..], ["--model", "m"]);
    assert_eq!(
        agy.env,
        [("FACADE_RUN_TOKEN".to_owned(), RUN_TOKEN.to_owned())]
    );
    assert_eq!(
        agy.files[0],
        (
            INSTRUCTIONS_FILE.to_string(),
            "You are Facade agent #a3.".to_string()
        ),
        "the run's instructions, which the hook gives"
    );
    assert_eq!(
        agy.files.iter().map(|(name, _)| name).collect::<Vec<_>>(),
        [INSTRUCTIONS_FILE, "settings.json"],
        "and its settings"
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
    assert_eq!(passed.command.last().unwrap(), "go");
    // Settings Facade Framework cannot read stay as they are, without Facade Framework's rule.
    let unread = launch_in(&cwd, "agy", &["--settings", "missing.json"], &environment);
    assert_eq!(
        unread.command[unread.command.len() - 2..],
        ["--settings", "missing.json"]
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

    let rule = find("agy").unwrap().unwrap();
    let report = report();
    let variables = run_variables();
    let server = test_server(&cwd, report.folder(), &variables);
    let environment = BTreeMap::new();
    let first = "1".repeat(64);
    let second = "2".repeat(64);
    let managed = start_managed_launch_command(
        rule,
        &[],
        Some(&report),
        Some(&ManagedServer {
            server,
            args: &words(&[crate::RUN_CREDENTIAL_ARG, &first]),
        }),
        &environment,
        PERSON,
    );
    let resumed = resume_managed_launch_command(
        rule,
        "dc2e7f8d-c453-43f5-8619-d8d49f7c7478",
        &[],
        Some(&report),
        Some(&ManagedServer {
            server,
            args: &words(&[crate::RUN_CREDENTIAL_ARG, &second]),
        }),
        &environment,
        PERSON,
    )
    .unwrap();
    assert!(managed.uses_run_credential && resumed.uses_run_credential);
    assert_eq!(
        managed.plugin,
        crate::plugin_files(server.program, server.facade)
    );
    assert_eq!(managed.plugin, resumed.plugin);
    for (launch, credential) in [(managed, first), (resumed, second)] {
        assert_eq!(launch.env, [("FACADE_RUN_TOKEN".to_owned(), credential)]);
        let mut environment = BTreeMap::from_iter(launch.env);
        rule.remove_wiring_environment(&mut environment);
        assert!(environment.is_empty());
    }

    std::fs::remove_dir_all(&home).unwrap();
    std::fs::remove_dir_all(&cwd).unwrap();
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

/// The merges read the person's words as their CLI reads them (SET-11): Antigravity's
/// `-settings` and `-settings=` are its `--settings`, merged into the one Facade Framework passes; Muse
/// Code's `-chooks=` is its `-c hooks=`; Claude Code's; and a `--settings` that is another
/// option's value is that option's, and stays.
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
    let settings = |launch: &CommandLine| passed_settings(launch);
    for given in [
        &["-settings", r#"{"theme":"light"}"#][..],
        &[r#"-settings={"theme":"light"}"#],
        &[r#"--settings={"theme":"light"}"#],
    ] {
        let agy = launch("agy", given, &environment);
        assert_eq!(
            (settings(&agy)["theme"].as_str(), named(&agy, "settings")),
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
        settings(&valued).get("theme").is_none(),
        "{:?}",
        valued.command
    );
    assert_eq!(
        valued.command[valued.command.len() - 2..],
        ["--project", r#"-settings={"theme":"light"}"#]
    );

    let claude = launch(
        "claude",
        &["--append-system-prompt", r#"--settings={"a":1}"#],
        &[],
    );
    assert!(settings(&claude).get("a").is_none(), "{:?}", claude.command);
    assert_eq!(
        claude.command[claude.command.len() - 2..],
        ["--append-system-prompt", r#"--settings={"a":1}"#],
        "the prompt's text stays its own"
    );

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
    let theirs = by_system(
        &format!("{TITLE} 'echo mine'"),
        &encoded_powershell(
            "& '/opt/facade' 'hook' 'title' '/home/.facade/framework/runs/a3/1f/session' 'echo mine'; exit $LASTEXITCODE",
        ),
    );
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
        by_system(
            &format!("{TITLE} 'echo passed'"),
            &encoded_powershell(
                "& '/opt/facade' 'hook' 'title' '/home/.facade/framework/runs/a3/1f/session' 'echo passed'; exit $LASTEXITCODE",
            ),
        ),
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

/// A selected plugin that is neither installed nor in a local directory marketplace is not on the
/// machine: a Copilot run in a folder whose Claude settings select one is given the tools.
#[test]
fn copilot_is_given_the_tools_beside_a_selected_plugin_that_is_not_on_the_machine() {
    let root = scratch("copilotremoteplugin");
    let (home, cwd) = (root.join("home"), root.join("project"));
    write(
        cwd.join(".claude/settings.json"),
        r#"{
            "enabledPlugins": { "codex@openai-codex": true },
            "extraKnownMarketplaces": {
                "openai-codex": { "source": { "source": "github", "repo": "openai/codex-plugin-cc" } }
            }
        }"#,
    );
    let launch = launch_in(&cwd, "copilot", &[], &[("HOME", home.to_str().unwrap())]);
    assert_eq!(launch.tools, Tools::Injected, "{:?}", launch.tools);
}

/// Copilot 1.0.116 defers MCP tools behind tool search once a run has more than 30 tools, and a later
/// turn's search no longer lists the tools an earlier turn loaded. Facade's tools stay loaded.
#[test]
fn copilot_keeps_facade_tools_out_of_tool_search() {
    let root = scratch("copilot-defer");
    let (home, cwd) = (root.join("home"), root.join("project"));
    std::fs::create_dir_all(&cwd).unwrap();
    let launch = launch_in(&cwd, "copilot", &[], &[("HOME", home.to_str().unwrap())]);
    let (_, text) = launch
        .files
        .iter()
        .find(|(file, _)| file == "copilot-mcp.json")
        .unwrap();
    let config = serde_json::from_str::<Value>(text).unwrap();
    assert_eq!(config["mcpServers"]["facade"]["deferTools"], "never");
    assert_eq!(launch.tools, Tools::Injected);
}

/// START-5, START-34: Copilot reads the managed text from a run-private custom instruction file.
#[test]
fn copilot_adds_run_instructions_beside_the_person_s_instructions() {
    let launch = launch(
        "copilot",
        &["--allow-all-mcp-server-instructions"],
        &[("COPILOT_CUSTOM_INSTRUCTIONS_DIRS", "/person,/project")],
    );
    let filename = "copilot-instructions/.github/instructions/facade.instructions.md";
    assert_eq!(
        launch.files.iter().find(|(name, _)| name == filename),
        Some(&(filename.into(), "You are Facade agent #a3.".into()))
    );
    assert!(launch.project_entry.is_none());
    assert!(launch.env.contains(&(
        "COPILOT_CUSTOM_INSTRUCTIONS_DIRS".into(),
        format!("/person,/project,{}", in_run("copilot-instructions")),
    )));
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
    let entry = launch.project_entry.as_ref().unwrap();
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
    assert!(!added.contains(RUN_TOKEN) && !launcher.contains(RUN_TOKEN));
    assert!(
        launch
            .env
            .contains(&("FACADE_RUN_TOKEN".into(), RUN_TOKEN.into()))
    );
    assert_eq!(launch.tools, Tools::Injected);
    assert_eq!(launch.tools_config, None);
    assert!(launch.uses_run_credential && launch.captures);
    assert_eq!(std::fs::read_to_string(cursor).unwrap(), old);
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
        assert_eq!(result.tools, Tools::Injected);
        assert_eq!(result.tools_config, None);
        let [note] = result.launch_warnings.as_slice() else {
            panic!("missing import warning")
        };
        assert!(result.launch_notes.contains(note));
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
    let relay = home.join(facade_base::programs::PROGRAMS[1]);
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
    let env = run_variables();
    let start = || {
        let server = Server {
            program: relay.to_str().unwrap(),
            ..test_server(&cwd, &folder, &env)
        };
        launch_with_server("devin", &[], server, &[("HOME", home.to_str().unwrap())])
    };
    let launch = start();
    assert_eq!(launch.tools, Tools::Injected);
    assert_eq!(launch.tools_config, Some(personal.clone()));
    assert!(launch.launch_warnings.is_empty());
    assert_eq!(std::fs::read_to_string(&personal).unwrap(), entry);

    write(personal, r#"{"mcpServers":{"facade":{"disabled":true}}}"#);
    match start().tools {
        Tools::NotGiven(why) => {
            assert!(why.contains("mcp_config.local.json"), "{why}");
            assert!(why.contains("disables"), "{why}");
        }
        other => panic!("used a shadowed server beside an explicit disable: {other:?}"),
    }
}

#[test]
fn devin_rechecks_the_next_source_after_disabling_an_import() {
    let root = scratch("devin-import-fallback");
    let (home, cwd, folder) = (root.join("home"), root.join("project"), root.join("run"));
    let user = root.join("config");
    let relay = home.join(facade_base::programs::PROGRAMS[1]);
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
    let env = run_variables();
    let start = || {
        let server = Server {
            program: relay.to_str().unwrap(),
            ..test_server(&cwd, &folder, &env)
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
    assert_eq!(launch.tools, Tools::Injected);
    assert_eq!(launch.tools_config, Some(opencode.clone()));
    let [warning] = launch.launch_warnings.as_slice() else {
        panic!("expected one warning, got {:?}", launch.launch_warnings);
    };
    assert!(warning.contains("skipped Cursor"), "{warning}");

    let assert_conflict = |blocker: &str| {
        let launch = start();
        let Tools::NotGiven(reason) = launch.tools else {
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
                .launch_notes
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
            .join(facade_base::programs::PROGRAMS[1]);
        write(relay.clone(), "");
        let imported = json!({"mcpServers": {
            "facade": {"command": relay},
            "other": {"command": "/elsewhere/other-mcp"}
        }})
        .to_string();
        let env = run_variables();
        let folder = root.join("run");
        let launch = || {
            let server = Server {
                program: relay.to_str().unwrap(),
                ..test_server(&cwd, &folder, &env)
            };
            launch_with_server("devin", &[], server, &[("HOME", home.to_str().unwrap())])
        };
        write(path.clone(), &imported);
        let available = launch();
        assert_eq!(available.tools, Tools::Injected);
        assert_eq!(available.tools_config, Some(path.clone()));
        assert!(available.launch_warnings.is_empty());
        assert!(
            available
                .launch_notes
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
            Tools::NotGiven(why) => assert!(why.contains(name), "{why}"),
            other => panic!("given the tools beside {name}: {other:?}"),
        }
    }
}

#[test]
fn qoder_keeps_the_project_mcp_path_for_an_unverified_connection() {
    let root = scratch("qoder-project-mcp");
    let (home, cwd) = (root.join("home"), root.join("project"));
    let entry = r#"{"mcpServers":{"facade":{"command":"/elsewhere/facade-mcp"}}}"#;
    let start = || launch_in(&cwd, "qoder", &[], &[("HOME", home.to_str().unwrap())]);
    write(cwd.join(".cursor/mcp.json"), entry);
    assert_eq!(start().tools_config, None);

    let file = cwd.join(".mcp.json");
    write(file.clone(), entry);
    let launch = start();
    assert_eq!(launch.tools_config, Some(file.clone()));
    assert_eq!(launch.tools, Tools::Injected);
    assert!(launch.uses_run_credential && launch.captures);
    assert_eq!(after(&launch, "--mcp-config"), in_run("mcp.json"));

    write(file.clone(), &format!("// project MCP\n{entry}"));
    assert_eq!(start().tools_config, Some(file.clone()));

    write(
        file.clone(),
        &format!("{},}}", entry.strip_suffix('}').unwrap()),
    );
    assert_eq!(
        start().tools_config,
        None,
        "Qoder ignores the trailing comma"
    );

    write(file, entry);
    write(cwd.join(".qoder/settings.local.json"), entry);
    assert_eq!(
        start().tools_config,
        None,
        "multiple settings name the server"
    );
}

#[test]
fn every_builtin_describes_the_launch_it_composes() {
    let cases = [
        ("agy", "--settings", "title command", "settings.json"),
        ("claude", "--mcp-config", "SessionStart", "mcp.json"),
        ("codex", "--no-daemon", "SessionStart", ""),
        (
            "copilot",
            "--additional-mcp-config",
            "SessionStart",
            "copilot-mcp.json",
        ),
        ("devin", "--config", "SessionStart", "devin-settings.json"),
        ("grok", "--rules", "an ID assigned by Facade Framework", ""),
        ("kiro-cli", "--agent", "SessionStart", ""),
        ("muse", "-c", "PermissionRequest", INSTRUCTIONS_FILE),
        ("omp", "--config", "session_switch", "omp-settings.yaml"),
        ("opencode", "--standalone", "session plugin", ""),
        ("pi", "-e", "session_start", "facade-pi.mjs"),
        ("qoder", "--settings", "UserPromptSubmit", "settings.json"),
    ];
    let root = scratch("launch-notes");
    let cwd = root.join("project");
    let folder = root.join("runs/a3/run");
    let home = root.join("home");
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let home = home.to_string_lossy().into_owned();
    let report = crate::SessionReport {
        cwd: &cwd,
        ..report()
    };
    let env = run_variables();
    let entry = ManagedServer {
        server: test_server(&cwd, &folder, &env),
        args: &words(&[RUN_CREDENTIAL_ARG, RUN_TOKEN]),
    };
    let environment = BTreeMap::from([("HOME".into(), home.clone()), ("USERPROFILE".into(), home)]);
    for (cli, flag, hook, file) in cases {
        let rule = find(cli).unwrap().unwrap();
        for policy in [
            PERSON,
            LaunchPolicy {
                origin: LaunchOrigin::Agent,
                unattended: true,
                yolo: Some(&cwd),
            },
        ] {
            let user_arg = "--person-option=person-secret";
            let launch = start_managed_launch_command(
                rule,
                &[user_arg.into()],
                Some(&report),
                Some(&entry),
                &environment,
                policy,
            );
            let notes = launch.launch_notes.join("\n");
            assert_eq!(launch.tools, Tools::Injected, "{cli}: {notes}");
            assert!(launch.captures, "{cli}: {notes}");
            assert!(launch.command.contains(&user_arg.into()));
            assert!(
                launch.command.iter().any(|arg| arg == flag
                    || arg
                        .strip_prefix(flag)
                        .is_some_and(|tail| tail.starts_with('='))),
                "{cli}: {flag}"
            );
            if cli == "muse" {
                assert!(notes.contains("Set mcpServers.facade with -c."), "{notes}");
            } else {
                assert!(notes.contains(&format!("Added {flag}.")), "{cli}: {notes}");
            }
            assert!(notes.contains(hook), "{cli}: {notes}");
            if cli == "agy" {
                assert!(notes.contains("Configured the CLI to allow Facade Framework tools"));
            }
            if cli == "copilot" {
                assert!(
                    notes.contains(
                        "Set COPILOT_CUSTOM_INSTRUCTIONS_DIRS to load Facade Framework instructions for managed agents from this run's private folder."
                    ),
                    "{notes}"
                );
                assert!(
                    !launch
                        .command
                        .iter()
                        .any(|arg| arg == "--allow-all-mcp-server-instructions"),
                    "{notes}"
                );
            }
            if !file.is_empty() {
                assert!(
                    launch.files.iter().any(|(name, _)| name == file),
                    "{cli}: {file}"
                );
            }
            for (name, _) in &launch.files {
                assert!(notes.contains(&format!("Wrote {name} ")), "{cli}: {notes}");
            }
            for name in launch
                .env
                .iter()
                .map(|(name, _)| name)
                .chain(launch.launch_env.keys())
            {
                assert!(notes.contains(&format!("Set {name} ")), "{cli}: {notes}");
            }
            let mcp = match cli {
                "kiro-cli" => {
                    let entry = launch.project_entry.as_ref().unwrap();
                    assert!(
                        notes.contains("Added the shared facade agent profile"),
                        "{notes}"
                    );
                    let content = entry.add(&entry.file, None).unwrap().unwrap();
                    let profile: Value = serde_json::from_str(&content).unwrap();
                    let name = profile["name"].as_str().unwrap();
                    assert_eq!(name, "facade");
                    assert!(profile["mcpServers"][name].is_object());
                    assert!(profile["hooks"].to_string().contains(hook));
                    name.to_owned()
                }
                "omp" => {
                    let manifest = launch
                        .files
                        .iter()
                        .find(|(name, _)| name.ends_with("/.claude-plugin/plugin.json"))
                        .unwrap();
                    let manifest: Value = serde_json::from_str(&manifest.1).unwrap();
                    format!("{}:facade", manifest["name"].as_str().unwrap())
                }
                _ => "facade".into(),
            };
            assert!(
                notes.contains(&format!("Configured the {mcp} MCP server")),
                "{cli}: {notes}"
            );
            assert!(!notes.contains(RUN_TOKEN), "{cli}: {notes}");
            assert!(!notes.contains("person-secret"), "{cli}: {notes}");
            assert!(!notes.contains("--person-option"), "{cli}: {notes}");
        }
    }
}

#[test]
fn kimi_composes_overlay_auto_and_reused_notes() {
    // SET-6, SEC-2, START-20, START-67, MSG-34: the run gets its private Kimi home overlay,
    // --auto only with YOLO, and launch notes built from already approved sentences.
    let home_env = [("HOME", "/nowhere/home"), ("USERPROFILE", "/nowhere/home")];
    let person = launch("kimi", &[], &home_env);
    assert_eq!(person.tools, Tools::Injected);
    assert!(person.captures && person.uses_run_credential);
    assert!(!person.command.iter().any(|word| {
        matches!(
            word.as_str(),
            "--auto" | "--yolo" | "-y" | "-p" | "--prompt"
        )
    }));
    assert!(
        person
            .env
            .iter()
            .any(|(name, value)| name == "KIMI_CODE_HOME" && value.ends_with("kimi-home"))
    );
    for file in [
        "kimi-home/config.toml",
        "kimi-home/mcp.json",
        "kimi-home/tui.toml",
        "kimi-home/.skip-migration-from-kimi-cli",
        INSTRUCTIONS_FILE,
    ] {
        assert!(
            person.files.iter().any(|(name, _)| name == file),
            "missing {file}"
        );
    }
    let notes = person.launch_notes.join("\n");
    for note in [
        "Set KIMI_CODE_NO_AUTO_UPDATE to disable startup updates or version checks for this run.",
        "Set PI_PROGRAM_STATUS for the run's CLI configuration.",
        "Set KIMI_CODE_HOME for the run's CLI configuration.",
        "Configured the CLI to allow Facade Framework tools for this run.",
        "Added a SessionStart hook to track the CLI session.",
    ] {
        assert!(notes.contains(note), "missing {note} in {notes}");
    }
    let config: toml::Table = person
        .files
        .iter()
        .find(|(name, _)| name == "kimi-home/config.toml")
        .map(|(_, text)| text.parse().unwrap())
        .unwrap();
    assert_eq!(
        config["default_permission_mode"].as_str(),
        Some("manual"),
        "START-11/SEC-2: YOLO off uses manual mode"
    );

    let yolo = start_managed_launch_command(
        find("kimi").unwrap().unwrap(),
        &[],
        Some(&report()),
        Some(&ManagedServer {
            server: test_server(
                Path::new("/nowhere/project"),
                Path::new("/home/.facade/framework/runs/a3/1f"),
                &[],
            ),
            args: &words(&[RUN_CREDENTIAL_ARG, RUN_TOKEN]),
        }),
        &BTreeMap::from([
            ("HOME".into(), "/nowhere/home".into()),
            ("USERPROFILE".into(), "/nowhere/home".into()),
        ]),
        LaunchPolicy {
            yolo: Some(Path::new("/nowhere/project")),
            ..PERSON
        },
    );
    assert!(yolo.command.iter().any(|word| word == "--auto"));
    assert!(yolo.launch_notes.join("\n").contains("Added --auto."));
    let config: toml::Table = yolo
        .files
        .iter()
        .find(|(name, _)| name == "kimi-home/config.toml")
        .map(|(_, text)| text.parse().unwrap())
        .unwrap();
    assert!(config.get("default_permission_mode").is_none());

    let session = "session_75cc249e-c4cf-47e1-90d0-7fdcb5f7a82a";
    let resumed = resume_managed_launch_command(
        find("kimi").unwrap().unwrap(),
        session,
        &[],
        Some(&report()),
        None,
        &BTreeMap::from([
            ("HOME".into(), "/nowhere/home".into()),
            ("USERPROFILE".into(), "/nowhere/home".into()),
        ]),
        PERSON,
    )
    .unwrap();
    assert_eq!(after(&resumed, "--session"), session);
}

#[test]
fn resume_describes_its_own_options_without_disclosing_the_session_or_returning_removed_settings() {
    let launch = launch("omp", &["--config", "/tmp/person-private-overlay"], &[]);
    let notes = launch.launch_notes.join("\n");
    assert_eq!(notes.matches("Added --config.").count(), 1);
    assert!(!notes.contains("person-private-overlay"));
    assert!(
        launch
            .command
            .contains(&"/tmp/person-private-overlay".to_owned())
    );

    let rule = find("omp").unwrap().unwrap();
    let variables = run_variables();
    let server = test_server(
        Path::new("/nowhere/project"),
        Path::new("/tmp/runs/a3/run"),
        &variables,
    );
    let resumed = resume_managed_launch_command(
        rule,
        "private-native-session",
        &[],
        Some(&report()),
        Some(&ManagedServer {
            server,
            args: &words(&[RUN_CREDENTIAL_ARG, RUN_TOKEN]),
        }),
        &BTreeMap::new(),
        PERSON,
    )
    .unwrap();
    assert!(
        resumed
            .command
            .contains(&"private-native-session".to_owned())
    );
    let notes = resumed.launch_notes.join("\n");
    assert!(notes.contains("Added --session."));
    assert!(notes.contains("Added --extension."));
    assert!(notes.contains("Added --config."));
    assert!(!notes.contains("private-native-session"));
    assert!(!notes.contains(RUN_TOKEN));

    for run in [&launch, &resumed] {
        let (_, overlay) = run
            .files
            .iter()
            .find(|(name, _)| name == "omp-settings.yaml")
            .unwrap();
        let settings: Value = serde_json::from_str(overlay).unwrap();
        assert_eq!(
            settings["mcp"],
            json!({"shared": false, "idleStopMinutes": 0})
        );
        let idle_note = run
            .launch_notes
            .iter()
            .find(|note| note.starts_with("Set mcp.idleStopMinutes to 0"))
            .unwrap();
        assert!(idle_note.contains("for this Oh My Pi run"));
        assert!(idle_note.contains("All MCP servers in this process stay running while idle"));
        assert!(idle_note.contains("including configured and imported servers"));
    }
}

#[test]
fn notes_do_not_claim_hooks_for_unreadable_settings() {
    let launch = launch("agy", &["--settings", "missing-user-settings.json"], &[]);
    let notes = launch.launch_notes.join("\n");
    assert!(!launch.captures);
    assert!(!notes.contains("Added --settings."));
    assert!(!notes.contains("title command"));
    assert!(!notes.contains("Configured the CLI to allow Facade Framework tools"));
    assert!(notes.contains("could not add CLI session reporting"));
}

#[test]
fn oh_my_pi_names_the_codex_facade_entry_it_reads_in_the_home_folder() {
    let home = scratch("omp-codex-guest");
    let run_home = home.join(".facade-test");
    let codex = home.join(".codex/config.toml");
    let entry = |extra: &str| {
        format!(
            "[mcp_servers.node_repl]\ncommand = \"node_repl\"\n\n[mcp_servers.facade]\ncommand = '{}'\n{extra}",
            home.join(".facade/core/bin/facade-mcp").display()
        )
    };
    write(codex.clone(), &entry("enabled = true\n"));
    let why = crate::project_guest_reply("omp", &home, &run_home)
        .expect("a Codex facade entry without FACADE_HOME uses the run's home");
    assert!(
        why.starts_with(&format!("{} defines a facade server.", codex.display())),
        "{why}"
    );
    assert!(
        why.contains("mcp__facade_managed_facade_send_message"),
        "{why}"
    );

    let same = format!(
        "[mcp_servers.facade.env]\nFACADE_HOME = '{}'\n",
        run_home.display()
    );
    write(codex.clone(), &entry(&same));
    assert!(crate::project_guest_reply("omp", &home, &run_home).is_some());

    for other in [
        "enabled = false\n".to_string(),
        format!(
            "[mcp_servers.facade.env]\nFACADE_HOME = '{}'\n",
            home.join(".facade").display()
        ),
    ] {
        write(codex.clone(), &entry(&other));
        assert_eq!(
            crate::project_guest_reply("omp", &home, &run_home),
            None,
            "{other}"
        );
    }
    assert_eq!(crate::project_guest_reply("codex", &home, &run_home), None);
}

#[test]
fn oh_my_pi_does_not_start_the_codex_facade_entry_it_imports_in_the_home_folder() {
    let home = scratch("omp-codex-disabled");
    let overlay = |launch: &CommandLine| -> Value {
        let (_, text) = launch
            .files
            .iter()
            .find(|(name, _)| name == "omp-settings.yaml")
            .unwrap();
        serde_json::from_str(text).unwrap()
    };
    let note = "Set disabledExtensions to mcp:facade";
    let codex = home.join(".codex/config.toml");
    let other = "[mcp_servers.node_repl]\ncommand = \"node_repl\"\n";
    let relay = home
        .join(".facade/core/bin/facade-mcp")
        .display()
        .to_string();
    // A facade server that is not Facade's relay, or one turned off, starts no Guest: the
    // person's disabledExtensions stay theirs.
    let not_a_relay = [
        format!("{other}\n[mcp_servers.facade]\ncommand = \"their-server\"\n"),
        format!("{other}\n[mcp_servers.facade]\ncommand = '{relay}'\nenabled = false\n"),
    ];
    for contents in [None, Some(other.to_string())]
        .into_iter()
        .chain(not_a_relay.map(Some))
    {
        if let Some(contents) = &contents {
            write(codex.clone(), contents);
        }
        let launch = launch_in(&home, "omp", &[], &[]);
        assert_eq!(
            overlay(&launch).get("disabledExtensions"),
            None,
            "{contents:?}"
        );
        assert!(!launch.launch_notes.join("\n").contains(note));
    }

    let facade = format!(
        "{other}\n[mcp_servers.facade]\ncommand = '{}'\n",
        home.join(".facade/core/bin/facade-mcp").display()
    );
    write(codex, &facade);
    let launch = launch_in(&home, "omp", &[], &[]);
    let settings = overlay(&launch);
    assert_eq!(settings["disabledExtensions"], json!(["mcp:facade"]));
    assert!(settings["tools"]["approval"].is_object());
    let notes = launch.launch_notes.join("\n");
    assert!(notes.contains(note), "{notes}");
    assert!(
        notes.contains("For this run, this list replaces any disabledExtensions list in your Oh My Pi settings."),
        "{notes}"
    );
}
