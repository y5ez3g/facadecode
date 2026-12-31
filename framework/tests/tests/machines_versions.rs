//! Compatibility across builds, including when a start or resume upgrades a remote machine.

use std::path::Path;
use std::process::Stdio;

#[cfg(unix)]
use facade_scenarios::builds::{configure_claude, guest_of_release, released_program};
#[cfg(unix)]
use facade_scenarios::notices::{
    inbox_notices, says_blocked, says_ended, says_error, says_not_delivered,
};
#[cfg(unix)]
use facade_scenarios::serde_json::Value;
use facade_scenarios::serde_json::json;
use facade_scenarios::*;

/// `facade status` starts this machine's daemon and wakes each saved machine with the Facade
/// Framework it has: an older build serves as it is, and a machine without one or needing a login
/// is named with the reason.
#[cfg(unix)]
#[test]
fn net_8_29_status_wakes_saved_machines_without_installing() {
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
fn net_9_11_29_42_ovr_7_a_query_that_names_a_machine_installs_nothing() {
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
fn life_6_net_29_ovr_7_operations_on_an_older_machine_s_agent_do_not_upgrade_it() {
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
fn dapi_36_net_9_10_ovr_7_a_start_through_another_machine_installs_nothing_behind_it() {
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
fn net_34_ovr_7_a_foreground_connection_installs_nothing() {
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
fn net_9_48_ovr_7_a_start_upgrades_an_older_machine_it_is_already_connected_to() {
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
fn net_49_ovr_7_a_start_whose_upgrade_fails_says_why_and_the_open_session_still_serves() {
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
fn net_13_50_ovr_7_a_start_behind_a_query_s_connection_still_upgrades_the_older_machine() {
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
#[ignore = "requires Facade Framework 0.1.0 and 0.1.1 programs in FACADE_TEST_RELEASE_010 and FACADE_TEST_RELEASE_011"]
fn released_builds_keep_saved_cold_dials_compatible() {
    let programs = test_binaries();
    let builds = [
        released_program("FACADE_TEST_RELEASE_010"),
        released_program("FACADE_TEST_RELEASE_011"),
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

/// DAPI-36, MSG-23, LIFE-31. An agent on one machine and its creator on another, with this build on one
/// side and 0.1.0 or 0.1.1 on the other.
#[cfg(unix)]
#[test]
#[ignore = "requires Facade Framework 0.1.0 and 0.1.1 programs in FACADE_TEST_RELEASE_010 and FACADE_TEST_RELEASE_011, each with facade-mcp beside it"]
fn first_messages_and_notices_between_released_builds_arrive_once() {
    let ours = &test_binaries().facade;
    let releases = ["FACADE_TEST_RELEASE_010", "FACADE_TEST_RELEASE_011"].map(released_program);
    std::thread::scope(|scope| {
        for release in &releases {
            scope.spawn(|| a_creator_hears_of_each_once(ours, release));
            scope.spawn(|| a_creator_hears_of_each_once(release, ours));
        }
    });
}

/// Two first messages go in, and their sender is told nothing of them. Then one of the agents waits for
/// the person and the other is in Error. A draft keeps a third message out, and the agent of a fourth
/// ends first. Each of the four is reported once, in the words of the creator's build.
#[cfg(unix)]
fn a_creator_hears_of_each_once(creators: &Path, agents: &Path) {
    let here = TestHome::new("released-creators");
    let there = TestHome::new("released-agents");
    let named = |home: &TestHome, program: &Path, name: &str| {
        configure_claude(home, json!({}));
        run_using_ok(home, program, &["machine", "list"]);
        let hello = home.hello_result().unwrap();
        let id = hello["machine_id"].as_str().unwrap().to_owned();
        run_using_ok(
            home,
            program,
            &["machine", "rename", &id.replace('-', ""), name],
        );
        (id, hello["build"].as_str().unwrap().to_owned())
    };
    let (here_id, here_build) = named(&here, creators, "creators");
    let (there_id, there_build) = named(&there, agents, "agents");
    let ours = *creators == test_binaries().facade;
    // Only the newer build opens a connection to the other (NET-12).
    let _link = match ours {
        true => ObservedMachineLink::open(&here, &there),
        false => ObservedMachineLink::open(&there, &here),
    };
    wait_for_route(&here, &there_id, &[&there_id]);
    wait_for_route(&there, &here_id, &[&here_id]);

    let mut creator = guest_of_release(&here, creators);
    let mut start = |name: &str, env: Value| {
        configure_claude(&there, env);
        let started = creator.call(
            "start_agent",
            json!({
                "cli": "claude", "name": name, "machine": there_id, "folder": there.project,
                "prompt": format!("task of {name}"),
            }),
        );
        assert_eq!(started["status"], "success", "{started}");
        started["data"]["id"].as_str().unwrap().to_owned()
    };
    // A short turn is over before the CLI reports what it is told to below.
    let reports = json!({ "FAKECLI_STATUS": "1", "FAKECLI_TURN_MS": "1" });
    let asks = start("asks", reports.clone());
    let fails = start("fails", reports);
    let drafts = start(
        "drafts",
        json!({ "FAKECLI_DRAFT_AT_START": "a person's draft" }),
    );
    let ends = start(
        "ends",
        json!({ "FAKECLI_COMPOSER_GATE": there.path.join("no-input-yet") }),
    );
    run_using_ok(&there, agents, &["stop", "ends"]);
    let tasks = || {
        let mut tasks = there.submitted_messages();
        tasks.retain(|text| text.contains("task of "));
        tasks
    };
    assert!(
        wait_until(LOADED_TIMEOUT, || tasks().len() >= 2),
        "{:?}\n{}",
        tasks(),
        there.daemon_log()
    );
    // The releases report a wait only if they know its kind. This build reports any.
    let question = match ours {
        true => "/fake block permission May I?",
        false => "/fake block menu Which theme?",
    };
    for (agent, text) in [(&asks, question), (&fails, "/fake error out of credits")] {
        let typed = creator.call(
            "type_text",
            json!({ "agent": agent, "text": text, "enter": true }),
        );
        assert_eq!(typed["status"], "success", "{typed}");
    }

    let mut told = Vec::new();
    assert!(
        wait_until(LOADED_TIMEOUT + secs(30), || {
            told = inbox_notices(&mut creator);
            told.len() >= 4
        }),
        "{here_build} from {there_build}: {told:?}\n{}",
        there.daemon_log()
    );
    assert!(!wait_until(secs(5), || {
        told = inbox_notices(&mut creator);
        told.len() > 4
    }));
    let to = format!("drafts ({drafts})");
    let once = |says: &dyn Fn(&str) -> bool| told.iter().filter(|text| says(text)).count() == 1;
    let each = match ours {
        true => {
            once(&|text| says_ended(text, &ends))
                && once(&|text| says_not_delivered(text, "m3@agents", &to))
                && once(&|text| says_blocked(text, &asks))
                && once(&|text| says_error(text, &fails) && text.contains("out of credits"))
        }
        false => [
            format!("ends ({ends})"),
            format!("Message m3@agents to {drafts} failed."),
            format!("asks ({asks}), which you started, waits for the person."),
            format!("fails ({fails}) reported an error: out of credits."),
        ]
        .iter()
        .all(|start| once(&|text| text.starts_with(start.as_str()))),
    };
    assert!(
        told.len() == 4 && each,
        "{here_build} from {there_build}: {told:?}"
    );
    let tasks = tasks();
    assert!(
        tasks.len() == 2
            && ["task of asks", "task of fails"]
                .iter()
                .all(|task| tasks.iter().any(|text| text.contains(task))),
        "{tasks:?}"
    );
    println!("creator on {here_build}, agents on {there_build}: {told:?}");
}

/// START-63: a pending launch's progress is relayed over the same two-hop machine route.
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "uses a smaller startup limit in the test daemon"
)]
fn queued_start_progress_reaches_its_caller_through_a_machine() {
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
    let middle_id = name_machine(&middle, "middle");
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
                        "env": { "FAKECLI_STATUS": "1", "FAKECLI_STATUS_DELAY_MS": "600000" },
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
    assert_eq!(progress_reply["result"], json!({}), "{progress_reply}");
    assert!(wait_until(secs(5), || client.start_notices()
        == [json!({ "id": call, "limit": 2 })]));
    assert!(observer.call_ok("agent.list", json!({})).is_object());
    assert!(observer.start_notices().is_empty());
    assert!(target.listed_agent("waiting-for-target").is_none());
    target.run_facade_ok(&["stop", &holders[0]]);
    let final_reply = client.wait_for_response(call, LOADED_TIMEOUT).unwrap();
    assert_eq!(
        final_reply["result"]["agent"]["name"], "waiting-for-target",
        "{final_reply}"
    );
}

/// DAPI-6 and DAPI-21: a routed stop reports the complete acceptance before its final reply.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the debug keeper gate")]
fn stop_progress_reaches_its_caller_through_a_machine() {
    let source = TestHome::new("stop-progress-source");
    let middle = TestHome::new("stop-progress-middle");
    let target = TestHome::new("stop-progress-target");
    let middle_id = name_machine(&middle, "middle");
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
    assert_eq!(progress_reply["result"], json!({}), "{progress_reply}");
    assert!(middle.listed_agent("remote-worker").is_none());
    assert!(wait_until(LOADED_TIMEOUT, || client.stop_notices().len() == 1));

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
    assert_eq!(items[1]["status"], "accepted");
    assert!(!alive(&remote.process));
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
    let caller = TestHome::new("saved-name-caller");
    let remote = TestHome::new("saved-name-holder");
    install_machine_ssh(
        &[("caller", &caller), ("holder", &remote)],
        &test_binaries().facade,
    );
    name_machine(&caller, "caller");
    name_machine(&remote, "holder");
    let holder_pid = remote.hello_result().unwrap()["pid"].clone();

    let start_remote = |name| {
        let out = remote.run_facade_ok(&["start", "-d", "-n", name, "fake"]);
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
}

#[test]
#[ignore = "requires a pre-change Framework CLI and relay in FACADE_TEST_FRAMEWORK_PEER"]
fn msg_13_shell_command_reply_addresses_work_between_old_and_new_daemons() {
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

/// NET-15, SEC-13. A machine query reports a generic SSH failure when an intermediate machine
/// returns raw SSH output. The private paths stay out of the results and the daemon log.
#[test]
fn net_15_sec_13_a_hop_cannot_publish_raw_ssh_details() {
    let origin = TestHome::new("raw-hop-origin");
    let middle = TestHome::new("raw-hop-middle");
    let leaf = TestHome::new("raw-hop-leaf");
    install_machine_ssh(
        &[("origin", &origin), ("middle", &middle), ("leaf", &leaf)],
        &test_binaries().facade,
    );
    name_machine(&origin, "origin");
    let middle_id = name_machine(&middle, "middle");
    let leaf_id = name_machine(&leaf, "leaf");
    add_saved(&middle, "leaf", &leaf);
    wait_for_route(&middle, &leaf_id, &[&leaf_id]);

    let key = "/test/private-identity";
    let config = "/test/private-config";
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
    let cause = "The SSH connection failed.";
    assert_eq!(leaf["error"], cause, "{leaf}");
    observed_frame(&bridge.from_peer, "the hop's route reply", |frame| {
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
