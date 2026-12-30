//! Copyable MCP addresses from the machine information a tool already has.

use facade_base::address;
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::machine::MachineIdentity;

/// A role in the caller's inbox uses the selector spelling. Local IDs carry no machine suffix.
pub(super) fn inbox_role(
    id: &str,
    machine_id: &str,
    here: &str,
    machines: &[MachineIdentity],
) -> Result<String, ErrorBody> {
    if machine_id == here {
        return Ok(id.to_string());
    }
    qualified(id, machine_id, machines)
}

/// A copyable selector even when bare numbers match other machines.
pub(super) fn qualified(
    id: &str,
    machine_id: &str,
    machines: &[MachineIdentity],
) -> Result<String, ErrorBody> {
    Ok(format!("{id}@{}", machine_selector(machine_id, machines)?))
}

pub(super) fn machine_selector(
    machine_id: &str,
    machines: &[MachineIdentity],
) -> Result<String, ErrorBody> {
    let unnamed = MachineIdentity {
        machine_id: machine_id.to_string(),
        name: String::new(),
    };
    let machine = machines
        .iter()
        .find(|machine| machine.machine_id == machine_id)
        .unwrap_or(&unnamed);
    address::display_machine_selector(machine, machines).map_err(|error| {
        ErrorBody::new(
            Reason::AmbiguousReference,
            format!(
                "{error}; use the CLI command 'facade machine rename <MACHINE> <NAME>' to \
                 assign a unique machine name"
            ),
        )
    })
}
