//! `--suite ramp`: a machine's limits. Agents are added in levels (`--levels`, by default 10, 50,
//! 100, 200, 400 and doubling on) under one load (`--load`):
//!
//! - `heavy`: every agent is the stand-in printing a line every `--print-ms` (500), and gets a
//!   guest's MCP message every `--message-every-ms` (3000), in turn;
//! - `flood`: every agent prints at full speed (`facade-fakecli --flood`), and one more stand-in
//!   takes the messages, one every `--message-every-ms` divided by ten.
//!
//! Each level is held `--hold-seconds` (180) once its agents run, while keys are echoed through
//! `facade attach` to the quiet stand-in, messages are timed from their send to the stand-in's
//! submission (its log's time), each counted exactly once, and the Facade processes are sampled
//! every 5 s. Under `heavy`, each level then measures throughput: one guest sending to every agent
//! at once, and up to 100 guests sending one message each at the same moment.
//!
//! It stops at once on a failed or repeated message, a start that fails, or an agent not Idle
//! within a minute; on echo p95 over `--echo-budget-ms` (16) or message p95 over
//! `--message-budget-ms` (1000), it goes one level further and stops. What stopped it, with the
//! error, goes in the manifest (`ramp_stop`), as do the machine's limits. After the last level
//! every agent is stopped and memory is sampled every 5 s for `--cooldown-seconds` (300).
//! `ramp.md` in the output folder has one row per level.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;

/// Messages sent during a level, by token: when they were sent, in ms since 1970.
type Sent = Mutex<HashMap<String, f64>>;

fn wall_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64() * 1000.0)
}

/// The fake CLIs' submissions of ramp tokens, read as their log grows: for each, how many times
/// and when first (the log's ms since 1970).
struct Submitted {
    path: PathBuf,
    offset: u64,
    partial: Vec<u8>,
    seen: HashMap<String, (u32, f64)>,
}

impl Submitted {
    fn new(path: &Path) -> Submitted {
        Submitted {
            path: path.to_path_buf(),
            offset: 0,
            partial: Vec::new(),
            seen: HashMap::new(),
        }
    }

    fn update(&mut self) {
        let Ok(mut file) = std::fs::File::open(&self.path) else {
            return;
        };
        if file.seek(SeekFrom::Start(self.offset)).is_err() {
            return;
        }
        let mut more = Vec::new();
        self.offset += file.read_to_end(&mut more).unwrap_or(0) as u64;
        self.partial.extend_from_slice(&more);
        while let Some(end) = self.partial.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = self.partial.drain(..=end).collect();
            let Ok(entry) = facade_scenarios::serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            let at = entry["at"].as_f64().unwrap_or(0.0);
            for text in entry["text"].as_str().unwrap_or_default().lines() {
                let text = text.trim_end();
                if text.starts_with("perf-r") {
                    let seen = self.seen.entry(text.to_string()).or_insert((0, at));
                    seen.0 += 1;
                }
            }
        }
    }
}

/// The machine's own limits, for what stops the ramp.
fn limits(bench: &Bench) -> Value {
    // Only Unix has limits to add.
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut limits = Map::new();
    #[cfg(unix)]
    {
        let shell = |command: &str| {
            Command::new("sh")
                .args(["-c", command])
                .output()
                .ok()
                .map(|out| stdout(&out).trim().to_string())
        };
        limits.insert("ulimit_n".into(), json!(shell("ulimit -n")));
        limits.insert("ulimit_u".into(), json!(shell("ulimit -u")));
        #[cfg(target_os = "macos")]
        limits.insert(
            "kern_tty_ptmx_max".into(),
            json!(shell("/usr/sbin/sysctl -n kern.tty.ptmx_max")),
        );
        #[cfg(target_os = "linux")]
        {
            limits.insert(
                "pty_max".into(),
                json!(std::fs::read_to_string("/proc/sys/kernel/pty/max").ok()),
            );
            limits.insert(
                "pty_nr".into(),
                json!(std::fs::read_to_string("/proc/sys/kernel/pty/nr").ok()),
            );
            if let Some((pid, _)) = bench.home.lock_record("daemon") {
                let text = std::fs::read_to_string(format!("/proc/{pid}/limits")).ok();
                let wanted = ["Max open files", "Max processes"];
                let lines: Vec<&str> = text
                    .as_deref()
                    .unwrap_or_default()
                    .lines()
                    .filter(|line| wanted.iter().any(|w| line.starts_with(w)))
                    .collect();
                limits.insert("daemon_limits".into(), json!(lines));
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = bench;
    Value::Object(limits)
}

/// What a level measured.
#[derive(Default)]
struct Level {
    agents: usize,
    start_ms: f64,
    start_per_agent_ms: Option<f64>,
    echo: Vec<f64>,
    echo_failed: usize,
    messages: Vec<f64>,
    missing: usize,
    repeated: usize,
    mem_peak_mb: f64,
    cpu_percent: Vec<f64>,
    threads_peak: f64,
    handles_peak: f64,
    fanout_per_s: Option<f64>,
    fanout_p95: Option<f64>,
    senders_per_s: Option<f64>,
    senders_p95: Option<f64>,
}

fn p95_and_max(values: &[f64]) -> (Option<f64>, Option<f64>) {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    (perf::nearest_rank(&sorted, 0.95), sorted.last().copied())
}

fn show(value: Option<f64>) -> String {
    value.map_or_else(|| "–".into(), |v| format!("{v:.1}"))
}

pub(super) fn ramp(options: &SuiteOptions, recorder: &mut Recorder) {
    let heavy = match options.ramp_load.as_str() {
        "heavy" => true,
        "flood" => false,
        other => panic!("--load takes heavy or flood, not {other}"),
    };
    let load = options.ramp_load.as_str();
    let suite = options.suite.as_str();
    let bench = Bench::new(options, "perframp");
    recorder
        .note("limits", limits(&bench))
        .expect("the manifest is written");
    if !heavy {
        bench
            .home
            .add_custom_cli_with("flood", &test_binaries().fakecli, &["--flood"]);
    }
    let mut wire = Wire::open(&bench.home);
    let quiet = bench.start_idle(&mut wire, "quiet");
    // Under flood, messages go to an agent of their own: typed keys and pastes into one input
    // would hold each other up.
    let inbox = (!heavy).then(|| bench.start_idle(&mut wire, "inbox"));
    let levels: Vec<usize> = if options.levels_given {
        options.levels.clone()
    } else {
        [10, 50, 100, 200]
            .into_iter()
            .chain((2..12).map(|k| 100 << k))
            .collect()
    };
    let mut agents: Vec<Agent> = Vec::new();
    let mut started = 0usize;
    let mut rows: Vec<Level> = Vec::new();
    let mut stop: Option<String> = None;
    let mut over_budget_at: Option<usize> = None;
    let mut message_round = 0u64;
    for &level in &levels {
        let mut row = Level {
            agents: level,
            ..Level::default()
        };
        println!("== {load}: {level} agents");
        // Its agents, added one by one.
        let began = Instant::now();
        let mut added = Vec::new();
        while started < level {
            let name = format!("r{started}");
            let result = if heavy {
                bench.start_with(&name, &[("FAKECLI_PRINT_MS", options.print_ms.to_string())])
            } else {
                let (t, output) = bench.timed(&["start", "-d", "--name", &name, "flood"]);
                if output.status.success() {
                    Ok((
                        Agent {
                            id: started_id(&stdout(&output)),
                            keylog: PathBuf::new(),
                        },
                        t,
                    ))
                } else {
                    Err(format!("start failed: {}", stderr(&output).trim()))
                }
            };
            match result {
                Ok((agent, _)) => {
                    added.push(agent.id.clone());
                    agents.push(agent);
                }
                Err(err) => {
                    stop = Some(format!("start of agent {} failed: {err}", started + 1));
                    break;
                }
            }
            started += 1;
        }
        if stop.is_none() && heavy {
            for id in &added {
                if !wait_idle(&mut wire, id, secs(60)) {
                    stop = Some(format!("agent {id} not Idle within 60 s at {level} agents"));
                    break;
                }
            }
        }
        row.start_ms = ms_since(began);
        if !added.is_empty() {
            row.start_per_agent_ms = Some(row.start_ms / added.len() as f64);
        }
        record(
            recorder,
            resource_sample(suite, &format!("ramp.{load}.start"), 1, level as u32, {
                let mut parts = Map::new();
                parts.insert("agents".into(), json!(level));
                parts.insert("added".into(), json!(added.len()));
                parts.insert("start_ms".into(), json!(row.start_ms));
                parts.insert("start_per_agent_ms".into(), json!(row.start_per_agent_ms));
                parts
            }),
        );
        if stop.is_some() {
            rows.push(row);
            break;
        }
        if !heavy {
            std::thread::sleep(secs(3));
        }

        hold(
            &bench,
            recorder,
            &mut row,
            &quiet,
            match &inbox {
                Some(inbox) => std::slice::from_ref(inbox),
                None => &agents,
            },
            heavy,
            &mut message_round,
        );
        if heavy {
            throughput(&bench, recorder, &mut row, &agents, &mut message_round);
        }

        let (echo_p95, _) = p95_and_max(&row.echo);
        let (message_p95, _) = p95_and_max(&row.messages);
        if row.missing > 0 || row.repeated > 0 || row.echo_failed > 0 {
            stop = Some(format!(
                "at {level} agents: {} messages not submitted, {} submitted more than once, {} \
                 keys not echoed",
                row.missing, row.repeated, row.echo_failed
            ));
        }
        let over_budget = echo_p95.is_some_and(|p| p > options.echo_budget_ms)
            || message_p95.is_some_and(|p| p > options.message_budget_ms);
        rows.push(row);
        write_rows(recorder.out(), load, &rows, stop.as_deref());
        if stop.is_some() {
            break;
        }
        if let Some(first) = over_budget_at {
            stop = Some(format!(
                "over budget from {first} agents (echo p95 > {} ms or message p95 > {} ms); went \
                 one level further",
                options.echo_budget_ms, options.message_budget_ms
            ));
            break;
        }
        if over_budget {
            over_budget_at = Some(level);
        }
    }
    let stop = stop.unwrap_or_else(|| "every level given ran".into());
    println!("== stopped: {stop}");
    recorder
        .note("ramp_stop", json!(stop))
        .expect("the manifest is written");
    write_rows(recorder.out(), load, &rows, Some(&stop));

    // Does the memory come back once the load is gone?
    let (stop_ms, _) = bench.timed(&["stop", "--local"]);
    record(
        recorder,
        Sample::new(suite, &format!("ramp.{load}.stop-all"), 1, 0).total(stop_ms),
    );
    let began = Instant::now();
    let mut round = 0;
    while began.elapsed() < Duration::from_secs(options.cooldown_seconds) {
        std::thread::sleep(
            (began + secs(5) * (round + 1)).saturating_duration_since(Instant::now()),
        );
        let mut parts = usage_parts(&bench.home);
        parts.insert("seconds".into(), json!(began.elapsed().as_secs_f64()));
        record(
            recorder,
            resource_sample(suite, &format!("ramp.{load}.cooldown"), 1, round, parts),
        );
        round += 1;
    }
}

/// Holds a level: echo through attach to `quiet`, messages to `targets` in turn, and the Facade
/// processes sampled every 5 s.
fn hold(
    bench: &Bench,
    recorder: &mut Recorder,
    row: &mut Level,
    quiet: &Agent,
    targets: &[Agent],
    heavy: bool,
    message_round: &mut u64,
) {
    let options = bench.options;
    let suite = options.suite.as_str();
    let load = options.ramp_load.as_str();
    let level = row.agents;
    let done = AtomicBool::new(false);
    let sent: Sent = Mutex::default();
    let echoes: Mutex<Vec<Option<f64>>> = Mutex::default();
    let every = if heavy {
        Duration::from_millis(options.message_every_ms) / targets.len().max(1) as u32
    } else {
        Duration::from_millis(options.message_every_ms / 10)
    };
    let first_round = *message_round;
    let mut usage = Vec::new();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let term = attach_terminal(bench, quiet);
            let mut draft = String::new();
            clear_input(&term, &mut draft);
            let mut n = 0u32;
            while !done.load(Ordering::Relaxed) {
                let (t, _) = echo(&term, &mut draft, b'a' + (n % 26) as u8);
                echoes.lock().unwrap().push(t);
                n += 1;
                if n.is_multiple_of(13) || t.is_none() {
                    clear_input(&term, &mut draft);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            term.send(b"\x1d");
        });
        scope.spawn(|| {
            let mut guest = Guest::open(bench);
            let began = Instant::now();
            let mut k = 0u64;
            while !done.load(Ordering::Relaxed) {
                let target = &targets[k as usize % targets.len()];
                let token = format!("perf-r-{level}-{}", first_round + k);
                sent.lock().unwrap().insert(token.clone(), wall_ms());
                let answer = guest.call("send_message", json!({ "to": target.id, "text": token }));
                if answer["status"] != "success" {
                    // Counted as not submitted: it never will be.
                    eprintln!("send_message at {level} agents: {answer}");
                }
                k += 1;
                std::thread::sleep(
                    (began + every * k as u32).saturating_duration_since(Instant::now()),
                );
            }
        });
        let began = Instant::now();
        let daemon = bench.home.lock_record("daemon").map(|(pid, _)| pid);
        let mut cpu_at = daemon.map(|pid| (Instant::now(), perf::cpu_seconds(pid)));
        let mut round = 0u32;
        while began.elapsed() < Duration::from_secs(options.hold_seconds) {
            std::thread::sleep(
                (began + secs(5) * (round + 1)).saturating_duration_since(Instant::now()),
            );
            let mut parts = usage_parts(&bench.home);
            if let (Some(pid), Some(before)) = (daemon, cpu_at) {
                let now = (Instant::now(), perf::cpu_seconds(pid));
                let cpu = 100.0 * (now.1 - before.1) / (now.0 - before.0).as_secs_f64();
                parts.insert("daemon_cpu_percent".into(), json!(cpu));
                cpu_at = Some(now);
            }
            parts.insert("agents".into(), json!(level));
            usage.push(parts.clone());
            record(
                recorder,
                resource_sample(
                    suite,
                    &format!("ramp.{load}.L{level}.usage"),
                    1,
                    round,
                    parts,
                ),
            );
            round += 1;
        }
        done.store(true, Ordering::Relaxed);
    });
    *message_round += sent.lock().unwrap().len() as u64;
    for parts in &usage {
        let value = |key: &str| parts.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        row.mem_peak_mb = row.mem_peak_mb.max(value("total_mb"));
        row.threads_peak = row.threads_peak.max(value("daemon_threads"));
        row.handles_peak = row.handles_peak.max(value("daemon_handles"));
        if let Some(cpu) = parts.get("daemon_cpu_percent").and_then(Value::as_f64) {
            row.cpu_percent.push(cpu);
        }
    }
    for (i, t) in echoes.into_inner().unwrap().into_iter().enumerate() {
        let sample = Sample::new(suite, &format!("ramp.{load}.L{level}.echo"), 1, i as u32);
        match t {
            Some(ms) => {
                row.echo.push(ms);
                record(recorder, sample.total(ms));
            }
            None => {
                row.echo_failed += 1;
                record(recorder, sample.failed("no echo"));
            }
        }
    }
    let sent = sent.into_inner().unwrap();
    settle(
        bench,
        recorder,
        &sent,
        &format!("ramp.{load}.L{level}.message"),
        &mut row.messages,
        &mut row.missing,
        &mut row.repeated,
    );
}

/// Waits up to 30 s for every message of `sent` to be submitted, then records each one's time
/// from its send to its submission: the missing as failures.
fn settle(
    bench: &Bench,
    recorder: &mut Recorder,
    sent: &HashMap<String, f64>,
    cell: &str,
    times: &mut Vec<f64>,
    missing: &mut usize,
    repeated: &mut usize,
) -> f64 {
    let mut submitted = Submitted::new(&bench.home.fake_log);
    wait_until(secs(30), || {
        submitted.update();
        sent.keys().all(|token| submitted.seen.contains_key(token))
    });
    let suite = bench.options.suite.as_str();
    let mut last = 0.0f64;
    for (i, (token, at)) in sent.iter().enumerate() {
        let sample = Sample::new(suite, cell, 1, i as u32);
        match submitted.seen.get(token) {
            Some((count, done)) => {
                let ms = (done - at).max(0.0);
                times.push(ms);
                last = last.max(*done);
                let mut sample = sample.total(ms);
                if *count > 1 {
                    *repeated += 1;
                    sample = sample.failed(format!("submitted {count} times"));
                }
                record(recorder, sample);
            }
            None => {
                *missing += 1;
                record(recorder, sample.failed("not submitted within 30 s"));
            }
        }
    }
    last
}

/// Throughput at a level: one guest sending to every agent at once (pipelined), then up to 100
/// guests sending one message each at the same moment.
fn throughput(
    bench: &Bench,
    recorder: &mut Recorder,
    row: &mut Level,
    agents: &[Agent],
    message_round: &mut u64,
) {
    let level = row.agents;
    // One guest to every agent at once: its requests written before any answer is read.
    let mut guest = Guest::open(bench);
    let mut sent: HashMap<String, f64> = HashMap::new();
    let began = wall_ms();
    for agent in agents {
        let token = format!("perf-r-fan-{level}-{}", *message_round);
        *message_round += 1;
        sent.insert(token.clone(), wall_ms());
        guest.next += 1;
        let request = json!({
            "jsonrpc": "2.0", "id": guest.next, "method": "tools/call",
            "params": { "name": "send_message", "arguments": { "to": agent.id, "text": token } },
        });
        guest.write(&request);
    }
    let (mut times, mut missing, mut repeated) = (Vec::new(), 0, 0);
    let last = settle(
        bench,
        recorder,
        &sent,
        &format!("ramp.heavy.L{level}.fanout"),
        &mut times,
        &mut missing,
        &mut repeated,
    );
    drop(guest);
    row.missing += missing;
    row.repeated += repeated;
    if last > began {
        row.fanout_per_s = Some(sent.len() as f64 / ((last - began) / 1000.0));
    }
    row.fanout_p95 = p95_and_max(&times).0;

    // Up to 100 guests, each sending one message at the same moment.
    let senders = level.min(100);
    let mut guests: Vec<Guest> = (0..senders).map(|_| Guest::open(bench)).collect();
    let sent: Sent = Mutex::default();
    let go = std::sync::Barrier::new(senders);
    let began = wall_ms();
    std::thread::scope(|scope| {
        for (k, guest) in guests.iter_mut().enumerate() {
            let (go, sent, agent) = (&go, &sent, &agents[k % agents.len()]);
            let token = format!("perf-r-many-{level}-{}", *message_round + k as u64);
            scope.spawn(move || {
                go.wait();
                sent.lock().unwrap().insert(token.clone(), wall_ms());
                guest.call("send_message", json!({ "to": agent.id, "text": token }));
            });
        }
    });
    *message_round += senders as u64;
    drop(guests);
    let sent = sent.into_inner().unwrap();
    let (mut times, mut missing, mut repeated) = (Vec::new(), 0, 0);
    let last = settle(
        bench,
        recorder,
        &sent,
        &format!("ramp.heavy.L{level}.senders"),
        &mut times,
        &mut missing,
        &mut repeated,
    );
    row.missing += missing;
    row.repeated += repeated;
    if last > began {
        row.senders_per_s = Some(sent.len() as f64 / ((last - began) / 1000.0));
    }
    row.senders_p95 = p95_and_max(&times).0;
}

/// `ramp.md`: one row per level, and what stopped the ramp.
fn write_rows(out: &Path, load: &str, rows: &[Level], stop: Option<&str>) {
    let mut text = format!(
        "Load: {load}\n\n| Agents | Start ms (per agent) | Echo p95 / max ms | Echo failed | Message \
         p95 / max ms | Missing | Repeated | Daemon CPU % (median) | Memory peak MB | Daemon \
         threads | Daemon handles | One to all msg/s (p95 ms) | Many senders msg/s (p95 ms) |\n\
         | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n"
    );
    for row in rows {
        let (echo_p95, echo_max) = p95_and_max(&row.echo);
        let (message_p95, message_max) = p95_and_max(&row.messages);
        let mut cpu = row.cpu_percent.clone();
        cpu.sort_by(f64::total_cmp);
        text.push_str(&format!(
            "| {} | {:.0} ({}) | {} / {} | {} | {} / {} | {} | {} | {} | {:.1} | {:.0} | {:.0} | {} ({}) | {} ({}) |\n",
            row.agents,
            row.start_ms,
            show(row.start_per_agent_ms),
            show(echo_p95),
            show(echo_max),
            row.echo_failed,
            show(message_p95),
            show(message_max),
            row.missing,
            row.repeated,
            show(perf::nearest_rank(&cpu, 0.5)),
            row.mem_peak_mb,
            row.threads_peak,
            row.handles_peak,
            show(row.fanout_per_s),
            show(row.fanout_p95),
            show(row.senders_per_s),
            show(row.senders_p95),
        ));
    }
    if let Some(stop) = stop {
        text.push_str(&format!("\nStopped: {stop}\n"));
    }
    let _ = std::fs::write(out.join("ramp.md"), text);
}
