//! Check duplicate and stalled receipts in their isolated native sessions.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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
        Self::in_stage(
            home.parent().context("no isolated CLI stage")?,
            reader,
            agent,
        )
    }

    pub fn in_stage(stage: &Path, reader: &Reader, agent: &str) -> Result<Self> {
        let (cli, session) = reader.native_session(agent)?;
        let id = facade_kernel::rules::session::registered_id(facade_drivers::catalog(), &session)
            .context("no native session ID")?;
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

    /// Where this session holds the receipt headers of `numbers` (MSG-11): in its inputs, by the
    /// kind of record that holds each input, and anywhere else.
    pub fn receipts(&self, numbers: &HashSet<i64>) -> Result<Receipts> {
        let mut found = Receipts::default();
        match self {
            Self::Jsonl { file, .. } => {
                let mut known = false;
                for line in BufReader::new(File::open(file)?).lines() {
                    let line = line?;
                    if line.trim().is_empty() {
                        continue;
                    }
                    let record: Value = serde_json::from_str(&line)?;
                    let input = user_content(&record);
                    known |= input.is_some_and(|content| content.is_string() || content.is_array());
                    // Every header holds this, however the line escapes its emoji.
                    if line.contains("Message ") {
                        let inside = found.record(&record_kind(&record), input, &record, numbers);
                        found.add_inputs(inside);
                    }
                }
                ensure!(known, "native transcript has no recognizable user inputs");
            }
            Self::OpenCode { file, id } => {
                // FW-265: native audit runs after the CLI exits. Opening even a read-only WAL
                // database may update its SHM, so keep originals and inspect a private copy.
                let db = copied_open_code(file)?;
                let mut bodies = HashMap::<String, HashMap<i64, usize>>::new();
                let mut parts = HashMap::<String, HashMap<i64, usize>>::new();
                open_code_rows(&db, id, "📨 Message ", false, |row| {
                    let user = row.role == "user";
                    let input = user.then(|| {
                        row.data
                            .get("content")
                            .or_else(|| row.data.get("parts"))
                            .unwrap_or(&row.data)
                    });
                    let holder = if row.in_part { "part" } else { "message" };
                    let kind = format!("{holder}/{}", row.role);
                    let inside = found.record(&kind, input, &row.data, numbers);
                    if user {
                        let targets = if row.in_part { &mut parts } else { &mut bodies };
                        let current = targets.entry(row.message).or_default();
                        for (number, count) in inside {
                            *current.entry(number).or_default() += count;
                        }
                    }
                })?;
                for (id, in_parts) in parts {
                    let body = bodies.entry(id).or_default();
                    for (number, count) in in_parts {
                        let total = body.entry(number).or_default();
                        *total = (*total).max(count);
                    }
                }
                for body in bodies.into_values() {
                    found.add_inputs(body);
                }
                open_code_inbox(&db, id, numbers, &mut found)?;
            }
        }
        let inputs = &found.inputs;
        found
            .outside_inputs
            .retain(|number| !inputs.contains_key(number));
        Ok(found)
    }
}

/// Where one session holds the receipt headers it was sent (MSG-11).
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Receipts {
    /// The inputs that carry each header, one input with several counting once for each.
    pub inputs: HashMap<i64, usize>,
    /// The headers in inputs, by the kind of record that holds the input, such as Claude Code's
    /// `user` and `attachment/queued_command`.
    pub input_records: BTreeMap<String, usize>,
    /// The headers anywhere else in the session, by the kind of record.
    pub other_records: BTreeMap<String, usize>,
    /// The numbers whose header the session holds only outside its inputs.
    pub outside_inputs: BTreeSet<i64>,
    /// OpenCode has accepted these into its steer queue, but this is not a user message yet.
    pub pending_inputs: BTreeMap<i64, Vec<Value>>,
}

fn copied_open_code(file: &Path) -> Result<Connection> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let parent = file.parent().context("native store parent")?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let copy = parent.join(format!(
        "audit-{}-{stamp}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&copy)?;
    for suffix in ["", "-wal", "-shm"] {
        let mut source = file.as_os_str().to_owned();
        source.push(suffix);
        let source = PathBuf::from(source);
        if source.exists() {
            fs::copy(&source, copy.join(format!("opencode.db{suffix}")))?;
        }
    }
    Connection::open_with_flags(copy.join("opencode.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .context("open the native store copy")
}

fn open_code_inbox(
    db: &Connection,
    session: &str,
    numbers: &HashSet<i64>,
    found: &mut Receipts,
) -> Result<()> {
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='session_inbox')",
        [],
        |row| row.get(0),
    )?;
    if !exists {
        return Ok(());
    }
    let mut statement = db.prepare(
        "SELECT id, type, delivery, time_created, payload FROM session_inbox WHERE session_id=?1",
    )?;
    let mut rows = statement.query([session])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let kind: String = row.get(1)?;
        let delivery: String = row.get(2)?;
        let created: i64 = row.get(3)?;
        let payload: Value = serde_json::from_str(row.get_ref(4)?.as_str()?)?;
        let label = format!("inbox/{kind}/{delivery}");
        found.record(&label, None, &payload, numbers);
        let mut headers = HashMap::new();
        visit_text(&payload, &mut |text| tally(text, numbers, &mut headers));
        if kind == "user" {
            for (number, occurrences) in headers {
                found.pending_inputs.entry(number).or_default().push(serde_json::json!({
                    "id":id,"delivery":delivery,"time_created_ms":created,"occurrences":occurrences,
                }));
            }
        }
    }
    Ok(())
}

impl Receipts {
    /// Counts one record's headers: those in `input`, the record's input when it is one, under
    /// `kind` among the inputs, and the rest of the record's among the others. Returns the
    /// input's counts.
    fn record(
        &mut self,
        kind: &str,
        input: Option<&Value>,
        record: &Value,
        numbers: &HashSet<i64>,
    ) -> HashMap<i64, usize> {
        let mut inside = HashMap::new();
        if let Some(input) = input {
            visit_text(input, &mut |text| tally(text, numbers, &mut inside));
        }
        let mut all = HashMap::new();
        visit_strings(record, &mut |text| tally(text, numbers, &mut all));
        let held: usize = inside.values().sum();
        if held > 0 {
            *self.input_records.entry(kind.to_owned()).or_default() += held;
        }
        for (number, count) in all {
            let extra = count.saturating_sub(inside.get(&number).copied().unwrap_or(0));
            if extra > 0 {
                *self.other_records.entry(kind.to_owned()).or_default() += extra;
                self.outside_inputs.insert(number);
            }
        }
        inside
    }

    fn add_inputs(&mut self, counts: HashMap<i64, usize>) {
        for (number, count) in counts {
            *self.inputs.entry(number).or_default() += count;
        }
    }
}

fn tally(text: &str, numbers: &HashSet<i64>, counts: &mut HashMap<i64, usize>) {
    for number in text.lines().filter_map(receipt_number) {
        if numbers.contains(&number) {
            *counts.entry(number).or_default() += 1;
        }
    }
}

/// A JSONL record's kind: its type, then its subtype and its role where it has them, such as
/// `attachment/queued_command`, `queue-operation/enqueue` or `response_item/message/user`.
fn record_kind(record: &Value) -> String {
    let kind = record["type"].as_str().unwrap_or("untyped");
    let subtype = [
        &record["attachment"]["type"],
        &record["payload"]["type"],
        &record["operation"],
    ]
    .into_iter()
    .find_map(Value::as_str);
    let role = [&record["message"]["role"], &record["payload"]["role"]]
        .into_iter()
        .find_map(Value::as_str)
        .filter(|role| *role != kind);
    [Some(kind), subtype, role]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("/")
}

/// Every string in `data`, at any depth.
fn visit_strings(data: &Value, visit: &mut impl FnMut(&str)) {
    match data {
        Value::String(text) => visit(text),
        Value::Array(items) => items.iter().for_each(|item| visit_strings(item, visit)),
        Value::Object(fields) => fields.values().for_each(|item| visit_strings(item, visit)),
        _ => {}
    }
}

fn receipt_number(line: &str) -> Option<i64> {
    let header = line.strip_prefix("📨 Message ")?;
    let number = |part: &str| {
        let id = part.strip_prefix('m')?.split('@').next()?;
        id.parse::<i64>().ok().filter(|number| *number > 0)
    };
    header
        .split_ascii_whitespace()
        .next()
        .and_then(number)
        .or_else(|| {
            header
                .split(" · ")
                .find_map(|part| number(part.strip_prefix('#').unwrap_or(part)))
        })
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
        // Claude Code: an input typed while it works waits in its queue and reaches the model as
        // this attachment. Its `queue-operation` and `last-prompt` records are not inputs.
        "attachment" if record["attachment"]["type"] == "queued_command" => {
            Some(&record["attachment"]["prompt"])
        }
        "message" if record["message"]["role"] == "user" => Some(&record["message"]["content"]),
        "response_item" if record["payload"]["role"] == "user" => {
            Some(&record["payload"]["content"])
        }
        _ => None,
    }
}

fn contains(data: &Value, matches: &impl Fn(&str) -> bool) -> bool {
    let mut found = false;
    visit_text(data, &mut |text| found |= matches(text));
    found
}

fn visit_text(data: &Value, visit: &mut impl FnMut(&str)) {
    if let Some(text) = data.as_str() {
        visit(text);
    } else if let Some(parts) = data.as_array() {
        let texts: Vec<_> = parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect();
        visit(&texts.join("\n"));
    } else if let Some(text) = data["text"].as_str() {
        visit(text);
    }
}

fn open_code(
    file: &Path,
    session: &str,
    baton: &str,
    matches: impl Fn(&str) -> bool,
    forward: Option<&str>,
) -> Result<(usize, Outcome)> {
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut turns = HashSet::<String>::new();
    let has_v2 = open_code_rows(&db, session, baton, true, |row| {
        if contains(&row.data, &matches)
            || (!row.in_part
                && (contains(&row.data["content"], &matches)
                    || contains(&row.data["parts"], &matches)))
        {
            turns.insert(row.message);
        }
    })?;
    let outcome = match forward.filter(|_| !turns.is_empty()) {
        Some(forward) => open_code_outcome(&db, session, has_v2, forward)?,
        None => Outcome::NotObserved,
    };
    Ok((turns.len(), outcome))
}

/// An OpenCode message body or part that holds the searched text.
struct OpenCodeRow {
    in_part: bool,
    message: String,
    /// The message's role, used by the receipt reader.
    role: String,
    data: Value,
}

fn open_code_row(in_part: bool, row: &rusqlite::Row) -> Result<OpenCodeRow> {
    Ok(OpenCodeRow {
        in_part,
        message: row.get(0)?,
        role: row
            .get::<_, Option<String>>(1)?
            .unwrap_or_else(|| "unknown".into()),
        data: serde_json::from_str(row.get_ref(2)?.as_str()?)?,
    })
}

/// The session's message bodies and parts that hold `term`, of user messages alone or of all.
fn open_code_rows(
    db: &Connection,
    session: &str,
    term: &str,
    users_only: bool,
    mut visit: impl FnMut(OpenCodeRow),
) -> Result<bool> {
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
    if has_v2 {
        let mut messages = db.prepare(
            "SELECT id, type, data FROM session_message
             WHERE session_id = ?1 AND (?3 = 0 OR type = 'user') AND instr(data, ?2) > 0",
        )?;
        let mut rows = messages.query(rusqlite::params![session, term, users_only])?;
        while let Some(row) = rows.next()? {
            visit(open_code_row(false, row)?);
        }
    }
    let queries = [
        (
            "session_part",
            "SELECT m.id, m.type, p.data FROM session_message m
             JOIN session_part p ON p.message_id = m.id
             WHERE m.session_id = ?1 AND (?3 = 0 OR m.type = 'user') AND instr(p.data, ?2) > 0",
        ),
        (
            "part",
            "SELECT m.id, json_extract(m.data, '$.role'), p.data FROM message m
             JOIN part p ON p.message_id = m.id
             WHERE m.session_id = ?1 AND (?3 = 0 OR json_extract(m.data, '$.role') = 'user')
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
        let mut rows = parts.query(rusqlite::params![session, term, users_only])?;
        while let Some(row) = rows.next()? {
            visit(open_code_row(true, row)?);
        }
    }
    Ok(has_v2)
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
    fn fw265_opencode_inbox_is_pending_and_body_parts_count_once() -> Result<()> {
        let home = TestHome::new("flower-inbox-audit");
        let file = home.folder().join("opencode.db");
        let db = Connection::open(&file)?;
        db.execute_batch("PRAGMA journal_mode=WAL;
            CREATE TABLE session_message (id TEXT, session_id TEXT, type TEXT, data TEXT);
            CREATE TABLE session_part (message_id TEXT, data TEXT);
            CREATE TABLE session_inbox (id TEXT, session_id TEXT, type TEXT, delivery TEXT, time_created INTEGER, payload TEXT);")?;
        let data = json!({"text":INBOUND}).to_string();
        db.execute(
            "INSERT INTO session_message VALUES ('m1','ses_test','user',?1)",
            [&data],
        )?;
        db.execute("INSERT INTO session_part VALUES ('m1',?1)", [&data])?;
        for (id, text) in [
            ("q1", INBOUND),
            ("q2", "📨 Message m23 from a1\nFLOWER run 1"),
        ] {
            db.execute(
                "INSERT INTO session_inbox VALUES (?1,'ses_test','user','steer',123,?2)",
                [id, &json!({"text":text}).to_string()],
            )?;
        }
        let originals = ["opencode.db", "opencode.db-wal", "opencode.db-shm"]
            .map(|name| fs::read(home.folder().join(name)).unwrap());
        let session = NativeSession::OpenCode {
            file,
            id: "ses_test".into(),
        };
        let found = session.receipts(&HashSet::from([22, 23]))?;
        assert_eq!(found.inputs.get(&22), Some(&1));
        assert!(!found.inputs.contains_key(&23));
        assert_eq!(found.pending_inputs.len(), 2);
        assert_eq!(found.outside_inputs, BTreeSet::from([23]));
        for (name, original) in ["opencode.db", "opencode.db-wal", "opencode.db-shm"]
            .into_iter()
            .zip(originals)
        {
            assert_eq!(fs::read(home.folder().join(name))?, original);
        }
        Ok(())
    }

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
    fn a_queued_claude_input_counts_once_and_a_header_outside_inputs_is_listed() -> Result<()> {
        // Synthetic Claude JSONL using the records Claude Code 2.1.335 writes for an input that
        // waits in its queue: enqueue, remove, the queued_command attachment, last-prompt. m31
        // stays in the queue, so only a record that is not an input holds it.
        let home = TestHome::new("relay-claude-queue");
        let file = home.folder().join("session.jsonl");
        let idle = "📨 Message m8 from seat-2 (a3@host)\nFLOWER run 1";
        let busy = "📨 Message m29 from seat-3 (a4@host)\nFLOWER run 2";
        let queued = "📨 Message m31 from seat-4 (a2@host)\nFLOWER run 3";
        let records = [
            json!({"type":"user", "message":{"role":"user", "content":idle}}),
            json!({"type":"queue-operation", "operation":"enqueue", "content":busy}),
            json!({"type":"queue-operation", "operation":"remove", "content":busy}),
            json!({"type":"attachment", "attachment":{"type":"queued_command", "prompt":busy,
                "commandMode":"prompt", "origin":{"kind":"human"}, "humanTurn":true}}),
            json!({"type":"last-prompt", "lastPrompt":busy}),
            json!({"type":"queue-operation", "operation":"enqueue", "content":queued}),
        ];
        let lines: Vec<_> = records.iter().map(Value::to_string).collect();
        fs::write(&file, lines.join("\n") + "\n")?;
        let session = NativeSession::Jsonl {
            file,
            cli: "claude".into(),
        };
        let found = session.receipts(&HashSet::from([8, 29, 31]))?;
        let inputs = [8, 29, 31].map(|number| found.inputs.get(&number).copied());
        assert_eq!(inputs, [Some(1), Some(1), None]);
        let kinds = |pairs: &[(&str, usize)]| {
            pairs
                .iter()
                .map(|(kind, count)| ((*kind).to_owned(), *count))
                .collect::<BTreeMap<_, _>>()
        };
        assert_eq!(
            found.input_records,
            kinds(&[("attachment/queued_command", 1), ("user", 1)])
        );
        assert_eq!(
            found.other_records,
            kinds(&[
                ("last-prompt", 1),
                ("queue-operation/enqueue", 2),
                ("queue-operation/remove", 1)
            ])
        );
        assert_eq!(found.outside_inputs, BTreeSet::from([31]));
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

    // Receipt evidence from synthetic native stores, without installed CLIs (ENG-24, MSG-11).
    const INPUT: &str = "📨 Message m22 from a1@fixture\nFLOWER fixture 1";
    const OUTSIDE: &str = "📨 Message m23 from a2@fixture\nFLOWER fixture 2";
    const SESSION: &str = "96da4482-2bae-4a45-b193-a5664c19826c";

    #[test]
    fn jsonl_receipts_count_user_inputs_but_not_assistant_copies() -> Result<()> {
        let home = TestHome::new("flower-native-jsonl");
        let records = [
            (
                "claude",
                json!({"type":"user", "message":{"role":"user", "content":INPUT}}),
                json!({"type":"assistant", "message":{"role":"assistant", "content":OUTSIDE}}),
                "user",
            ),
            (
                "codex",
                json!({"type":"response_item", "payload":{"type":"message", "role":"user",
                    "content":[{"type":"input_text", "text":INPUT}]}}),
                json!({"type":"response_item", "payload":{"type":"message", "role":"assistant",
                    "content":[{"type":"output_text", "text":OUTSIDE}]}}),
                "response_item/message/user",
            ),
            (
                "pi",
                json!({"type":"message", "message":{"role":"user",
                    "content":[{"type":"text", "text":INPUT}]}}),
                json!({"type":"message", "message":{"role":"assistant",
                    "content":[{"type":"text", "text":OUTSIDE}]}}),
                "message/user",
            ),
        ];
        let numbers = HashSet::from([22, 23]);
        for (cli, input, assistant, kind) in records {
            let file = home.folder().join(format!("{cli}.jsonl"));
            // Two actual user inputs are two receipts, even when their contents are identical.
            // The assistant's copy is evidence outside user inputs, never an acknowledgement.
            fs::write(&file, format!("{input}\n{assistant}\n{input}\n"))?;
            let session = NativeSession::Jsonl {
                file,
                cli: cli.into(),
            };
            let found = session.receipts(&numbers)?;
            assert_eq!(found.inputs, HashMap::from([(22, 2)]), "{cli}");
            assert_eq!(
                found.input_records,
                BTreeMap::from([(kind.into(), 2)]),
                "{cli}"
            );
            assert_eq!(found.outside_inputs, BTreeSet::from([23]), "{cli}");
            assert_eq!(found.other_records.values().sum::<usize>(), 1, "{cli}");
        }
        Ok(())
    }

    #[test]
    fn opencode_receipts_join_body_and_parts_once_per_message_and_session() -> Result<()> {
        let home = TestHome::new("flower-native-opencode");
        let file = home.folder().join("opencode.db");
        let db = Connection::open(&file)?;
        db.execute_batch(
            "CREATE TABLE session_message (id TEXT, session_id TEXT, type TEXT, data TEXT);
         CREATE TABLE session_part (message_id TEXT, data TEXT);",
        )?;
        let input = json!({"text":INPUT}).to_string();
        let outside = json!({"text":OUTSIDE}).to_string();
        for (id, session, role, body) in [
            ("one", "ses_test", "user", &input),
            ("two", "ses_test", "user", &input),
            ("copy", "ses_test", "assistant", &outside),
            ("unrelated", "ses_other", "user", &outside),
        ] {
            db.execute(
                "INSERT INTO session_message VALUES (?1, ?2, ?3, ?4)",
                [id, session, role, body],
            )?;
            db.execute("INSERT INTO session_part VALUES (?1, ?2)", [id, body])?;
        }
        let session = NativeSession::OpenCode {
            file: file.clone(),
            id: "ses_test".into(),
        };
        let numbers = HashSet::from([22, 23]);
        let found = session.receipts(&numbers)?;
        assert_eq!(found.inputs, HashMap::from([(22, 2)]));
        assert_eq!(found.outside_inputs, BTreeSet::from([23]));
        assert_eq!(
            found.input_records,
            BTreeMap::from([("message/user".into(), 2), ("part/user".into(), 2)])
        );
        let absent = NativeSession::OpenCode {
            file,
            id: "ses_absent".into(),
        };
        assert!(
            absent.receipts(&numbers).is_err(),
            "an absent session is not zero receipts"
        );
        Ok(())
    }

    #[test]
    fn missing_unknown_and_truncated_jsonl_are_unavailable_not_zero_receipts() -> Result<()> {
        let home = TestHome::new("flower-native-unavailable");
        let file = home.folder().join("session.jsonl");
        let session = NativeSession::Jsonl {
            file: file.clone(),
            cli: "codex".into(),
        };
        let numbers = HashSet::from([22]);
        assert!(session.receipts(&numbers).is_err());
        for text in [
            String::new(),
            json!({"unknown":{"content":INPUT}}).to_string(),
            format!(
                "{}\n{{",
                json!({"type":"response_item", "payload":{
                "type":"message", "role":"user", "content":INPUT}})
            ),
        ] {
            fs::write(&file, text)?;
            assert!(session.receipts(&numbers).is_err());
        }
        Ok(())
    }

    #[test]
    fn native_lookup_uses_only_the_recorded_session_in_the_selected_stage() -> Result<()> {
        let home = TestHome::new("flower-native-selection");
        let stage = home.folder().canonicalize()?.join("seat with spaces");
        let framework = home.path.join("framework");
        fs::create_dir_all(&framework)?;
        let db = Connection::open(framework.join("facade.db"))?;
        db.execute_batch(
            "CREATE TABLE machine (machine_id TEXT); INSERT INTO machine VALUES ('fixture');
         CREATE TABLE messages (number INTEGER); CREATE TABLE send_routes (sender TEXT);
         CREATE TABLE agents (agent_id TEXT, rule TEXT, cli TEXT, session TEXT);",
        )?;
        db.execute(
            "INSERT INTO agents VALUES ('a1', 'codex', 'flower-codex', ?1)",
            [SESSION],
        )?;
        let reader = Reader::open(&home.path)?;
        let folder = stage.join("codex/sessions/2026/12/05");
        fs::create_dir_all(&folder)?;
        let file = folder.join(format!("rollout-2026-12-05-{SESSION}.jsonl"));
        let input = json!({"type":"response_item", "payload":{
            "type":"message", "role":"user", "content":INPUT}});
        fs::write(&file, format!("{input}\n"))?;
        // Another session under the same stage must never supply this seat's receipts.
        fs::write(
            folder.join("rollout-other-session.jsonl"),
            "{\"unrelated\":true}\n",
        )?;
        let session = NativeSession::in_stage(&stage, &reader, "a1")?;
        assert_eq!(
            session.receipts(&HashSet::from([22]))?.inputs,
            HashMap::from([(22, 1)])
        );
        assert!(NativeSession::in_stage(&stage, &reader, "unrecorded").is_err());
        fs::copy(&file, folder.join(format!("duplicate-{SESSION}.jsonl")))?;
        assert!(
            NativeSession::in_stage(&stage, &reader, "a1").is_err(),
            "ambiguous sessions are unavailable"
        );
        let other_stage = home.folder().canonicalize()?.join("different seat");
        fs::create_dir_all(&other_stage)?;
        assert!(
            within(&other_stage, &file).is_err(),
            "another seat cannot supply native evidence"
        );
        Ok(())
    }
}
