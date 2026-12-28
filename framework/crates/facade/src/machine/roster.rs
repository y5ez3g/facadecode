//! The machine roster and the receipts for changes to it.

use std::time::SystemTime;

use anyhow::Context as _;
use facade_base::address::{display_machine_id, parse_machine_selector};
use facade_base::api_v1::daemon::{
    ConnectionKind, MachineConnection, MachineInfo, MachineList, MachineQuery, MachineRemove,
    MachineRemoveArgs, MachineRemoveResult, MachineRename, MachineRenameArgs, MachineState,
    RemovalScope, RemovalStatus, RemovalThereStatus, SshTransport,
};
use facade_base::api_v1::daemon_client::DaemonClient;
use facade_base::api_v1::{ErrorBody, NoArgs};
use facade_base::model::machine::MachineIdentity;
use facade_base::model::terminal::display_name;
use facade_base::time::parse_iso_time;
use serde::Deserialize;

use super::admin::{RevocationFailure, revoke_key_with_permission};
use super::login::{machine_command_tip, saved_login, ssh_reason};
use crate::errors::{about_machine, repair_command};
use crate::output::{println_or_end, single_line, table};

pub(super) fn list(daemon: &mut DaemonClient) -> anyhow::Result<()> {
    let listed = daemon.call::<MachineList>(NoArgs {})?;
    let visible = identities(&listed.machines);
    let local_id = daemon.hello_result.machine_id.as_str();
    let mut ordered: Vec<_> = listed.machines.iter().collect();
    ordered.sort_by_key(|machine| machine.machine_id != local_id);
    let local_connections = ordered
        .first()
        .filter(|machine| machine.machine_id == local_id)
        .map_or(&[][..], |machine| machine.connections.as_slice());
    let mut diagnostics = Vec::new();
    let rows: Vec<_> = ordered
        .iter()
        .map(|machine| {
            let local = machine.machine_id == local_id;
            let saved = saved_ssh(local_connections, local_id, &machine.machine_id);
            let id =
                display_machine_id(&machine.machine_id, &visible).unwrap_or_else(|_| "-".into());
            if !local {
                diagnostics.extend(diagnostic(machine, &id));
            }
            let route = match machine.route.as_deref() {
                _ if saved.is_some() => "Direct".into(),
                Some([hop, .., _]) => {
                    let via = ordered
                        .iter()
                        .find(|row| row.machine_id == *hop)
                        .map_or(hop, |row| &row.selector);
                    format!("Via {via}")
                }
                Some([_]) => "Direct".into(),
                _ => "-".into(),
            };
            let version = machine
                .build
                .as_deref()
                .map_or("-", facade_base::build::version_text);
            vec![
                machine.name.clone(),
                id,
                state_label(machine.state, local).into(),
                version.into(),
                route,
                if local {
                    "-"
                } else if saved.is_some() {
                    "Yes"
                } else {
                    "No"
                }
                .into(),
            ]
        })
        .collect();
    println_or_end!(
        "{}",
        table(&["Name", "ID", "State", "Version", "Route", "Saved"], &rows)
    );
    for diagnostic in diagnostics {
        eprintln!("{diagnostic}");
    }
    if matches!(ordered.as_slice(), [machine] if machine.machine_id == local_id) {
        eprintln!(
            "No other machines are connected.\n  Tip: Run 'facade machine add devbox' to connect a machine."
        );
    }
    Ok(())
}

/// SEC-36: has this machine's key taken back from the other machine and the saved connection
/// removed, and says what became of each. This machine's key files are left alone.
pub(super) fn remove(daemon: &mut DaemonClient, machine: String) -> anyhow::Result<i32> {
    daemon.disable_auto_reconnect();
    // For how a later command can name the machine. The daemon says which one the words name.
    let machines = daemon.call::<MachineList>(NoArgs {})?.machines;
    let removed = daemon
        .call::<MachineRemove>(removal(&machine, RemovalScope::Plain))
        .map_err(|error| edit_error(daemon, &machine, None, error))?;

    let given = removed.name.as_deref().unwrap_or(&machine);
    let name = display_name(given);
    // A later command names the machine by its name only where that name is its own.
    let shared_name = machines
        .iter()
        .any(|row| row.machine_id != removed.machine_id && row.name == given);
    let reference = if shared_name {
        &removed.machine_id
    } else {
        given
    };
    let again = |words: &[&str]| {
        let command = |reference: &str| {
            let mut command: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
            command.push(reference.to_owned());
            repair_command(&command)
        };
        command(reference)
            .or_else(|_| command(&removed.machine_id))
            .unwrap_or_else(|words| words.join(" "))
    };

    let mut code = 0;
    if let Some(saved) = &removed.transport
        && let Some(there) = &removed.there
    {
        let key = there.key.as_ref();
        let unconfirmed = match (there.status, key.map(|step| step.status)) {
            (RemovalThereStatus::Refused, _) => {
                println_or_end!(
                    "{name} no longer accepts this machine's Facade Framework SSH key. Its connection and authorization settings could not be checked."
                );
                None
            }
            (RemovalThereStatus::Answered, Some(RemovalStatus::Removed)) => {
                println_or_end!("Removed the Facade Framework SSH key from {name}.");
                None
            }
            (RemovalThereStatus::Answered, Some(RemovalStatus::Absent)) => {
                println_or_end!(
                    "No Facade Framework SSH key from this machine was found on {name}."
                );
                None
            }
            _ => there
                .reason
                .as_deref()
                .or_else(|| key.and_then(|step| step.reason.as_deref())),
        };
        if let Some(reason) = unconfirmed {
            code = 1;
            eprintln!(
                "Warning: Could not remove the Facade Framework SSH key from {name}: {}. {name} may still accept it.",
                reason.trim_end_matches('.')
            );
            let lead = format!("When {name} is reachable, run");
            let add = machine_command_tip(&saved_login(saved), "add", &lead);
            let remove = again(&["facade", "machine", "remove"]);
            match add.strip_suffix("'.") {
                Some(add) => eprintln!("  Tip: {add}' and then '{remove}'."),
                None => eprintln!("  Tip: {add}\nThen run '{remove}'."),
            }
        }
    }
    print_removed(&removed, &machine);
    if removed.transport.is_none() {
        println_or_end!(
            "  Tip: To revoke {name}'s access to this machine, run '{}'.",
            again(&["facade", "machine", "remove", "--bidirectional"])
        );
    }
    Ok(code)
}

/// SEC-37: both sides, as `machine.remove` takes them, and what became of each. Only Windows'
/// permission for this machine's key file is asked for here (SEC-47).
pub(super) fn remove_both(daemon: &mut DaemonClient, machine: String) -> anyhow::Result<i32> {
    daemon.disable_auto_reconnect();
    let local_id = daemon.hello_result.machine_id.clone();
    parse_machine_selector(&machine)?;
    let local_name = daemon
        .call::<MachineList>(NoArgs {})?
        .machines
        .iter()
        .find(|row| row.machine_id == local_id)
        .map(|row| display_name(&row.name))
        .context("The local machine is missing from the machine list")?;
    let removed = match daemon.call::<MachineRemove>(removal(&machine, RemovalScope::Bidirectional))
    {
        Ok(removed) => removed,
        Err(error) => {
            let reason = error
                .downcast_ref::<ErrorBody>()
                .map(|body| body.data.reason.as_str());
            return match reason {
                Some("ambiguous_reference") => {
                    let ids: Vec<_> = error
                        .downcast_ref::<ErrorBody>()
                        .map(candidates)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|row| row.short_id)
                        .collect();
                    Err(anyhow::anyhow!(
                        "More than one machine matches \"{}\".\n  Tip: Use a full machine ID from 'facade machine list': {}.",
                        display_name(&machine),
                        ids.join(", ")
                    ))
                }
                Some("not_found" | "invalid_argument") => {
                    Err(edit_error(daemon, &machine, None, error))
                }
                _ => {
                    eprintln!(
                        "Error: Could not remove the saved connection to {} on {local_name}: {}.",
                        display_name(&machine),
                        ssh_reason(&format!("{error:#}")).trim_end_matches('.')
                    );
                    Ok(1)
                }
            };
        }
    };

    let remote_name = display_name(removed.name.as_deref().unwrap_or(&machine));
    let local_authorization = match &removed.authorization {
        Some(step) => match step.status {
            RemovalStatus::Removed => Ok(true),
            RemovalStatus::Absent => Ok(false),
            // The daemon does not ask Windows for permission: this process does.
            RemovalStatus::RequiresAdministrator => revoke_key_with_permission(&removed.machine_id),
            _ => Err(RevocationFailure::Other(anyhow::anyhow!(
                step.reason.clone().unwrap_or_default()
            ))),
        },
        None => Ok(false),
    };
    if removed.transport.is_some() {
        print_removed(&removed, &machine);
    } else {
        println_or_end!("No saved connection to {remote_name} was found.");
    }
    let mut failed = false;
    match local_authorization {
        Ok(true) => {
            println_or_end!("Removed {remote_name}'s Facade Framework SSH key from {local_name}.")
        }
        Ok(false) => {}
        Err(failure) => {
            failed = true;
            report_unrevoked(failure, &remote_name, &local_name, &removed.machine_id);
        }
    }
    let mut route_unconfirmed = None;
    let mut authorization_unconfirmed = None;
    match removed.there {
        None => {}
        Some(there) if there.status == RemovalThereStatus::Refused => {
            println_or_end!(
                "{remote_name} no longer accepts this machine's Facade Framework SSH key. Its connection and authorization settings could not be checked."
            );
            if !failed {
                println_or_end!("The local connection and SSH authorization have been removed.");
            }
        }
        Some(there) if there.status == RemovalThereStatus::Answered => {
            if let Some(step) = there.return_connection {
                match step.status {
                    RemovalStatus::Removed => println_or_end!(
                        "Removed the saved return connection from {remote_name} to {local_name}."
                    ),
                    RemovalStatus::Absent => println_or_end!(
                        "No saved return connection from {remote_name} to {local_name} was found."
                    ),
                    _ => route_unconfirmed = Some(step.reason.unwrap_or_default()),
                }
            }
            if let Some(step) = there.key
                && step.status == RemovalStatus::Failed
            {
                authorization_unconfirmed = Some(step.reason.unwrap_or_default());
            }
        }
        Some(there) => route_unconfirmed = Some(there.reason.unwrap_or_default()),
    }
    if let Some(detail) = route_unconfirmed {
        failed = true;
        let detail = ssh_reason(&detail);
        let detail = if detail.eq_ignore_ascii_case("connection timed out") {
            "SSH connection timed out"
        } else {
            &detail
        };
        eprintln!(
            "Warning: Could not confirm removal on {remote_name}: {}.",
            detail.trim_end_matches('.')
        );
        eprintln!(
            "  Tip: Please check the return connection and SSH authorization on {remote_name}."
        );
        eprintln!(
            "On {remote_name}, run 'facade machine list' and find the saved return connection to {local_name} (machine ID {local_id}). If it is still listed, run 'facade machine remove <MACHINE>' with the ID shown in that row."
        );
    }
    if let Some(detail) = authorization_unconfirmed {
        failed = true;
        eprintln!(
            "Warning: Could not confirm SSH authorization cleanup on {remote_name}: {}.",
            single_line(&detail).trim_end_matches('.')
        );
    }
    Ok(i32::from(failed))
}

fn removal(machine: &str, scope: RemovalScope) -> MachineRemoveArgs {
    MachineRemoveArgs {
        machine: machine.to_owned(),
        expected_machine_id: None,
        keep_authorization: false,
        scope: Some(scope),
    }
}

pub(super) fn rename(
    daemon: &mut DaemonClient,
    machine: String,
    name: String,
) -> anyhow::Result<()> {
    // Use the local machine list to display an ID the person can copy.
    let listed = daemon.call::<MachineList>(NoArgs {}).ok();
    let result = daemon.call::<MachineRename>(MachineRenameArgs {
        machine: machine.clone(),
        name: name.clone(),
    });
    let renamed = result.map_err(|error| edit_error(daemon, &machine, Some(&name), error))?;
    let id = listed.as_ref().map_or_else(
        || renamed.machine_id.clone(),
        |listed| {
            display_machine_id(&renamed.machine_id, &identities(&listed.machines))
                .unwrap_or_else(|_| "-".into())
        },
    );
    let name = display_name(&renamed.name);
    if let Some(previous) = &renamed.previous_name {
        println_or_end!(
            "Renamed machine \"{}\" to \"{name}\" ({id}).",
            display_name(previous)
        );
    } else {
        println_or_end!("Renamed machine to \"{name}\" ({id}).");
    }
    Ok(())
}

fn edit_error(
    daemon: &DaemonClient,
    given: &str,
    new_name: Option<&str>,
    error: anyhow::Error,
) -> anyhow::Error {
    let Some(body) = error.downcast_ref::<ErrorBody>() else {
        return error;
    };
    let machines = candidates(body);
    let name = display_name(machines.first().map_or(given, |row| &row.name));
    match (body.data.reason.as_str(), body.message.as_str()) {
        ("invalid_argument", "Cannot remove the local machine") => {
            anyhow::anyhow!("Cannot remove the local machine \"{name}\".")
        }
        ("not_found", "This machine has no saved connection to remove") => {
            anyhow::anyhow!("{name} has no saved SSH connection to remove.")
        }
        ("not_found", "No machine matches that address") => anyhow::anyhow!(
            "No machine matches \"{name}\".\n  Tip: Run 'facade machine list' to find a machine."
        ),
        ("ambiguous_reference", _) if !machines.is_empty() => {
            use std::fmt::Write as _;

            let given_display = display_name(given);
            let mut message = if machines.iter().all(|row| row.name == given) {
                format!("More than one machine is named \"{given_display}\".")
            } else {
                format!("More than one machine matches \"{given_display}\".")
            };
            let local_id = &daemon.hello_result.machine_id;
            let mut example = None;
            for row in &machines {
                let id = &row.short_id;
                let state = state_label(row.state, row.machine_id == *local_id);
                let _ = write!(message, "\n  {id}  {state}");
                if row.machine_id != *local_id && id != "-" {
                    example = Some(id);
                }
            }
            message.push_str("\n  Tip: Run 'facade machine list' and use the full machine ID.");
            if let Some(id) = example {
                match new_name {
                    Some(name) => {
                        let _ = write!(
                            message,
                            "\nExample: facade machine rename {id} {}",
                            display_name(name)
                        );
                    }
                    None => {
                        let _ = write!(message, "\nExample: facade machine remove {id}");
                    }
                }
            }
            anyhow::anyhow!(message)
        }
        _ => about_machine(given, error),
    }
}

/// The machines an error names, as `machine.query` shows them.
fn candidates(body: &ErrorBody) -> Vec<MachineQuery> {
    body.data
        .details
        .as_ref()
        .and_then(|details| details.get("machines"))
        .and_then(|rows| Vec::<MachineQuery>::deserialize(rows).ok())
        .unwrap_or_default()
}

fn identities(machines: &[MachineInfo]) -> Vec<MachineIdentity> {
    machines
        .iter()
        .map(|machine| MachineIdentity {
            machine_id: machine.machine_id.clone(),
            name: machine.name.clone(),
        })
        .collect()
}

fn state_label(state: MachineState, local: bool) -> &'static str {
    if local {
        return "Local";
    }
    match state {
        MachineState::Online => "Online",
        MachineState::Connecting => "Connecting",
        MachineState::Disconnected => "Disconnected",
        MachineState::Sleeping => "Sleeping",
        MachineState::Unreachable => "Unreachable",
        MachineState::SshInteractionRequired => "Needs SSH login",
        MachineState::Unknown => "-",
    }
}

fn diagnostic(machine: &MachineInfo, id: &str) -> Option<String> {
    let name = display_name(&machine.name);
    let last_seen = machine
        .last_seen
        .as_deref()
        .and_then(parse_iso_time)
        .map(|at| {
            SystemTime::now()
                .duration_since(at)
                .unwrap_or_default()
                .as_secs()
        })
        .map_or_else(String::new, |seconds| {
            let (age, unit) = match seconds {
                0..60 => (seconds, "s"),
                60..3600 => (seconds / 60, "m"),
                3600..86400 => (seconds / 3600, "h"),
                _ => (seconds / 86400, "d"),
            };
            format!(" (last seen {age}{unit} ago)")
        });
    let ssh_error = machine.ssh_error.as_deref().map(single_line);
    let label = format!("{name} ({id})");
    match machine.state {
        MachineState::SshInteractionRequired => {
            let mut line = format!("{label}: SSH requires interactive login{last_seen}.");
            if let Some(error) = ssh_error {
                line.push_str(&format!("\n{label}: {error}"));
            }
            Some(line)
        }
        MachineState::Unreachable if ssh_error.is_none() => {
            Some(format!("{label}: Unreachable{last_seen}."))
        }
        _ => ssh_error.map(|error| format!("{label}: {error}{last_seen}")),
    }
}

fn saved_ssh<'a>(
    connections: &'a [MachineConnection],
    local_id: &str,
    machine_id: &str,
) -> Option<&'a SshTransport> {
    connections
        .iter()
        .filter(|connection| {
            connection.kind == ConnectionKind::Saved
                && connection.initiator_machine_id == local_id
                && connection.machine_id == machine_id
        })
        .find_map(|connection| connection.transport.as_ref())
}

fn print_removed(removed: &MachineRemoveResult, given: &str) -> String {
    let name = display_name(removed.name.as_deref().unwrap_or(given));
    // SEC-36: a machine known here without a saved connection still has its SSH authorization
    // revoked; the daemon then returns no transport.
    if removed.transport.is_some() {
        println_or_end!("Removed the saved connection to {name}.");
    } else {
        println_or_end!("No saved connection to {name} was found.");
    }
    if let Some(via) = &removed.via {
        println_or_end!("{name} is still reachable via {}.", display_name(via));
    }
    name
}

fn report_unrevoked(failure: RevocationFailure, name: &str, local_name: &str, machine_id: &str) {
    let (detail, tip) = match failure {
        RevocationFailure::Elevate(path) => (
            format!(
                "writing {} requires an Administrator terminal",
                path.display()
            ),
            Some(format!(
                "  Tip: Please run 'facade machine remove --bidirectional {machine_id}' again in an \
                 Administrator terminal."
            )),
        ),
        RevocationFailure::Other(error) => (format!("{error:#}"), None),
    };
    eprintln!(
        "Error: Could not revoke SSH authorization for {name} on {local_name}: {}.",
        single_line(&detail).trim_end_matches('.')
    );
    if let Some(tip) = tip {
        eprintln!("{tip}");
    }
}

#[cfg(test)]
mod tests {
    use facade_base::ssh;

    use std::path::Path;

    use crate::arguments::SshTarget;
    use crate::machine::login::{reconnect_tip, ssh_failure};

    const FACADE_OPTIONS: [&str; 6] = [
        "BatchMode",
        "PasswordAuthentication",
        "KbdInteractiveAuthentication",
        "PreferredAuthentications",
        "StrictHostKeyChecking",
        "id_ed25519",
    ];

    fn words(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| arg.to_string()).collect()
    }

    /// The login the person gave `machine add`, and what Facade saved after installing its key.
    fn logins() -> (Vec<String>, Vec<String>) {
        let own = words(&["-J", "tester@203.0.113.7", "-p", "2222", "qatest1@10.0.0.2"]);
        // Facade passes its key as an absolute path, which on Windows starts with a drive.
        let key = Path::new(if cfg!(windows) {
            r"C:\facade\ssh\id_ed25519"
        } else {
            "/srv/facade/ssh/id_ed25519"
        });
        let saved = ssh::dedicated_login_args(&own, key, None).unwrap();
        (own, saved)
    }

    fn assert_own_login(tip: &str, own: &[String]) {
        for option in FACADE_OPTIONS {
            assert!(!tip.contains(option), "{option} in {tip}");
        }
        assert!(tip.contains(&own.join(" ")), "{tip}");
    }

    #[test]
    fn saved_key_logins_give_back_the_person_s_own_arguments() {
        let (own, saved) = logins();
        assert_ne!(saved, own);
        assert_eq!(ssh::own_login_args(&saved), own);
        let returning = ssh::trusted_login_args(&own, None).unwrap();
        assert_ne!(returning, own);
        assert_eq!(ssh::own_login_args(&returning), own, "a saved return login");
        assert_eq!(ssh::own_login_args(&own), own, "other arguments stay");
    }

    /// Foreground SSH tips give the person's own arguments, which can ask for a password.
    #[test]
    fn foreground_ssh_tips_leave_out_facade_s_key_options() {
        let (own, saved) = logins();
        let target = SshTarget {
            home: None,
            login_system: None,
            ssh_args: saved.clone(),
        };
        assert_own_login(&reconnect_tip(&target), &own);
        let failure = ssh_failure("qatest1@10.0.0.2", &saved, "Permission denied").to_string();
        assert_own_login(&failure, &own);
    }
}
