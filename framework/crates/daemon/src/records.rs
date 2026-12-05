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

use facade_base::address::selector::{AgentKey, refused_name};
use facade_base::api_v1::daemon::{self as wire, Caller};
use facade_base::model::agent::AgentKind;
use facade_base::model::agent::AgentLabel;
use facade_base::model::agent::AgentRef;
use facade_base::model::agent::AgentState;
use facade_base::model::agent::ManagedAgent;
use facade_base::model::error::{ErrorBody, Reason};
#[cfg(test)]
use facade_base::model::terminal::display_name;
#[cfg(test)]
use facade_base::process::ProcessState;

use crate::store::NumberTable;
#[cfg(test)]
use crate::{HUMAN, agent_number};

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
                root: crate::api::agent_ref(root.clone()),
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
                "{id} is out of reach: with YOLO off you reach only your creation tree; nothing was done"
            ),
        )
    }
}

/// What a reference names.
#[derive(Debug, PartialEq, Eq)]
#[cfg(test)]
pub(crate) enum Named {
    /// The agent with this ID.
    Agent(String),
    /// The person, who is no agent.
    Person,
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

    /// Picks and holds a default name. The caller holds the agents lock and passes the names of
    /// running managed agents and online Guests on this machine.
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
    pub(crate) stop_pending: bool,
}

impl LookupCandidate {
    pub(crate) fn matches(&self, key: AgentKey<'_>) -> bool {
        match key {
            AgentKey::Number(number) => self.info.reference.agent_id == number,
            AgentKey::Name(name) => !self.stop_pending && trimmed(&self.info.name) == trimmed(name),
        }
    }

    pub(crate) fn label(&self) -> AgentLabel {
        let info = &self.info;
        AgentLabel {
            reference: crate::api::agent_ref(info.reference.clone()),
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
                    Some((Reason::Unsupported, "is a Guest without a terminal"))
                }
                Stop => Some((
                    Reason::Unsupported,
                    "is a Guest and cannot be stopped by Facade Framework",
                )),
                Remove => Some((Reason::Unsupported, "is a Guest and cannot be removed")),
                Resume => Some((Reason::Unsupported, "is a Guest and cannot be resumed")),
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
            Resume if info.process == wire::ProcessState::Ended && info.session.is_none() => {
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
                unsupported.insert(crate::api::agent_ref(info.reference.clone()), candidate);
            } else {
                rejected.push((candidate, reason, message));
            }
        } else {
            usable.insert(crate::api::agent_ref(info.reference.clone()), candidate);
        }
    }

    if usable.is_empty() {
        usable = unsupported;
    }
    if matches!(key, AgentKey::Name(_))
        && usable
            .values()
            .any(|candidate| candidate.info.process == wire::ProcessState::Running)
    {
        usable.retain(|_, candidate| candidate.info.process == wire::ProcessState::Running);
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
                    format!("agent {} {message}", candidate.info.address),
                );
                error.data.agents.push(candidate.label());
                return Err(error);
            }
            if refused {
                return Err(ErrorBody::new(
                    Reason::Refused,
                    "that agent is outside your creation tree",
                ));
            }
            Err(ErrorBody::new(
                Reason::NotFound,
                format!("no agent {input:?} was found"),
            ))
        }
        _ => {
            let mut labels: Vec<_> = usable.into_values().map(LookupCandidate::label).collect();
            labels.sort_unstable_by(|a, b| a.address.cmp(&b.address));
            let addresses: Vec<_> = labels.iter().map(|label| label.address.clone()).collect();
            let mut error = ErrorBody::new(
                Reason::AmbiguousReference,
                format!(
                    "{input:?} names several agents; use one of {}",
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

/// The reach of the agent `caller` describes, or the person's where there is none.
#[cfg(test)]
pub(crate) fn reach_of(caller: Option<&ManagedAgent>) -> Reach {
    match caller {
        None => Reach::All,
        Some(info) => Reach::from(&Caller::Agent {
            agent: crate::api::wire_ref(&info.reference()),
            root: crate::api::wire_ref(&root_of(info)),
            yolo: info.yolo,
        }),
    }
}

/// What `reference` names among `agents`, within `reach`. An agent is named by its ID (`a3`, `#a3`
/// or `3`), by a unique name with or without `@`, or by a name and then its ID, such as
/// `@Pixel #a3`, where the ID decides. An ID out of reach is refused; a name only names agents in
/// reach. `#human` names the person, and so do `human` and `@human` while no agent in reach has
/// that name, in any case. With `running_only`, ended agents are left out of names, and a name only
/// ended agents have fails as ended.
#[cfg(test)]
pub(crate) fn resolve(
    agents: &[ManagedAgent],
    reference: &str,
    reach: &Reach,
    running_only: bool,
) -> Result<Named, ErrorBody> {
    let text = reference.trim();
    let in_reach: Vec<&ManagedAgent> = agents.iter().filter(|info| reach.reaches(info)).collect();
    if text.eq_ignore_ascii_case("#human") {
        return Ok(Named::Person);
    }
    if text
        .strip_prefix('@')
        .unwrap_or(text)
        .eq_ignore_ascii_case(HUMAN)
    {
        return person_unless_named(text, &in_reach);
    }
    let id_at_end = id_at_end(reference);
    let id = normalize_agent_reference(id_at_end.unwrap_or(reference));
    if let Some(info) = agents.iter().find(|info| info.agent_id == id) {
        return match reach.reaches(info) {
            true => Ok(Named::Agent(id)),
            false => Err(Reach::refusal(&id)),
        };
    }
    if id_at_end.is_some() {
        return Err(no_agent(reference, &in_reach));
    }
    let name = reference.strip_prefix('@').unwrap_or(reference);
    let (live, ended): (Vec<&ManagedAgent>, Vec<&ManagedAgent>) = in_reach
        .iter()
        .copied()
        .filter(|info| info.name == name)
        .partition(|info| !running_only || info.process != ProcessState::Ended);
    match (live.as_slice(), ended.is_empty()) {
        ([only], _) => Ok(Named::Agent(only.agent_id.clone())),
        ([], true) => Err(no_agent(reference, &in_reach)),
        ([], false) => Err(ErrorBody::new(
            Reason::Ended,
            format!("{reference} ended: #{} takes no messages", ids(&ended)),
        )),
        _ => Err(ErrorBody::new(
            Reason::AmbiguousReference,
            format!("{reference} names several agents; nothing was done; give its ID, such as #a3"),
        )),
    }
}

/// An agent ID from the ways a person writes one: `a3`, `#a3` and `3` all give `a3`. Anything else
/// loses only a leading `#`.
#[cfg(test)]
pub(crate) fn normalize_agent_reference(reference: &str) -> String {
    let rest = reference.strip_prefix('#').unwrap_or(reference);
    match rest.bytes().all(|byte| byte.is_ascii_digit()) && !rest.is_empty() {
        true => format!("a{rest}"),
        false => rest.to_string(),
    }
}

/// `human` or `@human` (`text`) names the person while no agent in reach has that name; otherwise
/// it is ambiguous.
#[cfg(test)]
fn person_unless_named(text: &str, in_reach: &[&ManagedAgent]) -> Result<Named, ErrorBody> {
    let named: Vec<&ManagedAgent> = in_reach
        .iter()
        .copied()
        .filter(|info| info.name.eq_ignore_ascii_case(HUMAN))
        .collect();
    if named.is_empty() {
        return Ok(Named::Person);
    }
    Err(ErrorBody::new(
        Reason::AmbiguousReference,
        format!(
            "{text} names the person and #{}; use #human for the person, or the agent's ID",
            ids(&named)
        ),
    ))
}

/// The failure of a reference that names no agent, listing the agents in reach so the caller can
/// correct it.
#[cfg(test)]
fn no_agent(reference: &str, in_reach: &[&ManagedAgent]) -> ErrorBody {
    let mut listed: Vec<(u64, String)> = in_reach
        .iter()
        .map(|info| {
            let label = format!("#{} {}", info.agent_id, display_name(&info.name));
            (agent_number(&info.agent_id), label)
        })
        .collect();
    listed.sort();
    let listed: Vec<String> = listed.into_iter().map(|(_, label)| label).collect();
    let message = match listed.is_empty() {
        true => format!("no agent {reference}; nothing was done; no agents are listed"),
        false => format!(
            "no agent {reference}; nothing was done; you can reach {}",
            listed.join(", ")
        ),
    };
    ErrorBody::new(Reason::NotFound, message)
}

/// The IDs of `agents` by number, joined as `a1, #a4` to follow a `#`.
#[cfg(test)]
fn ids(agents: &[&ManagedAgent]) -> String {
    let mut ids: Vec<&str> = agents.iter().map(|info| info.agent_id.as_str()).collect();
    ids.sort_by_key(|id| agent_number(id));
    ids.join(", #")
}

/// The ID at the end of a reference written as Facade Framework writes an agent, a name and then its ID, such
/// as `#a3` in `@Pixel #a3`.
#[cfg(test)]
fn id_at_end(reference: &str) -> Option<&str> {
    let (_, last) = reference.trim().rsplit_once(char::is_whitespace)?;
    let digits = last.strip_prefix("#a")?;
    let is_id = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
    is_id.then_some(last)
}

/// Refuses a name a person gives for a start or rename when it reads as a number or an address,
/// such as `a42`, `42`, `c42` or `a42@gpu`: where an agent is named, it would be read as that, and a
/// send takes a command-line reply address before it looks for names (LIFE-9, DAPI-27). A blank name
/// passes, and gets a default. Stored names are never checked, so an agent an older version named so
/// keeps its name.
pub(crate) fn check_given_name(name: &str) -> Result<(), ErrorBody> {
    match refused_name(name) {
        Some(refused) => Err(ErrorBody::invalid_argument(refused)),
        None => Ok(()),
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
    let pick = facade_base::random_u64() % choices.len() as u64;
    choices[pick as usize].to_owned()
}

/// `name` without the spaces the editor trims.
fn trimmed(name: &str) -> &str {
    name.trim_matches(facade_base::settings::is_space)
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
pub(crate) mod tests {
    use facade_base::model::agent::{ManagedAgentState, ToolsState};

    use super::*;

    const LOCAL_MACHINE: &str = "e0dc2812-46d1-4cf2-82d2-e4940b1ef844";
    const OTHER_MACHINE: &str = "adc7bed6-e018-47ba-aa88-2040512d915b";

    /// Agent `id`, named `name`, started by `creator` in the tree of `root`, its run's YOLO `yolo`.
    pub(crate) fn agent(
        id: &str,
        name: &str,
        creator: Option<&str>,
        root: &str,
        yolo: bool,
    ) -> ManagedAgent {
        ManagedAgent {
            address: None,
            label: None,
            unreachable: false,
            agent_id: id.into(),
            name: name.into(),
            cli: "fake".into(),
            cwd: "/w".into(),
            machine_id: LOCAL_MACHINE.into(),
            windows: Vec::new(),
            location_source_window: None,
            location_id: "loc-1".into(),
            pid: Some(1),
            process: ProcessState::Running,
            cols: Some(80),
            rows: Some(24),
            created_at: "2026-11-12T00:00:00.000Z".into(),
            creator: creator.map(str::to_string),
            creator_machine_id: None,
            root: root.into(),
            root_machine_id: None,
            yolo,
            exit: None,
            session: None,
            state: ManagedAgentState::Idle,
            state_detail: None,
            said: None,
            tools_state: ToolsState::NotInjected,
            tools_reason: None,
            guest: false,
        }
    }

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
        reach_of(info)
    }

    /// The agent `reference` names, from Cy's or another reach.
    fn agent_named(agents: &[ManagedAgent], reference: &str, reach: &Reach) -> String {
        match resolve(agents, reference, reach, false) {
            Ok(Named::Agent(id)) => id,
            other => panic!("{reference}: {other:?}"),
        }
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
            creator_machine_id: Some(LOCAL_MACHINE.into()),
            root_machine_id: Some(LOCAL_MACHINE.into()),
            ..agent("a6", "Gia", Some("a3"), "a1", false)
        };
        assert!(
            cy.reaches(&remote),
            "a child on another machine is in reach"
        );
        let caller = Caller::Agent {
            agent: crate::api::wire_ref(&remote.reference()),
            root: crate::api::wire_ref(&root_of(&remote)),
            yolo: remote.yolo,
        };
        assert!(
            Reach::from(&caller).reaches(&agents[0]),
            "the child also reaches its root"
        );
    }

    /// A reference resolves among the agents in reach: an ID out of reach is refused, saying why, a
    /// name out of reach names nothing and lists only the agents in reach, and `@human` names the
    /// person while no agent in reach has that name.
    #[test]
    fn a_reference_resolves_within_reach() {
        let agents = agents();
        let cy = reach(&agents, Some("a3"));
        assert_eq!(agent_named(&agents, "#a1", &cy), "a1");
        assert_eq!(agent_named(&agents, "@Bea", &cy), "a2");
        let refused = resolve(&agents, "#a4", &cy, false).expect_err("refused");
        assert_eq!(refused.data.reason, Reason::Refused);
        assert_eq!(
            refused.message,
            "a4 is out of reach: with YOLO off you reach only your creation tree; nothing was done"
        );
        let unknown = resolve(&agents, "@Dan", &cy, false).expect_err("not found");
        assert_eq!(unknown.data.reason, Reason::NotFound);
        assert_eq!(
            unknown.message,
            "no agent @Dan; nothing was done; you can reach #a1 Ada, #a2 Bea, #a3 Cy"
        );
        assert_eq!(
            resolve(&agents, "@human", &cy, true),
            Ok(Named::Person),
            "Eve, named human, is out of reach"
        );
        assert_eq!(
            resolve(&agents, "@human", &Reach::All, true)
                .err()
                .map(|error| error.data.reason),
            Some(Reason::AmbiguousReference)
        );
        assert_eq!(agent_named(&agents, "@Dan", &Reach::All), "a4");
    }

    #[test]
    fn an_agent_is_named_by_its_id_with_or_without_its_hash_or_by_its_number_alone() {
        for reference in ["#a3", "a3", "3"] {
            assert_eq!(normalize_agent_reference(reference), "a3", "{reference}");
        }
        for reference in ["Coil", "a", "#Coil"] {
            assert_eq!(
                normalize_agent_reference(reference),
                reference.trim_start_matches('#'),
                "{reference} is a name"
            );
        }
        assert_eq!(
            (
                agent_number("a3"),
                agent_number("a12"),
                agent_number("Coil")
            ),
            (3, 12, u64::MAX)
        );
    }

    /// LIFE-9: no built-in name reads as a number or an address, so a default is always one a
    /// person could give.
    #[test]
    fn every_built_in_name_is_one_a_person_could_give() {
        for name in DEFAULT_NAMES {
            assert_eq!(check_given_name(name), Ok(()), "{name}");
        }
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
    fn the_settings_template_holds_the_defaults_and_every_built_in_cli() {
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
        // A debug build also carries the test CLI, which the file never lists.
        let shipped = |cli: &str| cli != "fake";
        let built_ins: Vec<&str> = facade_rules::rules()
            .unwrap()
            .iter()
            .map(|rule| rule.cli.as_str())
            .filter(|cli| shipped(cli))
            .collect();
        let written: Vec<&str> = settings
            .clis
            .iter()
            .map(|member| member.key.as_str())
            .collect();
        assert_eq!(
            written, built_ins,
            "every built-in CLI, in the rules' order"
        );
        let entries = facade_rules::entries::read(&settings);
        for entry in entries.iter().filter(|entry| shipped(&entry.name)) {
            assert!(entry.built_in && entry.enabled, "{}", entry.name);
            assert_eq!(entry.problems, Vec::<String>::new(), "{}", entry.name);
            assert_eq!(entry.icon, entry.name, "{} shows its own icon", entry.name);
            assert!((entry.args.is_empty(), entry.env.is_empty()) == (true, true));
            assert_eq!(
                (&entry.program, &entry.model, &entry.effort),
                (&None, &None, &None)
            );
        }
        // Each "or values on line N" points at the list of icons.
        let icons = template
            .lines()
            .position(|line| line.starts_with("\t// - icon:"))
            .expect("the fields say which icons there are")
            + 1;
        for line in template
            .lines()
            .filter(|line| line.contains("// or values on line"))
        {
            assert!(
                line.ends_with(&format!("// or values on line {icons}")),
                "{line}"
            );
        }
    }
}
