//! The public Shell and MCP entry points choose a managed run's startup policy.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use facade_scenarios::serde_json::{self, Value, json};
use facade_scenarios::*;

use super::{real, record, settings};

const CLIS: [&str; 13] = [
    "claude", "codex", "agy", "muse", "opencode", "pi", "devin", "grok", "kiro-cli", "qoder",
    "omp", "copilot", "kimi",
];
const UPDATER_KEYS: [&str; 6] = [
    "DISABLE_AUTOUPDATER",
    "AGY_CLI_DISABLE_AUTO_UPDATE",
    "MUSE_NO_AUTO_UPDATE",
    "OPENCODE_DISABLE_AUTOUPDATE",
    "KIRO_NO_AUTO_UPDATE",
    "COPILOT_AUTO_UPDATE",
];
const UPDATE: &str = "check_for_update_on_startup";
const SESSION: &str = "2f6c0f0e-6a87-4b3d-9d1e-5f0b1e2c3d4a";

struct Capture {
    argv: PathBuf,
    env: PathBuf,
}

impl Capture {
    fn new(home: &TestHome) -> Self {
        Self {
            argv: home.folder().join("launch-argv.json"),
            env: home.folder().join("launch-env.json"),
        }
    }

    fn entry(&self) -> Value {
        let keys = [
            UPDATER_KEYS.as_slice(),
            &[
                "PI_SKIP_VERSION_CHECK",
                "OPENCODE_CONFIG_CONTENT",
                "LAUNCH_QA_MARKER",
                "KIMI_CODE_HOME",
                "KIMI_CODE_NO_AUTO_UPDATE",
                "KIMI_CODE_TRUST_WORKSPACE",
                "KIMI_CODE_EXPERIMENTAL_PROMPT_PREDICTION",
                "PI_PROGRAM_STATUS",
            ],
        ]
        .concat()
        .join(",");
        json!({
            "program": test_binaries().fakecli,
            "env": {
                "FAKECLI_ARGS": self.argv, "FAKECLI_ENV": self.env, "FAKECLI_ENV_KEYS": keys,
            },
        })
    }

    fn read(&self) -> (Vec<String>, Value) {
        let take = |file: &Path| {
            assert!(
                wait_until(LOADED_TIMEOUT, || file.is_file()),
                "fake CLI did not write {}",
                file.display()
            );
            let contents = std::fs::read_to_string(file).unwrap();
            std::fs::remove_file(file).unwrap();
            contents
        };
        (
            serde_json::from_str(&take(&self.argv)).unwrap(),
            serde_json::from_str(&take(&self.env)).unwrap(),
        )
    }
}

fn set_clis(home: &TestHome, yolo: bool, clis: &Value) {
    settings(home, &json!({ "yolo": yolo, "clis": clis }).to_string());
}

fn mcp_start(home: &TestHome, tools: &mut McpTestClient, cli: &str, name: &str) {
    let reply = tools.call(
        "start_agent",
        json!({ "cli": cli, "name": name, "folder": home.project }),
    );
    assert_eq!(reply["status"], "success", "{reply}");
}

fn option<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2)
        .find_map(|pair| (pair[0] == name).then_some(pair[1].as_str()))
}

fn run_settings(args: &[String]) -> Value {
    let value = option(args, "--settings").expect("CLI receives run settings");
    let text = if value.starts_with('{') {
        value.to_owned()
    } else {
        std::fs::read_to_string(value).unwrap()
    };
    serde_json::from_str(&text).unwrap()
}

/// Read the CLI's actual overrides up to its option terminator.
fn overrides(args: &[String]) -> Vec<(&str, &str)> {
    let mut words = args.iter().map(String::as_str);
    let mut result = Vec::new();
    while let Some(word) = words.next() {
        let given = match word {
            "--" => break,
            "-c" | "--config" => words.next(),
            _ => word
                .strip_prefix("--config=")
                .or_else(|| word.strip_prefix("-c=").or_else(|| word.strip_prefix("-c"))),
        };
        if let Some(pair) = given.and_then(|value| value.split_once('=')) {
            result.push(pair);
        }
    }
    result
}

fn check_cli(
    home: &TestHome,
    cli: &str,
    args: &[String],
    env: &Value,
    unattended: bool,
    yolo: bool,
) {
    let startup = unattended && yolo;
    let has = |wanted: &str| args.iter().any(|arg| arg == wanted);
    let work = match cli {
        "claude" | "agy" => &["--dangerously-skip-permissions"][..],
        "codex" => &["--dangerously-bypass-approvals-and-sandbox"],
        "muse" => &["--disable-approval", "--disable-sandbox"],
        "opencode" | "kimi" => &["--auto"],
        _ => &[],
    };
    for &flag in work {
        assert_eq!(has(flag), yolo, "{cli} work flag {flag}");
    }
    let updater = match cli {
        "claude" => Some(("DISABLE_AUTOUPDATER", "1")),
        "agy" => Some(("AGY_CLI_DISABLE_AUTO_UPDATE", "true")),
        "muse" => Some(("MUSE_NO_AUTO_UPDATE", "1")),
        "opencode" => Some(("OPENCODE_DISABLE_AUTOUPDATE", "1")),
        "kiro-cli" => Some(("KIRO_NO_AUTO_UPDATE", "1")),
        "copilot" => Some(("COPILOT_AUTO_UPDATE", "false")),
        _ => None,
    };
    if let Some((key, value)) = updater {
        assert_eq!(
            env[key].as_str(),
            unattended.then_some(value),
            "{cli} {key}"
        );
    }
    let folder = real(&home.project);
    // A trust entry names the starting folder as the start gave it, which may be through a link.
    let trusted = |entries: Option<&Value>| {
        entries.map(|entries| {
            let resolved: Vec<String> = entries
                .as_array()
                .expect("a list of folders")
                .iter()
                .map(|entry| real(Path::new(entry.as_str().expect("a folder"))))
                .collect();
            json!(resolved)
        })
    };
    let overrides = overrides(args);
    let config = |key| {
        overrides
            .iter()
            .rev()
            .find_map(|&(given, value)| (given == key).then_some(value))
    };
    match cli {
        "claude" => {
            let settings = run_settings(args);
            assert_eq!(option(args, "--allowedTools"), Some("mcp__facade"));
            assert_eq!(
                settings.get("sandbox"),
                yolo.then_some(&json!({ "enabled": false }))
            );
            assert_eq!(
                settings.get("skipDangerousModePermissionPrompt"),
                startup.then_some(&json!(true))
            );
        }
        "codex" => {
            assert_eq!(
                config("mcp_servers.facade.default_tools_approval_mode"),
                Some("\"approve\"")
            );
            let hook_command = if cfg!(windows) {
                "powershell.exe"
            } else {
                "session-start"
            };
            assert!(
                config("hooks").is_some_and(|hooks| hooks.contains(hook_command)
                    && hooks.contains(":session_start:0:0")
                    && hooks.contains("trusted_hash"))
            );
            let path = if cfg!(windows) {
                folder.to_ascii_lowercase()
            } else {
                folder
            };
            let trust = format!("{{ {} = {{ trust_level = \"trusted\" }} }}", json!(path));
            assert_eq!(config("projects"), startup.then_some(trust.as_str()));
            assert_eq!(config(UPDATE), unattended.then_some("false"));
        }
        "agy" => {
            let settings = run_settings(args);
            assert_eq!(
                settings["permissions"]["allow"],
                json!(["mcp(facade_facade/*)"])
            );
            assert_eq!(option(args, "--mode"), yolo.then_some("accept-edits"));
            assert_eq!(
                settings.get("enableTerminalSandbox"),
                yolo.then_some(&json!(false))
            );
            assert_eq!(
                trusted(settings.get("trustedWorkspaces")),
                startup.then_some(json!([folder]))
            );
        }
        "muse" => {
            assert_eq!(has("--trust-workspace"), startup);
            let server: Value = serde_json::from_str(config("mcpServers.facade").unwrap()).unwrap();
            assert_eq!(server["mode"], "optional");
            let hooks: Value = serde_json::from_str(config("hooks").unwrap()).unwrap();
            let approve = hooks["PermissionRequest"][0]["hooks"][0]["command"]
                .as_str()
                .expect("Muse receives Facade Framework's approval hook");
            let command = if let Some(encoded) =
                approve.strip_prefix("powershell.exe -NoProfile -NonInteractive -EncodedCommand ")
            {
                let bytes = facade_base::base64::decode(encoded).unwrap();
                let words: Vec<_> = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_le_bytes)
                    .collect();
                String::from_utf16(&words).unwrap()
            } else {
                approve.to_owned()
            };
            assert!(command.contains("approve") && command.contains("muse"));
        }
        "opencode" => {
            let settings: Value =
                serde_json::from_str(env["OPENCODE_CONFIG_CONTENT"].as_str().unwrap()).unwrap();
            assert_eq!(settings["permission"], json!({ "facade_*": "allow" }));
        }
        "pi" => {
            assert_eq!(has("--approve"), startup);
            assert_eq!(
                env["PI_SKIP_VERSION_CHECK"].as_str(),
                unattended.then_some("1")
            );
            let extension = args
                .windows(2)
                .find_map(|pair| {
                    (pair[0] == "-e" && pair[1].ends_with("facade-pi.mjs")).then_some(&pair[1])
                })
                .expect("Pi gets Facade Framework's MCP extension");
            let extension = std::fs::read_to_string(extension).unwrap();
            assert!(
                extension.contains("registerMcpServer(\"facade\",")
                    && extension.contains("\"exposure\":\"deferred\"")
            );
        }
        "devin" => {
            assert_eq!(
                option(args, "--permission-mode"),
                yolo.then_some("dangerous")
            );
            assert_eq!(has("--respect-workspace-trust=false"), startup);
            let path = option(args, "--config").unwrap();
            let settings: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            assert_eq!(
                settings.get("auto_update"),
                unattended.then_some(&json!(false))
            );
        }
        "grok" => {
            assert_eq!(has("--always-approve"), yolo);
            let mode = (!yolo).then_some("default");
            assert_eq!(option(args, "--permission-mode"), mode);
            let allow = (!yolo).then_some("MCPTool(facade__*)");
            assert_eq!(option(args, "--allow"), allow);
            assert_eq!(has("--trust"), startup);
            // Grok Build's updater is turned off only for an unattended launch.
            assert_eq!(has("--no-auto-update"), unattended);
        }
        "kiro-cli" => {
            assert_eq!(has("--trust-all-tools"), yolo);
            assert_eq!(has("--trust-workspace"), startup);
        }
        "qoder" => {
            let settings = run_settings(args);
            assert_eq!(
                option(args, "--permission-mode"),
                yolo.then_some("bypass_permissions")
            );
            assert_eq!(
                trusted(settings["permissions"].get("trustDirectories")),
                startup.then_some(json!([folder]))
            );
            assert_eq!(settings["general"]["enableAutoUpdate"], !unattended);
            assert_eq!(settings["general"]["preferredEditor"], "vim");
        }
        "omp" => {
            let mode = if yolo { "yolo" } else { "always-ask" };
            assert_eq!(option(args, "--approval-mode"), Some(mode));
            let path = option(args, "--config").unwrap();
            let settings: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            assert_eq!(settings["mcp"]["shared"].as_bool(), Some(false));
            assert_eq!(
                settings["startup"]["checkUpdate"].as_bool(),
                unattended.then_some(false)
            );
            assert_eq!(
                settings["update"]["auto"].as_bool(),
                unattended.then_some(false)
            );
        }
        "copilot" => {}
        "kimi" => {
            assert!(!has("--yolo") && !has("-p") && !has("--prompt"), "{args:?}");
            assert_eq!(env["KIMI_CODE_NO_AUTO_UPDATE"].as_str(), Some("1"));
            assert_eq!(env["KIMI_CODE_TRUST_WORKSPACE"].as_str(), Some("1"));
            assert_eq!(
                env["KIMI_CODE_EXPERIMENTAL_PROMPT_PREDICTION"].as_str(),
                Some("0")
            );
            assert_eq!(env["PI_PROGRAM_STATUS"].as_str(), Some("1"));
            let overlay = PathBuf::from(env["KIMI_CODE_HOME"].as_str().expect("KIMI_CODE_HOME"));
            assert_eq!(overlay.file_name().unwrap(), "kimi-home");
            let config: toml::Table = std::fs::read_to_string(overlay.join("config.toml"))
                .expect("the overlay config.toml")
                .parse::<toml::Table>()
                .unwrap();
            assert_eq!(
                config
                    .get("default_permission_mode")
                    .and_then(toml::Value::as_str),
                (!yolo).then_some("manual")
            );
            assert_eq!(config["mcp"]["startup_wait_ms"].as_integer(), Some(8000));
            assert!(
                config["permission"]["rules"]
                    .as_array()
                    .is_some_and(|rules| rules
                        .iter()
                        .any(|rule| rule["decision"].as_str() == Some("allow")
                            && rule["pattern"].as_str() == Some("mcp__facade__*"))),
                "{config}"
            );
            let hooks = config["hooks"].as_array().expect("Kimi hooks");
            assert!(
                hooks.iter().any(|hook| {
                    hook["event"].as_str() == Some("SessionStart")
                        && hook["command"]
                            .as_str()
                            .is_some_and(|c| c.contains("session-start"))
                }) && hooks
                    .iter()
                    .any(|hook| { hook["event"].as_str() == Some("UserPromptSubmit") }),
                "{hooks:?}"
            );
            let mcp: Value = serde_json::from_str(
                &std::fs::read_to_string(overlay.join("mcp.json")).expect("the overlay mcp.json"),
            )
            .unwrap();
            let server = &mcp["mcpServers"]["facade"];
            assert_eq!(server["deferred"], json!(false), "{server}");
            assert!(server.get("type").is_none(), "{server}");
            assert!(
                server["args"].as_array().is_some_and(|args| {
                    args.iter()
                        .any(|arg| arg.as_str() == Some("--run-credential"))
                }),
                "{server}"
            );
            let server_env = server["env"].as_object().expect("the server's env");
            assert_eq!(
                server_env.keys().map(String::as_str).collect::<Vec<_>>(),
                ["FACADE_HOME"]
            );
            let tui: toml::Table = std::fs::read_to_string(overlay.join("tui.toml"))
                .expect("the overlay tui.toml")
                .parse::<toml::Table>()
                .unwrap();
            assert_eq!(tui["tui_mode"].as_str(), Some("fullscreen"));
            assert_eq!(tui["cache_expiry_hint"].as_bool(), Some(false));
            assert_eq!(tui["upgrade"]["auto_install"].as_bool(), Some(false));
        }
        _ => unreachable!(),
    }
}

fn exercise_starts(agent: bool, detached: bool) {
    let home = TestHome::new("launch-policy");
    let capture = Capture::new(&home);
    let caller = home.start_fake("caller");
    let mut tools = McpTestClient::open(&home, &caller.id);
    let mut clis: Value = CLIS
        .into_iter()
        .map(|cli| (cli.to_owned(), capture.entry()))
        .collect();
    let qoder_settings = home.folder().join("qoder-settings.json");
    let native_settings = json!({"general": {"enableAutoUpdate": true, "preferredEditor": "vim"}});
    std::fs::write(&qoder_settings, native_settings.to_string()).unwrap();
    clis["qoder"]["args"] = json!(["--settings", qoder_settings]);
    for yolo in [true, false] {
        set_clis(&home, yolo, &clis);
        for cli in CLIS {
            let name = format!("{cli}-{yolo}");
            let mut foreground = None;
            if agent {
                mcp_start(&home, &mut tools, cli, &name);
            } else {
                let mut args = vec!["start"];
                if detached {
                    args.push("-d");
                }
                args.extend(["--name", &name, cli]);
                // These Shell runs keep their source even with an agent's identity in the environment.
                let mut command = home.command(&test_binaries().facade);
                command.env("FACADE_AGENT", &caller.id).args(args);
                if detached {
                    let result = command.stdin(Stdio::null()).output().unwrap();
                    assert!(result.status.success(), "{name}: {}", stderr(&result));
                } else {
                    foreground = Some(TestTerminal::spawn(&mut command, 80, 24));
                }
            }
            let (args, env) = capture.read();
            // The CLI can write its capture before the daemon publishes its agent record.
            let mut run = None;
            assert!(
                wait_until(LOADED_TIMEOUT, || {
                    run = home.agent_from_watch(&name);
                    run.is_some()
                }),
                "no agent {name}"
            );
            let run = run.unwrap();
            assert_eq!(run["yolo"], yolo);
            assert_eq!(run.get("creator").is_some(), agent);
            check_cli(&home, cli, &args, &env, agent || detached, yolo);
            home.run_facade_ok(&["stop", &name]);
            if let Some(mut terminal) = foreground {
                assert!(terminal.wait_exit(LOADED_TIMEOUT).is_some(), "{name}");
            }
        }
    }
    assert_eq!(
        std::fs::read_to_string(qoder_settings).unwrap(),
        native_settings.to_string()
    );
}

#[test]
fn attended_shell_starts_leave_trust_and_updates_to_the_person() {
    exercise_starts(false, false);
}

#[test]
fn detached_shell_starts_apply_unattended_policy_and_keep_their_source() {
    exercise_starts(false, true);
}

#[test]
fn mcp_starts_apply_updater_policy_in_both_yolo_modes_and_gate_startup() {
    exercise_starts(true, false);
}

#[test]
fn a_forwarded_mcp_start_keeps_agent_policy_and_uses_the_destination_yolo() {
    let source = TestHome::new("launch-source");
    let destination = TestHome::new("launch-destination");
    let capture = Capture::new(&destination);
    set_clis(&source, true, &json!({}));
    set_clis(&destination, false, &json!({ "claude": capture.entry() }));
    let caller = source.start_fake("caller");

    let mut destination_wire = connect(&destination);
    let welcome = destination.hello_result().unwrap();
    let id = welcome["machine_id"].as_str().unwrap();
    destination.run_facade_ok(&["machine", "rename", id, "launch-peer"]);
    install_machine_ssh(
        &[("launch-source", &source), ("launch-peer", &destination)],
        &test_binaries().facade,
    );
    source.run_facade_ok(&[
        "machine",
        "add",
        "--home",
        destination.path.to_str().unwrap(),
        "launch-peer",
    ]);

    let mut tools = McpTestClient::open(&source, &caller.id);
    let reply = tools.call("start_agent", json!({
        "cli": "claude", "name": "forwarded", "machine": "launch-peer", "folder": destination.project,
    }));
    assert_eq!(reply["status"], "success", "{reply}");
    let (args, env) = capture.read();
    let run = destination_wire.call_ok("agent.inspect", json!({ "target": "forwarded" }));
    assert_eq!(
        run["agent"]["creator"],
        record(&source, "caller")["reference"]
    );
    assert_eq!(run["agent"]["yolo"], false);
    check_cli(&destination, "claude", &args, &env, true, false);
}

/// A child of a managed caller gets neither the switch the caller's rule generated nor a value
/// the caller's entry set (SET-10, START-57).
#[test]
fn a_managed_callers_environment_reuse_removes_its_generated_updater_switch() {
    let home = TestHome::new("launch-env-reuse");
    let capture = Capture::new(&home);
    let mut claude = capture.entry();
    claude["env"]["LAUNCH_QA_MARKER"] = json!("from-source");
    let mut custom = capture.entry();
    custom["type"] = json!("custom");
    custom["args"] = json!(["--trust-workspace", "native argument"]);
    set_clis(&home, false, &json!({ "claude": claude, "custom": custom }));

    let root = home.start_fake("root");
    let mut root_tools = McpTestClient::open(&home, &root.id);
    mcp_start(&home, &mut root_tools, "claude", "source");
    let (_, source_env) = capture.read();
    let source = record(&home, "source");
    let source_id = source["reference"]["agent_id"].as_str().unwrap();
    let mut source_tools = McpTestClient::open(&home, source_id);
    mcp_start(&home, &mut source_tools, "custom", "child");
    let (args, child_env) = capture.read();

    assert_eq!(args, ["--trust-workspace", "native argument"]);
    assert_eq!(source_env["LAUNCH_QA_MARKER"], "from-source");
    assert!(child_env.get("LAUNCH_QA_MARKER").is_none(), "{child_env}");
    assert_eq!(source_env["DISABLE_AUTOUPDATER"], "1");
    assert!(child_env.get("DISABLE_AUTOUPDATER").is_none());
}

/// A Claude Code driver whose entry sets `CODEX_HOME` and a gateway key starts Codex agents of the
/// `codex` entry, which sets neither. Each one, started with the driver's tools or with
/// `facade start` in the driver's terminal, gets the daemon's own `CODEX_HOME` and no key
/// (SET-10, START-41, START-57).
#[test]
fn codex_agents_a_driver_starts_get_the_daemon_s_codex_home_and_no_key() {
    let home = TestHome::new("launch-driver-codex");
    let daemon_codex = home.folder().join("daemon-codex");
    let driver_codex = home.folder().join("driver-codex");
    for folder in [&daemon_codex, &driver_codex] {
        std::fs::create_dir_all(folder).unwrap();
    }
    // The daemon starts with this command's environment: its own CODEX_HOME, and no key.
    let listed = home
        .command(&test_binaries().facade)
        .env("CODEX_HOME", &daemon_codex)
        .arg("list")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(listed.status.success(), "{}", stderr(&listed));

    let capture = Capture::new(&home);
    let watched = |mut entry: Value| {
        let keys = entry["env"]["FAKECLI_ENV_KEYS"]
            .as_str()
            .unwrap()
            .to_owned();
        entry["env"]["FAKECLI_ENV_KEYS"] = json!(format!("{keys},CODEX_HOME,GATEWAY_KEY"));
        entry
    };
    let mut driver = watched(capture.entry());
    driver["type"] = json!("claude");
    driver["env"]["CODEX_HOME"] = json!(driver_codex);
    driver["env"]["GATEWAY_KEY"] = json!("driver-key");
    let codex = watched(capture.entry());
    set_clis(&home, true, &json!({ "driver": driver, "codex": codex }));

    let root = home.start_fake("root");
    let mut root_tools = McpTestClient::open(&home, &root.id);
    mcp_start(&home, &mut root_tools, "driver", "driver");
    let (_, driver_env) = capture.read();
    assert_eq!(driver_env["CODEX_HOME"], json!(driver_codex));
    assert_eq!(driver_env["GATEWAY_KEY"], "driver-key");

    let daemon_value = daemon_codex.to_str().unwrap();
    let check = |how: &str, child: &Value| {
        assert_eq!(child["CODEX_HOME"], daemon_value, "{how}: {child}");
        assert!(child.get("GATEWAY_KEY").is_none(), "{how}: {child}");
    };
    let driver_record = record(&home, "driver");
    let driver_id = driver_record["reference"]["agent_id"].as_str().unwrap();
    let mut driver_tools = McpTestClient::open(&home, driver_id);
    mcp_start(&home, &mut driver_tools, "codex", "tool-child");
    check("start_agent", &capture.read().1);

    let pid = driver_record["pid"].as_i64().unwrap() as i32;
    let terminal = facade_base::unix_process::environment(&process_identity(pid))
        .unwrap()
        .expect("the driver CLI's environment");
    let started = home
        .command(&test_binaries().facade)
        .envs(&terminal)
        .args(["start", "-d", "--name", "shell-child", "codex"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", stderr(&started));
    check("facade start", &capture.read().1);
}

#[test]
fn shell_start_and_resume_from_a_managed_run_keep_only_explicit_updater_values() {
    let home = TestHome::new("launch-shell-environment");
    let capture = Capture::new(&home);
    let root = home.start_fake("root");
    let mut tools = McpTestClient::open(&home, &root.id);
    let mut differences = Vec::new();

    // Each row names the source CLI, its generated switch, and any explicit values set by
    // the source entry, destination start, and destination resume. What the source entry set
    // stays with the source: the destination has its own entry's value, or none (START-57).
    for (name, cli, key, generated, prior, start_value, resume_value) in [
        (
            "claude",
            "claude",
            "DISABLE_AUTOUPDATER",
            "1",
            None,
            Some("0"),
            None,
        ),
        (
            "agy",
            "agy",
            "AGY_CLI_DISABLE_AUTO_UPDATE",
            "true",
            Some("false"),
            None,
            None,
        ),
        (
            "muse",
            "muse",
            "MUSE_NO_AUTO_UPDATE",
            "1",
            None,
            None,
            Some("0"),
        ),
        (
            "opencode",
            "opencode",
            "OPENCODE_DISABLE_AUTOUPDATE",
            "1",
            None,
            None,
            None,
        ),
        ("pi", "pi", "PI_SKIP_VERSION_CHECK", "1", None, None, None),
        (
            "matching",
            "claude",
            "DISABLE_AUTOUPDATER",
            "1",
            Some("1"),
            None,
            None,
        ),
    ] {
        let mut source = capture.entry();
        source["env"]["LAUNCH_QA_MARKER"] = json!(name);
        if let Some(prior) = prior {
            source["env"][key] = json!(prior);
        }
        let configure = |value: Option<&str>| {
            let mut destination = capture.entry();
            destination["env"]["FAKECLI_SESSION"] = json!(SESSION);
            if let Some(value) = value {
                destination["env"][key] = json!(value);
            }
            set_clis(&home, true, &json!({ (cli): source, "fake": destination }));
        };
        configure(None);
        let source_name = format!("source-{name}");
        mcp_start(&home, &mut tools, cli, &source_name);
        let (_, source_capture) = capture.read();
        assert_eq!(source_capture[key], generated, "{source_name}");
        let source_agent = record(&home, &source_name);
        let pid = source_agent["pid"].as_i64().unwrap() as i32;
        let source_env = facade_base::unix_process::environment(&process_identity(pid))
            .unwrap()
            .expect("the source CLI's environment");
        assert_eq!(
            real(Path::new(&source_env["FACADE_HOME"])),
            real(&home.path)
        );

        let person = format!("person-{name}");
        let mut check = |operation: &str, result: &Value, expected: Option<&str>| {
            assert!(
                result.get("LAUNCH_QA_MARKER").is_none(),
                "{operation} from {name}: {result}"
            );
            let actual = result[key].as_str();
            if actual != expected {
                differences.push(format!(
                    "{operation} from {name}: {key} was {actual:?}, expected {expected:?}"
                ));
            }
        };
        for (args, configured) in [
            (vec!["start", "-d", "--name", &person, "fake"], start_value),
            (vec!["resume", "-d", &person], resume_value),
        ] {
            let operation = args[0];
            configure(configured);
            let output = home
                .command(&test_binaries().facade)
                .envs(&source_env)
                .args(args)
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{operation} from {name}: {}",
                stderr(&output)
            );
            let (args, result) = capture.read();
            check(operation, &result, configured);
            if operation == "resume" {
                assert_eq!(option(&args, "--resume"), Some(SESSION));
            }
            assert!(wait_until(
                LOADED_TIMEOUT,
                || record(&home, &person)["session"] == SESSION
            ));
            home.run_facade_ok(&["stop", &person]);
            home.wait_for_agent_end(&person);
        }

        if name == "matching" {
            let id = source_agent["reference"]["agent_id"].as_str().unwrap();
            let mut source_tools = McpTestClient::open(&home, id);
            mcp_start(&home, &mut source_tools, "fake", "matching-mcp-child");
            let (_, result) = capture.read();
            check("MCP start", &result, None);
        }
        home.run_facade_ok(&["stop", &source_name]);
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

const MODEL: &str = "gpt-5.6-luna";
const UPDATER_OPTIONS: [&[&str]; 5] = [
    &["-c", "check_for_update_on_startup=true"],
    &["-ccheck_for_update_on_startup=true"],
    &["--config", "check_for_update_on_startup=true"],
    &["--config=check_for_update_on_startup=true"],
    &["-c=check_for_update_on_startup=true"],
];

#[test]
fn codex_disabled_updates_follow_the_unattended_policy() {
    let home = TestHome::new("codex-launch-options");
    let capture = Capture::new(&home);
    let mut codex = capture.entry();
    codex["args"] = json!(["-cfoo=1", "--config=bar=2", "-c=baz=3"]);
    codex["model"] = json!(MODEL);
    let caller = home.start_fake("caller");
    let mut tools = McpTestClient::open(&home, &caller.id);
    let config_file = home.user_home().join(".codex/config.toml");
    let written = format!("model = \"{MODEL}\"\ncheck_for_update_on_startup = true\n");
    std::fs::write(&config_file, &written).unwrap();

    let person_args: Vec<_> = UPDATER_OPTIONS
        .into_iter()
        .flatten()
        .copied()
        .chain(["--", "--config=check_for_update_on_startup=false"])
        .collect();
    for (name, yolo, shell, detached) in [
        ("agent-off", false, false, false),
        ("person-off", false, true, false),
        ("detached-off", false, true, true),
        ("person-on", true, true, false),
        ("detached-on", true, true, true),
        ("agent-on", true, false, false),
    ] {
        let unattended = !shell || detached;
        set_clis(&home, yolo, &json!({ "codex": codex }));
        let mut foreground = None;
        if shell {
            let mut command = vec!["start"];
            if detached {
                command.push("-d");
            }
            command.extend(["--name", name, "codex"]);
            command.extend(person_args.iter().copied());
            if detached {
                home.run_facade_ok(&command);
            } else {
                foreground = Some(TestTerminal::spawn(
                    home.command(&test_binaries().facade).args(command),
                    80,
                    24,
                ));
            }
        } else {
            mcp_start(&home, &mut tools, "codex", name);
        }
        let (argv, _) = capture.read();
        assert_eq!(option(&argv, "--model"), Some(MODEL));
        let overrides = overrides(&argv);
        let untouched: Vec<_> = overrides
            .iter()
            .copied()
            .filter(|(key, _)| matches!(*key, "foo" | "bar" | "baz"))
            .collect();
        assert_eq!(untouched, [("foo", "1"), ("bar", "2"), ("baz", "3")]);
        let updates: Vec<_> = overrides
            .iter()
            .filter_map(|&(key, value)| (key == UPDATE).then_some(value))
            .collect();
        let mut expected = Vec::new();
        if shell {
            expected.extend(["true"; UPDATER_OPTIONS.len()]);
        }
        expected.extend(unattended.then_some("false"));
        assert_eq!(updates, expected, "{name} updater options");
        let migration = overrides.iter().find_map(|&(key, value)| {
            (key == "notice.model_migrations" || key.starts_with("notice.model_migrations."))
                .then_some((key, value))
        });
        assert_eq!(
            overrides.iter().any(|&(key, value)| {
                (key == "notice.model_migrations"
                    && value
                        .split_whitespace()
                        .collect::<String>()
                        .contains(&format!("\"{MODEL}\"=\"gpt-6-luna\"")))
                    || (key.starts_with("notice.model_migrations.")
                        && key.contains(MODEL)
                        && value == "\"gpt-6-luna\"")
            }),
            unattended && yolo,
            "Codex receives its model migration acknowledgement: {migration:?}"
        );
        if shell {
            assert_eq!(
                &argv[argv.len() - 2..],
                &person_args[person_args.len() - 2..],
                "{name} native options and their terminator"
            );
        }
        home.run_facade_ok(&["stop", name]);
        if let Some(mut terminal) = foreground {
            assert!(terminal.wait_exit(LOADED_TIMEOUT).is_some(), "{name}");
        }
        assert_eq!(
            std::fs::read(&config_file).unwrap(),
            written.as_bytes(),
            "{name} keeps the native config"
        );
    }

    for (args, key) in UPDATER_OPTIONS
        .into_iter()
        .map(|args| (args, UPDATE))
        .chain([(&["--config=projects={}"][..], "projects")])
    {
        codex["args"] = json!(args);
        set_clis(&home, true, &json!({ "codex": codex }));
        let rejected = tools.call("start_agent", json!({ "cli": "codex", "name": "reserved" }));
        assert_eq!(
            rejected["reason"], "invalid_settings",
            "{args:?}: {rejected}"
        );
        assert!(
            rejected["message"]
                .as_str()
                .unwrap()
                .contains(&format!("clis.codex.args[0] sets {key}")),
            "{args:?}: {rejected}"
        );
    }
    assert_eq!(std::fs::read(config_file).unwrap(), written.as_bytes());
}

#[test]
fn shell_resumes_use_their_own_policy_and_keep_the_creator() {
    let home = TestHome::new("launch-resume-agent");
    let capture = Capture::new(&home);
    set_clis(&home, true, &json!({ "claude": capture.entry() }));
    let caller = home.start_fake("caller");
    let mut tools = McpTestClient::open(&home, &caller.id);
    mcp_start(&home, &mut tools, "claude", "worker");
    let (first_args, _) = capture.read();
    let first_settings = run_settings(&first_args);
    let id = record(&home, "worker")["reference"]["agent_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let run = facade_rules::run_folder(&home.path.join("framework/runs"), &id).unwrap();
    let mut hook = home
        .command(&test_binaries().facade)
        .args(["hook", "session-start"])
        .arg(run.join("session"))
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    write!(
        hook.stdin.take().unwrap(),
        "{}",
        json!({
            "hook_event_name": "SessionStart", "session_id": SESSION,
        })
    )
    .unwrap();
    let reported = hook.wait_with_output().unwrap();
    assert!(reported.status.success(), "{}", stderr(&reported));
    assert!(wait_until(
        LOADED_TIMEOUT,
        || record(&home, "worker")["session"] == SESSION
    ));
    let first = record(&home, "worker");
    home.run_facade_ok(&["stop", "worker"]);
    home.wait_for_agent_end("worker");

    let mut foreground = TestTerminal::spawn(
        home.command(&test_binaries().facade)
            .env("DISABLE_AUTOUPDATER", "0")
            .args(["resume", "worker"]),
        80,
        24,
    );
    let (args, env) = capture.read();
    let resumed = record(&home, "worker");

    assert_eq!(first["creator"], record(&home, "caller")["reference"]);
    assert_eq!(resumed["reference"], first["reference"]);
    assert_eq!(resumed["creator"], first["creator"]);
    assert_eq!(resumed["session"], SESSION);
    assert_eq!(option(&args, "--resume"), Some(SESSION));
    assert!(
        args.iter()
            .any(|word| word == "--dangerously-skip-permissions")
    );
    assert_eq!(option(&args, "--allowedTools"), Some("mcp__facade"));
    let run = run_settings(&args);
    assert_eq!(run["sandbox"], json!({ "enabled": false }));
    assert!(run.get("skipDangerousModePermissionPrompt").is_none());
    assert_eq!(env["DISABLE_AUTOUPDATER"], "0");
    assert_eq!(first_settings["skipDangerousModePermissionPrompt"], true);

    home.run_facade_ok(&["stop", "worker"]);
    assert!(foreground.wait_exit(LOADED_TIMEOUT).is_some());
    home.run_facade_ok(&["resume", "-d", "worker"]);
    let (args, env) = capture.read();
    assert_eq!(record(&home, "worker")["creator"], first["creator"]);
    assert_eq!(
        run_settings(&args)["skipDangerousModePermissionPrompt"],
        true
    );
    assert_eq!(env["DISABLE_AUTOUPDATER"], "1");
}

#[test]
fn opening_a_native_saved_session_as_a_new_agent_uses_person_policy() {
    let home = TestHome::new("launch-resume-native");
    let capture = Capture::new(&home);
    set_clis(&home, true, &json!({ "codex": capture.entry() }));
    let native_folder = home.user_home().join(".codex");
    let config_file = native_folder.join("config.toml");
    let native_config: &[u8] = b"check_for_update_on_startup = true\n";
    std::fs::write(&config_file, native_config).unwrap();
    let sessions = native_folder.join("sessions/2026/11/01");
    std::fs::create_dir_all(&sessions).unwrap();
    let history = json!({
        "type": "session_meta", "payload": { "id": SESSION, "cwd": real(&home.project) },
    });
    std::fs::write(
        sessions.join(format!("rollout-{SESSION}.jsonl")),
        format!("{history}\n"),
    )
    .unwrap();

    let env: BTreeMap<_, _> = home.isolating_env().into_iter().collect();
    let resumed = connect(&home).call_ok("agent.resume", json!({
        "target": { "kind": "selector", "selector": format!("codex:{SESSION}"), "folder": home.project },
        "env": env, "size": { "cols": 80, "rows": 24 },
    }));
    let (args, env) = capture.read();
    assert_eq!(resumed["from_saved_session"], true, "{resumed}");
    assert_eq!(resumed["agent"]["session"], SESSION);
    assert!(resumed["agent"].get("creator").is_none());
    assert_eq!(&args[..2], ["resume", SESSION]);
    check_cli(&home, "codex", &args, &env, false, true);
    assert_eq!(std::fs::read(&config_file).unwrap(), native_config);

    // Resume through Shell with an allowed override in the configured entry.
    let address = resumed["agent"]["address"].as_str().unwrap();
    home.run_facade_ok(&["stop", address]);
    home.remove_agent(address);
    let mut codex = capture.entry();
    codex["args"] = json!(["--config=analytics.enabled=false"]);
    set_clis(&home, true, &json!({ "codex": codex }));
    home.run_facade_ok(&["resume", "-d", &format!("codex:{SESSION}")]);
    let (args, env) = capture.read();
    assert_eq!(&args[..2], ["resume", SESSION]);
    assert!(overrides(&args).contains(&("analytics.enabled", "false")));
    check_cli(&home, "codex", &args, &env, true, true);
    assert_eq!(std::fs::read(config_file).unwrap(), native_config);
}
