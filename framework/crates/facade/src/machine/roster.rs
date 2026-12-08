//! The machine roster and the receipts for changes to it.

use std::time::SystemTime;

use facade_base::address::selector::{display_machine_id, parse_machine_selector};
use facade_base::api_v1::daemon::{
    MachineIdentity, MachineInfo, MachineList, MachineQuery, MachineRemove, MachineRemoveArgs,
    MachineRemoveResult, MachineRename, MachineRenameArgs, MachineState, RemovalScope,
    RemovalStatus, RemovalThereStatus,
};
use facade_base::api_v1::daemon_client::DaemonClient;
use facade_base::api_v1::{ErrorBody, NoArgs};
use facade_base::model::terminal::display_name;
use facade_base::time::parse_iso_time;
use serde::Deserialize;

use crate::errors::{about_machine, repair_command};
use crate::{single_line, table};

use super::admin;
use super::{machine_command_tip, print_removed, removed_route, saved_ssh};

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
                .map_or("-", facade_base::build_version);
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

/// SEC-36: takes this machine's key back from the other machine over the saved connection and
/// removes the saved connection, saying each as it is done. This machine's key files are left alone.
pub(super) fn remove(daemon: &mut DaemonClient, machine: String) -> anyhow::Result<i32> {
    daemon.disable_auto_reconnect();
    let local_id = daemon.hello_result.machine_id.clone();
    let machines = daemon.call::<MachineList>(NoArgs {})?.machines;
    let found: Vec<_> = match parse_machine_selector(&machine) {
        Ok(selector) => identities(&machines)
            .into_iter()
            .filter(|identity| selector.matches(identity))
            .collect(),
        Err(_) => Vec::new(),
    };
    let target = match found.as_slice() {
        [one] if one.machine_id != local_id => {
            machines.iter().find(|row| row.machine_id == one.machine_id)
        }
        _ => None,
    };
    // The daemon says why it cannot remove anything else.
    let Some(target) = target else {
        let removed = remove_route(daemon, &machine)
            .map_err(|error| edit_error(daemon, &machine, None, error))?;
        print_removed(&removed, &machine);
        return Ok(0);
    };

    let name = display_name(&target.name);
    let saved = machines
        .iter()
        .find(|row| row.machine_id == local_id)
        .and_then(|local| admin::saved_target(local, &local_id, &target.machine_id));
    // A later command names the machine by its name only where that name is its own.
    let shared_name = machines
        .iter()
        .filter(|row| row.name == target.name)
        .count()
        > 1;
    let reference = if shared_name {
        &target.machine_id
    } else {
        &target.name
    };
    let again = |words: &[&str]| {
        let command = |reference: &str| {
            let mut command: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
            command.push(reference.to_owned());
            repair_command(&command)
        };
        command(reference)
            .or_else(|_| command(&target.machine_id))
            .unwrap_or_else(|words| words.join(" "))
    };

    // SEC-36: the daemon asks the other machine, where a connection was saved, then removes it.
    let removed = daemon
        .call::<MachineRemove>(MachineRemoveArgs {
            machine: target.machine_id.clone(),
            expected_machine_id: None,
            keep_authorization: false,
            scope: Some(RemovalScope::Plain),
        })
        .map_err(|error| edit_error(daemon, &machine, None, error))?;

    let mut code = 0;
    if let Some(ssh_target) = &saved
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
            let add =
                machine_command_tip(ssh_target, "add", &format!("When {name} is reachable, run"));
            let remove = again(&["facade", "machine", "remove"]);
            match add.strip_suffix("'.") {
                Some(add) => eprintln!("  Tip: {add}' and then '{remove}'."),
                None => eprintln!("  Tip: {add}\nThen run '{remove}'."),
            }
        }
    }
    print_removed(&removed, &target.name);
    if saved.is_none() {
        println_or_end!(
            "  Tip: To revoke {name}'s access to this machine, run '{}'.",
            again(&["facade", "machine", "remove", "--bidirectional"])
        );
    }
    Ok(code)
}

/// Removes the saved connection alone. A daemon that also revoked, and could not, still did that.
fn remove_route(daemon: &mut DaemonClient, machine: &str) -> anyhow::Result<MachineRemoveResult> {
    daemon
        .call::<MachineRemove>(MachineRemoveArgs {
            machine: machine.to_owned(),
            expected_machine_id: None,
            keep_authorization: true,
            scope: None,
        })
        .or_else(|error| removed_route(&error).ok_or(error))
}

pub(super) fn rename(
    daemon: &mut DaemonClient,
    machine: String,
    name: String,
) -> anyhow::Result<()> {
    // The local view supplies a copyable ID and the last known name for older peers.
    let listed = daemon.call::<MachineList>(NoArgs {}).ok();
    let result = daemon.call::<MachineRename>(MachineRenameArgs {
        machine: machine.clone(),
        name: name.clone(),
    });
    let renamed = result.map_err(|error| edit_error(daemon, &machine, Some(&name), error))?;
    let previous = renamed.previous_name.as_deref().or_else(|| {
        listed
            .as_ref()?
            .machines
            .iter()
            .find(|row| row.machine_id == renamed.machine_id)
            .map(|row| row.name.as_str())
    });
    let id = listed.as_ref().map_or_else(
        || renamed.machine_id.clone(),
        |listed| {
            display_machine_id(&renamed.machine_id, &identities(&listed.machines))
                .unwrap_or_else(|_| "-".into())
        },
    );
    let name = display_name(&renamed.name);
    if let Some(previous) = previous {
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
    let machines = body
        .data
        .details
        .as_ref()
        .and_then(|details| details.get("machines"))
        .and_then(|rows| Vec::<MachineQuery>::deserialize(rows).ok())
        .unwrap_or_default();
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

#[cfg(test)]
mod tests {
    use facade_base::ssh;

    use std::path::Path;

    use crate::cli::SshTarget;
    use crate::machine::{reconnect_tip, ssh_failure};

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
