//! `--soak-seconds N` on the one level of `--suite ramp --real --levels L`: the level's agents kept
//! busy for N seconds, then `--idle-after-seconds` (1200) with the agents still running.
//!
//! - Each agent has a sender of its own: "count from 1 to 300" with a token of its own, answered once
//!   submitted, then the agent until its turn ends, and at once the next message. A failed or
//!   repeated receipt, an Error, a turn longer than `--busy-timeout` is a fault, printed as it
//!   happens; that agent's sender stops. One waiting for the person, or showing an external limit,
//!   stops its sender without a fault.
//! - Keys are echoed through `facade attach` to the probe the whole time.
//! - Every second: daemon and keeper memory, threads and handles, the relays' memory, and the
//!   operations so far (sends, turns, keys); the home's disk use (database, screens, logs, all)
//!   every 10 s. Samples in the first `--warmup-seconds` (300) are marked as warm-up.
//! - At the end of the soak, each token is counted in the user records of the sessions the CLIs
//!   saved: once confirms its delivery; missing or more than once is listed.
//!
//! Cells: `ramp.real.soak.delivery`, `.turn`, `.echo` (every tenth key, and every key not echoed),
//! `ramp.real.soak` and `ramp.real.idle-after` (the samples), `ramp.real.soak.operations`, and the
//! slopes per hour of both phases and per 10,000 operations of the soak after the warm-up.
//! `soak.md` sums it up.

use std::sync::atomic::{AtomicU8, AtomicU64};

use super::*;

/// The values whose growth is reported.
const GROWTH: &[&str] = &[
    "facade_mb",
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
struct Ops {
    sends: AtomicU64,
    turns: AtomicU64,
    keys: AtomicU64,
}

impl Ops {
    fn total(&self) -> u64 {
        self.sends.load(Ordering::Relaxed)
            + self.turns.load(Ordering::Relaxed)
            + self.keys.load(Ordering::Relaxed)
    }
}

/// What the senders found, kept as they go.
#[derive(Default)]
struct Found {
    faults: Vec<String>,
    waiting: Vec<String>,
    limits: Vec<String>,
    failed: usize,
    repeated: usize,
    hangs: Vec<String>,
    errors: Vec<String>,
    delivery: Vec<f64>,
    turn_ms: Vec<f64>,
    /// Each agent's tokens, in order.
    tokens: Vec<Vec<String>>,
}

fn token(k: usize, n: u64) -> String {
    format!("perf-soak-{k}-{n}-x")
}

fn add(recorder: &Mutex<&mut Recorder>, sample: Sample) {
    record(&mut recorder.lock().unwrap(), sample);
}

fn fault(found: &Mutex<Found>, text: String) {
    println!("FAULT at unix {:.3}: {text}", wall_seconds());
    found.lock().unwrap().faults.push(text);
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

fn disk(ramp: &Ramp) -> Map<String, Value> {
    let framework = ramp.home.join("framework");
    let db: f64 = ["facade.db", "facade.db-wal", "facade.db-shm"]
        .iter()
        .filter_map(|name| std::fs::metadata(framework.join(name)).ok())
        .map(|meta| meta.len() as f64 / (1024.0 * 1024.0))
        .sum();
    let mut parts = Map::new();
    parts.insert("db_mb".into(), json!(db));
    parts.insert(
        "screens_mb".into(),
        json!(folder_mb(&framework.join("screens"))),
    );
    parts.insert("logs_mb".into(), json!(folder_mb(&framework.join("logs"))));
    parts.insert("home_mb".into(), json!(folder_mb(&ramp.home)));
    parts
}

/// One sample: Facade's processes, the disk use (taken every 10 s, the last one in between),
/// and the operations so far.
fn look(
    ramp: &Ramp,
    watched: &[(String, i32)],
    ops: &Ops,
    disk_last: &mut Map<String, Value>,
    round: u64,
    began: Instant,
) -> Map<String, Value> {
    let mut parts = Map::new();
    let mut facade = 0.0;
    for service in ["daemon", "keeper"] {
        if let Some(pid) = ramp.pid(service) {
            let usage = perf::usage(pid);
            if usage.mb.is_finite() {
                facade += usage.mb;
            }
            parts.extend(usage.parts(service));
        }
    }
    let parents = perf::process_parents();
    let (mut relays, mut relays_mb) = (0, 0.0);
    for (_, pid) in watched {
        for p in perf::process_tree(&parents, *pid) {
            if perf::process_name(p).is_some_and(|name| name.starts_with("facade-mcp")) {
                let mb = perf::memory_mb(p);
                if mb.is_finite() {
                    relays += 1;
                    relays_mb += mb;
                }
            }
        }
    }
    parts.insert("relays".into(), json!(relays));
    parts.insert("relays_mb".into(), json!(relays_mb));
    parts.insert("facade_mb".into(), json!(facade + relays_mb));
    if round.is_multiple_of(10) {
        *disk_last = disk(ramp);
    }
    parts.extend(disk_last.clone());
    parts.insert("ops_sends".into(), json!(ops.sends.load(Ordering::Relaxed)));
    parts.insert("ops_turns".into(), json!(ops.turns.load(Ordering::Relaxed)));
    parts.insert("ops_keys".into(), json!(ops.keys.load(Ordering::Relaxed)));
    parts.insert("ops_total".into(), json!(ops.total()));
    parts.insert("seconds".into(), json!(began.elapsed().as_secs_f64()));
    parts
}

/// One agent's sender until `deadline`: a message, its turn, the next.
#[allow(clippy::too_many_arguments)]
fn drive(
    ramp: &Ramp,
    k: usize,
    agent: &RealAgent,
    deadline: Instant,
    ops: &Ops,
    found: &Mutex<Found>,
    recorder: &Mutex<&mut Recorder>,
) {
    let suite = ramp.options.suite.as_str();
    let cli = &ramp.clis[agent.cli].cli;
    let mut wire = Wire::open_socket(&ramp.socket()).expect("the ramp's daemon listens");
    let busy_timeout = Duration::from_secs(ramp.options.busy_timeout_seconds);
    let mut n = 0u64;
    while Instant::now() < deadline {
        let token = token(k, n);
        let at = Instant::now();
        let answer = wire.call(
            "agent.send",
            json!({
                "to": agent.id, "text": format!("{token}\n{COUNT}"), "wait_for": "delivery",
                "time_left_ms": 300_000,
            }),
        );
        let ms = ms_since(at);
        ops.sends.fetch_add(1, Ordering::Relaxed);
        let sample = Sample::new(suite, "ramp.real.soak.delivery", k as u32 + 1, n as u32)
            .total(ms)
            .part("agent", agent.name.clone());
        if let Some(problem) = receipt_problem(&answer) {
            add(recorder, sample.failed(problem.clone()));
            {
                let mut f = found.lock().unwrap();
                if problem == "repeated" {
                    f.repeated += 1;
                } else {
                    f.failed += 1;
                }
            }
            fault(
                found,
                format!("{} ({cli}) message {n} ({token}): {problem}", agent.name),
            );
            return;
        }
        add(recorder, sample);
        {
            let mut f = found.lock().unwrap();
            f.delivery.push(ms);
            f.tokens[k].push(token.clone());
        }
        // Its turn: working, then Idle or Just done again. A turn too quick to be seen working
        // counts once 15 s have passed without it.
        let began = Instant::now();
        let mut working = false;
        loop {
            let state = wire.call("agent.inspect", json!({ "target": agent.id }))["result"]
                ["agent"]["state"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            match state.as_str() {
                "idle" | "just_done" if working || began.elapsed() >= secs(15) => break,
                "idle" | "just_done" => {}
                "waiting_for_you" => {
                    println!(
                        "{} ({cli}) waits for the person; its sender stops",
                        agent.name
                    );
                    found.lock().unwrap().waiting.push(agent.name.clone());
                    return;
                }
                "error" | "ended" => {
                    let detail = error_detail(&mut wire, &agent.id);
                    let kind = classify(&ramp.screen(&agent.id, 60));
                    let text = format!(
                        "{} ({cli}) {state} after message {n}, {:.1} s into its turn ({kind}): {detail}",
                        agent.name,
                        began.elapsed().as_secs_f64()
                    );
                    found.lock().unwrap().errors.push(text.clone());
                    fault(found, text);
                    return;
                }
                _ => {
                    working = true;
                    if began.elapsed() >= busy_timeout {
                        let text = format!(
                            "{} ({cli}) still {state} {} s after message {n}",
                            agent.name,
                            busy_timeout.as_secs()
                        );
                        found.lock().unwrap().hangs.push(text.clone());
                        fault(found, text);
                        return;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        let turn = ms_since(began);
        ops.turns.fetch_add(1, Ordering::Relaxed);
        found.lock().unwrap().turn_ms.push(turn);
        add(
            recorder,
            Sample::new(suite, "ramp.real.soak.turn", k as u32 + 1, n as u32)
                .total(turn)
                .part("agent", agent.name.clone())
                .part("seen_working", working),
        );
        // A quota or throttle that ended the turn: an external limit, not Facade's.
        if classify(&ramp.screen(&agent.id, 40)) == "rate limit" {
            let text = format!("{} ({cli}): external limit after message {n}", agent.name);
            println!("{text}; its sender stops");
            found.lock().unwrap().limits.push(text);
            return;
        }
        n += 1;
    }
}

/// Each token counted in the user records of the sessions the CLIs saved since `since`.
fn session_counts(
    ramp: &Ramp,
    busy: &[RealAgent],
    since: std::time::SystemTime,
) -> HashMap<String, usize> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_default();
    let mut folders: Vec<PathBuf> = Vec::new();
    for agent in busy {
        for folder in &ramp.clis[agent.cli].transcripts {
            let folder = home.join(folder);
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
    }
    let mut counts: HashMap<String, usize> = HashMap::new();
    for file in changed_files(&folders, since) {
        let Ok(bytes) = std::fs::read(&file) else {
            continue;
        };
        for line in String::from_utf8_lossy(&bytes).lines() {
            if !line.contains("perf-soak-") || !user_record(line) {
                continue;
            }
            // One count per token per record.
            let mut seen: Vec<&str> = Vec::new();
            for (at, _) in line.match_indices("perf-soak-") {
                if let Some(end) = line[at..].find("-x") {
                    let token = &line[at..at + end + 2];
                    if !seen.contains(&token) {
                        seen.push(token);
                    }
                }
            }
            for token in seen {
                *counts.entry(token.to_string()).or_default() += 1;
            }
        }
    }
    counts
}

/// Growth of each value per unit of `x` (`seconds` or `ops_total`), over the samples given.
fn growth(samples: &[Map<String, Value>], x: &str, scale: f64) -> Map<String, Value> {
    let mut out = Map::new();
    for key in GROWTH {
        let xy: Vec<(f64, f64)> = samples
            .iter()
            .filter_map(|parts| Some((parts.get(x)?.as_f64()?, parts.get(*key)?.as_f64()?)))
            .collect();
        if let Some(per) = slope(&xy) {
            out.insert((*key).into(), json!(per * scale));
        }
    }
    out
}

/// The soak and the idle after it; the row gets what the level table shows, and the result is
/// the line the ramp stops with.
pub(super) fn soak(
    ramp: &Ramp,
    row: &mut Row,
    busy: &[RealAgent],
    probe: &RealAgent,
    recorder: &mut Recorder,
    level: usize,
) -> String {
    let options = ramp.options;
    let suite = options.suite.as_str();
    let watched = {
        let mut wire = Wire::open_socket(&ramp.socket()).expect("the ramp's daemon listens");
        let mut all = busy.to_vec();
        all.push(probe.clone());
        agent_pids(&mut wire, &all, ramp.clis)
    };
    let ops = Ops::default();
    let found = Mutex::new(Found {
        tokens: vec![Vec::new(); busy.len()],
        ..Found::default()
    });
    // 0 soak, 1 idle after it, 2 done.
    let phase = AtomicU8::new(0);
    let echoing = AtomicBool::new(true);
    let began = Instant::now();
    let since = std::time::SystemTime::now() - Duration::from_secs(5);
    let deadline = began + Duration::from_secs(options.soak_seconds);
    println!(
        "== soak: {} agents for {} s, then {} s idle",
        busy.len(),
        options.soak_seconds,
        options.idle_after_seconds
    );
    let recorder = Mutex::new(recorder);
    let (soaked, idled, echo_failed, echoes) = std::thread::scope(|scope| {
        // The sampler, every second through both phases.
        let sampler = scope.spawn(|| {
            let (mut soaked, mut idled) = (Vec::new(), Vec::new());
            let mut disk_last = Map::new();
            let mut round = 0u64;
            let mut idle_round = 0u32;
            loop {
                let now = phase.load(Ordering::Relaxed);
                if now == 2 {
                    break;
                }
                let at = Instant::now();
                let mut parts = look(ramp, &watched, &ops, &mut disk_last, round, began);
                if now == 0 {
                    let warm = began.elapsed() < Duration::from_secs(options.warmup_seconds);
                    parts.insert("warmup".into(), json!(warm));
                    add(
                        &recorder,
                        resource_sample(suite, "ramp.real.soak", 1, round as u32, parts.clone()),
                    );
                    if !warm {
                        soaked.push(parts);
                    }
                } else {
                    add(
                        &recorder,
                        resource_sample(
                            suite,
                            "ramp.real.idle-after",
                            1,
                            idle_round,
                            parts.clone(),
                        ),
                    );
                    idled.push(parts);
                    idle_round += 1;
                }
                round += 1;
                std::thread::sleep((at + secs(1)).saturating_duration_since(Instant::now()));
            }
            (soaked, idled)
        });
        // Keys to the probe through `facade attach`.
        let echo = scope.spawn(|| {
            let mut failed = 0usize;
            let mut times = Vec::new();
            let opened = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                TestTerminal::spawn(&mut ramp.facade(&["attach", &probe.id]), 120, 40)
            }));
            let Ok(mut term) = opened else {
                fault(&found, "the probe's attach did not open".into());
                return (1, times);
            };
            std::thread::sleep(Duration::from_millis(1500));
            let mut n = 0u32;
            while echoing.load(Ordering::Relaxed) {
                let key = b'a' + (n % 20) as u8;
                let from = term.output_len();
                let at = Instant::now();
                term.send(&[key]);
                let seen = term.wait_for_bytes(from, &[key], secs(10));
                ops.keys.fetch_add(1, Ordering::Relaxed);
                let sample = Sample::new(suite, "ramp.real.soak.echo", 1, n);
                if seen {
                    let ms = ms_since(at);
                    times.push(ms);
                    if n.is_multiple_of(10) {
                        add(&recorder, sample.total(ms));
                    }
                } else {
                    failed += 1;
                    add(&recorder, sample.failed("no echo within 10 s"));
                    if failed <= 5 {
                        fault(
                            &found,
                            format!("key {n} to the probe not echoed within 10 s"),
                        );
                    }
                }
                n += 1;
                if n.is_multiple_of(20) {
                    // Never submitted: the draft goes again.
                    term.send(&[0x7f; 20]);
                    std::thread::sleep(Duration::from_millis(200));
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            term.send(&vec![0x7f; (n % 20) as usize]);
            term.send(b"\x1d");
            let _ = term.wait_exit(Duration::from_millis(500));
            (failed, times)
        });
        std::thread::scope(|senders| {
            for (k, agent) in busy.iter().enumerate() {
                let (ops, found, recorder) = (&ops, &found, &recorder);
                senders.spawn(move || drive(ramp, k, agent, deadline, ops, found, recorder));
            }
        });
        println!(
            "== soak done after {:.0} s; idle",
            began.elapsed().as_secs_f64()
        );
        echoing.store(false, Ordering::Relaxed);
        let (echo_failed, echoes) = echo.join().unwrap_or_default();
        phase.store(1, Ordering::Relaxed);
        std::thread::sleep(Duration::from_secs(options.idle_after_seconds));
        phase.store(2, Ordering::Relaxed);
        let (soaked, idled) = sampler.join().unwrap_or_default();
        (soaked, idled, echo_failed, echoes)
    });
    let recorder = recorder.into_inner().unwrap();
    let mut found = found.into_inner().unwrap();

    // Exactly once, from the CLIs' own sessions.
    let counts = session_counts(ramp, busy, since);
    let (mut once, mut missing, mut more) = (0usize, Vec::new(), Vec::new());
    for (k, tokens) in found.tokens.iter().enumerate() {
        for token in tokens {
            match counts.get(token).copied().unwrap_or(0) {
                1 => once += 1,
                0 => missing.push(format!("{} {token}", busy[k].name)),
                n => more.push(format!("{} {token}: {n}", busy[k].name)),
            }
        }
    }
    let sent: usize = found.tokens.iter().map(Vec::len).sum();

    let took = |phase: &[Map<String, Value>]| {
        phase
            .iter()
            .filter_map(|parts| parts.get("seconds")?.as_f64())
            .fold((f64::MAX, 0.0f64), |(lo, hi), s| (lo.min(s), hi.max(s)))
    };
    let soak_seconds = options.soak_seconds as f64;
    let mut operations = Map::new();
    for (kind, n) in [
        ("sends", ops.sends.load(Ordering::Relaxed)),
        ("turns", ops.turns.load(Ordering::Relaxed)),
        ("keys", ops.keys.load(Ordering::Relaxed)),
    ] {
        operations.insert(kind.into(), json!(n));
        operations.insert(
            format!("{kind}_per_hour"),
            json!(n as f64 * 3600.0 / soak_seconds),
        );
    }
    operations.insert("total".into(), json!(ops.total()));
    operations.insert("faults".into(), json!(found.faults.len()));
    operations.insert("sessions_once".into(), json!(once));
    operations.insert("sessions_missing".into(), json!(missing.len()));
    operations.insert("sessions_more".into(), json!(more.len()));
    record(
        recorder,
        resource_sample(suite, "ramp.real.soak.operations", 1, 0, operations),
    );
    let per_hour_soak = growth(&soaked, "seconds", 3600.0);
    let per_10k = growth(&soaked, "ops_total", 10_000.0);
    let per_hour_idle = growth(&idled, "seconds", 3600.0);
    for (cell, parts) in [
        ("ramp.real.soak.slope-per-hour", &per_hour_soak),
        ("ramp.real.soak.slope-per-10k-ops", &per_10k),
        ("ramp.real.idle-after.slope-per-hour", &per_hour_idle),
    ] {
        record(recorder, resource_sample(suite, cell, 1, 0, parts.clone()));
    }

    // The level's row, for ramp.md.
    row.delivery.append(&mut found.delivery);
    row.turn_ms.append(&mut found.turn_ms);
    row.echo.extend(echoes.iter().copied());
    row.echo_failed += echo_failed;
    row.failed += found.failed;
    row.repeated += found.repeated;
    row.hangs.append(&mut found.hangs);
    row.errors.append(&mut found.errors);
    for name in &found.waiting {
        if !row.waiting.contains(name) {
            row.waiting.push(name.clone());
        }
    }
    row.findings.append(&mut found.limits);
    row.transcript_once += once;
    row.transcript_other.extend(missing.iter().cloned());
    row.transcript_other.extend(more.iter().cloned());

    let value = |parts: &[Map<String, Value>], key: &str, at_end: bool| {
        let values: Vec<f64> = parts.iter().filter_map(|p| p.get(key)?.as_f64()).collect();
        if at_end {
            values.last().copied()
        } else {
            values.first().copied()
        }
    };
    let mut text = format!(
        "# Soak at {level} agents\n\n{} agents busy for {} s (warm-up {} s left out of the slopes), then {} s idle with \
         the agents running.\n\nOperations: {} sends, {} turns, {} echo keys; {} in all.\n\nFaults: {}\n",
        busy.len(),
        options.soak_seconds,
        options.warmup_seconds,
        options.idle_after_seconds,
        ops.sends.load(Ordering::Relaxed),
        ops.turns.load(Ordering::Relaxed),
        ops.keys.load(Ordering::Relaxed),
        ops.total(),
        if found.faults.is_empty() {
            "none".to_string()
        } else {
            format!("{}\n\n- {}", found.faults.len(), found.faults.join("\n- "))
        },
    );
    text.push_str(&format!(
        "\nSessions: {sent} messages sent; once {once}, missing {}, more than once {}.\n",
        missing.len(),
        more.len()
    ));
    for line in missing.iter().chain(&more).take(40) {
        text.push_str(&format!("- {line}\n"));
    }
    if !found.waiting.is_empty() || !row.findings.is_empty() {
        text.push_str(&format!(
            "\nStopped without a fault: waiting for the person {:?}; findings {:?}\n",
            found.waiting, row.findings
        ));
    }
    let (soak_from, soak_to) = took(&soaked);
    text.push_str(&format!(
        "\n| Value | Soak start ({soak_from:.0} s) | Soak end ({soak_to:.0} s) | Idle end | Per hour, soak | \
         Per 10,000 operations | Per hour, idle |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: |\n"
    ));
    let shown2 = |v: Option<f64>| v.map_or("–".to_string(), |v| format!("{v:.2}"));
    for key in GROWTH {
        let slope_of = |parts: &Map<String, Value>| parts.get(*key).and_then(Value::as_f64);
        text.push_str(&format!(
            "| {key} | {} | {} | {} | {} | {} | {} |\n",
            shown2(value(&soaked, key, false)),
            shown2(value(&soaked, key, true)),
            shown2(value(&idled, key, true)),
            shown2(slope_of(&per_hour_soak)),
            shown2(slope_of(&per_10k)),
            shown2(slope_of(&per_hour_idle)),
        ));
    }
    let _ = std::fs::write(ramp.out.join("soak.md"), &text);
    println!("{text}");
    if found.faults.is_empty() {
        format!(
            "soak at {level} agents ran {} s with no fault",
            options.soak_seconds
        )
    } else {
        format!(
            "soak at {level} agents: {} faults, first: {}",
            found.faults.len(),
            found.faults[0]
        )
    }
}
