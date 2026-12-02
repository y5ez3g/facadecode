//! Check duplicate and stalled receipts in their isolated native sessions.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use facade_scenarios::serde_json::{self, Value};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use super::ledger::{Delivery, Reader};

#[derive(Serialize, Deserialize)]
pub(super) struct Audit {
    pub number: i64,
    pub native_turns: Option<usize>,
    pub unavailable: Option<String>,
    pub forward_error: bool,
}

impl Audit {
    pub fn unavailable(number: i64, reason: String) -> Self {
        Self {
            number,
            native_turns: None,
            unavailable: Some(reason),
            forward_error: false,
        }
    }
}

pub(super) fn turns(home: &Path, reader: &Reader, tag: &str, numbers: &[i64]) -> Vec<Audit> {
    let mut unique = HashSet::new();
    numbers
        .iter()
        .copied()
        .filter(|number| unique.insert(*number))
        .map(|number| match count(home, reader, tag, number) {
            Ok((count, forward_error)) => Audit {
                number,
                native_turns: Some(count),
                unavailable: None,
                forward_error,
            },
            Err(error) => Audit::unavailable(number, format!("{error:#}")),
        })
        .collect()
}

fn count(home: &Path, reader: &Reader, tag: &str, number: i64) -> Result<(usize, bool)> {
    let receipt = reader.receipt(number, tag)?;
    let mut baton = receipt.baton.context("no saved baton")?;
    let inbound = baton.text();
    let forward = baton.value.checked_add(1).map(|next| {
        baton.value = next;
        baton.text()
    });
    let id = format!("m{number}");
    let matches = |text: &str| {
        text.lines().any(|line| receipt_header(line, &id))
            && text.lines().any(|line| line.trim() == inbound)
    };
    match NativeSession::open(home, reader, &receipt.recipient.agent)? {
        NativeSession::OpenCode { file, id } => {
            Ok((open_code(&file, &id, &inbound, matches)?, false))
        }
        NativeSession::Jsonl { file, cli } => jsonl(
            &file,
            matches,
            forward.as_deref().filter(|_| cli == "claude"),
        ),
    }
}

pub(super) enum NativeSession {
    Jsonl { file: PathBuf, cli: String },
    OpenCode { file: PathBuf, id: String },
}

impl NativeSession {
    pub fn open(home: &Path, reader: &Reader, agent: &str) -> Result<Self> {
        let (cli, session) = reader.native_session(agent)?;
        let id = facade_rules::parse_session_id(&session).context("no native session ID")?;
        let stage = home.parent().context("no isolated CLI stage")?;
        let dir = match cli.as_str() {
            "opencode" => {
                let file = within(stage, &stage.join("opencode/data/opencode/opencode.db"))?;
                return Ok(Self::OpenCode { file, id });
            }
            "claude" => "claude/projects",
            "codex" => "codex/sessions",
            "pi" => "pi/sessions",
            _ => anyhow::bail!("this CLI has no relay transcript reader"),
        };
        let dir = within(stage, &stage.join(dir))?;
        let mut files = Vec::new();
        find_session(&dir, &id, 4, &mut files)?;
        ensure!(
            files.len() == 1,
            "{} native transcripts match the recorded session",
            files.len()
        );
        Ok(Self::Jsonl {
            file: files.remove(0),
            cli,
        })
    }
}

fn receipt_header(line: &str, id: &str) -> bool {
    let Some(header) = line.strip_prefix("📨 Message ") else {
        return false;
    };
    let same_id = |part: &str| {
        part == id
            || part
                .strip_prefix(id)
                .is_some_and(|suffix| suffix.starts_with('@'))
    };
    header.split_ascii_whitespace().next().is_some_and(same_id)
        || header
            .split(" · ")
            .filter_map(|part| part.strip_prefix('#'))
            .any(same_id)
}

fn within(stage: &Path, path: &Path) -> Result<PathBuf> {
    let path = path
        .canonicalize()
        .context("isolated native store is absent")?;
    ensure!(
        path.starts_with(stage),
        "native store is outside the test stage"
    );
    Ok(path)
}

fn find_session(dir: &Path, id: &str, depth: u8, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() && depth > 0 {
            find_session(&entry.path(), id, depth - 1, files)?;
        }
        if kind.is_file()
            && entry.file_name().to_str().is_some_and(|name| {
                name.strip_suffix(".jsonl")
                    .and_then(|name| name.strip_suffix(id))
                    .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with(['-', '_']))
            })
        {
            files.push(entry.path());
        }
    }
    Ok(())
}

fn jsonl(
    file: &Path,
    matches: impl Fn(&str) -> bool,
    forward: Option<&str>,
) -> Result<(usize, bool)> {
    let mut count = 0;
    let mut known = false;
    let mut calls = HashSet::new();
    let mut refused = false;
    let mut accepted = false;
    for line in BufReader::new(File::open(file)?).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let record: Value = serde_json::from_str(&line).context("incomplete native transcript")?;
        if let Some(forward) = forward.filter(|_| count > 0)
            && let Some(items) = record["message"]["content"].as_array()
        {
            for item in items {
                match item["type"].as_str() {
                    Some("tool_use")
                        if item["name"] == "mcp__facade__send_message"
                            && item["input"]["text"] == forward =>
                    {
                        if let Some(id) = item["id"].as_str() {
                            calls.insert(id.to_owned());
                        }
                    }
                    Some("tool_result")
                        if item["tool_use_id"]
                            .as_str()
                            .is_some_and(|id| calls.contains(id)) =>
                    {
                        if item["is_error"] == true {
                            refused = true;
                        } else {
                            accepted = true;
                        }
                    }
                    _ => {}
                }
            }
        }
        known |= matches!(record["type"].as_str(), Some("session" | "session_meta"));
        if let Some(content) = user_content(&record) {
            known |= content.is_string() || content.is_array();
            if contains(content, &matches) {
                count += 1;
            }
        }
    }
    ensure!(
        known,
        "native transcript has no recognizable session records"
    );
    Ok((count, refused && !accepted))
}

pub(super) fn user_content(record: &Value) -> Option<&Value> {
    match record["type"].as_str()? {
        "user" => Some(&record["message"]["content"]),
        "message" if record["message"]["role"] == "user" => Some(&record["message"]["content"]),
        "response_item" if record["payload"]["role"] == "user" => {
            Some(&record["payload"]["content"])
        }
        _ => None,
    }
}

fn contains(data: &Value, matches: &impl Fn(&str) -> bool) -> bool {
    if let Some(text) = data.as_str() {
        return matches(text);
    }
    if let Some(parts) = data.as_array() {
        let texts: Vec<_> = parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect();
        return matches(&texts.join("\n"));
    }
    data["text"].as_str().is_some_and(matches)
}

fn open_code(
    file: &Path,
    session: &str,
    baton: &str,
    matches: impl Fn(&str) -> bool,
) -> Result<usize> {
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let has_v2: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = 'session_message')",
        [],
        |row| row.get(0),
    )?;
    let messages = if has_v2 { "session_message" } else { "message" };
    let known = db.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM {messages} WHERE session_id = ?1)"),
        [session],
        |row| row.get::<_, bool>(0),
    )?;
    ensure!(
        known,
        "OpenCode store has no records for the recorded session"
    );
    let mut turns = HashSet::<String>::new();
    if has_v2 {
        let mut messages = db.prepare(
            "SELECT id, data FROM session_message
             WHERE session_id = ?1 AND type = 'user' AND instr(data, ?2) > 0",
        )?;
        let mut rows = messages.query([session, baton])?;
        while let Some(row) = rows.next()? {
            let data = serde_json::from_str::<Value>(row.get_ref(1)?.as_str()?)?;
            if contains(&data["content"], &matches)
                || contains(&data, &matches)
                || contains(&data["parts"], &matches)
            {
                turns.insert(row.get(0)?);
            }
        }
    }
    let queries = [
        (
            "session_part",
            "SELECT m.id, p.data FROM session_message m JOIN session_part p ON p.message_id = m.id
             WHERE m.session_id = ?1 AND m.type = 'user' AND instr(p.data, ?2) > 0",
        ),
        (
            "part",
            "SELECT m.id, p.data FROM message m JOIN part p ON p.message_id = m.id
             WHERE m.session_id = ?1 AND json_extract(m.data, '$.role') = 'user'
                 AND instr(p.data, ?2) > 0",
        ),
    ];
    for (table, sql) in queries {
        if !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = ?1)",
            [table],
            |row| row.get::<_, bool>(0),
        )? {
            continue;
        }
        let mut parts = db.prepare(sql)?;
        let mut rows = parts.query([session, baton])?;
        while let Some(row) = rows.next()? {
            let data = serde_json::from_str::<Value>(row.get_ref(1)?.as_str()?)?;
            if contains(&data, &matches) {
                turns.insert(row.get(0)?);
            }
        }
    }
    Ok(turns.len())
}

pub(super) fn stall(evidence: Option<&Audit>) -> &'static str {
    match evidence.and_then(|audit| audit.native_turns) {
        Some(0) => "confirmed_not_received",
        Some(count) if count > 1 => "repeated_terminal_submission",
        Some(_) if evidence.is_some_and(|audit| audit.forward_error) => "facade_send_failed",
        Some(_) => "model_stall",
        None => "native_evidence_unavailable",
    }
}

/// Compare stable MCP request identities with the actual number of native turns per receipt.
pub(super) fn classify(
    a: &Delivery,
    b: &Delivery,
    counts: &BTreeMap<(String, i64), Audit>,
) -> &'static str {
    let turns = |row: &Delivery| {
        counts
            .get(&(row.recipient.machine.clone(), row.number))?
            .native_turns
    };
    let (a_turns, b_turns) = (turns(a), turns(b));
    if a_turns.is_some_and(|count| count > 1) || b_turns.is_some_and(|count| count > 1) {
        return "repeated_terminal_submission";
    }
    if a_turns != Some(1) || b_turns != Some(1) {
        return "native_evidence_inconclusive";
    }
    if a.sender == b.sender
        && a.recipient == b.recipient
        && a.request == b.request
        && a.request.is_some()
    {
        "repeated_request_delivery"
    } else if a.request.is_some() && b.request.is_some() {
        "separate_sends"
    } else {
        "request_identity_unavailable"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use facade_scenarios::{TestHome, serde_json::json};

    #[test]
    fn a_confirmed_stall_without_a_native_user_turn_is_lost() -> Result<()> {
        const SESSION: &str = "96da4482-2bae-4a45-b193-a5664c19826c";
        let home = TestHome::new("relay-stall-audit");
        let path = home.path.canonicalize()?;
        let folder = path.join("framework");
        fs::create_dir_all(&folder)?;
        let db = Connection::open(folder.join("facade.db"))?;
        db.execute_batch(
            "CREATE TABLE machine (machine_id TEXT); INSERT INTO machine VALUES ('test');
             CREATE TABLE send_routes (sender TEXT);
             CREATE TABLE agents (agent_id TEXT, rule TEXT, cli TEXT, session TEXT);
             CREATE TABLE messages (number INTEGER, \"from\" TEXT, from_machine_id TEXT, \"to\" TEXT,
                 request_id TEXT, text TEXT, at TEXT, delivered_at TEXT, status TEXT, reason TEXT,
                 withdrawn INTEGER, delivered_via TEXT, text_written TEXT, enter_written INTEGER);
             INSERT INTO messages VALUES (22, 'a1', 'test', 'a2', 'request', 'Baton fixture-1-f number 6',
                 '2026-01-01T12:00:00.000Z', '2026-01-01T12:00:00.012Z', 'success', NULL, 0,
                 'terminal', 'all', 1);",
        )?;
        db.execute(
            "INSERT INTO agents VALUES ('a2', 'claude', 'relay-claude', ?1)",
            [SESSION],
        )?;
        let reader = Reader::open(&path)?;
        assert!(reader.receipt(22, "fixture")?.confirmed_baton());
        let dir = home.folder().join("claude/projects/work");
        fs::create_dir_all(&dir)?;
        let log = dir.join(format!("{SESSION}.jsonl"));
        fs::write(
            &log,
            "{\"type\":\"user\",\"message\":{\"content\":\"An earlier input\"}}\n",
        )?;
        let actual = || turns(&path, &reader, "fixture", &[22]);
        let audits = actual();
        assert_eq!(audits[0].native_turns, Some(0));
        assert_eq!(stall(audits.first()), "confirmed_not_received");

        let input = json!({"type":"user", "message":{"content":"📨 Message m22 from a1\nBaton fixture-1-f number 6"}});
        fs::write(&log, format!("{input}\n"))?;
        assert_eq!(stall(actual().first()), "model_stall");
        let send = json!({"type":"assistant", "message":{"content":[{
            "type":"tool_use", "name":"mcp__facade__send_message", "id":"next",
            "input":{"text":"Baton fixture-1-f number 7"}
        }]}});
        let result = json!({"type":"user", "message":{"content":[{
            "type":"tool_result", "tool_use_id":"next", "is_error":true
        }]}});
        fs::write(&log, format!("{input}\n{send}\n{result}\n"))?;
        assert_eq!(stall(actual().first()), "facade_send_failed");

        fs::write(&log, format!("{input}\n{{"))?;
        let audits = actual();
        assert!(audits[0].unavailable.is_some());
        assert_eq!(stall(audits.first()), "native_evidence_unavailable");
        Ok(())
    }
}
