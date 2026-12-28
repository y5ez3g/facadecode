//! Agent records: the #aN numbers, default names, and what a reference names
//! within a client's reach (LIFE-3 to LIFE-8, DAPI-10, DAPI-11, SEC-1, SEC-8, MCP-16).
//!
//! Reach decides which agents a client can find, list, read, type into, stop and send to. The
//! person, through an editor window or a `facade` command acting for no agent, reaches every agent,
//! and so does an agent whose run has YOLO on. An agent whose run has YOLO off reaches the agents of
//! its creation tree: those with its root. An agent outside reach never matches a name or an ID,
//! and a name or an ID that matches only such agents is refused. Windows, locations and CLIs are
//! not limited by reach.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

use facade_base::address::AgentKey;
use facade_base::api_v1::daemon::{self as wire, Caller};
use facade_base::model::agent::AgentKind;
use facade_base::model::agent::AgentLabel;
use facade_base::model::agent::AgentRef;
use facade_base::model::agent::AgentState;
use facade_base::model::agent::ManagedAgent;
use facade_base::model::error::{ErrorBody, Reason};

use crate::records::store::NumberTable;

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

/// The agent numbers, and the names and records the daemon holds aside: default names picked for
/// starts not listed yet, and agents whose records this version cannot read.
pub(crate) struct Records {
    numbers: NumberTable,
    /// Names held by starts and renames until the record is listed or the operation fails.
    reserved: Mutex<HashMap<String, usize>>,
    unreadable: Mutex<HashSet<String>>,
}

impl Records {
    /// Records with their number table, with nothing reserved or unreadable yet.
    pub(crate) fn new(numbers: NumberTable) -> Records {
        Records {
            numbers,
            reserved: Mutex::default(),
            unreadable: Mutex::default(),
        }
    }

    /// The ID of a new agent, such as `a7`: commits the next number on a blocking worker. A start
    /// that fails later still uses its number up, so no ID is ever given twice.
    pub(crate) async fn next_id(&self) -> Result<String, ErrorBody> {
        let numbers = self.numbers.clone();
        let number = tokio::task::spawn_blocking(move || numbers.allocate_number())
            .await
            .map_err(|err| ErrorBody::new(Reason::Internal, err.to_string()))?
            .map_err(|err| ErrorBody::new(Reason::Internal, format!("{err:#}")))?;
        Ok(format!("a{number}"))
    }

    /// Reserves a default name. The caller holds the agents lock and supplies the names of running
    /// managed agents and online Guests here, plus known running agents on connected machines.
    pub(crate) fn reserve_active_name(&self, taken: &[String], names: Option<&[String]>) -> String {
        let mut reserved = self.reserved.lock().unwrap();
        let name = default_name(
            taken.iter().chain(reserved.keys()).map(String::as_str),
            names,
        );
        *reserved.entry(name.clone()).or_default() += 1;
        name
    }

    /// Releases one reservation after its agent is listed or the operation fails.
    pub(crate) fn release_name(&self, name: &str) {
        let mut reserved = self.reserved.lock().unwrap();
        if let Some(count) = reserved.get_mut(name) {
            *count -= 1;
            if *count == 0 {
                reserved.remove(name);
            }
        }
    }

    /// Remembers agents whose records this version cannot read, so their runs are left alone.
    pub(crate) fn keep_unreadable(&self, ids: HashSet<String>) {
        self.unreadable.lock().unwrap().extend(ids);
    }

    /// Whether agent `id` has a record this version cannot read.
    pub(crate) fn is_unreadable(&self, id: &str) -> bool {
        self.unreadable.lock().unwrap().contains(id)
    }
}

/// The complete reference of an agent record's tree root.
pub(crate) fn root_of(info: &ManagedAgent) -> AgentRef {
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
    pub(crate) has_rule: bool,
    /// Its CLI starts a new session at a resume where it saved none (LIFE-24).
    pub(crate) renews: bool,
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
        self.info.process == wire::ProcessState::Running && !self.stop_pending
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
    fn rejection(self, candidate: &LookupCandidate) -> Option<(Reason, &'static str)> {
        use OperationTarget::*;

        let info = &candidate.info;
        if info.kind == AgentKind::Guest {
            return match self {
                Inspect | Rename => None,
                Send { .. } if info.state == AgentState::Online => None,
                Send { .. } => Some((Reason::Ended, "is offline and cannot receive messages")),
                Type | Resize | Attach { .. } | ReadScreen => {
                    Some((Reason::Unsupported, "is a guest with no terminal"))
                }
                Stop => Some((
                    Reason::Unsupported,
                    "is a guest and cannot be stopped by Facade Framework",
                )),
                Remove => Some((Reason::Unsupported, "is a guest and cannot be removed")),
                Resume => Some((Reason::Unsupported, "is a guest and cannot be resumed")),
            };
        }

        match self {
            Send { .. } | Type | Attach { shell: true, .. } if candidate.stop_pending => {
                Some((Reason::Ended, "has ended"))
            }
            Send { .. }
            | Type
            | Resize
            | Attach {
                allow_ended: false, ..
            }
            | Stop
                if info.process == wire::ProcessState::Ended =>
            {
                Some((Reason::Ended, "has ended"))
            }
            Send { .. } if !candidate.has_rule => Some((
                Reason::Unsupported,
                "is a custom program and cannot receive messages",
            )),
            Resume if !candidate.has_rule => Some((
                Reason::Unsupported,
                "is a custom program and cannot be resumed",
            )),
            Resume
                if info.process == wire::ProcessState::Ended
                    && info.session.is_none()
                    && !candidate.renews =>
            {
                Some((Reason::Unavailable, "has no recorded session to resume"))
            }
            _ => None,
        }
    }
}

/// Looks up a parsed number or literal name using the same reach and capability checks for any
/// caller. The parent supplies the records of the selected, reachable machines.
pub(crate) fn lookup(
    key: AgentKey<'_>,
    reach: &Reach,
    operation: OperationTarget,
    agents: &[LookupCandidate],
) -> Result<AgentRef, ErrorBody> {
    lookup_matches(
        key,
        reach,
        operation,
        agents.iter().filter(|candidate| candidate.matches(key)),
    )
}

/// Chooses among the matches from all interpretations of a selector.
pub(crate) fn lookup_matches<'a>(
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
    let (AgentKey::Number(input) | AgentKey::Name(input)) = key;
    match usable.len() {
        1 => Ok(usable.into_keys().next().expect("one matching agent")),
        0 => {
            // Report an ended match first. For equal reasons, use the first address.
            rejected.sort_unstable_by_key(|(candidate, reason, _)| {
                (*reason != Reason::Ended, &candidate.info.address)
            });
            if let Some((candidate, reason, message)) = rejected.first() {
                let mut error = ErrorBody::new(
                    *reason,
                    format!("Agent {} {message}", candidate.info.address),
                );
                error.data.agents.push(candidate.label());
                return Err(error);
            }
            if refused {
                return Err(ErrorBody::new(
                    Reason::Refused,
                    "That agent is outside your creation tree",
                ));
            }
            Err(ErrorBody::new(
                Reason::NotFound,
                format!("No agent {input:?} was found"),
            ))
        }
        _ => {
            let mut labels: Vec<_> = usable.into_values().map(LookupCandidate::label).collect();
            labels.sort_unstable_by(|a, b| a.address.cmp(&b.address));
            let addresses: Vec<_> = labels.iter().map(|label| label.address.clone()).collect();
            let mut error = ErrorBody::new(
                Reason::AmbiguousReference,
                format!(
                    "{input:?} matches multiple agents; use one of these addresses: {}",
                    addresses.join(", ")
                ),
            );
            error.data.candidates = addresses;
            error.data.agents = labels;
            Err(error)
        }
    }
}

/// The shared Shell, MCP and Go to Agent row for a record with its canonical address filled in.
/// Projects the record with the session name supplied by its holder.
pub(crate) fn list_row_with_session(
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

/// Picks a name from the configured pool, or the built-in pool when no names are configured.
/// Prefer an unused name, comparing without case and surrounding spaces.
fn default_name<'a>(taken: impl Iterator<Item = &'a str>, names: Option<&[String]>) -> String {
    let folded = |name: &str| trimmed(name).to_lowercase();
    let taken: HashSet<String> = taken.map(folded).collect();
    let configured: Vec<&str> = names
        .unwrap_or_default()
        .iter()
        .map(|name| trimmed(name))
        .filter(|name| !name.is_empty())
        .collect();
    let pool = if configured.is_empty() {
        DEFAULT_NAMES.as_slice()
    } else {
        configured.as_slice()
    };
    let free: Vec<&str> = pool
        .iter()
        .copied()
        .filter(|name| !taken.contains(&name.to_lowercase()))
        .collect();
    let choices = if free.is_empty() { pool } else { &free };
    let pick = facade_base::system::random_u64() % choices.len() as u64;
    choices[pick as usize].to_owned()
}

/// `name` without the spaces the editor trims.
fn trimmed(name: &str) -> &str {
    name.trim_matches(facade_base::texts::is_space)
}

/// The names agents get when they are started without one: short ASCII machine terms with distinct
/// three-letter prefixes.
const DEFAULT_NAMES: [&str; 140] = [
    "Abacus", "Alloy", "Anvil", "Arc", "Atom", "Axle", "Baud", "Beacon", "Bit", "Blip", "Bolt",
    "Boson", "Brace", "Buzz", "Byte", "Cable", "Caliper", "Cam", "Capstan", "Chassis", "Chip",
    "Circuit", "Clamp", "Clutch", "Cobalt", "Cog", "Coil", "Compass", "Copper", "Crank", "Crystal",
    "Dial", "Diode", "Dipole", "Drill", "Drone", "Dynamo", "Ember", "Engine", "Fiber", "Filament",
    "Flange", "Flux", "Fuse", "Gadget", "Gauge", "Gear", "Gimbal", "Gizmo", "Glide", "Grommet",
    "Gyro", "Hammer", "Helix", "Hertz", "Hinge", "Hover", "Ion", "Jack", "Jet", "Jolt", "Joule",
    "Kelvin", "Kite", "Knob", "Laser", "Latch", "Lens", "Lever", "Lumen", "Lux", "Magneto", "Mech",
    "Meter", "Modem", "Motor", "Nano", "Neon", "Nibble", "Nickel", "Nova", "Nozzle", "Ohm",
    "Optic", "Orbit", "Photon", "Pilot", "Piston", "Pivot", "Pixel", "Plasma", "Plug", "Prism",
    "Probe", "Pulse", "Pump", "Pylon", "Quark", "Radar", "Ratchet", "Rebar", "Relay", "Rivet",
    "Rocket", "Rotor", "Rover", "Rudder", "Scout", "Sensor", "Servo", "Shaft", "Shuttle", "Solder",
    "Sonar", "Spark", "Spindle", "Spoke", "Spring", "Stator", "Strut", "Stylus", "Throttle",
    "Torque", "Tractor", "Turbo", "Valve", "Vapor", "Visor", "Volt", "Vortex", "Watt", "Wedge",
    "Weld", "Widget", "Winch", "Wrench", "Yoke", "Zap", "Zener", "Zinc",
];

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
        let found = lookup(key, reach, OperationTarget::Inspect, &candidates)?;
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

        assert_eq!(named(AgentKey::Name("Dan"), &Reach::All).unwrap(), "a4");
        let ambiguous = named(AgentKey::Name("Bea"), &Reach::All).expect_err("ambiguous");
        assert_eq!(ambiguous.data.reason, Reason::AmbiguousReference);
        assert_eq!(ambiguous.data.candidates, ["a2", "a6"]);
    }

    /// A name is one no agent has while one is left, ignoring case and surrounding spaces.
    /// A full pool can repeat a name, and an empty configured pool uses the built-in names.
    #[test]
    fn a_name_is_one_no_agent_has_while_one_is_left() {
        let mut taken: Vec<String> = DEFAULT_NAMES[1..]
            .iter()
            .map(|name| format!(" {} ", name.to_uppercase()))
            .collect();
        assert_eq!(
            default_name(taken.iter().map(String::as_str), None),
            DEFAULT_NAMES[0],
            "the unused name, ignoring case and spaces"
        );
        taken.push(DEFAULT_NAMES[0].to_string());
        let repeated = default_name(taken.iter().map(String::as_str), None);
        assert!(
            DEFAULT_NAMES.contains(&repeated.as_str()),
            "every one taken"
        );
        let names = ["Ada".to_string(), "Bo".to_string()];
        assert_eq!(default_name(["ADA"].into_iter(), Some(&names)), "Bo");
        assert_eq!(
            default_name(["Ada", "Bo"].into_iter(), Some(&names[1..])),
            "Bo",
            "a full configured pool repeats a configured name"
        );
        assert_eq!(
            default_name(
                taken[0..taken.len() - 1].iter().map(String::as_str),
                Some(&[])
            ),
            DEFAULT_NAMES[0],
            "an empty configured pool uses the built-in pool"
        );
        // Spaces as the editor has them: a byte order mark is one
        assert_eq!(
            default_name(["\u{feff}Ada "].into_iter(), Some(&names)),
            "Bo",
            "taken, ignoring the editor's spaces"
        );
    }

    #[test]
    fn the_settings_template_holds_the_defaults_and_lists_built_ins_in_order() {
        let template = facade_base::settings::TEMPLATE;
        let settings = facade_base::settings::parse(template, "facade.json").expect("it reads");
        assert!(settings.yolo);
        let names: Vec<&str> = settings
            .names
            .iter()
            .flatten()
            .map(String::as_str)
            .collect();
        assert_eq!(
            names, DEFAULT_NAMES,
            "the template lists the built-in names in order"
        );
        let built_ins =
            facade_drivers::test_support::names(|rule| rule["catalog"]["test_only"] != true);
        let mut remaining = built_ins.iter();
        for member in &settings.clis {
            assert!(
                remaining.any(|id| id == &member.key),
                "the template must list built-ins in rule order: {}",
                member.key
            );
        }
        let entries =
            facade_kernel::interface::entries::read(crate::records::catalog::catalog(), &settings);
        let all: Vec<_> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(
            all,
            facade_drivers::test_support::names(|_| true),
            "omitted entries keep their defaults"
        );
        for entry in entries.iter().take(built_ins.len()) {
            assert!(entry.built_in && entry.enabled, "{}", entry.name);
            assert_eq!(entry.problems, Vec::<String>::new(), "{}", entry.name);
            assert_eq!(entry.icon, entry.name, "{} shows its own icon", entry.name);
            assert!((entry.args.is_empty(), entry.env.is_empty()) == (true, true));
            assert_eq!(
                (&entry.program, &entry.model, &entry.effort),
                (&None, &None, &None)
            );
        }
    }
}
