//! Process snapshots for the real-agent performance suites.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::Path;

use anyhow::Context;
use facade_base::process::ProcessIdentity;
use facade_base::unix_process::{Presence, birth, presence};

use super::{Machine, Map, Value, json, now_ns};

#[cfg(target_os = "linux")]
pub(super) mod linux;
#[cfg(target_os = "macos")]
pub(super) mod macos;
#[cfg(windows)]
pub(super) mod windows;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(windows)]
use windows as platform;

const DAEMON: usize = 0;
const KEEPER: usize = 1;
const RELAYS: usize = 2;
const CONSOLES: usize = 3;
const OTHER: usize = 4;
const SERVICES: [&str; 5] = ["daemon", "keeper", "relays", "consoles", "other"];
// macOS can return cached host CPU counters for one second.
const HOST_CPU_WINDOW_NS: u64 = 1_500_000_000;

#[derive(Clone, Copy, Debug, Default)]
enum Role {
    #[default]
    Ordinary,
    Relay,
    Console,
}

impl Role {
    fn from_name(name: &[u8]) -> Self {
        if name.eq_ignore_ascii_case(b"facade-mcp") || name.eq_ignore_ascii_case(b"facade-mcp.exe")
        {
            Self::Relay
        } else if cfg!(windows) && name.eq_ignore_ascii_case(b"OpenConsole.exe") {
            Self::Console
        } else {
            Self::Ordinary
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Process {
    parent: i32,
    started: Option<u64>,
    role: Role,
    memory_mb: Option<f64>,
    cpu_seconds: Option<f64>,
    commit_mb: Option<f64>,
    threads: Option<usize>,
}

type Processes = HashMap<i32, Process>;

struct Snapshot {
    at_ns: u64,
    host: Machine,
    logical_cpus: Option<u32>,
    paging: Map<String, Value>,
    processes: Processes,
}

/// The roots a run expects, including any it could not resolve. Register each service and agent
/// once before collecting resources. A PID shared by two registrations belongs to neither group.
pub struct ProcessRoots {
    names: Vec<String>,
    by_cli: HashMap<String, usize>,
    by_pid: HashMap<i32, Option<RegisteredRoot>>,
    errors: Vec<Vec<String>>,
}

struct RegisteredRoot {
    group: usize,
    started: Option<u64>,
}

impl Default for ProcessRoots {
    fn default() -> Self {
        Self {
            names: SERVICES.map(str::to_owned).to_vec(),
            by_cli: HashMap::new(),
            by_pid: HashMap::new(),
            errors: vec![Vec::new(); SERVICES.len()],
        }
    }
}

impl ProcessRoots {
    /// Register the exact process identities recorded by the isolated home's two services.
    pub fn services(home: &Path) -> Self {
        let mut roots = Self::default();
        roots.register_identity(DAEMON, service_identity(home, "daemon"));
        roots.register_identity(KEEPER, service_identity(home, "keeper"));
        roots
    }

    pub fn daemon(&mut self, pid: Result<i32, String>) {
        self.register_identity(DAEMON, pid.and_then(read_identity));
    }

    pub fn keeper(&mut self, pid: Result<i32, String>) {
        self.register_identity(KEEPER, pid.and_then(read_identity));
    }

    pub fn agent(&mut self, cli: &str, pid: Result<i32, String>) {
        let group = self.cli_group(cli);
        self.register_identity(group, pid.and_then(read_identity));
    }

    /// Verify a daemon-recorded CLI identity before collecting any resources for it.
    pub fn agent_identity(&mut self, cli: &str, identity: Result<ProcessIdentity, String>) {
        let group = self.cli_group(cli);
        self.register_identity(group, identity.and_then(verify_agent_identity));
    }

    fn cli_group(&mut self, cli: &str) -> usize {
        *self.by_cli.entry(cli.to_owned()).or_insert_with(|| {
            self.names.push(format!("cli_{cli}"));
            self.errors.push(Vec::new());
            self.names.len() - 1
        })
    }

    fn register_identity(&mut self, group: usize, identity: Result<ProcessIdentity, String>) {
        self.register(
            group,
            identity.and_then(|identity| {
                let pid = i32::try_from(identity.pid)
                    .map_err(|_| format!("invalid PID {}", identity.pid))?;
                let started = parse_birth(&identity.birth)
                    .ok_or_else(|| format!("invalid birth value for PID {pid}"))?;
                Ok((pid, Some(started)))
            }),
        );
    }

    fn register(&mut self, group: usize, root: Result<(i32, Option<u64>), String>) {
        use std::collections::hash_map::Entry;
        let (pid, started) = match root {
            Ok((pid, started)) if pid > 0 => (pid, started),
            Ok((pid, _)) => {
                self.errors[group].push(format!("invalid PID {pid}"));
                return;
            }
            Err(reason) => {
                self.errors[group].push(reason);
                return;
            }
        };
        match self.by_pid.entry(pid) {
            Entry::Vacant(slot) => {
                slot.insert(Some(RegisteredRoot { group, started }));
            }
            Entry::Occupied(mut slot) => {
                let reason = format!("PID {pid} is shared by multiple registered roots");
                if let Some(previous) = slot.get_mut().take() {
                    self.errors[previous.group].push(reason.clone());
                }
                self.errors[group].push(reason);
            }
        }
    }

    fn known(daemon: Option<i32>, keeper: Option<i32>, agents: &[(String, i32)]) -> Self {
        let mut roots = Self::default();
        for (cli, pid) in agents {
            let group = roots.cli_group(cli);
            roots.register(group, Ok((*pid, None)));
        }
        if let Some(pid) = daemon {
            roots.register(DAEMON, Ok((pid, None)));
        }
        if let Some(pid) = keeper {
            roots.register(KEEPER, Ok((pid, None)));
        }
        roots
    }
}

/// Read the identity the daemon recorded at launch in the isolated home's database.
/// Relay runs can limit the lookup to their own agent names.
pub fn registered_agent_identity(
    db: &rusqlite::Connection,
    agent_id: &str,
    run_prefix: Option<&str>,
) -> anyhow::Result<ProcessIdentity> {
    let mut find = db.prepare_cached(
        "SELECT pid, run_auth_birth, exit_at FROM agents WHERE agent_id = ?1\n         AND (?2 IS NULL OR substr(name, 1, length(?2) + 1) = ?2 || '-')",
    )?;
    let (pid, birth, exit): (u32, Option<String>, Option<String>) = find
        .query_row(rusqlite::params![agent_id, run_prefix], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .context("read the agent's recorded process")?;
    anyhow::ensure!(exit.is_none(), "agent has exited");
    let birth = birth
        .filter(|birth| !birth.is_empty())
        .context("agent has no recorded birth")?;
    Ok(ProcessIdentity { pid, birth })
}

/// The identity in a test service's lock, verified against the running process.
pub fn service_identity(home: &Path, service: &str) -> Result<ProcessIdentity, String> {
    let text = std::fs::read_to_string(home.join(format!("framework/{service}.lock")))
        .map_err(|error| format!("could not read {service} lock: {error}"))?;
    let identity: ProcessIdentity = serde_json::from_str(&text)
        .map_err(|error| format!("could not parse {service} lock: {error}"))?;
    if identity.pid == 0 || i32::try_from(identity.pid).is_err() {
        return Err(format!("{service} lock has no valid PID"));
    }
    match presence(&identity).map_err(|error| format!("could not check {service} PID: {error}"))? {
        Presence::Running => Ok(identity),
        Presence::Ended => Err(format!("{service} has exited")),
        Presence::Inconclusive => Err(format!("could not verify {service} PID")),
    }
}

fn read_identity(pid: i32) -> Result<ProcessIdentity, String> {
    let pid = u32::try_from(pid)
        .ok()
        .filter(|&pid| pid > 0)
        .ok_or_else(|| format!("invalid PID {pid}"))?;
    let birth = birth(pid)
        .map_err(|error| format!("could not read birth of PID {pid}: {error}"))?
        .ok_or_else(|| format!("PID {pid} has exited"))?;
    Ok(ProcessIdentity { pid, birth })
}

fn verify_agent_identity(identity: ProcessIdentity) -> Result<ProcessIdentity, String> {
    let pid = i32::try_from(identity.pid).map_err(|_| format!("invalid PID {}", identity.pid))?;
    if read_identity(pid)?.birth != identity.birth {
        return Err(format!("recorded PID {pid} was reused before sampling"));
    }
    Ok(identity)
}

fn parse_birth(birth: &str) -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let (seconds, micros) = birth.split_once('.')?;
        if micros.len() != 6 {
            return None;
        }
        seconds
            .parse::<u64>()
            .ok()?
            .checked_mul(1_000_000)?
            .checked_add(micros.parse::<u64>().ok()?)
    }
    #[cfg(not(target_os = "macos"))]
    birth.parse().ok()
}

/// One sampler per machine and run. Keep the same instance across load and idle to preserve the
/// interval for CPU. The PIDs must come from that run's isolated home on that machine (ENG-23).
#[derive(Default)]
pub struct ProcessSampler {
    previous: Option<Snapshot>,
    roots: HashMap<i32, u64>,
    host_cpu: VecDeque<(u64, Machine)>,
    include_processes: bool,
}

impl ProcessSampler {
    /// Include the owned processes and their counters in the same snapshot as the group totals.
    pub fn with_processes() -> Self {
        Self {
            include_processes: true,
            ..Self::default()
        }
    }

    /// Returns the monotonic start time of the sample and its resource fields. The first sample
    /// establishes the CPU baseline. An unreadable process table returns an error and resets it.
    /// Named groups with failed reads report null for the affected metric. `other` includes the
    /// readable processes and reports its coverage alongside the totals.
    pub fn sample(
        &mut self,
        daemon: Option<i32>,
        keeper: Option<i32>,
        agents: &[(String, i32)],
    ) -> io::Result<(u64, Map<String, Value>)> {
        self.sample_registered(&ProcessRoots::known(daemon, keeper, agents))
    }

    /// Samples the complete list of expected roots and keeps registration failures in its groups.
    pub fn sample_registered(
        &mut self,
        expected: &ProcessRoots,
    ) -> io::Result<(u64, Map<String, Value>)> {
        let at_ns = now_ns();
        #[cfg(target_os = "macos")]
        let (host, paging) = platform::host();
        #[cfg(not(target_os = "macos"))]
        let (host, paging) = (super::machine(), super::paging());
        let processes = platform::snapshot().and_then(|processes| {
            if processes
                .get(&(std::process::id() as i32))
                .is_some_and(|process| process.started.is_some() && process.cpu_seconds.is_some())
            {
                Ok(processes)
            } else {
                Err(io::Error::other(
                    "could not read the sampler's own process table entry",
                ))
            }
        });
        let processes = match processes {
            Ok(processes) => processes,
            Err(error) => {
                self.previous = None;
                self.host_cpu.clear();
                return Err(error);
            }
        };
        let current = Snapshot {
            at_ns,
            host,
            logical_cpus: logical_cpus(),
            paging,
            processes,
        };
        Ok((at_ns, self.record_registered(current, expected)))
    }

    #[cfg(test)]
    fn record(
        &mut self,
        current: Snapshot,
        daemon: Option<i32>,
        keeper: Option<i32>,
        agents: &[(String, i32)],
    ) -> Map<String, Value> {
        self.record_registered(current, &ProcessRoots::known(daemon, keeper, agents))
    }

    fn record_registered(
        &mut self,
        current: Snapshot,
        expected: &ProcessRoots,
    ) -> Map<String, Value> {
        let mut errors = expected.errors.clone();
        let mut roots = HashMap::with_capacity(expected.by_pid.len());
        self.roots
            .retain(|pid, _| expected.by_pid.get(pid).is_some_and(Option::is_some));
        for (&pid, registered) in &expected.by_pid {
            let Some(registered) = registered else {
                continue;
            };
            let group = registered.group;
            let Some(process) = current.processes.get(&pid) else {
                errors[group].push(format!("registered PID {pid} is absent"));
                continue;
            };
            let Some(started) = process.started else {
                errors[group].push(format!("could not read birth of registered PID {pid}"));
                continue;
            };
            let expected_start = registered
                .started
                .unwrap_or_else(|| *self.roots.entry(pid).or_insert(started));
            if expected_start != started {
                errors[group].push(format!("registered PID {pid} was reused"));
                continue;
            }
            roots.insert(pid, group);
        }
        let mut groups: Vec<Totals> = errors
            .iter()
            .map(|failures| Totals {
                missing_roots: failures.len(),
                ..Totals::default()
            })
            .collect();
        let owners = process_owners(&current.processes, &roots);
        let mut by_agent: HashMap<i32, Totals> = HashMap::new();
        for (pid, process) in &current.processes {
            let (group, root) = owners.get(pid).copied().unwrap_or((OTHER, 0));
            groups[group].add_memory(process);
            if let Some(before) = &self.previous {
                groups[group].add_cpu(process, before.processes.get(pid), *pid == root);
            }
            if group >= SERVICES.len() {
                by_agent.entry(root).or_default().add_memory(process);
            }
        }

        let mut parts = host_parts(&current, self.previous.as_ref());
        if let Some((host_cpu, seconds)) = self.host_cpu_percent(current.at_ns, current.host) {
            parts.insert("host_cpu_window_s".into(), json!(seconds));
            parts.insert("host_cpu_percent".into(), json!(host_cpu.as_ref().ok()));
            if let Err(reason) = host_cpu {
                parts.insert("host_cpu_error".into(), json!(reason));
            }
        }
        let interval = self.previous.as_ref().and_then(|before| {
            let seconds = current.at_ns.checked_sub(before.at_ns)? as f64 / 1e9;
            (seconds > 0.0).then_some(Interval {
                seconds,
                logical_cpus: current.logical_cpus,
            })
        });
        if self.include_processes {
            let mut pids: Vec<_> = owners.keys().copied().collect();
            pids.sort_unstable();
            let rows: Vec<_> = pids
                .into_iter()
                .filter_map(|pid| {
                    let (group, root) = owners[&pid];
                    let process = &current.processes[&pid];
                    let started = process.started?;
                    let role = match group {
                        DAEMON => "daemon",
                        KEEPER => "keeper",
                        RELAYS => "facade-mcp",
                        CONSOLES => "console",
                        _ if root == pid => "cli",
                        _ => "child",
                    };
                    #[cfg(target_os = "macos")]
                    let birth = format!("{}.{:06}", started / 1_000_000, started % 1_000_000);
                    #[cfg(not(target_os = "macos"))]
                    let birth = started.to_string();
                    let cpu_cores = self.previous.as_ref().and_then(|before| {
                        let previous = before.processes.get(&pid)?;
                        let delta = process.cpu_seconds? - previous.cpu_seconds?;
                        (previous.started == Some(started) && delta >= 0.0)
                            .then_some(delta / interval?.seconds)
                    });
                    Some(json!({
                        "pid": pid, "birth": birth, "root_pid": root, "role": role,
                        "memory_mb": process.memory_mb, "cpu_cores": cpu_cores,
                    }))
                })
                .collect();
            parts.insert("owned_processes".into(), json!(rows));
        }
        for (index, (name, group)) in expected.names.iter().zip(&groups).enumerate() {
            if index != CONSOLES || cfg!(windows) {
                group.write(&mut parts, name, interval, index == OTHER);
                if !errors[index].is_empty() {
                    parts.insert(format!("{name}_root_errors"), json!(&errors[index]));
                }
            }
        }
        let facade = groups[DAEMON]
            .combine(groups[KEEPER])
            .combine(groups[RELAYS]);
        facade.write(&mut parts, "facade", interval, false);
        if facade.missing_roots > 0 {
            let reasons: Vec<_> = [DAEMON, KEEPER, RELAYS]
                .into_iter()
                .flat_map(|group| &errors[group])
                .collect();
            parts.insert("facade_root_errors".into(), json!(reasons));
        }
        let agents_total = groups[SERVICES.len()..]
            .iter()
            .copied()
            .fold(Totals::default(), Totals::combine);
        parts.insert("agents_mb".into(), json!(agents_total.memory(false)));
        let mut memory_by_cli = vec![Vec::new(); expected.names.len()];
        for (pid, totals) in by_agent {
            if let Some(mb) = totals.memory(false) {
                memory_by_cli[roots[&pid]].push(mb);
            }
        }
        for (cli, &group) in &expected.by_cli {
            let values = &mut memory_by_cli[group];
            values.sort_by(f64::total_cmp);
            let median = groups[group]
                .memory(false)
                .and_then(|_| super::nearest_rank(values, 0.5));
            parts.insert(format!("agent_{cli}_mb"), json!(median));
        }
        for (&pid, &group) in &roots {
            if group == DAEMON || group == KEEPER {
                let name = &expected.names[group];
                let process = &current.processes[&pid];
                let threads = process
                    .threads
                    .unwrap_or_else(|| super::platform::threads(pid));
                parts.insert(format!("{name}_threads"), json!(threads));
                parts.insert(
                    format!("{name}_handles"),
                    json!(super::platform::handles(pid)),
                );
                parts.insert(format!("{name}_cpu_s"), json!(process.cpu_seconds));
            }
        }
        self.previous = Some(current);
        parts
    }

    fn host_cpu_percent(
        &mut self,
        at_ns: u64,
        current: Machine,
    ) -> Option<(Result<f64, super::Cow<'static, str>>, f64)> {
        let cutoff = at_ns.saturating_sub(HOST_CPU_WINDOW_NS);
        while self.host_cpu.get(1).is_some_and(|(at, _)| *at <= cutoff) {
            self.host_cpu.pop_front();
        }
        let result = self.host_cpu.front().and_then(|(at, before)| {
            let span = at_ns - at;
            (span >= HOST_CPU_WINDOW_NS)
                .then(|| (current.checked_cpu_percent_since(before), span as f64 / 1e9))
        });
        if current.cpu_total_s.is_finite() && current.cpu_busy_s.is_finite() {
            self.host_cpu.push_back((at_ns, current));
        }
        result
    }
}

/// Visit each subtree once. Explicit roots take precedence over inherited ownership, so the CLI
/// roots under the keeper and a console's children do not get counted twice.
fn process_owners(
    processes: &Processes,
    roots: &HashMap<i32, usize>,
) -> HashMap<i32, (usize, i32)> {
    let mut children: HashMap<i32, Vec<i32>> = HashMap::new();
    for (&pid, process) in processes {
        if pid == process.parent || roots.contains_key(&pid) {
            continue;
        }
        if let Some(parent) = processes.get(&process.parent)
            && !matches!((parent.started, process.started), (Some(a), Some(b)) if a > b)
        {
            children.entry(process.parent).or_default().push(pid);
        }
    }
    let mut owners = HashMap::new();
    let mut visit: Vec<_> = roots.keys().map(|&pid| (pid, pid)).collect();
    while let Some((pid, root_pid)) = visit.pop() {
        let root = roots[&root_pid];
        let process = &processes[&pid];
        let group = roots
            .get(&pid)
            .copied()
            .unwrap_or_else(|| match process.role {
                Role::Relay => RELAYS,
                Role::Console => CONSOLES,
                Role::Ordinary if root >= SERVICES.len() => root,
                Role::Ordinary => OTHER,
            });
        owners.insert(pid, (group, root_pid));
        if let Some(below) = children.get(&pid) {
            visit.extend(below.iter().map(|&child| (child, root_pid)));
        }
    }
    owners
}

#[derive(Clone, Copy, Default)]
struct Totals {
    processes: usize,
    missing_roots: usize,
    memory_processes: usize,
    memory_mb: f64,
    cpu_processes: usize,
    cpu_unreadable: usize,
    cpu_seconds: f64,
    commit_processes: usize,
    commit_mb: f64,
}

#[derive(Clone, Copy)]
struct Interval {
    seconds: f64,
    logical_cpus: Option<u32>,
}

impl Totals {
    fn add_memory(&mut self, process: &Process) {
        self.processes += 1;
        if let Some(mb) = process.memory_mb {
            self.memory_processes += 1;
            self.memory_mb += mb;
        }
        if let Some(mb) = process.commit_mb {
            self.commit_processes += 1;
            self.commit_mb += mb;
        }
    }

    fn add_cpu(&mut self, process: &Process, before: Option<&Process>, registered_root: bool) {
        let (Some(started), Some(cpu)) = (process.started, process.cpu_seconds) else {
            self.cpu_unreadable += 1;
            return;
        };
        let Some(before) = before else {
            self.cpu_unreadable += usize::from(registered_root);
            return;
        };
        match (before.started, before.cpu_seconds) {
            (Some(same), Some(previous)) if same == started && cpu >= previous => {
                self.cpu_processes += 1;
                self.cpu_seconds += cpu - previous;
            }
            (Some(other), _) if other != started && !registered_root => {}
            _ => self.cpu_unreadable += 1,
        }
    }

    fn combine(self, other: Self) -> Self {
        Self {
            processes: self.processes + other.processes,
            missing_roots: self.missing_roots + other.missing_roots,
            memory_processes: self.memory_processes + other.memory_processes,
            memory_mb: self.memory_mb + other.memory_mb,
            cpu_processes: self.cpu_processes + other.cpu_processes,
            cpu_unreadable: self.cpu_unreadable + other.cpu_unreadable,
            cpu_seconds: self.cpu_seconds + other.cpu_seconds,
            commit_processes: self.commit_processes + other.commit_processes,
            commit_mb: self.commit_mb + other.commit_mb,
        }
    }

    fn write(
        self,
        parts: &mut Map<String, Value>,
        prefix: &str,
        window: Option<Interval>,
        partial: bool,
    ) {
        let mut field = |key: &str, value: Value| parts.insert(format!("{prefix}_{key}"), value);
        field("processes", json!(self.processes));
        if self.missing_roots > 0 {
            field("missing_roots", json!(self.missing_roots));
        }
        if partial || self.memory_processes != self.processes {
            field("memory_processes", json!(self.memory_processes));
        }
        field("mb", json!(self.memory(partial)));
        if cfg!(windows) {
            field(
                "commit_mb",
                json!(
                    self.readable(self.commit_processes, partial)
                        .then_some(self.commit_mb)
                ),
            );
        }
        if let Some(window) = window {
            if partial || self.cpu_processes != self.processes {
                field("cpu_processes", json!(self.cpu_processes));
            }
            // CPU needs both ends of the window. A new PID starts its own baseline and an exited
            // PID does not subtract its lifetime from the group.
            let usable = self.missing_roots == 0
                && (self.processes == 0
                    || (self.cpu_processes > 0 && (partial || self.cpu_unreadable == 0)));
            let cpu = usable.then(|| 100.0 * self.cpu_seconds / window.seconds);
            field("cpu_percent", json!(cpu));
            field(
                "cpu_host_percent",
                json!(
                    cpu.zip(window.logical_cpus)
                        .map(|(cpu, count)| cpu / f64::from(count))
                ),
            );
        }
    }

    fn memory(self, partial: bool) -> Option<f64> {
        self.readable(self.memory_processes, partial)
            .then_some(self.memory_mb)
    }

    fn readable(self, n: usize, partial: bool) -> bool {
        self.missing_roots == 0 && (n == self.processes || (partial && n > 0))
    }
}

fn host_parts(current: &Snapshot, previous: Option<&Snapshot>) -> Map<String, Value> {
    let mut parts = Map::new();
    let host = &current.host;
    parts.insert(
        "host_mem_used_mb".into(),
        json!((host.mem_total_mb > 0.0).then_some(host.mem_used_mb)),
    );
    parts.insert(
        "host_mem_total_mb".into(),
        json!((host.mem_total_mb > 0.0).then_some(host.mem_total_mb)),
    );
    parts.insert("host_logical_cpus".into(), json!(current.logical_cpus));
    for (key, value) in &current.paging {
        if key.ends_with("_mb") {
            parts.insert(key.clone(), value.clone());
        } else if let Some(before) = previous
            && let (Some(a), Some(b)) = (
                value.as_f64(),
                before.paging.get(key).and_then(Value::as_f64),
            )
            && current.at_ns > before.at_ns
            && a >= b
        {
            let seconds = (current.at_ns - before.at_ns) as f64 / 1e9;
            parts.insert(format!("{key}_per_s"), json!((a - b) / seconds));
        }
    }
    parts
}

fn logical_cpus() -> Option<u32> {
    #[cfg(unix)]
    // SAFETY: sysconf reads the number of online logical processors.
    let count = u32::try_from(unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) }).ok()?;
    #[cfg(windows)]
    // SAFETY: the special group value asks for the count across all active processor groups.
    let count = unsafe {
        use windows_sys::Win32::System::Threading::{
            ALL_PROCESSOR_GROUPS, GetActiveProcessorCount,
        };
        GetActiveProcessorCount(ALL_PROCESSOR_GROUPS)
    };
    (count > 0).then_some(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(pid: u32, started: u64) -> ProcessIdentity {
        let birth = if cfg!(target_os = "macos") {
            format!("{}.{:06}", started / 1_000_000, started % 1_000_000)
        } else {
            started.to_string()
        };
        ProcessIdentity { pid, birth }
    }

    fn fixture_agent(roots: &mut ProcessRoots, cli: &str, pid: u32, started: u64) {
        let group = roots.cli_group(cli);
        roots.register_identity(group, Ok(identity(pid, started)));
    }

    fn process(parent: i32, started: u64, cpu: f64, mb: f64) -> Process {
        Process {
            parent,
            started: Some(started),
            memory_mb: Some(mb),
            cpu_seconds: Some(cpu),
            ..Process::default()
        }
    }

    fn snapshot(second: u64, processes: impl IntoIterator<Item = (i32, Process)>) -> Snapshot {
        Snapshot {
            at_ns: second * 1_000_000_000,
            host: Machine {
                cpu_total_s: second as f64 * 4.0,
                cpu_busy_s: second as f64,
                ..Machine::default()
            },
            logical_cpus: Some(4),
            paging: Map::new(),
            processes: processes.into_iter().collect(),
        }
    }

    #[test]
    fn cpu_deltas_survive_exits_and_ignore_reused_pids() {
        let mut sampler = ProcessSampler::default();
        let agents = [("example".to_owned(), 10)];
        let relay = Process {
            role: Role::Relay,
            ..process(10, 2, 52.0, 3.0)
        };
        let first = sampler.record(
            snapshot(
                1,
                [
                    (10, process(1, 1, 4.0, 6.0)),
                    (11, process(10, 2, 80.0, 4.0)),
                    (12, relay),
                ],
            ),
            None,
            None,
            &agents,
        );
        assert_eq!(first["cli_example_mb"], 10.0);
        assert_eq!(first["facade_mb"], 3.0);
        assert!(!first.contains_key("cli_example_cpu_percent"));

        let second = sampler.record(
            snapshot(
                2,
                [
                    (10, process(1, 1, 4.5, 7.0)),
                    (12, process(10, 3, 20.0, 4.0)),
                ],
            ),
            None,
            None,
            &agents,
        );
        assert_eq!(second["cli_example_cpu_percent"], 50.0);
        assert_eq!(second["cli_example_cpu_host_percent"], 12.5);
        assert!(!second.contains_key("host_cpu_percent"));
        assert_eq!(second["cli_example_cpu_processes"], 1);
        assert_eq!(second["cli_example_mb"], 11.0);

        let reused_root = sampler.record(
            snapshot(3, [(10, process(1, 4, 1.0, 9.0))]),
            None,
            None,
            &agents,
        );
        assert_eq!(reused_root["cli_example_missing_roots"], 1);
        assert!(reused_root["cli_example_mb"].is_null());
        assert_eq!(reused_root["other_mb"], 9.0);
    }

    #[test]
    fn unreadable_resources_do_not_become_idle_processes() {
        let mut sampler = ProcessSampler::default();
        let agents = [("example".to_owned(), 10)];
        let root = process(1, 1, 0.0, 6.0);
        let unreadable = Process {
            memory_mb: None,
            cpu_seconds: None,
            ..root
        };
        sampler.record(snapshot(1, [(10, root)]), None, None, &agents);
        let sample = sampler.record(snapshot(2, [(10, unreadable)]), None, None, &agents);
        assert!(sample["cli_example_mb"].is_null());
        assert!(sample["cli_example_cpu_percent"].is_null());
        assert_eq!(sample["cli_example_processes"], 1);
        assert_eq!(sample["cli_example_memory_processes"], 0);
        assert_eq!(sample["cli_example_cpu_processes"], 0);
    }

    #[test]
    fn host_cpu_uses_the_newest_look_at_least_a_window_behind() {
        let mut sampler = ProcessSampler::default();
        let mut look = |at_ns, busy, total| {
            sampler.host_cpu_percent(
                at_ns,
                Machine {
                    cpu_busy_s: busy,
                    cpu_total_s: total,
                    ..Machine::default()
                },
            )
        };
        assert_eq!(look(1_000_000_000, 20.0, 40.0), None);
        assert_eq!(look(1_600_000_000, 21.0, 44.0), None);
        assert_eq!(look(2_000_000_000, 21.0, 44.0), None);
        assert_eq!(look(2_500_000_000, 22.0, 48.0), Some((Ok(25.0), 1.5)));
        assert_eq!(look(3_100_000_000, 23.0, 60.0), Some((Ok(12.5), 1.5)));
    }

    #[test]
    fn linux_iowait_backwards_keeps_the_host_window_out_of_the_distribution() {
        let mut sampler = ProcessSampler::default();
        let mut first = snapshot(1, []);
        first.host.proc_stat_cpu = super::super::proc_stat_cpu("cpu 100 0 0 100 40 0 0 0 0 0\n");
        let mut second = snapshot(3, []);
        second.host.proc_stat_cpu = super::super::proc_stat_cpu("cpu 160 0 0 100 20 0 0 0 0 0\n");
        assert!(second.host.cpu_percent_since(&first.host).is_nan());

        sampler.record(first, None, None, &[]);
        let bad = sampler.record(second, None, None, &[]);
        assert!(bad["host_cpu_percent"].is_null());
        assert_eq!(bad["host_cpu_error"], "iowait counter decreased");
        assert_eq!(bad["host_cpu_window_s"], 2.0);

        let mut third = snapshot(5, []);
        third.host.proc_stat_cpu = super::super::proc_stat_cpu("cpu 190 0 0 120 30 0 0 0 0 0\n");
        let good = sampler.record(third, None, None, &[]);
        assert_eq!(good["host_cpu_percent"], 50.0);
    }

    #[test]
    fn missing_registered_root_skips_its_group_and_reports_coverage() {
        let mut sampler = ProcessSampler::default();
        let agents = [("example".to_owned(), 10), ("example".to_owned(), 11)];
        let two = |time| {
            [
                (10, process(1, 1, time, 6.0)),
                (11, process(1, 2, time, 14.0)),
            ]
        };
        let snapshots = [
            snapshot(1, two(1.0)),
            snapshot(2, [(10, process(1, 1, 1.5, 6.0))]),
            snapshot(3, two(2.0)),
            snapshot(4, two(2.5)),
        ];
        let samples: Vec<_> = snapshots
            .into_iter()
            .enumerate()
            .map(|(index, snapshot)| {
                let mut sample = super::super::Sample::new("test", "load", 1, index as u32);
                sample.parts = sampler.record(snapshot, None, None, &agents);
                sample
            })
            .collect();

        let missing = &samples[1].parts;
        assert_eq!(missing["cli_example_missing_roots"], 1);
        for key in [
            "cli_example_mb",
            "agent_example_mb",
            "agents_mb",
            "cli_example_cpu_percent",
            "cli_example_cpu_host_percent",
        ] {
            assert!(
                missing[key].is_null(),
                "{key} was included despite a missing root"
            );
        }
        assert!(samples[2].parts["cli_example_cpu_percent"].is_null());
        let summary = super::super::summarize(&samples);
        let parts = &summary["cells"][0]["parts"];
        assert_eq!(parts["cli_example_mb"]["coverage"]["complete"], 3);
        assert_eq!(parts["cli_example_mb"]["coverage"]["attempted"], 4);
        assert_eq!(parts["cli_example_mb"]["median"], 20.0);
        assert_eq!(parts["cli_example_cpu_percent"]["coverage"]["complete"], 1);
        assert_eq!(parts["cli_example_cpu_percent"]["coverage"]["attempted"], 3);
        assert_eq!(parts["cli_example_cpu_percent"]["p95"], 100.0);
    }

    #[test]
    fn registration_failures_and_duplicate_pids_invalidate_their_groups() {
        let mut expected = ProcessRoots::default();
        expected.daemon(Err("could not read daemon lock".into()));
        expected.register_identity(KEEPER, Ok(identity(12, 1)));
        fixture_agent(&mut expected, "first", 10, 1);
        expected.agent("first", Err("agent a2: has exited".into()));
        fixture_agent(&mut expected, "second", 12, 1);
        fixture_agent(&mut expected, "third", 20, 1);
        let mut sampler = ProcessSampler::default();
        let look = |second| {
            snapshot(
                second,
                [
                    (10, process(1, 1, second as f64 / 5.0, 4.0)),
                    (12, process(1, 1, second as f64 / 5.0, 8.0)),
                    (20, process(1, 1, second as f64 / 5.0, 6.0)),
                ],
            )
        };
        sampler.record_registered(look(1), &expected);
        let parts = sampler.record_registered(look(2), &expected);
        for prefix in ["daemon", "keeper", "facade", "cli_first", "cli_second"] {
            assert!(parts[format!("{prefix}_mb").as_str()].is_null());
            assert!(parts[format!("{prefix}_cpu_percent").as_str()].is_null());
        }
        assert_eq!(parts["daemon_root_errors"][0], "could not read daemon lock");
        assert_eq!(parts["cli_first_root_errors"][0], "agent a2: has exited");
        assert_eq!(
            parts["keeper_root_errors"][0],
            "PID 12 is shared by multiple registered roots"
        );
        assert_eq!(parts["keeper_root_errors"], parts["cli_second_root_errors"]);
        assert_eq!(parts["cli_third_mb"], 6.0);
        assert_eq!(parts["cli_third_cpu_percent"], 20.0);
    }

    #[test]
    fn first_snapshot_rejects_pids_reused_since_registration() {
        let mut expected = ProcessRoots::default();
        expected.register_identity(DAEMON, Ok(identity(42, 100)));
        expected.register_identity(KEEPER, Ok(identity(44, 100)));
        fixture_agent(&mut expected, "example", 43, 100);
        let look = |second| {
            snapshot(
                second,
                [
                    (42, process(1, 200, second as f64, 16.0)),
                    (43, process(1, 200, second as f64, 32.0)),
                    (44, process(1, 100, second as f64, 4.0)),
                ],
            )
        };
        let mut sampler = ProcessSampler::default();
        let first = sampler.record_registered(look(5), &expected);
        assert!(first["daemon_mb"].is_null());
        assert!(first["facade_mb"].is_null());
        assert!(first["cli_example_mb"].is_null());
        assert_eq!(first["keeper_mb"], 4.0);
        assert_eq!(
            first["daemon_root_errors"][0],
            "registered PID 42 was reused"
        );
        assert_eq!(
            first["cli_example_root_errors"][0],
            "registered PID 43 was reused"
        );

        let later = sampler.record_registered(look(6), &expected);
        assert!(later["facade_cpu_percent"].is_null());
        assert!(later["cli_example_cpu_percent"].is_null());
        assert_eq!(later["keeper_cpu_percent"], 100.0);
    }

    #[test]
    fn a_stale_inspect_pid_does_not_register_the_replacement_process() {
        let replacement = facade_base::unix_process::own_identity().unwrap();
        let seen_at = parse_birth(&replacement.birth).unwrap();
        let inspected_pid = replacement.pid;
        let recorded = identity(inspected_pid, seen_at - 1);
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE agents (agent_id TEXT PRIMARY KEY, name TEXT, pid INTEGER,\n             run_auth_birth TEXT, exit_at TEXT)",
        )
        .unwrap();
        db.execute(
            "INSERT INTO agents VALUES ('a1', 'example-one', ?1, ?2, NULL)",
            rusqlite::params![recorded.pid, recorded.birth],
        )
        .unwrap();

        let stored = registered_agent_identity(&db, "a1", Some("example")).unwrap();
        assert_eq!(stored, recorded);
        assert!(registered_agent_identity(&db, "a1", Some("another")).is_err());
        let mut expected = ProcessRoots::default();
        expected.agent_identity("example", Ok(stored));
        let at = snapshot(1, [(inspected_pid as i32, process(1, seen_at, 1.0, 32.0))]);
        let parts = ProcessSampler::default().record_registered(at, &expected);
        assert!(parts["cli_example_mb"].is_null());
        assert_eq!(
            parts["cli_example_root_errors"][0],
            format!("recorded PID {inspected_pid} was reused before sampling")
        );
        db.execute("UPDATE agents SET exit_at = 'ended'", [])
            .unwrap();
        assert_eq!(
            registered_agent_identity(&db, "a1", None)
                .unwrap_err()
                .to_string(),
            "agent has exited"
        );
    }
}
