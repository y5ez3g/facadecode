//! `--suite quick`: the check for CI. A few of each core operation on one idle agent: `send -w`,
//! MCP `send_message`, `list`, keystroke echo through `facade attach`, and a start until Idle
//! with its stop. Its verdict rests on what is counted, which a busy machine does not change:
//!
//! - in a measurement build, the counters its processes record, per operation of each kind (the
//!   records that fall inside that kind's window): no `spawn.ssh` in any local operation, and,
//!   against `--baseline`, no counter per operation above the baseline's;
//! - the daemon's threads once idle, against `--baseline` no more than a quarter and one above.
//!
//! Times count only against `--baseline`, and only when more than three times its p50, so that
//! only a regression of an order of magnitude fails.

use std::collections::BTreeMap;

use super::*;

/// How many of each operation.
const EACH: u32 = 10;
/// A time fails above this many times the baseline's p50.
const SLOWER_BY: f64 = 3.0;

/// When each kind of operation ran, by [`now_ns`].
struct Window {
    kind: &'static str,
    from: u64,
    to: u64,
    operations: u32,
}

fn timed_window<T>(windows: &mut Vec<Window>, kind: &'static str, run: impl FnOnce() -> T) -> T {
    let from = now_ns();
    let value = run();
    windows.push(Window {
        kind,
        from,
        to: now_ns(),
        operations: EACH,
    });
    value
}

pub(super) fn quick(options: &SuiteOptions, recorder: &mut Recorder) {
    let bench = Bench::new(options, "perfquick");
    let suite = options.suite.as_str();
    // Only a measurement build's processes write records, into the folder `--perf` made.
    let perf = bench.home.path.join("perf");
    let measured = perf.is_dir();
    let mut wire = Wire::open(&bench.home);
    let agent = bench.start_idle(&mut wire, "quick");
    let mut guest = Guest::open(&bench);
    let _ = bench.timed(&["send", "-w", &agent.id, "perf-warmup"]);
    let mut windows = Vec::new();

    timed_window(&mut windows, "send-w", || {
        for i in 0..EACH {
            let token = format!("perf-q-w-{i}");
            let (t, output) = bench.timed(&["send", "-w", &agent.id, &token]);
            let mut sample = Sample::new(suite, "quick.send-w", 1, i).total(t);
            if !output.status.success() || bench.delivered(&token, secs(5)) != 1 {
                sample = sample.failed(format!("send -w: {}", stderr(&output).trim()));
            }
            record(recorder, sample);
        }
    });
    timed_window(&mut windows, "send_message", || {
        for i in 0..EACH {
            let token = format!("perf-q-m-{i}");
            let began = Instant::now();
            let answer = guest.call("send_message", json!({ "to": agent.id, "text": token }));
            let t = ms_since(began);
            let mut sample = Sample::new(suite, "quick.send_message", 1, i).total(t);
            if answer["status"] != "success" || bench.delivered(&token, secs(5)) != 1 {
                sample = sample.failed(format!("send_message: {answer}"));
            }
            record(recorder, sample);
        }
    });
    timed_window(&mut windows, "list", || {
        for i in 0..EACH {
            let (t, output) = bench.timed(&["list"]);
            let mut sample = Sample::new(suite, "quick.list", 1, i).total(t);
            if !output.status.success() {
                sample = sample.failed(format!("list: {}", stderr(&output).trim()));
            }
            record(recorder, sample);
        }
    });
    let term = attach_terminal(&bench, &agent);
    let mut draft = String::new();
    clear_input(&term, &mut draft);
    timed_window(&mut windows, "echo", || {
        for i in 0..EACH {
            let (t, _) = echo(&term, &mut draft, b'a' + i as u8);
            let sample = Sample::new(suite, "quick.echo", 1, i);
            record(
                recorder,
                match t {
                    Some(ms) => sample.total(ms),
                    None => sample.failed("no echo"),
                },
            );
        }
    });
    clear_input(&term, &mut draft);
    term.send(b"\x1d");
    drop(term);
    timed_window(&mut windows, "start", || {
        for i in 0..EACH {
            let began = Instant::now();
            let sample = Sample::new(suite, "quick.start-d", 1, i);
            let sample = match bench.start(&format!("q{i}")) {
                Ok((started, _)) => {
                    let idle = wait_idle(&mut wire, &started.id, secs(30));
                    let t = ms_since(began);
                    let _ = bench.timed(&["stop", &started.id]);
                    if idle {
                        sample.total(t)
                    } else {
                        sample.failed("not idle within 30 s")
                    }
                }
                Err(err) => sample.failed(err),
            };
            record(recorder, sample);
        }
    });

    // The daemon's threads once its work has settled.
    std::thread::sleep(secs(5));
    if let Some(daemon) = bench.home.daemon_pid() {
        let mut parts = Map::new();
        parts.insert("daemon_threads".into(), json!(perf::usage(daemon).threads));
        record(recorder, resource_sample(suite, "quick.idle", 1, 0, parts));
    }

    if measured {
        // The flusher writes every 500 ms.
        std::thread::sleep(Duration::from_millis(1500));
        let counts = counted(&perf, &windows);
        for (kind, counters) in counts {
            let mut sample =
                resource_sample(suite, &format!("quick.counts.{kind}"), 1, 0, counters);
            let ssh = sample
                .parts
                .get("spawn.ssh")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            if ssh > 0.0 {
                sample = sample.failed(format!("{ssh} ssh processes per local {kind}"));
            }
            record(recorder, sample);
        }
    }
    recorder
        .note("perf_records", json!(measured))
        .expect("the manifest is written");
}

/// The counters of every record under `perf` inside each window, per operation: each counter's
/// records (`<counter>`) and, where its `n` is a duration or size, their sum (`<counter>.n`).
fn counted(perf: &Path, windows: &[Window]) -> BTreeMap<&'static str, Map<String, Value>> {
    let mut found: BTreeMap<&'static str, BTreeMap<String, (f64, f64)>> = BTreeMap::new();
    for window in windows {
        found.entry(window.kind).or_default();
    }
    for entry in std::fs::read_dir(perf).into_iter().flatten().flatten() {
        let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
        for line in text.lines() {
            let Ok(record) = facade_scenarios::serde_json::from_str::<Value>(line) else {
                continue;
            };
            let (Some(counter), Some(ns)) = (record["counter"].as_str(), record["ns"].as_u64())
            else {
                continue;
            };
            let Some(window) = windows.iter().find(|w| w.from <= ns && ns <= w.to) else {
                continue;
            };
            let n = record["n"].as_f64().unwrap_or(0.0);
            let entry = found
                .entry(window.kind)
                .or_default()
                .entry(counter.to_string())
                .or_default();
            entry.0 += 1.0;
            entry.1 += n;
        }
    }
    found
        .into_iter()
        .map(|(kind, counters)| {
            let operations = f64::from(
                windows
                    .iter()
                    .filter(|w| w.kind == kind)
                    .map(|w| w.operations)
                    .sum::<u32>()
                    .max(1),
            );
            let mut parts = Map::new();
            for (counter, (records, n)) in counters {
                parts.insert(counter.clone(), json!(records / operations));
                parts.insert(format!("{counter}.n"), json!(n / operations));
            }
            (kind, parts)
        })
        .collect()
}

/// What fails against the baseline's summary: a time over three times its p50, a count per
/// operation above the baseline's, or an idle thread count more than a quarter and one above it.
pub(super) fn against_baseline(summary: &Value, baseline: &Value) -> Vec<String> {
    let empty = Vec::new();
    let before: BTreeMap<&str, &Value> = baseline["cells"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter_map(|cell| Some((cell["cell"].as_str()?, cell)))
        .collect();
    let mut failed = Vec::new();
    for cell in summary["cells"].as_array().unwrap_or(&empty) {
        let name = cell["cell"].as_str().unwrap_or_default();
        let Some(old) = before.get(name) else {
            continue;
        };
        if cell["kind"] == "time" {
            if let (Some(now), Some(then)) =
                (cell["t_ms"]["p50"].as_f64(), old["t_ms"]["p50"].as_f64())
                && now > SLOWER_BY * then
            {
                failed.push(format!("{name}: p50 {now:.1} ms, baseline {then:.1} ms"));
            }
            continue;
        }
        for (key, part) in cell["parts"].as_object().into_iter().flatten() {
            // Durations and sizes vary from run to run; what is counted does not.
            if key.ends_with(".n") {
                continue;
            }
            let allowed = |then: f64| {
                if name.starts_with("quick.counts.") {
                    then + 1e-9
                } else {
                    then * 1.25 + 1.0
                }
            };
            if let (Some(now), Some(then)) = (
                part["median"].as_f64(),
                old["parts"][key]["median"].as_f64(),
            ) && now > allowed(then)
            {
                failed.push(format!("{name} {key}: {now}, baseline {then}"));
            }
        }
    }
    failed
}
