//! Dispatches `facade machine` commands and implements `add` and `connect`.

mod admin;
mod connection;
mod login;
mod roster;

pub(crate) use admin::remove_over_ssh;

use std::io::{self, BufReader, IsTerminal};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use anyhow::Context as _;
use facade_base::api_v1::ErrorBody;
use facade_base::api_v1::daemon::ConnectionKind;
use facade_base::model::terminal::display_name;
use facade_base::paths::decode_home_hex;
use facade_base::ssh::{self, SshMode};

use crate::arguments::{MachineAction, ServeArgs, SshTarget};
use crate::daemon_client::{connect_or_start, machine_socket, select_home};
use crate::errors::ServeFailure;
use crate::output::println_or_end;

// The wire representation is also checked by the existing protocol round-trip test.
#[cfg(test)]
use facade_base::api_v1::daemon::MachineListResult;

use connection::{print_logout_cleanup, print_trust, relay_machine, serve_stdio};
use login::{
    Bootstrap, CONSOLE_INTERRUPTED, Caller, ConsoleInterrupted, bootstrap_ssh, read_bootstrap_line,
    reconnect_tip,
};

fn decode_home(hex: Option<String>, home: Option<PathBuf>) -> anyhow::Result<Option<PathBuf>> {
    let home = match hex {
        Some(hex) => {
            Some(PathBuf::from(decode_home_hex(&hex).map_err(|error| {
                ErrorBody::invalid_argument(error.to_string())
            })?))
        }
        None => home,
    };
    if let Some(path) = &home
        && (!path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0))
    {
        return Err(ErrorBody::invalid_argument(ServeFailure::RelativeHome.to_string()).into());
    }
    Ok(home)
}

/// Runs the machine command. It connects to the daemon only in the branches that need it.
pub(crate) fn run(action: MachineAction) -> anyhow::Result<i32> {
    match action {
        MachineAction::Add {
            target,
            bidirectional,
        } => return add(target, bidirectional),
        MachineAction::Link {
            target,
            bidirectional,
        } => return admin::link(target, bidirectional).or_else(interrupted_exit),
        MachineAction::Connect(target) => return foreground(target).or_else(interrupted_exit),
        // SEC-47: this one edit and nothing else, with no daemon.
        MachineAction::AuthorizedKeys { edit, ask } => {
            let edit = ssh::KeyEdit::parse(&edit)?;
            anyhow::ensure!(
                !ask || matches!(edit, ssh::KeyEdit::Remove { .. }),
                "--ask takes a removal"
            );
            let changed = match edit.apply() {
                // Facade Extension has no way to raise Windows' prompt of its own.
                Err(error) if ask && error.is::<ssh::AdministratorRequiredError>() => {
                    edit.apply_elevated().ok_or(error)?
                }
                result => result?,
            };
            return Ok(if changed { 0 } else { ssh::KEY_EDIT_UNCHANGED });
        }
        MachineAction::List => roster::list(&mut connect_or_start()?)?,
        MachineAction::Remove {
            machine,
            bidirectional,
        } => {
            let mut daemon = connect_or_start()?;
            return if bidirectional {
                roster::remove_both(&mut daemon, machine)
            } else {
                roster::remove(&mut daemon, machine)
            };
        }
        MachineAction::Rename { machine, name } => {
            roster::rename(&mut connect_or_start()?, machine, name)?;
        }
        MachineAction::Serve(ServeArgs {
            home,
            home_hex,
            no_start,
            expected_machine_id,
        }) => {
            select_home(decode_home(home_hex, home)?);
            // The home the connection names, which can differ from the one at the start.
            facade_base::perf::start("serve");
            return serve_stdio(
                BufReader::new(io::stdin()),
                io::stdout().lock(),
                !no_start,
                expected_machine_id.as_deref(),
                &machine_socket,
            );
        }
        MachineAction::SshAdmin { home_hex, probe } => {
            select_home(decode_home(home_hex, None)?);
            if probe {
                println_or_end!("facade-ssh-admin");
                return Ok(0);
            }
            admin::serve()?;
        }
    }
    Ok(0)
}

#[cfg(test)]
fn machine_list_json(listed: &MachineListResult) -> serde_json::Result<serde_json::Value> {
    serde_json::to_value(listed)
}

fn interrupted_exit(error: anyhow::Error) -> anyhow::Result<i32> {
    if error.is::<ConsoleInterrupted>() {
        Ok(CONSOLE_INTERRUPTED)
    } else {
        Err(error)
    }
}

/// Leaves the saved connection with the process that opened it once the daemon confirms it.
fn add(target: SshTarget, bidirectional: bool) -> anyhow::Result<i32> {
    let mut command = Command::new(std::env::current_exe()?);
    // Keep terminal diagnostics live, and let callers capturing this command see EOF when it
    // returns. The link can outlive the command's redirected output.
    let stderr = if io::stderr().is_terminal() {
        Stdio::inherit()
    } else {
        Stdio::piped()
    };
    command
        .args(["machine", "link"])
        .stdin(Stdio::inherit())
        .stderr(stderr)
        .stdout(Stdio::piped());
    if bidirectional {
        command.arg("--bidirectional");
    }
    if let Some(home) = target.home {
        command.arg(format!("--home={home}"));
    }
    command.args(target.ssh_args);
    ssh::keep_redirected_output_private().context("Could not keep the caller's output private")?;
    let mut link = command
        .spawn()
        .context("Could not start the saved machine connection")?;
    let diagnostics = link.stderr.take().map(|mut stderr| {
        std::thread::spawn(move || {
            let _ = io::copy(&mut stderr, &mut io::stderr());
        })
    });
    let stdout = link
        .stdout
        .take()
        .expect("The machine connection has no output pipe");
    let received = read_bootstrap_line(&mut BufReader::new(stdout))
        .context("Could not read the saved machine connection result")
        .and_then(|receipt| {
            receipt
                .map(|line| {
                    serde_json::from_slice::<admin::Receipt>(&line)
                        .context("The machine connection returned an invalid result")
                })
                .transpose()
        });
    if let Ok(Some(receipt)) = &received {
        return Ok(receipt.print());
    }
    if received.is_err() {
        let _ = link.kill();
    }
    let status = link.wait();
    if let Some(diagnostics) = diagnostics {
        let _ = diagnostics.join();
    }
    received?;
    let status = status?;
    anyhow::ensure!(
        !status.success(),
        "The connection process ended before confirming the saved connection"
    );
    Ok(status.code().unwrap_or(1))
}

fn foreground(mut target: SshTarget) -> anyhow::Result<i32> {
    target.identify_login();
    let words = ssh::ssh_login_args(
        &target.ssh_args,
        SshMode::Connect,
        None,
        target.remote_system(),
    )
    .map_err(|error| ErrorBody::invalid_argument(error.to_string()))?;
    let daemon = connect_or_start()?;
    let session = bootstrap_ssh(&target, &words, Bootstrap::Connect, true, Caller::Shell)
        .map_err(|error| target.explain_unidentified_login(error))?;
    let mut machine = String::new();
    relay_machine(
        &target,
        ConnectionKind::Temporary,
        None,
        daemon,
        session,
        |connected| {
            if connected.first_connection {
                print_trust(&connected.machine);
            }
            machine = display_name(&connected.machine.name);
            eprintln!("Connected to {machine}. Press Ctrl+C to disconnect.");
            print_logout_cleanup(&connected.machine);
            Ok(())
        },
    )?;
    Err(anyhow::anyhow!(
        "The connection to {machine} was lost.\n  Tip: {}",
        reconnect_tip(&target)
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{MachineListResult, machine_list_json};

    #[test]
    fn machine_list_json_preserves_routes_and_connection_details_from_the_same_reply() {
        let wire = json!({ "machines": [
            {
                "machine_id": "here", "short_id": "here", "boot_id": "boot", "name": "local", "build": "0.1.6+test",
                "selector": "local", "state": "online", "route": [],
                "connections": [{
                    "machine_id": "peer", "initiator_machine_id": "here", "kind": "temporary",
                    "state": "connected",
                }],
            },
            {
                "machine_id": "peer", "short_id": "peer", "name": "reachable", "selector": "reachable",
                "state": "online", "route": ["relay", "peer"],
                "connections": [{
                    "machine_id": "here", "initiator_machine_id": "here", "kind": "saved",
                    "transport": { "kind": "ssh", "ssh_destination": "qa@peer",
                        "ssh_args": ["-p", "2222", "qa@peer"], "remote_home": "/home/qa/facade" },
                    "state": "disconnected",
                }],
            },
            {
                "machine_id": "saved", "short_id": "saved", "name": "saved", "selector": "saved",
                "state": "disconnected",
                "connections": [{
                    "machine_id": "here", "initiator_machine_id": "here", "kind": "saved",
                    "transport": { "kind": "ssh", "ssh_destination": "qa@saved", "ssh_args": ["qa@saved"] },
                    "state": "disconnected",
                }],
            },
            {
                "machine_id": "closed", "short_id": "closed", "name": "offline", "selector": "offline",
                "state": "ssh_interaction_required", "last_seen": "2026-11-18T20:00:55.123Z",
                "ssh_error": "qa@closed: Permission denied (publickey,password).",
                "connections": [{
                    "machine_id": "here", "initiator_machine_id": "here", "kind": "saved",
                    "transport": { "kind": "ssh", "ssh_destination": "qa@closed", "ssh_args": ["qa@closed"] },
                    "state": "ssh_interaction_required",
                    "ssh_interaction": { "message": "needs a login", "command": ["ssh", "qa@closed"] },
                }],
            },
        ] });
        let list: MachineListResult = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(machine_list_json(&list).unwrap(), wire);
    }
}
