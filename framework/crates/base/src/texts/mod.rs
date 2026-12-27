//! Facade Framework's Guest and managed instructions, its MCP tool definitions, and the warnings
//! that the Shell and MCP both give.

pub mod instructions;
pub mod tools;

use crate::model::machine::OutsideDesktop;

/// A machine that a lookup by name or number alone did not search, as its query left it.
pub struct Unsearched<'a> {
    pub name: &'a str,
    /// It was sleeping and left asleep; otherwise it could not be reached.
    pub sleeping: bool,
    /// Why its query failed, where known.
    pub error: Option<&'a str>,
}

/// What a lookup of `input` alone says about the machines it did not search, if any: the sleeping
/// ones it left asleep and the ones it could not reach, each with its reason. The daemon's
/// not-found error and the Shell's both say it, so a person and a model read the same words.
pub fn unsearched_machines(input: &str, machines: &[Unsearched<'_>]) -> Option<String> {
    let sleeping: Vec<_> = machines
        .iter()
        .filter(|machine| machine.sleeping)
        .map(|machine| machine.name)
        .collect();
    let mut parts = Vec::new();
    let skipped = match sleeping[..] {
        [] => None,
        [machine] => Some(format!(
            "{machine} is sleeping and was not searched; use {input}@{machine} to target it"
        )),
        [first, .., last] => Some(format!(
            "{} and {last} are sleeping and were not searched; use a machine-qualified address, \
             e.g. {input}@{first}",
            sleeping[..sleeping.len() - 1].join(", ")
        )),
    };
    if let Some(skipped) = skipped {
        parts.push(format!(
            "{skipped}, or run 'facade resume' to list resumable agents and sessions there"
        ));
    }
    for machine in machines.iter().filter(|machine| !machine.sleeping) {
        let reason = machine.error.unwrap_or("it could not be reached");
        let reason = reason.trim_end_matches('.');
        parts.push(format!("{} could not be searched: {reason}", machine.name));
    }
    (!parts.is_empty()).then(|| parts.join(". "))
}

/// What `facade start` and `facade resume` print where Facade Framework on the agent's machine runs
/// on Windows outside a desktop session (START-65): the fact for `Warning: ` and what to do for
/// `Tip: `. None for a reason this build does not know.
pub fn outside_desktop_warning(reason: OutsideDesktop, address: &str) -> Option<[String; 2]> {
    let machine = machine_of(address);
    match reason {
        OutsideDesktop::SignedOut => Some([
            format!(
                "Facade Framework on {machine} started while the Windows account running it was \
                 not signed in to the desktop. Some CLI programs or saved sign-ins may be unavailable."
            ),
            format!(
                "Please sign in to the Windows desktop on {machine} using the account running \
                 Facade Framework. After the running agents on {machine} end, Facade Framework \
                 will try to use the desktop session on its next start."
            ),
        ]),
        OutsideDesktop::TaskFailed => Some([
            format!(
                "Facade Framework on {machine} could not start in the Windows desktop session. \
                 Some CLI programs or saved sign-ins may be unavailable."
            ),
            format!(
                "Check framework/logs/daemon.log in the Facade Framework home on {machine} for \
                 details."
            ),
        ]),
        OutsideDesktop::Unknown => None,
    }
}

/// The same warning in MCP's `start_agent` result, for an agent, which takes no prefixes.
pub fn outside_desktop_warning_for_agents(reason: OutsideDesktop, address: &str) -> Option<String> {
    let machine = machine_of(address);
    match reason {
        OutsideDesktop::SignedOut => Some(format!(
            "Facade Framework on {machine} started while the Windows account running it was not \
             signed in to the desktop. Some CLI programs or saved sign-ins may be unavailable. \
             After that account signs in to the desktop and the running agents on {machine} end, \
             Facade Framework will try to use the desktop session on its next start."
        )),
        OutsideDesktop::TaskFailed => Some(format!(
            "Facade Framework on {machine} could not start in the Windows desktop session. Some \
             CLI programs or saved sign-ins may be unavailable. Check framework/logs/daemon.log \
             in the Facade Framework home on {machine} for details."
        )),
        OutsideDesktop::Unknown => None,
    }
}

/// The machine of an agent address, the part after its last `@`.
fn machine_of(address: &str) -> &str {
    address
        .rsplit_once('@')
        .map_or(address, |(_, machine)| machine)
}

/// Whether `char` is a space as the editor reads and trims a name or a text: JavaScript's white
/// space and line terminators.
pub fn is_space(char: char) -> bool {
    matches!(
        char,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_65_each_reason_has_its_warning_and_a_later_one_none() {
        let [fact, tip] = outside_desktop_warning(OutsideDesktop::SignedOut, "a3@studio").unwrap();
        assert_eq!(
            fact,
            "Facade Framework on studio started while the Windows account running it was not \
             signed in to the desktop. Some CLI programs or saved sign-ins may be unavailable."
        );
        assert_eq!(
            tip,
            "Please sign in to the Windows desktop on studio using the account running Facade \
             Framework. After the running agents on studio end, Facade Framework will try to \
             use the desktop session on its next start."
        );
        let [fact, tip] = outside_desktop_warning(OutsideDesktop::TaskFailed, "a3@studio").unwrap();
        assert_eq!(
            fact,
            "Facade Framework on studio could not start in the Windows desktop session. Some CLI \
             programs or saved sign-ins may be unavailable."
        );
        assert_eq!(
            tip,
            "Check framework/logs/daemon.log in the Facade Framework home on studio for details."
        );
        let for_agents =
            outside_desktop_warning_for_agents(OutsideDesktop::SignedOut, "a3@studio").unwrap();
        assert_eq!(
            for_agents,
            "Facade Framework on studio started while the Windows account running it was not \
             signed in to the desktop. Some CLI programs or saved sign-ins may be unavailable. \
             After that account signs in to the desktop and the running agents on studio end, \
             Facade Framework will try to use the desktop session on its next start."
        );
        let for_agents =
            outside_desktop_warning_for_agents(OutsideDesktop::TaskFailed, "a3@studio").unwrap();
        assert_eq!(
            for_agents,
            "Facade Framework on studio could not start in the Windows desktop session. Some \
             CLI programs or saved sign-ins may be unavailable. Check framework/logs/daemon.log \
             in the Facade Framework home on studio for details."
        );
        // A reason a later build adds reads as unknown and gives no warning and no error.
        let later: OutsideDesktop = serde_json::from_str("\"locked\"").unwrap();
        assert_eq!(later, OutsideDesktop::Unknown);
        assert_eq!(outside_desktop_warning(later, "a3@studio"), None);
        assert_eq!(outside_desktop_warning_for_agents(later, "a3@studio"), None);
        let known: OutsideDesktop = serde_json::from_str("\"task_failed\"").unwrap();
        assert_eq!(known, OutsideDesktop::TaskFailed);
    }
}
