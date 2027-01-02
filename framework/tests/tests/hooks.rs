//! Hooks for a managed run. The `session-start`, `session-prompt` and `title` subcommands of
//! `facade hook` save the run's own session in its private folder. The daemon records that session.
//! The `instructions` hook returns the agent's instructions. Only calls to Facade Framework's own
//! tools qualify for approval through `approve`.
//!
//! These hooks never create a Guest, read the agent's messages or start the daemon. They exit with
//! status 0 even on error so the CLI can continue.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use facade_scenarios::resume::*;
use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

/// Codex runs its SessionStart command through its session's PowerShell shell on Windows.
/// The command supplied by Facade Framework must report the session at both start and resume.
#[cfg(windows)]
#[test]
fn start_23_a_codex_session_start_hook_runs_in_powershell_and_the_session_resumes() {
    let home = TestHome::new("codexpowershell");
    let programs = home.folder().join("programs");
    install_program(&programs, "codex", &test_binaries().fakecli);
    let path = format!("{}{PATH_SEPARATOR}{}", programs.display(), home.test_path());
    let started = home
        .command(&test_binaries().facade)
        .env("PATH", &path)
        .env("FAKECLI_SESSION", FIRST)
        .args(["start", "-d", "--name", "codex", "codex"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", stderr(&started));
    let first = home.started_agent(&stdout(&started));
    assert!(
        records_session(&home, "codex", Some(FIRST)),
        "Codex's PowerShell SessionStart hook did not report its session: {}",
        home.daemon_log()
    );
    let first_session = session_file(&home, &first.id);
    home.run_facade_ok(&["stop", "codex"]);
    home.wait_for_agent_end("codex");
    let resumed = home
        .command(&test_binaries().facade)
        .env("PATH", &path)
        .args(["resume", "-d", "codex"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(resumed.status.success(), "{}", stderr(&resumed));
    let second = home.started_agent(&stdout(&resumed));
    assert_eq!(second.id, first.id);
    assert_ne!(second.process, first.process);
    let resumed_session = session_file(&home, &second.id);
    assert_ne!(
        resumed_session, first_session,
        "a resume has its own run folder"
    );
    assert!(
        wait_for_screen_text(&home, "codex", &format!("session {FIRST}")),
        "the resumed CLI selects the recorded session"
    );
    assert_eq!(
        std::fs::read_to_string(resumed_session).unwrap(),
        format!("{FIRST}\n")
    );
}

/// Starts a copy of the test CLI named `cli`, which runs the command Facade Framework gives it to report its
/// session as that CLI does on Windows, and checks that the run's session is recorded.
#[cfg(windows)]
fn reports_session_through_cmd(cli: &str) {
    let home = TestHome::new(&format!("cmdquoted{cli}"));
    let programs = home.folder().join("programs");
    install_program(&programs, cli, &test_binaries().fakecli);
    let path = format!("{}{PATH_SEPARATOR}{}", programs.display(), home.test_path());
    let started = home
        .command(&test_binaries().facade)
        .env("PATH", &path)
        .env("FAKECLI_SESSION", FIRST)
        .args(["start", "-d", "--name", cli, cli])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", stderr(&started));
    let agent = home.started_agent(&stdout(&started));
    assert!(
        records_session(&home, cli, Some(FIRST)),
        "{cli}'s command did not report its session: {}",
        home.daemon_log()
    );
    assert_eq!(
        std::fs::read_to_string(session_file(&home, &agent.id)).unwrap(),
        format!(
            "{FIRST}
"
        )
    );
}

/// Muse Code runs its hooks on Windows as one argument of `cmd.exe /C`, quoted the standard way:
/// Facade Framework's session-start hook must still report the run's session.
#[cfg(windows)]
#[test]
fn muse_code_s_session_start_hook_reports_the_session_through_cmd_s_standard_quoting() {
    reports_session_through_cmd("muse");
}

/// Muse Code runs its hooks without the run's variables, so a run in a Facade home other than the
/// default one, as every test's is, finds its home only through its hooks' commands. The run
/// records its session, and once it ends, `facade resume` lists it and resumes that session.
#[cfg(windows)]
#[test]
fn a_muse_code_run_outside_the_default_facade_home_records_its_session_and_resumes() {
    let home = TestHome::new("musehome");
    let programs = home.folder().join("programs");
    install_program(&programs, "muse", &test_binaries().fakecli);
    let path = format!("{}{PATH_SEPARATOR}{}", programs.display(), home.test_path());
    let facade = |args: &[&str], session: Option<&str>| {
        let mut command = home.command(&test_binaries().facade);
        command.env("PATH", &path).args(args).stdin(Stdio::null());
        if let Some(session) = session {
            command.env("FAKECLI_SESSION", session);
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", stderr(&output));
        stdout(&output)
    };
    let agent = home.started_agent(&facade(
        &["start", "-d", "--name", "muse", "muse"],
        Some(FIRST),
    ));
    assert!(
        records_session(&home, "muse", Some(FIRST)),
        "Muse Code's session-start hook did not report its session: {}",
        home.daemon_log()
    );
    facade(&["stop", &agent.address], None);
    assert!(wait_until(LOADED_TIMEOUT, || {
        inspected_agent(&home, &agent.address)["process"] == "ended"
    }));
    let choices = facade(&["resume"], None);
    let table = Table::parse(&choices);
    let row = table
        .row("Reference", &agent.address)
        .unwrap_or_else(|| panic!("the ended Muse Code agent is not listed: {choices}"));
    assert_eq!(table.cell(row, "State"), "Ended", "{choices}");
    let status = facade(&["status", &agent.address], None);
    assert_eq!(status_field(&status, "Session ID"), Some(FIRST), "{status}");
    let resumed = home.started_agent(&facade(&["resume", "-d", &agent.address], None));
    assert_eq!(resumed.id, agent.id);
    assert!(
        wait_for_screen_text(&home, "muse", &format!("session {FIRST}")),
        "the resumed Muse Code did not select its session: {}",
        home.screen("muse")
    );
}

/// Antigravity runs the private plugin's command on Windows with `cmd.exe /d /s /c`.
#[cfg(windows)]
#[test]
fn start_23_antigravity_runs_its_plugin_hook_through_cmd() {
    reports_session_through_cmd("agy");
}

/// START-16, START-27. Execute the plugin command with native reports. On resume there is
/// no report until a new conversation starts. The selected ID must already be in the new file.
#[test]
fn start_27_antigravity_keeps_the_main_conversation_across_a_resume() {
    let home = TestHome::new("agymain");
    let worker = home.start_as("agy", &[KEEPS_WRITING]);
    let report = |file: &Path, id: &str, root: &str| {
        let plugin = file
            .parent()
            .unwrap()
            .join(AGY_PLUGIN_ROOT)
            .join(AGY_PLUGIN);
        let hooks: Value =
            serde_json::from_slice(&std::fs::read(plugin.join("hooks.json")).unwrap()).unwrap();
        let command = hooks["facade"]["SessionStart"][0]["command"]
            .as_str()
            .unwrap();
        let mut child = hook_shell(&home, "agy", command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = antigravity_start(id, root);
        write!(child.stdin.take().unwrap(), "{input}").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stdout).unwrap(),
            json!({})
        );
    };
    let first = session_file(&home, &worker.id);
    report(&first, FIRST, FIRST);
    assert!(records_session(&home, "agy", Some(FIRST)));
    report(&first, SECOND, FIRST);
    assert_eq!(
        std::fs::read_to_string(&first).unwrap(),
        format!("{FIRST}\n")
    );

    home.run_facade_ok(&["stop", "agy"]);
    home.wait_for_agent_end("agy");
    let resumed = resume(&home, "agy");
    assert!(resumed.status.success(), "{}", stderr(&resumed));
    let second = session_file(&home, &worker.id);
    assert_ne!(first, second);
    assert_eq!(
        std::fs::read_to_string(&second).unwrap(),
        format!("{FIRST}\n")
    );
    report(&second, SECOND, SECOND);
    assert_eq!(
        std::fs::read_to_string(&second).unwrap(),
        format!("{SECOND}\n")
    );
}

#[test]
fn a_session_the_cli_reports_is_recorded_and_follows_the_cli() {
    let home = TestHome::new("sessions");
    let agent = home.start_named_fake("worker", &[("FAKECLI_SESSION", FIRST)]);
    assert!(
        records_session(&home, "worker", Some(FIRST)),
        "{:?}",
        home.listed_agent("worker")
    );
    let mut wire = connect(&home);
    let inspected = wire.call("agent.inspect", json!({ "target": agent.address }));
    assert_eq!(inspected["result"]["session_tracking"], true, "{inspected}");
    type_raw(&mut wire, &agent.id, &format!("/session {SECOND}\r"));
    assert!(records_session(&home, "worker", Some(SECOND)));
    type_raw(&mut wire, &agent.id, "/session none\r");
    assert!(
        records_session(&home, "worker", None),
        "a CLI that selects no session clears it"
    );
    // The record keeps the session across the daemon's end.
    type_raw(&mut wire, &agent.id, &format!("/session {FIRST}\r"));
    assert!(records_session(&home, "worker", Some(FIRST)));
    let daemon = home.kill_daemon();
    home.wait_for_daemon_after(daemon, secs(30))
        .expect("a replacement daemon");
    assert!(records_session(&home, "worker", Some(FIRST)));
}

/// A session the CLI names the file of counts once the CLI saved it there, as after its first
/// message: a session it never saved cannot be resumed, and `facade resume` says so before anything
/// starts, the same for every CLI.
#[test]
fn start_16_a_session_counts_once_its_cli_saved_it() {
    let home = TestHome::new("savedsession");
    let transcripts = home.project.parent().unwrap().join("transcripts");
    std::fs::create_dir_all(&transcripts).unwrap();
    let saved = transcripts.to_string_lossy().into_owned();
    let unsaved = home.start_named_fake(
        "unsaved",
        &[("FAKECLI_SESSION", FIRST), ("FAKECLI_TRANSCRIPTS", &saved)],
    );
    home.start_named_fake(
        "saved",
        &[("FAKECLI_SESSION", SECOND), ("FAKECLI_TRANSCRIPTS", &saved)],
    );
    assert!(wait_until(secs(10), || std::fs::read_to_string(
        session_file(&home, "a2")
    )
    .is_ok_and(|text| text.starts_with(SECOND))));
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(
        records_session(&home, "saved", None),
        "not saved yet: {:?}",
        home.listed_agent("saved")
    );
    home.run_facade_ok(&["send", "saved", "hello", "-w"]);
    assert!(
        records_session(&home, "saved", Some(SECOND)),
        "saved with its first message"
    );
    home.run_facade_ok(&["stop", "unsaved"]);
    home.wait_for_agent_end("unsaved");
    let refused = resume(&home, "unsaved");
    assert_eq!(
        (stdout(&refused), stderr(&refused), refused.status.code()),
        (
            String::new(),
            format!(
                "Error: unsaved ({}) has no saved session to resume.\n",
                unsaved.address
            ),
            Some(1),
        )
    );
    home.run_facade_ok(&["stop", "saved"]);
    home.wait_for_agent_end("saved");
    let resumed = resume(&home, "saved");
    assert!(resumed.status.success(), "{}", stderr(&resumed));
    assert!(
        wait_until(secs(30), || home
            .screen("saved")
            .contains(&format!("session {SECOND}"))),
        "{}",
        home.screen("saved")
    );
}

/// The hook records the session reported by the run's CLI and ignores session reports from
/// background jobs.
#[test]
fn the_session_hook_records_the_session_and_skips_background_jobs() {
    let home = TestHome::new("hooksession");
    let worker = home.start_as("claude", &[KEEPS_WRITING]);
    let file = session_file(&home, &worker.id);
    let report_session = |session: &str, background: bool| {
        let mut command = home.command(&test_binaries().facade);
        command
            .args(["hook", "session-start"])
            .arg(&file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if background {
            command.env("CLAUDE_JOB_DIR", home.folder());
        }
        let mut child = command.spawn().unwrap();
        let written = child.stdin.take().unwrap().write_all(
            format!(r#"{{"hook_event_name":"SessionStart","session_id":"{session}"}}"#).as_bytes(),
        );
        if !background {
            written.unwrap();
        }
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success() && output.stderr.is_empty() && output.stdout.is_empty(),
            "{output:?}"
        );
    };
    report_session(SECOND, false);
    assert!(
        records_session(&home, "claude", Some(SECOND)),
        "the session is still recorded"
    );
    let saved = std::fs::read(&file).unwrap();
    report_session(FIRST, true);
    assert_eq!(
        std::fs::read(file).unwrap(),
        saved,
        "background session report"
    );
}

#[test]
fn arch_11_a_session_reported_while_no_daemon_ran_is_recorded_before_clients_are_served() {
    let home = TestHome::new("downtime");
    home.start_named_fake("worker", &[("FAKECLI_SESSION", FIRST)]);
    assert!(records_session(&home, "worker", Some(FIRST)));
    let file = session_file(&home, "a1");
    let daemon = home.daemon().unwrap();
    pause_process(daemon.pid as i32);
    let reported = run_hook(
        &home,
        &file,
        format!(r#"{{"hook_event_name":"SessionStart","session_id":"{SECOND}"}}"#).as_bytes(),
        &[],
    );
    assert!(reported.status.success() && reported.stdout.is_empty() && reported.stderr.is_empty());
    kill_process(daemon.pid as i32);
    home.wait_for_daemon_after(daemon, secs(30))
        .expect("a replacement daemon");
    // The first list after recovery already shows the session.
    assert_eq!(inspected_agent(&home, "worker")["session"], SECOND);
}

#[test]
fn hooks_report_in_order_even_when_the_first_is_slow() {
    let home = TestHome::new("hookorder");
    let agent = home.start_named_fake(
        "worker",
        &[
            ("FAKECLI_SESSION", FIRST),
            ("FAKECLI_FIRST_HOOK_DELAY_MS", "400"),
        ],
    );
    let mut wire = connect(&home);
    type_raw(&mut wire, &agent.id, &format!("/session {SECOND}\r"));
    assert!(wait_for_screen_text(
        &home,
        "worker",
        &format!("session {SECOND}")
    ));
    assert!(records_session(&home, "worker", Some(SECOND)));
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert_eq!(
        home.agent_record(&agent.id).unwrap()["session"],
        SECOND,
        "the slow first report never lands last"
    );
}

#[test]
fn the_hook_writes_only_a_session_start_with_a_session_and_never_holds_up_the_cli() {
    let home = TestHome::new("hookinput");
    let worker = home.start_as("claude", &[]);
    let file = session_file(&home, &worker.id);
    let start = |id: &str| input("SessionStart", id, json!({})).into_bytes();
    run_hook(&home, &file, &start(FIRST), &[]);
    for (input, env) in [
        (start(SECOND), vec![("CLAUDE_JOB_DIR", "/tmp/job")]),
        (b"{not json".to_vec(), vec![]),
        (
            br#"{"hook_event_name":"Stop","session_id":"96da4482-2bae-4a45-b193-a5664c19826b"}"#
                .to_vec(),
            vec![],
        ),
        (
            br#"{"hook_event_name":"SessionStart","session_id":"not-a-uuid"}"#.to_vec(),
            vec![],
        ),
        ([start(SECOND), vec![b' '; 1024 * 1024]].concat(), vec![]),
    ] {
        let output = run_hook(&home, &file, &input, &env);
        assert!(output.status.success() && output.stdout.is_empty() && output.stderr.is_empty());
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            format!("{FIRST}\n"),
            "the file stays as it was"
        );
    }
    // Input that never ends: the hook gives up after a second.
    let mut child = home
        .command(&test_binaries().facade)
        .args(["hook", "session-start"])
        .arg(&file)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(&start(SECOND)).unwrap();
    let began = std::time::Instant::now();
    assert!(child.wait().unwrap().success());
    assert!(
        began.elapsed() < secs(5),
        "the hook waited {:?}",
        began.elapsed()
    );
    drop(stdin);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        format!("{FIRST}\n")
    );
    let output = run_hook(
        &home,
        &file,
        br#"{"hook_event_name":"SessionStart","session_id":null}"#,
        &[],
    );
    assert!(output.status.success());
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "",
        "a CLI that selects no session leaves the file empty"
    );
}

/// Muse Code runs a run's hooks for the sessions its subagents start too: only the session Muse
/// Code names as the run's own, `MUSE_SESSION_ID`, is written.
#[test]
fn start_17_a_session_a_subagent_of_muse_code_starts_is_not_the_run_s() {
    let home = TestHome::new("musesubagent");
    let worker = home.start_as("muse", &[]);
    let file = session_file(&home, &worker.id);
    let start = |id: &str| input("SessionStart", id, json!({})).into_bytes();
    run_hook(&home, &file, &start(SECOND), &[("MUSE_SESSION_ID", FIRST)]);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "",
        "a subagent's session is not written"
    );
    run_hook(&home, &file, &start(FIRST), &[("MUSE_SESSION_ID", FIRST)]);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        format!("{FIRST}\n")
    );
}

/// Checks that Antigravity's legacy title hook records the conversation ID and passes the same input to
/// the person's title command. Only that command's output becomes the title. Once the run's folder
/// is gone, only the person's command runs.
#[test]
fn antigravity_s_title_command_writes_the_conversation_and_runs_the_person_s_own() {
    let home = TestHome::new("agytitle");
    let worker = home.start_as("agy", &[]);
    let forwarded = home.project.join("forwarded.json");
    let input =
        format!(r#"{{"product":"antigravity","conversation_id":"{FIRST}","agent_state":"idle"}}"#);
    // The person's own command, for the shell Antigravity runs it with: sh, or on Windows cmd.exe.
    // Older versions skipped Windows title commands with embedded quotes.
    #[cfg(unix)]
    let theirs = format!("cat > '{}'; printf 'my title'", forwarded.display());
    #[cfg(windows)]
    let theirs = "<nul set /p =my title".to_string();
    let retitle = |file: &Path, cli: &[&str]| {
        let args = [&["title", file.to_str().unwrap(), theirs.as_str()][..], cli].concat();
        let output = hook(&home, &args, &[], &input);
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "my title",
            "only the person's title reaches Antigravity"
        );
        #[cfg(unix)]
        assert_eq!(
            std::fs::read_to_string(&forwarded).unwrap(),
            input,
            "the same input"
        );
        #[cfg(windows)]
        let _ = &forwarded;
    };
    let file = session_file(&home, &worker.id);
    retitle(&file, &[]);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        format!("{FIRST}\n")
    );
    // A resume removes the folder of the run before it. Its last title hook can come later.
    let gone = home.path.join("framework/runs/a9/1f/session");
    retitle(&gone, &["--cli", "agy"]);
    assert!(!gone.exists());
}

/// Checks that after an upgrade, runs started by 0.1.0 or 0.1.1 can still use hook commands that
/// name neither a Facade home nor a CLI. The hook looks up the CLI in the agent's record, records
/// each new session and prints nothing (START-17).
#[test]
fn start_17_a_hook_command_that_names_no_cli_goes_by_the_agent_s() {
    let home = TestHome::new("oldhooks");
    let clis = [
        "claude", "codex", "copilot", "devin", "muse", "qoder", "kiro-cli", "agy",
    ];
    let agents = clis.map(|cli| (cli, home.start_as(cli, &[KEEPS_WRITING])));
    for id in [FIRST, SECOND] {
        let session = |cli: &str| match cli {
            "devin" if id == SECOND => "brave-otter".to_string(),
            "kiro-cli" => format!("sess_{id}"),
            _ => id.to_string(),
        };
        for (cli, agent) in &agents {
            let file = session_file(&home, &agent.id);
            let file = file.to_str().unwrap();
            let started = input("SessionStart", &session(cli), json!({}));
            let titled = json!({ "product": "antigravity", "conversation_id": id }).to_string();
            let (args, input) = match *cli {
                "agy" => (&["title", file][..], titled),
                "kiro-cli" => (&["session-start"][..], started),
                _ => (&["session-start", file][..], started),
            };
            let output = hook(&home, args, &[("FACADE_AGENT", &agent.id)], input);
            assert!(
                output.status.success() && output.stdout.is_empty() && output.stderr.is_empty(),
                "{cli}: {output:?}"
            );
        }
        for (cli, _) in &agents {
            assert!(
                records_session(&home, cli, Some(&session(cli))),
                "{cli}: {}\n{}",
                inspected_agent(&home, cli)["session"],
                home.daemon_log()
            );
        }
    }
}

/// START-17: a hook command without a file goes by the agent in its environment, but only for that
/// agent's own CLI. Another CLI that the agent's shell started reports nothing for it.
#[test]
fn start_17_a_shared_hook_of_another_cli_records_nothing() {
    let home = TestHome::new("othercli");
    let ada = home.start_as("claude", &[KEEPS_WRITING]);
    let file = hook_session_file(&home, &ada.id);
    let before = std::fs::read(&file).unwrap();
    let start = input("SessionStart", SESSION, json!({}));
    let here = home.path.to_str().unwrap();
    for (cli, records) in [("qoder", false), ("claude", true)] {
        let line = ["session-start", "--cli", cli, "--home", here];
        let output = hook(&home, &line, &[("FACADE_AGENT", &ada.id)], &start);
        assert!(
            output.status.success() && output.stdout.is_empty(),
            "{output:?}"
        );
        assert_eq!(std::fs::read(&file).unwrap() != before, records, "{cli}");
    }
}

/// The session a run's hooks record in this file's tests.
const SESSION: &str = "86da4482-2bae-4a45-b193-a5664c19826a";

/// A hook's input from a CLI: `event` for `session`, with `more`.
fn input(event: &str, session: &str, more: Value) -> String {
    let mut input = json!({ "hook_event_name": event, "session_id": session });
    input
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().cloned().unwrap_or_default());
    input.to_string()
}

/// The session file of agent `id`'s run, which Facade Framework names in its CLI's session-start hook.
fn hook_session_file(home: &TestHome, id: &str) -> PathBuf {
    facade_kernel::interface::session::run_folder(&home.path.join("framework/runs"), id)
        .expect("the agent has one run")
        .join(facade_kernel::interface::session::SESSION_FILE)
}

/// The session the daemon has recorded for this agent.
fn inspected_session(home: &TestHome, name: &str) -> Value {
    home.inspect_agent(name)["agent"]["session"].clone()
}

/// Waits for the daemon to record [`SESSION`] for this agent. On timeout, the session file and
/// daemon log help distinguish a failed hook write from a missed read.
#[track_caller]
fn expect_session(home: &TestHome, name: &str, file: impl AsRef<Path>) {
    assert!(
        wait_until(secs(10), || inspected_session(home, name) == SESSION),
        "the run's session: {}, its file: {:?}\n{}",
        inspected_session(home, name),
        std::fs::read_to_string(file),
        home.daemon_log()
    );
}

/// In a run Facade Framework started, the run's hooks record its own session and do nothing else: they join
/// no guest and take nothing, and its typist delivers its messages.
#[test]
fn start_17_a_run_s_hooks_record_its_session_and_join_no_guest() {
    let home = TestHome::new("ownrun");
    let ada = home.start_fake_with("ada", &[KEEPS_WRITING]);
    let file = hook_session_file(&home, &ada.id);
    let file = file.to_str().unwrap();
    let own = [("FACADE_AGENT", ada.id.as_str())];
    let started = hook(
        &home,
        &["session-start", file],
        &own,
        input("SessionStart", SESSION, json!({})),
    );
    assert!(
        started.status.success() && started.stdout.is_empty(),
        "{started:?}"
    );
    expect_session(&home, "ada", file);
    for (args, input) in [
        (&["title", file][..], "{}".to_string()),
        (
            &["instructions", "muse"][..],
            input("UserPromptSubmit", SESSION, json!({})),
        ),
        (
            &["approve", "muse"][..],
            input("PreToolUse", SESSION, json!({})),
        ),
    ] {
        let output = hook(&home, args, &own, &input);
        assert!(output.status.success(), "{args:?}: {output:?}");
    }
    assert_eq!(
        home.agents().len(),
        1,
        "a run's hooks joined a guest: {:?}",
        home.agents()
    );
    let sent = home.run_facade(&["send", "ada", "for the typist"]);
    assert!(sent.status.success(), "{}", stderr(&sent));
    assert!(
        wait_until(secs(10), || home
            .submitted_messages()
            .iter()
            .any(|text| text.ends_with("\nfor the typist "))),
        "the hooks took nothing: {:?}",
        home.submitted_messages()
    );
}

/// START-67: a hook works in the home its command names, whatever `FACADE_HOME` holds. Given a run
/// of another home, by its file or by the run's environment, it records nothing in either home and
/// says so in the log of its own.
#[test]
fn start_67_a_hook_works_only_in_the_home_its_command_names() {
    let home = TestHome::new("hookhome");
    let other = TestHome::new("hookotherhome");
    let ada = home.start_fake_with("ada", &[KEEPS_WRITING]);
    let file = hook_session_file(&home, &ada.id);
    let file = file.to_str().unwrap();
    let start = input("SessionStart", SESSION, json!({}));
    let named = |home: &TestHome| home.path.to_str().unwrap().to_string();
    let log = other.path.join("framework/logs/hook.log");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();

    // The run's file, handed to a hook of the other home.
    let line = [
        "session-start",
        file,
        "--cli",
        "fake",
        "--home",
        &named(&other),
    ];
    let own = [("FACADE_AGENT", ada.id.as_str())];
    // The run's environment, inherited by a shared hook of the other home.
    let environment = [
        ("FACADE_AGENT", ada.id.as_str()),
        ("FACADE_HOME", &named(&home)),
    ];
    let shared = ["session-start", "--home", &named(&other)];
    let before = std::fs::read(file).unwrap();
    for (args, env, received) in [
        (&line[..], &own[..], file.to_string()),
        (&shared[..], &environment[..], named(&home)),
    ] {
        let output = hook(&other, args, env, &start);
        assert!(
            output.status.success() && output.stdout.is_empty(),
            "{output:?}"
        );
        let text = std::fs::read_to_string(&log).unwrap();
        let why = format!("ignored hook for a run in another Facade home (received {received})");
        assert!(text.trim_end().ends_with(&why), "{text}");
    }
    assert_eq!(std::fs::read(file).unwrap(), before, "the run's report");

    // A run of the home itself is recorded, though the environment names the other home.
    let line = [
        "session-start",
        file,
        "--cli",
        "fake",
        "--home",
        &named(&home),
    ];
    let recorded = hook(&other, &line, &own, &start);
    assert!(recorded.status.success(), "{recorded:?}");
    expect_session(&home, "ada", file);
    // A run that is gone is no other home's.
    let gone = home.path.join("framework/runs/a9/gone/session");
    let line = [
        "session-start",
        gone.to_str().unwrap(),
        "--home",
        &named(&home),
    ];
    assert!(hook(&home, &line, &[], &start).status.success());
    assert!(!home.path.join("framework/logs/hook.log").exists());
}

/// START-36: Kiro's shared hook names no run. It records only in the run whose folder `FACADE_RUN`
/// names, and never goes by the agent alone: that could be a later run of the agent's.
#[test]
fn start_36_kiro_s_shared_hook_reports_only_for_the_run_its_folder_names() {
    let home = TestHome::new("kirorun");
    let ada = home.start_as("kiro-cli", &[KEEPS_WRITING]);
    let file = hook_session_file(&home, &ada.id);
    let run = file.parent().unwrap();
    let earlier = run.with_file_name("0123456789abcdef");
    let here = home.path.to_str().unwrap();
    let id = format!("sess_{SESSION}");
    let start = input("SessionStart", &id, json!({}));
    let line = ["session-start", "--cli", "kiro-cli", "--home", here];
    let agent = ("FACADE_AGENT", ada.id.as_str());
    let before = std::fs::read(&file).unwrap();
    for env in [
        &[agent][..],
        &[agent, ("FACADE_RUN", "")],
        &[agent, ("FACADE_RUN", earlier.to_str().unwrap())],
        &[
            agent,
            ("FACADE_RUN", run.parent().unwrap().to_str().unwrap()),
        ],
    ] {
        let positional = ["session-start", "kiro-cli", "--home", here];
        for words in [&line[..], &positional[..]] {
            let output = hook(&home, words, env, &start);
            assert!(
                output.status.success() && output.stdout.is_empty(),
                "{output:?}"
            );
            assert_eq!(std::fs::read(&file).unwrap(), before, "{words:?}, {env:?}");
        }
    }
    let output = hook(
        &home,
        &line,
        &[agent, ("FACADE_RUN", run.to_str().unwrap())],
        &start,
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{id}\n"));
}

/// START-27: Antigravity's instructions hook names the run's file and gives the model that text
/// alone: none of a run that is gone, of another home, or of the agent in its environment.
#[test]
fn start_27_antigravity_s_instructions_come_only_from_its_own_run() {
    let home = TestHome::new("agyrun");
    let other = TestHome::new("agyotherhome");
    let ada = home.start_fake("ada");
    let run = hook_session_file(&home, &ada.id).with_file_name("instructions.md");
    std::fs::write(&run, "of this run").unwrap();
    let earlier = run
        .parent()
        .unwrap()
        .with_file_name("0123456789abcdef")
        .join("instructions.md");
    let answer = |home: &TestHome, file: &std::path::Path| {
        let named = home.path.to_str().unwrap();
        let line = [
            "instructions",
            "agy",
            file.to_str().unwrap(),
            "--home",
            named,
        ];
        let output = hook(home, &line, &[("FACADE_AGENT", ada.id.as_str())], "{}");
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        String::from_utf8(output.stdout).unwrap()
    };
    assert!(answer(&home, &run).contains("of this run"));
    assert_eq!(answer(&home, &earlier).trim(), "{}");
    assert_eq!(answer(&other, &run).trim(), "{}");
}

/// Qoder's prompt hook records the run's own session from a prompt's input, which names the
/// session and its transcript.
#[test]
fn the_prompt_hook_records_the_session_a_prompt_names() {
    let home = TestHome::new("prompthook");
    let bea = home.start_fake_with("bea", &[KEEPS_WRITING]);
    let file = hook_session_file(&home, &bea.id);
    let file = file.to_str().unwrap();
    let own = [("FACADE_AGENT", bea.id.as_str())];
    let transcript = home.path.join("qoder").join(format!("{SESSION}.jsonl"));
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::write(&transcript, "").unwrap();
    let prompted = hook(
        &home,
        &["session-prompt", file, "qoder"],
        &own,
        input(
            "UserPromptSubmit",
            SESSION,
            json!({ "transcript_path": transcript.to_str().unwrap() }),
        ),
    );
    assert!(
        prompted.status.success() && prompted.stdout.is_empty(),
        "{prompted:?}"
    );
    expect_session(&home, "bea", file);
}

/// A hook exits 0 whatever its variables and words: one with a variable that is not UTF-8 records
/// the run's session, and a line with a word that is not UTF-8 does nothing.
#[cfg(unix)]
#[test]
fn a_hook_with_a_variable_or_a_word_that_is_not_utf8_exits_0() {
    use std::os::unix::ffi::OsStrExt;
    let home = TestHome::new("notutf8hook");
    let ada = home.start_fake_with("ada", &[KEEPS_WRITING]);
    let file = hook_session_file(&home, &ada.id);
    let not_utf8 = std::ffi::OsStr::from_bytes(b"caf\xe9");
    let run = |words: &[&std::ffi::OsStr], input: &str| {
        let mut command = home.command(&test_binaries().facade);
        command
            .arg("hook")
            .args(words)
            .env("FACADE_AGENT", &ada.id)
            .env("NOT_UTF8", not_utf8);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = std::io::Write::write_all(&mut child.stdin.take().unwrap(), input.as_bytes());
        child.wait_with_output().unwrap()
    };
    let start = [std::ffi::OsStr::new("session-start"), file.as_os_str()];
    let recorded = run(&start, &input("SessionStart", SESSION, json!({})));
    assert!(recorded.status.success(), "{recorded:?}");
    expect_session(&home, "ada", &file);
    let other = "0c5d1f6e-8a51-4f8e-9a3b-6f0e2d7c4b19";
    let unknown = run(
        &[start[0], start[1], not_utf8],
        &input("SessionStart", other, json!({})),
    );
    assert!(
        unknown.status.success() && unknown.stdout.is_empty(),
        "{unknown:?}"
    );
    std::thread::sleep(secs(2));
    assert_eq!(
        inspected_session(&home, "ada"),
        SESSION,
        "a line this build cannot read did something"
    );
}

/// A hook never starts Facade Framework and never fails its CLI's turn, whatever its input; in a background
/// job of Claude Code it does nothing.
#[test]
fn shell_22_hooks_never_start_facade_and_always_exit_0() {
    let home = TestHome::new("idlehooks");
    let elsewhere = home.path.join("framework/runs/a1/run/session");
    let elsewhere = elsewhere.to_str().unwrap();
    for (args, input) in [
        (&["session-start", elsewhere][..], "not JSON".to_string()),
        (
            &["session-start", elsewhere][..],
            input("SessionStart", SESSION, json!({})),
        ),
        (&["title", elsewhere][..], String::new()),
        (&["approve", "muse"][..], "not JSON".to_string()),
    ] {
        let output = hook(&home, args, &[], &input);
        assert!(
            output.status.success() && output.stdout.is_empty() && output.stderr.is_empty(),
            "{args:?}: {output:?}"
        );
    }
    assert!(
        !socket_exists(&home.daemon_socket()),
        "a hook started Facade Framework"
    );
    let claude = home.start_as("claude", &[KEEPS_WRITING]);
    let file = hook_session_file(&home, &claude.id);
    let job = hook(
        &home,
        &["session-start", file.to_str().unwrap()],
        &[
            ("FACADE_AGENT", claude.id.as_str()),
            ("CLAUDE_JOB_DIR", "/tmp/job"),
        ],
        input("SessionStart", SESSION, json!({})),
    );
    assert!(job.status.success() && job.stdout.is_empty(), "{job:?}");
    std::thread::sleep(secs(2));
    assert_ne!(
        inspected_session(&home, "claude"),
        SESSION,
        "a background job's session was recorded"
    );
}
