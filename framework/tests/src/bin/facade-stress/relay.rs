//! Real CLI agents relay timed, numbered batons through MCP send_message.

#[path = "relay/audit.rs"]
mod audit;
#[path = "relay/capture.rs"]
mod capture;
#[path = "relay/host.rs"]
mod host;
#[path = "relay/ledger.rs"]
mod ledger;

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
use capture::Observer;
use host::{Agent, Host};
use ledger::{AgentId, Baton, Delivery, Ledger};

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
        }
    }
}

pub(super) fn run(options: &SuiteOptions, recorder: &mut Recorder) {
    if let Err(error) = local(options, recorder) {
        let reason = format!("{error:#}");
        eprintln!("relay stopped: {reason}");
        recorder
            .add(&Sample::new("relay", "relay.stopped", 1, 0).failed(reason))
            .expect("record the relay failure");
    }
}

fn local(suite: &SuiteOptions, recorder: &mut Recorder) -> Result<()> {
    let options = suite.relay.as_ref().context("relay options")?;
    ensure!(
        options.seconds > 0 && options.stall_seconds > 0,
        "relay times must be positive"
    );
    ensure!(options.batons != Some(0), "--relay-batons must be positive");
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
    let mut host = Host::open(&options.home, &options.workdir)?;
    recorder.note("relay", json!({
        "run": run_id, "profiles": options.profiles, "duration_s": options.seconds,
        "stall_s": options.stall_seconds, "idle_s": options.idle_seconds, "baton_limit": options.batons,
        "fresh_sessions": options.fresh_sessions, "step_ms": options.step_ms,
        "probe_outside_ring": true, "daemon_pid": host.pid("daemon"), "keeper_pid": host.pid("keeper"),
        "delivery_clock": "recipient admission to confirmed submission",
        "step_clock": "local confirmed submission to same agent's onward send_routes.at",
    }))?;
    let mut agents = Vec::new();
    let mut probe = None;
    let ready = Duration::from_secs(suite.ready_timeout_seconds);
    let wave = if suite.start_wave == 0 {
        10
    } else {
        suite.start_wave
    };
    for level in levels {
        println!("== relay level {level}");
        if options.fresh_sessions && !agents.is_empty() {
            host.stop()?;
            agents.clear();
            probe = None;
        }
        if probe.is_none() {
            let mut echo = host.start(
                &format!("{run_id}-{level}-echo"),
                &options.profiles[3],
                None,
                options
                    .workdir
                    .to_str()
                    .context("relay workdir must be UTF-8")?,
            )?;
            host.ready(std::slice::from_mut(&mut echo), ready)?;
            probe = Some(echo);
        }
        while agents.len() < level {
            let from = agents.len();
            let until = level.min(from.saturating_add(wave));
            for i in from..until {
                agents.push(
                    host.start(
                        &format!("{run_id}-{level}-{i}"),
                        &options.profiles[i % options.profiles.len()],
                        None,
                        options
                            .workdir
                            .to_str()
                            .context("relay workdir must be UTF-8")?,
                    )?,
                );
            }
            host.ready(&mut agents[from..], ready)?;
        }
        let tag = format!("{run_id}-{level}");
        let roles = HashMap::from([(host.reader.machine.clone(), suite.role.clone())]);
        let observer = Observer::open(&host.home, &suite.role, level, &tag, &run_id)?;
        run_level(
            &mut host,
            options,
            &agents,
            probe.as_ref().expect("probe"),
            Round::new(observer, roles, &agents, level, &tag, recorder)?,
            ready,
        )?;
        recorder.note("relay_highest_clean_level", json!(level))?;
    }
    host.stop()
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
}

struct Batons {
    slots: Vec<Slot>,
    live: HashMap<String, usize>,
    serial: usize,
}

impl Batons {
    fn new() -> Self {
        Self {
            slots: Vec::new(),
            live: HashMap::new(),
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
        };
        if slot == self.slots.len() {
            self.slots.push(next);
        } else {
            self.live.remove(&self.slots[slot].baton.id);
            self.slots[slot] = next;
        }
        self.live.insert(baton.id.clone(), slot);
        baton
    }

    fn observe(&mut self, row: &Delivery, fresh: bool, now: Instant) {
        if let Some(baton) = &row.baton
            && let Some(slot) = self.live.get(&baton.id)
        {
            let slot = &mut self.slots[*slot];
            if fresh && !row.settled() {
                slot.pending += 1;
            } else if !fresh && row.settled() {
                slot.pending = slot.pending.saturating_sub(1);
            }
            slot.progress = now;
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
    observer: Observer,
    level: usize,
    tag: &'a str,
    raw: BufWriter<File>,
    ledger: Ledger,
    batons: Batons,
    model_stalls: usize,
}

impl<'a> Round<'a> {
    fn new(
        observer: Observer,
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
            level,
            tag,
            raw,
            ledger: Ledger::new(roles, members, tag),
            batons: Batons::new(),
            model_stalls: 0,
        })
    }

    fn poll(&mut self, phase: &str) -> Result<()> {
        let capture = self.observer.poll(phase)?;
        if let Some(value) = &capture.resource {
            let sample = Sample::from_json(value).map_err(anyhow::Error::msg)?;
            self.recorder.add(&sample)?;
        }
        let machine = &self.observer.reader.machine;
        if !capture.batch.deliveries.is_empty() || !capture.batch.routes.is_empty() {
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
        self.ledger.ingest(capture.batch, |row, fresh| {
            self.batons.observe(row, fresh, now);
            if row.failed() && failed.is_none() {
                failed = Some(row.clone());
            }
            late |= phase == "idle" && fresh && row.baton.is_some();
        });
        if let Some(row) = failed {
            return Err(delivery_error(&self.ledger, self.level, &row));
        }
        if let Some(ended) = capture.ended {
            anyhow::bail!(
                "level {} {}: {ended}",
                self.level,
                self.ledger.machine_role(machine)
            );
        }
        ensure!(
            !late,
            "level {}: the ring forwarded after the stop control",
            self.level
        );
        Ok(())
    }
}

fn run_level(
    host: &mut Host,
    options: &Options,
    agents: &[Agent],
    probe: &Agent,
    mut round: Round<'_>,
    ready: Duration,
) -> Result<()> {
    let tag = round.tag;
    let level = round.level;
    host.send(
        control(agents, tag, "setup", |i| {
            setup(tag, agents, i, options.step_ms)
        }),
        "delivery",
    )?;
    host.ready(&mut agents.to_vec(), ready)?;
    round.observer.reader.checkpoint()?;
    round.poll("baseline")?;
    let begun = Instant::now();
    let count = options.batons.unwrap_or(agents.len()).min(agents.len());
    let seeds = (0..count)
        .map(|slot| {
            let seat = slot * agents.len() / count;
            let baton = round.batons.seed(tag, slot, seat, false, begun);
            seed_request(tag, &agents[seat], &baton)
        })
        .collect::<Vec<_>>();
    let running = AtomicBool::new(true);
    let echo_failed = AtomicBool::new(false);
    let probe_command = host.command(&["attach", &probe.address]);
    let probe_rule = round.observer.reader.rule(&probe.id.agent)?;
    let echo_cell = format!("relay.L{level}.echo.{}", round.ledger.role(&probe.id));
    let (result, load_seconds, echoes) = std::thread::scope(|scope| {
        let echo = scope.spawn(|| {
            echo(
                probe_command,
                &probe_rule,
                &echo_cell,
                &running,
                &echo_failed,
            )
        });
        let result = host
            .send(seeds, "inbox")
            .and_then(|_| load(host, options, agents, &mut round, begun, &echo_failed));
        let seconds = begun.elapsed().as_secs_f64();
        running.store(false, Ordering::Release);
        (result, seconds, echo.join())
    });
    let echoes = echoes.unwrap_or_else(|_| {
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
        .and_then(|()| host.ready(&mut agents.to_vec(), ready));
    let final_read = round.poll("drain");
    let audit = report_level(&round, agents, load_seconds, begun)?;
    round.ledger.record(level, round.recorder)?;
    result?;
    drain.context("relay did not reach the idle phase")?;
    final_read.context("reconcile relay receipts after draining")?;
    ensure!(
        round.ledger.deliveries.iter().all(Delivery::settled),
        "relay level {level}: unsettled receipts after draining"
    );
    ensure!(
        echoes.iter().all(|sample| sample.ok),
        "relay level {level}: attach echo failure"
    );
    ensure!(
        !audit,
        "level {level}: repeated terminal delivery confirmed in the native session"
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
        ensure!(
            !echo_failed.load(Ordering::Acquire),
            "level {}: attach echo failed",
            round.level
        );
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
                let replacement = round.batons.seed(round.tag, slot, seat, reverse, now);
                round.model_stalls += 1;
                round.recorder.add(
                    &Sample::new(
                        "relay",
                        &format!("relay.L{}.model_stall", round.level),
                        1,
                        slot as u32,
                    )
                    .part("baton", old)
                    .part("replacement", replacement.id.clone()),
                )?;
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
    anyhow::anyhow!(
        "level {level} {} m{} to {} status={} withdrawn={} reason={}",
        ledger.role(&row.recipient),
        row.number,
        row.recipient.agent,
        row.status,
        row.withdrawn,
        row.reason.as_deref().unwrap_or("unreported")
    )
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
    round: &Round<'_>,
    agents: &[Agent],
    load_seconds: f64,
    began: Instant,
) -> Result<bool> {
    let ledger = &round.ledger;
    let level = round.level;
    let mut numbers = Vec::new();
    for &(a, b) in &ledger.duplicate_candidates {
        numbers.extend([ledger.deliveries[a].number, ledger.deliveries[b].number]);
    }
    let mut audits = BTreeMap::new();
    for audit in audit::turns(
        &round.observer.home,
        &round.observer.reader,
        round.tag,
        &numbers,
    ) {
        audits.insert((round.observer.reader.machine.clone(), audit.number), audit);
    }
    let mut candidates = Vec::new();
    let mut repeated = false;
    for &(a, b) in &ledger.duplicate_candidates {
        let a = &ledger.deliveries[a];
        let b = &ledger.deliveries[b];
        let result = audit::classify(a, b, &audits);
        repeated |= matches!(
            result,
            "repeated_terminal_submission" | "repeated_request_delivery"
        );
        candidates.push(json!({
            "receipts": [a, b],
            "native": [
                audits.get(&(a.recipient.machine.clone(), a.number)),
                audits.get(&(b.recipient.machine.clone(), b.number)),
            ],
            "result": result,
        }));
    }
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
        "model_stalls": round.model_stalls,
        "failed_or_withdrawn": ledger.deliveries.iter().filter(|d| d.failed()).count(),
        "unsettled": ledger.deliveries.iter().filter(|d| !d.settled()).count(),
        "duplicate_candidates": candidates, "steps": steps,
    });
    std::fs::write(
        round.recorder.out().join(format!("relay-L{level}.json")),
        serde_json::to_vec_pretty(&report)?,
    )?;
    if !candidates.is_empty() {
        eprintln!("relay level {level}: inspect duplicate candidates in the per-level report");
    }
    Ok(repeated)
}
