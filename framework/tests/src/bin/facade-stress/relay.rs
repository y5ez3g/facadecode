//! Real CLI agents relay timed, numbered batons through MCP send_message.

#[path = "relay/host.rs"]
mod host;
#[path = "relay/ledger.rs"]
mod ledger;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use facade_scenarios::TestTerminal;
use facade_scenarios::perf::{Recorder, Sample, now_ns};
use facade_scenarios::serde_json::{self, json};

use super::SuiteOptions;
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
        local_level(
            &mut host,
            options,
            &agents,
            probe.as_ref().expect("probe"),
            roles,
            level,
            &tag,
            ready,
            recorder,
        )?;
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

#[allow(clippy::too_many_arguments)]
fn local_level(
    host: &mut Host,
    options: &Options,
    agents: &[Agent],
    probe: &Agent,
    roles: HashMap<String, String>,
    level: usize,
    tag: &str,
    ready: Duration,
    recorder: &mut Recorder,
) -> Result<()> {
    host.send(
        control(agents, tag, "setup", |i| {
            setup(tag, agents, i, options.step_ms)
        }),
        "delivery",
    )?;
    host.ready(&mut agents.to_vec(), ready)?;
    host.reader.checkpoint()?;

    let members = agents.iter().map(|agent| agent.id.clone()).collect();
    let mut ledger = Ledger::new(roles, members, tag);
    let mut batons = Batons::new();
    let begun = Instant::now();
    let count = options.batons.unwrap_or(agents.len()).min(agents.len());
    let seeds = (0..count)
        .map(|slot| {
            let seat = slot * agents.len() / count;
            let baton = batons.seed(tag, slot, seat, false, begun);
            seed_request(tag, &agents[seat], &baton)
        })
        .collect::<Vec<_>>();
    let running = AtomicBool::new(true);
    let probe_command = host.command(&["attach", &probe.address]);
    let (result, echoes) = std::thread::scope(|scope| {
        let echo = scope.spawn(|| echo(probe_command, level, &running));
        let result = host.send(seeds, "inbox").and_then(|_| {
            load(
                host,
                options,
                agents,
                &mut ledger,
                &mut batons,
                tag,
                begun,
                level,
                recorder,
            )
        });
        running.store(false, Ordering::Release);
        (result, echo.join())
    });
    let load_seconds = begun.elapsed().as_secs_f64();
    let echoes = echoes.unwrap_or_else(|_| {
        vec![
            Sample::new("relay", &format!("relay.L{level}.echo"), 1, 0)
                .failed("attach probe exited"),
        ]
    });
    for sample in &echoes {
        recorder.add(sample)?;
    }

    // The ring must actually go quiet before measuring idle on the same running processes.
    let drain = host
        .send(
            control(agents, tag, "stop", |_| format!("Relay stop {tag}")),
            "delivery",
        )
        .and_then(|()| host.ready(&mut agents.to_vec(), ready));
    let final_read = host.reader.poll(tag).map(|mut last| {
        let admitted: HashSet<_> = ledger
            .deliveries
            .iter()
            .map(|r| (r.recipient.machine.clone(), r.number))
            .collect();
        last.deliveries
            .retain(|r| admitted.contains(&(r.recipient.machine.clone(), r.number)));
        ledger.ingest(last, |_, _| {});
    });
    ledger.record(level, recorder)?;
    report_level(&ledger, level, load_seconds, begun, recorder)?;
    result?;
    drain.context("relay did not reach the idle phase")?;
    final_read.context("reconcile relay receipts after draining")?;
    check_deliveries(&ledger, level)?;
    ensure!(
        ledger.deliveries.iter().all(Delivery::settled),
        "relay level {level}: unsettled receipts after draining"
    );
    ensure!(
        echoes.iter().all(|sample| sample.ok),
        "relay level {level}: attach echo failure"
    );
    std::thread::sleep(Duration::from_secs(options.idle_seconds));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn load(
    host: &mut Host,
    options: &Options,
    agents: &[Agent],
    ledger: &mut Ledger,
    batons: &mut Batons,
    tag: &str,
    began: Instant,
    level: usize,
    recorder: &mut Recorder,
) -> Result<()> {
    let deadline = began + Duration::from_secs(options.seconds);
    let stall = Duration::from_secs(options.stall_seconds);
    loop {
        let now = Instant::now();
        let mut failed = None;
        ledger.ingest(host.reader.poll(tag)?, |row, fresh| {
            batons.observe(row, fresh, now);
            if row.failed() && failed.is_none() {
                failed = Some(row.clone());
            }
        });
        if let Some(row) = failed {
            return Err(delivery_error(ledger, level, &row));
        }
        if now >= deadline {
            return Ok(());
        }

        let mut seeds = Vec::new();
        for slot in 0..batons.slots.len() {
            let active = &batons.slots[slot];
            if active.pending == 0 && now.duration_since(active.progress) >= stall {
                let old = active.baton.id.clone();
                let seat = active.seat;
                let reverse = old.ends_with("-r");
                let replacement = batons.seed(tag, slot, seat, reverse, now);
                recorder.add(
                    &Sample::new(
                        "relay",
                        &format!("relay.L{level}.model_stall"),
                        1,
                        slot as u32,
                    )
                    .part("baton", old)
                    .part("replacement", replacement.id.clone()),
                )?;
                seeds.push(seed_request(tag, &agents[seat], &replacement));
            }
        }
        if !seeds.is_empty() {
            host.send(seeds, "inbox")?;
        }
        std::thread::sleep(Duration::from_millis(500).min(deadline.saturating_duration_since(now)));
    }
}

fn check_deliveries(ledger: &Ledger, level: usize) -> Result<()> {
    if let Some(row) = ledger.deliveries.iter().find(|row| row.failed()) {
        return Err(delivery_error(ledger, level, row));
    }
    Ok(())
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

fn echo(mut attach: Command, level: usize, running: &AtomicBool) -> Vec<Sample> {
    let opened = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        TestTerminal::spawn(&mut attach, 120, 40)
    }));
    let cell = format!("relay.L{level}.echo");
    let Ok(term) = opened else {
        return vec![Sample::new("relay", &cell, 1, 0).failed("could not attach the relay probe")];
    };
    std::thread::sleep(Duration::from_millis(1500));
    let mut samples = Vec::new();
    let mut n = 0u32;
    while running.load(Ordering::Acquire) {
        let key = b'a' + (n % 20) as u8;
        let from = term.output_len();
        let stamp = now_ns();
        let start = Instant::now();
        term.send(&[key]);
        let mut sample = Sample::new("relay", &cell, 1, n);
        sample.at_ns = stamp;
        samples.push(
            if term.wait_for_bytes(from, &[key], Duration::from_secs(10)) {
                sample.total(start.elapsed().as_secs_f64() * 1000.0)
            } else {
                sample.failed("no echo within 10 s")
            },
        );
        n += 1;
        if n.is_multiple_of(20) {
            term.send(&[0x7f; 20]);
            std::thread::sleep(Duration::from_millis(200));
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    term.send(&vec![0x7f; (n % 20) as usize]);
    term.send(&[0x1d]);
    samples
}

fn report_level(
    ledger: &Ledger,
    level: usize,
    load_seconds: f64,
    began: Instant,
    recorder: &mut Recorder,
) -> Result<()> {
    let mut candidates = Vec::new();
    for &(a, b) in &ledger.duplicate_candidates {
        candidates.push(json!([ledger.deliveries[a], ledger.deliveries[b]]));
    }
    let mut steps: Vec<_> = ledger.steps.iter().collect();
    steps.sort_unstable_by(|a, b| {
        (ledger.role(a.0), &a.0.agent).cmp(&(ledger.role(b.0), &b.0.agent))
    });
    let steps: Vec<_> = steps.into_iter().map(|(agent, count)| {
        json!({"role": ledger.role(agent), "agent": agent.agent, "steps": count})
    }).collect();
    let report = json!({
        "level": level, "load_seconds": load_seconds,
        "load_with_drain_seconds": began.elapsed().as_secs_f64(),
        "admitted": ledger.deliveries.len(),
        "failed_or_withdrawn": ledger.deliveries.iter().filter(|d| d.failed()).count(),
        "unsettled": ledger.deliveries.iter().filter(|d| !d.settled()).count(),
        "duplicate_candidates": candidates, "steps": steps,
    });
    std::fs::write(
        recorder.out().join(format!("relay-L{level}.json")),
        serde_json::to_vec_pretty(&report)?,
    )?;
    if !candidates.is_empty() {
        eprintln!("relay level {level}: inspect duplicate candidates in the per-level report");
    }
    Ok(())
}
