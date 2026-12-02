//! Pair recipient-clock state notifications with completion records from isolated CLI sessions.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use facade_base::time::{iso_time, parse_iso_time};
use facade_scenarios::perf::nearest_rank;
use facade_scenarios::serde_json::{self, Value, json};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use super::audit::{NativeSession, user_content};
use super::host::Agent;
use super::ledger::{AgentId, Baton, Ledger, Reader, ReadyEvidence};

pub(super) type Calibration = BTreeMap<String, BTreeMap<String, ProfileCalibration>>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProfileCalibration {
    pub idle_observer_p99_ms: Option<u64>,
    pub native_turn_end: Option<String>,
}

pub(super) fn load_calibration(path: Option<&Path>) -> Result<Calibration> {
    let Some(path) = path else {
        return Ok(Calibration::new());
    };
    serde_json::from_reader(File::open(path).context("open the reviewed relay calibration")?)
        .context("parse the reviewed relay calibration")
}

pub(super) fn profile<'a>(
    calibration: &'a Calibration,
    role: &str,
    cli: &str,
) -> Option<&'a ProfileCalibration> {
    calibration.get(role)?.get(cli)
}

#[derive(Clone, Serialize, Deserialize)]
struct End {
    baton: Baton,
    at: String,
    source: String,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Trace {
    agent: String,
    ends: Vec<End>,
    unavailable: Option<String>,
}

impl Trace {
    pub fn unavailable(agent: &str, reason: String) -> Self {
        Self {
            agent: agent.into(),
            ends: Vec::new(),
            unavailable: Some(reason),
        }
    }
}

pub(super) fn read(home: &Path, reader: &Reader, tag: &str, agents: &[&str]) -> Vec<Trace> {
    let fixture = home.join("relay-fake-turns.jsonl");
    if fixture.is_file() {
        let clocks = fixture_ends(home, &fixture, tag);
        return agents
            .iter()
            .map(|&agent| {
                let ends = clocks
                    .as_ref()
                    .map_err(|error| format!("{error:#}"))
                    .and_then(|clock| {
                        let pid = reader
                            .calibration_pid(agent)
                            .map_err(|error| format!("{error:#}"))?;
                        Ok(clock.get(&pid).cloned().unwrap_or_default())
                    });
                match ends {
                    Ok(ends) => Trace {
                        agent: agent.into(),
                        ends,
                        unavailable: None,
                    },
                    Err(error) => Trace::unavailable(agent, error),
                }
            })
            .collect();
    }
    agents
        .iter()
        .map(|&agent| {
            let ends = NativeSession::open(home, reader, agent).and_then(|session| match session {
                NativeSession::Jsonl { file, cli } => scan_jsonl(&file, &cli, tag),
                NativeSession::OpenCode { file, id } => scan_opencode(&file, &id, tag),
            });
            match ends {
                Ok(ends) => Trace {
                    agent: agent.into(),
                    ends,
                    unavailable: None,
                },
                Err(error) => Trace::unavailable(agent, format!("{error:#}")),
            }
        })
        .collect()
}

fn fixture_ends(home: &Path, file: &Path, tag: &str) -> Result<HashMap<u32, Vec<End>>> {
    #[derive(Deserialize)]
    struct Entry {
        pid: u32,
        baton: Baton,
        idle_at: String,
    }
    let path = file.canonicalize()?;
    anyhow::ensure!(
        path.starts_with(home),
        "synthetic turn trace lies outside its test home"
    );
    let mut timings = HashMap::<u32, Vec<End>>::new();
    for line in BufReader::new(File::open(path)?).lines() {
        let entry: Entry = serde_json::from_str(&line?)?;
        if Baton::parse(&entry.baton.text(), tag).is_some() {
            timings.entry(entry.pid).or_default().push(End {
                baton: entry.baton,
                at: entry.idle_at,
                source: "fake_timed".into(),
            });
        }
    }
    Ok(timings)
}

#[derive(Default)]
struct Input {
    baton: Option<Baton>,
    end: Option<End>,
}

impl Input {
    fn next(&mut self, ends: &mut Vec<End>, text: &str, tag: &str) {
        ends.extend(self.end.take());
        self.baton = None;
        if text.lines().any(|line| line.starts_with("📨 Message ")) {
            let mut batons = text.lines().filter_map(|line| Baton::parse(line, tag));
            if let Some(baton) = batons.next()
                && batons.next().is_none()
            {
                self.baton = Some(baton);
            }
        }
    }

    fn completed(&mut self, at: &str, source: &str) {
        if let Some(baton) = &self.baton {
            self.end = Some(End {
                baton: baton.clone(),
                at: at.into(),
                source: source.into(),
            });
        }
    }
}

fn input_text(content: &Value) -> Option<Cow<'_, str>> {
    if let Some(text) = content.as_str() {
        return Some(Cow::Borrowed(text));
    }
    let parts: Vec<_> = content
        .as_array()?
        .iter()
        .filter_map(|part| part["text"].as_str())
        .collect();
    (!parts.is_empty()).then(|| Cow::Owned(parts.join("\n")))
}

fn scan_jsonl(file: &Path, cli: &str, tag: &str) -> Result<Vec<End>> {
    let mut input = Input::default();
    let mut ends = Vec::new();
    let mut codex_turn = None;
    for line in BufReader::new(File::open(file)?).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let record: Value = serde_json::from_str(&line).context("incomplete native transcript")?;
        if record["isSidechain"] == true {
            continue;
        }
        if let Some(text) = user_content(&record).and_then(input_text) {
            input.next(&mut ends, &text, tag);
        }
        let kind = record["type"].as_str();
        let message = &record["message"];
        let payload = &record["payload"];
        let event = payload["type"].as_str();
        let source = match cli {
            "codex" if kind == Some("event_msg") => match event {
                Some("task_started" | "turn_started") => {
                    input.next(&mut ends, "", tag);
                    codex_turn = payload["turn_id"].as_str().map(str::to_owned);
                    None
                }
                Some("task_complete" | "turn_complete")
                    if codex_turn.as_deref() == payload["turn_id"].as_str()
                        && codex_turn.is_some() =>
                {
                    Some("codex_turn_complete")
                }
                _ => None,
            },
            "claude"
                if kind == Some("assistant")
                    && matches!(
                        message["stop_reason"].as_str(),
                        Some("end_turn" | "stop_sequence")
                    ) =>
            {
                Some("claude_final_assistant")
            }
            "pi" if kind == Some("message")
                && message["role"] == "assistant"
                && message["stopReason"] == "stop" =>
            {
                Some("pi_final_assistant_saved")
            }
            _ => None,
        };
        if let Some(source) = source
            && let Some(at) = record["timestamp"]
                .as_str()
                .filter(|at| native_time(at).is_some())
        {
            input.completed(at, source);
        }
    }
    ends.extend(input.end);
    Ok(ends)
}

fn scan_opencode(file: &Path, session: &str, tag: &str) -> Result<Vec<End>> {
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut query = db
        .prepare(
            "SELECT type, data FROM session_message WHERE session_id = ?1
         AND type IN ('user','idle') ORDER BY seq",
        )
        .context("OpenCode's explicit idle records are unavailable")?;
    let mut rows = query.query([session])?;
    let mut input = Input::default();
    let mut ends = Vec::new();
    while let Some(row) = rows.next()? {
        let kind = row.get_ref(0)?.as_str()?;
        let data: Value = serde_json::from_str(row.get_ref(1)?.as_str()?)?;
        if kind == "user" {
            input.next(&mut ends, data["text"].as_str().unwrap_or_default(), tag);
        } else if data["outcome"] == "succeeded"
            && let Some(ms) = data["time"]["created"].as_u64()
            && let Some(at) = UNIX_EPOCH.checked_add(Duration::from_millis(ms))
        {
            input.completed(&iso_time(at), "opencode_idle");
        }
    }
    ends.extend(input.end);
    Ok(ends)
}

fn native_time(text: &str) -> Option<SystemTime> {
    if let Some(time) = parse_iso_time(text) {
        return Some(time);
    }
    let text = text
        .strip_suffix('Z')
        .or_else(|| text.strip_suffix("+00:00"))?;
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let nanos = format!("{fraction:0<9}");
    parse_iso_time(&format!("{whole}.000Z"))?
        .checked_add(Duration::from_nanos(nanos[..9].parse().ok()?))
}

#[derive(Default)]
struct Comparison {
    sessions: usize,
    native_ends: usize,
    unavailable: Vec<Value>,
    sources: BTreeMap<String, Vec<f64>>,
}

pub(super) fn compare(
    ledger: &Ledger,
    agents: &[Agent],
    sites: BTreeMap<String, Vec<Trace>>,
    calibration: &Calibration,
) -> (ReadyEvidence, Value) {
    let mut evidence = ReadyEvidence::default();
    let mut by_id = HashMap::new();
    for agent in agents {
        let role = ledger.role(&agent.id);
        let entry = profile(calibration, role, &agent.profile);
        by_id.insert(&agent.id, (agent.profile.as_str(), entry));
        if let Some(ms) = entry.and_then(|entry| entry.idle_observer_p99_ms) {
            evidence
                .watch_lag
                .insert(agent.id.clone(), Duration::from_millis(ms));
        }
    }
    let mut groups = BTreeMap::<_, Comparison>::new();
    let mut pairs = Vec::new();
    for (machine, traces) in sites {
        let role = ledger.machine_role(&machine);
        for trace in traces {
            let id = AgentId {
                machine: machine.clone(),
                agent: trace.agent,
            };
            let Some(&(cli, approved)) = by_id.get(&id) else {
                continue;
            };
            let group = groups.entry((role, cli)).or_default();
            group.sessions += 1;
            group.native_ends += trace.ends.len();
            group.unavailable.extend(
                trace
                    .unavailable
                    .map(|reason| json!({ "agent": id.agent, "reason": reason })),
            );
            for end in trace.ends {
                let Some(native) = native_time(&end.at) else {
                    continue;
                };
                if approved.and_then(|entry| entry.native_turn_end.as_deref())
                    == Some(end.source.as_str())
                {
                    evidence
                        .native
                        .entry(id.clone())
                        .or_default()
                        .entry(end.baton.clone())
                        .and_modify(|at| *at = None)
                        .or_insert(Some(native));
                }
                let Some(observed) = ledger.observed_ready(&id, &end.baton) else {
                    continue;
                };
                let ms = match observed.duration_since(native) {
                    Ok(delta) => delta.as_secs_f64() * 1000.0,
                    Err(delta) => -delta.duration().as_secs_f64() * 1000.0,
                };
                group
                    .sources
                    .entry(end.source.clone())
                    .or_default()
                    .push(ms);
                pairs.push(json!({
                    "role": role, "profile": cli, "agent": id.agent, "baton": end.baton,
                    "source": end.source, "native_at": end.at, "ready_observed_at": iso_time(observed),
                    "observer_minus_native_ms": ms,
                }));
            }
        }
    }
    let profiles: Vec<_> = groups.into_iter().map(|((role, cli), group)| {
            let paired: usize = group.sources.values().map(Vec::len).sum();
            let distributions: BTreeMap<_, _> = group.sources
                .into_iter()
                .map(|(source, mut times)| {
                    times.sort_by(f64::total_cmp);
                    let stats = json!({
                        "n": times.len(), "min": times.first(), "p50": nearest_rank(&times, 0.5),
                        "p95": nearest_rank(&times, 0.95), "p99": nearest_rank(&times, 0.99),
                        "max": times.last(),
                    });
                    (source, stats)
                })
                .collect();
            json!({
                "role": role, "profile": cli, "sessions": group.sessions, "native_ends": group.native_ends,
                "paired": paired, "observer_minus_native_ms": distributions,
                "unavailable": group.unavailable,
            })
    }).collect();
    (evidence, json!({"profiles": profiles, "pairs": pairs}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_native_codex_finish_follows_the_tool_call_and_belongs_to_its_input() -> Result<()> {
        let temp = facade_scenarios::TestHome::new("relay-native-turn");
        let file = temp.folder().join("native.jsonl");
        let rows = [
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"one"}}),
            json!({"type":"response_item","payload":{"role":"user","content":[{"text":"📨 Message m4 from a1\nBaton fixture-1-f number 8"}]}}),
            json!({"type":"event_msg","timestamp":"2026-01-01T00:00:00.025Z","payload":{"type":"mcp_tool_call_end","turn_id":"one"}}),
            json!({"type":"event_msg","timestamp":"2026-01-01T00:00:00.030Z","payload":{"type":"task_complete","turn_id":"other"}}),
            json!({"type":"event_msg","timestamp":"2026-01-01T00:00:00.080216Z","payload":{"type":"task_complete","turn_id":"one"}}),
        ];
        fs::write(&file, rows.map(|row| row.to_string()).join("\n"))?;
        let ends = scan_jsonl(&file, "codex", "fixture")?;
        assert_eq!(ends.len(), 1);
        assert_eq!(ends[0].baton.value, 8);
        assert_eq!(ends[0].at, "2026-01-01T00:00:00.080216Z");
        Ok(())
    }
}
