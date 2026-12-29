//! FW-265: observations outside the measured services, including their normal shutdown.
//! This driver thread reads only the run's store and the original service PID/birth pairs.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Result, ensure};
use facade_base::process::ProcessIdentity;
use facade_base::time::{iso_now, parse_iso_time};
use facade_base::unix_process::{self, Presence};
use facade_scenarios::perf;
use serde_json::{Value, json};

use super::flower_evidence::Events;
use super::ledger::Reader;

const WARMUP: u64 = 600;
const WINDOW: u64 = 60;
const MIN_CONFIRMATIONS: usize = 100;
const MAX_GAP: f64 = 2.5;

pub(super) struct Watch {
    input: mpsc::Sender<Command>,
    halt: Arc<Mutex<Option<(String, f64)>>>,
    worker: Option<JoinHandle<Result<Value>>>,
    events: Events,
    level: usize,
    began: Instant,
}

enum Command {
    Phase(&'static str, Instant, SystemTime),
    Finish,
}

impl Watch {
    pub fn start(home: &Path, events: Events, level: usize) -> Result<Self> {
        ensure!(
            cfg!(target_os = "linux"),
            "hour_observation requires Linux PSS"
        );
        let identities = ["daemon", "keeper"]
            .map(|name| perf::service_identity(home, name).map_err(anyhow::Error::msg));
        let [daemon, keeper] = identities;
        let identities = [daemon?, keeper?];
        let (input, output) = mpsc::channel();
        let halt = Arc::new(Mutex::new(None));
        let shared = Arc::clone(&halt);
        let home = home.to_owned();
        let log = events.clone();
        let began = Instant::now();
        let worker = std::thread::spawn(move || {
            let result = observe(home, identities, log, level, output, &shared, began);
            if let Err(error) = &result {
                *shared.lock().expect("observer halt") = Some((
                    format!("observer failed: {error:#}"),
                    began.elapsed().as_secs_f64(),
                ));
            }
            result
        });
        Ok(Self {
            input,
            halt,
            worker: Some(worker),
            events,
            level,
            began,
        })
    }

    pub fn phase(&self, phase: &'static str) {
        self.phase_at(phase, Instant::now(), SystemTime::now());
    }

    pub fn load(&self, began: Instant, at: SystemTime) {
        self.phase_at("load", began, at);
    }

    fn phase_at(&self, phase: &'static str, now: Instant, wall: SystemTime) {
        let _ = self.events.write("observation_phase", self.level, json!({
            "phase": phase, "at": iso_now(), "seconds": now.duration_since(self.began).as_secs_f64(),
        }));
        let _ = self.input.send(Command::Phase(phase, now, wall));
    }

    pub fn reason(&self) -> Option<String> {
        self.halt
            .lock()
            .expect("observer halt")
            .as_ref()
            .map(|(reason, _)| reason.clone())
    }

    pub fn noticed(&self) {
        let trigger = self
            .halt
            .lock()
            .expect("observer halt")
            .as_ref()
            .map(|(_, at)| *at);
        let _ = self.events.write("observation_driver_notice", self.level, json!({
            "at": iso_now(), "seconds": self.began.elapsed().as_secs_f64(), "reason": self.reason(), "trigger_to_notice_seconds":trigger.map(|at|self.began.elapsed().as_secs_f64()-at),
        }));
    }

    pub fn finish(mut self) -> Value {
        let _ = self.input.send(Command::Finish);
        match self.worker.take().expect("observer worker").join() {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => json!({"verdict":"inconclusive", "error":format!("{error:#}")}),
            Err(_) => json!({"verdict":"inconclusive", "error":"observer panicked"}),
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.input.send(Command::Finish);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Default)]
struct CpuLine {
    since: Option<f64>,
}

impl CpuLine {
    fn sample(&mut self, seconds: f64, gap: f64, percent: f64) -> bool {
        if !percent.is_finite() || percent < 95.0 || gap > MAX_GAP {
            self.since = None;
            return false;
        }
        let since = self.since.get_or_insert(seconds - gap);
        seconds - *since >= 60.0
    }
}

fn trigger(
    halt: &Mutex<Option<(String, f64)>>,
    events: &Events,
    level: usize,
    seconds: f64,
    reason: String,
) -> Result<()> {
    let mut current = halt.lock().expect("observer halt");
    if current.is_none() {
        events.write(
            "observation_trigger",
            level,
            json!({"at":iso_now(), "seconds":seconds, "reason":reason}),
        )?;
        *current = Some((reason, seconds));
    }
    Ok(())
}

fn observe(
    home: PathBuf,
    identities: [ProcessIdentity; 2],
    events: Events,
    level: usize,
    input: mpsc::Receiver<Command>,
    halt: &Mutex<Option<(String, f64)>>,
    began: Instant,
) -> Result<Value> {
    let reader = Reader::open(&home)?;
    reader
        .connection()
        .busy_timeout(Duration::from_millis(100))?;
    let mut phase = "start";
    let mut load = None;
    let mut load_end = None;
    let mut previous = (Instant::now(), perf::machine());
    let mut next = Instant::now();
    let mut cpu = CpuLine::default();
    let mut next_window = WARMUP;
    let mut p95_windows = 0;
    let mut p95_short = 0;
    let mut samples = [Vec::new(), Vec::new()];
    let mut gaps = Vec::new();
    let mut finish = false;
    let mut stop_at = None;
    let mut post_stop_at = None;
    loop {
        match input.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(Command::Phase(name, at, wall)) => {
                if name == "load" {
                    load = Some((at, wall));
                }
                if phase == "load" && name != "load" {
                    load_end = Some(at);
                }
                if name == "stop" {
                    stop_at = Some(at.duration_since(began).as_secs_f64());
                }
                if name == "post_stop" {
                    post_stop_at = Some(at.duration_since(began).as_secs_f64());
                }
                phase = name;
                continue;
            }
            Ok(Command::Finish) | Err(mpsc::RecvTimeoutError::Disconnected) => finish = true,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let now = Instant::now();
        let elapsed = now.duration_since(began).as_secs_f64();
        let gap = now.duration_since(previous.0).as_secs_f64();
        let machine = perf::machine();
        let percent = machine.cpu_percent_since(&previous.1);
        previous = (now, machine);
        let mut services = Vec::new();
        for (index, identity) in identities.iter().enumerate() {
            let service = service_sample(identity)?;
            if !matches!(phase, "stop" | "post_stop") && service["ended"] == true {
                trigger(
                    halt,
                    &events,
                    level,
                    elapsed,
                    format!(
                        "original {} exited before the stop",
                        ["daemon", "keeper"][index]
                    ),
                )?;
            }
            if phase == "load"
                && let Some((start, _)) = load
            {
                let seconds = now.duration_since(start).as_secs_f64();
                if let Some(pss) = service["Pss"].as_f64() {
                    samples[index].push((seconds, pss));
                }
            }
            services.push(service);
        }
        if phase == "load" {
            gaps.push(gap);
        }
        let store = home.join("framework/facade.db");
        events.write(
            "observation",
            level,
            json!({
                "at":iso_now(), "seconds":elapsed, "phase":phase, "actual_interval_seconds":gap,
                "cpu_percent":percent, "available_mib":machine.mem_total_mb-machine.mem_used_mb,
                "daemon":services[0], "keeper":services[1],
                "database_bytes":fs::metadata(&store).ok().map(|m|m.len()),
                "wal_bytes":fs::metadata(store.with_extension("db-wal")).ok().map(|m|m.len()),
            }),
        )?;
        if !matches!(phase, "stop" | "post_stop") && cpu.sample(elapsed, gap, percent) {
            trigger(
                halt,
                &events,
                level,
                elapsed,
                "host CPU at least 95% for 60 observed seconds".into(),
            )?;
        }
        if let Some((start, wall)) = load {
            let end = load_end.unwrap_or(now).duration_since(start).as_secs();
            while next_window + WINDOW <= end {
                let row = handoff_window(&reader, wall, next_window)?;
                p95_windows += 1;
                p95_short += usize::from(row["sufficient"] != true);
                if row["stop"] == true {
                    trigger(
                        halt,
                        &events,
                        level,
                        elapsed,
                        format!(
                            "handoff p95 over 1000 ms in load seconds {}..{}",
                            next_window,
                            next_window + WINDOW
                        ),
                    )?;
                }
                events.write("observation_handoff_window", level, row)?;
                next_window += WINDOW;
            }
        }
        if finish {
            break;
        }
        // No synthetic catch-up samples after a slow read.
        next = now + Duration::from_secs(1);
    }
    let duration = load
        .zip(load_end)
        .map(|((start, _), end)| end.duration_since(start).as_secs_f64());
    let covered = duration.is_some_and(|d| d >= 3600.0) && gaps.iter().all(|gap| *gap <= MAX_GAP);
    let halted = halt.lock().expect("observer halt").clone();
    let trigger_at = halted.as_ref().map(|(_, at)| *at);
    Ok(json!({
        "duration_seconds":duration, "warmup_seconds":WARMUP, "analysis_seconds":[1800,3600],
        "sample_interval_seconds":1, "max_allowed_sample_gap_seconds":MAX_GAP,
        "samples":gaps.len(), "max_actual_gap_seconds":gaps.iter().copied().reduce(f64::max),
        "p95_windows":p95_windows, "p95_insufficient_windows":p95_short,
        "p95_coverage_complete":p95_windows == 50 && p95_short == 0,
        "daemon":trend(&samples[0], true, covered), "keeper":trend(&samples[1], false, covered),
        "halt":halted.as_ref().map(|(reason,_)|reason),
        "trigger_seconds":trigger_at,"stop_command_seconds":stop_at,"post_stop_seconds":post_stop_at,
        "trigger_to_stop_command_seconds":trigger_at.zip(stop_at).filter(|(a,b)|b>=a).map(|(a,b)|b-a),
        "trigger_observed_after_stop":trigger_at.zip(stop_at).is_some_and(|(a,b)|a>b),
        "stop_to_observer_finish_seconds":stop_at.map(|at|began.elapsed().as_secs_f64()-at),
    }))
}

fn service_sample(identity: &ProcessIdentity) -> Result<Value> {
    if unix_process::presence(identity)? == Presence::Ended {
        return Ok(json!({"identity":identity,"ended":true}));
    }
    let path = PathBuf::from(format!("/proc/{}", identity.pid));
    let read = || -> Result<Value> {
        let smaps = fs::read_to_string(path.join("smaps_rollup"))?;
        let status = fs::read_to_string(path.join("status"))?;
        let mut value = json!({"identity":identity,"ended":false});
        for key in [
            "Pss",
            "Rss",
            "Pss_Anon",
            "Pss_File",
            "Pss_Shmem",
            "Private_Dirty",
            "Swap",
        ] {
            value[key] = json!(kilobytes(&smaps, key).map(|kb| kb / 1024.0));
        }
        value["threads"] = json!(kilobytes(&status, "Threads"));
        value["fds"] = json!(fs::read_dir(path.join("fd"))?.count());
        ensure!(value["Pss"].is_number(), "PSS missing for original service");
        Ok(value)
    };
    let result = read();
    // Discard a read crossing exit or PID reuse.
    match unix_process::presence(identity)? {
        Presence::Ended => Ok(json!({"identity":identity,"ended":true})),
        Presence::Inconclusive => anyhow::bail!("service identity observation inconclusive"),
        Presence::Running => result,
    }
}

fn kilobytes(text: &str, key: &str) -> Option<f64> {
    text.lines().find_map(|line| {
        let (name, rest) = line.split_once(':')?;
        (name == key)
            .then(|| rest.split_whitespace().next()?.parse().ok())
            .flatten()
    })
}

fn handoff_window(reader: &Reader, start: SystemTime, offset: u64) -> Result<Value> {
    let since = start + Duration::from_secs(offset);
    let until = since + Duration::from_secs(WINDOW);
    // Bound on the persisted recipient clock, not on the observer's delayed query time.
    let since_text = facade_base::time::iso_time(since);
    let until_text = facade_base::time::iso_time(until);
    let mut statement = reader.connection().prepare(
        "SELECT at, delivered_at FROM messages WHERE status='success' AND withdrawn=0
         AND delivered_via='terminal' AND delivered_at >= ?1 AND delivered_at < ?2",
    )?;
    let rows = statement.query_map([since_text, until_text], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut values = Vec::new();
    let mut invalid = 0;
    for row in rows {
        let (at, delivered) = row?;
        let elapsed = parse_iso_time(&at)
            .zip(parse_iso_time(&delivered))
            .and_then(|(a, b)| b.duration_since(a).ok());
        match elapsed {
            Some(time) => values.push(time.as_secs_f64() * 1000.0),
            None => invalid += 1,
        }
    }
    values.sort_by(f64::total_cmp);
    let p95 = perf::nearest_rank(&values, 0.95);
    Ok(
        json!({"start_seconds":offset,"end_seconds":offset+WINDOW,"samples":values.len(),
        "invalid_latencies":invalid,"minimum_samples":MIN_CONFIRMATIONS,"p95_ms":p95,
        "stop":values.len() >= MIN_CONFIRMATIONS && p95.is_some_and(|p|p > 1000.0),
        "sufficient":values.len() >= MIN_CONFIRMATIONS && invalid == 0}),
    )
}

fn slope(points: &[(f64, f64)]) -> Option<f64> {
    if points.len() < 2 {
        return None;
    }
    let n = points.len() as f64;
    let x = points.iter().map(|p| p.0).sum::<f64>() / n;
    let y = points.iter().map(|p| p.1).sum::<f64>() / n;
    let variance = points.iter().map(|p| (p.0 - x).powi(2)).sum::<f64>();
    (variance > 0.0)
        .then(|| points.iter().map(|p| (p.0 - x) * (p.1 - y)).sum::<f64>() / variance * 60.0)
}

fn trend(points: &[(f64, f64)], daemon: bool, covered: bool) -> Value {
    let blocks: Vec<Vec<_>> = (0..6)
        .map(|i| {
            points
                .iter()
                .copied()
                .filter(|p| p.0 >= f64::from(i * 600) && p.0 < f64::from((i + 1) * 600))
                .collect()
        })
        .collect();
    let medians: Vec<_> = blocks
        .iter()
        .map(|block| {
            let mut values: Vec<_> = block.iter().map(|p| p.1).collect();
            values.sort_by(f64::total_cmp);
            (!values.is_empty()).then(|| values[values.len() / 2])
        })
        .collect();
    let slopes: Vec<_> = blocks.iter().map(|block| slope(block)).collect();
    let final_points: Vec<_> = points
        .iter()
        .copied()
        .filter(|p| p.0 >= 1800.0 && p.0 <= 3600.0)
        .collect();
    let base = final_points.first().map(|p| p.1);
    let tolerance = base.map(|base| {
        if daemon {
            2.0_f64.max(base * 0.01)
        } else {
            0.5
        }
    });
    let raw = slope(&final_points);
    let continuous = slopes[3..].iter().all(|s| s.is_some_and(|s| s > 0.0))
        && medians[3..]
            .windows(2)
            .all(|pair| pair[0].zip(pair[1]).is_some_and(|(a, b)| b > a));
    let span = medians[3..]
        .iter()
        .copied()
        .collect::<Option<Vec<_>>>()
        .map(|v| {
            v.iter().copied().fold(f64::NEG_INFINITY, f64::max)
                - v.iter().copied().fold(f64::INFINITY, f64::min)
        });
    let within = raw.zip(tolerance).is_some_and(|(s, t)| s.abs() * 30.0 <= t)
        && span.zip(tolerance).is_some_and(|(s, t)| s <= t);
    let endpoints = points.first().is_some_and(|p| p.0 <= MAX_GAP)
        && points.last().is_some_and(|p| p.0 >= 3600.0 - MAX_GAP);
    let verdict = if !covered || !endpoints || blocks.iter().any(|b| b.len() < 240) {
        "inconclusive"
    } else if continuous || raw.zip(tolerance).is_some_and(|(s, t)| s * 30.0 > t) {
        "sustained_growth"
    } else if within {
        "no_trend_detected_within_tolerance"
    } else {
        "inconclusive"
    };
    json!({"verdict":verdict,"unit":"MiB PSS","minute30_pss":base,"tolerance_mib":tolerance,
        "raw_final30_slope_mib_per_minute":raw,"ten_minute_medians_mib":medians,
        "ten_minute_slopes_mib_per_minute":slopes,"continuous_positive_growth":continuous})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fw265_p95_uses_complete_windows_and_requires_a_hundred_confirmations() -> Result<()> {
        let home = facade_scenarios::TestHome::new("flower-p95-window");
        let dir = home.path.join("framework");
        fs::create_dir_all(&dir)?;
        let db = rusqlite::Connection::open(dir.join("facade.db"))?;
        db.execute_batch("CREATE TABLE machine(machine_id TEXT); INSERT INTO machine VALUES ('test');
            CREATE TABLE send_routes(sender TEXT);
            CREATE TABLE messages(number INTEGER, at TEXT, delivered_at TEXT, status TEXT, withdrawn INTEGER, delivered_via TEXT);")?;
        let base = parse_iso_time("2026-01-01T00:00:00.000Z").unwrap();
        for n in 0..99 {
            db.execute("INSERT INTO messages VALUES (?1,'2026-01-01T00:10:00.000Z','2026-01-01T00:10:02.000Z','success',0,'terminal')",[n])?;
        }
        // These must not turn an insufficient window into a passing or failing one.
        db.execute_batch("INSERT INTO messages VALUES (100,'2026-01-01T00:10:58.000Z','2026-01-01T00:11:00.000Z','success',0,'terminal');
            INSERT INTO messages VALUES (101,'2026-01-01T00:10:00.000Z','2026-01-01T00:10:02.000Z','success',1,'terminal');")?;
        let reader = Reader::open(&home.path)?;
        let row = handoff_window(&reader, base, 600)?;
        assert_eq!(row["samples"], 99);
        assert_eq!(row["sufficient"], false);
        assert_eq!(row["stop"], false);
        db.execute_batch("INSERT INTO messages VALUES (102,'2026-01-01T00:10:00.000Z','2026-01-01T00:10:02.000Z','success',0,'terminal');")?;
        let row = handoff_window(&reader, base, 600)?;
        assert_eq!(row["samples"], 100);
        assert_eq!(row["stop"], true);
        assert_eq!(handoff_window(&reader, base, 660)?["samples"], 1);
        Ok(())
    }

    #[test]
    fn fw265_gaps_break_continuous_cpu_and_small_sustained_growth_still_fails() {
        let mut line = CpuLine::default();
        for sec in 1..60 {
            assert!(!line.sample(f64::from(sec), 1.0, 96.0));
        }
        assert!(!line.sample(63.0, 4.0, 99.0));
        for sec in 64..123 {
            assert!(!line.sample(f64::from(sec), 1.0, 99.0));
        }
        assert!(line.sample(123.0, 1.0, 99.0));
        let growing: Vec<_> = (0..3600)
            .map(|s| (f64::from(s), 100.0 + f64::from(s) * 0.0001))
            .collect();
        let result = trend(&growing, true, true);
        assert_eq!(result["verdict"], "sustained_growth");
        let flat: Vec<_> = (0..3600).map(|s| (f64::from(s), 100.0)).collect();
        assert_eq!(
            trend(&flat, true, true)["verdict"],
            "no_trend_detected_within_tolerance"
        );
        assert_eq!(trend(&flat, true, false)["verdict"], "inconclusive");
    }
}
