//! Real CLI agents relay timed, numbered batons through MCP send_message.

#[path = "relay/audit.rs"]
mod audit;
#[path = "relay/capture.rs"]
mod capture;
#[path = "relay/fleet.rs"]
mod fleet;
#[cfg(unix)]
#[path = "relay/flower.rs"]
pub(super) mod flower;
#[cfg(unix)]
#[path = "relay/flower_evidence.rs"]
mod flower_evidence;
#[cfg(unix)]
#[path = "relay/flower_watch.rs"]
mod flower_watch;
#[path = "relay/host.rs"]
mod host;
#[path = "relay/ledger.rs"]
mod ledger;
#[path = "relay/native.rs"]
mod native;
#[path = "relay/stations.rs"]
mod stations;
#[path = "relay/turns.rs"]
mod turns;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use facade_scenarios::perf::{EchoProbe, Recorder, Sample};
use facade_scenarios::serde_json::{self, json};

use super::SuiteOptions;
use capture::{Capture, Observer};
use fleet::Fleet;
use host::{Agent, Host, TargetWall};
use ledger::{AgentId, Baton, Delivery, Ledger};
use stations::RemoteObserver;

pub(crate) struct Options {
    pub home: PathBuf,
    pub workdir: PathBuf,
    pub profiles: Vec<String>,
    pub seconds: u64,
    pub stall_seconds: u64,
    pub idle_seconds: u64,
    pub batons: Option<usize>,
    pub fresh_sessions: bool,
    pub step_ms: u64,
    pub zigzag: Option<PathBuf>,
    pub calibration: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            home: PathBuf::new(),
            workdir: PathBuf::new(),
            profiles: ["relay-claude", "relay-codex", "relay-opencode", "relay-pi"]
                .map(str::to_owned)
                .into(),
            seconds: 1800,
            stall_seconds: 120,
            idle_seconds: 600,
            batons: None,
            fresh_sessions: false,
            step_ms: 0,
            zigzag: None,
            calibration: None,
        }
    }
}

pub(crate) fn station_entry() -> Option<Result<()>> {
    let flag = std::env::args_os().nth(1)?;
    match flag.to_str()? {
        #[cfg(unix)]
        "--flower-worker" => Some(flower::sites::worker()),
        "--relay-station" => Some(stations::cli(std::env::args_os().skip(2))),
        "--relay-ssh-echo" => Some(stations::ssh_echo()),
        _ => None,
    }
}

#[derive(Debug)]
struct SiteWall {
    role: String,
    detail: String,
}

impl SiteWall {
    fn new(role: &str, detail: String) -> Self {
        Self {
            role: role.into(),
            detail,
        }
    }
}

impl std::fmt::Display for SiteWall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.role, self.detail)
    }
}

impl std::error::Error for SiteWall {}

pub(super) fn run(options: &SuiteOptions, recorder: &mut Recorder) {
    if let Err(error) = drive(options, recorder) {
        let reason = format!("{error:#}");
        eprintln!("relay stopped: {reason}");
        recorder
            .add(&Sample::new("relay", "relay.stopped", 1, 0).failed(reason))
            .expect("record the relay failure");
    }
}

fn drive(suite: &SuiteOptions, recorder: &mut Recorder) -> Result<()> {
    let options = suite.relay.as_ref().context("relay options")?;
    ensure!(
        options.seconds > 0 && options.stall_seconds > 0,
        "relay times must be positive"
    );
    ensure!(options.batons != Some(0), "--relay-batons must be positive");
    ensure!(stations::role_name(&suite.role), "invalid relay role");
    let profiles: HashSet<_> = options.profiles.iter().collect();
    ensure!(
        profiles.len() == 4
            && options.profiles.len() == 4
            && !profiles.iter().any(|name| name.is_empty()),
        "relay needs four distinct CLI entries"
    );
    let levels: Box<dyn Iterator<Item = usize>> = if suite.levels_given {
        ensure!(
            !suite.levels.is_empty()
                && suite.levels[0] >= 2
                && suite.levels.windows(2).all(|w| w[0] < w[1]),
            "relay levels must increase from at least two agents"
        );
        Box::new(suite.levels.iter().copied())
    } else {
        Box::new([10, 25, 50].into_iter().chain((100..).step_by(50)))
    };
    let run_id = format!(
        "relay-{:x}-{:x}",
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis(),
        std::process::id()
    );
    let calibration = native::load_calibration(options.calibration.as_deref())?;
    let mut host = Host::open(&options.home, &options.workdir)?;
    let mut fleet = Fleet::open(&mut host, options, &suite.role)?;
    fleet.note(recorder)?;
    recorder.note("relay", json!({
        "run": run_id, "profiles": options.profiles, "duration_s": options.seconds,
        "stall_s": options.stall_seconds, "idle_s": options.idle_seconds, "baton_limit": options.batons,
        "fresh_sessions": options.fresh_sessions, "step_ms": options.step_ms,
        "probe_outside_ring": true, "daemon_pid": host.pid("daemon"), "keeper_pid": host.pid("keeper"),
        "timing_calibration": calibration,
        "delivery_clock": "recipient admission to confirmed submission",
        "step_clock": "local confirmed submission to same agent's onward send_routes.at",
        "mcp_sender_confirmation": "MCP acknowledges inbox admission (MCP-11). Recipient clocks measure terminal confirmation.",
    }))?;
    let mut completed = Vec::new();
    let mut walls = Vec::new();
    let ready = Duration::from_secs(suite.ready_timeout_seconds);
    let wave = if suite.start_wave == 0 {
        10
    } else {
        suite.start_wave
    };
    for level in levels {
        println!("== relay level {level}");
        if options.fresh_sessions {
            fleet.stop(&mut host, &run_id)?;
            fleet.clear();
        }
        let result = (|| {
            let agents = fleet.prepare(&mut host, options, level, &run_id, wave, ready)?;
            fleet.calibrate(&mut host, ready, recorder.out())?;
            let tag = format!("{run_id}-{level}");
            host.send(
                control(&agents, &tag, "setup", |i| {
                    setup(&tag, &agents, i, options.step_ms)
                }),
                "delivery",
            )?;
            host.ready(&agents, ready)?;
            let observer = fleet
                .local_roots()
                .map(|roots| Observer::open(&host.home, &suite.role, level, &tag, &run_id, roots))
                .transpose()?;
            let mut round = Round::new(observer, fleet.roles(), &agents, level, &tag, recorder)?;
            round.remotes = fleet.observers(options, level, &tag, &run_id)?;
            run_level(
                &mut host,
                options,
                &agents,
                &fleet,
                round,
                ready,
                &calibration,
            )
        })();
        let mut roles: Vec<_> = fleet.roles().into_values().collect();
        roles.sort_unstable();
        match result {
            Ok(()) => {
                completed.push(json!({"agents_per_site": level, "roles": roles}));
                recorder.note("relay_clean_levels", json!(completed))?;
                if options.zigzag.is_none() {
                    recorder.note("relay_highest_clean_level", json!(level))?;
                }
            }
            Err(error) => {
                let role = error
                    .downcast_ref::<SiteWall>()
                    .map(|wall| wall.role.clone())
                    .or_else(|| {
                        let wall = error.downcast_ref::<TargetWall>()?;
                        fleet.roles().remove(&wall.machine)
                    });
                walls.push(json!({
                    "agents_per_site": level, "roles": roles,
                    "wall_role": role, "reason": format!("{error:#}"),
                }));
                recorder.note("relay_walls", json!(walls))?;
                fleet
                    .stop(&mut host, &run_id)
                    .context("clean up the failed relay level")?;
                if let Some(role) = role
                    && fleet.retire(&role)
                {
                    eprintln!(
                        "relay level {level} {role}: {error:#}. Continuing with the remaining sites."
                    );
                    recorder.add(
                        &Sample::new("relay", &format!("relay.L{level}.wall.{role}"), 1, 0)
                            .failed(format!("{error:#}")),
                    )?;
                    continue;
                }
                return Err(error);
            }
        }
    }
    fleet.stop(&mut host, &run_id)
}

fn setup(tag: &str, peers: &[Agent], route_index: usize, step_ms: u64) -> String {
    let next = &peers[(route_index + 1) % peers.len()].address;
    let previous = &peers[(route_index + peers.len() - 1) % peers.len()].address;
    let pause = if step_ms == 0 {
        String::new()
    } else {
        format!(
            "Before forwarding each baton, wait {step_ms} milliseconds with your terminal's sleep command. "
        )
    };
    format!(
        "Relay setup {tag}. Follow this rule for incoming test messages until Relay stop {tag}. \
         A baton is one line: Baton {tag}-N-f number V, or Baton {tag}-N-r number V. N and V are integers. \
         For an id ending in -f, send to {next}. For an id ending in -r, send to {previous}. \
         {pause}Call Facade send_message once with that peer as to and text in the same form. \
         Copy the baton id exactly and change only V to V+1. Omit reply_to. Do not send other text, \
         do other work, or send to a different peer. Do not send anything for setup, unrelated messages, \
         or the exact Relay stop {tag} control. After that control, ignore all batons beginning {tag}-."
    )
}

fn control(
    peers: &[Agent],
    tag: &str,
    instruction: &str,
    message: impl Fn(usize) -> String,
) -> impl Iterator<Item = (AgentId, String, String)> {
    peers.iter().enumerate().map(move |(i, agent)| {
        (
            agent.id.clone(),
            message(i),
            format!("{tag}-{instruction}-{i}"),
        )
    })
}

struct Slot {
    baton: Baton,
    seat: usize,
    progress: Instant,
    pending: usize,
    last_confirmed: Option<(u64, usize)>,
}

struct Stall {
    baton: String,
    replacement: String,
    receipt_index: Option<usize>,
}

struct Batons {
    slots: Vec<Slot>,
    live: HashMap<String, usize>,
    retired: HashSet<String>,
    late_hops: usize,
    serial: usize,
}

impl Batons {
    fn new() -> Self {
        Self {
            slots: Vec::new(),
            live: HashMap::new(),
            retired: HashSet::new(),
            late_hops: 0,
            serial: 0,
        }
    }

    fn seed(&mut self, tag: &str, slot: usize, seat: usize, reverse: bool, now: Instant) -> Baton {
        self.serial += 1;
        let direction = if reverse { 'r' } else { 'f' };
        let baton = Baton {
            id: format!("{tag}-{}-{direction}", self.serial),
            value: 0,
        };
        let next = Slot {
            baton: baton.clone(),
            seat,
            progress: now,
            pending: 0,
            last_confirmed: None,
        };
        if slot == self.slots.len() {
            self.slots.push(next);
        } else {
            let old = &self.slots[slot].baton.id;
            self.live.remove(old);
            self.retired.insert(old.clone());
            self.slots[slot] = next;
        }
        self.live.insert(baton.id.clone(), slot);
        baton
    }

    fn observe(&mut self, row: &Delivery, fresh: bool, index: usize, now: Instant) {
        let Some(baton) = &row.baton else { return };
        if let Some(slot) = self.live.get(&baton.id) {
            let slot = &mut self.slots[*slot];
            if fresh && !row.settled() {
                slot.pending += 1;
            } else if !fresh && row.settled() {
                slot.pending = slot.pending.saturating_sub(1);
            }
            if row.confirmed_baton()
                && slot
                    .last_confirmed
                    .is_none_or(|(value, _)| baton.value >= value)
            {
                // Station streams can reach the controller out of order. The baton number
                // determines its last hop without comparing the station clocks.
                slot.last_confirmed = Some((baton.value, index));
            }
            slot.progress = now;
        } else if fresh && self.retired.contains(&baton.id) {
            self.late_hops += 1;
        }
    }
}

fn seed_request(tag: &str, agent: &Agent, baton: &Baton) -> (AgentId, String, String) {
    (
        agent.id.clone(),
        baton.text(),
        format!("{tag}-seed-{}", baton.id),
    )
}

struct Round<'a> {
    recorder: &'a mut Recorder,
    observer: Option<Observer>,
    remotes: Vec<RemoteObserver>,
    level: usize,
    tag: &'a str,
    raw: BufWriter<File>,
    ledger: Ledger,
    batons: Batons,
    stalls: Vec<Stall>,
}

impl<'a> Round<'a> {
    fn new(
        observer: Option<Observer>,
        roles: HashMap<String, String>,
        agents: &[Agent],
        level: usize,
        tag: &'a str,
        recorder: &'a mut Recorder,
    ) -> Result<Self> {
        let members = agents.iter().map(|agent| agent.id.clone()).collect();
        let raw = BufWriter::new(File::create(
            recorder
                .out()
                .join(format!("relay-L{level}.receipts.jsonl")),
        )?);
        Ok(Self {
            recorder,
            observer,
            remotes: Vec::new(),
            level,
            tag,
            raw,
            ledger: Ledger::new(roles, members, tag),
            batons: Batons::new(),
            stalls: Vec::new(),
        })
    }

    fn poll(&mut self, phase: &str) -> Result<()> {
        let mut result = Ok(());
        if let Some(observer) = &mut self.observer {
            let local = observer.reader.machine.clone();
            result = observer
                .poll(phase)
                .and_then(|capture| self.add_capture(&local, phase, capture, &[]));
        }
        for index in 0..self.remotes.len() {
            let remote = &mut self.remotes[index];
            let machine = remote.machine.clone();
            let role = remote.role.clone();
            match remote.poll() {
                Ok(frames) => {
                    for frame in frames {
                        let observed =
                            self.add_capture(&machine, &frame.phase, frame.capture, &frame.echoes);
                        result = result.and(observed);
                    }
                }
                Err(error) => {
                    result = result.and(Err(SiteWall::new(&role, format!("{error:#}")).into()));
                }
            }
        }
        result
    }

    fn add_capture(
        &mut self,
        machine: &str,
        phase: &str,
        capture: Capture,
        echoes: &[facade_scenarios::serde_json::Value],
    ) -> Result<()> {
        if let Some(value) = &capture.resource {
            let sample = Sample::from_json(value).map_err(anyhow::Error::msg)?;
            self.recorder.add(&sample)?;
        }
        let mut echo_failed = false;
        for value in echoes {
            let sample = Sample::from_json(value).map_err(anyhow::Error::msg)?;
            echo_failed |= !sample.ok;
            self.recorder.add(&sample)?;
        }
        if !capture.batch.is_empty() {
            serde_json::to_writer(
                &mut self.raw,
                &json!({
                    "machine": machine, "phase": phase, "batch": capture.batch,
                }),
            )?;
            self.raw.write_all(b"\n")?;
            self.raw.flush()?;
        }
        let now = Instant::now();
        let mut failed = None;
        let mut late = false;
        self.ledger
            .ingest(machine, capture.batch, |row, fresh, index| {
                self.batons.observe(row, fresh, index, now);
                if row.failed() && failed.is_none() {
                    failed = Some(row.clone());
                }
                late |= phase == "idle" && fresh && row.baton.is_some();
            });
        if let Some(row) = failed {
            return Err(delivery_error(&self.ledger, self.level, &row));
        }
        let role = self.ledger.machine_role(machine);
        if let Some(ended) = capture.ended {
            return Err(SiteWall::new(role, format!("agent ended: {ended}")).into());
        }
        if late {
            return Err(
                SiteWall::new(role, "the ring forwarded after the stop control".into()).into(),
            );
        }
        if echo_failed {
            return Err(SiteWall::new(role, "attach echo failed".into()).into());
        }
        Ok(())
    }

    fn settle(&mut self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut result = Ok(());
        loop {
            result = result.and(self.poll("drain"));
            if self.remotes.iter().all(|observer| observer.drained)
                && self.ledger.deliveries.iter().all(Delivery::settled)
            {
                return result;
            }
            if Instant::now() >= deadline {
                return result.and(Err(anyhow::anyhow!(
                    "unsettled receipts after draining the relay"
                )));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

fn run_level(
    host: &mut Host,
    options: &Options,
    agents: &[Agent],
    fleet: &Fleet,
    mut round: Round<'_>,
    ready: Duration,
    calibration: &native::Calibration,
) -> Result<()> {
    let tag = round.tag;
    let level = round.level;
    round.poll("baseline")?;
    let begun = Instant::now();
    let count = options.batons.unwrap_or(agents.len()).min(agents.len());
    let seeds = (0..count)
        .map(|slot| {
            let seat = slot * agents.len() / count;
            let reverse = options.zigzag.is_some() && slot % 2 == 1;
            let baton = round.batons.seed(tag, slot, seat, reverse, begun);
            seed_request(tag, &agents[seat], &baton)
        })
        .collect::<Vec<_>>();
    let running = AtomicBool::new(true);
    let echo_failed = AtomicBool::new(false);
    let probe = fleet
        .local_probe()
        .map(|probe| {
            let command = host.command(&["attach", &probe.address]);
            let rule = host.reader.rule(&probe.id.agent)?;
            Ok::<_, anyhow::Error>((command, rule))
        })
        .transpose()?;
    let echo_cell = format!(
        "relay.L{level}.echo.{}",
        round.ledger.machine_role(&host.reader.machine)
    );
    let (result, load_seconds, echoes) = std::thread::scope(|scope| {
        let (running, echo_failed, cell) = (&running, &echo_failed, &echo_cell);
        let echo = probe.map(|(command, rule)| {
            scope.spawn(move || echo(command, &rule, cell, running, echo_failed))
        });
        let result = host
            .send(seeds, "inbox")
            .and_then(|_| load(host, options, agents, &mut round, begun, echo_failed));
        let seconds = begun.elapsed().as_secs_f64();
        running.store(false, Ordering::Release);
        (result, seconds, echo.map(|probe| probe.join()).transpose())
    });
    let echoes = echoes.map(Option::unwrap_or_default).unwrap_or_else(|_| {
        vec![Sample::new("relay", &echo_cell, 1, 0).failed("attach probe exited")]
    });
    for sample in &echoes {
        round.recorder.add(sample)?;
    }

    // The ring must actually go quiet before measuring idle on the same running processes.
    let drain = host
        .send(
            control(agents, tag, "stop", |_| format!("Relay stop {tag}")),
            "delivery",
        )
        .and_then(|()| host.ready(agents, ready));
    let final_read = if result.is_ok() && drain.is_ok() {
        round.settle()
    } else {
        round.poll("drain")
    };
    let audit = report_level(&mut round, agents, fleet, load_seconds, begun, calibration)?;
    result?;
    drain.context("relay did not reach the idle phase")?;
    final_read.context("reconcile relay receipts after draining")?;
    ensure!(
        echoes.iter().all(|sample| sample.ok),
        "relay level {level}: attach echo failure"
    );
    if let Some(wall) = audit {
        return Err(wall);
    }
    ensure!(
        round
            .ledger
            .deliveries
            .iter()
            .any(|row| { row.confirmed_baton() && round.ledger.is_ring_member(&row.sender) }),
        "relay level {level}: no confirmed agent-to-agent hops"
    );
    let idle = Instant::now() + Duration::from_secs(options.idle_seconds);
    while Instant::now() < idle {
        round.poll("idle")?;
        std::thread::sleep(
            Duration::from_millis(500).min(idle.saturating_duration_since(Instant::now())),
        );
    }
    Ok(())
}

fn load(
    host: &mut Host,
    options: &Options,
    agents: &[Agent],
    round: &mut Round<'_>,
    began: Instant,
    echo_failed: &AtomicBool,
) -> Result<()> {
    let deadline = began + Duration::from_secs(options.seconds);
    let stall = Duration::from_secs(options.stall_seconds);
    loop {
        let now = Instant::now();
        round.poll("load")?;
        if echo_failed.load(Ordering::Acquire) {
            let site = round.ledger.machine_role(&host.reader.machine);
            return Err(SiteWall::new(site, "attach echo failed".into()).into());
        }
        if now >= deadline {
            return Ok(());
        }

        let mut seeds = Vec::new();
        for slot in 0..round.batons.slots.len() {
            let active = &round.batons.slots[slot];
            if active.pending == 0 && now.duration_since(active.progress) >= stall {
                let old = active.baton.id.clone();
                let seat = active.seat;
                let reverse = old.ends_with("-r");
                let receipt_index = active.last_confirmed.map(|(_, index)| index);
                let replacement = round.batons.seed(round.tag, slot, seat, reverse, now);
                round.stalls.push(Stall {
                    baton: old,
                    replacement: replacement.id.clone(),
                    receipt_index,
                });
                seeds.push(seed_request(round.tag, &agents[seat], &replacement));
            }
        }
        if !seeds.is_empty() {
            host.send(seeds, "inbox")?;
        }
        std::thread::sleep(Duration::from_millis(500).min(deadline.saturating_duration_since(now)));
    }
}

fn delivery_error(ledger: &Ledger, level: usize, row: &Delivery) -> anyhow::Error {
    SiteWall::new(
        ledger.role(&row.recipient),
        format!(
            "level {level} m{} to {} status={} withdrawn={} reason={} text_written={} enter_written={:?}",
            row.number,
            row.recipient.agent,
            row.status,
            row.withdrawn,
            row.reason.as_deref().unwrap_or("unreported"),
            row.text_written,
            row.enter_written,
        ),
    )
    .into()
}

fn echo(
    mut attach: Command,
    cli: &str,
    cell: &str,
    running: &AtomicBool,
    failed: &AtomicBool,
) -> Vec<Sample> {
    let mut probe = match EchoProbe::spawn(&mut attach, cli, 120, 40) {
        Ok(probe) => probe,
        Err(error) => {
            failed.store(true, Ordering::Release);
            return vec![Sample::new("relay", cell, 1, 0).failed(format!("attach probe: {error}"))];
        }
    };
    let mut samples = Vec::new();
    let mut n = 0u32;
    while running.load(Ordering::Acquire) {
        let key = b'a' + (n % 20) as u8;
        let sample = probe
            .key(key, Duration::from_secs(10))
            .sample(Sample::new("relay", cell, 1, n));
        if !sample.ok {
            failed.store(true, Ordering::Release);
        }
        samples.push(sample);
        n += 1;
        std::thread::sleep(Duration::from_millis(100));
    }
    samples.push(
        Sample::new("relay", &format!("{cell}.frames"), 1, 0).part("frames_ns", probe.finish()),
    );
    samples
}

fn report_level(
    round: &mut Round<'_>,
    agents: &[Agent],
    fleet: &Fleet,
    load_seconds: f64,
    began: Instant,
    calibration: &native::Calibration,
) -> Result<Option<anyhow::Error>> {
    let (evidence, timing_comparison) = calibrate_turns(round, agents, fleet, calibration);
    let ledger = &round.ledger;
    let level = round.level;
    let coverage = ledger.record(level, round.recorder, &evidence)?;
    let mut numbers: HashMap<&str, Vec<i64>> = HashMap::new();
    let duplicate_receipts = ledger
        .duplicate_candidates
        .iter()
        .flat_map(|&(a, b)| [a, b]);
    let stalled_receipts = round.stalls.iter().filter_map(|stall| stall.receipt_index);
    for index in duplicate_receipts.chain(stalled_receipts) {
        let receipt = &ledger.deliveries[index];
        numbers
            .entry(receipt.recipient.machine.as_str())
            .or_default()
            .push(receipt.number);
    }
    let mut audits = BTreeMap::new();
    if let Some(observer) = &round.observer {
        let local = &observer.reader.machine;
        for audit in audit::turns(
            &observer.home,
            &observer.reader,
            round.tag,
            numbers.get(local.as_str()).map_or(&[], Vec::as_slice),
        ) {
            audits.insert((local.clone(), audit.number), audit);
        }
    }
    for (machine, remote) in fleet.workers() {
        let Some(numbers) = numbers.get_mut(machine) else {
            continue;
        };
        numbers.sort_unstable();
        numbers.dedup();
        for chunk in numbers.chunks(32) {
            let remote_audits = remote.audit(round.tag, chunk).unwrap_or_else(|error| {
                chunk
                    .iter()
                    .map(|&number| audit::Audit::unavailable(number, format!("{error:#}")))
                    .collect()
            });
            audits.extend(
                remote_audits
                    .into_iter()
                    .map(|audit| ((machine.to_owned(), audit.number), audit)),
            );
        }
    }
    let mut candidates = Vec::new();
    let mut unresolved_duplicates = 0;
    let mut wall = None;
    for &(a, b) in &ledger.duplicate_candidates {
        let a = &ledger.deliveries[a];
        let b = &ledger.deliveries[b];
        let result = audit::classify(a, b, &audits);
        if matches!(
            result,
            "repeated_terminal_submission" | "repeated_request_delivery"
        ) {
            wall.get_or_insert_with(|| {
                SiteWall::new(
                    ledger.role(&a.recipient),
                    format!("{result} for m{} and m{}", a.number, b.number),
                )
                .into()
            });
        } else if result != "separate_sends" {
            unresolved_duplicates += 1;
            wall.get_or_insert_with(|| {
                anyhow::anyhow!(
                    "{result} for duplicate candidates m{} and m{}",
                    a.number,
                    b.number
                )
            });
        }
        candidates.push(json!({
            "receipts": [a, b],
            "native": [
                audits.get(&(a.recipient.machine.clone(), a.number)),
                audits.get(&(b.recipient.machine.clone(), b.number)),
            ],
            "result": result,
        }));
    }
    let mut stall_counts = BTreeMap::<_, usize>::new();
    let stalls: Vec<_> = round
        .stalls
        .iter()
        .map(|stall| {
            let receipt = stall.receipt_index.map(|index| &ledger.deliveries[index]);
            let evidence =
                receipt.and_then(|row| audits.get(&(row.recipient.machine.clone(), row.number)));
            let result = audit::stall(evidence);
            *stall_counts.entry(result).or_default() += 1;
            if !matches!(result, "model_stall") {
                wall.get_or_insert_with(|| match receipt {
                    Some(row)
                        if !matches!(
                            result,
                            "native_evidence_unavailable" | "tool_result_unavailable"
                        ) =>
                    {
                        SiteWall::new(
                            ledger.role(&row.recipient),
                            format!("{result} for m{} to {}", row.number, row.recipient.agent),
                        )
                        .into()
                    }
                    _ => anyhow::anyhow!("{result} for stalled baton {}", stall.baton),
                });
            }
            json!({
                "baton": stall.baton, "replacement": stall.replacement, "receipt": receipt,
                "native": evidence, "result": result,
            })
        })
        .collect();
    let steps: Vec<_> = agents
        .iter()
        .map(|agent| {
            json!({
                "role": ledger.role(&agent.id), "agent": agent.id.agent, "profile": agent.profile,
                "model": agent.model, "steps": ledger.steps.get(&agent.id).copied().unwrap_or(0),
            })
        })
        .collect();
    let report = json!({
        "level": level, "load_seconds": load_seconds,
        "load_with_drain_seconds": began.elapsed().as_secs_f64(),
        "admitted": ledger.deliveries.len(),
        "confirmed_batons": ledger.deliveries.iter().filter(|d| d.confirmed_baton()).count(),
        "confirmed_forwards": ledger.deliveries.iter().filter(|d| {
            d.confirmed_baton() && ledger.is_ring_member(&d.sender)
        }).count(),
        "model_stalls": stall_counts.get("model_stall").copied().unwrap_or(0),
        "confirmed_not_received": stall_counts.get("confirmed_not_received").copied().unwrap_or(0),
        "native_evidence_unavailable": stall_counts.get("native_evidence_unavailable").copied().unwrap_or(0),
        "facade_send_failed": stall_counts.get("facade_send_failed").copied().unwrap_or(0),
        "tool_result_unavailable": stall_counts.get("tool_result_unavailable").copied().unwrap_or(0),
        "stalls": stalls,
        "delivery_split_coverage": coverage,
        "agent_subscription_issues": ledger.subscription_issues,
        "late_retired_hops": round.batons.late_hops,
        "failed_or_withdrawn": ledger.deliveries.iter().filter(|d| d.failed()).count(),
        "unsettled": ledger.deliveries.iter().filter(|d| !d.settled()).count(),
        "duplicate_candidates": candidates, "unresolved_duplicate_candidates": unresolved_duplicates, "steps": steps,
    });
    std::fs::write(
        round
            .recorder
            .out()
            .join(format!("relay-L{level}.turn-calibration.json")),
        serde_json::to_vec_pretty(&timing_comparison)?,
    )?;
    std::fs::write(
        round.recorder.out().join(format!("relay-L{level}.json")),
        serde_json::to_vec_pretty(&report)?,
    )?;
    if !candidates.is_empty() {
        eprintln!("relay level {level}: inspect duplicate candidates in the per-level report");
    }
    Ok(wall)
}

fn calibrate_turns(
    round: &Round<'_>,
    agents: &[Agent],
    fleet: &Fleet,
    calibration: &native::Calibration,
) -> (ledger::ReadyEvidence, facade_scenarios::serde_json::Value) {
    let mut peers: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut first = HashSet::new();
    for agent in agents {
        let first_profile = first.insert((&agent.id.machine, &agent.profile));
        if first_profile
            || native::profile(calibration, round.ledger.role(&agent.id), &agent.profile)
                .is_some_and(|entry| entry.native_turn_end.is_some())
        {
            peers
                .entry(&agent.id.machine)
                .or_default()
                .push(&agent.id.agent);
        }
    }
    let mut traces = BTreeMap::new();
    if let Some(observer) = &round.observer
        && let Some(profiles) = peers.get(observer.reader.machine.as_str())
    {
        traces.insert(
            observer.reader.machine.clone(),
            native::read(&observer.home, &observer.reader, round.tag, profiles),
        );
    }
    for (machine, remote) in fleet.workers() {
        let Some(profiles) = peers.get(machine) else {
            continue;
        };
        let result = remote
            .native_turns(round.tag, profiles)
            .unwrap_or_else(|error| {
                profiles
                    .iter()
                    .map(|agent| native::Trace::unavailable(agent, format!("{error:#}")))
                    .collect()
            });
        traces.insert(machine.to_owned(), result);
    }
    native::compare(&round.ledger, agents, traces, calibration)
}
