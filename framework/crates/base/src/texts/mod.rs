//! Facade Framework's Guest and managed instructions, its MCP tool definitions, and the warnings
//! that the Shell and MCP both give.

pub mod instructions;
pub mod tools;

use crate::model::machine::OutsideDesktop;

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
