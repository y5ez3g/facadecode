//! Compatibility across builds, including when a start or resume upgrades a remote machine.

use std::path::Path;
use std::process::Stdio;
#[cfg(unix)]
use std::time::Instant;

#[cfg(unix)]
use facade_scenarios::serde_json::Value;
use facade_scenarios::serde_json::json;
use facade_scenarios::*;

/// `facade status` starts this machine's daemon and wakes each saved machine with the Facade
/// Framework it has: an older build serves as it is, and a machine without one or needing a login
/// is named with the reason.
#[cfg(unix)]
#[test]
fn dapi_15_net_8_25_status_wakes_saved_machines_without_installing() {
    let local = TestHome::new("status-wake-local");
    let older = TestHome::new("status-wake-older");
    let missing = TestHome::new("status-wake-missing");
    let login = TestHome::new("status-wake-login");
    install_machine_ssh(
        &[
            ("laptop", &local),
            ("devbox", &older),
            ("staging", &missing),
            ("gpu", &login),
        ],
        &test_binaries().facade,
    );
    name_machine(&local, "laptop");
    for (destination, peer) in [("devbox", &older), ("staging", &missing), ("gpu", &login)] {
        name_machine(peer, destination);
        add_saved(&local, destination, peer);
    }
    for home in [&local, &older, &missing, &login] {
        home.kill_home_processes();
    }
    // The older machine reports an earlier build and then serves with the tested one.
    let older_build = format!("0.0.0+framework.1700000000.{}", "d".repeat(40));
    let older_program = older.path.join("framework/bin/facade");
    let older_script = format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '%s\\n' 'facade {older_build}'; exit 0; fi\nexec '{}' \"$@\"\n",
        test_binaries().facade.display()
    );
    // The fixture links the home's program to the tested build; replace the link, not its target.
    std::fs::remove_file(&older_program).unwrap();
    install_script(older_program.parent().unwrap(), "facade", &older_script);
    std::fs::remove_file(missing.path.join("framework/bin/facade")).unwrap();
    std::fs::remove_file(missing.user_home().join(".local/bin/facade")).unwrap();
    std::fs::write(login.folder().join("ssh-needs-login"), []).unwrap();
    assert!(local.hello_result().is_none() && older.hello_result().is_none());

    let status = local.run_facade(&["status"]);
    let out = stdout(&status);
    assert_eq!(
        (status.status.code(), stderr(&status).as_str()),
        (Some(0), ""),
        "{out}"
    );
    assert!(out.starts_with("Facade Framework "), "{out}");
    assert!(local.hello_result().is_some(), "status started no daemon");
    assert!(older.hello_result().is_some(), "status did not wake devbox");
    assert!(
        ssh_serves(&older).ends_with("wake\n"),
        "{}",
        ssh_serves(&older)
    );
    assert_eq!(
        std::fs::read_to_string(&older_program).unwrap(),
        older_script,
        "status updated devbox"
    );
    let clis = out
        .split_once("\nAvailable CLIs\n")
        .expect("status lists CLIs")
        .1;
    let row = |name: &str| {
        clis.lines()
            .find(|line| line.split_whitespace().next() == Some(name))
            .unwrap_or_else(|| panic!("no {name} row: {out}"))
            .to_owned()
    };
    assert!(!row("devbox").contains("Could not list CLIs"), "{out}");
    assert!(
        row("staging").contains("Could not list CLIs: Facade Framework is not installed"),
        "{out}"
    );
    assert!(row("gpu").contains("Could not list CLIs: "), "{out}");
    assert!(missing.hello_result().is_none() && login.hello_result().is_none());

    // A start without a CLI lists CLIs as a query: it says why staging cannot list them and
    // installs nothing there.
    let listing = local.run_facade(&["start", "--machine", "staging"]);
    let refused = stderr(&listing);
    // Missing a CLI stays a usage error.
    assert_eq!(listing.status.code(), Some(2), "{refused}");
    assert!(
        refused.starts_with(
            "Error: Could not list the CLIs on \"staging\": Facade Framework is not installed on "
        ) && refused.contains(INSTALLS_IT)
            && refused.contains(
                "  Tip: Specify a CLI to start, for example 'facade start --machine staging codex'."
            ),
        "{refused}"
    );
    assert!(missing.hello_result().is_none());

    // A model's list_agents wakes the machine again to list what it can start.
    older.kill_home_processes();
    assert!(older.hello_result().is_none());
    let mut guest = McpTestClient::spawn(&local, local.command(&test_binaries().mcp));
    let listed = guest.call("list_agents", json!({}));
    assert_eq!(listed["status"], "success", "{listed}");
    assert!(
        older.hello_result().is_some(),
        "list_agents did not wake devbox"
    );
    let devbox = listed["data"]["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|machine| machine["name"] == "devbox")
        .unwrap_or_else(|| panic!("no devbox row: {listed}"))
        .clone();
    assert!(devbox["clis"].is_array(), "{listed}");
    assert_eq!(
        std::fs::read_to_string(&older_program).unwrap(),
        older_script,
        "list_agents updated devbox"
    );
}

/// What a refusal says installs Facade Framework on a machine that has none.
#[cfg(unix)]
const INSTALLS_IT: &str = "Start an agent there over a direct connection, or use the CLI command \
                           'facade machine add' to install it.";

/// A query that names a machine wakes it with the Facade Framework it has and installs nothing:
/// `list --machine` and `resume --machine` list an older build as it is, and for a machine
/// without Facade Framework say that nothing was installed and what installs it. A start there,
/// over the direct connection, still installs.
#[cfg(unix)]
#[test]
fn dapi_15_net_9_11_25_42_ovr_7_sec_40_a_query_that_names_a_machine_installs_nothing() {
    let local = TestHome::new("named-query-local");
    let older = TestHome::new("named-query-older");
    let missing = TestHome::new("named-query-missing");
    install_machine_ssh(
        &[
            ("laptop", &local),
            ("devbox", &older),
            ("staging", &missing),
        ],
        &test_binaries().facade,
    );
    name_machine(&local, "laptop");
    let older_id = name_machine(&older, "devbox");
    add_saved(&local, "devbox", &older);
    name_machine(&missing, "staging");
    add_saved(&local, "staging", &missing);
    for home in [&local, &older, &missing] {
        home.kill_home_processes();
    }
    // The older machine reports an earlier build and then serves with the tested one.
    let older_build = format!("0.0.0+framework.1700000000.{}", "d".repeat(40));
    let older_program = older.path.join("framework/bin/facade");
    let older_script = format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '%s\\n' 'facade {older_build}'; exit 0; fi\nexec '{}' \"$@\"\n",
        test_binaries().facade.display()
    );
    std::fs::remove_file(&older_program).unwrap();
    install_script(older_program.parent().unwrap(), "facade", &older_script);
    let missing_program = missing.path.join("framework/bin/facade");
    std::fs::remove_file(&missing_program).unwrap();
    std::fs::remove_file(missing.user_home().join(".local/bin/facade")).unwrap();

    for command in [
        ["list", "--machine", "devbox"],
        ["resume", "--machine", "devbox"],
    ] {
        older.kill_home_processes();
        assert!(older.hello_result().is_none());
        // The next query must open a new session, which checks the build devbox has.
        assert!(
            wait_until(secs(30), || machine_json(&local, &older_id)
                .is_none_or(|row| row.get("route").is_none())),
            "{}",
            local.daemon_log()
        );
        let listed = local.run_facade(&command);
        assert_eq!(
            listed.status.code(),
            Some(0),
            "{command:?}: {}{}",
            stdout(&listed),
            stderr(&listed)
        );
        assert!(
            older.hello_result().is_some(),
            "{command:?} did not wake devbox"
        );
        assert!(
            ssh_serves(&older).ends_with("wake\n"),
            "{}",
            ssh_serves(&older)
        );
        assert_eq!(
            std::fs::read_to_string(&older_program).unwrap(),
            older_script,
            "{command:?} updated devbox"
        );
    }

    for command in [
        ["list", "--machine", "staging"],
        ["resume", "--machine", "staging"],
    ] {
        let refused = local.run_facade(&command);
        let said = stderr(&refused);
        assert_eq!(refused.status.code(), Some(1), "{command:?}: {said}");
        assert!(
            said.starts_with("Error: Facade Framework is not installed on ")
                && said.ends_with(&format!("; nothing was installed. {INSTALLS_IT}\n")),
            "{command:?}: {said}"
        );
        assert!(missing.hello_result().is_none());
        assert!(
            !missing_program.exists(),
            "{command:?} installed on staging"
        );
    }

    // A start installs on the machine without Facade Framework and upgrades the older one; the
    // fixture has no download for either.
    for machine in ["staging", "devbox"] {
        older.kill_home_processes();
        let start = local.run_facade(&["start", "-d", "--machine", machine, "fake"]);
        let said = stderr(&start);
        assert_eq!(start.status.code(), Some(1), "{machine}: {said}");
        assert!(
            said.contains("Could not download Facade Framework installer.")
                && said.contains(&format!(" manually on {machine}, run:")),
            "{machine}: {said}"
        );
    }
}

/// Operations on an agent already running on an older machine wake it with the build it has: a
/// send and an Attach work, and nothing upgrades it.
#[cfg(unix)]
#[test]
fn dapi_15_life_6_net_29_ovr_7_operations_on_an_older_machine_s_agent_do_not_upgrade_it() {
    let local = TestHome::new("older-ops-local");
    let older = TestHome::new("older-ops-devbox");
    install_machine_ssh(
        &[("laptop", &local), ("devbox", &older)],
        &test_binaries().facade,
    );
    name_machine(&local, "laptop");
    name_machine(&older, "devbox");
    let worker = older.start_fake("worker");
    add_saved(&local, "devbox", &older);
    // From now on devbox reports an earlier build and then serves with the tested one.
    let older_build = format!("0.0.0+framework.1700000000.{}", "d".repeat(40));
    let older_program = older.path.join("framework/bin/facade");
    let older_script = format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '%s\\n' 'facade {older_build}'; exit 0; fi\nexec '{}' \"$@\"\n",
        test_binaries().facade.display()
    );
    std::fs::remove_file(&older_program).unwrap();
    install_script(older_program.parent().unwrap(), "facade", &older_script);

    // Each operation opens a new session, which checks the build devbox has.
    local.kill_home_processes();
    local.run_facade_ok(&["send", &worker.address, "from laptop"]);
    assert_eq!(
        std::fs::read_to_string(&older_program).unwrap(),
        older_script,
        "the send upgraded devbox"
    );

    local.kill_home_processes();
    let mut viewer = TestTerminal::spawn(
        local
            .command(&test_binaries().facade)
            .args(["attach", &worker.address]),
        100,
        30,
    );
    assert!(
        viewer.wait_for(LOADED_TIMEOUT, |screen| screen.contains("❯")),
        "{}",
        viewer.text()
    );
    viewer.send(b"\x1d");
    assert!(
        viewer
            .wait_exit(LOADED_TIMEOUT)
            .is_some_and(|status| status.success())
    );
    assert_eq!(
        std::fs::read_to_string(&older_program).unwrap(),
        older_script,
        "the Attach upgraded devbox"
    );
}

/// Only the machine a start runs on, reached directly, is installed. A start through another
/// machine to one without Facade Framework fails, says so and what installs it, and installs
/// nothing there.
#[cfg(unix)]
#[test]
fn dapi_36_net_9_10_ovr_7_sec_40_a_start_through_another_machine_installs_nothing_behind_it() {
    let origin = TestHome::new("hop-install-origin");
    let middle = TestHome::new("hop-install-middle");
    let provider = TestHome::new("hop-install-provider");
    install_machine_ssh(
        &[
            ("origin", &origin),
            ("middle", &middle),
            ("provider", &provider),
        ],
        &test_binaries().facade,
    );
    name_machine(&origin, "origin");
    let middle_id = name_machine(&middle, "middle");
    let provider_id = name_machine(&provider, "provider");
    add_saved(&middle, "provider", &provider);
    wait_for_route(&middle, &provider_id, &[&provider_id]);
    add_saved(&origin, "middle", &middle);
    wait_for_route(&origin, &provider_id, &[&middle_id, &provider_id]);

    // Provider loses its installation and its session, so the start must reach it again by SSH.
    provider.kill_home_processes();
    let provider_program = provider.path.join("framework/bin/facade");
    std::fs::remove_file(&provider_program).unwrap();
    std::fs::remove_file(provider.user_home().join(".local/bin/facade")).unwrap();
    assert!(
        wait_until(secs(30), || machine_json(&origin, &provider_id)
            .is_none_or(|row| row.get("route").is_none())),
        "{}",
        origin.daemon_log()
    );

    let started = origin.run_facade(&["start", "-d", "--machine", "provider", "fake"]);
    let said = stderr(&started);
    assert_eq!(started.status.code(), Some(1), "{said}");
    assert!(
        said.starts_with(
            "Error: Could not start \"fake\" on provider. Facade Framework is not installed on "
        ) && said.contains(&format!("; nothing was installed. {INSTALLS_IT}"))
            && !said.contains("download"),
        "{said}"
    );
    assert!(
        !provider_program.exists(),
        "the start installed on provider"
    );
    assert!(provider.hello_result().is_none());
}

/// `machine connect` only wakes the other machine with the Facade Framework it has: an older build
/// connects as it is, and a home without Facade Framework is refused with what installs it, and
/// nothing is installed. `machine add` still installs over its direct route.
#[cfg(unix)]
#[test]
fn dapi_15_37_net_34_ovr_7_shell_19_a_foreground_connection_installs_nothing() {
    let local = TestHome::new("connect-install-local");
    let older = TestHome::new("connect-install-older");
    let missing = TestHome::new("connect-install-missing");
    install_machine_ssh(
        &[
            ("laptop", &local),
            ("devbox", &older),
            ("staging", &missing),
        ],
        &test_binaries().facade,
    );
    name_machine(&local, "laptop");
    let older_id = name_machine(&older, "devbox");
    name_machine(&missing, "staging");
    for home in [&older, &missing] {
        home.kill_home_processes();
    }
    // The older machine reports an earlier build and then serves with the tested one.
    let older_build = format!("0.0.0+framework.1700000000.{}", "d".repeat(40));
    let older_program = older.path.join("framework/bin/facade");
    let older_script = format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '%s\\n' 'facade {older_build}'; exit 0; fi\nexec '{}' \"$@\"\n",
        test_binaries().facade.display()
    );
    std::fs::remove_file(&older_program).unwrap();
    install_script(older_program.parent().unwrap(), "facade", &older_script);
    let missing_program = missing.path.join("framework/bin/facade");
    std::fs::remove_file(&missing_program).unwrap();
    std::fs::remove_file(missing.user_home().join(".local/bin/facade")).unwrap();

    let link = MachineLink::open(&local, "devbox", &older);
    wait_for_route(&local, &older_id, &[&older_id]);
    assert_eq!(
        std::fs::read_to_string(&older_program).unwrap(),
        older_script,
        "connect upgraded devbox"
    );
    drop(link);

    let home = missing.path.to_str().unwrap();
    let refused = local.run_facade(&["machine", "connect", "--home", home, "staging"]);
    let said = stderr(&refused);
    assert_eq!(refused.status.code(), Some(1), "{said}");
    assert!(
        said.contains(&format!(
            "Facade Framework is not installed on staging. 'facade machine connect' can only start \
             an existing installation.\n  Tip: Please install it with 'facade machine add --home \
             {home} staging'."
        )),
        "{said}"
    );
    assert!(!missing_program.exists(), "connect installed on staging");
    assert!(missing.hello_result().is_none());

    // An add over its direct route still installs; the fixture has no download for it.
    let added = local.run_facade(&["machine", "add", "--home", home, "staging"]);
    let said = stderr(&added);
    assert_eq!(added.status.code(), Some(1), "{said}");
    assert!(
        said.contains("Could not install Facade Framework ")
            && said.contains(" manually on staging, please run:"),
        "{said}"
    );
}

/// laptop with a saved connection to devbox, which runs an older build with an agent of its own.
#[cfg(unix)]
struct OlderDevbox {
    local: TestHome,
    devbox: TestHome,
    devbox_id: String,
    /// The tested build, which an upgrade selects.
    current: Value,
    older: String,
    /// devbox's program, which plays the older build.
    program: std::path::PathBuf,
    running: TestAgent,
}

#[cfg(unix)]
impl OlderDevbox {
    fn open(name: &str) -> Self {
        let local = TestHome::new(&format!("{name}-local"));
        let devbox = TestHome::new(&format!("{name}-devbox"));
        install_machine_ssh(
            &[("laptop", &local), ("devbox", &devbox)],
            &test_binaries().facade,
        );
        name_machine(&local, "laptop");
        let devbox_id = name_machine(&devbox, "devbox");
        add_saved(&local, "devbox", &devbox);
        let current = devbox.hello_result().unwrap()["build"].clone();

        // From now on devbox runs an older build, with an agent of its own.
        local.kill_home_processes();
        devbox.kill_home_processes();
        std::fs::remove_dir_all(devbox.path.join("framework/bin")).unwrap();
        // A development build, which the tested one can replace (LIFE-43).
        let older = "0.0.0+framework.dev".to_string();
        let played = devbox.folder().join("older-build");
        let program = install_script(
            &played,
            "facade",
            &format!(
                "#!/bin/sh\nFACADE_TEST_BUILD='{older}' FACADE_TEST_PROGRAM=\"$0\" exec '{}' \"$@\"\n",
                test_binaries().facade.display()
            ),
        );
        install_program(&played, "facade-mcp", &test_binaries().mcp);
        let selected = devbox
            .command(&program)
            .args(["daemon", "--install-only"])
            .output()
            .unwrap();
        assert!(selected.status.success(), "{}", stderr(&selected));
        let started = devbox
            .command(&program)
            .args(["start", "-d", "--name", "running", "fake"])
            .output()
            .unwrap();
        assert!(started.status.success(), "{}", stderr(&started));
        let running = devbox.started_agent(&stdout(&started));
        assert_eq!(devbox.hello_result().unwrap()["build"], older.as_str());
        Self {
            local,
            devbox,
            devbox_id,
            current,
            older,
            program,
            running,
        }
    }

    /// An agent that ran on devbox's older build, with a session, and ended.
    fn ended_agent(&self, name: &str) -> TestAgent {
        let session = "77bc3b1c-ba9c-41c3-9043-1a5c63e71b77";
        let started = self
            .devbox
            .command(&self.program)
            .args(["start", "-d", "--name", name, "fake"])
            .env("FAKECLI_SESSION", session)
            .output()
            .unwrap();
        assert!(started.status.success(), "{}", stderr(&started));
        let agent = self.devbox.started_agent(&stdout(&started));
        assert!(wait_until(LOADED_TIMEOUT, || self
            .devbox
            .inspect_agent(&agent.address)["agent"]["session"]
            == session));
        let stopped = self
            .devbox
            .command(&self.program)
            .args(["stop", &agent.address])
            .output()
            .unwrap();
        assert!(stopped.status.success(), "{}", stderr(&stopped));
        agent
    }

    /// Opens laptop's session to devbox with a query, which uses the build devbox has.
    fn connect(&self) {
        self.local.run_facade_ok(&["list", "--machine", "devbox"]);
        wait_for_route(&self.local, &self.devbox_id, &[&self.devbox_id]);
    }

    /// devbox's installer selects the tested build, which takes over its services. Without it,
    /// the SSH fixture has no download.
    fn install_succeeds(&self) {
        install_script(
            &self.devbox.folder().join("fixture-bin"),
            "curl",
            &format!(
                "#!/bin/sh\nprintf '%s' \"exec '{}' daemon --takeover\"\nprintf 200\n",
                test_binaries().facade.display()
            ),
        );
    }

    fn start(&self, name: &str) -> std::process::Output {
        self.local
            .run_facade(&["start", "-d", "--machine", "devbox", "--name", name, "fake"])
    }

    fn build(&self) -> Value {
        self.devbox.hello_result().unwrap()["build"].clone()
    }
}

/// A start onto a machine that is already connected but runs an older build first upgrades it
/// over its saved connection, through the installer, which takes over its services; the start then
/// runs there, and the agents already running there keep running.
#[cfg(unix)]
#[test]
fn dapi_44_net_9_48_ovr_7_start_58_a_start_upgrades_an_older_machine_it_is_already_connected_to() {
    let machines = OlderDevbox::open("upgrade-connected");
    machines.connect();
    machines.install_succeeds();
    let fresh = machines.start("fresh");
    assert_eq!(
        fresh.status.code(),
        Some(0),
        "{}{}\n{}",
        stdout(&fresh),
        stderr(&fresh),
        machines.devbox.daemon_log()
    );
    assert_eq!(machines.build(), machines.current);
    assert!(
        alive(&machines.running.process),
        "{}",
        machines.devbox.daemon_log()
    );
    assert!(machines.devbox.agent_from_watch("fresh").is_some());
}

/// An upgrade that fails fails the start with the install's own error and runs nothing on the
/// older build. The open session still serves queries and Attach, and a later start tries again.
#[cfg(unix)]
#[test]
fn dapi_44_net_49_ovr_7_a_start_whose_upgrade_fails_says_why_and_the_open_session_still_serves() {
    let machines = OlderDevbox::open("upgrade-fails");
    machines.connect();
    let refused = machines.start("fresh");
    let said = stderr(&refused);
    assert_eq!(refused.status.code(), Some(1), "{said}");
    assert!(
        said.contains("Could not download Facade Framework installer.")
            && said.contains(" manually on devbox, run:"),
        "{said}"
    );
    assert_eq!(machines.build(), machines.older.as_str());
    assert!(machines.devbox.agent_from_watch("fresh").is_none());

    let listed = machines.local.run_facade(&["list", "--machine", "devbox"]);
    assert_eq!(listed.status.code(), Some(0), "{}", stderr(&listed));
    assert!(stdout(&listed).contains("running"), "{}", stdout(&listed));
    let mut viewer = TestTerminal::spawn(
        machines
            .local
            .command(&test_binaries().facade)
            .args(["attach", &machines.running.address]),
        100,
        30,
    );
    assert!(
        viewer.wait_for(LOADED_TIMEOUT, |screen| screen.contains("❯")),
        "{}",
        viewer.text()
    );
    viewer.send(b"\x1d");
    assert!(
        viewer
            .wait_exit(LOADED_TIMEOUT)
            .is_some_and(|status| status.success())
    );

    machines.install_succeeds();
    let fresh = machines.start("fresh");
    assert_eq!(fresh.status.code(), Some(0), "{}", stderr(&fresh));
    assert_eq!(machines.build(), machines.current);
    assert!(alive(&machines.running.process));
}

/// A resume onto a machine that is already connected but runs an older build upgrades it first,
/// as a start does, and the agents already running there keep running.
#[cfg(unix)]
#[test]
fn a_resume_upgrades_an_older_machine_it_is_already_connected_to() {
    let machines = OlderDevbox::open("upgrade-resume");
    let ada = machines.ended_agent("Ada");
    machines.connect();
    machines.install_succeeds();
    let resumed = machines.local.run_facade(&["resume", "-d", &ada.address]);
    assert_eq!(
        resumed.status.code(),
        Some(0),
        "{}{}\n{}",
        stdout(&resumed),
        stderr(&resumed),
        machines.devbox.daemon_log()
    );
    assert_eq!(machines.build(), machines.current);
    assert!(
        alive(&machines.running.process),
        "{}",
        machines.devbox.daemon_log()
    );
}

/// A start that joins a weaker connection attempt under way, here a query's, still upgrades the
/// older machine once that attempt connects, rather than running on its build.
#[cfg(unix)]
#[test]
fn dapi_44_net_13_50_ovr_7_a_start_behind_a_query_s_connection_still_upgrades_the_older_machine() {
    let machines = OlderDevbox::open("upgrade-race");
    machines.install_succeeds();
    // laptop's daemon marks when the start waits behind the query's connection.
    machines
        .local
        .start_facade_with(&[("FACADE_TEST_GATES", "marks")]);
    let behind = machines
        .local
        .path
        .join("framework/reached-wake-behind-weaker-attempt");
    // Hold devbox's SSH logins so the query's connection is still under way when the start comes.
    let hold = machines.devbox.folder().join("ssh-hold");
    std::fs::write(&hold, []).unwrap();
    let earlier_attempts = ssh_attempts(&machines.devbox);
    let query = machines
        .local
        .command(&test_binaries().facade)
        .args(["list", "--machine", "devbox"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    assert!(
        wait_until(LOADED_TIMEOUT, || ssh_attempts(&machines.devbox)
            != earlier_attempts),
        "the query did not dial devbox"
    );
    let start = machines
        .local
        .command(&test_binaries().facade)
        .args([
            "start",
            "-d",
            "--machine",
            "devbox",
            "--name",
            "fresh",
            "fake",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    assert!(
        wait_until(secs(30), || behind.exists()),
        "the start did not wait behind the query's connection: {}",
        machines.local.daemon_log()
    );
    std::fs::remove_file(&hold).unwrap();
    let queried = query.wait_with_output().unwrap();
    assert_eq!(queried.status.code(), Some(0));
    let started = start.wait_with_output().unwrap();
    assert_eq!(
        started.status.code(),
        Some(0),
        "{}{}",
        stdout(&started),
        stderr(&started)
    );
    assert_eq!(machines.build(), machines.current);
    assert!(
        alive(&machines.running.process),
        "{}",
        machines.devbox.daemon_log()
    );
}

/// NET-12, NET-46, NET-47, NET-53, NET-54 and NET-55. Uses the named build artifacts.
#[cfg(unix)]
#[test]
#[ignore = "requires Facade Framework 0.0.1 and 0.0.2 binaries in FACADE_TEST_RELEASE_001 and FACADE_TEST_RELEASE_002"]
fn released_builds_keep_saved_cold_dials_compatible() {
    let release = |name| {
        let path = std::path::PathBuf::from(std::env::var_os(name).expect(name));
        assert!(path.is_absolute() && path.is_file(), "{path:?}");
        path
    };
    let programs = test_binaries();
    let builds = [
        release("FACADE_TEST_RELEASE_001"),
        release("FACADE_TEST_RELEASE_002"),
        programs.facade.clone(),
    ];
    for (caller, peer) in [(0, 1), (1, 0), (0, 2), (2, 0), (1, 2), (2, 1)] {
        let (caller_program, peer_program) = (&builds[caller], &builds[peer]);
        let front = TestHome::new("released-caller");
        let remote = TestHome::new("released-peer");
        install_machine_ssh_with_programs(&[
            ("caller", &front, caller_program),
            ("peer", &remote, peer_program),
        ]);
        run_using_ok(&front, caller_program, &["machine", "list"]);
        run_using_ok(&remote, peer_program, &["machine", "list"]);
        let caller_hello = front.hello_result().unwrap();
        let peer_hello = remote.hello_result().unwrap();
        assert_eq!(caller_hello["api_version"], 1);
        assert_eq!(peer_hello["api_version"], 1);
        let caller_build = caller_hello["build"].as_str().unwrap();
        let peer_build = peer_hello["build"].as_str().unwrap();
        assert_eq!(
            facade_base::build::compare(caller_build, peer_build),
            Some(caller.cmp(&peer)),
            "{caller_build} versus {peer_build}"
        );
        let caller_id = caller_hello["machine_id"].as_str().unwrap();
        let peer_id = peer_hello["machine_id"].as_str().unwrap();
        // Save a route through v1 so setup can keep each home's original installed build.
        let link = ObservedMachineLink::handoff(
            &front,
            &remote,
            json!({
                "kind": "saved",
                "transport": { "kind": "ssh", "ssh_destination": "peer", "remote_home": remote.path },
                "expected_machine_id": peer_id,
            }),
            None,
            None,
            None,
        );
        observed_frame(&link.from_front, "saved connection", |frame| {
            frame["method"] == "connected"
        });
        drop(link);
        front.kill_home_processes();

        let selector = peer_id.replace('-', "");
        let result = run_using(&front, caller_program, &["list", "--machine", &selector]);
        let said = stderr(&result);
        if caller > peer {
            assert!(
                result.status.success(),
                "{caller_build} → {peer_build}: {said}"
            );
            let caller_selector = caller_id.replace('-', "");
            run_using_ok(
                &remote,
                peer_program,
                &["list", "--machine", &caller_selector],
            );
            assert!(
                ssh_attempts(&front).is_empty(),
                "the older peer reused the open link"
            );
            for (home, holder) in [(&front, peer_id), (&remote, caller_id)] {
                let (viewer, watch) = editor_agent_watch(home);
                assert_eq!(synced_agent_records(&viewer, &watch, holder), json!([]));
            }
        } else {
            assert_eq!(result.status.code(), Some(1), "{said}");
            assert!(said.contains("newer than local build"), "{said}");
        }
        assert_eq!(remote.hello_result().unwrap()["build"], peer_build);
        assert_eq!(ssh_attempts(&remote).lines().count(), 1);
        println!(
            "v1 cold dial {caller_build} → {peer_build} returned {:?}",
            result.status.code()
        );

        if caller == 2 || peer == 2 {
            front.kill_home_processes();
            let reopened = TestHome::new("reopen-released-store");
            let source = front.path.join("framework");
            let target = reopened.path.join("framework");
            std::fs::create_dir_all(&target).unwrap();
            for file in ["facade.db", "facade.db-wal"] {
                if source.join(file).is_file() {
                    std::fs::copy(source.join(file), target.join(file)).unwrap();
                }
            }
            // The other build opens the stopped store using its own launcher and service.
            run_using_ok(&reopened, peer_program, &["machine", "list"]);
            let hello = reopened.hello_result().unwrap();
            assert_eq!(hello["machine_id"], caller_id);
            assert_eq!(hello["build"], peer_build);
            let local = machine_json(&reopened, caller_id).expect("the reopened local roster row");
            let connection = saved_ssh(&local, caller_id, peer_id);
            assert_eq!(connection["transport"]["ssh_destination"], "peer");
            println!("store from {caller_build} reopened by {peer_build}");
        }
    }
}

/// START-63: a pending launch's progress is relayed over the same two-hop machine route.
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "uses a smaller startup limit in the test daemon"
)]
fn queued_start_progress_reaches_its_caller_through_a_machine() {
    startup_progress_through(None);
}

/// START-63 and ENG-9: an actual prior build recognizes the start and replies to the new
/// progress request with method_not_found. The original start still succeeds.
#[cfg(unix)]
#[test]
#[ignore = "requires the 0.0.3 facade program in FACADE_TEST_RELEASE_003"]
fn a_prior_intermediary_ignores_startup_progress_and_keeps_the_start() {
    let path = std::env::var_os("FACADE_TEST_RELEASE_003").expect("FACADE_TEST_RELEASE_003");
    startup_progress_through(Some(Path::new(&path)));
}

fn startup_progress_through(prior: Option<&Path>) {
    let first = TestHome::new("start-progress-origin");
    let middle = TestHome::new("start-progress-middle");
    let target = TestHome::new("start-progress-target");
    std::fs::write(
        target.path.join("facade.json"),
        json!({ "clis": { "fake": { "type": "fake", "program": test_binaries().fakecli } } })
            .to_string(),
    )
    .unwrap();
    name_machine(&first, "source");
    let middle_id = if let Some(program) = prior {
        run_using_ok(&middle, program, &["daemon", "--detach"]);
        let hello = middle.hello_result().unwrap();
        assert!(
            hello["build"].as_str().unwrap().contains("05c12ec94"),
            "{hello}"
        );
        hello["machine_id"].as_str().unwrap().to_owned()
    } else {
        name_machine(&middle, "middle")
    };
    target.start_facade_with(&[("FACADE_TEST_START_LIMIT", "2")]);
    let target_id = name_machine(&target, "target");
    let _origin = ObservedMachineLink::open(&first, &middle);
    let relay = ObservedMachineLink::open(&middle, &target);
    wait_for_route(&first, &target_id, &[&middle_id, &target_id]);
    let size = json!({ "cols": 80, "rows": 24 });
    let mut hold = connect(&target);
    let starts: Vec<u64> = (0..2)
        .map(|slot| {
            hold.send(
                "call",
                json!({
                    "op": "agent.start", "args": {
                        "cli": "fake", "folder": target.project, "size": size,
                        "name": format!("using-slot-{slot}"),
                        "env": { "FAKECLI_MCP_DELAY_MS": "120000" },
                    }
                }),
            )
        })
        .collect();
    let mut holders = Vec::new();
    for id in starts {
        let reply = hold.wait_for_response(id, LOADED_TIMEOUT).unwrap();
        holders.push(
            reply["result"]["agent"]["reference"]["agent_id"]
                .as_str()
                .unwrap_or_else(|| panic!("expected one of the starting agents: {reply}"))
                .to_owned(),
        );
    }

    let mut client = connect(&first);
    let mut observer = connect(&first);
    let call = client.send("call", json!({
        "op": "agent.start", "args": {
            "cli": "fake", "name": "waiting-for-target", "folder": target.project, "size": size,
            "scope": { "kind": "machine", "machine": format!("id:{}", target_id.replace('-', "")) },
            "request_id": "queued-start-through-intermediary",
        }
    }));
    let forwarded = observed_frame(&relay.from_front, "the routed launch", |frame| {
        frame["params"]["params"]["args"]["request_id"] == "queued-start-through-intermediary"
    });
    let notice = observed_frame(
        &relay.from_peer,
        "the separated progress request",
        |frame| frame["method"] == "start_queued",
    );
    assert_eq!(
        notice["params"],
        json!({ "id": forwarded["id"], "limit": 2 })
    );
    assert_ne!(notice["id"], forwarded["id"]);
    let progress_reply = observed_frame(&relay.from_front, "the reply to progress", |frame| {
        frame["id"] == notice["id"] && frame.get("method").is_none()
    });
    if prior.is_some() {
        assert_eq!(progress_reply["error"]["code"], -32601, "{progress_reply}");
    } else {
        assert_eq!(progress_reply["result"], json!({}), "{progress_reply}");
        assert!(wait_until(secs(5), || client.start_notices()
            == [json!({ "id": call, "limit": 2 })]));
    }
    assert!(observer.call_ok("agent.list", json!({})).is_object());
    assert!(observer.start_notices().is_empty());
    assert!(target.listed_agent("waiting-for-target").is_none());
    target.run_facade_ok(&["stop", &holders[0]]);
    let final_reply = client.wait_for_response(call, LOADED_TIMEOUT).unwrap();
    assert_eq!(
        final_reply["result"]["agent"]["name"], "waiting-for-target",
        "{final_reply}"
    );
    if prior.is_some() {
        assert!(client.start_notices().is_empty());
    }
}

/// DAPI-6 and DAPI-21: a routed stop reports the complete acceptance before its final reply.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the debug keeper gate")]
fn stop_progress_reaches_its_caller_through_a_machine() {
    stop_progress_through(None);
}

/// DAPI-6, DAPI-13 and DAPI-21: older machines keep their final stop receipt and actual list.
#[cfg(unix)]
#[test]
#[ignore = "requires the 0.0.2 and 0.0.3 facade programs in FACADE_TEST_RELEASE_002 and FACADE_TEST_RELEASE_003"]
fn prior_machines_keep_their_final_stop_receipt() {
    for (release, revision) in [
        ("FACADE_TEST_RELEASE_002", "6c0af2e00"),
        ("FACADE_TEST_RELEASE_003", "05c12ec94"),
    ] {
        let prior = std::path::PathBuf::from(std::env::var_os(release).expect(release));
        stop_progress_through(Some((&prior, revision)));
        legacy_local_stops(&prior, revision);
        println!(
            "{release} {revision}: old holder, intermediary, list and Shell kept their respective receipts"
        );
    }
}

fn stop_progress_through(prior: Option<(&Path, &str)>) {
    let source = TestHome::new("stop-progress-source");
    let middle = TestHome::new("stop-progress-middle");
    let target = TestHome::new("stop-progress-target");
    let middle_id = if let Some((program, revision)) = prior {
        middle.add_custom_cli("probe", &test_binaries().fakecli);
        run_using_ok(
            &middle,
            program,
            &["start", "-d", "-n", "old-holder", "probe"],
        );
        let hello = middle.hello_result().unwrap();
        assert!(
            hello["build"].as_str().unwrap().contains(revision),
            "{hello}"
        );
        hello["machine_id"].as_str().unwrap().to_owned()
    } else {
        name_machine(&middle, "middle")
    };

    name_machine(&source, "source");
    target.start_facade_with(&[("FACADE_TEST_GATES", "before-keeper-stop")]);
    let target_id = name_machine(&target, "target");
    let _origin = ObservedMachineLink::open(&source, &middle);
    let relay = ObservedMachineLink::open(&middle, &target);
    wait_for_route(&source, &target_id, &[&middle_id, &target_id]);
    let local = source.start_fake("local-worker");
    let remote = target.start_fake("remote-worker");
    assert!(wait_until(LOADED_TIMEOUT, || source
        .listed_agent("remote-worker")
        .is_some()));
    let mut client = connect(&source);
    let call = client.send(
        "call",
        json!({"op": "agent.stop", "args": {"selection": {
            "kind": "targets", "targets": [&local.address, &remote.address]
        }}}),
    );

    let forwarded = observed_frame(&relay.from_front, "the forwarded stop", |frame| {
        forwards_call(frame, "agent.stop")
    });
    let notice = observed_frame(&relay.from_peer, "the holder's stop progress", |frame| {
        frame["method"] == "stop_accepted"
    });
    assert_eq!(notice["params"]["id"], forwarded["id"]);
    assert_ne!(notice["id"], forwarded["id"]);
    assert_eq!(notice["params"]["result"]["items"][0]["status"], "accepted");
    let progress_reply =
        observed_frame(&relay.from_front, "the separate progress reply", |frame| {
            frame.get("method").is_none() && frame["id"] == notice["id"]
        });
    assert!(source.listed_agent("remote-worker").is_none());
    assert!(alive(&remote.process));
    let remote_status = if prior.is_some() {
        assert_eq!(progress_reply["error"]["code"], -32601, "{progress_reply}");
        assert!(middle.listed_agent("remote-worker").is_some());
        assert!(client.stop_notices().is_empty());
        "ended"
    } else {
        assert_eq!(progress_reply["result"], json!({}), "{progress_reply}");
        assert!(middle.listed_agent("remote-worker").is_none());
        assert!(wait_until(LOADED_TIMEOUT, || client.stop_notices().len() == 1));
        assert_eq!(
            client.stop_notices()[0]["result"]["items"][1]["status"],
            "accepted"
        );
        "accepted"
    };

    target.release_gate("before-keeper-stop");
    let reply = client.wait_for_response(call, LOADED_TIMEOUT).unwrap();
    assert_eq!(reply["result"]["items"][1]["status"], "stopped", "{reply}");
    assert_eq!(
        reply["result"]["items"][1]["agent"]["state"], "ended",
        "{reply}"
    );
    let receipts = client.stop_notices();
    assert_eq!(receipts.len(), 1, "{receipts:?}");
    assert_eq!(receipts[0]["id"], call);
    let items = receipts[0]["result"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["status"], "accepted");
    assert_eq!(items[1]["status"], remote_status);
    assert!(!alive(&remote.process));

    if let Some((program, revision)) = prior {
        let old_address = middle.listed_agent("old-holder").unwrap()["address"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            source
                .run_facade_ok(&["stop", &old_address])
                .starts_with("Stopped old-holder ")
        );
        let caller = source.start_fake("mcp-caller");
        run_using_ok(&middle, program, &["start", "-d", "-n", "old-mcp", "probe"]);
        let listed = middle.listed_agent("old-mcp").unwrap();
        let address = listed["address"].as_str().unwrap();
        let mut mcp = McpTestClient::open(&source, &caller.id);
        let stopped = mcp.call("stop_agent", json!({"agent": address}));
        assert_eq!(stopped["status"], "success", "{stopped}");
        assert_eq!(stopped["data"], json!({"id": address, "state": "ended"}));
        middle.wait_for_agent_end("old-mcp");
        drop(mcp);
        let hello = middle.hello_result().unwrap();
        assert!(
            hello["build"].as_str().unwrap().contains(revision),
            "{hello}"
        );
    }
}

#[cfg(unix)]
fn legacy_local_stops(prior: &Path, revision: &str) {
    use facade_base::api_v1::{daemon as wire, daemon_client::DaemonClient};
    use facade_base::time::iso_now;

    let newer = TestHome::new("old-shell-local-stop");
    newer.start_facade_with(&[("FACADE_TEST_GATES", "before-keeper-stop")]);
    let old_shell_version = run_using_ok(&newer, prior, &["--version"]);
    assert!(old_shell_version.contains(revision), "{old_shell_version}");
    let agent = newer.start_fake("old-shell-worker");
    let started_at = iso_now();
    let before = newer.hello_result().unwrap();
    let mut old_shell = newer
        .command(prior)
        .args(["stop", &agent.address])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let source_pid = old_shell.id();
    newer.wait_for_gate("before-keeper-stop");
    let observed_at = iso_now();
    let waiting = newer.hello_result().unwrap();
    assert!(old_shell.try_wait().unwrap().is_none());
    assert!(alive(&agent.process));
    let mut terminal = connect(&newer);
    let repeat = terminal.send(
        "call",
        json!({"op":"agent.stop", "args":{
            "selection":{"kind":"targets", "targets":[&agent.address]}
        }}),
    );
    assert!(wait_until(LOADED_TIMEOUT, || terminal.stop_notices().len() == 1));
    let accepted = terminal.stop_notices()[0].clone();
    assert_eq!(accepted["id"], repeat);
    assert_eq!(
        accepted["result"]["items"][0]["agent"]["name"],
        "old-shell-worker"
    );
    newer.release_gate("before-keeper-stop");
    let reply = old_shell.wait_with_output().unwrap();
    assert!(reply.status.success(), "{}", stderr(&reply));
    assert_eq!(
        stdout(&reply).trim(),
        format!("Stopped old-shell-worker ({}).", agent.address)
    );
    let final_reply = terminal.wait_for_response(repeat, LOADED_TIMEOUT).unwrap();
    let item = &final_reply["result"]["items"][0];
    assert_eq!(item["status"], "stopped", "{item}");
    assert_eq!(item["agent"]["name"], "old-shell-worker", "{item}");
    let ended = newer.inspect_agent(&agent.address);
    assert_eq!(item["exit"], ended["agent"]["exit"], "{item}");
    assert!(!alive(&agent.process));
    let after = newer.hello_result().unwrap();
    for hello in [&waiting, &after] {
        assert_eq!(hello["build"], before["build"]);
        assert_eq!(hello["pid"], before["pid"]);
    }
    println!(
        "{}",
        json!({ "direction": "old Shell to newer daemon", "source_build": old_shell_version.trim(),
            "source_pid": source_pid, "admission": accepted, "final_dapi": item,
            "started_at": started_at, "while_waiting_at": observed_at, "finished_at": iso_now(),
            "before": {"build":before["build"],"pid":before["pid"]},
            "while_waiting": {"build":waiting["build"],"pid":waiting["pid"]},
            "after": {"build":after["build"],"pid":after["pid"]},
            "receipt": stdout(&reply).trim() })
    );

    let older = TestHome::new("new-shell-local-stop");
    older.add_custom_cli("probe", &test_binaries().fakecli);
    run_using_ok(
        &older,
        prior,
        &["start", "-d", "-n", "direct-client", "probe"],
    );
    let first = older.listed_agent("direct-client").unwrap();
    let before = older.hello_result().unwrap();
    assert!(
        before["build"].as_str().unwrap().contains(revision),
        "{before}"
    );
    let started_at = iso_now();
    let mut direct = DaemonClient::connect(
        &older.daemon_socket(),
        Instant::now() + LOADED_TIMEOUT,
        &mut |_| true,
    )
    .unwrap()
    .expect("the old local daemon's v1 socket");
    let receipt = direct
        .call_stop(wire::StopArgs {
            selection: wire::StopSelection::Targets {
                targets: vec![wire::AgentTarget::Selector(
                    first["address"].as_str().unwrap().into(),
                )],
            },
        })
        .unwrap();
    assert!(matches!(
        receipt.items[0].outcome,
        wire::StopAcceptance::Ended { .. }
    ));
    older.wait_for_agent_end("direct-client");
    let first_end = older.inspect_agent(first["address"].as_str().unwrap());
    let wire::StopAcceptance::Ended { exit } = &receipt.items[0].outcome else {
        unreachable!("a legacy local daemon only sends the final stop response");
    };
    assert_eq!(json!(exit), first_end["agent"]["exit"]);
    let after = older.hello_result().unwrap();
    assert_eq!(after["build"], before["build"]);
    assert_eq!(after["pid"], before["pid"]);
    println!(
        "{}",
        json!({ "direction": "candidate v1 client directly to old daemon", "source_build": facade_base::build::id(),
            "source_pid": std::process::id(), "exit": exit,
            "started_at": started_at, "finished_at": iso_now(),
            "before": {"build":before["build"],"pid":before["pid"]},
            "after": {"build":after["build"],"pid":after["pid"]}, "receipt": "ended" })
    );
    drop(direct);

    run_using_ok(
        &older,
        prior,
        &["start", "-d", "-n", "takeover-worker", "probe"],
    );
    let second = older.listed_agent("takeover-worker").unwrap();
    let address = second["address"].as_str().unwrap();
    let before = older.hello_result().unwrap();
    let started_at = iso_now();
    let shell = older
        .command(&test_binaries().facade)
        .args(["stop", address])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let source_pid = shell.id();
    let output = shell.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let reply = stdout(&output);
    assert!(reply.starts_with("Stopping takeover-worker "), "{reply}");
    let after = older.hello_result().unwrap();
    assert_eq!(after["build"], facade_base::build::id());
    assert_ne!(after["pid"], before["pid"]);
    older.wait_for_agent_end("takeover-worker");
    println!(
        "{}",
        json!({ "direction": "candidate Shell default local entry", "source_build": facade_base::build::id(),
            "source_pid": source_pid,
            "started_at": started_at, "finished_at": iso_now(),
            "before": {"build":before["build"],"pid":before["pid"]},
            "after": {"build":after["build"],"pid":after["pid"]}, "receipt": reply.trim() })
    );
}

/// Each independently compiled Facade Framework build dials the other and forwards input.
#[test]
#[ignore = "requires the separately built Facade Framework CLI in FACADE_TEST_FRAMEWORK_PEER"]
fn two_framework_builds_cold_dial_each_other() {
    let peer = std::path::PathBuf::from(
        std::env::var_os("FACADE_TEST_FRAMEWORK_PEER").expect("the peer Facade Framework artifact"),
    );
    let programs = test_binaries();
    assert!(peer.is_absolute() && peer.is_file() && peer != programs.facade);

    for (caller, holder) in [
        (programs.facade.as_path(), peer.as_path()),
        (peer.as_path(), programs.facade.as_path()),
    ] {
        let source = TestHome::new("cold-caller");
        let remote = TestHome::new("cold-holder");
        install_machine_ssh_with_programs(&[
            ("caller", &source, caller),
            ("holder", &remote, holder),
        ]);
        let start_machine = |program: &Path, home: &TestHome, name: &str| {
            run_using_ok(home, program, &["machine", "list"]);
            let hello = home
                .hello_result()
                .expect("the Facade Framework daemon is listening");
            assert_eq!(hello["api_version"], 1, "{hello}");
            let id = hello["machine_id"].as_str().unwrap();
            run_using_ok(home, program, &["machine", "rename", id, name]);
            hello["build"].as_str().unwrap().to_owned()
        };
        assert_ne!(
            start_machine(caller, &source, "caller"),
            start_machine(holder, &remote, "holder"),
            "provide a different Facade Framework build ID"
        );
        remote.add_custom_cli("qa-fake", &programs.fakecli);
        let started = run_using_ok(
            &remote,
            holder,
            &["start", "-d", "-n", "PeerWorker", "qa-fake"],
        );
        let address = started_ref(&started);
        let kept = remote.started_agent(&started);
        assert!(address.ends_with("@holder"), "{started}");
        assert!(wait_for_screen_text(&remote, address, "❯"));

        let home = remote.path.to_str().unwrap();
        let added = run_using_ok(
            &source,
            caller,
            &["machine", "add", "--home", home, "holder"],
        );
        assert!(added.contains("Saved the connection to holder."), "{added}");
        source.wait_for_idle_exit();
        let before = ssh_attempts(&remote);
        assert!(!before.is_empty());
        assert!(source.hello_result().is_none());
        assert!(alive(&kept.process));

        let output = run_using_ok(&source, caller, &["list", "--machine", "holder"]);
        let table = Table::parse(&output);
        let reference_column = if caller == peer && table.header.iter().any(|label| label == "REF")
        {
            "REF"
        } else {
            "Reference"
        };
        assert_eq!(table.column(reference_column), [address], "{output}");
        assert_eq!(table.column("Name"), ["PeerWorker"], "{output}");
        assert!(
            ssh_attempts(&remote).len() > before.len(),
            "cold lookup did not dial SSH"
        );
        let receipt = run_using_ok(&source, caller, &["type", address, "mixed-build hello"]);
        assert_eq!(
            receipt,
            format!("Typed into PeerWorker ({address})'s terminal.\n")
        );
        assert!(wait_for_screen_text(&remote, address, "mixed-build hello"));
        assert!(alive(&kept.process));
    }
}

#[test]
fn life_4_6_net_27_bare_agent_names_find_peers_over_a_saved_route() {
    saved_route_agent_names(&test_binaries().facade);
}

#[test]
#[ignore = "requires the separately built 146 Facade Framework CLI in FACADE_TEST_FRAMEWORK_PEER"]
fn bare_agent_names_find_a_146_peer_over_a_saved_route() {
    let peer = std::path::PathBuf::from(
        std::env::var_os("FACADE_TEST_FRAMEWORK_PEER").expect("the 146 Facade Framework artifact"),
    );
    assert!(peer.is_absolute() && peer.is_file() && peer != test_binaries().facade);
    assert!(
        std::fs::read(&peer).unwrap() != std::fs::read(&test_binaries().facade).unwrap(),
        "provide a separately built 146 program"
    );
    saved_route_agent_names(&peer);
}

/// An unqualified name uses the same passive reach as the roster. Automatic naming only looks
/// at agents already visible, and a name containing "@" can match both ways.
fn saved_route_agent_names(holder: &Path) {
    let caller = TestHome::new("saved-name-caller");
    let remote = TestHome::new("saved-name-holder");
    let programs = test_binaries();
    install_machine_ssh_with_programs(&[
        ("caller", &caller, &programs.facade),
        ("holder", &remote, holder),
    ]);
    name_machine(&caller, "caller");
    let caller_hello = caller.hello_result().unwrap();

    run_using_ok(&remote, holder, &["machine", "list"]);
    let holder_hello = remote.hello_result().unwrap();
    let holder_id = holder_hello["machine_id"].as_str().unwrap();
    run_using_ok(&remote, holder, &["machine", "rename", holder_id, "holder"]);
    assert_eq!(caller_hello["api_version"], 1);
    assert_eq!(holder_hello["api_version"], 1);
    let holder_pid = holder_hello["pid"].clone();

    remote.add_custom_cli("qa-fake", &programs.fakecli);
    let start_remote = |name| {
        let out = run_using_ok(&remote, holder, &["start", "-d", "-n", name, "qa-fake"]);
        started_ref(&out).to_owned()
    };
    let worker = start_remote("PeerWorker");
    let literal = start_remote("Literal@unlisted");
    let remote_pixel = start_remote("Pixel@caller");
    add_saved(&caller, "holder", &remote);
    assert!(!ssh_attempts(&remote).is_empty());
    caller.kill_home_processes();
    assert_eq!(remote.hello_result().unwrap()["pid"], holder_pid);

    let attempts = ssh_attempts(&remote);
    caller.run_facade_ok(&["start", "-d", "fake"]);
    assert_eq!(
        ssh_attempts(&remote),
        attempts,
        "automatic naming dialed SSH"
    );
    caller.kill_home_processes();

    for (selector, address) in [("PeerWorker", worker), ("Literal@unlisted", literal)] {
        let before = ssh_serves(&remote);
        let inspected = connect(&caller).call_ok("agent.inspect", json!({ "target": selector }));
        assert_eq!(inspected["agent"]["address"], address, "{inspected}");
        assert_eq!(
            ssh_serves(&remote),
            format!("{before}no-start\n"),
            "{selector}"
        );
        caller.kill_home_processes();
    }

    let local_pixel = caller.start_named_fake("Pixel", &[]);
    let before = ssh_serves(&remote);
    let refused = connect(&caller).call("agent.inspect", json!({ "target": "Pixel@caller" }));
    assert_eq!(error_reason(&refused), "ambiguous_reference", "{refused}");
    let candidates = refused["error"]["data"]["details"]["candidates"]
        .as_array()
        .unwrap();
    assert_eq!(candidates.len(), 2, "{refused}");
    assert!(
        candidates.contains(&json!(local_pixel.address)),
        "{refused}"
    );
    assert!(candidates.contains(&json!(remote_pixel)), "{refused}");
    assert_eq!(ssh_serves(&remote), format!("{before}no-start\n"));
    assert_eq!(remote.hello_result().unwrap()["pid"], holder_pid);
    println!(
        "API v1 caller {} and holder {} resolved names over the passive saved route; holder daemon kept PID {holder_pid}",
        programs.facade.display(),
        holder.display(),
    );
}

/// NET-4, STORE-2. A real older writer keeps both paths until the upgraded reader sees the proof.
#[cfg(all(unix, debug_assertions))]
#[test]
#[ignore = "requires the released 0.0.3 Facade programs beside FACADE_TEST_RELEASE_003"]
fn net_4_an_upgraded_home_retires_a_replaced_hop_from_a_released_store() {
    let release = std::path::PathBuf::from(
        std::env::var_os("FACADE_TEST_RELEASE_003").expect("the released Framework CLI"),
    );
    assert!(release.is_absolute() && release.is_file(), "{release:?}");
    let source = TestHome::new("upgrade-stale-source");
    let upgraded = TestHome::new("upgrade-stale-current");
    let middle = TestHome::new("upgrade-stale-middle");
    let previous = TestHome::new("upgrade-stale-previous");
    let current = TestHome::new("upgrade-stale-workbench");
    let behind = TestHome::new("upgrade-stale-behind");
    let peers: [(&str, &TestHome, &Path); 4] = [
        ("middle", &middle, &release),
        ("previous", &previous, &release),
        ("current", &current, &release),
        ("behind", &behind, &release),
    ];
    let mut writer = peers.to_vec();
    writer.push(("origin", &source, &release));
    install_machine_ssh_with_programs(&writer);
    let rename = |home: &TestHome, name: &str| {
        run_using_ok(home, &release, &["machine", "list"]);
        let hello = home.hello_result().unwrap();
        let id = hello["machine_id"].as_str().unwrap().to_owned();
        run_using_ok(
            home,
            &release,
            &["machine", "rename", &id.replace('-', ""), name],
        );
        id
    };
    let source_id = rename(&source, "origin");
    let middle_id = rename(&middle, "middle");
    let previous_id = rename(&previous, "workbench");
    let current_id = rename(&current, "workbench");
    let behind_id = rename(&behind, "behind");
    let add = |from: &TestHome, destination: &str, to: &TestHome| {
        run_using_ok(
            from,
            &release,
            &[
                "machine",
                "add",
                "--home",
                to.path.to_str().unwrap(),
                destination,
            ],
        );
    };
    let kept = vec![middle_id.clone(), current_id.clone()];
    let before = std::collections::BTreeMap::from([
        (
            previous_id.clone(),
            vec![middle_id.clone(), previous_id.clone()],
        ),
        (
            behind_id.clone(),
            vec![middle_id.clone(), previous_id.clone(), behind_id.clone()],
        ),
        (current_id.clone(), kept.clone()),
    ]);
    add(&previous, "behind", &behind);
    add(&middle, "previous", &previous);
    add(&middle, "current", &current);
    add(&source, "middle", &middle);
    assert!(wait_until(LOADED_TIMEOUT, || remembered_paths(&source) == before));
    let release_build = source.hello_result().unwrap()["build"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(release_build.starts_with("0.0.3+framework.") && !release_build.ends_with(".dev"));

    run_using_ok(
        &middle,
        &release,
        &["machine", "remove", &previous_id.replace('-', "")],
    );
    previous.kill_home_processes();
    assert!(wait_until(LOADED_TIMEOUT, || {
        let roster = run_using_ok(&source, &release, &["machine", "list"]);
        !roster.contains(&previous_id[..8]) && !roster.contains(&behind_id[..8])
    }));
    let mut before_warnings = Vec::new();
    for operation in ["list", "list", "list", "status"] {
        let report = run_using(&source, &release, &[operation]);
        assert!(report.status.success(), "{}", stderr(&report));
        let output = format!("{}\n{}", stdout(&report), stderr(&report));
        let warnings: Vec<_> = output
            .lines()
            .filter(|line| {
                line.contains("Could not get results from machine")
                    || line.contains("Could not list CLIs")
            })
            .collect();
        assert_eq!(warnings.len(), 2, "{output}");
        assert!(
            warnings
                .iter()
                .all(|line| line.contains("no saved connection")),
            "{warnings:?}"
        );
        before_warnings.push(warnings.len());
    }
    println!("released missing-connection warnings by query {before_warnings:?}");
    assert_eq!(before_warnings, [2, 2, 2, 2]);
    assert_eq!(remembered_paths(&source), before);
    for home in [&source, &middle, &current, &behind] {
        home.kill_home_processes();
    }
    let built = test_binaries();
    let folder = upgraded.folder().join("candidate-build");
    std::fs::create_dir(&folder).unwrap();
    let rebuilt = folder.join("facade");
    copy_executable(&built.facade, &rebuilt);
    install_program(&folder, "facade-mcp", &built.mcp);
    // The workspace keeps the released version until packaging. Use a newer build ID so the
    // upgraded reader can wake an older installed peer.
    let candidate_build = "0.0.4+framework.1.feed";
    std::fs::write(
        folder.join(format!(
            "facade{}",
            facade_base::test_support::TEST_BUILD_SUFFIX
        )),
        candidate_build,
    )
    .unwrap();
    let mut reader = peers.to_vec();
    reader.push(("origin", &upgraded, &rebuilt));
    install_machine_ssh_with_programs(&reader);
    let from = source.path.join("framework");
    let to = upgraded.path.join("framework");
    std::fs::create_dir_all(&to).unwrap();
    for file in ["facade.db", "facade.db-wal"] {
        if from.join(file).is_file() {
            std::fs::copy(from.join(file), to.join(file)).unwrap();
        }
    }
    // The reader starts with the real released database and a cold first hop.
    assert_eq!(remembered_paths(&upgraded), before);
    run_using_ok(&upgraded, &rebuilt, &["machine", "list"]);
    assert_eq!(remembered_paths(&upgraded), before);
    assert!(middle.hello_result().is_none() && current.hello_result().is_none());
    let status = run_using(&upgraded, &rebuilt, &["status"]);
    let output = format!("{}\n{}", stdout(&status), stderr(&status));
    assert!(
        status.status.success() && output.contains("workbench"),
        "{output}"
    );
    assert!(!output.contains("Could not list CLIs"), "{output}");
    let hello = upgraded.hello_result().unwrap();
    assert_eq!(hello["machine_id"], source_id);
    assert_eq!(hello["build"], candidate_build);
    let remaining = std::collections::BTreeMap::from([(current_id.clone(), kept)]);
    assert!(wait_until(LOADED_TIMEOUT, || remembered_paths(&upgraded) == remaining));
    wait_for_route(&upgraded, &current_id, &[&middle_id, &current_id]);
    assert!(middle.hello_result().is_some() && current.hello_result().is_some());
    let roster = machines_json(&upgraded);
    assert!(
        machine_in(&roster, &previous_id).is_none() && machine_in(&roster, &behind_id).is_none()
    );
    run_using_ok(
        &upgraded,
        &rebuilt,
        &["list", "--machine", &current_id.replace('-', "")],
    );
    println!("store from {release_build}: two obsolete paths retired, one cold wake retained");
}

#[test]
#[ignore = "requires a pre-change Framework CLI and relay in FACADE_TEST_FRAMEWORK_PEER"]
fn dapi_27_shell_command_reply_addresses_work_between_old_and_new_daemons() {
    let earlier = std::path::PathBuf::from(
        std::env::var_os("FACADE_TEST_FRAMEWORK_PEER").expect("the earlier Framework CLI"),
    );
    let current = &test_binaries().facade;
    assert!(earlier.is_absolute() && earlier.is_file() && &earlier != current);

    for (caller, holder, prefix) in [
        (earlier.as_path(), current.as_path(), "c"),
        (current.as_path(), earlier.as_path(), "#c"),
    ] {
        let origin = TestHome::new("old-new-command-origin");
        let peer = TestHome::new("old-new-command-peer");
        let start = |home: &TestHome, program: &Path, name: &str| {
            run_using_ok(home, program, &["machine", "list"]);
            let hello = home.hello_result().expect("the selected daemon");
            assert_eq!(hello["api_version"], 1, "{hello}");
            let id = hello["machine_id"].as_str().unwrap().to_owned();
            run_using_ok(home, program, &["machine", "rename", &id, name]);
            (id, hello["build"].clone())
        };
        let (origin_id, origin_build) = start(&origin, caller, "origin");
        let (peer_id, peer_build) = start(&peer, holder, "peer");
        assert_ne!(origin_build, peer_build);
        let mut guest = McpTestClient::spawn(
            &peer,
            peer.command(
                holder.with_file_name(format!("facade-mcp{}", std::env::consts::EXE_SUFFIX)),
            ),
        );
        let listed = guest.call("list_agents", json!({}));
        let id = listed["data"]["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|agent| agent["type"] == "guest")
            .and_then(|agent| agent["id"].as_str())
            .expect("the peer Guest");
        let _bridge = ObservedMachineLink::open(&origin, &peer);
        wait_for_route(&origin, &peer_id, &[&peer_id]);
        wait_for_route(&peer, &origin_id, &[&origin_id]);

        let mut shell = origin
            .command(caller)
            .args(["send", id, "Reply across builds.", "-r"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let inbox = guest.call("read_messages", json!({"timeout_seconds": 10}));
        let original = &inbox["data"]["messages"][0];
        assert_eq!(original["from"], format!("{prefix}1@peer"), "{inbox}");
        let answer = guest.call(
            "send_message",
            json!({"to": original["from"], "reply_to": original["id"], "text": "Mixed-build reply."}),
        );
        assert_eq!(
            answer["data"]["delivery"], "returned_to_request",
            "{answer}"
        );
        if !wait_until(secs(10), || shell.try_wait().unwrap().is_some()) {
            let _ = shell.kill();
        }
        let output = shell.wait_with_output().unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
        // An earlier Shell writes the reply without a final line break.
        let line_break = if caller == current.as_path() {
            "\n"
        } else {
            ""
        };
        assert_eq!(stdout(&output), format!("Mixed-build reply.{line_break}"));
        assert_eq!(origin.hello_result().unwrap()["build"], origin_build);
        assert_eq!(peer.hello_result().unwrap()["build"], peer_build);
        println!("v1 {origin_build} over {peer_build} via {prefix}1@peer");
    }
}

/// SEC-13. An older hop's response is filtered before it becomes a machine query error.
#[test]
fn sec_13_a_legacy_hop_cannot_publish_raw_ssh_details() {
    let origin = TestHome::new("legacy-hop-origin");
    let middle = TestHome::new("legacy-hop-middle");
    let leaf = TestHome::new("legacy-hop-leaf");
    install_machine_ssh(
        &[("origin", &origin), ("middle", &middle), ("leaf", &leaf)],
        &test_binaries().facade,
    );
    name_machine(&origin, "origin");
    let middle_id = name_machine(&middle, "middle");
    let leaf_id = name_machine(&leaf, "leaf");
    add_saved(&middle, "leaf", &leaf);
    wait_for_route(&middle, &leaf_id, &[&leaf_id]);

    let key = "/test/legacy-private-identity";
    let config = "/test/legacy-private-config";
    let raw = format!(
        "ssh: connect to host leaf port 22: Connection refused\nPrivate options -i {key} -F {config}"
    );
    let bridge = ObservedMachineLink::handoff(
        &origin,
        &middle,
        json!({
            "kind": "saved",
            "transport": { "kind": "ssh", "ssh_destination": "middle", "remote_home": middle.path },
            "expected_machine_id": middle_id,
        }),
        None,
        Some(json!({
            "code": -32000, "message": raw,
            "data": { "reason": "unavailable", "details": { "message": raw } },
        })),
        None,
    );
    wait_for_route(&origin, &leaf_id, &[&middle_id, &leaf_id]);
    let observer = origin.start_named_fake("observer", &[]);
    std::fs::write(leaf.folder().join("ssh-offline"), []).unwrap();
    leaf.kill_home_processes();
    assert!(wait_until(LOADED_TIMEOUT, || machine_json(
        &origin, &leaf_id
    )
    .is_none_or(|row| row.get("route").is_none())));

    let mut mcp = McpTestClient::open(&origin, &observer.id);
    let listed = mcp.call("list_agents", json!({}));
    let leaf = machine_in(&listed["data"], &leaf_id).unwrap_or_else(|| panic!("{listed}"));
    assert_eq!(leaf["state"], "unreachable", "{leaf}");
    let cause = "The SSH connection was refused.";
    assert_eq!(leaf["error"], cause, "{leaf}");
    observed_frame(&bridge.from_peer, "the legacy route reply", |frame| {
        frame["error"]["message"] == raw
    });

    let person = origin.run_facade(&["list", "--machine", "leaf"]);
    assert_eq!(person.status.code(), Some(1), "{}", stderr(&person));
    assert!(stderr(&person).contains(cause), "{}", stderr(&person));
    let roster = origin.run_facade(&["machine", "list"]);
    let roster_wire = machines_json(&origin).to_string();
    for output in [
        listed.to_string(),
        stdout(&person),
        stderr(&person),
        stdout(&roster),
        stderr(&roster),
        roster_wire,
        origin.daemon_log(),
    ] {
        assert!(
            !output.contains(key) && !output.contains(config),
            "{output}"
        );
    }
}
