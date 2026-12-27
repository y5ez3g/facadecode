//! Daemon takeovers preserve the keeper, running agents and their screens.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use facade_scenarios::builds::*;
use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

/// The command line of process `pid`.
fn command_of(pid: i32) -> String {
    command_line_of(pid)
}

/// Process `pid`'s state on Windows: `R` while it runs, nothing once it is gone.
#[cfg(windows)]
fn process_state(pid: i32) -> String {
    // Windows keeps no zombies: a process runs, or it is gone.
    if alive(&process_identity(pid)) {
        "R".to_string()
    } else {
        String::new()
    }
}

/// What `ps` shows of process `pid`'s state, nothing once it is gone.
#[cfg(unix)]
fn process_state(pid: i32) -> String {
    let ps = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&ps.stdout).trim().to_string()
}

/// Whether process `pid` ended and its parent has not reaped it.
fn zombie(pid: i32) -> bool {
    process_state(pid).starts_with('Z')
}

/// Whether process `pid` is gone, reaped.
fn gone(pid: i32) -> bool {
    process_state(pid).is_empty()
}

/// A terminal client observes and acknowledges live replacement before reattaching to the same CLI.
#[test]
fn dapi_42_closing_notification_names_the_live_replacement_and_acknowledgement_releases_the_stream()
{
    let home = TestHome::new("raw-closing");
    home.start_facade_with(&[]);
    let before = home
        .hello_result()
        .expect("the launched Daemon answers hello");
    assert_eq!(before["api_version"], 1);
    let keeper_before = keeper(&home);
    let running = home.start_fake("survivor");
    let reference = home.inspect_agent(&running.address)["agent"]["reference"].clone();
    let mut prior = ManualReadClient::open(&home);
    let args = json!({ "topic": "attach", "args": { "target": reference } });
    prior.send(1, "watch", args.clone());
    let snapshot = prior
        .read_frame()
        .unwrap()
        .expect("the old Attach snapshot");
    assert_eq!(snapshot["id"], 1, "{snapshot}");
    assert_eq!(
        snapshot["result"]["snapshot"]["reference"], reference,
        "{snapshot}"
    );

    let replacement = newer();
    let program = program_of_build(&home, &replacement);
    let takeover = home
        .command(&program)
        .args(["daemon", "--takeover"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let closing = loop {
        let frame = prior
            .read_frame()
            .unwrap()
            .expect("closing before the old stream exits");
        assert!(frame.get("id").is_none(), "{frame}");
        if frame["method"] == "closing" {
            break frame;
        }
        assert_eq!(frame["method"], "changed", "{frame}");
    };
    assert_eq!(closing["jsonrpc"], "2.0", "{closing}");
    assert_eq!(
        closing["params"],
        json!({ "build": replacement }),
        "{closing}"
    );
    let ack = json!({ "jsonrpc": "2.0", "method": "closing", "params": {} });
    std::io::Write::write_all(&mut prior.writer, format!("{ack}\n").as_bytes()).unwrap();
    while let Some(frame) = prior
        .read_frame()
        .expect("the old connection closes cleanly")
    {
        assert!(
            frame.get("id").is_none() && frame["method"] == "changed",
            "{frame}"
        );
    }
    let report = takeover.wait_with_output().unwrap();
    assert!(
        report.status.success(),
        "{}\n{}",
        stdout(&report),
        stderr(&report)
    );
    let after = home.hello_result().expect("the replacement answers hello");
    assert_eq!(after["api_version"], 1);
    assert_eq!(after["build"], replacement);
    assert_eq!(after["machine_id"], before["machine_id"]);
    assert_ne!(after["pid"], before["pid"]);
    assert_eq!(keeper(&home), keeper_before);
    let mut fresh = ManualReadClient::open(&home);
    fresh.send(2, "watch", args);
    let snapshot = fresh
        .read_frame()
        .unwrap()
        .expect("the new Attach snapshot");
    assert_eq!(snapshot["id"], 2, "{snapshot}");
    assert_eq!(
        snapshot["result"]["snapshot"]["reference"], reference,
        "{snapshot}"
    );
    assert_eq!(
        snapshot["result"]["snapshot"]["process"], "running",
        "{snapshot}"
    );
    assert_eq!(
        home.inspect_agent(&running.address)["agent"]["pid"],
        running.pid
    );
    assert!(alive(&running.process));
}

/// An IDE reconnects after a v1 takeover and finds its running agent under the same reference.
#[test]
fn an_editor_refinds_its_running_agent_after_v1_takeover() {
    let home = TestHome::new("windowupgrade");
    home.start_facade_with(&[]);
    let mut editor = DaemonTestClient::open(&home);
    let hello = editor.hello("ide", DAEMON_API_VERSIONS, json!({}));
    assert_eq!(hello["result"]["api_version"], 1, "{hello}");
    assert!(
        hello["result"]["ops"]
            .as_array()
            .is_some_and(|ops| ops.contains(&json!("agent.start"))
                && !ops.contains(&json!("daemon.upgrade"))),
        "{hello}"
    );
    let started = editor.call_ok(
        "agent.start",
        json!({
            "cli": "fake", "name": "kept", "folder": home.project,
            "size": { "cols": 80, "rows": 24 },
            "env": { "PATH": home.path_with_test_programs() },
        }),
    );
    let before = &started["agent"];
    let reference = &before["reference"];
    assert_eq!(reference["machine_id"], hello["result"]["machine_id"]);
    let process = process_identity(before["pid"].as_i64().expect("the agent has a PID") as i32);
    home.run_facade_ok(&[
        "type",
        before["address"].as_str().unwrap(),
        "BEFORE-UPGRADE",
    ]);
    let mut screen = Value::Null;
    assert!(
        wait_until(secs(10), || {
            screen = editor.call_ok("agent.screen", json!({ "target": reference }))["text"].clone();
            screen
                .as_str()
                .is_some_and(|text| text.contains("BEFORE-UPGRADE"))
        }),
        "{screen}"
    );
    drop(editor);

    let program = program_of_build(&home, &newer());
    let listed = home
        .command(&program)
        .args(["list", "--local"])
        .output()
        .unwrap();
    assert!(listed.status.success(), "{}", stderr(&listed));
    let mut editor = DaemonTestClient::open(&home);
    let upgraded = editor.hello("ide", DAEMON_API_VERSIONS, json!({}));
    assert_eq!(upgraded["result"]["api_version"], 1, "{upgraded}");
    assert_eq!(upgraded["result"]["ops"], hello["result"]["ops"]);
    assert_eq!(upgraded["result"]["build"], newer(), "{upgraded}");
    assert_ne!(upgraded["result"]["pid"], hello["result"]["pid"]);
    assert_eq!(
        upgraded["result"]["keeper"]["pid"],
        hello["result"]["keeper"]["pid"]
    );
    let inspected = editor.call_ok("agent.inspect", json!({ "target": reference }));
    let after = &inspected["agent"];
    assert_eq!(&after["reference"], reference, "{inspected}");
    assert_eq!(after["process"], "running", "{after}");
    assert_eq!(after["pid"], before["pid"]);
    assert!(alive(&process), "the original process is still alive");
    let after = editor.call_ok("agent.screen", json!({ "target": reference }));
    assert_eq!(after["text"], screen, "{after}");
    let watch = editor.request("watch", json!({ "topic": "agents", "args": {} }));
    let rows = watch["result"]["snapshot"]["agents"]
        .as_array()
        .expect("the editor's roster");
    assert!(
        rows.iter()
            .any(|row| &row["reference"] == reference && row["pid"] == before["pid"]),
        "{watch}"
    );
}

/// A newer command's status reports the running services' version and process IDs. It leaves the
/// running services untouched.
#[test]
fn net_37_a_newer_build_s_status_reports_the_running_service_without_upgrading_it() {
    let home = TestHome::new("statusnewer");
    home.start_named_fake("w1", &[]);
    let hello = home.hello_result().unwrap();
    let (daemon, keeper) = (hello["pid"].clone(), hello["keeper"]["pid"].clone());
    let machines = connect(&home).call_ok("machine.list", json!({}));
    let machine = machines["machines"][0]["name"].as_str().unwrap();
    let program = program_of_build(&home, &newer());
    let status = home
        .command(&program)
        .arg("status")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        (stderr(&status), status.status.code()),
        (String::new(), Some(0))
    );
    let text = stdout(&status);
    assert_eq!(
        text.lines().next().unwrap(),
        format!("Facade Framework {CURRENT_BUILD} is running on {machine}.")
    );
    assert_eq!(
        status_field(&text, "CLI version"),
        Some(newer().as_str()),
        "{text}"
    );
    assert_eq!(status_field(&text, "Home"), home.path.to_str(), "{text}");
    assert_eq!(
        status_field(&text, "Settings"),
        home.path.join("facade.json").to_str(),
        "{text}"
    );
    assert_eq!(
        status_field(&text, "Daemon PID"),
        Some(daemon.to_string().as_str()),
        "{text}"
    );
    assert_eq!(
        status_field(&text, "Keeper PID"),
        Some(keeper.to_string().as_str()),
        "{text}"
    );
    assert_eq!(status_field(&text, "Active agents"), Some("1"), "{text}");
    assert!(text.contains("\n\nAvailable CLIs\n"), "{text}");
    let after = home.hello_result().unwrap();
    assert_eq!(
        (&after["pid"], &after["build"]),
        (&daemon, &json!(CURRENT_BUILD)),
        "status upgraded the running Facade Framework"
    );
}

/// A newer build takes over the running daemon while the agent and keeper processes continue.
#[test]
fn life_43_net_37_a_newer_build_s_command_takes_over_while_agents_run() {
    let home = TestHome::new("takeover");
    home.start_facade_with(&[("FACADE_TEST_TRIAL_MS", "10000")]);
    let (w1, w2) = (home.start_fake("w1"), home.start_fake("w2"));
    let (before, daemon) = (keeper(&home), home.daemon_pid().unwrap());
    // A build older than the one before, unchanged for an hour.
    let older = home.path.join(format!("framework/bin/{}", older()));
    std::fs::create_dir_all(&older).unwrap();
    std::fs::write(older.join(program_name("facade")), "").unwrap();
    let hour_ago = std::time::SystemTime::now() - secs(3600);
    #[cfg(unix)]
    let folder = std::fs::File::open(&older).unwrap();
    // Windows opens a folder only with backup semantics, and changes its times only with the right
    // to write its attributes.
    #[cfg(windows)]
    let folder = {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .access_mode(0x0100)
            .custom_flags(0x0200_0000)
            .open(&older)
            .unwrap()
    };
    folder.set_modified(hour_ago).unwrap();
    // A file written in place, until its rename, is none of the screen's yet.
    let screen_files = || {
        let names = std::fs::read_dir(home.path.join("framework/screens/a1"))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name());
        names
            .filter(|name| !name.to_string_lossy().ends_with(".tmp"))
            .collect::<std::collections::BTreeSet<_>>()
    };
    let files = screen_files();
    let program = program_of_build(&home, &newer());
    let listed = home
        .command(&program)
        .arg("list")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = stderr(&listed);
    assert!(
        listed.status.success(),
        "{said}\n{}\n{}",
        home.daemon_log(),
        home.keeper_log()
    );
    assert!(
        said.starts_with(&format!(
            "Note: Updated Facade Framework from {CURRENT_BUILD} to {}. 2 agents kept running.",
            newer()
        )),
        "{said}"
    );
    assert!(
        Table::parse(&stdout(&listed)).column("Name") == ["w2", "w1"],
        "{}",
        stdout(&listed)
    );
    let hello = home.hello_result().expect("the new daemon answers");
    assert_eq!(
        (
            hello["build"].as_str(),
            hello["keeper"]["pid"].as_u64(),
            hello["keeper"]["build"].as_str()
        ),
        (
            Some(newer().as_str()),
            Some(before.pid as u64),
            Some(CURRENT_BUILD)
        ),
        "the keeper stays as it was: {hello}"
    );
    assert_ne!(
        hello["pid"].as_i64(),
        Some(daemon as i64),
        "a new daemon serves"
    );
    assert!(alive(&w1.process) && alive(&w2.process), "the CLIs run on");
    type_raw(&mut connect(&home), "w1", "after the takeover\r");
    assert!(
        wait_until(secs(10), || home.submitted_messages()
            == ["after the takeover"]),
        "{:?}",
        home.submitted_messages()
    );
    assert_eq!(
        screen_files(),
        files,
        "w1's output goes on in its published screen log"
    );
    // The take-over pointed the launchers at the new build, which a new run names.
    home.start_fake("w3");
    assert_eq!(
        launcher_build(&home.path).as_deref(),
        Some(newer().as_str()),
        "{}",
        home.keeper_log()
    );
    // A crash now recovers each screen from the log both daemons wrote, as it was (MSG-43).
    let shown = home.screen("w1");
    let crashed = home.kill_daemon();
    home.wait_for_daemon_after(crashed, secs(20))
        .expect("the keeper starts the daemon again");
    assert!(
        wait_until(secs(10), || home.screen("w1") == shown),
        "{}\n{shown}",
        home.screen("w1")
    );
    // Healthy, the new build keeps the one before it, and an older one goes.
    assert!(
        home.path
            .join(format!("framework/bin/{CURRENT_BUILD}"))
            .join(program_name("facade"))
            .exists()
            && !older.exists(),
        "{:?}",
        std::fs::read_dir(home.path.join("framework").join("bin"))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect::<Vec<_>>()
    );
}

/// The daemon of a newer build lets go of the terminals it took over as their runs end.
#[test]
fn agents_a_newer_build_took_over_leave_no_handle_of_their_terminals() {
    const MANY: usize = 12;
    let home = TestHome::new("takeoverends");
    home.start_facade_with(&[]);
    let agents = home.start_plain(MANY);
    let older = home.daemon_pid();
    let program = program_of_build(&home, &newer());
    let run = |args: &[&str]| {
        let ran = home
            .command(&program)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(ran.status.success(), "{args:?}: {}", stderr(&ran));
    };
    run(&["list"]);
    assert_ne!(home.daemon_pid(), older, "the newer build's daemon serves");
    let running = home.daemon_handles();
    for agent in &agents {
        run(&["stop", agent]);
    }
    // Ten handles may come and go with the daemon's threads.
    home.expect_daemon_handles(running - MANY * TERMINAL_HANDLES + 10);
}

/// Starts `name` as Antigravity, played by the test CLI in its look, and has its CLI ask from its
/// screen: a question with a menu in place of its input, as a permission question shows. Returns
/// once the agent waits for the person.
fn start_asking_from_its_screen(home: &TestHome, name: &str) {
    let programs = home.project.parent().unwrap().join("programs");
    std::fs::create_dir_all(&programs).unwrap();
    install_program(&programs, "agy", &test_binaries().fakecli);
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        programs.display(),
        home.path_with_test_programs()
    );
    let mut command = home.facade_in_an_empty_home();
    let started = command
        .env("PATH", &path)
        .env("FAKECLI_LOOK", "agy")
        .args(["start", "-d", "--name", name, "agy"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", stderr(&started));
    // Its start readies its tools in a panel, which closes before the input shows again.
    let ready = || {
        home.agent_from_watch(name)
            .is_some_and(|agent| agent["tools_state"] == "available")
            && home.screen(name).contains("? for shortcuts")
    };
    assert!(
        wait_until(secs(15), ready),
        "{:?} {}",
        home.agent_from_watch(name),
        home.screen(name)
    );
    home.run_facade_ok(&["type", name, "/fake menu Which branch?"]);
    home.run_facade_ok(&["type", name, "--key", "Enter"]);
    let waits = || {
        home.agent_from_watch(name)
            .is_some_and(|agent| agent["state"] == "waiting_for_you")
    };
    assert!(
        wait_until(secs(10), waits),
        "{:?} {}",
        home.agent_from_watch(name),
        home.screen(name)
    );
}

/// An agent whose CLI asks from its screen still waits for the person after a newer Facade Framework takes
/// over: the next daemon asks no CLI to redraw, and reads the screen it recovered at once.
#[test]
fn an_agent_asking_from_its_screen_still_waits_for_the_person_after_a_takeover() {
    let home = TestHome::new("askstakeover");
    start_asking_from_its_screen(&home, "ada");
    let program = program_of_build(&home, &newer());
    let listed = home
        .command(&program)
        .arg("list")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        listed.status.success()
            && stderr(&listed).contains(&format!(
                "Updated Facade Framework from {CURRENT_BUILD} to "
            )),
        "{}",
        stderr(&listed)
    );
    // Past the screen's read, and with nothing written since: the state is what the recovered
    // screen shows.
    std::thread::sleep(std::time::Duration::from_secs(1));
    let agent = home.agent_from_watch("ada").unwrap();
    assert_eq!(
        agent["state"],
        "waiting_for_you",
        "{agent} {}",
        home.screen("ada")
    );
}

/// MSG-43. The same after a crash: the next daemon asks no CLI to redraw either, and reads the
/// screen its log replays, which still asks.
#[test]
fn an_agent_asking_from_its_screen_still_waits_for_the_person_after_a_crash() {
    let home = TestHome::new("askscrash");
    start_asking_from_its_screen(&home, "ada");
    let old = home.kill_daemon();
    home.wait_for_daemon_after(old, secs(20))
        .expect("the keeper starts the daemon again");
    std::thread::sleep(std::time::Duration::from_secs(2));
    let agent = home.agent_from_watch("ada").unwrap();
    assert_eq!(
        agent["state"],
        "waiting_for_you",
        "{agent} {}",
        home.screen("ada")
    );
}

/// The end is noted clean only once every agent went quiet in time: an agent held past its half
/// second leaves no note, and the new daemon folds each screen log into a new generation, as after
/// a crash.
#[test]
fn an_agent_that_goes_quiet_too_late_leaves_no_clean_end() {
    let home = TestHome::new("quiettoolate");
    home.start_facade_with(&[("FACADE_TEST_GATES", "agent-quiesce")]);
    home.start_fake("w1");
    // A file written in place, until its rename, is none of the screen's yet.
    let screen_files = || {
        let names = std::fs::read_dir(home.path.join("framework/screens/a1"))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name());
        names
            .filter(|name| !name.to_string_lossy().ends_with(".tmp"))
            .collect::<std::collections::BTreeSet<_>>()
    };
    let files = screen_files();
    let program = program_of_build(&home, &newer());
    let asking = home
        .command(&program)
        .arg("list")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    home.wait_for_gate("agent-quiesce");
    std::thread::sleep(secs(1));
    home.release_gate("agent-quiesce");
    let listed = asking.wait_with_output().unwrap();
    assert!(
        listed.status.success()
            && stderr(&listed).contains(&format!(
                "Updated Facade Framework from {CURRENT_BUILD} to "
            )),
        "{}",
        stderr(&listed)
    );
    assert_ne!(
        screen_files(),
        files,
        "the new daemon folded w1's screen log"
    );
}

/// The Antigravity plugin Facade Framework 0.0.1 placed in `project` for a run, with the ownership
/// record it wrote under `framework/plugin-claims`. Returns each plugin file and its bytes.
fn place_0_0_1_plugin(home: &TestHome, project: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    use sha2::{Digest, Sha256};

    let project = facade_base::files::real_path(project).unwrap();
    let folder = project.join(AGY_PLUGIN);
    std::fs::create_dir_all(&folder).unwrap();
    let stamp = |path: &Path| {
        let metadata = std::fs::symlink_metadata(path).unwrap();
        json!({
            "modified": metadata.modified().unwrap(),
            "created": metadata.created().ok(),
            "size": metadata.len(),
        })
    };
    let mut files = Vec::new();
    let mut members = Vec::new();
    for (name, text) in AGY_PLUGIN_0_0_1 {
        let file = folder.join(name);
        std::fs::write(&file, text).unwrap();
        let digest: [u8; 32] = Sha256::digest(text).into();
        members.push(json!({ "name": name, "stamp": stamp(&file), "digest": digest }));
        files.push((file, text.into()));
    }
    let claim = json!({
        "project": project, "parents": 2, "folder": stamp(&folder), "members": members,
    });
    let claims = home.path.join("framework/plugin-claims");
    std::fs::create_dir_all(&claims).unwrap();
    let key = Sha256::digest(project.as_os_str().as_encoded_bytes());
    std::fs::write(
        claims.join(format!("{key:x}.json")),
        serde_json::to_vec(&claim).unwrap(),
    )
    .unwrap();
    files
}

/// The plugin Facade Framework 0.0.1 placed in the folder of an Antigravity run stays as the run has
/// it through a takeover and through a start beside it, which reads its own plugin from its private
/// folder and skips that one. The plugin goes with the last run that uses it.
#[test]
fn an_antigravity_run_keeps_the_plugin_0_0_1_placed_through_a_takeover_until_it_ends() {
    let home = TestHome::new("takeoverplugin");
    let old = &test_binaries().facade;
    let programs = home.folder().join("programs");
    std::fs::create_dir_all(&programs).unwrap();
    install_program(&programs, "agy", &test_binaries().fakecli);
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        programs.display(),
        home.path_with_test_programs()
    );
    let program = program_of_build(&home, &newer());
    // Starts Antigravity by `facade`, one build's program, in a home with none of the person's
    // settings.
    let own = home.project.parent().unwrap().join("home");
    std::fs::create_dir_all(&own).unwrap();
    let start = |facade: &Path, name: &str| {
        let mut command = home.command(facade);
        command
            .env("HOME", &own)
            .env("XDG_CONFIG_HOME", own.join(".config"))
            .env("PATH", &path)
            .env("FAKECLI_LOOK", "agy");
        let started = command
            .args(["start", "-d", "--name", name, "agy"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(started.status.success(), "{name}: {}", stderr(&started));
    };
    let stop = |name: &str| {
        let stopped = home
            .command(&program)
            .args(["stop", name])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(stopped.status.success(), "{name}: {}", stderr(&stopped));
    };
    let run_folder = |name: &str| {
        let address = home.agent_from_watch(name).unwrap()["address"]
            .as_str()
            .unwrap()
            .to_owned();
        let (id, _) = address.split_once('@').unwrap();
        facade_kernel::session::run_folder(&home.path.join("framework/runs"), id).unwrap()
    };
    let unchanged = |files: &[(PathBuf, Vec<u8>)]| {
        files
            .iter()
            .all(|(file, bytes)| std::fs::read(file).ok().as_ref() == Some(bytes))
    };
    start(old, "ada");
    // Ada's run as 0.0.1 left it: no private plugin, and the workspace plugin with its record.
    std::fs::remove_dir_all(run_folder("ada").join(AGY_PLUGIN_ROOT)).unwrap();
    let original = place_0_0_1_plugin(&home, &home.project);
    let listed = home
        .command(&program)
        .arg("list")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        listed.status.success() && stderr(&listed).contains("Updated Facade Framework from "),
        "{}",
        stderr(&listed)
    );
    assert!(unchanged(&original), "the run keeps its plugin");
    start(&program, "bea");
    assert!(unchanged(&original), "a start beside the run leaves it");
    let private = run_folder("bea").join(AGY_PLUGIN_ROOT);
    assert!(
        private
            .join(".agents/plugins/facaderun/plugin.json")
            .is_file()
    );
    let discovery: Value =
        serde_json::from_slice(&std::fs::read(private.join(".agents/plugins.json")).unwrap())
            .unwrap();
    assert_eq!(discovery, json!({"exclude": ["facade"]}));
    assert!(
        wait_until(LOADED_TIMEOUT, || home
            .agent_from_watch("bea")
            .is_some_and(|agent| agent["tools_state"] == "available")),
        "{}",
        home.screen("bea")
    );
    stop("ada");
    assert!(
        wait_until(secs(15), || !home.project.join(".agents").exists()),
        "the plugin goes with its last run: {}",
        home.daemon_log()
    );
    assert!(private.is_dir(), "bea keeps its own plugin");
    stop("bea");
    assert!(
        wait_until(secs(15), || !private.exists()),
        "and it goes with its run: {}",
        home.daemon_log()
    );
}

/// The daemon keeps the running installation when an equal or older build offers a takeover.
#[test]
fn life_43_net_36_the_daemon_refuses_a_takeover_by_an_equal_or_older_build() {
    let home = TestHome::new("takeoverrefused");
    home.start_fake("w1");
    let (before, daemon) = (keeper(&home), home.daemon_pid().unwrap());
    let launcher = launcher_build(&home.path).expect("the launchers point at a build");
    let mut wire = connect(&home);
    let program = program_of_build(&home, &newer());
    let current = home.hello_result().unwrap()["build"]
        .as_str()
        .unwrap()
        .to_owned();
    for build in [current.clone(), older()] {
        let why = format!("{build} is not newer than this Facade Framework, {current}");
        let args = json!({
            "program": program, "build": build, "daemon_api_versions": DAEMON_API_VERSIONS,
            "keeper_api_versions": [1],
        });
        let asked = wire.send("call", json!({ "op": "daemon.upgrade", "args": args }));
        let answer = wire
            .wait_for_response(asked, secs(10))
            .expect("the daemon answers");
        assert_eq!(
            (
                answer["error"]["data"]["reason"].as_str(),
                answer["error"]["message"].as_str()
            ),
            (Some("refused"), Some(why.as_str())),
            "{answer}"
        );
    }
    assert_eq!((keeper(&home), home.daemon_pid()), (before, Some(daemon)));
    assert_eq!(
        launcher_build(&home.path).expect("the launchers point at a build"),
        launcher
    );
}

/// A development build leaves a home alone where an older release is installed, asleep or running:
/// its commands fail, start nothing and say to use another home, and the daemon refuses its offer.
/// A newer release still takes over.
#[test]
fn life_43_net_36_37_a_development_build_does_not_replace_a_release() {
    let home = TestHome::new("releasehome");
    let release_of = |version: String, time: u32, hash: &str| {
        format!("{version}+framework.{time}.{}", hash.repeat(40))
    };
    let release = release_of(older(), 1_700_000_000, "a");
    let installed = program_of_build(&home, &release);
    let run = |program: &Path, args: &[&str]| {
        home.command(program)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let selected = run(&installed, &["daemon", "--install-only"]);
    assert!(selected.status.success(), "{}", stderr(&selected));
    let bin = home.path.join("framework/bin");
    let untouched = |when: &str| {
        assert_eq!(launcher_build(&home.path), Some(release.clone()), "{when}");
        assert!(
            !bin.join(CURRENT_BUILD).exists(),
            "the development build installed itself {when}"
        );
    };
    let why = format!(
        "Development build {CURRENT_BUILD} cannot replace release {release} in {}.\n  Tip: Set \
         FACADE_HOME to the absolute path of a temporary folder, then try again.",
        home.path.display()
    );
    let development = &test_binaries().facade;
    let refused = |args: &[&str], said: &str| {
        let output = run(development, args);
        assert_eq!(
            (output.status.code(), stdout(&output), stderr(&output)),
            (Some(1), String::new(), format!("{said}\n")),
            "{args:?}"
        );
    };
    let no_connection = format!("Error: Could not connect to Facade Framework: {why}");

    refused(&["list"], &no_connection);
    refused(&["daemon", "--install-only"], &format!("facade: {why}"));
    refused(&["daemon", "--takeover"], &format!("facade: {why}"));
    assert!(
        home.hello_result().is_none(),
        "a refused command started it"
    );
    untouched("asleep");

    let started = run(&installed, &["start", "-d", "--name", "w1", "fake"]);
    assert!(started.status.success(), "{}", stderr(&started));
    let w1 = home.started_agent(&stdout(&started));
    let (before, daemon) = (keeper(&home), home.daemon_pid().unwrap());
    refused(&["list"], &no_connection);
    refused(&["daemon", "--takeover"], &format!("facade: {why}"));
    let status = run(development, &["status"]);
    assert!(status.status.success(), "{}", stderr(&status));
    let offer = json!({
        "program": development, "build": CURRENT_BUILD,
        "daemon_api_versions": DAEMON_API_VERSIONS, "keeper_api_versions": [1],
    });
    let answer = connect(&home).call("daemon.upgrade", offer);
    assert_eq!(
        (error_reason(&answer), answer["error"]["message"].as_str()),
        ("refused", Some(why.as_str())),
        "{answer}"
    );
    assert_eq!((keeper(&home), home.daemon_pid()), (before, Some(daemon)));
    untouched("while it runs");

    let next = release_of(newer_version(), 1_800_000_000, "b");
    let listed = run(&program_of_build(&home, &next), &["list"]);
    assert!(listed.status.success(), "{}", stderr(&listed));
    assert_eq!(home.hello_result().unwrap()["build"], next.as_str());
    assert!(alive(&w1.process));
}

#[test]
fn dapi_42_net_38_v1_takeover_refuses_disjoint_daemon_and_keeper_sets_before_installing() {
    let home = TestHome::new("v1-takeover-refused");
    let agent = home.start_fake("held-by-the-keeper");
    let daemon = home.lock_record("daemon").expect("the daemon lock");
    let keeper = home.lock_record("keeper").expect("the keeper lock");
    let launcher = launcher_build(&home.path).expect("the launcher");
    let home_bin = home.path.join("framework/bin");
    let builds = || {
        let mut entries: Vec<_> = std::fs::read_dir(&home_bin)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        entries.sort();
        entries
    };
    let before = builds();
    let mut wire = connect(&home);
    let reference =
        wire.call_ok("agent.inspect", json!({ "target": agent.address }))["agent"]["reference"]
            .clone();
    let build = newer();
    for (daemon_versions, keeper_versions, keeper_failure) in [([2], [1], false), ([1], [2], true)]
    {
        let reply = wire.call(
            "daemon.upgrade",
            json!({
                "program": test_binaries().facade,
                "build": build,
                "daemon_api_versions": daemon_versions,
                "keeper_api_versions": keeper_versions,
            }),
        );
        assert_eq!(reply["error"]["code"], -32000, "{reply}");
        assert_eq!(error_reason(&reply), "protocol_incompatible", "{reply}");
        let details = &reply["error"]["data"]["details"];
        assert_eq!(details["offered_api_versions"], json!([2]), "{reply}");
        assert_eq!(details["supported_api_versions"], json!([1]), "{reply}");
        if keeper_failure {
            let agents = details["agents"].as_array().expect("the affected agents");
            assert_eq!(agents.len(), 1, "{reply}");
            assert_eq!(agents[0]["reference"], reference, "{reply}");
            assert_eq!(agents[0]["address"], agent.address, "{reply}");
        } else {
            assert!(details.get("agents").is_none(), "{reply}");
        }
        assert_eq!(home.lock_record("daemon"), Some(daemon.clone()));
        assert_eq!(home.lock_record("keeper"), Some(keeper.clone()));
        assert_eq!(
            launcher_build(&home.path).as_deref(),
            Some(launcher.as_str())
        );
        assert_eq!(builds(), before);
        assert!(!home_bin.join(&build).exists());
        assert!(alive(&agent.process));
    }
    type_raw(&mut wire, &agent.address, "kept after refusal");
    assert!(wait_for_screen_text(
        &home,
        &agent.address,
        "kept after refusal"
    ));
    println!(
        "refusals preserved daemon {daemon:?}, keeper {keeper:?}, CLI {:?}",
        agent.process
    );

    // Offer the same newer version with both compatible sets through the public operation.
    let program = program_of_build(&home, &build);
    let handed = wire.call_ok(
        "daemon.upgrade",
        json!({
            "program": program, "build": build, "daemon_api_versions": [1], "keeper_api_versions": [1],
        }),
    );
    assert_eq!(
        handed,
        json!({ "from": CURRENT_BUILD, "agent_count": 1 }),
        "{handed}"
    );
    drop(wire);
    assert!(wait_until(LOADED_TIMEOUT, || home
        .hello_result()
        .is_some_and(|hello| hello["build"] == build)));
    let replacement = home
        .lock_record("daemon")
        .expect("the replacement daemon lock");
    assert_ne!(replacement.0, daemon.0);
    assert_ne!(replacement.1, daemon.1);
    assert_eq!(home.lock_record("keeper"), Some(keeper));
    assert_eq!(launcher_build(&home.path).as_deref(), Some(build.as_str()));
    let mut current = connect(&home);
    let continued = current.call_ok("agent.inspect", json!({ "target": reference }));
    assert_eq!(continued["agent"]["reference"], reference, "{continued}");
    assert_eq!(continued["agent"]["pid"], agent.pid, "{continued}");
    assert_eq!(continued["agent"]["process"], "running", "{continued}");
    assert_eq!(process_identity(agent.pid), agent.process);
    type_raw(&mut current, &agent.address, " and typed after takeover");
    assert!(wait_for_screen_text(
        &home,
        &agent.address,
        "kept after refusal and typed after takeover"
    ));
    println!(
        "compatible offer replaced daemon {daemon:?} with {replacement:?}, kept CLI {:?}",
        agent.process
    );
}

#[test]
#[ignore = "requires the genuinely compiled higher API v1 executable in FACADE_TEST_API_V1_NEXT"]
fn a_higher_v1_build_keeps_the_process_session_and_receipt_through_takeover() {
    let next = PathBuf::from(
        std::env::var_os("FACADE_TEST_API_V1_NEXT").expect("the higher API v1 binary"),
    );
    assert!(next.is_absolute() && next.is_file(), "{}", next.display());
    let home = TestHome::new("v1-warm-takeover");
    let version = home.command(&next).arg("--version").output().unwrap();
    assert!(version.status.success(), "{}", stderr(&version));
    let version_line = stdout(&version);
    let next_build = version_line.trim().strip_prefix("facade ").unwrap();
    assert!(
        facade_base::takes_over(next_build, CURRENT_BUILD),
        "{version_line}"
    );
    let session = "065e033f-12fe-4bac-9870-dc4e3d4971af";
    let agent = home.start_fake_with("held", &[("FAKECLI_SESSION", session)]);
    assert!(wait_until(LOADED_TIMEOUT, || home
        .inspect_agent(&agent.address)["agent"]["session"]
        == session));
    let daemon = home.lock_record("daemon").unwrap();
    let keeper_before = keeper(&home);
    let mut wire = connect(&home);
    let reference = home.inspect_agent(&agent.address)["agent"]["reference"].clone();
    let before = wire.request(
        "watch",
        json!({ "topic": "attach", "args": { "target": reference, "size": { "cols": 80, "rows": 24 } } }),
    );
    assert_eq!(
        before["result"]["snapshot"]["reference"], reference,
        "{before}"
    );
    let send = json!({
        "to": reference, "text": "receipt before the live takeover", "request_id": "qa-v1-takeover-receipt",
    });
    let receipt = wire.call_ok("agent.send", send.clone());
    assert!(receipt["id"].is_string(), "{receipt}");
    let handed = wire.call_ok(
        "daemon.upgrade",
        json!({
            "program": next, "build": next_build, "daemon_api_versions": [1], "keeper_api_versions": [1],
        }),
    );
    assert_eq!(handed["agent_count"], 1, "{handed}");
    assert_eq!(handed["from"], CURRENT_BUILD, "{handed}");
    drop(wire);
    assert!(wait_until(LOADED_TIMEOUT, || home
        .hello_result()
        .is_some_and(|hello| hello["build"] == next_build)));
    let mut reconnected = connect(&home);
    let current = home.lock_record("daemon").unwrap();
    assert_ne!(current.0, daemon.0);
    assert_ne!(current.1, daemon.1);
    let old_daemon = facade_base::process::ProcessIdentity {
        pid: daemon.0 as u32,
        birth: daemon.1,
    };
    assert!(
        wait_until(LOADED_TIMEOUT, || !alive(&old_daemon)),
        "the old Daemon is still live: {old_daemon:?}"
    );
    assert_eq!(keeper(&home), keeper_before);
    assert_eq!(process_identity(agent.pid), agent.process);
    let inspected = reconnected.call_ok("agent.inspect", json!({ "target": reference }));
    assert_eq!(inspected["agent"]["reference"], reference);
    assert_eq!(inspected["agent"]["session"], session);
    let restored = reconnected.request(
        "watch",
        json!({ "topic": "attach", "args": { "target": reference, "size": { "cols": 80, "rows": 24 }, "include_scrollback": true } }),
    );
    assert_eq!(
        restored["result"]["snapshot"]["reference"], reference,
        "{restored}"
    );
    let redraw = restored["result"]["snapshot"]["redraw"].as_str().unwrap();
    assert!(
        String::from_utf8_lossy(&facade_base::base64::decode(redraw).unwrap())
            .contains("receipt before the live takeover")
    );
    let repeated = reconnected.call_ok("agent.send", send);
    assert_eq!(repeated["id"], receipt["id"], "{repeated}");
    assert_eq!(repeated["repeated"], true, "{repeated}");
    assert_eq!(repeated["message"], receipt["message"], "{repeated}");
    assert_eq!(receipt["recipient"]["reference"], reference, "{receipt}");
    for key in ["reference", "address", "name", "cli"] {
        assert_eq!(
            repeated["recipient"][key], receipt["recipient"][key],
            "{repeated}"
        );
    }
    let message_id = receipt["message"]["message_id"].as_str().unwrap();
    let original =
        format!("📨 Message {message_id} from command line\nreceipt before the live takeover ");
    assert_eq!(
        home.submitted_messages().as_slice(),
        std::slice::from_ref(&original)
    );
    let fresh_text = "fresh message after hot takeover";
    let fresh = reconnected.call_ok(
        "agent.send",
        json!({
            "to": reference, "text": fresh_text, "request_id": "qa-v1-takeover-fresh",
        }),
    );
    let delivery = &fresh["message"]["delivery"];
    assert_eq!(delivery["status"], "success", "{fresh}");
    assert_eq!(delivery["text_written"], "full", "{fresh}");
    assert_eq!(delivery["enter_written"], true, "{fresh}");
    assert_eq!(fresh["recipient"]["reference"], reference, "{fresh}");
    assert_eq!(fresh["message"]["text"], fresh_text, "{fresh}");
    let fresh_id = fresh["message"]["message_id"].as_str().unwrap();
    assert_ne!(fresh["id"], receipt["id"], "{fresh}");
    let submitted = home.submitted_messages();
    assert_eq!(submitted.len(), 2, "{submitted:?}");
    assert_eq!(submitted[0], original);
    // The supplied peer may use a version of the terminal rules without completion padding.
    assert_eq!(
        submitted[1].strip_suffix(' ').unwrap_or(&submitted[1]),
        format!("📨 Message {fresh_id} from command line\n{fresh_text}")
    );
    assert_eq!(process_identity(agent.pid), agent.process);
    println!(
        "Facade hot takeover evidence {}",
        json!({
            "from_build": CURRENT_BUILD, "to_build": next_build,
            "daemon_api_version": DAEMON_API_VERSIONS[0],
            "daemon_before": old_daemon,
            "daemon_after": {"pid": current.0, "birth": current.1},
            "keeper": {"pid": keeper_before.pid, "birth": keeper_before.birth},
            "cli": {"pid": agent.process.pid, "birth": agent.process.birth},
            "reference": reference, "session": session,
            "receipt": receipt["id"], "fresh_receipt": fresh["id"],
        })
    );
}

/// Reopening a schema-4 store keeps its saved connection, ended run, and delivered receipt.
#[test]
fn store_4_a_v4_store_keeps_its_routes_sessions_and_receipts_when_reopened() {
    use rusqlite::{Connection, OpenFlags, params};

    const MACHINE: &str = "677b89e7-ded3-487e-a10c-36f54f1712ce";
    const PEER: &str = "350dd1b0-67e6-4ddf-b59e-95257a4b60db";
    const SESSION: &str = "065e033f-12fe-4bac-9870-dc4e3d4971af";
    const TEXT: &str = "A delivered v4 message";
    let local = TestHome::new("v4-local");
    let peer = TestHome::new("v4-peer");
    install_machine_ssh(
        &[("v4-local", &local), ("v4-peer", &peer)],
        &test_binaries().facade,
    );
    let folder = facade_base::files::real_path(&local.project).unwrap();
    let folder = folder.to_str().unwrap();
    let runtime = local.path.join("framework");
    facade_base::files::create_private_folder_all(&runtime).unwrap();
    let database = runtime.join("facade.db");
    let at = facade_base::time::iso_now();
    let ssh_args = json!(["-p", "2222", "v4-peer"]);
    let schema = |db: &Connection| -> i64 {
        db.pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap()
    };
    let migrated_columns = |db: &Connection| -> i64 {
        db.query_row(
            "SELECT count(*) FROM pragma_table_info('messages') WHERE name IN ('command_line_reply', 'notify_failure')",
            [],
            |row| row.get(0),
        )
        .unwrap()
    };
    {
        let db = Connection::open(&database).unwrap();
        db.execute_batch(include_str!("fixtures/store-pre-snapshot.sql"))
            .unwrap();
        db.execute_batch(include_str!("fixtures/store-v4.sql"))
            .unwrap();
        db.execute_batch("INSERT INTO numbers VALUES (2); INSERT INTO message_numbers VALUES (8);")
            .unwrap();
        db.execute("INSERT INTO machine VALUES (1, ?1, 'v4-local')", [MACHINE])
            .unwrap();
        db.execute(
            "INSERT INTO known_machines (machine_id, name, last_seen) VALUES (?1, 'v4-peer', ?2)",
            params![PEER, at],
        )
        .unwrap();
        db.execute(
            "INSERT INTO saved_connections (machine_id, ssh_destination, remote_home, ssh_args)
             VALUES (?1, 'v4-peer', ?2, ?3)",
            params![PEER, peer.path.to_str().unwrap(), ssh_args.to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO remembered_routes VALUES (?1, ?2)",
            params![PEER, json!([PEER]).to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO agents
             (agent_id, name, cli, cwd, pid, created_at, started_at, exit_code, exit_at,
              rule, session, start_machine_id, root, root_machine_id, yolo, location_id,
              launch_options)
             VALUES ('a1', 'historical', 'fake', ?1, 999999999, ?2, ?2, 3, ?2,
                     'fake', ?3, ?4, 'a1', ?4, 1, ?5, ?6)",
            params![
                folder,
                at,
                SESSION,
                MACHINE,
                facade_base::model::machine::location_id(folder),
                json!({ "args": [], "model": null, "effort": null }).to_string()
            ],
        )
        .unwrap();
        db.execute(
            r#"INSERT INTO messages
               (number, "from", "to", text, at, status, text_written, enter_written,
                delivered_via, delivered_at, request_id)
               VALUES (7, 'command_line', 'a1', ?1, ?2, 'success', 'full', 1,
                       'terminal', ?2, 'qa-v4-receipt')"#,
            params![TEXT, at],
        )
        .unwrap();
        db.execute(
            "INSERT INTO send_routes (sender, request_id, target, machine_id, agent_id, at)
             VALUES ('command_line', 'qa-v4-receipt', ?1, ?2, 'a1', ?3)",
            params!["#a1@id:677b89e7ded3487ea10c36f54f1712ce", MACHINE, at],
        )
        .unwrap();
        assert_eq!(schema(&db), 4);
        assert_eq!(migrated_columns(&db), 0);
    }
    assert!(local.hello_result().is_none());

    let mut wire = connect(&local);
    assert_eq!(local.hello_result().unwrap()["machine_id"], MACHINE);
    let reference = json!({ "machine_id": MACHINE, "agent_id": "a1" });
    let inspected = wire.call_ok("agent.inspect", json!({ "target": reference }));
    let historical = &inspected["agent"];
    assert_eq!(historical["reference"], reference);
    assert_eq!(historical["address"], "a1@v4-local");
    assert_eq!(historical["name"], "historical");
    assert_eq!(historical["cli"], "fake");
    assert_eq!(historical["cwd"], folder);
    assert_eq!(historical["process"], "ended");
    assert_eq!(historical["session"], SESSION);
    assert_eq!(historical["exit"], json!({ "code": 3, "at": at }));

    let roster = wire.call_ok("machine.list", json!({}));
    let route = roster["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["machine_id"] == MACHINE)
        .and_then(|row| row["connections"].as_array())
        .and_then(|rows| {
            rows.iter()
                .find(|row| row["kind"] == "saved" && row["machine_id"] == PEER)
        })
        .unwrap_or_else(|| panic!("missing v4-peer route: {roster}"));
    assert_eq!(
        route["transport"],
        json!({ "kind": "ssh", "ssh_destination": "v4-peer", "ssh_args": ssh_args, "remote_home": peer.path })
    );

    let repeated = wire.call_ok(
        "agent.send",
        json!({ "to": reference, "text": TEXT, "request_id": "qa-v4-receipt" }),
    );
    assert_eq!(repeated["repeated"], true, "{repeated}");
    assert_eq!(repeated["id"], "m7@v4-local", "{repeated}");
    assert_eq!(
        repeated["message"],
        json!({
            "message_id": "m7",
            "from": "command_line", "from_name": "command line",
            "to": "a1", "text": TEXT, "at": at,
            "delivery": {
                "status": "success", "text_written": "full", "enter_written": true,
                "delivered_via": "terminal", "delivered_at": at,
            },
        })
    );
    assert!(local.submitted_messages().is_empty());

    let db = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(schema(&db), facade_daemon::STORE_SCHEMA_VERSION);
    assert_eq!(migrated_columns(&db), 2);
    let saved: (i64, i64, String) = db
        .query_row(
            "SELECT command_line_reply, notify_failure, status
             FROM messages WHERE request_id = 'qa-v4-receipt'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(saved, (0, 0, "success".to_string()));
    assert_eq!(
        db.query_row("SELECT next FROM message_numbers", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        8,
        "replaying the receipt allocates no message"
    );
}

/// An attached terminal reconnects through a takeover. Each connected input reaches the agent once.
#[test]
fn arch_20_net_39_term_8_an_attached_terminal_reconnects_through_a_takeover_and_its_keys_arrive_once()
 {
    let home = TestHome::new("takeoverattach");
    // An Enter that waited to see its input drawn would go only after 10 seconds.
    home.start_facade_with(&[
        ("FACADE_TEST_GATES", "upgrade-draining,upgrade-quiet"),
        ("FACADE_TEST_ENTER_HELD_MS", "10000"),
    ]);
    // By its rule, whose CLI's input Facade Framework reads, so that the person's Enter waits to see its
    // input drawn.
    home.start_named_fake("w1", &[]);
    // An agent that ended does not count as kept running.
    home.start_fake("w2");
    home.run_facade_ok(&["stop", "w2"]);
    let mut term = TestTerminal::spawn(
        home.command(&test_binaries().facade)
            .env("FACADE_TEST_GATES", "attach-evidence")
            .args(["attach", "w1"]),
        100,
        30,
    );
    assert!(
        term.wait_for(secs(10), |text| text.contains("❯")),
        "{}",
        term.text()
    );
    term.send(b"before\r");
    assert!(
        wait_until(secs(10), || home.submitted_messages() == ["before"]),
        "{:?}",
        home.submitted_messages()
    );
    let program = program_of_build(&home, &newer());
    let asking = home
        .command(&program)
        .arg("list")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    home.wait_for_gate("upgrade-draining");
    term.send(b"during\r");
    assert!(
        wait_until(secs(10), || home.submitted_messages()
            == ["before", "during"]),
        "{:?}",
        home.submitted_messages()
    );
    home.release_gate("upgrade-draining");
    home.wait_for_gate("upgrade-quiet");
    term.send(b"quiet\r");
    assert!(
        wait_until(secs(5), || home.submitted_messages()
            == ["before", "during", "quiet"]),
        "{:?}",
        home.submitted_messages()
    );
    // The quiet daemon still sends input but has stopped reading the terminal's output.
    let previous = term.output_len();
    home.release_gate("upgrade-quiet");
    let listed = asking.wait_with_output().unwrap();
    assert!(
        listed.status.success()
            && stderr(&listed).contains(&format!(
                "Updated Facade Framework from {CURRENT_BUILD} to {}. 1 agent kept running.",
                newer()
            )),
        "{}",
        stderr(&listed)
    );
    home.wait_for_gate("attach-reconnected");
    assert!(
        term.wait_for_bytes(previous, b"quiet", secs(10))
            && term.wait_for(secs(10), |text| text.contains("quiet")),
        "{}",
        term.text()
    );
    assert_eq!(term.output_count(ATTACH_RECONNECT_NOTE), 0);
    assert_eq!(
        term.output_count("bytes typed while disconnected were not sent"),
        0
    );
    term.send(b"after\r");
    let all = ["before", "during", "quiet", "after"];
    assert!(
        wait_until(secs(15), || home.submitted_messages() == all),
        "{:?}",
        home.submitted_messages()
    );
    term.send(b"\x1d");
    assert!(
        term.wait_exit(secs(5))
            .is_some_and(|status| status.success()),
        "Ctrl-] detaches: {}",
        term.text()
    );
}

/// An older build's command and facade-mcp work with the running Facade Framework and take nothing over, as
/// N−1 does with N.
#[test]
fn net_37_an_older_build_s_command_and_server_work_with_the_running_facade() {
    let home = TestHome::new("olderbuild");
    home.start_fake("w1");
    let (before, daemon) = (keeper(&home), home.daemon_pid().unwrap());
    let program = program_of_build(&home, &older());
    let listed = home
        .command(&program)
        .arg("list")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        listed.status.success()
            && Table::parse(&stdout(&listed)).column("Name") == ["w1"]
            && stderr(&listed).is_empty(),
        "{}{}",
        stdout(&listed),
        stderr(&listed)
    );
    let mcp = test_binaries().mcp.display().to_string();
    let mut server = McpTestClient::open_with(
        &home,
        "a1",
        &[
            ("FACADE_TEST_BUILD", &older()),
            ("FACADE_TEST_PROGRAM", &mcp),
        ],
    );
    let listed = server.call("list_agents", json!({}));
    assert_eq!(listed["status"], "success", "{listed}");
    assert_eq!((keeper(&home), home.daemon_pid()), (before, Some(daemon)));
    assert_eq!(home.hello_result().unwrap()["build"], CURRENT_BUILD);
}

/// A start, a stop and a `facade type` under way when a newer Facade Framework takes over finish before the
/// daemon before it ends: its drain waits for them, and each command answers what it did.
#[test]
fn life_43_net_39_a_start_a_stop_and_a_type_under_way_finish_before_the_takeover_ends() {
    let gates = ["before-start-run", "before-stop-run", "before-type-input"];
    let home = TestHome::new("takeoverunderway");
    home.start_facade_with(&[(
        "FACADE_TEST_GATES",
        &format!("{},upgrade-draining", gates.join(",")),
    )]);
    let reached = |gate: &str| home.path.join(format!("framework/reached-{gate}"));
    // The agents the calls name start with the gates open; then they close.
    for gate in gates {
        std::fs::write(reached(gate), "").unwrap();
    }
    home.start_named_fake("stopped", &[]);
    home.start_named_fake("typed", &[]);
    for gate in gates {
        std::fs::remove_file(reached(gate)).unwrap();
    }
    let old = home.daemon_pid().unwrap();
    let path = home.path_with_test_programs();
    let run = |program: &Path, args: &[&str]| {
        home.command(program)
            .args(args)
            .env("PATH", &path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let facade = test_binaries().facade.clone();
    let start = run(&facade, &["start", "-d", "--name", "started", "fake"]);
    let stop = run(&facade, &["stop", "stopped"]);
    let typing = run(&facade, &["type", "typed", "typed under way"]);
    for gate in gates {
        home.wait_for_gate(gate);
    }
    let program = program_of_build(&home, &newer());
    let asking = run(&program, &["list"]);
    home.wait_for_gate("upgrade-draining");
    home.release_gate("upgrade-draining");
    std::thread::sleep(secs(1));
    assert!(
        !gone(old) && !zombie(old),
        "the daemon before waits for the calls under way: {}",
        process_state(old)
    );
    for gate in gates {
        home.release_gate(gate);
    }
    for (what, child) in [("start", start), ("stop", stop), ("type", typing)] {
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{what}: {}{}",
            stdout(&output),
            stderr(&output)
        );
    }
    let asked = asking.wait_with_output().unwrap();
    assert!(
        asked.status.success()
            && stderr(&asked).contains(&format!(
                "Updated Facade Framework from {CURRENT_BUILD} to "
            )),
        "{}",
        stderr(&asked)
    );
    assert_eq!(home.hello_result().unwrap()["build"], newer());
    assert_eq!(
        home.agent_from_watch("started").unwrap()["process"],
        "running"
    );
    assert_eq!(
        home.agent_from_watch("stopped").unwrap()["process"],
        "ended"
    );
    assert_eq!(
        home.screen("typed").matches("typed under way").count(),
        1,
        "{}",
        home.screen("typed")
    );
}

/// Reads the response IDs in order, including duplicates, from Devin's original stdio server.
fn takeover_responses(
    folder: &Path,
    expected: &[u64],
) -> (facade_base::process::ProcessIdentity, Vec<Value>) {
    let file = folder.join("responses.jsonl");
    let read = || {
        std::fs::read_to_string(&file)
            .unwrap_or_default()
            .lines()
            .map(|line| facade_scenarios::serde_json::from_str(line).unwrap())
            .collect::<Vec<Value>>()
    };
    assert!(
        wait_until(LOADED_TIMEOUT, || read().len() > expected.len()),
        "waiting for Devin's MCP responses {expected:?}: {:?}",
        read()
    );
    let rows = read();
    let replies = rows[1..].to_vec();
    let ids: Vec<u64> = replies
        .iter()
        .map(|reply| reply["id"].as_u64().unwrap())
        .collect();
    assert_eq!(ids, expected, "{replies:?}");
    let pid = process_identity(rows[0]["relay_pid"].as_i64().unwrap() as i32);
    assert!(
        !pid.birth.is_empty() && alive(&pid),
        "Devin's relay: {pid:?}"
    );
    (pid, replies)
}

/// The test CLI under each CLI's name, through a v1 takeover: each keeps its process and
/// its tools reconnect. Nothing its run was given names a build's folder, so once the new build
/// proves healthy, the hook lines its CLI runs through the launcher use the new build. Muse Code
/// and Antigravity still receive the instructions stored with the run. Pi and OpenCode report their
/// sessions from their own run extensions.
#[test]
fn every_cli_s_run_keeps_its_process_and_tools_through_a_takeover_and_its_hooks_run_the_new_build()
{
    const CLIS: [&str; 11] = [
        "claude", "codex", "agy", "muse", "opencode", "pi", "devin", "grok", "kiro-cli", "qoder",
        "omp",
    ];
    const SESSION: &str = "96da4482-2bae-4a45-b193-a5664c19826c";
    let home = TestHome::new("takeoversix");
    let old = &test_binaries().facade;
    let launched = home
        .command(old)
        .args(["daemon", "--detach"])
        .env("FACADE_TEST_TRIAL_MS", "2000")
        .output()
        .unwrap();
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert!(wait_until(LOADED_TIMEOUT, || home.hello_result().is_some()));
    let mut previous = DaemonTestClient::open(&home);
    let before = previous.hello("terminal", DAEMON_API_VERSIONS, json!({}));
    assert_eq!(before["result"]["api_version"], 1, "{before}");
    assert_eq!(before["result"]["build"], CURRENT_BUILD, "{before}");
    let programs = home.folder().join("programs");
    std::fs::create_dir_all(&programs).unwrap();
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        programs.display(),
        home.path_with_test_programs()
    );
    let bin = home.path.join("framework").join("bin");
    let run = |name: &str| home.agent_from_watch(name).unwrap_or_default();
    let probe = home.path.join("devin-takeover-mcp");
    std::fs::create_dir(&probe).unwrap();
    let mut devin_relay = None;
    let mut runs = Vec::new();
    for cli in CLIS {
        install_program(&programs, cli, &test_binaries().fakecli);
        let mut start = home.command(old);
        start.env("PATH", &path);
        if cli == "devin" {
            start.env("FAKECLI_MCP_TAKEOVER", &probe);
        }
        // Antigravity starts its plugin's server from its `/mcp` panel, which Facade Framework's start opens;
        // the test CLI runs the others' from the launcher their settings name, as each CLI does.
        match cli {
            "agy" => start.env("FAKECLI_LOOK", "agy"),
            _ if Native::of(cli).is_some() => start.env("FAKECLI_LOOK", cli),
            _ => start.env("FAKECLI_MCP", bin.join(program_name("facade-mcp"))),
        };
        let name = format!("{cli}-run");
        let started = start
            .args(["start", "-d", "--name", &name, cli])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(started.status.success(), "{cli}: {}", stderr(&started));
        let mut old_run = || {
            let result = previous.call_ok("agent.inspect", json!({ "target": name }));
            assert!(result["agent"].is_object(), "{result}");
            result["agent"].clone()
        };
        assert!(
            wait_until(secs(30), || old_run()["tools_state"] == "available"),
            "{cli}'s tools before: {}",
            old_run()
        );
        let pid = old_run()["pid"].as_i64().unwrap() as i32;
        runs.push((cli, name, process_identity(pid)));
        if cli == "devin" {
            let (relay, replies) = takeover_responses(&probe, &[2]);
            assert!(
                replies[0]["result"]["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|tool| tool["name"] == "list_agents")
            );
            devin_relay = Some(relay);
        }
    }
    drop(previous);
    let program = program_of_build(&home, &newer());
    let listed = home
        .command(&program)
        .arg("list")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        listed.status.success() && stderr(&listed).contains("Updated Facade Framework from "),
        "{}",
        stderr(&listed)
    );
    let after = home.hello_result().unwrap();
    assert_eq!(after["api_version"], 1, "{after}");
    assert_eq!(after["build"], newer());
    assert_eq!(after["keeper"]["pid"], before["result"]["keeper"]["pid"]);
    assert_ne!(after["pid"], before["result"]["pid"]);
    let devin_relay = devin_relay.expect("Devin's relay before takeover");
    for (cli, name, process) in &runs {
        assert!(
            alive(process) && run(name)["pid"].as_i64() == Some(process.pid as i64),
            "{cli} keeps its process: {}",
            run(name)
        );
        if *cli == "devin" {
            // Devin listed its tools before the takeover. Its reconnect keeps them available.
            assert!(
                wait_until(secs(30), || run(name)["tools_state"] == "available"),
                "after reconnect: {}",
                run(name)
            );
            assert_eq!(takeover_responses(&probe, &[2]).0, devin_relay);
            std::fs::write(probe.join("read-roster"), "").unwrap();
            let (relay, replies) = takeover_responses(&probe, &[2, 3]);
            assert_eq!(relay, devin_relay);
            let roster = &replies[1]["result"]["structuredContent"];
            assert_eq!(roster["status"], "success", "{roster}");
            let address = run(name)["address"].clone();
            assert!(
                roster["data"]["agents"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|agent| agent["id"] == address
                        && agent["name"] == name.as_str()
                        && agent["type"] == "managed"),
                "{roster}"
            );
            let current = run(name);
            assert_eq!(
                current["tools_state"], "available",
                "after list_agents: {current}"
            );
            std::fs::write(probe.join("read-catalog"), "").unwrap();
            let (relay, replies) = takeover_responses(&probe, &[2, 3, 4]);
            assert_eq!(relay, devin_relay);
            assert_eq!(replies[2]["result"], replies[0]["result"], "{replies:?}");
        }
        assert!(
            wait_until(secs(30), || run(name)["tools_state"] == "available"),
            "{cli}'s tools after: {}",
            run(name)
        );
    }
    // What each run was given, its arguments, its environment and its files, names Facade Framework's
    // programs by their launchers only.
    let mut hooks = Vec::new();
    for (cli, name, process) in &runs {
        let id = run(name)["reference"]["agent_id"]
            .as_str()
            .unwrap()
            .to_string();
        // On Windows a command line, which quotes each argument by the C runtime's rules, read back
        // as its arguments, one a line.
        #[cfg(unix)]
        let line = command_of(process.pid as i32);
        #[cfg(windows)]
        let line = arguments_of(&command_of(process.pid as i32)).join("\n");
        let mut given = vec![line];
        given.extend(
            facade_base::unix_process::environment(process)
                .unwrap()
                .unwrap_or_default()
                .into_iter()
                .map(|(key, value)| format!("{key}={value}")),
        );
        let mut folders = vec![home.path.join("framework/runs").join(&id)];
        if *cli == "agy" {
            folders.push(home.project.join(".agents/plugins/facade"));
        }
        if *cli == "kiro-cli" {
            folders.push(home.project.join(".kiro/agents"));
        }
        let before_files = given.len();
        for folder in folders {
            given.extend(
                files_under(&folder)
                    .into_iter()
                    .filter_map(|file| std::fs::read_to_string(file).ok()),
            );
        }
        let files = given.len() - before_files;
        for text in &given {
            for build in [CURRENT_BUILD.to_string(), newer()] {
                assert!(
                    !text.contains(&bin.join(&build).display().to_string()),
                    "{cli}'s run names build {build}'s folder: {text}"
                );
            }
        }
        // The stand-ins for these run the hooks their own files hold: see providers.rs.
        if Native::of(cli).is_some() {
            continue;
        }
        // The environment holds no hook line of the other CLIs'.
        let mut lines: Vec<String> = given[..1]
            .iter()
            .chain(&given[given.len() - files..])
            .flat_map(|text| hook_lines(text, &bin.join(program_name("facade"))))
            .collect();
        lines.sort();
        lines.dedup();
        assert_eq!(
            lines.is_empty(),
            matches!(*cli, "pi" | "opencode"),
            "{cli}'s hook lines: {lines:?}"
        );
        hooks.extend(
            lines
                .into_iter()
                .map(|line| (cli.to_string(), name.clone(), line)),
        );
    }
    let launcher = || launcher_build(&home.path).as_deref() == Some(newer().as_str());
    assert!(
        wait_until(secs(15), launcher),
        "{:?}\n{}",
        launcher_build(&home.path),
        home.keeper_log()
    );
    // The person deletes the build before; the servers that started from it run on, and the hooks
    // run the new build. Windows deletes no program while it runs, so there the build stays.
    #[cfg(unix)]
    std::fs::remove_dir_all(bin.join(CURRENT_BUILD)).unwrap();
    assert!(
        !hooks.is_empty(),
        "no run's hook runs Facade Framework's launcher"
    );
    let ran = home.folder().join(format!("build-{}/ran.log", newer()));
    let hooks_ran = || {
        std::fs::read_to_string(&ran)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.starts_with("hook "))
            .count()
    };
    for (cli, name, hook) in hooks {
        let before = hooks_ran();
        let id = run(&name)["reference"]["agent_id"]
            .as_str()
            .unwrap()
            .to_string();
        // The variables its CLI gives it: Antigravity's hooks get the run's agent, and Muse Code's
        // run its own session's.
        // Each CLI runs its hooks with its own shell. On Windows Codex's session uses PowerShell;
        // Antigravity gives its plugin's hooks to cmd.exe as written; Muse Code's hooks and
        // Antigravity's title command go to `%COMSPEC% /C` as one argument, quoted the standard way.
        #[cfg(windows)]
        let mut command = {
            let script = powershell_script(&hook).unwrap_or_default();
            let title = hook.contains(" hook title ") || script.contains("'hook' 'title' ");
            let comspec = std::env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into());
            let powershell = powershell();
            let (program, words, raw): (&std::ffi::OsStr, Vec<&str>, Option<String>) =
                match cli.as_str() {
                    "claude" => (SH.as_str().as_ref(), vec!["-c", &hook], None),
                    "codex" => (
                        powershell.as_os_str(),
                        vec!["-NoProfile", "-Command", &hook],
                        None,
                    ),
                    "agy" if !title => (
                        &comspec,
                        vec!["/d", "/s", "/c"],
                        Some(format!("\"{hook}\"")),
                    ),
                    _ => (&comspec, vec!["/C", &hook], None),
                };
            let mut shell = home.command(program);
            shell.args(words);
            if let Some(raw) = raw {
                std::os::windows::process::CommandExt::raw_arg(&mut shell, raw);
            }
            shell
        };
        #[cfg(unix)]
        let mut command = {
            let mut sh = home.command(SH.as_str());
            sh.args(["-c", &hook]);
            sh
        };
        command
            .env("FACADE_AGENT", &id)
            .env("MUSE_SESSION_ID", SESSION);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let event = format!(r#"{{"hook_event_name":"SessionStart","session_id":"{SESSION}"}}"#);
        std::io::Write::write_all(&mut child.stdin.take().unwrap(), event.as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{cli}'s hook `{hook}`: {}",
            stderr(&output)
        );
        assert_eq!(
            hooks_ran(),
            before + 1,
            "{cli}'s hook `{hook}` ran the new build"
        );
        #[cfg(windows)]
        let script = powershell_script(&hook).unwrap_or_default();
        #[cfg(unix)]
        let script = String::new();
        if hook.contains(" hook session-start ") || script.contains("'hook' 'session-start' ") {
            // A CLI draws as its hook runs, and the daemon reads the run's session after the
            // terminal's output: a key typed into the test CLI makes it draw.
            let typed = home.run_facade(&["type", &name, "x"]);
            assert!(typed.status.success(), "{cli}: {}", stderr(&typed));
            assert!(
                wait_until(secs(10), || run(&name)["session"] == SESSION),
                "{cli}'s session: {}",
                run(&name)
            );
        }
        // What it gives the model is the run's own, which the build before wrote as the run
        // started.
        let folder = std::fs::read_dir(home.path.join("framework/runs").join(&id))
            .unwrap()
            .flatten()
            .next()
            .unwrap()
            .path();
        let own = |file: &str| std::fs::read_to_string(folder.join(file)).unwrap();
        let given: facade_scenarios::serde_json::Value =
            facade_scenarios::serde_json::from_str(&stdout(&output)).unwrap_or_default();
        let context = given["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .map(str::to_string);
        let instructions = "instructions.md";
        if hook.contains(" hook instructions muse") || hook.contains(" --cli muse --instructions") {
            assert_eq!(context, Some(own(instructions)), "{cli}'s hook `{hook}`");
        } else if hook.contains(" hook instructions agy") {
            assert_eq!(
                given["injectSteps"][0]["ephemeralMessage"].as_str(),
                Some(own(instructions).as_str()),
                "{cli}'s hook `{hook}`"
            );
        }
    }
    for (cli, name, process) in &runs {
        assert!(
            alive(process) && run(name)["tools_state"] == "available",
            "{cli} after the build before was deleted: {}",
            run(name)
        );
    }
    assert_eq!(takeover_responses(&probe, &[2, 3, 4]).0, devin_relay);
}

/// The hook lines in `text` that run Facade Framework's launcher `facade`: each whole command as a CLI's
/// settings hold it, the string it stands in or its line.
#[cfg(windows)]
fn hook_lines(text: &str, facade: &Path) -> Vec<String> {
    // Inside a JSON string, as the CLIs' files hold them: quoted for Git Bash ('…', Claude Code's
    // hooks) or for cmd.exe (\"…\"), each `\` of the path written `\\`. The line comes back as the
    // shell reads it.
    let path = facade.display().to_string().replace('\\', "\\\\");
    let mut lines = Vec::new();
    let encoded = "powershell.exe -NoProfile -NonInteractive -EncodedCommand ";
    for (start, _) in text.match_indices(encoded) {
        let end = start
            + encoded.len()
            + text[start + encoded.len()..]
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '/' | '='))
                .count();
        let command = &text[start..end];
        if powershell_script(command)
            .is_some_and(|script| script.contains(&facade.display().to_string()))
        {
            lines.push(command.to_string());
        }
    }
    for marker in [format!("'{path}' hook "), format!("\\\"{path}\\\" hook ")] {
        for (at, _) in text.match_indices(&marker) {
            // A string ends at a quote no `\` escapes, or at the end of its line.
            let unescaped_quote = |i: usize| {
                text.as_bytes()[i] == b'\n'
                    || (text.as_bytes()[i] == b'"' && text.as_bytes()[i - 1] != b'\\')
            };
            let start = (1..at)
                .rev()
                .find(|&i| unescaped_quote(i))
                .map_or(0, |i| i + 1);
            let end = (at + 1..text.len())
                .find(|&i| unescaped_quote(i))
                .unwrap_or(text.len());
            lines.push(text[start..end].replace("\\\"", "\"").replace("\\\\", "\\"));
        }
    }
    lines
}

/// The lines in `text` that run `facade` as a hook, each whole between the quotes or line ends
/// around it.
#[cfg(unix)]
fn hook_lines(text: &str, facade: &Path) -> Vec<String> {
    let marker = format!("'{}' hook ", facade.display());
    let bounds = |c: char| c == '"' || c == '\n';
    text.match_indices(&marker)
        .map(|(at, _)| {
            let start = text[..at].rfind(bounds).map_or(0, |bound| bound + 1);
            let end = text[at..].find(bounds).map_or(text.len(), |end| at + end);
            text[start..end].trim().to_string()
        })
        .collect()
}

/// Every file under `folder`, at any depth; none where it does not exist.
fn files_under(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .flatten()
        .flat_map(|entry| {
            if entry.path().is_dir() {
                files_under(&entry.path())
            } else {
                vec![entry.path()]
            }
        })
        .collect()
}

/// The arguments of the Windows command line `line`, split as the C runtime splits them: words
/// between spaces or tabs, quotes around parts of a word, `\"` a quote, and backslashes literal but
/// before a quote, where each pair is one.
#[cfg(windows)]
fn arguments_of(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut in_word, mut backslashes) = (false, false, 0usize);
    for c in line.chars() {
        match c {
            '\\' => {
                backslashes += 1;
                in_word = true;
                continue;
            }
            '"' => {
                word.extend(std::iter::repeat_n('\\', backslashes / 2));
                if backslashes % 2 == 1 {
                    word.push('"');
                } else {
                    quoted = !quoted;
                }
                in_word = true;
            }
            ' ' | '\t' if !quoted => {
                word.extend(std::iter::repeat_n('\\', backslashes));
                if in_word {
                    words.push(std::mem::take(&mut word));
                }
                in_word = false;
            }
            c => {
                word.extend(std::iter::repeat_n('\\', backslashes));
                word.push(c);
                in_word = true;
            }
        }
        backslashes = 0;
    }
    word.extend(std::iter::repeat_n('\\', backslashes));
    if in_word {
        words.push(word);
    }
    words
}
