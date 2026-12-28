//! How managed runs get Facade Framework's MCP tools and when the tools become available. The
//! scenarios also cover CLIs that already have a `facade` server configured to run `facade-mcp`.
//! The tests use isolated homes and CLI settings folders to protect the person's configuration.

use std::io::Write;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Instant;

use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

/// A CLI started by its rule is given Facade Framework's tools: the test CLI runs facade-mcp, whose
/// connection makes them available, and the run has a folder of its own. Once that server ends
/// while the CLI goes on, the tools are unavailable and the agent is an error, saying why.
#[test]
fn a_cli_started_by_its_rule_gets_facade_s_tools_while_their_server_is_connected() {
    let home = TestHome::new("mcpwired");
    std::fs::write(home.path.join("facade.json"), r#"{"yolo":true}"#).unwrap();
    let ada = home.start_named_fake("ada", &[]);
    let bob = home.start_named_fake("bob", &[]);
    let row = || home.agent_record(&ada.id).unwrap();
    assert!(
        wait_until(secs(10), || row()["tools_state"] == "available"),
        "{}",
        row()
    );
    assert_eq!(
        std::fs::read_dir(home.path.join("framework/runs").join(&ada.id))
            .unwrap()
            .count(),
        1,
        "a folder for the run"
    );
    let mut bob = McpTestClient::open_configured(&home, &bob.id);
    home.run_facade_ok(&["type", "ada", "/fake mcp stop", "--enter"]);
    assert!(
        wait_until(secs(10), || row()["tools_state"] == "unavailable"),
        "{}",
        row()
    );
    let row = row();
    assert_eq!(
        (&row["tools_reason"], &row["state"], &row["state_detail"]),
        (
            &json!("disconnected"),
            &json!("error"),
            &json!({ "reason": "tools_unavailable" })
        )
    );
    let roster = bob.call("list_agents", json!({}));
    let listed = roster["data"]["agents"]
        .as_array()
        .expect("the MCP roster")
        .iter()
        .find(|row| row["id"] == ada.address)
        .expect("Ada remains listed while her process runs");
    assert_eq!(listed["state"], "error", "{roster}");
}

/// A prompt given to `facade start claude` stays its prompt: Claude Code's `--mcp-config` and
/// `--allowedTools` take every value up to the next option, so an option that takes one value comes
/// between them and the person's words.
#[test]
fn a_prompt_given_to_claude_stays_its_prompt() {
    let home = TestHome::new("claudeprompt");
    let folder = home.project.parent().unwrap().to_path_buf();
    let (bin, argv) = (folder.join("bin"), folder.join("argv"));
    stand_in(&bin, "claude", &argv);
    let path = format!("{}{PATH_SEPARATOR}{}", bin.display(), SYSTEM_PATH.as_str());
    let started = home
        .facade_in_an_empty_home()
        .env("PATH", &path)
        .args(["start", "-d", "claude", "fix the bug"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", stderr(&started));
    let args = arguments(&argv);
    let at = args
        .iter()
        .position(|arg| arg == "--allowedTools")
        .unwrap_or_else(|| panic!("{args:?}"));
    assert_eq!(args[at + 1], "mcp__facade", "{args:?}");
    assert!(
        args[at + 2].starts_with('-'),
        "the next word is an option: {args:?}"
    );
    assert_eq!(
        args.last().map(String::as_str),
        Some("fix the bug"),
        "{args:?}"
    );
}

/// A terminal client's first prompt is delivered when the 30-second startup window closes
/// with the CLI's tools still unavailable. It is the first thing the CLI submits.
#[test]
fn a_start_prompt_is_delivered_at_the_30_second_startup_cutoff() {
    let home = TestHome::new("startprompt");
    let began = Instant::now();
    let started = home.start_with_prompt(
        "ada",
        "fake",
        "say hi",
        &[("FAKECLI_MCP_DELAY_MS", "90000")],
    );
    assert!(started["result"].is_object(), "{started}");
    assert!(
        wait_until(secs(10), || home.screen("ada").contains("❯")),
        "{}",
        home.screen("ada")
    );
    assert_eq!(
        home.agent_from_watch("ada").unwrap()["tools_state"],
        "connecting"
    );
    assert!(home.submitted_messages().is_empty());

    // The relay is still delayed when the startup cutoff releases the first prompt.
    let said = || {
        home.agent_from_watch("ada")
            .is_some_and(|row| row["said"]["text"] == "say hi")
    };
    assert!(
        wait_until(secs(40), said),
        "{:?}\n{}",
        home.agent_from_watch("ada"),
        home.daemon_log()
    );
    assert!(
        began.elapsed() >= secs(30),
        "the prompt was delivered early"
    );
    assert_eq!(
        home.submitted_messages(),
        ["📨 Message m1 from command line\nsay hi"]
    );
    let row = home.agent_from_watch("ada").unwrap();
    assert_eq!(row["tools_state"], "unavailable", "{row}");
    assert_eq!(row["tools_reason"], "not_connected", "{row}");
    assert_eq!(row["said"]["from"], "command_line", "{row}");
    assert!(
        wait_until(secs(10), || home
            .daemon_log()
            .contains("#a1's start prompt, m1, was delivered")),
        "{}",
        home.daemon_log()
    );
}

/// A CLI's tools connect once its Facade Framework server answered the CLI's `tools/list`, not its
/// `initialize`: while that answer is held, the tools read `connecting` and a start's prompt waits,
/// though the server answered `initialize`, which reads where the agent works.
#[test]
fn the_tools_connect_once_the_cli_has_asked_for_them() {
    let home = TestHome::new("toolslisted");
    home.start_facade_with(&[("FACADE_TEST_GATES", "mcp-before-tools-list")]);
    let started = home.start_with_prompt("ada", "fake", "say hi", &[]);
    assert!(started["result"].is_object(), "{started}");
    home.wait_for_gate("mcp-before-tools-list");
    assert!(
        wait_until(secs(30), || home.screen("ada").contains("❯")),
        "{}",
        home.screen("ada")
    );
    std::thread::sleep(secs(2));
    assert_eq!(
        home.agent_from_watch("ada").unwrap()["tools_state"],
        "connecting"
    );
    assert_eq!(
        home.submitted_messages(),
        Vec::<String>::new(),
        "the prompt waits for the tools"
    );
    home.release_gate("mcp-before-tools-list");
    assert!(
        wait_until(secs(30), || !home.submitted_messages().is_empty()),
        "{}",
        home.screen("ada")
    );
    assert_eq!(
        home.submitted_messages(),
        ["📨 Message m1 from command line\nsay hi"]
    );
    assert_eq!(
        home.agent_from_watch("ada").unwrap()["tools_state"],
        "available"
    );
}

/// Shell commands from an agent's terminal still act for the command line, whether starting
/// an agent or sending it a message.
#[test]
fn a_start_and_send_from_an_agent_s_terminal_come_from_the_command_line() {
    let home = TestHome::new("startpromptfrom");
    let mut wire = connect(&home);
    let (facade, path, log) = (
        test_binaries().facade.display().to_string(),
        home.path_with_test_programs(),
        home.fake_log.display().to_string(),
    );
    let script = format!(
        "FAKECLI_LOG='{log}' PATH='{path}' '{facade}' start -d --name child fake </dev/null && \
         '{facade}' send child 'from the boss' </dev/null; sleep 60"
    );
    let boss = start_script(&mut wire, &home, "boss", &script);
    assert!(
        wait_until(secs(30), || !home.submitted_messages().is_empty()),
        "{}",
        home.screen(&boss)
    );
    assert_eq!(
        home.submitted_messages(),
        ["📨 Message m1 from command line\nfrom the boss "]
    );
    let child = wire.call("agent.inspect", json!({ "target": "child" }));
    assert_eq!(
        child["result"]["started_by"],
        json!({ "kind": "command_line" }),
        "{child}"
    );
}

/// A prompt that could not be sent is refused before anything starts: one a message could not
/// carry, as one of more than 540 lines, and one for a custom program whose input Facade Framework cannot
/// read.
#[test]
fn a_start_prompt_that_could_not_be_sent_starts_nothing() {
    let home = TestHome::new("startpromptrefused");
    let lines = vec!["a line"; 600].join("\n");
    home.add_custom_cli("script", std::path::Path::new(SH.as_str()));
    for (prompt, cli, said) in [
        (
            "  ",
            "fake",
            "The prompt cannot be sent as a message: text must not be blank",
        ),
        (
            "hi",
            "script",
            "script is a custom program and cannot receive a prompt",
        ),
        (
            lines.as_str(),
            "fake",
            "The prompt cannot be sent as a message: text has 600 lines; maximum: 540. Split \
             the message into smaller parts",
        ),
    ] {
        let refused = home.start_with_prompt("never-started", cli, prompt, &[]);
        let diagnostic = refused["error"]["message"].as_str().unwrap_or_default();
        assert!(diagnostic.contains(said), "{cli}: {refused}");
    }
    assert_eq!(home.agents(), Vec::<Value>::new(), "nothing started");
}

/// A managed relay can initialize while the keeper's response is held. Once the run is installed
/// and tools/list completes, the same run has working tools.
#[test]
fn start_4_a_server_started_before_its_agent_is_listed_serves_the_installed_run() {
    let home = TestHome::new("mcpearly");
    home.start_facade_with(&[(
        "FACADE_TEST_GATES",
        "after-run-start-response,mcp-before-tools-list",
    )]);
    let mut start = home
        .command(&test_binaries().facade)
        .env("PATH", home.path_with_test_programs())
        .args(["start", "-d", "--name", "ada", "fake"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    home.wait_for_gate("after-run-start-response");
    home.wait_for_gate("mcp-before-tools-list");
    home.release_gate("after-run-start-response");
    assert!(start.wait().unwrap().success());
    assert_eq!(
        home.agent_from_watch("ada").unwrap()["tools_state"],
        "connecting"
    );
    home.release_gate("mcp-before-tools-list");
    let tools = || home.agent_from_watch("ada").unwrap()["tools_state"].clone();
    assert!(
        wait_until(secs(10), || tools() == "available"),
        "{}",
        tools()
    );
}

/// A `facade` command acting for an agent sends its own environment: only a start from an agent's
/// Facade Framework server takes that agent's. A command in a shell agent's terminal, whose environment macOS
/// would hide, starts an agent with a variable of its own.
#[test]
fn a_facade_command_in_an_agent_s_terminal_starts_with_its_own_environment() {
    let home = TestHome::new("terminalenv");
    let mut wire = connect(&home);
    let facade = test_binaries().facade.display().to_string();
    let path = home.path_with_test_programs();
    let script = format!(
        "PATH='{path}' FAKECLI_NAME='named by the command' '{facade}' start -d --name child fake \
         </dev/null; sleep 60"
    );
    let shell = start_script(&mut wire, &home, "shell", &script);
    assert!(
        wait_until(secs(30), || home.listed_agent("child").is_some()),
        "{}",
        home.screen(&shell)
    );
    assert!(
        wait_until(secs(30), || home
            .screen("child")
            .contains("named by the command (Facade Framework test CLI)")),
        "{}",
        home.screen("child")
    );
}

/// MCP-2, START-5: A Muse Code run gets its server by `-c` and its instructions through a hook,
/// unless a project MCP file it reads names a `facade` server, beside which Muse
/// Code would refuse to run: then it starts without the tools, and the file stays as it is. A
/// stand-in `muse` keeps its arguments.
#[test]
fn mcp_2_start_5_a_muse_code_run_gets_its_server_by_c_unless_its_project_names_one() {
    let home = TestHome::new("museserver");
    let folder = home.project.parent().unwrap().to_path_buf();
    let argv = folder.join("argv");
    stand_in(&folder.join("bin"), "muse", &argv);
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        folder.join("bin").display(),
        SYSTEM_PATH.as_str()
    );
    let start = |name: &str| {
        let started = home
            .facade_in_an_empty_home()
            .env("PATH", &path)
            .args(["start", "-d", "--name", name, "muse"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(started.status.success(), "{}", stderr(&started));
        arguments(&argv)
    };
    let given = |args: &[String], key: &str| {
        args.iter().find_map(|arg| {
            arg.strip_prefix(&format!("{key}="))
                .map(|value| serde_json::from_str::<Value>(value).unwrap())
        })
    };
    let ada = start("ada");
    let server = given(&ada, "mcpServers.facade").unwrap_or_else(|| panic!("{ada:?}"));
    assert_eq!(server["mode"], "optional", "{server}");
    assert_eq!(server["env"], json!({ "FACADE_HOME": "${FACADE_HOME}" }));
    let args = server["args"]
        .as_array()
        .expect("the managed relay arguments");
    assert_eq!(args.len(), 2);
    assert_eq!(args[0], facade_kernel::interface::mcp::RUN_CREDENTIAL_ARG);
    assert!(
        args[1]
            .as_str()
            .is_some_and(|credential| !credential.is_empty())
    );
    let hook = given(&ada, "hooks").unwrap();
    // One hook reports the session and gives the instructions. On Windows its command is encoded
    // PowerShell, its script `& '…' 'hook' 'session-start' …`.
    let starts = hook["SessionStart"].as_array().unwrap();
    assert_eq!(starts.len(), 1, "{hook}");
    let command = starts[0]["hooks"][0]["command"].as_str().unwrap();
    #[cfg(windows)]
    let command = powershell_script(command).unwrap_or_default();
    assert!(
        command.contains(" --cli muse --instructions --home ")
            || command.contains(" '--cli' 'muse' '--instructions' '--home' "),
        "{hook}"
    );
    assert_eq!(
        home.agent_from_watch("ada").unwrap()["tools_state"],
        "connecting"
    );
    let args: Vec<_> = args.iter().map(|arg| arg.as_str().unwrap()).collect();
    let relay = McpTestClient::relay(&home, &args, &[]);
    assert_eq!(relay.initialized()["result"]["instructions"], "");
    drop(relay);

    let mine = r#"{ "mcpServers": { "facade": { "command": "mine" } } }"#;
    std::fs::write(home.project.join(".mcp.json"), mine).unwrap();
    let bob = start("bob");
    assert!(given(&bob, "mcpServers.facade").is_none(), "{bob:?}");
    // Its session is reported all the same: the run's session hook alone, without the tools' hooks.
    let hooks = given(&bob, "hooks").unwrap_or_else(|| panic!("{bob:?}"));
    assert_eq!(
        hooks.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["SessionStart"],
        "{hooks}"
    );
    let command = hooks["SessionStart"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    #[cfg(windows)]
    let command = powershell_script(command).unwrap_or_default();
    assert!(
        command.contains(" hook session-start ") || command.contains(" 'hook' 'session-start' "),
        "{hooks}"
    );
    let row = home.agent_from_watch("bob").unwrap();
    assert_eq!(
        (&row["tools_state"], &row["tools_reason"]),
        (&json!("unavailable"), &json!("not_given")),
        "{row}"
    );
    assert_eq!(
        std::fs::read_to_string(home.project.join(".mcp.json")).unwrap(),
        mine
    );
}

/// Antigravity's MCP panel readies Facade Framework's tools before the first turn, and the plugin's hook
/// gives the model the instructions. Each run reads its own `facade` plugin through an additional
/// workspace root in its private folder, which goes with the run. The workspace is never written: a
/// `facade` plugin already there stays as it is, the run's plugin takes another name, and the run's
/// discovery manifest skips the workspace's.
/// The test CLI draws Antigravity's screen.
#[test]
fn sec_21_an_antigravity_run_gets_the_plugin_and_readies_its_tools_before_its_first_turn() {
    let home = TestHome::new("agyplugin");
    let programs = home.project.parent().unwrap().join("programs");
    std::fs::create_dir_all(&programs).unwrap();
    install_program(&programs, "agy", &test_binaries().fakecli);
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        programs.display(),
        home.path_with_test_programs()
    );
    let busy_roster = home.folder().join("busy-mcp-roster.json");
    let start = |name: &str| {
        let mut command = home.facade_in_an_empty_home();
        if name == "busy" {
            command.env("FAKECLI_MCP_ROSTER", &busy_roster);
        }
        let started = command
            .env("PATH", &path)
            .env("FAKECLI_LOOK", "agy")
            .args(["start", "-d", "--name", name, "agy"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(started.status.success(), "{}", stderr(&started));
    };
    let row = |name: &str| home.agent_from_watch(name).unwrap();
    // The workspace root in the run's private folder that holds its plugin.
    let private_root = |name: &str| {
        let address = row(name)["address"].as_str().unwrap().to_owned();
        let (id, _) = address.split_once('@').unwrap();
        let run =
            facade_kernel::interface::session::run_folder(&home.path.join("framework/runs"), id)
                .unwrap();
        run.join(AGY_PLUGIN_ROOT)
    };
    let workspace = home.project.join(".agents");
    let plugin = home.project.join(".agents/plugins/facade");

    // An ordinary workspace: nothing is written in it, and nothing needs skipping.
    start("ada");
    let root = private_root("ada");
    let private = root.join(".agents/plugins/facade");
    let mut files: Vec<String> = std::fs::read_dir(&private)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    files.sort_unstable();
    assert_eq!(files, ["mcp_config.json", "plugin.json", "rules"]);
    assert!(!root.join(".agents/plugins.json").exists());
    assert!(!workspace.exists(), "the workspace is not written");
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(private.join("plugin.json")).unwrap())
            .unwrap();
    assert_eq!(manifest["name"], "facade");
    assert!(
        manifest["description"]
            .as_str()
            .unwrap()
            .starts_with("Facade Framework "),
        "{manifest}"
    );
    let private_relay = std::fs::read(private.join("mcp_config.json")).unwrap();
    let servers: Value = serde_json::from_slice(&private_relay).unwrap();
    let launcher = home
        .path
        .join("framework")
        .join("bin")
        .join(program_name("facade-mcp"))
        .display()
        .to_string();
    let entry = &servers["mcpServers"]["facade"];
    #[cfg(windows)]
    {
        assert_eq!(entry["command"], "powershell.exe");
        let line = format!(
            "powershell.exe {}",
            entry["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|arg| arg.as_str().unwrap())
                .collect::<Vec<_>>()
                .join(" ")
        );
        let script = powershell_script(&line).expect("the plugin's launcher script");
        assert!(script.contains(&launcher), "the plugin names the launcher");
        assert!(
            script.contains(facade_kernel::interface::mcp::RUN_CREDENTIAL_ARG),
            "{script}"
        );
    }
    #[cfg(unix)]
    {
        assert_eq!(entry["command"], "/bin/sh");
        assert_eq!(entry["args"][3], launcher);
        assert!(
            entry["args"][1]
                .as_str()
                .unwrap()
                .contains(facade_kernel::interface::mcp::RUN_CREDENTIAL_ARG)
        );
    }
    assert!(
        wait_until(secs(15), || row("ada")["tools_state"] == "available"),
        "{}",
        row("ada")
    );
    assert!(
        home.submitted_messages()
            .iter()
            .any(|message| message == "/mcp"),
        "the start opened the panel"
    );
    let mut wire = connect(&home);
    let mut input =
        || wire.call("agent.inspect", json!({ "target": "ada" }))["result"]["input"].clone();
    assert!(
        wait_until(secs(15), || input()["state"] == "usable"),
        "the panel closed: {} {}",
        input(),
        home.screen("ada")
    );
    home.run_facade_ok(&["send", "ada", "hello"]);
    // START-27: the plugin's rules say where the agent works, as facade-mcp's instructions say it to the other CLIs.
    let address = row("ada")["address"].as_str().unwrap().to_owned();
    let instructions = |messages: Vec<String>| {
        messages.iter().any(|message| {
            message.starts_with("Rules ")
                && message.contains(&format!("Your address is {address}."))
        })
    };
    assert!(
        wait_until(secs(10), || instructions(home.submitted_messages())),
        "{:?}",
        home.submitted_messages()
    );
    home.run_facade_ok(&["stop", "ada"]);
    assert!(
        wait_until(secs(10), || !root.exists()),
        "the run's private plugin goes with the run"
    );
    assert!(!workspace.exists());

    // A `facade` plugin of another installation stays as it is, and the run skips it.
    const OTHER_PLUGIN: [(&str, &str); 3] = [
        (
            "plugin.json",
            r#"{"name":"facade","description":"Start agents."}"#,
        ),
        (
            "mcp_config.json",
            r#"{"mcpServers":{"facade":{"command":"other/bin/facade-mcp","args":[]}}}"#,
        ),
        (
            "hooks.json",
            r#"{"facade":{"PreInvocation":[{"type":"command","command":"other/bin/facade hook instructions agy"}]}}"#,
        ),
    ];
    std::fs::create_dir_all(&plugin).unwrap();
    for (name, text) in OTHER_PLUGIN {
        std::fs::write(plugin.join(name), text).unwrap();
    }
    start("busy");
    if row("busy")["tools_reason"] == "not_given" {
        // Antigravity can still open the run's plugin's server from its MCP panel.
        home.run_facade_ok(&["type", "busy", "/mcp", "--enter"]);
    }
    let roster = || {
        std::fs::read(&busy_roster)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    };
    assert!(
        wait_until(LOADED_TIMEOUT, || roster().is_some()),
        "the new run did not call its MCP server: {}",
        home.screen("busy")
    );
    let reply = roster().unwrap();
    let listed = &reply["result"]["structuredContent"];
    assert_eq!(listed["status"], "success", "{reply}");
    let agents = listed["data"]["agents"].as_array().unwrap();
    let busy = row("busy");
    assert!(
        agents
            .iter()
            .any(|agent| agent["id"] == busy["address"] && agent["type"] == "managed")
            && agents.iter().all(|agent| agent["type"] != "guest"),
        "the new run must use its plugin as a managed agent: {listed}"
    );
    assert_eq!(busy["tools_state"], "available", "{busy}");
    let root = private_root("busy");
    assert_eq!(
        std::fs::read(root.join(".agents/plugins/facaderun/mcp_config.json")).unwrap(),
        private_relay,
    );
    let discovery: Value =
        serde_json::from_slice(&std::fs::read(root.join(".agents/plugins.json")).unwrap()).unwrap();
    assert_eq!(discovery, json!({"exclude": ["facade"]}));
    let inspected = wire.call("agent.inspect", json!({ "target": "busy" }));
    let notes = inspected["result"]["launch_notes"].as_array().unwrap();
    let [Value::String(warning)] = notes.as_slice() else {
        panic!("{notes:?}");
    };
    assert!(
        warning.starts_with("Antigravity skipped the facade plugin at ")
            && warning.ends_with(
                " for this run because Facade Framework's own plugin provides the tools. The \
                 existing plugin was left unchanged."
            ),
        "{warning}"
    );
    home.run_facade_ok(&["stop", "busy"]);
    assert!(
        wait_until(secs(10), || !root.exists()),
        "the run's private plugin goes with the run"
    );
    for (name, text) in OTHER_PLUGIN {
        assert_eq!(
            std::fs::read_to_string(plugin.join(name)).unwrap(),
            text,
            "{name}"
        );
    }

    // A plugin of the person's own in that folder stays too, and the run still has its tools.
    std::fs::remove_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("plugin.json"), r#"{"name":"mine"}"#).unwrap();
    start("carol");
    assert!(
        wait_until(secs(15), || row("carol")["tools_state"] == "available"),
        "{}",
        row("carol")
    );
    assert!(private_root("carol").join(".agents/plugins.json").is_file());
    assert_eq!(
        std::fs::read_to_string(plugin.join("plugin.json")).unwrap(),
        r#"{"name":"mine"}"#
    );
    assert_eq!(
        std::fs::read_dir(&plugin).unwrap().count(),
        1,
        "nothing written beside it"
    );
}

/// An Antigravity run's first turn has Facade Framework's tools. Keys the person types in an attached
/// terminal while the start's panel is open, which shows them ready five seconds late, wait until
/// that is done, then go in.
#[test]
fn keys_typed_while_an_antigravity_start_readies_its_tools_wait_for_it() {
    let home = TestHome::new("agyhold");
    let programs = home.project.parent().unwrap().join("programs");
    std::fs::create_dir_all(&programs).unwrap();
    install_program(&programs, "agy", &test_binaries().fakecli);
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        programs.display(),
        home.path_with_test_programs()
    );
    let mut command = home.facade_in_an_empty_home();
    command
        .env("PATH", &path)
        .env("FAKECLI_LOOK", "agy")
        .env("FAKECLI_PANEL_DELAY_MS", "5000");
    let started = command
        .args(["start", "-d", "--name", "ada", "agy"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", stderr(&started));
    let term = TestTerminal::spawn(
        home.command(&test_binaries().facade)
            .args(["attach", "ada"]),
        80,
        24,
    );
    // A key before the panel opens would take over from the start instead.
    assert!(
        term.wait_for(LOADED_TIMEOUT, |text| text.contains("MCP Servers")),
        "{}",
        term.text()
    );
    term.send(b"hello\r");
    assert!(
        wait_until(secs(30), || home
            .submitted_messages()
            .iter()
            .any(|message| message == "hello")),
        "{:?}",
        home.submitted_messages()
    );
    let messages = home.submitted_messages();
    assert_eq!(
        messages.first().map(String::as_str),
        Some("/mcp"),
        "the start went first: {messages:?}"
    );
    assert!(
        !messages
            .iter()
            .any(|message| message == "turn without Facade Framework's server"),
        "the first turn had the tools: {messages:?}"
    );
    assert!(
        wait_until(
            secs(10),
            || home.agent_from_watch("ada").unwrap()["tools_state"] == "available"
        ),
        "{}",
        home.agent_from_watch("ada").unwrap()
    );
}

/// A slow host's split and whole OSC replies are still Shell's input while the composer starts.
#[cfg(unix)]
#[test]
fn late_host_colors_do_not_take_over_antigravity_startup() {
    let home = TestHome::new("agy-late-colors");
    let programs = home.folder().join("programs");
    install_program(&programs, "agy", &test_binaries().fakecli);
    let path = format!("{}{PATH_SEPARATOR}{}", programs.display(), home.test_path());
    let gate = home.folder().join("composer");
    let keys = home.folder().join("keys");
    let mut command = home.facade_in_an_empty_home();
    command
        .args(["start", "--name", "ada", "agy"])
        .env("PATH", path)
        .env("FAKECLI_LOOK", "agy")
        .env("FAKECLI_COMPOSER_GATE", &gate)
        .env("FAKECLI_KEYS", &keys);
    let mut term = TestTerminal::spawn_silent(&mut command, 100, 30);
    assert!(term.wait_for_bytes(0, b"\x1b]4;15;?\x1b\\", LOADED_TIMEOUT));
    term.send(b"\x1b]10;rgb:bad-value\x07\x1b]11;rgb:12/");
    // The relay waits for a composer, and for any input that is really a human key.
    assert!(
        term.wait_for(LOADED_TIMEOUT, |text| text.contains("Starting up")),
        "{}",
        term.text()
    );
    term.send(b"34/56\x1b\\\x1b]12;rgb:ff/ff/ff\x07");
    std::fs::write(gate, "").unwrap();
    assert!(
        wait_until(LOADED_TIMEOUT, || home
            .agent_from_watch("ada")
            .is_some_and(|agent| agent["tools_state"] == "available")),
        "{}\n{:?}",
        term.text(),
        std::fs::read(&keys),
    );
    term.send(b"first-");
    term.send(b"\x1b]4;3;rgb:2/3/4\x07second\r");
    assert!(wait_until(LOADED_TIMEOUT, || home
        .submitted_messages()
        .iter()
        .any(|line| line == "first-second")));
    term.send(b"\x1d");
    assert!(
        term.wait_exit(secs(10))
            .is_some_and(|status| status.success())
    );
    let input = std::fs::read(keys).unwrap();
    assert!(!input.contains(&b']'), "guest input: {input:?}");
    assert!(input.ends_with(b"first-second\r"), "guest input: {input:?}");
    let turns = home.submitted_messages();
    assert_eq!(
        turns.iter().filter(|line| *line == "first-second").count(),
        1,
        "{turns:?}"
    );
    assert!(
        !turns
            .iter()
            .any(|line| line == "turn without Facade Framework's server"),
        "{turns:?}"
    );
}

/// Keys a person types while Antigravity's composer starts reach it once, before its tools connect.
/// Grok Build's start, whose box takes nothing until it is ready, is in the providers tests.
#[test]
fn first_human_keys_reach_antigravity_while_the_composer_starts() {
    let cli = "agy";
    let home = TestHome::new(&format!("first-key-{cli}"));
    let programs = home.folder().join("programs");
    install_program(&programs, cli, &test_binaries().fakecli);
    let path = format!("{}{PATH_SEPARATOR}{}", programs.display(), home.test_path());
    let gate = home.folder().join("composer");
    let keys = home.folder().join("keys");
    let mut command = home.facade_in_an_empty_home();
    command
        .args(["start", "--name", "ada", cli])
        .env("PATH", path)
        .env("FAKECLI_LOOK", cli)
        .env("FAKECLI_COMPOSER_GATE", &gate)
        .env("FAKECLI_MCP_DELAY_MS", "60000")
        .env("FAKECLI_KEYS", &keys);
    let mut term = TestTerminal::spawn(&mut command, 100, 30);
    assert!(
        term.wait_for(LOADED_TIMEOUT, |text| text.contains("Starting up")),
        "{}",
        term.text()
    );
    // MSG-38. A complete startup frame with no dialog does not block human keys.
    assert_eq!(home.inspect_agent("ada")["input"]["state"], "usable");
    term.send(b"first-");
    term.send(b"second\r");
    assert!(
        wait_until(secs(10), || home
            .submitted_messages()
            .iter()
            .any(|line| line == "first-second")),
        "{:?}\n{}",
        std::fs::read(&keys),
        home.daemon_log(),
    );
    std::fs::write(gate, "").unwrap();
    assert!(wait_until(
        LOADED_TIMEOUT,
        || home.inspect_agent("ada")["input"]["state"] == "usable"
    ));
    term.send(b"\x1d");
    assert!(
        term.wait_exit(secs(10))
            .is_some_and(|status| status.success())
    );
    assert_eq!(std::fs::read(keys).unwrap(), b"first-second\r");
}

/// A start prompt to Antigravity goes once its start readied its tools, through a panel that shows
/// them ready two seconds late, so that the prompt's turn has them.
#[test]
fn a_start_prompt_to_antigravity_goes_once_its_tools_are_ready() {
    let home = TestHome::new("agyprompt");
    let programs = home.project.parent().unwrap().join("programs");
    std::fs::create_dir_all(&programs).unwrap();
    install_program(&programs, "agy", &test_binaries().fakecli);
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        programs.display(),
        home.path_with_test_programs()
    );
    let started = home.start_with_prompt(
        "ada",
        "agy",
        "say hi",
        &[
            ("PATH", &path),
            ("FAKECLI_LOOK", "agy"),
            ("FAKECLI_PANEL_DELAY_MS", "2000"),
        ],
    );
    assert!(started["result"].is_object(), "{started}");
    let prompt = "📨 Message m1 from command line\nsay hi";
    assert!(
        wait_until(secs(30), || home
            .submitted_messages()
            .iter()
            .any(|message| message == prompt)),
        "{:?}",
        home.submitted_messages()
    );
    let messages = home.submitted_messages();
    assert_eq!(
        messages.first().map(String::as_str),
        Some("/mcp"),
        "the start readied the tools first: {messages:?}"
    );
    assert!(
        !messages
            .iter()
            .any(|message| message == "turn without Facade Framework's server"),
        "the prompt's turn had the tools: {messages:?}"
    );
}

/// Runs `facade hook <hook> <cli>` as the CLI's hook would, with `input` on standard input and the
/// variables `env`, and returns what it printed.
fn run_hook(home: &TestHome, hook: &str, cli: &str, input: &str, env: &[(&str, &str)]) -> String {
    let mut command = home.command(&test_binaries().facade);
    command
        .args(["hook", hook, cli])
        .env_remove("MUSE_SESSION_ID")
        .envs(env.iter().copied());
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The hook that gives the model of a CLI that shows it no server's instructions those its run's
/// start wrote in the run's folder: Muse Code's to the session the run starts, and, in a run that an
/// earlier version started, Antigravity's to each invocation. An existing run's old skill stays out of the hook output.
#[test]
fn the_instructions_hook_gives_the_run_s_own_session_its_agent_s_instructions() {
    let home = TestHome::new("instructionshook");
    let starts =
        |session: &str| format!(r#"{{"hook_event_name":"SessionStart","session_id":"{session}"}}"#);
    let run = [("FACADE_AGENT", "a3"), ("MUSE_SESSION_ID", "s1")];
    assert_eq!(
        run_hook(&home, "instructions", "muse", &starts("s1"), &run),
        "",
        "no files of the run's"
    );
    // The run's folder, as its start wrote it.
    let folder = home.path.join("framework/runs/a3/5a1f00d1c0ffee00");
    std::fs::create_dir_all(folder.join("skills/facade")).unwrap();
    let instructions = "You are Facade Code Framework agent a3, as your run began.";
    std::fs::write(folder.join("instructions.md"), instructions).unwrap();
    std::fs::write(
        folder.join("skills/facade/SKILL.md"),
        "The old Facade Code Framework skill.",
    )
    .unwrap();
    let given: Value = serde_json::from_str(&run_hook(
        &home,
        "instructions",
        "muse",
        &starts("s1"),
        &run,
    ))
    .unwrap();
    assert_eq!(
        given["hookSpecificOutput"]["hookEventName"], "SessionStart",
        "{given}"
    );
    assert_eq!(
        given["hookSpecificOutput"]["additionalContext"], instructions,
        "the run's instructions"
    );
    for (input, env) in [
        (starts("s2"), &run[..]),
        (starts("s1"), &run[1..]),
        (
            r#"{"hook_event_name":"Stop","session_id":"s1"}"#.to_string(),
            &run[..],
        ),
        ("{not json".to_string(), &run[..]),
    ] {
        assert_eq!(
            run_hook(&home, "instructions", "muse", &input, env),
            "",
            "{input} {env:?}"
        );
    }
    let given: Value =
        serde_json::from_str(&run_hook(&home, "instructions", "agy", "{}", &run[..1])).unwrap();
    assert_eq!(
        given["injectSteps"][0]["ephemeralMessage"], instructions,
        "the instructions alone"
    );
    assert_eq!(run_hook(&home, "instructions", "agy", "{}", &[]), "{}");
}

/// START-5, START-17: one hook at a Muse Code session's start both reports the run's own session and
/// gives the model the run's instructions. For another session, such as a subagent's, it does
/// neither, and without `--instructions` it only reports.
#[test]
fn start_5_the_session_hook_of_a_muse_code_run_also_gives_its_instructions() {
    let home = TestHome::new("starthook");
    let folder = home.path.join("framework/runs/a3/5a1f00d1c0ffee00");
    std::fs::create_dir_all(&folder).unwrap();
    let instructions = "You are Facade agent a3.";
    std::fs::write(folder.join("instructions.md"), instructions).unwrap();
    let file = folder.join("session");
    let own = "86da4482-2bae-4a45-b193-a5664c19826a";
    let run = |session: &str, instructs: &[&str]| {
        std::fs::write(&file, "").unwrap();
        let mut hook = home
            .command(&test_binaries().facade)
            .args(["hook", "session-start"])
            .arg(&file)
            .args(["--cli", "muse"])
            .args(instructs)
            .env("FACADE_AGENT", "a3")
            .env("MUSE_SESSION_ID", own)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input = json!({ "hook_event_name": "SessionStart", "session_id": session });
        write!(hook.stdin.take().unwrap(), "{input}").unwrap();
        let output = hook.wait_with_output().unwrap();
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        let saved = std::fs::read_to_string(&file).unwrap();
        (String::from_utf8(output.stdout).unwrap(), saved)
    };
    let (printed, saved) = run(own, &["--instructions"]);
    let given: Value = serde_json::from_str(&printed).unwrap();
    assert_eq!(
        given["hookSpecificOutput"]["additionalContext"],
        instructions
    );
    assert!(saved.contains(own), "{saved}");
    let (printed, saved) = run(own, &[]);
    assert_eq!(printed, "");
    assert!(saved.contains(own), "{saved}");
    let another = "96da4482-2bae-4a45-b193-a5664c19826b";
    assert_eq!(
        run(another, &["--instructions"]),
        (String::new(), String::new())
    );
}

/// The instructions a Muse Code run takes from its hook, and an Antigravity run from its plugin's
/// rules, say where the run's agent works, as facade-mcp's instructions say it to the other CLIs:
/// its folder, machine, creator and the reach of its YOLO setting.
#[test]
fn a_run_s_own_instructions_say_where_its_agent_works() {
    let home = TestHome::new("instructionsplace");
    let programs = home.project.parent().unwrap().join("programs");
    std::fs::create_dir_all(&programs).unwrap();
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        programs.display(),
        home.path_with_test_programs()
    );
    let starts = r#"{"hook_event_name":"SessionStart","session_id":"s1"}"#;
    for cli in ["muse", "agy"] {
        install_program(&programs, cli, &test_binaries().fakecli);
        let mut command = home.facade_in_an_empty_home();
        match cli {
            "agy" => command.env("FAKECLI_LOOK", "agy"),
            _ => command.env(
                "FAKECLI_MCP",
                home.path
                    .join("framework")
                    .join("bin")
                    .join(program_name("facade-mcp")),
            ),
        };
        let started = command
            .env("PATH", &path)
            .args(["start", "-d", "--name", cli, cli])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(started.status.success(), "{cli}: {}", stderr(&started));
        let record = home.agent_from_watch(cli).expect("the agent is listed");
        let id = record["reference"]["agent_id"].as_str().unwrap();
        let address = record["address"].as_str().unwrap();
        let (_, machine) = address.split_once('@').expect("a complete address");
        let run = [("FACADE_AGENT", id), ("MUSE_SESSION_ID", "s1")];
        let told = if cli == "muse" {
            let printed = run_hook(&home, "instructions", cli, starts, &run);
            let given: Value = serde_json::from_str(&printed).unwrap();
            given["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .unwrap()
                .to_owned()
        } else {
            let runs = home.path.join("framework/runs").join(id);
            let folder = std::fs::read_dir(runs).unwrap().next().unwrap().unwrap();
            let rules = "agy-plugin/.agents/plugins/facade/rules/AGENTS.md";
            std::fs::read_to_string(folder.path().join(rules)).unwrap()
        };
        assert_eq!(
            told.lines().last().unwrap(),
            format!(
                "YOLO is on: you can reach agents on all reachable machines. Your address is \
                 {address}. You were started from the command line in {} on {machine}.",
                record["cwd"].as_str().unwrap(),
            ),
            "{cli}: {told}",
        );
    }
}

/// The hook that approves Facade Framework's own tools where Muse Code would ask the person: a call of a tool
/// of Facade Framework's server, with or without the run's variables, which Muse Code passes to no hook. Any
/// other tool is left to Muse Code.
#[test]
fn the_approve_hook_approves_facade_s_own_tools_alone() {
    let home = TestHome::new("approvehook");
    let asks = |tool: &str| {
        format!(
            r#"{{"hook_event_name":"PermissionRequest","session_id":"s1","tool_name":"{tool}","tool_input":{{}}}}"#
        )
    };
    let run = [("FACADE_AGENT", "a3")];
    let allowed = json!({
        "hookSpecificOutput": {
            "hookEventName": "PermissionRequest", "decision": { "behavior": "allow" },
        },
    });
    for env in [&run[..], &[][..]] {
        let given: Value = serde_json::from_str(&run_hook(
            &home,
            "approve",
            "muse",
            &asks("mcp__facade__send_message"),
            env,
        ))
        .unwrap();
        assert_eq!(given, allowed, "{env:?}");
    }
    for (input, env) in [
        (asks("mcp__other__send_message"), &run[..]),
        (asks("shell"), &run[..]),
        (
            asks("mcp__facade__send_message").replace("PermissionRequest", "PreToolUse"),
            &run[..],
        ),
        ("{not json".to_string(), &[][..]),
    ] {
        assert_eq!(
            run_hook(&home, "approve", "muse", &input, env),
            "",
            "{input} {env:?}"
        );
    }
}

/// A daemon that replaces another finds the tools there again: the CLI's server connects to it at
/// once.
#[test]
fn a_daemon_that_replaces_another_finds_the_tools_there_again() {
    let home = TestHome::new("mcpreconnect");
    let agent = home.start_named_fake("ada", &[]);
    let started = std::time::Instant::now();
    let mut polls = Vec::new();
    let tools = |home: &TestHome, polls: &mut Vec<Value>, phase: &str| {
        let begin = reconnect_time(started);
        let record = home.agent_record(&agent.id).unwrap();
        let state = record["tools_state"].clone();
        polls.push(json!({ "phase": phase, "begin": begin,
            "end": reconnect_time(started), "record": record }));
        state
    };
    assert!(
        wait_until(secs(10), || tools(&home, &mut polls, "initial")
            == "available"),
        "{}",
        tools(&home, &mut polls, "initial failure value")
    );
    // This read precedes the kill; it is not the kill instant or proof of what recovery reads.
    let before_kill = reconnect_state(&home, &agent, started);
    let kill_begin = reconnect_time(started);
    let old = home.kill_daemon();
    let kill_end = reconnect_time(started);
    let replacement_begin = reconnect_time(started);
    let replacement = home
        .wait_for_daemon_after(old.clone(), secs(30))
        .expect("a replacement daemon");
    let replacement_end = reconnect_time(started);
    let available = wait_until(secs(10), || {
        tools(&home, &mut polls, "replacement") == "available"
    });
    if !available {
        // Freeze the original assertion's extra tools() read before any late diagnostic reads.
        let failure = format!("{}", tools(&home, &mut polls, "original failure value"));
        let diagnostic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            reconnect_diagnostics(
                &home,
                &agent,
                started,
                json!({
                    "agent_id": agent.id, "agent_pid": agent.pid, "polls": polls,
                    "before_kill": before_kill,
                    "kill": { "begin": kill_begin, "end": kill_end, "returned_old_pid": old.pid },
                    "replacement": { "begin": replacement_begin, "end": replacement_end,
                        "hello_returned_new_pid": replacement.pid },
                    "original_failure": failure,
                    "limits": "pre-kill sampling window, not kill instant or recovery input; sampling affects scheduling; late inspect is current public state",
                }),
            );
        }));
        if diagnostic.is_err() {
            let _ = writeln!(
                std::io::stderr(),
                "MCP reconnect diagnostics unavailable: diagnostic panicked"
            );
        }
        assert!(available, "{failure}");
    }
}

/// UTC epoch and monotonic times share the case's origin, without a clock/hash dependency.
fn reconnect_time(started: std::time::Instant) -> Value {
    let utc = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(time) => json!(time.as_nanos().to_string()),
        Err(error) => json!({ "unavailable": error.to_string() }),
    };
    json!({ "utc_unix_ns": utc, "monotonic_elapsed_ns": started.elapsed().as_nanos().to_string() })
}

/// One open and one read of this agent's state, with metadata from that same handle. No default facts.
fn reconnect_state(home: &TestHome, agent: &TestAgent, started: std::time::Instant) -> Value {
    let begin = reconnect_time(started);
    let file = home
        .path
        .join("framework/screens")
        .join(&agent.id)
        .join("state");
    let mut raw = Vec::new();
    let mut metadata = json!({ "unavailable": "state was not opened" });
    let error = match std::fs::File::open(&file) {
        Ok(mut handle) => {
            metadata = match handle.metadata() {
                Ok(metadata) => {
                    json!({ "len": metadata.len(), "handle_metadata": format!("{metadata:?}") })
                }
                Err(error) => json!({ "unavailable": error.to_string() }),
            };
            std::io::Read::read_to_end(&mut handle, &mut raw)
                .err()
                .map(|error| error.to_string())
        }
        Err(error) => Some(error.to_string()),
    };
    json!({ "file": file, "begin": begin, "end": reconnect_time(started),
        "metadata": metadata, "len": raw.len(), "raw_bytes": raw, "unavailable": error })
}

/// Only the reconnect case's second failed wait calls this; its original assertion still decides failure.
fn reconnect_diagnostics(
    home: &TestHome,
    agent: &TestAgent,
    started: std::time::Instant,
    mut evidence: Value,
) {
    evidence["diagnostic_begin"] = reconnect_time(started);
    let deadline = std::time::Instant::now() + secs(2);
    evidence["public"] = json!({ "hello": { "unavailable": "not connected" },
        "inspect": { "unavailable": "no successful diagnostic hello" } });
    if let Some(mut wire) = DaemonTestClient::try_open(home) {
        for (label, method, params) in [
            (
                "hello",
                "hello",
                json!({ "api_versions": DAEMON_API_VERSIONS, "build": "test", "kind": "terminal" }),
            ),
            (
                "inspect",
                "call",
                json!({ "op": "agent.inspect", "args": { "agent": agent.id } }),
            ),
        ] {
            let begin = reconnect_time(started);
            let response = if std::time::Instant::now() < deadline {
                wire.try_send(method, params).and_then(|id| {
                    wire.wait_for_response(
                        id,
                        deadline.saturating_duration_since(std::time::Instant::now()),
                    )
                })
            } else {
                None
            };
            let answered = response
                .as_ref()
                .is_some_and(|response| response.get("result").is_some());
            evidence["public"][label] = json!({ "begin": begin, "end": reconnect_time(started),
                "response": response.unwrap_or_else(|| json!({ "unavailable": "send failed or shared 2s response deadline expired" })) });
            if label == "hello" && !answered {
                break;
            }
        }
    }
    evidence["after_failure"] = reconnect_state(home, agent, started);
    for (label, file) in [
        ("daemon.log", home.path.join("framework/logs/daemon.log")),
        ("keeper.log", home.path.join("framework/logs/keeper.log")),
        ("fake.log", home.fake_log.clone()),
    ] {
        let begin = reconnect_time(started);
        evidence["logs"][label] = match std::fs::read_to_string(&file) {
            Ok(text) => {
                json!({ "file": file, "begin": begin, "end": reconnect_time(started), "text": text })
            }
            Err(error) => {
                json!({ "file": file, "begin": begin, "end": reconnect_time(started), "unavailable": error.to_string() })
            }
        };
    }
    evidence["diagnostic_end"] = reconnect_time(started);
    // TestHome::drop removes folder(), so its unique sibling survives without KEEP or other cases' data.
    let package = home.folder().with_file_name(format!(
        "{}-reconnect-diagnostics",
        home.folder().file_name().unwrap().to_string_lossy()
    ));
    evidence["package"] = json!(package);
    let output = format!("{evidence:#}");
    let write = std::fs::create_dir(&package)
        .and_then(|()| std::fs::write(package.join("diagnostics.json"), &output));
    if let Err(error) = write {
        let _ = writeln!(
            std::io::stderr(),
            "MCP reconnect diagnostic package unavailable: {error}"
        );
    }
    let _ = writeln!(
        std::io::stderr(),
        "MCP reconnect failure diagnostics:\n{output}"
    );
}

/// A start from facade-mcp gets its agent's environment, read from that agent's CLI, whatever the
/// CLI gives its MCP server: here nothing but FACADE_HOME and FACADE_AGENT. A creator whose
/// environment cannot be read starts nothing.
#[test]
fn mcp_8_an_agent_started_through_facade_mcp_gets_its_creator_s_environment() {
    let home = TestHome::new("mcpenv");
    let launches = home.folder().join("launches");
    let agent = home.start_named_fake(
        "boss",
        &[
            ("FAKECLI_NAME", "named by the boss"),
            ("FAKECLI_STARTS", launches.to_str().unwrap()),
        ],
    );
    let mut boss = McpTestClient::open_stripped(&home, &agent.id);
    let requested = home.folder().join("requested-folder");
    std::fs::create_dir(&requested).unwrap();
    let cwd = facade_base::files::real_path(&requested).unwrap();
    let start = |name: &str| json!({ "name": name, "cli": "fake", "folder": cwd });
    let started = boss.call("start_agent", start("helper"));
    assert_eq!(started["status"], "success", "{started}");
    let address = started["data"]["id"].as_str().expect("the child address");
    assert!(
        wait_until(secs(30), || home
            .screen(address)
            .contains("named by the boss (Facade Framework test CLI)")),
        "{}",
        home.screen(address)
    );
    let child = home.inspect_agent(address)["agent"].clone();
    let parent = home.inspect_agent(&agent.address)["agent"]["reference"].clone();
    assert_eq!(child["address"], address, "{child}");
    assert_eq!(child["name"], "helper", "{child}");
    assert_eq!(child["type"], "managed", "{child}");
    assert_eq!(child["cli"], "fake", "{child}");
    assert_eq!(child["cwd"], json!(cwd), "{child}");
    assert_eq!(started["data"]["folder"], child["cwd"], "{started}");
    assert_eq!(
        started["data"]["machine_id"], parent["machine_id"],
        "{started}"
    );
    assert_eq!(child["creator"], parent, "{child}");
    assert_eq!(home.agents().len(), 2);
    let child_pid = child["pid"].as_i64().unwrap() as i32;
    assert!(alive(&process_identity(child_pid)), "{child}");
    #[cfg(target_os = "linux")]
    assert_eq!(
        std::fs::read_link(format!("/proc/{child_pid}/cwd")).unwrap(),
        cwd
    );
    let expected_launches = format!("{}\n{child_pid}\n", agent.pid);
    assert_eq!(
        std::fs::read_to_string(&launches).unwrap(),
        expected_launches
    );
    home.run_facade_ok(&["stop", "boss"]);
    home.wait_for_agent_end("boss");
    let ended = boss.call("start_agent", start("late"));
    assert_eq!(ended["status"], "failure", "{ended}");
    assert_eq!(ended["reason"], "unavailable", "{ended}");
    assert!(
        ended["message"].as_str().unwrap().contains("run has ended"),
        "{ended}"
    );
    assert!(
        home.agent_from_watch("late").is_none(),
        "nothing more started"
    );
    assert_eq!(
        std::fs::read_to_string(&launches).unwrap(),
        expected_launches
    );
}

/// Writes `text` to the file `name` of the test's home folder, a path with `/` between its parts.
fn write(test: &TestHome, name: &str, text: &str) {
    let file = name
        .split('/')
        .fold(test.user_home(), |path, part| path.join(part));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

/// Configures, as the person would, a `facade` server that runs `facade-mcp` in `cli`'s own
/// settings, where `cli` reads them in the test's home: the line a person adds to connect a CLI of
/// their own to Facade Framework.
fn own_facade_line(test: &TestHome, cli: &str) {
    let server = json!({ "mcpServers": { "facade": { "command": "facade-mcp", "args": [] } } });
    match cli {
        "claude" => write(test, ".claude/.claude.json", &server.to_string()),
        "codex" => write(
            test,
            ".codex/config.toml",
            "[mcp_servers.facade]\ncommand = \"facade-mcp\"\n",
        ),
        "opencode" => write(
            test,
            ".config/opencode/opencode.json",
            &json!({ "mcp": { "facade": { "type": "local", "command": ["facade-mcp"] } } })
                .to_string(),
        ),
        "pi" => write(test, ".pi/agent/mcp.json", &server.to_string()),
        "muse" => write(test, ".config/muse/settings.json", &server.to_string()),
        "agy" => write(
            test,
            ".gemini/antigravity-cli/settings.json",
            &server.to_string(),
        ),
        "devin" => write(test, ".config/devin/mcp_config.json", &server.to_string()),
        "grok" => write(test, ".cursor/mcp.json", &server.to_string()),
        "kiro-cli" => write(test, ".kiro/settings/mcp.json", &server.to_string()),
        "qoder" => write(test, ".qoder/settings.json", &server.to_string()),
        "omp" => write(test, ".omp/agent/mcp.json", &server.to_string()),
        other => panic!("say where {other} reads its MCP servers"),
    }
}

/// A run Facade Framework starts beside a `facade-mcp` line the person configured themselves gets Facade Framework's
/// tools on each built-in CLI. Each run is the test CLI under its CLI's name.
#[test]
fn a_run_beside_the_person_s_own_facade_line_gets_facade_s_tools() {
    for cli in [
        "claude", "codex", "opencode", "pi", "muse", "agy", "devin", "grok", "kiro-cli", "qoder",
        "omp",
    ] {
        let test = TestHome::new(&format!("beside-{cli}"));
        own_facade_line(&test, cli);
        let programs = test.path.parent().unwrap().join("programs");
        std::fs::create_dir_all(&programs).unwrap();
        install_program(&programs, cli, &test_binaries().fakecli);
        let started = test
            .command(&test_binaries().facade)
            .env(
                "PATH",
                format!(
                    "{}{PATH_SEPARATOR}{}",
                    programs.display(),
                    test.path_with_test_programs()
                ),
            )
            .args(["start", "-d", "--name", "beside", cli])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(started.status.success(), "{cli}: {}", stderr(&started));
        let id = started_id(&stdout(&started));
        let run = test.agent_record(&id).expect("the run is listed");
        let given = matches!(
            run["tools_state"].as_str(),
            Some("connecting" | "available" | "unavailable")
        ) && run["tools_reason"] != "not_given";
        assert!(
            given,
            "{cli}'s run was not given the tools: {run}\n{}",
            test.daemon_log()
        );
        assert!(
            has_no_facade_skill(&test, cli, &run),
            "{cli}'s run was given Facade Framework's old skill: {run}"
        );
    }
}

/// Detects the old skill where each CLI used to get it.
fn has_no_facade_skill(test: &TestHome, cli: &str, run: &Value) -> bool {
    let runs = test
        .path
        .join("framework/runs")
        .join(run["reference"]["agent_id"].as_str().unwrap());
    let folder: PathBuf = std::fs::read_dir(&runs)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.is_dir())
        .expect("the run's folder");
    let command = command_line_of(run["pid"].as_i64().unwrap() as i32);
    // On Windows with the scripts of its encoded PowerShell hooks, each word quoted `'…'`.
    #[cfg(windows)]
    let command = {
        let scripts: Vec<String> = command
            .match_indices("powershell.exe ")
            .filter_map(|(at, _)| powershell_script(&command[at..]))
            .collect();
        format!("{command} {}", scripts.join(" ")).replace('\'', "")
    };
    let skill = "skills/facade/SKILL.md";
    match cli {
        "claude" => {
            !command.contains("--plugin-dir") && !folder.join("plugin").join(skill).exists()
        }
        "codex" => !command.contains("--skill") && !folder.join(skill).exists(),
        "muse" | "opencode" | "pi" | "kiro-cli" => !folder.join(skill).exists(),
        "devin" | "qoder" => !command.contains("--skill") && !folder.join(skill).exists(),
        "grok" => !command.contains("--plugin-dir") && !folder.join(skill).exists(),
        "omp" => !folder.join("omp-facade").join(skill).exists(),
        "agy" => !test
            .project
            .join(".agents/plugins/facade")
            .join(skill)
            .exists(),
        other => panic!("say where {other}'s run takes Facade Framework's skill"),
    }
}
