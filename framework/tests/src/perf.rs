//! Performance samples and what is made of them. A run writes, in its output folder:
//!
//! - `samples.jsonl`: one [`Sample`] per line, appended as each is taken ([`Recorder`]);
//! - `manifest.json`: the build, the machine's role and hardware, and the run's times ([`manifest`]);
//! - `summary.json` and `table.md`: per cell its count, failures, p50, p95 and p99 by nearest rank with
//!   their 95% intervals, and, where the cell knows the part it cannot avoid (`l_ms`), Facade's own
//!   time E = T - L and the share of samples within the budget max(10 ms, 10% of T) ([`summarize`]);
//! - `compare.json`: each cell against a baseline's summary, and whether it moved beyond the noise
//!   ([`compare`]).
//!
//! Resource samples (memory, CPU, threads, handles) leave `t_ms` at 0 and carry their values in
//! `parts`; they summarize as median, p95 and peak of each value, with its slope per hour once the
//! cell spans ten minutes, leaving out samples marked `"warmup": true`.
//!
//! [`usage`] reads a process's memory as each platform counts it: macOS's footprint (what Activity
//! Monitor shows), Linux's PSS, Windows' private working set (and its commit).

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

mod echo;
mod process;
pub use echo::{EchoAttempt, EchoProbe};
pub use process::{ProcessRoots, ProcessSampler, registered_agent_identity, service_identity};

/// Facade's own time may be this many milliseconds, or [`BUDGET_SHARE`] of the total if larger.
pub const BUDGET_FLOOR_MS: f64 = 10.0;
pub const BUDGET_SHARE: f64 = 0.10;
/// A cell passes when this share of its samples is within budget, and none failed.
pub const PASS_SHARE: f64 = 0.95;
/// The smallest relative change a comparison counts as beyond the noise.
pub const NOISE_FLOOR: f64 = 0.20;
/// The smallest absolute change it counts, in the measure's unit (ms, MB, threads, ...): 0.3 ms
/// becoming 0.5 ms is not a regression.
pub const ABSOLUTE_FLOOR: f64 = 1.0;
/// A resource cell reports its slope once its samples span this long.
const SLOPE_SPAN_NS: u64 = 10 * 60 * 1_000_000_000;

/// The clock of samples, the fake CLI's key log and measurement builds' records: nanoseconds on
/// this machine's monotonic clock, comparable between its processes.
pub use facade_base::perf::now_ns;

/// One measurement of one cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    /// `core`, `scale`, `soak`, `remote`, `cold`, ...
    pub suite: String,
    /// What was measured, where and against what, e.g. `s1.send-w.local.omp-standin`.
    pub cell: String,
    /// The batch, 1 to 3, each interleaved with the cell's control.
    pub batch: u32,
    pub i: u32,
    /// [`now_ns`] when the measurement began.
    pub at_ns: u64,
    pub ok: bool,
    pub error: Option<String>,
    /// The measured total.
    pub t_ms: f64,
    /// The part Facade cannot avoid, where the cell measures one.
    pub l_ms: Option<f64>,
    /// The named parts of L and other details: `cli_ms`, `enter_wait_ms`, `control_ms`, `mb`, ...
    pub parts: Map<String, Value>,
}

impl Sample {
    /// A sample of `cell` taken now, so far without a time.
    pub fn new(suite: &str, cell: &str, batch: u32, i: u32) -> Self {
        Self {
            suite: suite.into(),
            cell: cell.into(),
            batch,
            i,
            at_ns: now_ns(),
            ok: true,
            error: None,
            t_ms: 0.0,
            l_ms: None,
            parts: Map::new(),
        }
    }

    pub fn total(mut self, t_ms: f64) -> Self {
        self.t_ms = t_ms;
        self
    }

    pub fn unavoidable(mut self, l_ms: f64) -> Self {
        self.l_ms = Some(l_ms);
        self
    }

    /// L as the sum of named parts, each kept in `parts` and listed in `parts.l_parts`, so that a
    /// finished run can be summarized again with one of them changed ([`set_unavoidable_part`]).
    pub fn unavoidable_parts(mut self, parts: &[(&str, f64)]) -> Self {
        for (name, value) in parts {
            self.parts.insert((*name).into(), json!(value));
        }
        let names: Vec<&str> = parts.iter().map(|(name, _)| *name).collect();
        self.parts.insert("l_parts".into(), json!(names));
        self.l_ms = Some(parts.iter().map(|(_, value)| value).sum());
        self
    }

    pub fn part(mut self, name: &str, value: impl Into<Value>) -> Self {
        self.parts.insert(name.into(), value.into());
        self
    }

    pub fn failed(mut self, error: impl Into<String>) -> Self {
        self.ok = false;
        self.error = Some(error.into());
        self
    }

    /// Facade's own time, E = T - L.
    pub fn own_ms(&self) -> Option<f64> {
        self.l_ms.map(|l| self.t_ms - l)
    }

    /// The budget for Facade's own time: max(10 ms, 10% of T).
    pub fn budget_ms(&self) -> f64 {
        BUDGET_FLOOR_MS.max(BUDGET_SHARE * self.t_ms)
    }

    pub fn within_budget(&self) -> Option<bool> {
        self.own_ms().map(|e| e <= self.budget_ms())
    }

    pub fn to_json(&self) -> Value {
        json!({
            "suite": self.suite, "cell": self.cell, "batch": self.batch, "i": self.i,
            "at_ns": self.at_ns, "ok": self.ok, "error": self.error,
            "t_ms": self.t_ms, "l_ms": self.l_ms, "parts": self.parts,
        })
    }

    pub fn from_json(value: &Value) -> Result<Self, String> {
        let text = |key: &str| {
            value[key]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| format!("a sample without {key}: {value}"))
        };
        let number = |key: &str| value[key].as_u64().unwrap_or(0);
        Ok(Self {
            suite: text("suite")?,
            cell: text("cell")?,
            batch: number("batch") as u32,
            i: number("i") as u32,
            at_ns: number("at_ns"),
            ok: value["ok"].as_bool().unwrap_or(false),
            error: value["error"].as_str().map(str::to_string),
            t_ms: value["t_ms"].as_f64().unwrap_or(0.0),
            l_ms: value["l_ms"].as_f64(),
            parts: value["parts"].as_object().cloned().unwrap_or_default(),
        })
    }

    /// Whether the sample measures time, not resources.
    fn timed(&self) -> bool {
        self.t_ms > 0.0 || self.l_ms.is_some()
    }
}

/// Sets part `name` to `value` in every sample whose L lists it, and sums L again: for example
/// the wait before Enter a CLI really needs, once measured.
pub fn set_unavoidable_part(samples: &mut [Sample], name: &str, value: f64) {
    for sample in samples {
        let Some(names) = sample
            .parts
            .get("l_parts")
            .and_then(Value::as_array)
            .cloned()
        else {
            continue;
        };
        if !names.iter().any(|listed| listed == name) {
            continue;
        }
        sample.parts.insert(name.into(), json!(value));
        let sum = names
            .iter()
            .filter_map(Value::as_str)
            .map(|listed| {
                sample
                    .parts
                    .get(listed)
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
            })
            .sum();
        sample.l_ms = Some(sum);
    }
}

/// Appends samples to `<out>/samples.jsonl` as they are taken, each line flushed, so a run that
/// stops early keeps what it measured.
pub struct Recorder {
    out: PathBuf,
    file: std::fs::File,
    manifest: Value,
}

impl Recorder {
    /// Creates `out` and writes its manifest; `samples.jsonl` is appended to, so a run may resume.
    pub fn create(out: &Path, manifest: Value) -> std::io::Result<Self> {
        std::fs::create_dir_all(out)?;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(out.join("samples.jsonl"))?;
        let recorder = Self {
            out: out.to_path_buf(),
            file,
            manifest,
        };
        recorder.write_manifest()?;
        Ok(recorder)
    }

    pub fn out(&self) -> &Path {
        &self.out
    }

    pub fn add(&mut self, sample: &Sample) -> std::io::Result<()> {
        let mut line = sample.to_json().to_string();
        line.push('\n');
        self.file.write_all(line.as_bytes())?;
        self.file.flush()
    }

    /// Sets `key` in the manifest, such as the RTTs measured during the run, and rewrites it.
    pub fn note(&mut self, key: &str, value: Value) -> std::io::Result<()> {
        self.manifest[key] = value;
        self.write_manifest()
    }

    /// Notes the end time, and writes `summary.json` and `table.md` from all of `samples.jsonl`.
    pub fn finish(mut self) -> std::io::Result<Value> {
        self.note("ended_ns", json!(now_ns()))?;
        self.note("ended_unix_s", json!(unix_seconds()))?;
        self.note("clock_after", clock_anchor())?;
        summarize_folder(&self.out)
    }

    fn write_manifest(&self) -> std::io::Result<()> {
        write_json(&self.out.join("manifest.json"), &self.manifest)
    }
}

/// Reads `samples.jsonl` of `out`, and writes its `summary.json` and `table.md`.
pub fn summarize_folder(out: &Path) -> std::io::Result<Value> {
    summarize_folder_with(out, &[])
}

/// [`summarize_folder`] with unavoidable parts set anew ([`set_unavoidable_part`]): the summary
/// and table are then named after them, `summary.<name>-<value>.json`, beside the first.
pub fn summarize_folder_with(out: &Path, changed: &[(&str, f64)]) -> std::io::Result<Value> {
    let mut samples = read_samples(&out.join("samples.jsonl"))?;
    let mut suffix = String::new();
    for (name, value) in changed {
        set_unavoidable_part(&mut samples, name, *value);
        suffix.push_str(&format!(".{name}-{value}"));
    }
    let summary = summarize(&samples);
    write_json(&out.join(format!("summary{suffix}.json")), &summary)?;
    std::fs::write(out.join(format!("table{suffix}.md")), table(&summary))?;
    Ok(summary)
}

pub fn read_samples(path: &Path) -> std::io::Result<Vec<Sample>> {
    let text = std::fs::read_to_string(path)?;
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str::<Value>(line)
                .map_err(|err| err.to_string())
                .and_then(|value| Sample::from_json(&value))
                .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))
        })
        .collect()
}

pub fn write_json(path: &Path, value: &Value) -> std::io::Result<()> {
    let mut text = serde_json::to_string_pretty(value).map_err(std::io::Error::other)?;
    text.push('\n');
    std::fs::write(path, text)
}

/// The manifest of a run on this machine: `fields` (the build's version and package hash, the
/// suite, RTTs, CLI versions, ...) and what the machine is: its `role` (`mac`, `linux-ref`, `w`,
/// ...), OS, CPU, memory and load. Never addresses, host names or accounts.
pub fn manifest(role: &str, fields: Map<String, Value>) -> Value {
    let mut manifest = json!({
        "role": role,
        "os": std::env::consts::OS,
        "os_version": os_version(),
        "arch": std::env::consts::ARCH,
        "cpu": cpu_model(),
        "cpus": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
        "memory_gb": memory_total_gb(),
        "load_at_start": load_average(),
        "started_ns": now_ns(),
        "started_unix_s": unix_seconds(),
        "clock_before": clock_anchor(),
    });
    for (key, value) in fields {
        manifest[key] = value;
    }
    manifest
}

/// The monotonic clock of [`now_ns`] and the wall clock read together, so that times on one can
/// be placed on the other: file times against samples.
pub fn clock_anchor() -> Value {
    let before = now_ns();
    let unix_ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos() as u64);
    let after = now_ns();
    json!({ "monotonic_ns": before / 2 + after / 2, "unix_ns": unix_ns, "spread_ns": after - before })
}

/// The machine's load averages over 1, 5 and 15 minutes; None on Windows, which has none.
pub fn load() -> Option<[f64; 3]> {
    load_average()
}

/// Wall-clock seconds since 1970, for the manifest's start and end.
fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The SHA-256 of a file in hex, for the manifest's package hash.
pub fn file_sha256(path: &Path) -> std::io::Result<String> {
    use sha2::Digest;
    let mut hasher = sha2::Sha256::new();
    let mut file = std::fs::File::open(path)?;
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// The value at nearest rank `ceil(p n)` of sorted `values`.
pub fn nearest_rank(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = ((p * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len());
    Some(sorted[rank - 1])
}

/// The 95% interval of quantile `p` of sorted `values` by order statistics: the ranks l and u
/// with P(X(l) <= q <= X(u)) >= 95%, from the binomial count of samples below q. Where n is too
/// small for that, the interval reaches the smallest or largest value and `exact` is false.
pub fn quantile_interval(sorted: &[f64], p: f64) -> Value {
    let n = sorted.len();
    if n == 0 {
        return Value::Null;
    }
    let cdf = binomial_cdf(n, p);
    // The largest l with P(B <= l - 1) <= 2.5%, and the smallest u with P(B <= u - 1) >= 97.5%.
    let lower = (1..=n).rev().find(|&l| cdf[l - 1] <= 0.025);
    let upper = (1..=n).find(|&u| cdf[u - 1] >= 0.975);
    json!({
        "low": sorted[lower.unwrap_or(1) - 1],
        "high": sorted[upper.unwrap_or(n) - 1],
        "exact": lower.is_some() && upper.is_some(),
    })
}

/// P(B <= k) for k in 0..=n, B ~ Binomial(n, p).
fn binomial_cdf(n: usize, p: f64) -> Vec<f64> {
    let (ln_p, ln_q) = (p.ln(), (1.0 - p).ln());
    let mut ln_choose = 0.0;
    let mut total = 0.0;
    (0..=n)
        .map(|k| {
            if k > 0 {
                ln_choose += ((n - k + 1) as f64).ln() - (k as f64).ln();
            }
            total += (ln_choose + k as f64 * ln_p + (n - k) as f64 * ln_q).exp();
            total.min(1.0)
        })
        .collect()
}

/// p50, p95, p99, mean, min, max and the intervals of p50 and p95 of the finite `values`.
pub fn distribution(mut values: Vec<f64>) -> Value {
    values.retain(|value| value.is_finite());
    values.sort_by(f64::total_cmp);
    if values.is_empty() {
        return json!({ "n": 0 });
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    json!({
        "n": values.len(),
        "p50": nearest_rank(&values, 0.50), "p95": nearest_rank(&values, 0.95),
        "p99": nearest_rank(&values, 0.99),
        "mean": mean, "min": values[0], "max": values[values.len() - 1],
        "p50_interval": quantile_interval(&values, 0.50),
        "p95_interval": quantile_interval(&values, 0.95),
    })
}

/// Least-squares slope of `(ns, value)` points, per hour.
fn slope_per_hour(points: &[(u64, f64)]) -> Option<f64> {
    if points.len() < 2 {
        return None;
    }
    let base = points[0].0;
    let xs: Vec<f64> = points
        .iter()
        .map(|(ns, _)| (ns - base) as f64 / 3.6e12)
        .collect();
    let n = points.len() as f64;
    let mean_x = xs.iter().sum::<f64>() / n;
    let mean_y = points.iter().map(|(_, y)| y).sum::<f64>() / n;
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (x, (_, y)) in xs.iter().zip(points) {
        sxy += (x - mean_x) * (y - mean_y);
        sxx += (x - mean_x) * (x - mean_x);
    }
    (sxx > 0.0).then(|| sxy / sxx)
}

/// The summary of `samples`, one entry per cell in the order cells first appear.
pub fn summarize(samples: &[Sample]) -> Value {
    let mut order: Vec<&str> = Vec::new();
    let mut cells: HashMap<&str, Vec<&Sample>> = HashMap::new();
    for sample in samples {
        cells
            .entry(&sample.cell)
            .or_insert_with(|| {
                order.push(&sample.cell);
                Vec::new()
            })
            .push(sample);
    }
    let summaries: Vec<Value> = order
        .iter()
        .map(|cell| summarize_cell(cell, &cells[cell]))
        .collect();
    json!({ "cells": summaries })
}

fn summarize_cell(cell: &str, samples: &[&Sample]) -> Value {
    let failures: Vec<&&Sample> = samples.iter().filter(|sample| !sample.ok).collect();
    let mut errors: Vec<&str> = Vec::new();
    for error in failures.iter().filter_map(|sample| sample.error.as_deref()) {
        if !errors.contains(&error) && errors.len() < 5 {
            errors.push(error);
        }
    }
    let ok: Vec<&Sample> = samples.iter().copied().filter(|sample| sample.ok).collect();
    let mut summary = json!({
        "cell": cell,
        "suite": samples[0].suite,
        "n": samples.len(),
        "failures": failures.len(),
        "errors": errors,
    });
    let resources = !samples.iter().any(|sample| sample.timed());
    if !resources {
        summary["kind"] = json!("time");
        summary["t_ms"] = distribution(ok.iter().map(|sample| sample.t_ms).collect());
        // The spread of the batches' medians: how far repeated runs move this cell.
        let mut batches: Vec<u32> = ok.iter().map(|sample| sample.batch).collect();
        batches.sort_unstable();
        batches.dedup();
        let medians: Vec<f64> = batches
            .iter()
            .filter_map(|batch| {
                let mut values: Vec<f64> = ok
                    .iter()
                    .filter(|sample| sample.batch == *batch)
                    .map(|sample| sample.t_ms)
                    .collect();
                values.sort_by(f64::total_cmp);
                nearest_rank(&values, 0.5)
            })
            .collect();
        summary["batch_p50s"] = json!(medians);
        summary["spread"] = json!(spread(&medians));
        let with_l: Vec<&&Sample> = ok.iter().filter(|sample| sample.l_ms.is_some()).collect();
        if with_l.is_empty() {
            summary["pass"] = json!(failures.is_empty());
        } else {
            summary["l_ms"] = distribution(with_l.iter().filter_map(|s| s.l_ms).collect());
            summary["e_ms"] = distribution(with_l.iter().filter_map(|s| s.own_ms()).collect());
            // Failed samples count against the share: they did not meet the budget.
            let within = with_l
                .iter()
                .filter(|sample| sample.within_budget() == Some(true))
                .count();
            let share = within as f64 / (with_l.len() + failures.len()) as f64;
            summary["within_budget"] = json!(share);
            summary["pass"] = json!(share >= PASS_SHARE && failures.is_empty());
        }
    } else {
        summary["kind"] = json!("resource");
        summary["pass"] = json!(failures.is_empty());
    }
    summary["parts"] = summarize_parts(&ok, resources.then_some(failures.len()));
    summary
}

/// For each numeric part, report median, p95, peak and the slope of steady samples. Resource
/// coverage counts explicit null values and failed snapshots as attempts.
fn summarize_parts(samples: &[&Sample], failed_resources: Option<usize>) -> Value {
    let mut keys: Vec<&str> = Vec::new();
    for sample in samples {
        for (key, value) in &sample.parts {
            if (value.is_number() || (failed_resources.is_some() && value.is_null()))
                && !keys.contains(&key.as_str())
            {
                keys.push(key);
            }
        }
    }
    let mut parts = Map::new();
    for key in keys {
        let mut recorded = 0;
        let points: Vec<(u64, f64, bool)> = samples
            .iter()
            .filter_map(|sample| {
                let warm = sample.parts.get("warmup") == Some(&Value::Bool(true));
                let value = sample.parts.get(key)?;
                recorded += 1;
                value
                    .as_f64()
                    .filter(|value| value.is_finite())
                    .map(|value| (sample.at_ns, value, warm))
            })
            .collect();
        let mut values: Vec<f64> = points.iter().map(|(_, value, _)| *value).collect();
        values.sort_by(f64::total_cmp);
        let mut part = json!({
            "n": values.len(),
            "median": nearest_rank(&values, 0.5),
            "p95": nearest_rank(&values, 0.95),
            "peak": values.last(),
        });
        if let Some(failed) = failed_resources {
            let attempted = recorded + failed;
            part["coverage"] = json!({
                "complete": values.len(),
                "attempted": attempted,
                "fraction": values.len() as f64 / attempted as f64,
            });
        }
        let steady: Vec<(u64, f64)> = points
            .iter()
            .filter(|(_, _, warm)| !warm)
            .map(|(ns, value, _)| (*ns, *value))
            .collect();
        let span = match (steady.first(), steady.last()) {
            (Some(first), Some(last)) => last.0.saturating_sub(first.0),
            _ => 0,
        };
        if span >= SLOPE_SPAN_NS {
            part["slope_per_hour"] = json!(slope_per_hour(&steady));
        }
        parts.insert(key.into(), part);
    }
    Value::Object(parts)
}

/// (max - min) / median of `values`, 0 with fewer than two.
fn spread(values: &[f64]) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let median = nearest_rank(&sorted, 0.5).unwrap_or(0.0);
    if median <= 0.0 {
        return 0.0;
    }
    (sorted[sorted.len() - 1] - sorted[0]) / median
}

fn ms(value: &Value) -> String {
    value
        .as_f64()
        .map(|value| format!("{value:.1}"))
        .unwrap_or_else(|| "–".into())
}

/// The summary as Markdown tables, one row per cell: times first, then resources.
pub fn table(summary: &Value) -> String {
    let cells = summary["cells"].as_array().cloned().unwrap_or_default();
    let mut text = String::new();
    let timed: Vec<&Value> = cells.iter().filter(|cell| cell["kind"] == "time").collect();
    if !timed.is_empty() {
        text.push_str(
            "| Cell | n | Failed | p50 ms (95% interval) | p95 ms (95% interval) | p99 ms | Max ms | E p50 ms | E p95 ms | E within budget | Pass |\n\
             | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |\n",
        );
        for cell in timed {
            let t = &cell["t_ms"];
            let interval = |key: &str| {
                format!(
                    "{} ({}–{})",
                    ms(&t[key]),
                    ms(&t[format!("{key}_interval")]["low"]),
                    ms(&t[format!("{key}_interval")]["high"])
                )
            };
            let share = cell["within_budget"]
                .as_f64()
                .map(|share| format!("{:.1}%", share * 100.0))
                .unwrap_or_else(|| "–".into());
            text.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
                cell["cell"].as_str().unwrap_or_default(),
                cell["n"],
                cell["failures"],
                interval("p50"),
                interval("p95"),
                ms(&t["p99"]),
                ms(&t["max"]),
                ms(&cell["e_ms"]["p50"]),
                ms(&cell["e_ms"]["p95"]),
                share,
                if cell["pass"] == true { "yes" } else { "no" },
            ));
        }
    }
    let resources: Vec<&Value> = cells
        .iter()
        .filter(|cell| cell["kind"] == "resource")
        .collect();
    if !resources.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(
            "| Cell | Value | n | Median | p95 | Peak | Slope per hour | Coverage |\n\
             | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |\n",
        );
        for cell in resources {
            let Some(parts) = cell["parts"].as_object() else {
                continue;
            };
            for (key, part) in parts {
                let coverage = part["coverage"]["attempted"].as_u64().map_or_else(
                    || "–".to_owned(),
                    |attempted| format!("{}/{attempted}", part["coverage"]["complete"]),
                );
                text.push_str(&format!(
                    "| {} | {key} | {} | {} | {} | {} | {} | {coverage} |\n",
                    cell["cell"].as_str().unwrap_or_default(),
                    part["n"],
                    ms(&part["median"]),
                    ms(&part["p95"]),
                    ms(&part["peak"]),
                    ms(&part["slope_per_hour"]),
                ));
            }
        }
    }
    text
}

/// Each cell of `summary` that `baseline` also has, against it: for times p50, p95 and E p95;
/// for resources each value's median and peak. A change is beyond the noise when it is larger
/// than [`NOISE_FLOOR`], than the spread of either run's batch medians, and than
/// [`ABSOLUTE_FLOOR`].
pub fn compare(summary: &Value, baseline: &Value) -> Value {
    let empty = Vec::new();
    let before: HashMap<&str, &Value> = baseline["cells"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter_map(|cell| Some((cell["cell"].as_str()?, cell)))
        .collect();
    let mut compared = Vec::new();
    let mut missing = Vec::new();
    for cell in summary["cells"].as_array().unwrap_or(&empty) {
        let name = cell["cell"].as_str().unwrap_or_default();
        let Some(old) = before.get(name) else {
            missing.push(name);
            continue;
        };
        let noise = NOISE_FLOOR
            .max(cell["spread"].as_f64().unwrap_or(0.0))
            .max(old["spread"].as_f64().unwrap_or(0.0));
        let mut measures = Vec::new();
        let mut measure = |what: String, now: &Value, then: &Value| {
            let (Some(now), Some(then)) = (now.as_f64(), then.as_f64()) else {
                return;
            };
            let change = if then.abs() > f64::EPSILON {
                (now - then) / then.abs()
            } else {
                0.0
            };
            let beyond = change.abs() > noise && (now - then).abs() > ABSOLUTE_FLOOR;
            measures.push(json!({
                "measure": what, "now": now, "baseline": then, "change": change,
                "beyond_noise": beyond,
                "worse": beyond && change > 0.0,
            }));
        };
        if cell["kind"] == "time" {
            for key in ["p50", "p95"] {
                measure(format!("t_ms.{key}"), &cell["t_ms"][key], &old["t_ms"][key]);
            }
            measure("e_ms.p95".into(), &cell["e_ms"]["p95"], &old["e_ms"]["p95"]);
        } else if let Some(parts) = cell["parts"].as_object() {
            for (key, part) in parts {
                for stat in ["median", "peak"] {
                    measure(
                        format!("{key}.{stat}"),
                        &part[stat],
                        &old["parts"][key][stat],
                    );
                }
            }
        }
        let worse = measures.iter().any(|measure| measure["worse"] == true);
        compared
            .push(json!({ "cell": name, "noise": noise, "worse": worse, "measures": measures }));
    }
    json!({ "cells": compared, "not_in_baseline": missing })
}

/// A process's resources at one moment. Memory is what each platform counts as the process's
/// own: macOS's footprint, Linux's PSS, Windows' private working set (`commit_mb` adds Windows'
/// private commit). NaN or 0 where the process cannot be read.
#[derive(Clone, Copy, Debug)]
pub struct Usage {
    pub mb: f64,
    pub commit_mb: Option<f64>,
    pub cpu_seconds: f64,
    pub threads: usize,
    /// Open file descriptors; on Windows, handles.
    pub handles: usize,
}

impl Usage {
    /// As sample parts, each name prefixed with `prefix`, e.g. `daemon_mb`.
    pub fn parts(&self, prefix: &str) -> Map<String, Value> {
        let mut parts = Map::new();
        parts.insert(format!("{prefix}_mb"), json!(self.mb));
        if let Some(commit) = self.commit_mb {
            parts.insert(format!("{prefix}_commit_mb"), json!(commit));
        }
        parts.insert(format!("{prefix}_cpu_s"), json!(self.cpu_seconds));
        parts.insert(format!("{prefix}_threads"), json!(self.threads));
        parts.insert(format!("{prefix}_handles"), json!(self.handles));
        parts
    }
}

pub fn usage(pid: i32) -> Usage {
    Usage {
        mb: platform::memory_mb(pid),
        commit_mb: platform::commit_mb(pid),
        cpu_seconds: platform::cpu_seconds(pid),
        threads: platform::threads(pid),
        handles: platform::handles(pid),
    }
}

/// The memory a process counts as its own, in MB (see [`Usage`]).
pub fn memory_mb(pid: i32) -> f64 {
    platform::memory_mb(pid)
}

pub fn cpu_seconds(pid: i32) -> f64 {
    platform::cpu_seconds(pid)
}

/// Every running process's parent, by process ID.
pub fn process_parents() -> HashMap<i32, i32> {
    platform::process_parents()
}

/// The CPU time the calling thread has used so far, in seconds: a sampler's own cost.
pub fn thread_cpu_seconds() -> f64 {
    #[cfg(unix)]
    {
        // SAFETY: plain data, written by the call.
        let mut time: libc::timespec = unsafe { std::mem::zeroed() };
        // SAFETY: a valid timespec for the calling thread's clock.
        if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) } == 0 {
            return time.tv_sec as f64 + time.tv_nsec as f64 / 1e9;
        }
        f64::NAN
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
        let ticks =
            |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
        // SAFETY: FILETIMEs are plain data, written by the call.
        let mut times: [FILETIME; 4] = unsafe { std::mem::zeroed() };
        let [created, exited, kernel, user] = &mut times;
        // SAFETY: the pseudo handle of the calling thread, and valid FILETIMEs.
        let ok = unsafe { GetThreadTimes(GetCurrentThread(), created, exited, kernel, user) };
        if ok != 0 {
            return (ticks(times[2]) + ticks(times[3])) as f64 / 1e7;
        }
        f64::NAN
    }
}

/// The machine's paging counters so far, for differences between looks: Linux's swap-ins,
/// swap-outs and major faults (pages), macOS's page-ins, page-outs and swap-outs (pages),
/// Windows' commit charge and limit (MB).
pub fn paging() -> Map<String, Value> {
    platform::paging()
}

/// `pid` and all the processes below it, from a [`process_parents`] snapshot.
pub fn process_tree(parents: &HashMap<i32, i32>, pid: i32) -> Vec<i32> {
    let mut children: HashMap<i32, Vec<i32>> = HashMap::new();
    for (child, parent) in parents {
        children.entry(*parent).or_default().push(*child);
    }
    let mut tree = vec![pid];
    let mut i = 0;
    while i < tree.len() {
        if let Some(below) = children.get(&tree[i]) {
            for child in below {
                if !tree.contains(child) {
                    tree.push(*child);
                }
            }
        }
        i += 1;
    }
    tree
}

/// The whole machine: CPU time used and available so far (seconds over all cores), and memory
/// in use and installed (MB).
#[derive(Clone, Copy, Debug, Default)]
pub struct Machine {
    pub cpu_busy_s: f64,
    pub cpu_total_s: f64,
    pub mem_used_mb: f64,
    pub mem_total_mb: f64,
    #[cfg(any(target_os = "linux", test))]
    proc_stat_cpu: Option<[u64; 10]>,
}

impl Machine {
    /// The share of all cores busy between `before` and `self`, in percent.
    pub fn cpu_percent_since(&self, before: &Machine) -> f64 {
        self.checked_cpu_percent_since(before).unwrap_or(f64::NAN)
    }

    fn checked_cpu_percent_since(&self, before: &Self) -> Result<f64, Cow<'static, str>> {
        #[cfg(any(target_os = "linux", test))]
        if let (Some(current), Some(earlier)) = (self.proc_stat_cpu, before.proc_stat_cpu) {
            let fields = [
                "user",
                "nice",
                "system",
                "idle",
                "iowait",
                "irq",
                "softirq",
                "steal",
                "guest",
                "guest_nice",
            ];
            let mut deltas = [0u64; 10];
            for (index, name) in fields.into_iter().enumerate() {
                deltas[index] = current[index]
                    .checked_sub(earlier[index])
                    .ok_or_else(|| format!("{name} counter decreased"))?;
            }
            // Guest and guest_nice are already included in user and nice.
            let total: u128 = deltas[..8].iter().copied().map(u128::from).sum();
            let idle = u128::from(deltas[3]) + u128::from(deltas[4]);
            return busy_percentage((total - idle) as f64, total as f64);
        }
        busy_percentage(
            self.cpu_busy_s - before.cpu_busy_s,
            self.cpu_total_s - before.cpu_total_s,
        )
    }
}

fn busy_percentage(busy: f64, total: f64) -> Result<f64, Cow<'static, str>> {
    if !(busy.is_finite() && total.is_finite()) {
        return Err("host CPU counters unavailable".into());
    }
    if total <= 0.0 {
        return Err("host CPU total did not advance".into());
    }
    if !(0.0..=total).contains(&busy) {
        return Err("host CPU utilization outside 0–100%".into());
    }
    Ok(100.0 * (busy / total))
}

#[cfg(any(target_os = "linux", test))]
fn proc_stat_cpu(stat: &str) -> Option<[u64; 10]> {
    let mut values = stat.lines().next()?.split_whitespace();
    if values.next()? != "cpu" {
        return None;
    }
    let mut cpu = [0; 10];
    for (index, value) in cpu.iter_mut().enumerate() {
        *value = if index < 8 {
            values.next()?
        } else {
            values.next().unwrap_or("0")
        }
        .parse()
        .ok()?;
    }
    Some(cpu)
}

pub fn machine() -> Machine {
    platform::machine()
}

/// What the kernel reports about memory: whether macOS's memory pressure has reached its warning
/// level, and how much the machine has swapped out since it started (MB), from macOS's and
/// Linux's swap-out counters. Windows reports neither.
#[derive(Clone, Copy, Debug, Default)]
pub struct MemoryPressure {
    pub warned: bool,
    pub swapped_out_mb: Option<f64>,
}

pub fn memory_pressure() -> MemoryPressure {
    platform::memory_pressure()
}

/// `pages` of the operating system's page size, in MB.
#[cfg(unix)]
fn pages_mb(pages: f64) -> Option<f64> {
    // SAFETY: sysconf reads the operating system's page size.
    let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    (size > 0).then(|| pages * size as f64 / (1024.0 * 1024.0))
}

/// The file name of a process's program, such as `facade-mcp` or `OpenConsole.exe`.
pub fn process_name(pid: i32) -> Option<String> {
    platform::process_name(pid)
}

#[cfg(any(target_os = "macos", windows))]
fn run_text(program: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(program)
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(target_os = "macos")]
fn os_version() -> Option<String> {
    run_text("sw_vers", &["-productVersion"]).map(|version| format!("macOS {version}"))
}

#[cfg(target_os = "linux")]
fn os_version() -> Option<String> {
    let release = std::fs::read_to_string("/etc/os-release").ok()?;
    release
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))
        .map(|name| name.trim_matches('"').to_string())
}

#[cfg(windows)]
fn os_version() -> Option<String> {
    run_text("cmd", &["/c", "ver"])
}

#[cfg(target_os = "macos")]
fn cpu_model() -> Option<String> {
    run_text("/usr/sbin/sysctl", &["-n", "machdep.cpu.brand_string"])
}

#[cfg(target_os = "linux")]
fn cpu_model() -> Option<String> {
    let info = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    info.lines()
        .find(|line| line.starts_with("model name"))
        .and_then(|line| line.split(':').nth(1))
        .map(|name| name.trim().to_string())
}

#[cfg(windows)]
fn cpu_model() -> Option<String> {
    std::env::var("PROCESSOR_IDENTIFIER").ok()
}

#[cfg(target_os = "macos")]
fn memory_total_gb() -> Option<f64> {
    process::macos::physical_bytes().map(|bytes| bytes as f64 / 1e9)
}

#[cfg(target_os = "linux")]
fn memory_total_gb() -> Option<f64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb: f64 = info
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    Some(kb * 1024.0 / 1e9)
}

#[cfg(windows)]
fn memory_total_gb() -> Option<f64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: plain data, its length set as the call requires.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: the structure is valid and sized.
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then(|| status.ullTotalPhys as f64 / 1e9)
}

/// The 1, 5 and 15 minute load averages; Windows has none.
#[cfg(unix)]
fn load_average() -> Option<[f64; 3]> {
    let mut load = [0.0f64; 3];
    // SAFETY: three doubles, as asked for.
    (unsafe { libc::getloadavg(load.as_mut_ptr(), 3) } == 3).then_some(load)
}

#[cfg(windows)]
fn load_average() -> Option<[f64; 3]> {
    None
}

#[cfg(target_os = "macos")]
mod platform {
    use super::process::macos;

    /// `phys_footprint`, as Activity Monitor's Memory column shows it.
    pub fn memory_mb(pid: i32) -> f64 {
        macos::resources(pid)
            .as_ref()
            .map_or(f64::NAN, macos::footprint_mb)
    }

    pub fn commit_mb(_pid: i32) -> Option<f64> {
        None
    }

    pub fn cpu_seconds(pid: i32) -> f64 {
        macos::resources(pid)
            .as_ref()
            .and_then(macos::cpu_seconds)
            .unwrap_or(f64::NAN)
    }

    fn task_info(pid: i32) -> Option<libc::proc_taskinfo> {
        // SAFETY: plain data, written by the call within its size.
        let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_taskinfo>() as i32;
        // SAFETY: the buffer has the size given.
        let got = unsafe {
            libc::proc_pidinfo(pid, libc::PROC_PIDTASKINFO, 0, (&raw mut info).cast(), size)
        };
        (got == size).then_some(info)
    }

    pub fn threads(pid: i32) -> usize {
        task_info(pid).map_or(0, |info| info.pti_threadnum.max(0) as usize)
    }

    pub fn process_parents() -> std::collections::HashMap<i32, i32> {
        macos::process_parents().unwrap_or_default()
    }

    pub fn paging() -> super::Map<String, super::Value> {
        macos::paging(macos::vm_stats().as_ref())
    }

    pub fn memory_pressure() -> super::MemoryPressure {
        super::MemoryPressure {
            // The kernel reports 1 for normal, 2 for a warning and 4 for critical.
            warned: macos::pressure_level().is_some_and(|level| level >= 2),
            swapped_out_mb: macos::vm_stats().and_then(|vm| super::pages_mb(vm.swapouts as f64)),
        }
    }

    pub fn machine() -> super::Machine {
        macos::machine(macos::vm_stats().as_ref())
    }

    pub fn process_name(pid: i32) -> Option<String> {
        let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: the buffer has the size given.
        let length =
            unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
        if length <= 0 {
            return None;
        }
        path.truncate(length as usize);
        let path = String::from_utf8_lossy(&path).into_owned();
        Some(path.rsplit('/').next().unwrap_or(&path).to_string())
    }

    pub fn handles(pid: i32) -> usize {
        // SAFETY: with no buffer, the call returns the size the list needs.
        let bytes =
            unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
        bytes.max(0) as usize / std::mem::size_of::<libc::proc_fdinfo>()
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::process::linux;

    fn kb_field(text: &str, field: &str) -> Option<f64> {
        text.lines()
            .find_map(|line| line.strip_prefix(field))?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    }

    pub(super) fn pss_mb(smaps: &str) -> Option<f64> {
        kb_field(smaps, "Pss:").map(|kb| kb / 1024.0)
    }

    /// PSS: pages shared between processes count shared out among them.
    pub fn memory_mb(pid: i32) -> f64 {
        std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup"))
            .ok()
            .and_then(|smaps| pss_mb(&smaps))
            .unwrap_or(f64::NAN)
    }

    pub fn commit_mb(_pid: i32) -> Option<f64> {
        None
    }

    pub fn cpu_seconds(pid: i32) -> f64 {
        linux::cpu_seconds(pid)
    }

    pub fn threads(pid: i32) -> usize {
        std::fs::read_to_string(format!("/proc/{pid}/status"))
            .ok()
            .and_then(|status| kb_field(&status, "Threads:"))
            .map_or(0, |n| n as usize)
    }

    pub fn handles(pid: i32) -> usize {
        std::fs::read_dir(format!("/proc/{pid}/fd")).map_or(0, |dir| dir.count())
    }

    pub fn process_parents() -> std::collections::HashMap<i32, i32> {
        let mut parents = std::collections::HashMap::new();
        for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.parse::<i32>().ok())
            else {
                continue;
            };
            let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
                continue;
            };
            // `pid (comm) state ppid ...`, where comm may hold spaces and parentheses.
            if let Some(ppid) = stat
                .rsplit_once(')')
                .and_then(|(_, rest)| rest.split_whitespace().nth(1))
                .and_then(|n| n.parse::<i32>().ok())
            {
                parents.insert(pid, ppid);
            }
        }
        parents
    }

    /// CPU from /proc/stat (all but idle and iowait), memory as MemTotal less MemAvailable.
    pub fn machine() -> super::Machine {
        let ticks = linux::clock_ticks();
        let stat = std::fs::read_to_string("/proc/stat").unwrap_or_default();
        let proc_stat_cpu = super::proc_stat_cpu(&stat);
        let (busy, total) = proc_stat_cpu.map_or((f64::NAN, f64::NAN), |cpu| {
            let total: u128 = cpu[..8].iter().copied().map(u128::from).sum();
            let idle = u128::from(cpu[3]) + u128::from(cpu[4]);
            ((total - idle) as f64 / ticks, total as f64 / ticks)
        });
        let meminfo = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let total_mb = kb_field(&meminfo, "MemTotal:").unwrap_or(f64::NAN) / 1024.0;
        let available_mb = kb_field(&meminfo, "MemAvailable:").unwrap_or(f64::NAN) / 1024.0;
        super::Machine {
            cpu_busy_s: busy,
            cpu_total_s: total,
            mem_used_mb: total_mb - available_mb,
            mem_total_mb: total_mb,
            proc_stat_cpu,
        }
    }

    pub fn paging() -> super::Map<String, super::Value> {
        let vmstat = std::fs::read_to_string("/proc/vmstat").unwrap_or_default();
        let mut counters = super::Map::new();
        for key in ["pswpin", "pswpout", "pgmajfault"] {
            if let Some(n) = vmstat
                .lines()
                .find_map(|line| line.strip_prefix(&format!("{key} ")))
                .and_then(|n| n.trim().parse::<f64>().ok())
            {
                counters.insert(key.into(), super::json!(n));
            }
        }
        counters
    }

    pub fn memory_pressure() -> super::MemoryPressure {
        let vmstat = std::fs::read_to_string("/proc/vmstat").unwrap_or_default();
        let pages = vmstat
            .lines()
            .find_map(|line| line.strip_prefix("pswpout "))
            .and_then(|n| n.trim().parse::<f64>().ok());
        super::MemoryPressure {
            warned: false,
            swapped_out_mb: pages.and_then(super::pages_mb),
        }
    }

    pub fn process_name(pid: i32) -> Option<String> {
        let program = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
        Some(program.file_name()?.to_string_lossy().into_owned())
    }
}

#[cfg(windows)]
mod platform {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessHandleCount, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    use super::process::windows;

    const MB: f64 = 1024.0 * 1024.0;

    pub(super) fn with_process<T>(pid: i32, read: impl FnOnce(HANDLE) -> Option<T>) -> Option<T> {
        // SAFETY: OpenProcess has no memory-safety preconditions; the handle is closed after use.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32) };
        if process.is_null() {
            return None;
        }
        let value = read(process);
        // SAFETY: opened above, closed once.
        unsafe { CloseHandle(process) };
        value
    }

    pub(super) fn memory_counters(process: HANDLE) -> Option<PROCESS_MEMORY_COUNTERS_EX2> {
        // SAFETY: plain data, written by the call within its size.
        let mut counters: PROCESS_MEMORY_COUNTERS_EX2 = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of_val(&counters) as u32;
        counters.cb = size;
        // SAFETY: the handle is open, and the counters have the size given.
        let ok = unsafe {
            GetProcessMemoryInfo(
                process,
                (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
                size,
            )
        };
        (ok != 0).then_some(counters)
    }

    /// The private working set, as Task Manager's default Memory column shows it.
    pub fn memory_mb(pid: i32) -> f64 {
        with_process(pid, memory_counters).map_or(f64::NAN, |c| c.PrivateWorkingSetSize as f64 / MB)
    }

    /// The private commit charge.
    pub fn commit_mb(pid: i32) -> Option<f64> {
        with_process(pid, memory_counters).map(|c| c.PrivateUsage as f64 / MB)
    }

    pub(super) fn process_times(process: HANDLE) -> Option<(u64, f64)> {
        use windows::filetime_ticks as ticks;
        // SAFETY: FILETIMEs are plain data, written by the call.
        let mut times: [FILETIME; 4] = unsafe { std::mem::zeroed() };
        let [created, exited, kernel, user] = &mut times;
        // SAFETY: the handle is open, and each time is a valid FILETIME.
        let ok = unsafe { GetProcessTimes(process, created, exited, kernel, user) };
        (ok != 0).then(|| {
            (
                ticks(times[0]),
                (ticks(times[2]) + ticks(times[3])) as f64 / 1e7,
            )
        })
    }

    pub fn cpu_seconds(pid: i32) -> f64 {
        with_process(pid, process_times).map_or(f64::NAN, |(_, cpu)| cpu)
    }

    pub fn threads(pid: i32) -> usize {
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        };
        // SAFETY: the snapshot is checked and closed; each entry has its size set.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return 0;
            }
            let mut entry: THREADENTRY32 = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
            let mut count = 0;
            let mut more = Thread32First(snapshot, &mut entry) != 0;
            while more {
                if entry.th32OwnerProcessID == pid as u32 {
                    count += 1;
                }
                more = Thread32Next(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
            count
        }
    }

    pub fn process_name(pid: i32) -> Option<String> {
        use windows_sys::Win32::System::Threading::{
            PROCESS_NAME_WIN32, QueryFullProcessImageNameW,
        };
        with_process(pid, |process| {
            let mut path = vec![0u16; 1024];
            let mut length = path.len() as u32;
            // SAFETY: the handle is open; the buffer holds `length` characters.
            let ok = unsafe {
                QueryFullProcessImageNameW(
                    process,
                    PROCESS_NAME_WIN32,
                    path.as_mut_ptr(),
                    &mut length,
                )
            };
            (ok != 0).then(|| {
                let path = String::from_utf16_lossy(&path[..length as usize]);
                path.rsplit('\\').next().unwrap_or(&path).to_string()
            })
        })
    }

    pub fn paging() -> super::Map<String, super::Value> {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut counters = super::Map::new();
        // SAFETY: plain data, its length set as the call requires.
        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        // SAFETY: the structure is valid and sized.
        if unsafe { GlobalMemoryStatusEx(&mut status) } != 0 {
            let commit = (status.ullTotalPageFile - status.ullAvailPageFile) as f64 / MB;
            counters.insert("commit_mb".into(), super::json!(commit));
            counters.insert(
                "commit_limit_mb".into(),
                super::json!(status.ullTotalPageFile as f64 / MB),
            );
        }
        counters
    }

    pub fn memory_pressure() -> super::MemoryPressure {
        super::MemoryPressure::default()
    }

    pub fn process_parents() -> std::collections::HashMap<i32, i32> {
        let mut parents = std::collections::HashMap::new();
        windows::walk(|entry| {
            parents.insert(entry.th32ProcessID as i32, entry.th32ParentProcessID as i32);
        })
        .map_or_else(|_| std::collections::HashMap::new(), |()| parents)
    }

    /// CPU from GetSystemTimes (kernel time includes idle), memory from GlobalMemoryStatusEx.
    pub fn machine() -> super::Machine {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        use windows_sys::Win32::System::Threading::GetSystemTimes;
        let seconds = |t: FILETIME| {
            ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) as f64 / 1e7
        };
        // SAFETY: plain data, written by the calls.
        let mut times: [FILETIME; 3] = unsafe { std::mem::zeroed() };
        let [idle, kernel, user] = &mut times;
        // SAFETY: three valid FILETIMEs.
        let ok = unsafe { GetSystemTimes(idle, kernel, user) } != 0;
        let (idle, kernel, user) = (seconds(times[0]), seconds(times[1]), seconds(times[2]));
        // SAFETY: plain data, its length set as the call requires.
        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        // SAFETY: the structure is valid and sized.
        let memory = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
        super::Machine {
            cpu_busy_s: if ok { kernel + user - idle } else { f64::NAN },
            cpu_total_s: if ok { kernel + user } else { f64::NAN },
            mem_used_mb: if memory {
                (status.ullTotalPhys - status.ullAvailPhys) as f64 / MB
            } else {
                0.0
            },
            mem_total_mb: if memory {
                status.ullTotalPhys as f64 / MB
            } else {
                0.0
            },
            #[cfg(test)]
            proc_stat_cpu: None,
        }
    }

    pub fn handles(pid: i32) -> usize {
        with_process(pid, |process| {
            let mut count = 0u32;
            // SAFETY: the handle is open; the count is written by the call.
            (unsafe { GetProcessHandleCount(process, &mut count) } != 0).then_some(count as usize)
        })
        .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn memory_pressure_reads_the_swap_out_counter() {
        let pressure = memory_pressure();
        assert!(
            pressure.swapped_out_mb.is_some_and(|mb| mb >= 0.0),
            "{pressure:?}"
        );
        #[cfg(target_os = "macos")]
        assert!(matches!(process::macos::pressure_level(), Some(1 | 2 | 4)));
    }

    fn timed(cell: &str, batch: u32, t: f64, l: Option<f64>) -> Sample {
        let sample = Sample::new("core", cell, batch, 0).total(t);
        match l {
            Some(l) => sample.unavoidable(l),
            None => sample,
        }
    }

    #[test]
    fn nearest_rank_takes_the_ceiling_rank() {
        let values: Vec<f64> = (1..=20).map(f64::from).collect();
        assert_eq!(nearest_rank(&values, 0.5), Some(10.0));
        assert_eq!(nearest_rank(&values, 0.95), Some(19.0));
        assert_eq!(nearest_rank(&values[..1], 0.95), Some(1.0));
        assert_eq!(nearest_rank(&[], 0.5), None);
    }

    #[test]
    fn the_median_interval_of_100_samples_spans_ranks_40_to_61() {
        let values: Vec<f64> = (1..=100).map(f64::from).collect();
        let interval = quantile_interval(&values, 0.5);
        assert_eq!(interval["low"], 40.0);
        assert_eq!(interval["high"], 61.0);
        assert_eq!(interval["exact"], true);
        let p95 = quantile_interval(&values, 0.95);
        assert_eq!(p95["low"], 90.0);
        // P(B <= 98) is 96.3% for B ~ Binomial(100, 0.95): the interval reaches rank 100.
        assert_eq!(p95["high"], 100.0);
        // Too few samples for a 95% interval of p95: it reaches the largest.
        let few = quantile_interval(&values[..10], 0.95);
        assert_eq!(few["high"], 10.0);
        assert_eq!(few["exact"], false);
    }

    #[test]
    fn a_cell_passes_with_95_percent_within_budget_and_no_failures() {
        // T 100, L 95: E 5 <= 10. Five of 100 at E 20 still pass.
        let mut samples: Vec<Sample> = (0..95).map(|_| timed("s1", 1, 100.0, Some(95.0))).collect();
        samples.extend((0..5).map(|_| timed("s1", 2, 100.0, Some(80.0))));
        let summary = summarize(&samples);
        assert_eq!(summary["cells"][0]["within_budget"], 0.95);
        assert_eq!(summary["cells"][0]["pass"], true);
        samples.push(timed("s1", 3, 100.0, Some(95.0)).failed("not delivered"));
        let summary = summarize(&samples);
        assert_eq!(summary["cells"][0]["failures"], 1);
        assert_eq!(summary["cells"][0]["errors"][0], "not delivered");
        assert_eq!(summary["cells"][0]["pass"], false);
    }

    #[test]
    fn an_unavoidable_part_can_be_set_again() {
        let sample = Sample::new("core", "s1", 1, 0)
            .total(100.0)
            .unavoidable_parts(&[("cli_ms", 2.0), ("enter_need_ms", 0.0), ("hello_ms", 1.0)]);
        assert_eq!(sample.l_ms, Some(3.0));
        let mut samples = vec![sample, Sample::new("core", "s5", 1, 0).total(10.0)];
        set_unavoidable_part(&mut samples, "enter_need_ms", 40.0);
        assert_eq!(samples[0].l_ms, Some(43.0));
        assert_eq!(samples[0].parts["enter_need_ms"], 40.0);
        assert_eq!(samples[1].l_ms, None);
    }

    #[test]
    fn the_budget_is_ten_percent_of_long_totals() {
        let sample = timed("s5", 1, 400.0, Some(365.0));
        assert_eq!(sample.budget_ms(), 40.0);
        assert_eq!(sample.within_budget(), Some(true));
        assert_eq!(
            timed("s5", 1, 50.0, Some(39.0)).within_budget(),
            Some(false)
        );
    }

    #[test]
    fn resources_summarize_as_median_peak_and_slope_after_warmup() {
        let start = 1_000_000_000_000u64;
        let minute = 60 * 1_000_000_000u64;
        let samples: Vec<Sample> = (0..61u64)
            .map(|k| {
                let mut sample = Sample::new("soak", "r4.daemon", 1, k as u32)
                    .part("mb", 100.0 + k as f64 / 6.0)
                    .part("warmup", k < 30);
                sample.at_ns = start + k * minute;
                sample
            })
            .collect();
        let summary = summarize(&samples);
        let cell = &summary["cells"][0];
        assert_eq!(cell["kind"], "resource");
        assert_eq!(cell["parts"]["mb"]["peak"], 110.0);
        // 1/6 MB a minute is 10 MB an hour.
        let slope = cell["parts"]["mb"]["slope_per_hour"].as_f64().unwrap();
        assert!((slope - 10.0).abs() < 1e-6, "{slope}");
        assert!(table(&summary).contains("| r4.daemon | mb | 61 |"));
    }

    #[test]
    fn samples_round_trip_through_their_lines() {
        let dir = std::env::temp_dir().join(format!("facade-perf-{}", std::process::id()));
        let mut recorder = Recorder::create(&dir, manifest("test", Map::new())).unwrap();
        let sample = timed("c5.list", 2, 14.5, Some(9.0)).part("control_ms", 9.0);
        recorder.add(&sample).unwrap();
        recorder.add(&timed("c5.list", 3, 15.0, None)).unwrap();
        let summary = recorder.finish().unwrap();
        assert_eq!(read_samples(&dir.join("samples.jsonl")).unwrap()[0], sample);
        assert_eq!(summary["cells"][0]["n"], 2);
        assert!(
            std::fs::read_to_string(dir.join("table.md"))
                .unwrap()
                .contains("| c5.list | 2 | 0 |")
        );
        let manifest: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("manifest.json")).unwrap())
                .unwrap();
        assert!(manifest["ended_ns"].as_u64().unwrap() >= manifest["started_ns"].as_u64().unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn compare_flags_changes_beyond_the_noise() {
        let base: Vec<Sample> = (0..30)
            .map(|k| timed("s1", 1 + k % 3, 100.0, Some(95.0)))
            .collect();
        let slow: Vec<Sample> = (0..30)
            .map(|k| timed("s1", 1 + k % 3, 130.0, Some(95.0)))
            .collect();
        // 10% slower, all of it in the part Facade cannot avoid.
        let near: Vec<Sample> = (0..30)
            .map(|k| timed("s1", 1 + k % 3, 110.0, Some(105.0)))
            .collect();
        let baseline = summarize(&base);
        let result = compare(&summarize(&slow), &baseline);
        assert_eq!(result["cells"][0]["worse"], true);
        let result = compare(&summarize(&near), &baseline);
        assert_eq!(result["cells"][0]["worse"], false);
    }

    #[test]
    fn this_process_has_memory_and_threads() {
        let me = usage(std::process::id() as i32);
        assert!(me.mb > 0.0, "{me:?}");
        assert!(me.threads >= 1, "{me:?}");
        assert!(me.handles >= 1, "{me:?}");
        let name = process_name(std::process::id() as i32).unwrap();
        assert!(name.starts_with("facade_scenarios"), "{name}");
        let parents = process_parents();
        let me = std::process::id() as i32;
        assert!(parents.contains_key(&me), "{} processes", parents.len());
        let tree = process_tree(&parents, parents[&me]);
        assert!(tree.contains(&me));
        let (_, parts) = ProcessSampler::default()
            .sample(Some(me), None, &[])
            .unwrap();
        assert_eq!(parts["daemon_processes"], 1);
        assert!(parts["daemon_mb"].as_f64().is_some_and(|mb| mb > 0.0));
        let _ = paging();
        let before = machine();
        assert!(
            before.mem_used_mb > 0.0 && before.mem_total_mb >= before.mem_used_mb,
            "{before:?}"
        );
        assert!(
            crate::wait_until(crate::LOADED_TIMEOUT, || {
                (0.0..=100.0).contains(&machine().cpu_percent_since(&before))
            }),
            "host CPU counters did not advance from {before:?}"
        );
    }
}
