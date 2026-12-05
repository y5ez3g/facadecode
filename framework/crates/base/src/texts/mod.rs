//! Facade Framework's Guest and managed instructions, its MCP tool definitions, and the warnings
//! that the Shell and MCP both give.

pub mod instructions;
pub mod tools;

use crate::api_v1::daemon::OutsideDesktop;

/// What `facade start` and `facade resume` print where Facade Framework on the agent's machine runs
/// on Windows outside a desktop session (START-65): the fact for `Warning: ` and what to do for
/// `Tip: `. None for a reason this build does not know.
pub fn outside_desktop_warning(reason: OutsideDesktop, address: &str) -> Option<[String; 2]> {
    let machine = machine_of(address);
    match reason {
        OutsideDesktop::SignedOut => Some([
            format!(
                "Facade Framework on {machine} started while its user was not signed in to the \
                 Windows desktop, so some CLIs there cannot find their programs or sign-ins."
            ),
            format!(
                "Please sign in to the Windows desktop on {machine}. Facade Framework starts in the \
                 desktop next time, after its agents on {machine} end."
            ),
        ]),
        OutsideDesktop::TaskFailed => Some([
            format!(
                "Facade Framework on {machine} could not start in the Windows desktop, so some CLIs \
                 there cannot find their programs or sign-ins."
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
            "Facade Framework on {machine} started while its user was not signed in to the Windows \
             desktop, so some CLIs there cannot find their programs or sign-ins. It starts in the \
             desktop next time, after its user signs in to the desktop and its agents on {machine} \
             end."
        )),
        OutsideDesktop::TaskFailed => Some(format!(
            "Facade Framework on {machine} could not start in the Windows desktop, so some CLIs \
             there cannot find their programs or sign-ins. The reason is in \
             framework/logs/daemon.log in the Facade Framework home on {machine}."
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_65_each_reason_has_its_warning_and_a_later_one_none() {
        let [fact, tip] = outside_desktop_warning(OutsideDesktop::SignedOut, "a3@studio").unwrap();
        assert!(
            fact.starts_with("Facade Framework on studio started while its user was not signed in"),
            "{fact}"
        );
        assert!(
            tip.starts_with("Please sign in to the Windows desktop on studio."),
            "{tip}"
        );
        let [fact, tip] = outside_desktop_warning(OutsideDesktop::TaskFailed, "a3@studio").unwrap();
        assert!(
            fact.starts_with("Facade Framework on studio could not start in the Windows desktop"),
            "{fact}"
        );
        assert!(tip.contains("framework/logs/daemon.log"), "{tip}");
        let for_agents =
            outside_desktop_warning_for_agents(OutsideDesktop::TaskFailed, "a3@studio").unwrap();
        assert!(
            !for_agents.contains("Warning:") && !for_agents.contains("Please"),
            "{for_agents}"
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
