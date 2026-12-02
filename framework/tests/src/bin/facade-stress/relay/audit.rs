//! Look for duplicate receipt headers in the one native session named by each candidate.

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
}

pub(super) fn turns(home: &Path, reader: &Reader, tag: &str, numbers: &[i64]) -> Vec<Audit> {
    let mut unique = HashSet::new();
    numbers
        .iter()
        .copied()
        .filter(|number| unique.insert(*number))
        .map(|number| match count(home, reader, tag, number) {
            Ok(count) => Audit {
                number,
                native_turns: Some(count),
                unavailable: None,
            },
            Err(error) => Audit {
                number,
                native_turns: None,
                unavailable: Some(error.to_string()),
            },
        })
        .collect()
}

fn count(home: &Path, reader: &Reader, tag: &str, number: i64) -> Result<usize> {
    let receipt = reader.receipt(number, tag)?;
    let (cli, session) = reader.native_session(&receipt.recipient.agent)?;
    let session = facade_rules::parse_session_id(&session).context("no native session ID")?;
    let stage = home.parent().context("no isolated CLI stage")?;
    let baton = receipt.baton.context("no saved baton")?.text();
    let id = format!("m{number}");
    let matches = |text: &str| {
        text.lines().any(|line| receipt_header(line, &id))
            && text.lines().any(|line| line.trim() == baton)
    };
    match cli.as_str() {
        "opencode" => {
            let file = within(stage, &stage.join("opencode/data/opencode/opencode.db"))?;
            open_code(&file, &session, &baton, matches)
        }
        "claude" | "codex" | "pi" => {
            let dir = match cli.as_str() {
                "claude" => "claude/projects",
                "codex" => "codex/sessions",
                _ => "pi/sessions",
            };
            let dir = within(stage, &stage.join(dir))?;
            let mut files = Vec::new();
            find_session(&dir, &session, 4, &mut files)?;
            let [file] = files.as_slice() else {
                anyhow::bail!(
                    "{} native transcripts match the recorded session",
                    files.len()
                );
            };
            jsonl(file, matches)
        }
        _ => anyhow::bail!("this CLI has no relay transcript reader"),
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

fn jsonl(file: &Path, matches: impl Fn(&str) -> bool) -> Result<usize> {
    let mut count = 0;
    for line in BufReader::new(File::open(file)?).lines() {
        let Ok(record) = serde_json::from_str::<Value>(&line?) else {
            continue;
        };
        let content = match record["type"].as_str() {
            Some("user") => &record["message"]["content"],
            Some("message") if record["message"]["role"] == "user" => &record["message"]["content"],
            Some("response_item") if record["payload"]["role"] == "user" => {
                &record["payload"]["content"]
            }
            _ => continue,
        };
        if contains(content, &matches) {
            count += 1;
        }
    }
    Ok(count)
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
