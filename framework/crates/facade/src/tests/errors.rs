//! The error catalog's lines, and how a service's failure becomes a catalog row or keeps the
//! service's words.

use std::io;
use std::path::PathBuf;

use facade_base::api_v1::daemon::{AgentLabel, SendWait};
use facade_base::api_v1::{ErrorBody, ErrorData};
use serde_json::{Value, json};

use crate::errors::{
    AgentCommand, Problem, about_connection, agent_failed, cli_list_failed, desktop_start_failed,
    exit_code, query_failed, send_failed, start_failed, stop_diagnostic, stop_failed, words,
};

fn given(text: &str) -> String {
    text.to_string()
}

/// Every row of the catalog the command line words without a service, and its exit code.
#[test]
fn each_catalog_row_prints_its_error_and_tip() {
    let rows: Vec<(Problem, &str, i32)> = vec![
        (
            Problem::Ended {
                diagnostic: given("a3@laptop has ended"),
                agent: given("a3@laptop"),
            },
            "Error: a3@laptop has ended\n  Tip: Run 'facade screen a3@laptop' to read its final \
             terminal output or 'facade resume a3@laptop' to resume it.",
            1,
        ),
        (
            Problem::MissingCli {
                available: vec![given("example")],
            },
            concat!(
                "Error: No coding CLI was specified.\n",
                "Available CLIs: example\n",
                "Usage: facade start [OPTIONS] <CLI> [CLI_ARGS]...\n",
                "Example: facade start codex\n",
                "Run 'facade start --help' for examples and options."
            ),
            2,
        ),
        (
            Problem::Settings {
                diagnostic: given("/home/you/.facade/facade.json:3:7: expected a string"),
            },
            "Error: Could not use the settings file: /home/you/.facade/facade.json:3:7: expected a \
             string\n  Tip: Please fix the settings file, then try again.",
            1,
        ),
    ];
    for (problem, lines, code) in rows {
        assert_eq!(problem.to_string(), lines, "{problem:?}");
        assert_eq!(problem.exit_code(), code, "{problem:?}");
    }
}

#[test]
fn an_unreachable_framework_names_the_log_to_check() {
    let log = PathBuf::from("/home/you/.facade/framework/logs/keeper.log");
    let problem = Problem::Unreachable {
        why: given(
            "The Facade Framework keeper exited before it was ready and wrote no log entries",
        ),
        log: Some(log.clone()),
    };
    assert_eq!(
        problem.to_string(),
        format!(
            "Error: Could not connect to Facade Framework: The Facade Framework keeper exited \
             before it was ready and wrote no log entries\n  Tip: Check '{}' for details.",
            log.display()
        )
    );
    let problem = Problem::Unreachable {
        why: given("permission denied"),
        log: None,
    };
    assert_eq!(
        problem.to_string(),
        "Error: Could not connect to Facade Framework: permission denied"
    );
}

/// START-66: the nested keeper refusal keeps both outer Shell clauses and one inner Tip.
#[test]
fn start_66_the_keeper_refusal_keeps_the_existing_shell_wrappers() {
    let inner = anyhow::anyhow!(
        "Facade Framework could not verify that the keeper can request folder access for itself \
         on macOS. Startup was stopped.\n  Tip: Please update Facade Framework. If you already \
         have the latest version, report this error to the Facade Framework maintainers and \
         include your macOS version."
    );
    let failed = inner.context("Could not start keeper from /example/.keeper/facade");
    let problem = Problem::Unreachable {
        why: format!("{failed:#}"),
        log: None,
    };
    assert_eq!(
        problem.to_string(),
        "Error: Could not connect to Facade Framework: Could not start keeper from \
         /example/.keeper/facade: Facade Framework could not verify that the keeper can request \
         folder access for itself on macOS. Startup was stopped.\n  Tip: Please update Facade \
         Framework. If you already have the latest version, report this error to the Facade \
         Framework maintainers and include your macOS version."
    );
}

/// A service failure, as the command's call returns it.
fn refused(reason: &str, message: &str) -> anyhow::Error {
    refusal(reason, message, Value::Null).into()
}

fn refusal(reason: &str, message: &str, details: Value) -> ErrorBody {
    ErrorBody {
        code: -32000,
        message: given(message),
        data: ErrorData {
            reason: given(reason),
            details: details.as_object().cloned(),
        },
    }
}

fn agent_label(
    agent_id: &str,
    machine: &str,
    name: &str,
    state: &str,
    resumable: bool,
) -> AgentLabel {
    serde_json::from_value(json!({
        "reference": { "agent_id": agent_id, "machine_id": machine },
        "address": format!("{agent_id}@{machine}"), "name": name, "cli": "fake",
        "type": if state == "online" { "guest" } else { "managed" },
        "state": state, "resumable": resumable,
    }))
    .expect("a public agent label")
}

#[test]
fn shell_14_pending_stop_requires_a_resolved_number() {
    let agent = agent_label("a3", "laptop", "Painter", "idle", true);
    let busy = "Agent a3 is running or already resuming";
    let render = |input: &str, pending: Option<bool>| {
        let mut details = json!({ "agents": [agent] });
        if let Some(pending) = pending {
            details["stop_pending"] = json!(pending);
        }
        words(&agent_failed(
            AgentCommand::Resume,
            input,
            refusal("unavailable", busy, details).into(),
        ))
    };
    let stopping =
        "Error: Painter (a3@laptop) is stopping.\n  Tip: Wait until the CLI exits, then try again.";
    for number in ["a3@laptop", "a3", "#a3"] {
        assert_eq!(render(number, Some(true)), stopping);
    }
    let running = "Error: Painter (a3@laptop) is already running.\n  \
                   Tip: Run 'facade attach a3@laptop' to open its terminal.";
    assert_eq!(render("a3", None), running);
    assert_eq!(render("a3", Some(false)), running);
    assert_eq!(render("Painter", Some(true)), running);
    assert_eq!(render("a7", Some(true)), running);
}

#[test]
fn a_start_without_a_cli_says_why_a_machine_s_clis_could_not_be_listed() {
    let missing = refused(
        "not_found",
        "Facade Framework is not installed on sshlab@devbox. Starting an agent there installs it.",
    );
    assert_eq!(
        words(&cli_list_failed("devbox", missing)),
        "Error: Could not list the CLIs on \"devbox\": Facade Framework is not installed on \
         sshlab@devbox. Starting an agent there installs it.\n  \
         Tip: Specify a CLI to start, for example 'facade start --machine devbox codex'."
    );
}

#[test]
fn a_service_refusal_keeps_its_diagnostic_and_lists_its_candidates() {
    let row = |given: &str, reason: &str, message: &str| {
        words(&agent_failed(
            AgentCommand::Screen,
            given,
            refused(reason, message),
        ))
    };
    assert_eq!(
        row("a9", "not_found", "no agent a9"),
        "Error: No agent or guest matches \"a9\".\n  Tip: Run 'facade list' to find an agent."
    );
    let sleeping = refusal(
        "not_found",
        "no agent \"Later\" was found. ssh-us is sleeping and was not searched",
        json!({ "machines": [{
            "machine_id": "us-id", "short_id": "us", "name": "ssh-us", "selector": "ssh-us",
            "state": "sleeping", "status": "unavailable",
        }] }),
    );
    assert_eq!(
        words(&agent_failed(
            AgentCommand::Screen,
            "Later",
            sleeping.into()
        )),
        "Error: No agent or guest matches \"Later\".\nssh-us is sleeping and was not searched; use \
         Later@ssh-us to target it, or run 'facade resume' to list resumable agents and sessions \
         there."
    );
    let unreachable = refusal(
        "not_found",
        "no agent \"us-pi\" was found. ssh-us could not be searched",
        json!({ "machines": [{
            "machine_id": "us-id", "short_id": "us", "name": "ssh-us", "selector": "ssh-us",
            "state": "unreachable", "status": "unavailable",
            "error": "Could not reach laptop: it is not connected.",
        }] }),
    );
    assert_eq!(
        words(&agent_failed(
            AgentCommand::Send,
            "us-pi",
            unreachable.into()
        )),
        "Error: No active agent or guest matches \"us-pi\".\nssh-us could not be searched: \
         Could not reach laptop: it is not connected."
    );
    // A machine running a newer build is named with why, and to upgrade this one, as in list.
    for command in [AgentCommand::Send, AgentCommand::Attach] {
        let newer = refusal(
            "not_found",
            "no agent \"mix-eu\" was found. ssh-eu could not be searched",
            json!({ "machines": [{
                "machine_id": "eu-id", "short_id": "eu", "name": "ssh-eu", "selector": "ssh-eu",
                "state": "unreachable", "status": "unavailable",
                "error": "Facade Framework on sshlab@eu is newer than local build 0.0.2. Upgrade \
                          local Facade Framework and retry.",
            }] }),
        );
        assert_eq!(
            words(&agent_failed(command, "mix-eu", newer.into())),
            "Error: No active agent or guest matches \"mix-eu\".\nssh-eu could not be searched: \
             Facade Framework on sshlab@eu is newer than local build 0.0.2. Upgrade local Facade \
             Framework and retry."
        );
    }
    let missing = agent_failed(
        AgentCommand::Stop,
        "nobody",
        refused("not_found", "no agent nobody"),
    );
    assert_eq!(
        stop_diagnostic(&missing, true),
        (
            given("Error: No active agent or guest matches \"nobody\"."),
            Some("Run 'facade list' to check running agents and connected guests."),
        )
    );
    let guest = stop_failed(
        "a5@laptop",
        Some(&agent_label("a5", "laptop", "Cursor", "online", false)),
        refusal("unsupported", "a5@laptop is a guest", Value::Null),
    );
    let guest_line =
        "Error: Cursor (a5@laptop) is a guest and cannot be stopped by Facade Framework.";
    assert_eq!(
        stop_diagnostic(&guest, false),
        (
            format!("{guest_line}\n  Tip: Stop the guest from the application running it."),
            None,
        )
    );
    assert_eq!(stop_diagnostic(&guest, true), (given(guest_line), None));

    let candidates = json!({ "candidates": ["a1@laptop", "a2@gpu"] });
    let multiple = refusal(
        "ambiguous_reference",
        "more than one agent matches Ada",
        candidates.clone(),
    );
    assert_eq!(
        words(&agent_failed(AgentCommand::Screen, "Ada", multiple.into())),
        "Error: more than one agent matches Ada\n  Tip: Choose a1@laptop, a2@gpu."
    );

    let mut details = candidates;
    details["agents"] = json!([
        agent_label("a1", "laptop", "Ada", "idle", false),
        agent_label("a2", "gpu", "Ada", "working", false),
    ]);
    let multiple = refusal(
        "ambiguous_reference",
        "more than one agent matches Ada",
        details,
    );
    let error = agent_failed(AgentCommand::Screen, "Ada", multiple.into());
    let text = words(&error);
    assert!(text.starts_with("Error: More than one active agent or guest is named \"Ada\"."));
    for candidate in ["a1@laptop", "a2@gpu", "Idle", "Working"] {
        assert!(text.contains(candidate), "{text}");
    }
    assert!(text.ends_with("  Tip: Use the full agent address.\nExample: facade screen a1@laptop"));
    assert_eq!(exit_code(&error), 1);

    assert_eq!(
        row(
            "a1",
            "partial_input",
            "a1@laptop ended after 3 of 9 characters were typed"
        ),
        "Error: a1@laptop ended after 3 of 9 characters were typed"
    );
    assert_eq!(
        row("a1", "unavailable", "a1@laptop has no recorded session"),
        "Error: a1@laptop has no recorded session"
    );
}

#[test]
fn a_send_to_an_ended_agent_names_the_agent_the_service_gives() {
    let ended = refusal(
        "ended",
        "a2@gpu has ended",
        json!({ "agents": [agent_label("a2", "gpu", "Bob", "ended", true)] }),
    );
    let error = send_failed(SendWait::Delivery, "bob", 30, ended.into());
    assert_eq!(
        words(&error),
        "Error: Bob (a2@gpu) has stopped and cannot receive messages.\n  \
         Tip: Run 'facade resume a2@gpu' to resume it."
    );
    assert_eq!(exit_code(&error), 1);
}

/// SHELL-17. A timed-out local wait has no receipt, even when the transport carries errno text.
#[test]
fn a_local_send_timeout_reports_an_unknown_outcome() {
    let timeout = || {
        io::Error::new(
            io::ErrorKind::TimedOut,
            "Resource temporarily unavailable (os error 11)",
        )
        .into()
    };
    let inbox = send_failed(SendWait::Inbox, "ada", 4, timeout());
    assert_eq!(
        words(&inbox),
        "Error: Could not confirm that the message was saved in ada's inbox.\n  \
         Tip: Confirm with the recipient before sending it again."
    );
    assert_eq!(exit_code(&inbox), 1);
    for (mode, awaited) in [
        (SendWait::Delivery, "delivery confirmation"),
        (SendWait::Result, "a reply"),
    ] {
        let error = send_failed(mode, "ada", 4, timeout());
        assert_eq!(
            words(&error),
            format!(
                "Error: The send to ada timed out while waiting for {awaited}.\n\
                 The message may not have been saved in the inbox, may still be queued, or may already have been delivered.\n  \
                 Tip: For a managed agent, run 'facade screen -- ada' to check its terminal. \
                 Confirm with the recipient before sending it again."
            )
        );
        assert_eq!(exit_code(&error), 1);
    }
}

#[test]
fn a_reply_timeout_names_the_message_by_its_machine() {
    let machine = "2fd90b5c-4dde-4f33-bb78-3a42d5bf679e";
    let message_ref = json!({ "machine_id": machine, "message_id": "m51" });
    let timeout = || -> anyhow::Error {
        refusal(
            "reply_timeout",
            "No reply before the deadline. The message was delivered.",
            json!({ "message_ref": message_ref }),
        )
        .into()
    };
    let addressed = refusal(
        "reply_timeout",
        "No reply to m51@ssh-eu was received before the deadline. The message was delivered.",
        json!({ "message_ref": message_ref, "message_address": "m51@ssh-eu" }),
    );
    let named = send_failed(SendWait::Result, "worker", 8, addressed.into());
    assert_eq!(
        words(&named),
        "Error: No reply to m51@ssh-eu was received within 8 seconds. The message was delivered."
    );
    let written = send_failed(SendWait::Result, "a1@ssh-eu", 8, timeout());
    assert_eq!(
        words(&written),
        "Error: No reply to m51@ssh-eu was received within 8 seconds. The message was delivered."
    );
    let unknown = send_failed(SendWait::Result, "worker", 8, timeout());
    assert_eq!(
        words(&unknown),
        format!(
            "Error: No reply to m51@{machine} was received within 8 seconds. The message was \
             delivered."
        )
    );
}

#[test]
fn a_settings_file_that_cannot_be_used_gets_the_fix_tip() {
    let said = words(&refused(
        "configuration_invalid",
        "/home/you/.facade/facade.json:3:7: expected a string; the request was not executed",
    ));
    assert_eq!(
        said,
        "Error: Could not use the settings file: /home/you/.facade/facade.json:3:7: expected a \
         string\n  Tip: Please fix the settings file, then try again."
    );
}

/// The rows of failures between machines, from the facts the command and the service give.
#[test]
fn machine_rows_print_their_error_and_tip() {
    let rows: Vec<(Problem, &str)> = vec![
        (
            Problem::NoFacade {
                destination: given("gpu"),
            },
            "Error: Could not find Facade Framework on gpu.\n  Tip: Please run the Facade Framework \
             installer on gpu, then try again.",
        ),
        (
            Problem::SshLogin {
                machine: given("gpu"),
                repair: ["facade", "machine", "add", "gpu"].map(given).to_vec(),
            },
            "Error: SSH login is required for gpu.\n  Tip: Run 'facade machine add gpu'.",
        ),
        (
            Problem::NoMachine {
                given: given("lab"),
            },
            "Error: No machine matches 'lab'.\n  Tip: Run 'facade machine list' to find a machine.",
        ),
    ];
    for (problem, printed) in rows {
        assert_eq!(problem.to_string(), printed);
        assert_eq!(problem.exit_code(), 1);
    }
    let message = "No offered API version is supported.";
    let incompatible = refusal(
        "protocol_incompatible",
        message,
        json!({ "supported_api_versions": [1] }),
    );
    let error = about_connection("gpu", incompatible.into());
    assert_eq!(words(&error), format!("Error: {message}"));
    assert_eq!(exit_code(&error), 1);
}

/// A stop of a resolved agent whose machine stopped responding reports an unconfirmed exit.
#[test]
fn an_unconfirmed_remote_stop_names_the_resolved_agent() {
    let body = refusal(
        "unavailable",
        "gpu stopped responding",
        json!({
            "execution": "outcome_unknown",
            "machine": { "machine_id": "3f9a2c1d-0000-4000-8000-000000000000", "name": "gpu" },
        }),
    );
    let agent = agent_label("a17", "gpu", "Pixel", "idle", false);
    let error = stop_failed("a17@gpu", Some(&agent), body);
    assert_eq!(
        words(&error),
        "Error: Could not confirm that Pixel (a17@gpu) stopped.\n  \
         Tip: Run 'facade status a17@gpu' to check its state."
    );
}

/// `stop` of a name that some machines did not answer says which, as any command does.
#[test]
fn a_name_search_some_machines_did_not_answer_names_them_for_stop() {
    let body = refusal(
        "unavailable",
        "not every machine answered the search for Pixel",
        json!({
            "execution": "not_executed",
            "unanswered": [{ "machine_id": "3f9a2c1d-0000-4000-8000-000000000000", "name": "gpu" }],
        }),
    );
    let error = agent_failed(AgentCommand::Stop, "Pixel", body.into());
    assert_eq!(
        words(&error),
        "Error: not every machine answered the search for Pixel"
    );
}

/// LIFE-48: the Shell renders the session refusal with one Error prefix and a separate Tip.
#[test]
fn a_start_s_unnamed_session_refusal_separates_the_shell_tip() {
    let message = "Grok Build does not report which session --continue opens, so Facade Framework \
                   could not resume this agent. Use '--resume <session ID>' to name the session, \
                   or run 'facade resume' to choose a saved session.";
    for machine in [None, Some("devbox")] {
        let error = start_failed("grok", machine, None, refused("invalid_argument", message));
        assert_eq!(
            words(&error),
            "Error: Grok Build does not report which session --continue opens, so Facade Framework \
             could not resume this agent.\n  Tip: Use '--resume <session ID>' to name the session, \
             or run 'facade resume' to choose a saved session."
        );
        assert_eq!(exit_code(&error), 1);
    }
}

/// NET-56: the cold-start warning keeps the recorded reason and ends it with one period.
#[test]
fn net_56_desktop_start_warning_keeps_the_reason_and_two_lines() {
    for (why, reason) in [
        ("OpenConsole.exe is missing", "OpenConsole.exe is missing"),
        (
            "schtasks.exe /create reported: ERROR: Access is denied.",
            "schtasks.exe /create reported: ERROR: Access is denied",
        ),
        (
            "schtasks.exe /run failed with exit code 1",
            "schtasks.exe /run failed with exit code 1",
        ),
        ("schtasks.exe /run failed", "schtasks.exe /run failed"),
    ] {
        assert_eq!(
            desktop_start_failed(why),
            format!(
                "Warning: Facade Framework started in this SSH session, not in the Windows \
                 desktop session, because {reason}.\n  Tip: After Facade Framework's agents on this \
                 machine end, open a terminal on the Windows desktop using the same account as \
                 this SSH session, then run 'facade status'."
            )
        );
    }
}

/// A start's missing program comes from `program_not_on_path`, not from the words around it; where
/// the machine read PATH from the login shell, the file to change follows it.
#[test]
fn a_start_s_missing_program_keeps_the_login_shell_s_advice() {
    let hint = "Facade Framework reads PATH from zsh as a login shell without a terminal. This \
                reads ~/.zprofile but not ~/.zshrc.\n  Tip: Please add the CLI's folder to PATH in \
                ~/.zprofile.";
    let start = |message: &str, missing: Value| {
        words(&start_failed(
            "claude",
            Some("ssh-eu"),
            None,
            refusal(
                "not_found",
                message,
                json!({ "program_not_on_path": missing }),
            )
            .into(),
        ))
    };
    assert_eq!(
        start(
            &format!(
                "claude was not found on the login shell's PATH in /home/me, and clis.claude does \
                 not specify its location. {hint}\nAvailable CLIs: codex."
            ),
            json!({ "program": "claude", "login_shell": hint }),
        ),
        format!(
            "Error: Could not start \"claude\" on ssh-eu. claude was not found on PATH. {hint}"
        )
    );
    assert_eq!(
        start(
            "~/.facade/facade.json:3:20: clis.claude.program is set to \"my claude\", which was not \
             found on the terminal's PATH in /home/me\nAvailable CLIs: codex.",
            json!({ "program": "my claude" }),
        ),
        "Error: Could not start \"claude\" on ssh-eu. my claude was not found on PATH."
    );
}

/// The advice for a machine that could not be reached follows `unreached`, not the words of the
/// message: where no connection is saved, what to run on either machine; through another machine,
/// the usual check; otherwise the connection's failure with the machine's name.
#[test]
fn an_unreached_machine_gets_the_advice_its_reason_calls_for() {
    let failed = |message: &str, unreached: Value| {
        let mut details = json!({
            "execution": "not_executed",
            "machine": { "machine_id": "laptop-id", "name": "laptop" },
        });
        if !unreached.is_null() {
            details["unreached"] = unreached;
        }
        words(&query_failed(
            "list",
            Some("laptop"),
            refusal("unavailable", message, details).into(),
        ))
    };
    let unsaved = "Could not reach laptop: it is not connected, and this machine has no saved \
                   connection to it. The request did not run.";
    assert_eq!(
        failed(unsaved, json!("no_saved_connection")),
        format!(
            "Error: {unsaved}\n  Tip: On laptop, run 'facade machine connect' to connect to this \
             machine, or run 'facade machine add' here to save a connection to laptop."
        )
    );
    let through = "Could not reach laptop through middle: ssh: connect to host middle: Connection \
                   refused";
    assert_eq!(
        failed(through, json!("saved_hop")),
        format!(
            "Error: {through}\n  Tip: Run 'facade machine list' to check the connection status."
        )
    );
    assert_eq!(
        failed(unsaved, Value::Null),
        format!(
            "Error: Could not connect to machine \"laptop\": {unsaved}\n  Tip: Run 'facade machine \
             list' to check the connection status."
        )
    );
}

/// A machine that could not be searched reads the same to a person as to a model, including where
/// its query gave no reason.
#[test]
fn an_unsearched_machine_reads_as_the_daemon_says_it() {
    let missing = refusal(
        "not_found",
        "no agent \"Later\" was found. ssh-us could not be searched: it could not be reached",
        json!({ "machines": [{
            "machine_id": "us-id", "short_id": "us", "name": "ssh-us", "selector": "ssh-us",
            "state": "connecting", "status": "error",
        }] }),
    );
    assert_eq!(
        words(&agent_failed(AgentCommand::Screen, "Later", missing.into())),
        "Error: No agent or guest matches \"Later\".\nssh-us could not be searched: it could not \
         be reached."
    );
}

/// A query that found no Facade Framework on the machine it names shows the service's words alone:
/// they say that nothing was installed and what installs it.
#[test]
fn a_query_without_an_installation_says_what_installs_it() {
    let missing = "Facade Framework is not installed on sshlab@staging; nothing was installed. \
                   Start an agent there over a direct connection, or use the CLI command \
                   'facade machine add' to install it.";
    for command in ["list", "resume"] {
        let refused = refusal(
            "not_found",
            missing,
            json!({ "unreached": "not_installed" }),
        );
        assert_eq!(
            words(&query_failed(command, Some("staging"), refused.into())),
            format!("Error: {missing}")
        );
    }
}
