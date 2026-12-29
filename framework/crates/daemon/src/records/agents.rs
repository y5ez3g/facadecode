//! Maintains the list of local agents and manages their numbers and names.
//!
//! The daemon keeps an agent's record; what runs the agent keeps its status. [`AgentHandle`] joins
//! the two each time it is asked, and publishes them under the record's lock, so that publications
//! follow the state of an accepted stop (DAPI-19).

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};

use facade_base::api_v1::daemon::Caller;
use facade_base::model::agent::{
    AgentLabel, AgentsUpdate, HowEnded, ManagedAgent, ManagedAgentState, StateDetail, Stopper,
};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::process::{ProcessExit, ProcessState};
use facade_base::task::blocking_in_place;
use facade_kernel::runtime::{Agent, Incident, Refusal, RunId, Status, ToolsConnection};
use tokio::sync::{broadcast, watch};

use crate::records::Records;
use crate::records::store::agent_number;

/// The queued agent changes allowed before a client must get a complete list instead.
pub(crate) const MAX_QUEUED_AGENT_CHANGES: usize = 1024;

/// One listed agent. A copy is the same agent.
#[derive(Clone)]
pub(crate) struct AgentHandle(Arc<Listed>);

struct Listed {
    id: String,
    /// The name of the CLI rule the agent was started by.
    rule: Option<String>,
    /// What runs the agent. None for a guest, a session the person started in a terminal that is
    /// not Facade Framework's.
    runs: Option<Agent>,
    /// The prompt the agent was started with, and the run that was started with it.
    start_prompt: Option<(RunId, u64)>,
    /// The status is read while this is held.
    record: Mutex<Record>,
    /// What the runs need someone for.
    incident: watch::Sender<Incident>,
    /// The lock that serializes adoption, stop, removal and resume. Only `control` acquires it.
    run_change: Arc<tokio::sync::Mutex<()>>,
    /// Changes for clients following the `agents` topic.
    changes: broadcast::Sender<AgentsUpdate>,
}

struct Record {
    /// What the daemon keeps. Of an agent it runs, the process, the size, the session and the state
    /// come from the status.
    agent: ManagedAgent,
    stop: Option<Arc<StopTicket>>,
    /// The agent is off the list: nothing is published of it any more.
    removed: bool,
}

impl Record {
    fn info(&self, status: Option<&Status>) -> ManagedAgent {
        let agent = self.agent.clone();
        let Some(status) = status.cloned() else {
            return agent;
        };
        ManagedAgent {
            pid: status.pid,
            process: status.process,
            exit: status.exit,
            cols: status.cols,
            rows: status.rows,
            session: status.session,
            state: status.state,
            state_detail: status.state_detail,
            said: status.said,
            tools_state: status.tools_state,
            tools_reason: status.tools_reason,
            ..agent
        }
    }

    /// The accepted stop of the installed run, while that goes on and the stop has not settled.
    fn pending_stop(&self, status: Option<&Status>) -> Option<&Arc<StopTicket>> {
        let status = status.filter(|status| status.process == ProcessState::Running)?;
        (self.stop.as_ref()).filter(|stop| stop.run == status.run && stop.pending())
    }

    /// DAPI-13: the record the `agents` topic gives, and `agent.inspect` gives the Shell and MCP: a
    /// run whose stop was accepted shows as ended by that stop until it settles.
    fn published(&self, status: Option<&Status>) -> ManagedAgent {
        let mut info = self.info(status);
        if let Some(stop) = self.pending_stop(status) {
            ended_by_stop(&mut info, stop.stopper.clone());
        }
        info
    }
}

/// DAPI-13: shows `info` as ended by an accepted stop, asked for by `stopper` (LIFE-15). Its exit
/// follows when the CLI has exited.
fn ended_by_stop(info: &mut ManagedAgent, stopper: Stopper) {
    info.process = ProcessState::Ended;
    info.state = ManagedAgentState::Ended;
    info.state_detail = Some(StateDetail {
        how: Some(HowEnded::Stopped),
        stopped_by: Some(stopper),
        ..Default::default()
    });
}

/// What everyone who waits for a stop is told.
pub(crate) type StopAnswer = Result<StoppedRun, ErrorBody>;

#[derive(Clone, Debug)]
pub(crate) struct StoppedRun {
    pub(crate) exit: ProcessExit,
    // A caller removing the agent needs the exit even if the address cannot be projected.
    pub(crate) label: Result<AgentLabel, ErrorBody>,
}

/// An accepted stop of one run, shared by everyone who waits for it (LIFE-12).
pub(crate) struct StopTicket {
    pub(crate) run: RunId,
    /// LIFE-15: who asked for the stop, for the run's state.
    pub(crate) stopper: Stopper,
    /// LIFE-12: the run takes no input until the stop settles.
    refusal: Mutex<Option<Refusal>>,
    /// The record of the run as it ended before the stop was carried out: another run can be
    /// installed by then.
    ended: OnceLock<ManagedAgent>,
    reply: watch::Sender<Option<StopAnswer>>,
}

impl StopTicket {
    pub(crate) fn pending(&self) -> bool {
        self.reply.borrow().is_none()
    }

    pub(crate) fn answer(&self) -> Option<StopAnswer> {
        self.reply.borrow().clone()
    }

    pub(crate) fn settle(&self, answer: StopAnswer) {
        self.reply.send_replace(Some(answer));
        *self.refusal.lock().unwrap() = None;
    }

    pub(crate) async fn wait(&self) -> StopAnswer {
        let mut reply = self.reply.subscribe();
        reply
            .wait_for(Option::is_some)
            .await
            .expect("the stop ticket holds its sender")
            .as_ref()
            .expect("the stop has settled")
            .clone()
    }
}

impl AgentHandle {
    fn new(
        runs: Option<Agent>,
        agent: ManagedAgent,
        rule: Option<String>,
        start_prompt: Option<(RunId, u64)>,
        changes: broadcast::Sender<AgentsUpdate>,
    ) -> AgentHandle {
        let incident = runs
            .as_ref()
            .map_or_else(Incident::default, |runs| runs.status().incident);
        AgentHandle(Arc::new(Listed {
            id: agent.agent_id.clone(),
            rule,
            runs,
            start_prompt,
            record: Mutex::new(Record {
                agent,
                stop: None,
                removed: false,
            }),
            incident: watch::channel(incident).0,
            run_change: Arc::default(),
            changes,
        }))
    }

    pub(crate) fn id(&self) -> &str {
        &self.0.id
    }

    /// The name of the CLI rule the agent was started by.
    pub(crate) fn rule(&self) -> Option<&str> {
        self.0.rule.as_deref()
    }

    /// What runs the agent. A guest answers as an agent does whose actor stopped.
    pub(crate) fn runs(&self) -> Result<&Agent, ErrorBody> {
        let runs = self.0.runs.as_ref();
        runs.ok_or_else(|| ErrorBody::agent_unavailable(self.id()))
    }

    /// Whether nothing answers for the agent: it is a guest, or what runs it stopped by itself.
    pub(crate) fn is_unavailable(&self) -> bool {
        self.0.runs.as_ref().is_none_or(Agent::is_unavailable)
    }

    /// Reads the record and the status at one moment.
    fn read<T>(&self, read: impl FnOnce(&Record, Option<&Status>) -> T) -> T {
        let record = self.0.record.lock().unwrap();
        let status = self.0.runs.as_ref().map(Agent::status);
        read(&record, status.as_ref())
    }

    /// The agent's record now.
    pub(crate) fn info(&self) -> ManagedAgent {
        self.read(Record::info)
    }

    /// The agent's record as it was at `status`.
    pub(crate) fn info_at(&self, status: &Status) -> ManagedAgent {
        self.0.record.lock().unwrap().info(Some(status))
    }

    /// The record as the `agents` topic gives it (DAPI-13).
    pub(crate) fn published(&self) -> ManagedAgent {
        self.read(Record::published)
    }

    /// The installed run, which a guest has none of, and the record with it.
    pub(crate) fn installed_record(&self) -> (Option<RunId>, ManagedAgent) {
        self.read(|record, status| (status.map(|status| status.run), record.info(status)))
    }

    /// The record, and whether an accepted stop of its run has not settled.
    pub(crate) fn stop_projection(&self) -> (ManagedAgent, bool) {
        self.read(|record, status| (record.info(status), record.pending_stop(status).is_some()))
    }

    /// The accepted stop of run `run` while it has not settled.
    pub(crate) fn pending_stop(&self, run: Option<RunId>) -> Option<Arc<StopTicket>> {
        self.read(|record, status| {
            let stop = record.pending_stop(status);
            stop.filter(|stop| Some(stop.run) == run).cloned()
        })
    }

    /// The record with the number of the incident it shows.
    pub(crate) fn prompt_result_facts(&self) -> (ManagedAgent, u64) {
        self.read(|record, status| {
            let incident = status.map_or_else(Incident::default, |status| status.incident);
            (record.info(status), incident.number)
        })
    }

    /// The full title supplied by the terminal, for the caller to project.
    pub(crate) fn title(&self) -> Option<String> {
        self.read(|_, status| status?.title.clone())
    }

    /// The exit of the installed run, once it ended.
    pub(crate) fn exit(&self) -> Option<ProcessExit> {
        self.read(|_, status| status?.exit.clone())
    }

    pub(crate) fn is_guest(&self) -> bool {
        self.0.record.lock().unwrap().agent.guest
    }

    /// The run that input sent now is for. A guest has none.
    pub(crate) fn run(&self) -> Option<RunId> {
        self.0.runs.as_ref().map(Agent::input_run)
    }

    /// The prompt the installed run could still owe, if it was the original start.
    pub(crate) fn start_prompt(&self) -> Option<u64> {
        let (run, number) = self.0.start_prompt?;
        (self.run() == Some(run)).then_some(number)
    }

    /// What the agent's runs need someone for, as it changes. It ends with the agent.
    pub(crate) fn incidents(&self) -> watch::Receiver<Incident> {
        self.0.incident.subscribe()
    }

    /// Waits until run `run` has ended or another takes its place. A guest has no run to wait for.
    pub(crate) async fn wait_for_exit(&self, run: RunId) {
        if let Some(runs) = &self.0.runs {
            runs.wait_for_exit(run).await;
        }
    }

    /// Counts a verified relay connection toward tool readiness for `run` until the returned guard
    /// is dropped. Returns `None` if `run` is no longer active.
    #[must_use = "the connection counts until this is dropped"]
    pub(crate) fn hold_tools_connection(&self, run: RunId) -> Option<ToolsConnection> {
        self.0.runs.as_ref()?.hold_tools_connection(run)
    }

    /// Waits for the lock that serializes adoption, stop, removal and resume.
    pub(crate) async fn lock_run_change(&self) -> tokio::sync::OwnedMutexGuard<()> {
        self.0.run_change.clone().lock_owned().await
    }

    /// Tells the `agents` topic the record as it gives it now (DAPI-13, DAPI-19), and whoever
    /// follows the agent's incidents.
    pub(crate) fn publish(&self) {
        self.publish_record(&self.0.record.lock().unwrap());
    }

    fn publish_record(&self, record: &Record) {
        if record.removed {
            return;
        }
        let status = self.0.runs.as_ref().map(Agent::mark_status_shown);
        if let Some(status) = &status {
            self.0.incident.send_if_modified(|incident| {
                std::mem::replace(incident, status.incident) != status.incident
            });
        }
        let _ = self.0.changes.send(AgentsUpdate::Updated {
            agent: Box::new(record.published(status.as_ref())),
        });
    }

    /// The agent is off the list and its record deleted: tells the `agents` topic, which hears
    /// nothing of it after this.
    pub(crate) fn removed(&self) {
        let mut record = self.0.record.lock().unwrap();
        record.removed = true;
        let _ = self.0.changes.send(AgentsUpdate::Removed {
            agent_id: self.0.id.clone(),
            machine_id: record.agent.machine_id.clone(),
        });
    }

    /// Records a committed name and tells the `agents` topic.
    pub(crate) fn rename(&self, name: String) -> ManagedAgent {
        let mut record = self.0.record.lock().unwrap();
        record.agent.name = name;
        self.publish_record(&record);
        let status = self.0.runs.as_ref().map(Agent::status);
        record.info(status.as_ref())
    }

    /// Records the committed YOLO setting for a resumed run.
    pub(crate) fn set_yolo(&self, yolo: bool) {
        self.0.record.lock().unwrap().agent.yolo = yolo;
    }

    /// A guest ended.
    pub(crate) fn mark_ended(&self) {
        self.0.record.lock().unwrap().agent.process = ProcessState::Ended;
    }

    /// LIFE-12: Accept at most one queued stop for the installed, live run, asked for by
    /// `stopper` (LIFE-15). A new stop is published at once (DAPI-19).
    pub(crate) fn accept_stop(
        &self,
        stopper: Stopper,
    ) -> Option<(Arc<StopTicket>, ManagedAgent, bool)> {
        let runs = self.0.runs.as_ref()?;
        let mut record = self.0.record.lock().unwrap();
        let status = runs.status();
        if status.process != ProcessState::Running || status.exit.is_some() {
            return None;
        }
        let info = record.info(Some(&status));
        if let Some(stop) = &record.stop
            && stop.run == status.run
        {
            return Some((stop.clone(), info, false));
        }
        // None where the run ended just now.
        let refusal = runs.refuse_input(status.run)?;
        let stop = Arc::new(StopTicket {
            run: status.run,
            stopper,
            refusal: Mutex::new(Some(refusal)),
            ended: OnceLock::new(),
            reply: watch::channel(None).0,
        });
        record.stop = Some(stop.clone());
        self.publish_record(&record);
        Some((stop, info, true))
    }

    /// LIFE-12: Clears the settled stop. A run that it did not end shows as running again.
    pub(crate) fn finish_stop(&self, stop: &Arc<StopTicket>) {
        let mut record = self.0.record.lock().unwrap();
        let current = record.stop.as_ref();
        if current.is_some_and(|current| Arc::ptr_eq(current, stop)) {
            record.stop = None;
            let runs = self.0.runs.as_ref();
            if runs.is_some_and(|runs| runs.status().process == ProcessState::Running) {
                self.publish_record(&record);
            }
        }
    }

    /// The record of the run `stop` is for as it ended by itself, before the stop was carried out
    /// (DAPI-21).
    pub(crate) fn ended_before(&self, stop: &StopTicket) -> Option<ManagedAgent> {
        stop.ended.get().cloned().or_else(|| {
            let (run, info) = self.installed_record();
            (run == Some(stop.run) && info.exit.is_some()).then_some(info)
        })
    }

    /// DAPI-21: A queued stop of run `run`, which ended, keeps the run's final record through a
    /// subsequent resume.
    pub(crate) fn keep_end(&self, run: RunId) {
        self.read(|record, status| {
            if let (Some(stop), Some(status)) = (&record.stop, status)
                && stop.run == run
                && status.run == run
                && status.exit.is_some()
            {
                stop.ended.get_or_init(|| record.info(Some(status)));
            }
        });
    }
}

impl Records {
    /// The listed agents, in number order.
    pub(crate) fn agents(&self) -> Vec<AgentHandle> {
        let mut agents: Vec<AgentHandle> = self.agents.lock().unwrap().values().cloned().collect();
        agents.sort_by_key(|agent| agent_number(agent.id()));
        agents
    }

    /// The listed agents' records, in number order.
    pub(crate) fn agent_infos(&self) -> Vec<ManagedAgent> {
        self.agents().iter().map(AgentHandle::info).collect()
    }

    /// The agent with ID `id`, if it is listed.
    pub(crate) fn agent(&self, id: &str) -> Option<AgentHandle> {
        self.agents.lock().unwrap().get(id).cloned()
    }

    /// Adds `agents` to the list, releases any reservation for `held_name` and runs `work` before
    /// unlocking the list. `work` must not read the list again, call a `Bus` method or acquire any
    /// of the calling module's locks (ARCH-5).
    pub(crate) fn list<T>(
        &self,
        agents: impl IntoIterator<Item = AgentHandle>,
        held_name: Option<&str>,
        work: impl FnOnce() -> T,
    ) -> T {
        let mut listed = self.agents.lock().unwrap();
        listed.extend(
            agents
                .into_iter()
                .map(|agent| (agent.id().to_owned(), agent)),
        );
        if let Some(name) = held_name {
            self.release_name(name);
        }
        work()
    }

    /// Removes agent `id` from the list. The caller announces the removal.
    pub(crate) fn unlist(&self, id: &str) -> Option<AgentHandle> {
        self.agents.lock().unwrap().remove(id)
    }

    /// Saves and announces the new name of Guest `id`. Returns the updated record and the previous
    /// name. Blocks.
    pub(crate) fn rename_guest(
        &self,
        id: &str,
        name: &str,
    ) -> Result<(ManagedAgent, String), ErrorBody> {
        // A rename holds the agent list lock while saving the new name. Another rename can block on
        // that lock before it reaches the store.
        blocking_in_place(|| {
            let agents = self.agents.lock().unwrap();
            let gone = || ErrorBody::new(Reason::NotFound, "The guest is no longer connected");
            let guest = agents.get(id).ok_or_else(gone)?;
            let previous = guest.info().name;
            if !self
                .store
                .guest_table()
                .rename_guest(id, name)
                .map_err(ErrorBody::internal)?
            {
                return Err(gone());
            }
            Ok((guest.rename(name.to_owned()), previous))
        })
    }

    /// An agent that `runs` runs, started by the CLI rule named `rule` and, where its installed run
    /// was started with a prompt, with message `start_prompt`.
    pub(crate) fn managed(
        &self,
        runs: Agent,
        agent: ManagedAgent,
        rule: Option<String>,
        start_prompt: Option<u64>,
    ) -> AgentHandle {
        let start_prompt = start_prompt.map(|number| (runs.input_run(), number));
        AgentHandle::new(Some(runs), agent, rule, start_prompt, self.changes.clone())
    }

    /// A guest. Nothing of Facade Framework's runs it: what is asked of its terminal is refused.
    pub(crate) fn guest(&self, agent: ManagedAgent) -> AgentHandle {
        AgentHandle::new(None, agent, None, None, self.changes.clone())
    }

    /// Records used by tests that project agent state without starting actors or CLIs.
    #[cfg(test)]
    pub(crate) fn for_record(&self, agent: ManagedAgent, rule: String) -> AgentHandle {
        AgentHandle::new(None, agent, Some(rule), None, self.changes.clone())
    }

    /// Subscribes to changes to the local agent list.
    pub(crate) fn subscribe(&self) -> broadcast::Receiver<AgentsUpdate> {
        self.changes.subscribe()
    }

    pub(crate) fn active_count(&self) -> usize {
        self.agents()
            .iter()
            .filter(|agent| {
                let info = agent.info();
                !info.guest && info.process == ProcessState::Running
            })
            .count()
    }

    pub(crate) fn caller_name(&self, caller: &Caller) -> Option<String> {
        let Caller::Agent { agent, .. } = caller else {
            return None;
        };
        (agent.machine_id == self.machine_id)
            .then(|| self.agent(&agent.agent_id))
            .flatten()
            .map(|handle| handle.info().name)
    }

    /// The ID of a new agent, such as `a7`: commits the next number on a blocking worker. A start
    /// that fails later still uses its number up, so no ID is ever given twice.
    pub(crate) async fn next_id(&self) -> Result<String, ErrorBody> {
        let numbers = self.store.number_table();
        let number = tokio::task::spawn_blocking(move || numbers.allocate_number())
            .await
            .map_err(|err| ErrorBody::new(Reason::Internal, err.to_string()))?
            .map_err(|err| ErrorBody::new(Reason::Internal, format!("{err:#}")))?;
        Ok(format!("a{number}"))
    }

    /// Reserves a default name (LIFE-9). Checks local reservations, the names of running local
    /// agents and `remote_names`. Holds the agent list lock from the start of the check until the
    /// name is reserved. Reuses a name only when all names are taken.
    pub(crate) fn reserve_name(
        &self,
        remote_names: Vec<String>,
        names: Option<&[String]>,
    ) -> String {
        let agents = self.agents.lock().unwrap();
        let mut taken = remote_names;
        taken.extend(agents.values().filter_map(|agent| {
            let info = agent.info();
            (info.process == ProcessState::Running).then_some(info.name)
        }));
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
pub(crate) fn trimmed(name: &str) -> &str {
    name.trim_matches(facade_base::model::space::is_space)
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

    use super::*;
    use crate::records::Store;
    use crate::test_support::{MACHINE, assert_lets_other_tasks_run};

    /// Even with one worker, the runtime can run another task while a request to rename a Guest
    /// waits for the agent list lock.
    #[test]
    fn a_guest_rename_that_waits_for_the_list_lets_other_tasks_run() {
        let records = Arc::new(Records::new(MACHINE.into(), Store::in_memory()));
        let renaming = records.clone();
        assert_lets_other_tasks_run(records.agents.lock().unwrap(), move || {
            renaming.rename_guest("a1", "Ada").unwrap_err();
        });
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
        let template = crate::records::catalog::catalog().settings_template();
        let settings = facade_base::settings::parse(&template, "facade.json").expect("it reads");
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
