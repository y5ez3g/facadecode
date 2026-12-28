//! Resolves agent references within the caller's reach (LIFE-3 to LIFE-8, DAPI-10, DAPI-11, SEC-1,
//! SEC-8, MCP-16).
//!
//! Reach decides which agents a client can find, list, read, type into, stop and send to. The
//! person, through an editor window or a `facade` command acting for no agent, reaches every agent,
//! and so does an agent whose run has YOLO on. An agent whose run has YOLO off reaches the agents of
//! its creation tree: those with its root. An agent outside reach never matches a name or an ID,
//! and a name or an ID that matches only such agents is refused. Windows, locations and CLIs are
//! not limited by reach.

use std::collections::BTreeMap;

use facade_base::address::AgentKey;
use facade_base::api_v1::daemon::{self as wire, Caller};
use facade_base::model::agent::AgentKind;
use facade_base::model::agent::AgentLabel;
use facade_base::model::agent::AgentRef;
use facade_base::model::agent::AgentState;
use facade_base::model::agent::ManagedAgent;
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::terminal::display_name;
use facade_base::process::ProcessState;

use crate::records::trimmed;

/// The agents a client reaches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    /// Every agent: the person's reach, and that of an agent whose run has YOLO on.
    All,
    /// The agents of the creation tree whose first agent is `root`, for a caller with YOLO off.
    Tree { root: AgentRef },
}

impl From<&Caller> for Reach {
    fn from(caller: &Caller) -> Self {
        match caller {
            Caller::Terminal { .. } | Caller::Ide { .. } | Caller::Agent { yolo: true, .. } => {
                Self::All
            }
            Caller::Agent {
                root, yolo: false, ..
            } => Self::Tree {
                root: crate::records::api::agent_ref(root.clone()),
            },
        }
    }
}

impl Reach {
    /// Whether the client reaches the agent `info` describes.
    pub(crate) fn reaches(&self, info: &ManagedAgent) -> bool {
        self.reaches_root(&info.root, root_machine(info))
    }

    fn reaches_root(&self, root_id: &str, root_machine: &str) -> bool {
        match self {
            Reach::All => true,
            Reach::Tree { root } => root_id == root.agent_id && root_machine == root.machine_id,
        }
    }

    /// The refusal of a call about agent `id`, which the client does not reach.
    pub(crate) fn refusal(id: &str) -> ErrorBody {
        ErrorBody::new(
            Reason::Refused,
            format!(
                "{id} is outside your creation tree; YOLO is off, so the request was not executed"
            ),
        )
    }
}

/// An agent as messages name it: its name, then the address to use for it.
pub(crate) fn display_agent(name: &str, address: &str) -> String {
    format!("{} ({address})", display_name(name))
}

/// The refusal of a CLI session that the agent `name` at `address` has open.
pub(crate) fn session_open_in(name: &str, address: &str) -> String {
    let agent = display_agent(name, address);
    format!("This session is already open in {agent}.")
}

/// The refusal of a name or an address, as it was given, that matches no agent within reach.
pub(super) fn no_agent(input: &str) -> ErrorBody {
    ErrorBody::new(
        Reason::NotFound,
        format!("No agent or guest matches {input:?}."),
    )
}

/// The complete reference of an agent record's tree root.
pub(super) fn root_of(info: &ManagedAgent) -> AgentRef {
    AgentRef {
        machine_id: root_machine(info).to_string(),
        agent_id: info.root.clone(),
    }
}

fn root_machine(info: &ManagedAgent) -> &str {
    info.root_machine_id.as_deref().unwrap_or(&info.machine_id)
}

/// An operation's candidate set. Keys use the same terminal capability as Type.
#[derive(Clone, Copy, Debug)]
pub(crate) enum OperationTarget {
    Send {
        allow_unsupported_receipt: bool,
    },
    Type,
    Resize,
    Attach {
        allow_ended: bool,
        shell: bool,
    },
    ReadScreen,
    Inspect,
    Stop,
    Remove,
    Rename,
    /// A running record can still make a reference ambiguous. Resume checks its run at execution.
    Resume,
}

/// A record with the running machine's rule information for internal lookups.
pub(crate) struct LookupCandidate {
    pub(crate) info: wire::AgentInfo,
    pub(super) has_rule: bool,
    /// Its CLI starts a new session at a resume where it saved none (LIFE-24).
    pub(super) renews: bool,
    pub(crate) stop_pending: bool,
}

impl LookupCandidate {
    /// LIFE-4, LIFE-6: a name finds a run whose stop was accepted, as its number does.
    pub(crate) fn matches(&self, key: AgentKey<'_>) -> bool {
        match key {
            AgentKey::Number(number) => self.info.reference.agent_id == number,
            AgentKey::Name(name) => trimmed(&self.info.name) == trimmed(name),
        }
    }

    /// DAPI-11: among a name's matches, a running agent wins. A run whose stop was accepted counts
    /// as ended, so the answer stays the same once it ends (LIFE-4).
    fn running(&self) -> bool {
        self.info.process == ProcessState::Running && !self.stop_pending
    }

    pub(crate) fn label(&self) -> AgentLabel {
        let info = &self.info;
        AgentLabel {
            reference: crate::records::api::agent_ref(info.reference.clone()),
            address: info.address.clone(),
            name: info.name.clone(),
            cli: info.cli.clone(),
            state: info.state,
            resumable: self.has_rule && info.session.is_some(),
        }
    }
}

impl OperationTarget {
    /// Why the operation refuses `candidate`: the reason and the end of a sentence about it.
    fn rejection(self, candidate: &LookupCandidate) -> Option<(Reason, &'static str)> {
        use OperationTarget::*;

        let info = &candidate.info;
        if info.kind == AgentKind::Guest {
            return match self {
                Inspect | Rename => None,
                Send { .. } if info.state == AgentState::Online => None,
                Send { .. } => Some((Reason::Ended, "is offline and cannot receive messages.")),
                Type | Resize | Attach { .. } | ReadScreen => {
                    Some((Reason::Unsupported, "is a guest and has no terminal."))
                }
                Stop => Some((
                    Reason::Unsupported,
                    "is a guest and cannot be stopped by Facade Framework.",
                )),
                Remove => Some((Reason::Unsupported, "is a guest and cannot be removed.")),
                Resume => Some((
                    Reason::Unsupported,
                    "is a guest and cannot be resumed by Facade Framework.",
                )),
            };
        }

        let ended = info.process == ProcessState::Ended;
        match self {
            Send { .. } if ended || candidate.stop_pending => {
                Some((Reason::Ended, "has stopped and cannot receive messages."))
            }
            Type if ended || candidate.stop_pending => {
                Some((Reason::Ended, "has stopped and cannot accept input."))
            }
            Attach { shell: true, .. } if candidate.stop_pending => {
                Some((Reason::Ended, "has stopped."))
            }
            Resize
            | Attach {
                allow_ended: false, ..
            } if ended => Some((Reason::Ended, "has stopped.")),
            Stop if ended => Some((Reason::Ended, "is already stopped.")),
            Send { .. } if !candidate.has_rule => Some((
                Reason::Unsupported,
                "is a custom program and cannot receive messages.",
            )),
            Resume if !candidate.has_rule => Some((
                Reason::Unsupported,
                "is a custom program and cannot be resumed.",
            )),
            Resume if ended && info.session.is_none() && !candidate.renews => {
                Some((Reason::Unavailable, "has no saved session to resume."))
            }
            _ => None,
        }
    }
}

/// Looks up a parsed number or literal name using the same reach and capability checks for any
/// caller. The parent supplies the records of the selected, reachable machines. Refusals quote
/// `input`, the address as the caller gave it.
pub(crate) fn lookup(
    input: &str,
    key: AgentKey<'_>,
    reach: &Reach,
    operation: OperationTarget,
    agents: &[LookupCandidate],
) -> Result<AgentRef, ErrorBody> {
    lookup_matches(
        input,
        key,
        reach,
        operation,
        agents.iter().filter(|candidate| candidate.matches(key)),
    )
}

/// Chooses among the matches from all interpretations of a selector.
pub(crate) fn lookup_matches<'a>(
    input: &str,
    key: AgentKey<'_>,
    reach: &Reach,
    operation: OperationTarget,
    matches: impl Iterator<Item = &'a LookupCandidate>,
) -> Result<AgentRef, ErrorBody> {
    let mut usable = BTreeMap::new();
    let mut unsupported = BTreeMap::new();
    let mut rejected = Vec::new();
    let mut refused = false;
    for candidate in matches {
        let info = &candidate.info;
        if !reach.reaches_root(&info.root.agent_id, &info.root.machine_id) {
            refused = true;
            continue;
        }
        if let Some((reason, message)) = operation.rejection(candidate) {
            if reason == Reason::Unsupported
                && matches!(
                    operation,
                    OperationTarget::Send {
                        allow_unsupported_receipt: true
                    }
                )
            {
                unsupported.insert(
                    crate::records::api::agent_ref(info.reference.clone()),
                    candidate,
                );
            } else {
                rejected.push((candidate, reason, message));
            }
        } else {
            usable.insert(
                crate::records::api::agent_ref(info.reference.clone()),
                candidate,
            );
        }
    }

    if usable.is_empty() {
        usable = unsupported;
    }
    if matches!(key, AgentKey::Name(_)) && usable.values().any(|candidate| candidate.running()) {
        usable.retain(|_, candidate| candidate.running());
    }
    match usable.len() {
        1 => Ok(usable.into_keys().next().expect("one matching agent")),
        0 => {
            // Report an ended match first. For equal reasons, use the first address.
            rejected.sort_unstable_by_key(|(candidate, reason, _)| {
                (*reason != Reason::Ended, &candidate.info.address)
            });
            if let Some((candidate, reason, why)) = rejected.first() {
                let agent = display_agent(&candidate.info.name, &candidate.info.address);
                let mut error = ErrorBody::new(*reason, format!("{agent} {why}"));
                error.data.agents.push(candidate.label());
                return Err(error);
            }
            if refused {
                return Err(ErrorBody::new(
                    Reason::Refused,
                    "That agent is outside your creation tree",
                ));
            }
            Err(no_agent(input))
        }
        _ => {
            let mut labels: Vec<_> = usable.into_values().map(LookupCandidate::label).collect();
            labels.sort_unstable_by(|a, b| a.address.cmp(&b.address));
            let mut error = ErrorBody::new(
                Reason::AmbiguousReference,
                format!("More than one agent or guest matches {input:?}."),
            );
            error.data.candidates = labels.iter().map(|label| label.address.clone()).collect();
            error.data.agents = labels;
            Err(error)
        }
    }
}

/// The shared Shell, MCP and Go to Agent row for a record with its canonical address filled in.
/// Projects the record with the session name supplied by its holder.
pub(super) fn list_row_with_session(
    info: wire::AgentInfo,
    session_name: Option<String>,
) -> wire::AgentListEntry {
    wire::AgentListEntry {
        reference: info.reference,
        address: info.address,
        name: info.name,
        kind: info.kind,
        state: info.state,
        cli: info.cli,
        title: info.title,
        session_name,
        folder: info.cwd,
        started_at: info.started_at,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::test_support::{MACHINE, agent};

    const OTHER_MACHINE: &str = "adc7bed6-e018-47ba-aa88-2040512d915b";

    /// Two trees: the person's Ada, her child Bea and grandchild Cy, all YOLO off; and the person's
    /// Dan, YOLO on, and his child Eve, YOLO off, named `human`.
    fn agents() -> Vec<ManagedAgent> {
        vec![
            agent("a1", "Ada", None, "a1", false),
            agent("a2", "Bea", Some("a1"), "a1", false),
            agent("a3", "Cy", Some("a2"), "a1", false),
            agent("a4", "Dan", None, "a4", true),
            agent("a5", "human", Some("a4"), "a4", false),
        ]
    }

    /// The reach of `caller` among `agents`.
    fn reach(agents: &[ManagedAgent], caller: Option<&str>) -> Reach {
        let info = caller.map(|id| {
            agents
                .iter()
                .find(|info| info.agent_id == id)
                .expect("a listed caller")
        });
        info.map_or(Reach::All, |info| {
            Reach::from(&Caller::Agent {
                agent: crate::records::api::wire_ref(&info.reference()),
                root: crate::records::api::wire_ref(&root_of(info)),
                yolo: info.yolo,
            })
        })
    }

    /// Returns the ID of the agent that matches `key` within `reach`.
    fn agent_named(
        agents: &[ManagedAgent],
        key: AgentKey<'_>,
        reach: &Reach,
    ) -> Result<String, ErrorBody> {
        let candidate = |info: &ManagedAgent| LookupCandidate {
            info: serde_json::from_value(json!({
                "reference": crate::records::api::wire_ref(&info.reference()),
                "root": crate::records::api::wire_ref(&root_of(info)),
                "address": info.agent_id, "type": "managed", "name": info.name,
                "cli": info.cli, "args": [], "cwd": info.cwd, "process": "running",
                "state": "idle", "tools_state": "ready", "yolo": info.yolo,
                "created_at": info.created_at, "started_at": info.created_at,
            }))
            .unwrap(),
            has_rule: true,
            renews: false,
            stop_pending: false,
        };
        let candidates: Vec<_> = agents.iter().map(candidate).collect();
        let (AgentKey::Number(input) | AgentKey::Name(input)) = key;
        let found = lookup(input, key, reach, OperationTarget::Inspect, &candidates)?;
        Ok(found.agent_id)
    }

    /// An agent whose run has YOLO off reaches its whole creation tree, ancestors, descendants and
    /// siblings alike, and no other; one whose run has YOLO on reaches every agent, and so does the
    /// person. Its tree, not its creator's YOLO, decides.
    #[test]
    fn yolo_off_reaches_the_creation_tree_and_yolo_on_and_the_person_reach_every_agent() {
        let agents = agents();
        let reached = |caller: Option<&str>| {
            let reach = reach(&agents, caller);
            agents
                .iter()
                .filter(|info| reach.reaches(info))
                .map(|info| info.agent_id.clone())
                .collect::<Vec<_>>()
        };
        for caller in ["a1", "a2", "a3"] {
            assert_eq!(reached(Some(caller)), ["a1", "a2", "a3"], "#{caller}");
        }
        assert_eq!(
            reached(Some("a5")),
            ["a4", "a5"],
            "a YOLO-off child of a YOLO-on creator reaches its own tree"
        );
        assert_eq!(reached(Some("a4")), ["a1", "a2", "a3", "a4", "a5"]);
        assert_eq!(reached(None), ["a1", "a2", "a3", "a4", "a5"], "the person");

        let cy = reach(&agents, Some("a3"));
        let unrelated = ManagedAgent {
            machine_id: OTHER_MACHINE.into(),
            ..agent("a1", "Fay", None, "a1", false)
        };
        assert!(
            !cy.reaches(&unrelated),
            "another machine's root with the same number names a different tree"
        );

        let remote = ManagedAgent {
            machine_id: OTHER_MACHINE.into(),
            creator_machine_id: Some(MACHINE.into()),
            root_machine_id: Some(MACHINE.into()),
            ..agent("a6", "Gia", Some("a3"), "a1", false)
        };
        assert!(
            cy.reaches(&remote),
            "a child on another machine is in reach"
        );
        let caller = Caller::Agent {
            agent: crate::records::api::wire_ref(&remote.reference()),
            root: crate::records::api::wire_ref(&root_of(&remote)),
            yolo: remote.yolo,
        };
        assert!(
            Reach::from(&caller).reaches(&agents[0]),
            "the child also reaches its root"
        );
    }

    /// Checks that a reference resolves only within the caller's reach (SEC-8). The lookup refuses
    /// an ID or name that matches only agents outside that reach. A name is unambiguous if just one
    /// agent within reach has it.
    #[test]
    fn a_reference_resolves_within_reach() {
        let mut agents = agents();
        agents.push(agent("a6", "Bea", None, "a6", false));
        let cy = reach(&agents, Some("a3"));
        let named = |key: AgentKey<'_>, reach: &Reach| agent_named(&agents, key, reach);
        assert_eq!(named(AgentKey::Number("a1"), &cy).unwrap(), "a1");
        assert_eq!(named(AgentKey::Name("Bea"), &cy).unwrap(), "a2");
        for outside in [AgentKey::Number("a4"), AgentKey::Name("Dan")] {
            let refused = named(outside, &cy).expect_err("refused");
            assert_eq!(refused.data.reason, Reason::Refused);
            assert_eq!(refused.message, "That agent is outside your creation tree");
        }
        assert_eq!(
            Reach::refusal("a4").message,
            "a4 is outside your creation tree; YOLO is off, so the request was not executed"
        );
        let unknown = named(AgentKey::Name("Fay"), &cy).expect_err("not found");
        assert_eq!(unknown.data.reason, Reason::NotFound);
        assert_eq!(unknown.message, "No agent or guest matches \"Fay\".");

        assert_eq!(named(AgentKey::Name("Dan"), &Reach::All).unwrap(), "a4");
        let ambiguous = named(AgentKey::Name("Bea"), &Reach::All).expect_err("ambiguous");
        assert_eq!(ambiguous.data.reason, Reason::AmbiguousReference);
        assert_eq!(ambiguous.data.candidates, ["a2", "a6"]);
        assert_eq!(
            ambiguous.message,
            "More than one agent or guest matches \"Bea\"."
        );
    }
}
