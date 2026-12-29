//! `--suite stress`: accelerated load, then rest. For `--load-seconds` (an hour by default) three
//! threads drive one home far above everyday rates, each counting its operations:
//!
//! - messages: MCP `send_message` to each of `--load-agents` idle agents in turn, kept no more
//!   than two rounds ahead of their delivery, and a `send -w` every tenth round;
//! - keys: keystroke echo through `facade attach` to one more agent, an Enter every 13 keys;
//! - starts: `start -d` of one more agent, until Idle, then `stop`.
//!
//! Every `--sample-seconds` (30) the Facade processes' memory, threads and handles, the home's
//! disk use, and the operations so far are sampled (`stress.load`; samples in the first
//! `--warmup-seconds` are marked as warm-up). After the load, every message must have been
//! submitted exactly once (`stress.delivery`). Then `--rest-seconds` (20 minutes) without load are
//! sampled the same way (`stress.rest`), whose summary gives the slope per hour.
//! `stress.slope-per-10k-ops` holds each value's slope per 10,000 operations after the warm-up,
//! and `stress.operations` the operations of each kind with their rates per hour. Timed samples of
//! the operations (every tenth message and key, every `send -w` and start) go to `stress.*` cells.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::*;

/// The values whose growth per 10,000 operations is reported.
const GROWTH: &[&str] = &[
    "total_mb",
    "daemon_mb",
    "keeper_mb",
    "relays_mb",
    "daemon_threads",
    "daemon_handles",
    "keeper_threads",
    "keeper_handles",
    "db_mb",
    "screens_mb",
    "logs_mb",
    "home_mb",
];

#[derive(Default)]
struct Counts {
    send_message: AtomicU64,
    send_w: AtomicU64,
    keys: AtomicU64,
    starts: AtomicU64,
    failures: AtomicU64,
}

impl Counts {
    fn kinds(&self) -> [(&'static str, u64); 4] {
        [
            ("send_message", self.send_message.load(Ordering::Relaxed)),
            ("send_w", self.send_w.load(Ordering::Relaxed)),
            ("keys", self.keys.load(Ordering::Relaxed)),
            ("starts", self.starts.load(Ordering::Relaxed)),
        ]
    }

    fn total(&self) -> u64 {
        self.kinds().iter().map(|(_, n)| n).sum()
    }
}

fn add(recorder: &Mutex<&mut Recorder>, sample: Sample) {
    recorder
        .lock()
        .unwrap()
        .add(&sample)
        .expect("the sample is written");
}

/// What the fake CLIs submitted, read as their log grows: how many times each load token.
struct Tally {
    path: PathBuf,
    offset: u64,
    partial: Vec<u8>,
    seen: HashMap<String, u32>,
}

impl Tally {
    fn new(path: &Path) -> Tally {
        Tally {
            path: path.to_path_buf(),
            offset: 0,
            partial: Vec::new(),
            seen: HashMap::new(),
        }
    }

    /// Reads what the log gained: the number of distinct tokens seen so far.
    fn update(&mut self) -> usize {
        let Ok(mut file) = std::fs::File::open(&self.path) else {
            return self.seen.len();
        };
        if file.seek(SeekFrom::Start(self.offset)).is_err() {
            return self.seen.len();
        }
        let mut more = Vec::new();
        let read = file.read_to_end(&mut more).unwrap_or(0);
        self.offset += read as u64;
        self.partial.extend_from_slice(&more);
        while let Some(end) = self.partial.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = self.partial.drain(..=end).collect();
            let Ok(entry) = facade_scenarios::serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            for text in entry["text"].as_str().unwrap_or_default().lines() {
                let text = text.trim_end();
                if text.starts_with("perf-s") {
                    *self.seen.entry(text.to_string()).or_default() += 1;
                }
            }
        }
        self.seen.len()
    }
}

/// The size of everything under `folder`, in MB.
fn folder_mb(folder: &Path) -> f64 {
    fn bytes(folder: &Path) -> u64 {
        std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| match entry.metadata() {
                Ok(meta) if meta.is_dir() => bytes(&entry.path()),
                Ok(meta) => meta.len(),
                Err(_) => 0,
            })
            .sum()
    }
    bytes(folder) as f64 / (1024.0 * 1024.0)
}

/// Memory, threads and handles of the Facade processes, the home's disk use, and the operations.
fn load_parts(bench: &Bench, counts: &Counts) -> Map<String, Value> {
    let mut parts = usage_parts(&bench.home);
    let framework = bench.home.path.join("framework");
    let db: f64 = ["facade.db", "facade.db-wal", "facade.db-shm"]
        .iter()
        .filter_map(|name| std::fs::metadata(framework.join(name)).ok())
        .map(|meta| meta.len() as f64 / (1024.0 * 1024.0))
        .sum();
    parts.insert("db_mb".into(), json!(db));
    parts.insert(
        "screens_mb".into(),
        json!(folder_mb(&framework.join("screens"))),
    );
    parts.insert("logs_mb".into(), json!(folder_mb(&framework.join("logs"))));
    parts.insert("runs_mb".into(), json!(folder_mb(&framework.join("runs"))));
    parts.insert("home_mb".into(), json!(folder_mb(&bench.home.path)));
    for (kind, n) in counts.kinds() {
        parts.insert(format!("ops_{kind}"), json!(n));
    }
    parts.insert("ops_total".into(), json!(counts.total()));
    parts.insert(
        "failures".into(),
        json!(counts.failures.load(Ordering::Relaxed)),
    );
    parts
}

pub(super) fn stress(options: &SuiteOptions, recorder: &mut Recorder) {
    let bench = Bench::new(options, "perfstress");
    let suite = options.suite.as_str();
    let mut wire = Wire::open(&bench.home);
    let agents: Vec<Agent> = (0..options.load_agents)
        .map(|k| bench.start_idle(&mut wire, &format!("load{k}")))
        .collect();
    let typed = bench.start_idle(&mut wire, "typed");
    drop(wire);
    let counts = Counts::default();
    let stop = AtomicBool::new(false);
    let tally = Mutex::new(Tally::new(&bench.home.fake_log));
    let sent: Mutex<Vec<String>> = Mutex::default();
    let recorder = Mutex::new(recorder);
    let load = Duration::from_secs(options.load_seconds);
    let every = Duration::from_secs(options.sample_seconds);
    let began = Instant::now();
    println!(
        "== load: {} agents for {} s",
        options.load_agents, options.load_seconds
    );
    let mut points: Vec<Map<String, Value>> = Vec::new();
    std::thread::scope(|scope| {
        scope.spawn(|| messages(&bench, &agents, &counts, &stop, &recorder, &tally, &sent));
        scope.spawn(|| keys(&bench, &typed, &counts, &stop, &recorder));
        scope.spawn(|| starts(&bench, &counts, &stop, &recorder));
        let mut round = 0;
        let mut cpu_at = cpu_now(&bench);
        while began.elapsed() < load {
            std::thread::sleep(
                (began + every * (round + 1)).saturating_duration_since(Instant::now()),
            );
            let mut parts = load_parts(&bench, &counts);
            let now = cpu_now(&bench);
            if let (Some(before), Some(after)) = (cpu_at, now) {
                let cpu = 100.0 * (after.1 - before.1) / (after.0 - before.0).as_secs_f64();
                parts.insert("daemon_cpu_percent".into(), json!(cpu));
            }
            cpu_at = now;
            let warm = began.elapsed() < Duration::from_secs(options.warmup_seconds);
            parts.insert("warmup".into(), json!(warm));
            if !warm {
                points.push(parts.clone());
            }
            add(
                &recorder,
                resource_sample(suite, "stress.load", 1, round, parts),
            );
            round += 1;
            if round % 10 == 0 {
                println!(
                    "  {} s: {} operations",
                    began.elapsed().as_secs(),
                    counts.total()
                );
            }
        }
        stop.store(true, Ordering::Relaxed);
    });
    let load_took = began.elapsed().as_secs_f64();

    // Every message submitted exactly once, once the last have had time to arrive.
    let sent = sent.into_inner().unwrap();
    let mut tally = tally.into_inner().unwrap();
    wait_until(secs(60), || tally.update() >= sent.len());
    let missing = sent
        .iter()
        .filter(|token| !tally.seen.contains_key(*token))
        .count();
    let repeated = tally.seen.values().filter(|n| **n > 1).count();
    let mut delivery = resource_sample(suite, "stress.delivery", 1, 0, Map::new())
        .part("sent", sent.len())
        .part("missing", missing)
        .part("repeated", repeated);
    if missing > 0 || repeated > 0 {
        delivery = delivery.failed(format!(
            "{missing} of {} messages not submitted, {repeated} submitted more than once",
            sent.len()
        ));
    }
    let recorder = recorder.into_inner().unwrap();
    record(recorder, delivery);

    let mut operations = Map::new();
    for (kind, n) in counts.kinds() {
        operations.insert(kind.to_string(), json!(n));
        operations.insert(
            format!("{kind}_per_hour"),
            json!(n as f64 * 3600.0 / load_took),
        );
    }
    operations.insert("total".into(), json!(counts.total()));
    operations.insert(
        "failures".into(),
        json!(counts.failures.load(Ordering::Relaxed)),
    );
    operations.insert("load_seconds".into(), json!(load_took));
    record(
        recorder,
        resource_sample(suite, "stress.operations", 1, 0, operations),
    );

    let mut growth = Map::new();
    for key in GROWTH {
        let xy: Vec<(f64, f64)> = points
            .iter()
            .filter_map(|parts| Some((parts["ops_total"].as_f64()?, parts.get(*key)?.as_f64()?)))
            .collect();
        if let Some(per_op) = slope(&xy) {
            growth.insert((*key).into(), json!(per_op * 10_000.0));
        }
    }
    record(
        recorder,
        resource_sample(suite, "stress.slope-per-10k-ops", 1, 0, growth),
    );

    println!("== rest: {} s", options.rest_seconds);
    let rested = Instant::now();
    let mut round = 0;
    while rested.elapsed() < Duration::from_secs(options.rest_seconds) {
        std::thread::sleep(
            (rested + every * (round + 1)).saturating_duration_since(Instant::now()),
        );
        let parts = load_parts(&bench, &counts);
        record(
            recorder,
            resource_sample(suite, "stress.rest", 1, round, parts),
        );
        round += 1;
    }
}

/// The daemon's CPU time so far, and when it was read.
fn cpu_now(bench: &Bench) -> Option<(Instant, f64)> {
    let pid = bench.home.lock_record("daemon")?.0;
    Some((Instant::now(), perf::cpu_seconds(pid)))
}

/// Messages to every load agent in turn, no more than two rounds ahead of their delivery.
fn messages(
    bench: &Bench,
    agents: &[Agent],
    counts: &Counts,
    stop: &AtomicBool,
    recorder: &Mutex<&mut Recorder>,
    tally: &Mutex<Tally>,
    sent: &Mutex<Vec<String>>,
) {
    let suite = bench.options.suite.as_str();
    let mut guest = Guest::open(bench);
    let mut round: u32 = 0;
    while !stop.load(Ordering::Relaxed) {
        for (k, agent) in agents.iter().enumerate() {
            let token = format!("perf-s-{round}-{k}");
            let since = now_ns();
            let began = Instant::now();
            let answer = guest.call("send_message", json!({ "to": agent.id, "text": token }));
            let t = ms_since(began);
            counts.send_message.fetch_add(1, Ordering::Relaxed);
            sent.lock().unwrap().push(token);
            let ok = answer["status"] == "success";
            if !ok {
                counts.failures.fetch_add(1, Ordering::Relaxed);
            }
            if round.is_multiple_of(10) || !ok {
                let mut sample = Sample::new(suite, "stress.send_message", 1, round).total(t);
                sample.at_ns = since;
                if !ok {
                    sample = sample.failed(format!("send_message: {answer}"));
                }
                add(recorder, sample);
            }
        }
        if round.is_multiple_of(10) {
            let agent = &agents[round as usize / 10 % agents.len()];
            let token = format!("perf-sw-{round}");
            let since = now_ns();
            let (t, output) = bench.timed(&["send", "-w", &agent.id, &token]);
            counts.send_w.fetch_add(1, Ordering::Relaxed);
            sent.lock().unwrap().push(token);
            let mut sample = Sample::new(suite, "stress.send-w", 1, round).total(t);
            sample.at_ns = since;
            if !output.status.success() {
                counts.failures.fetch_add(1, Ordering::Relaxed);
                sample = sample.failed(format!("send -w: {}", stderr(&output).trim()));
            }
            add(recorder, sample);
        }
        round += 1;
        // At most two rounds in flight.
        let ahead = 2 * agents.len();
        let until = Instant::now() + secs(30);
        while !stop.load(Ordering::Relaxed) && Instant::now() < until {
            let delivered = tally.lock().unwrap().update();
            if sent.lock().unwrap().len() <= delivered + ahead {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Keystroke echo through `facade attach`, an Enter every 13 keys.
fn keys(
    bench: &Bench,
    agent: &Agent,
    counts: &Counts,
    stop: &AtomicBool,
    recorder: &Mutex<&mut Recorder>,
) {
    let suite = bench.options.suite.as_str();
    let term = attach_terminal(bench, agent);
    let mut draft = String::new();
    clear_input(&term, &mut draft);
    let mut n: u32 = 0;
    while !stop.load(Ordering::Relaxed) {
        let key = b'a' + (n % 26) as u8;
        let (t, since) = echo(&term, &mut draft, key);
        counts.keys.fetch_add(1, Ordering::Relaxed);
        if t.is_none() {
            counts.failures.fetch_add(1, Ordering::Relaxed);
        }
        if n.is_multiple_of(10) || t.is_none() {
            let mut sample = Sample::new(suite, "stress.echo", 1, n);
            sample.at_ns = since;
            sample = match t {
                Some(ms) => sample.total(ms),
                None => sample.failed("no echo"),
            };
            add(recorder, sample);
        }
        n += 1;
        if n.is_multiple_of(13) || t.is_none() {
            clear_input(&term, &mut draft);
        }
    }
    term.send(b"\x1d");
    std::thread::sleep(Duration::from_millis(300));
}

/// Starts an agent until it is Idle, stops it, and again.
fn starts(bench: &Bench, counts: &Counts, stop: &AtomicBool, recorder: &Mutex<&mut Recorder>) {
    let suite = bench.options.suite.as_str();
    let mut wire = Wire::open(&bench.home);
    let mut n: u32 = 0;
    while !stop.load(Ordering::Relaxed) {
        let since = now_ns();
        let began = Instant::now();
        let mut sample = Sample::new(suite, "stress.start-d", 1, n);
        sample.at_ns = since;
        match bench.start(&format!("cycle{n}")) {
            Ok((agent, _)) => {
                sample = if wait_idle(&mut wire, &agent.id, secs(30)) {
                    sample.total(ms_since(began))
                } else {
                    sample.failed("not idle within 30 s")
                };
                let (_, output) = bench.timed(&["stop", &agent.id]);
                if !output.status.success() {
                    sample = sample.failed(format!("stop: {}", stderr(&output).trim()));
                }
            }
            Err(err) => sample = sample.failed(err),
        }
        counts.starts.fetch_add(1, Ordering::Relaxed);
        if !sample.ok {
            counts.failures.fetch_add(1, Ordering::Relaxed);
        }
        add(recorder, sample);
        n += 1;
    }
}
