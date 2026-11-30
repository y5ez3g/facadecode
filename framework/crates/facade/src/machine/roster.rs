//! The machine roster and the receipts for changes to it.

use std::time::SystemTime;

use facade_base::address::selector::display_machine_id;
use facade_base::api_v1::daemon::{
    MachineIdentity, MachineInfo, MachineList, MachineQuery, MachineRemove, MachineRemoveArgs,
    MachineRemoveResult, MachineRename, MachineRenameArgs, MachineState, SshTransport,
};
use facade_base::api_v1::daemon_client::DaemonClient;
use facade_base::api_v1::{ErrorBody, NoArgs};
use facade_base::model::terminal::display_name;
use facade_base::ssh;
use facade_base::time::parse_iso_time;
use serde::Deserialize;

use crate::errors::{about_machine, repair_command};
use crate::{single_line, table};

use super::{RevocationFailure, print_removed, revoke_key, saved_ssh, ssh_args};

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
                diagnostics.extend(diagnostic(machine, &id, saved));
            }
            let route = match machine.route.as_deref() {
                _ if saved.is_some() => "Direct".into(),
                Some([hop, .., _]) => {
                    let via = ordered
                        .iter()
                        .find(|row| row.machine_id == *hop)
                        .map_or(hop, |row| &row.selector);
                    format!("via {via}")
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
        table(&["NAME", "ID", "STATE", "VERSION", "ROUTE", "SAVED"], &rows)
    );
    for diagnostic in diagnostics {
        eprintln!("{diagnostic}");
    }
    if matches!(ordered.as_slice(), [machine] if machine.machine_id == local_id) {
        eprintln!("No other machines. Connect one with 'facade machine add devbox'.");
    }
    Ok(())
}

pub(super) fn remove(daemon: &mut DaemonClient, machine: String) -> anyhow::Result<i32> {
    let removed = remove_route(daemon, &machine)
        .map_err(|error| edit_error(daemon, &machine, None, error))?;
    let authorization = revoke_key(&removed.machine_id);
    let name = print_removed(&removed, &machine);
    match authorization {
        Ok(_) => Ok(0),
        Err(RevocationFailure::Elevate(path)) => {
            eprintln!(
                "note: SSH authorization for {name} still needs cleanup in {}. \
                 Use an elevated Administrator terminal.",
                path.display()
            );
            Ok(0)
        }
        Err(RevocationFailure::Other(error)) => Err(error.context(format!(
            "Could not revoke SSH authorization for {name} on this machine"
        ))),
    }
}

fn remove_route(daemon: &mut DaemonClient, machine: &str) -> anyhow::Result<MachineRemoveResult> {
    daemon.call::<MachineRemove>(MachineRemoveArgs {
        machine: machine.to_owned(),
        expected_machine_id: None,
    })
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
        ("invalid_argument", "cannot remove the local machine") => {
            anyhow::anyhow!("Cannot remove the local machine \"{name}\".")
        }
        ("not_found", "this machine has no saved connection to remove") => {
            anyhow::anyhow!("{name} has no saved SSH connection to remove.")
        }
        ("not_found", "no machine matches that address") => anyhow::anyhow!(
            "Unknown machine \"{name}\".\nRun 'facade machine list' to see known machines."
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
            message.push_str("\nUse an exact machine ID from 'facade machine list'.");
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

fn diagnostic(machine: &MachineInfo, id: &str, saved: Option<&SshTransport>) -> Option<String> {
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
            if let Some(connection) = saved {
                line.push(' ');
                line.push_str(&login_tip(connection));
            }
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

fn login_tip(transport: &SshTransport) -> String {
    let prefix = ["facade", "machine", "add"];
    let mut words: Vec<_> = prefix.into_iter().map(str::to_owned).collect();
    if let Some(home) = &transport.remote_home {
        words.extend(["--home".into(), home.clone()]);
    }
    words.extend(ssh::own_login_args(ssh_args(transport)).iter().cloned());
    match repair_command(&words) {
        Ok(command) => format!("Run '{command}'."),
        Err(words) => format!(
            "Run 'facade machine add' with these arguments, one per line:\n  {}",
            words[prefix.len()..].join("\n  ")
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use facade_base::api_v1::daemon::SshTransport;
    use facade_base::ssh;

    use super::login_tip;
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
        let own = words(&["-J", "sshlab@203.0.113.7", "-p", "2222", "qatest1@10.0.0.2"]);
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

    /// A lost key asks for a login. The tips give the person's own arguments, which can ask for a
    /// password, not the key-only ones Facade saved.
    #[test]
    fn login_tips_after_a_lost_key_leave_out_facade_s_key_options() {
        let (own, saved) = logins();
        let transport = SshTransport {
            ssh_destination: "qatest1@10.0.0.2".into(),
            ssh_args: saved.clone(),
            remote_home: Some("/home/qatest1/.facade".into()),
        };
        let tip = login_tip(&transport);
        assert!(
            tip.starts_with("Run 'facade machine add --home /home/qatest1/.facade -J"),
            "{tip}"
        );
        assert_own_login(&tip, &own);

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
