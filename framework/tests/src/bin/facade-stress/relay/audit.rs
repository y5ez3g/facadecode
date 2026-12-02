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

#[path = "audit/tools.rs"]
mod tools;
use tools::{Calls, Outcome};

#[derive(Serialize, Deserialize)]
pub(super) struct Audit {
    pub number: i64,
    pub native_turns: Option<usize>,
    pub unavailable: Option<String>,
    pub forward: Outcome,
}

impl Audit {
    pub fn unavailable(number: i64, reason: String) -> Self {
        Self {
            number,
            native_turns: None,
            unavailable: Some(reason),
            forward: Outcome::NotObserved,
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
            Ok((count, forward)) => Audit {
                number,
                native_turns: Some(count),
                unavailable: None,
                forward,
            },
            Err(error) => Audit::unavailable(number, format!("{error:#}")),
        })
        .collect()
}

fn count(home: &Path, reader: &Reader, tag: &str, number: i64) -> Result<(usize, Outcome)> {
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
            open_code(&file, &id, &inbound, matches, forward.as_deref())
        }
        NativeSession::Jsonl { file, cli } => jsonl(&file, &cli, matches, forward.as_deref()),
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
    cli: &str,
    matches: impl Fn(&str) -> bool,
    forward: Option<&str>,
) -> Result<(usize, Outcome)> {
    let mut count = 0;
    let mut known = false;
    let mut calls = Calls::default();
    for line in BufReader::new(File::open(file)?).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let record: Value = serde_json::from_str(&line).context("incomplete native transcript")?;
        if let Some(forward) = forward.filter(|_| count > 0) {
            calls.jsonl(cli, &record, forward);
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
    Ok((count, calls.outcome()))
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
    forward: Option<&str>,
) -> Result<(usize, Outcome)> {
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
    let outcome = match forward.filter(|_| !turns.is_empty()) {
        Some(forward) => open_code_outcome(&db, session, has_v2, forward)?,
        None => Outcome::NotObserved,
    };
    Ok((turns.len(), outcome))
}

fn open_code_outcome(
    db: &Connection,
    session: &str,
    has_v2: bool,
    forward: &str,
) -> Result<Outcome> {
    let sql = if has_v2 {
        "SELECT data FROM session_message WHERE session_id = ?1 AND type = 'assistant'
         AND instr(data, ?2) > 0"
    } else {
        "SELECT p.data FROM message m JOIN part p ON p.message_id = m.id
         WHERE m.session_id = ?1 AND json_extract(m.data, '$.role') = 'assistant'
         AND instr(p.data, ?2) > 0"
    };
    let mut calls = Calls::default();
    let mut query = db.prepare(sql)?;
    let mut rows = query.query([session, forward])?;
    while let Some(row) = rows.next()? {
        let data: Value = serde_json::from_str(row.get_ref(0)?.as_str()?)?;
        if has_v2 {
            for part in data["content"].as_array().into_iter().flatten() {
                calls.opencode(part, forward);
            }
        } else {
            calls.opencode(&data, forward);
        }
    }
    Ok(calls.outcome())
}

pub(super) fn stall(evidence: Option<&Audit>) -> &'static str {
    match evidence.and_then(|audit| audit.native_turns) {
        Some(0) => "confirmed_not_received",
        Some(count) if count > 1 => "repeated_terminal_submission",
        Some(_) if evidence.is_some_and(|audit| audit.forward == Outcome::Error) => {
            "facade_send_failed"
        }
        Some(_) if evidence.is_some_and(|audit| audit.forward == Outcome::Unavailable) => {
            "tool_result_unavailable"
        }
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

    const INBOUND: &str = "📨 Message m22 from a1\nBaton fixture-1-f number 6";
    const OUTBOUND: &str = "Baton fixture-1-f number 7";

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

        // Synthetic Claude JSONL using the native user, tool_use and tool_result records.
        let input = json!({"type":"user", "message":{"content":INBOUND}});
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

    #[test]
    fn a_matching_codex_send_failure_is_read_from_the_rollout() -> Result<()> {
        // Synthetic Codex records using thread-store/src/local/rollout_migration_tests.rs
        // for the native mcp_tool_call_end payload and the rollout's response items.
        let home = TestHome::new("relay-codex-audit");
        let file = home.folder().join("rollout.jsonl");
        let input = json!({"type":"response_item", "payload":{
            "type":"message", "role":"user", "content":[{"type":"input_text","text":INBOUND}]
        }});
        let event = json!({"type":"event_msg", "payload":{
            "type":"mcp_tool_call_end", "call_id":"session-call", "turn_id":"turn",
            "invocation":{"server":"facade","tool":"send_message","arguments":{"text":OUTBOUND}},
            "result":{"Ok":{"isError":true,"content":[{"type":"text","text":"denied"}]}}
        }});
        fs::write(&file, format!("{input}\n{event}\n"))?;
        assert_eq!(
            jsonl(&file, "codex", |text| text == INBOUND, Some(OUTBOUND))?,
            (1, Outcome::Error)
        );

        let call = json!({"type":"response_item", "payload":{
            "type":"function_call", "call_id":"send", "name":"mcp__facade__send_message",
            "arguments":json!({"text":OUTBOUND}).to_string()
        }});
        let result = json!({"type":"response_item", "payload":{
            "type":"function_call_output", "call_id":"send",
            "output":format!("Wall time: 0.1000 seconds\nOutput:\n{}",json!({"status":"failure","reason":"unavailable"}))
        }});
        fs::write(&file, format!("{input}\n{call}\n"))?;
        assert_eq!(
            jsonl(&file, "codex", |text| text == INBOUND, Some(OUTBOUND))?,
            (1, Outcome::Unavailable)
        );
        fs::write(&file, format!("{input}\n{call}\n{result}\n"))?;
        assert_eq!(
            jsonl(&file, "codex", |text| text == INBOUND, Some(OUTBOUND))?,
            (1, Outcome::Error)
        );
        Ok(())
    }

    #[test]
    fn an_accepted_codex_call_does_not_hide_a_different_pending_call() -> Result<()> {
        // Synthetic Codex rollout with two tool call IDs for the same onward baton.
        let home = TestHome::new("relay-codex-pending-audit");
        let file = home.folder().join("rollout.jsonl");
        let input = json!({"type":"response_item", "payload":{
            "type":"message", "role":"user", "content":[{"type":"input_text","text":INBOUND}]
        }});
        let send = |id| {
            json!({"type":"response_item", "payload":{
                "type":"function_call", "call_id":id, "name":"mcp__facade__send_message",
                "arguments":json!({"text":OUTBOUND}).to_string()
            }})
        };
        let result = json!({"type":"response_item", "payload":{
            "type":"function_call_output", "call_id":"first", "output":"{\"status\":\"success\"}"
        }});
        let accepted = send("first");
        let pending = send("second");
        fs::write(&file, format!("{input}\n{accepted}\n{result}\n"))?;
        let outcome = || jsonl(&file, "codex", |text| text == INBOUND, Some(OUTBOUND));
        assert_eq!(outcome()?, (1, Outcome::Accepted));
        fs::write(&file, format!("{input}\n{accepted}\n{result}\n{pending}\n"))?;
        let (native_turns, forward) = outcome()?;
        assert_eq!((native_turns, forward), (1, Outcome::Unavailable));
        assert_eq!(
            stall(Some(&Audit {
                number: 22,
                native_turns: Some(native_turns),
                unavailable: None,
                forward,
            })),
            "tool_result_unavailable"
        );
        Ok(())
    }

    #[test]
    fn a_matching_pi_send_failure_is_read_from_its_tool_result() -> Result<()> {
        // Synthetic Pi JSONL using ToolCall and ToolResultMessage from Pi's packages/ai/src/types.ts.
        let home = TestHome::new("relay-pi-audit");
        let file = home.folder().join("session.jsonl");
        let input = json!({"type":"message","message":{"role":"user","content":[{"type":"text","text":INBOUND}]}});
        let call = json!({"type":"message","message":{"role":"assistant","stopReason":"toolUse","content":[{
            "type":"toolCall","id":"pi-call","name":"mcp__facade__send_message","arguments":{"text":OUTBOUND}
        }]}});
        let result = json!({"type":"message","message":{"role":"toolResult","toolCallId":"pi-call",
            "toolName":"mcp__facade__send_message","isError":true,"content":[{"type":"text","text":"denied"}]}});
        fs::write(&file, format!("{input}\n{call}\n{result}\n"))?;
        assert_eq!(
            jsonl(&file, "pi", |text| text == INBOUND, Some(OUTBOUND))?,
            (1, Outcome::Error)
        );
        Ok(())
    }

    #[test]
    fn a_matching_opencode_send_failure_is_read_from_the_session_db() -> Result<()> {
        // Synthetic rows use the pilot's observed session_message table and OpenCode's
        // packages/core/src/session/message-updater.ts assistant tool state projection.
        let home = TestHome::new("relay-opencode-audit");
        let file = home.folder().join("opencode.db");
        let db = Connection::open(&file)?;
        db.execute_batch(
            "CREATE TABLE session_message (id TEXT, session_id TEXT, type TEXT, data TEXT);",
        )?;
        let input = json!({"text": INBOUND});
        let call = json!({"content":[{"type":"tool","id":"oc-call","name":"facade_send_message",
            "state":{"status":"error","input":{"text":OUTBOUND},"error":"denied"}}]});
        db.execute(
            "INSERT INTO session_message VALUES ('one', 'ses_test', 'user', ?1)",
            [input.to_string()],
        )?;
        db.execute(
            "INSERT INTO session_message VALUES ('two', 'ses_test', 'assistant', ?1)",
            [call.to_string()],
        )?;
        assert_eq!(
            open_code(
                &file,
                "ses_test",
                "Baton fixture-1-f number 6",
                |text| text == INBOUND,
                Some(OUTBOUND)
            )?,
            (1, Outcome::Error)
        );
        Ok(())
    }
}
