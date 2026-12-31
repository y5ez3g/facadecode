//! The report of a fleet run: one driver agent starts many agents of one CLI in a test home,
//! sends each "What is 1+1?" and stops them all. `--fleet-report <folder> <tag>` reads what the
//! run left in `<folder>`: the test home's store (`copy/db/facade.db`), the daemon's and keeper's
//! logs (`copy/logs/`), the agents' screen logs (`copy/screens/<agent>/`), the driver's own session
//! record (`copy/driver.jsonl`), the guard's log (`guard.log` or `copy/guard.log`) and the list of
//! processes left after the stop (`leftovers.txt`). A driver that started the agents from another
//! machine over Facade's network is not in the agents' store: a copy of its machine's store
//! (`driver/db/facade.db`) holds it and the replies and notices it received. It writes
//! `report.json` and `report.md` in
//! `<folder>`: one row per agent named `<tag>-*`, the run's totals, and for each agent that did
//! not answer correctly, did not end or left its process, the side that most likely failed
//! (Facade, the CLI, its provider or the driver) with the evidence. The class is a first reading;
//! the run's report confirms it from the screens.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use facade_scenarios::perf;
use facade_scenarios::serde_json::{Value, json};
use rusqlite::Connection;

use super::real::classify;

/// What the driver asks every agent.
const QUESTION: &str = "What is 1+1?";
/// Scrollback kept while a screen log is replayed; only the visible screen is read.
const SCROLLBACK_ROWS: usize = 200;

/// One message of the run, as the store keeps it.
#[derive(Clone)]
struct Message {
    number: i64,
    text: String,
    reply_to: Option<i64>,
    at: String,
    status: String,
    reason: Option<String>,
}

impl Message {
    fn delivered(&self) -> bool {
        self.status == "success"
    }

    /// A message the store no longer keeps: Facade withdrew it, and the daemon's log or a notice
    /// tells of it.
    fn withdrawn(number: i64, at: String, reason: String) -> Self {
        Self {
            number,
            text: String::new(),
            reply_to: None,
            at,
            status: "withdrawn".into(),
            reason: Some(reason),
        }
    }
}

/// What the daemon's log says about one agent.
#[derive(Default)]
struct Logged {
    server_seconds: Option<f64>,
    ready_seconds: Option<f64>,
    prompt_number: Option<i64>,
    prompt_failed: Option<String>,
    /// The messages the driver sent the agent after it started, and when.
    sent: Vec<(i64, String)>,
    stopped_by_driver: bool,
    errors: Vec<String>,
    warnings: Vec<String>,
}

/// One agent of the run.
struct Agent {
    id: String,
    name: String,
    created_at: String,
    exit_at: Option<String>,
    exit_reason: Option<String>,
    prompt: Option<Message>,
    question: Option<Message>,
    reply: Option<Message>,
    notices: Vec<String>,
    logged: Logged,
    screen: Option<&'static str>,
    /// When the driver called stop_agent for it, from the driver's session record.
    stop_asked: Option<String>,
    /// The line of the leftover list that found its recorded CLI process still running.
    left: Option<String>,
}

impl Agent {
    fn correct(&self) -> bool {
        self.reply
            .as_ref()
            .is_some_and(|reply| says_two(&reply.text))
    }

    fn stop_seconds(&self) -> Option<f64> {
        Some(seconds(self.exit_at.as_ref()?)? - seconds(self.stop_asked.as_ref()?)?)
    }

    fn reply_seconds(&self) -> Option<f64> {
        let (question, reply) = (self.question.as_ref()?, self.reply.as_ref()?);
        Some(seconds(&reply.at)? - seconds(&question.at)?)
    }

    /// The side that most likely failed, and why, for an agent that did not answer correctly or
    /// did not end.
    fn failure(&self) -> Option<(&'static str, String)> {
        let screen = self.screen.unwrap_or("other");
        let provider = |what: &str| match screen {
            "rate limit" => Some(("provider", format!("{what}; its screen shows a rate limit"))),
            "sign-in" => Some(("CLI", format!("{what}; its screen asks to sign in"))),
            _ => None,
        };
        if let Some(prompt) = self.prompt.as_ref().filter(|prompt| !prompt.delivered()) {
            let what = format!(
                "its start prompt m{} was not delivered: {}",
                prompt.number,
                prompt.reason.as_deref().unwrap_or("no reason recorded")
            );
            return provider(&what).or(Some(("Facade", what)));
        }
        let Some(question) = &self.question else {
            if let Some(reason) = &self.exit_reason {
                return Some(("CLI", format!("it ended before it was asked: {reason}")));
            }
            return Some(("driver", "the driver did not ask it".into()));
        };
        if !question.delivered() {
            let what = format!(
                "the question m{} was not delivered: {}",
                question.number,
                question.reason.as_deref().unwrap_or("no reason recorded")
            );
            return provider(&what).or(Some(("Facade", what)));
        }
        match &self.reply {
            None => {
                let mut what = "it got the question and sent no reply".to_string();
                if let Some(error) = self.logged.errors.first() {
                    what = format!("{what}; the daemon's log: {error}");
                }
                return provider(&what).or(Some(("CLI", what)));
            }
            Some(reply) if !says_two(&reply.text) => {
                return Some(("CLI", format!("it answered {:?}", short(&reply.text, 80))));
            }
            Some(_) => {}
        }
        if self.exit_at.is_none() {
            return Some(match self.logged.stopped_by_driver {
                true => ("Facade", "the driver stopped it and it has no end".into()),
                false => ("driver", "the driver did not stop it".into()),
            });
        }
        if let Some(left) = &self.left {
            return Some((
                "Facade",
                format!("its recorded CLI process still ran after it ended: {left}"),
            ));
        }
        None
    }
}

/// Writes `report.json` and `report.md` for the run `tag` in `folder`, and returns the summary.
pub(crate) fn write(folder: &Path, tag: &str) -> anyhow::Result<Value> {
    anyhow::ensure!(
        !tag.is_empty() && !tag.contains(['*', '?', '[']),
        "the tag {tag:?} is empty or has a pattern character"
    );
    let store = first_present(
        folder,
        &["copy/db/facade.db", "copy/facade.db", "facade.db"],
    )
    .ok_or_else(|| anyhow::anyhow!("no store under {}", folder.display()))?;
    let db = Connection::open(&store)?;
    let driver = match find_driver(&db, tag) {
        Some((id, created_at)) => Some(Driver {
            id,
            created_at,
            remote: None,
        }),
        None => match first_present(folder, &["driver/db/facade.db"]) {
            Some(path) => remote_driver(&db, Connection::open(path)?, tag)?,
            None => None,
        },
    };
    let mut agents = read_agents(&db, tag)?;
    let index: BTreeMap<String, usize> = agents
        .iter()
        .enumerate()
        .map(|(at, agent)| (agent.id.clone(), at))
        .collect();
    let mut notices = Vec::new();
    let mut stored = std::collections::BTreeSet::new();
    let messages = match &driver {
        Some(driver) => read_messages(&db, driver)?,
        None => Vec::new(),
    };
    // The driver's own messages first, so that each reply meets the question it answers.
    for (way, message) in &messages {
        if let Way::ToAgent(to) = way {
            stored.insert(message.number);
            if let Some(&at) = index.get(to) {
                let agent = &mut agents[at];
                if message.text.trim() == QUESTION {
                    agent.question.get_or_insert_with(|| message.clone());
                } else if agent.question.is_none() {
                    agent.prompt.get_or_insert_with(|| message.clone());
                }
            }
        }
    }
    for (way, message) in messages {
        match way {
            Way::ToAgent(_) => {}
            Way::FromAgent(from) => {
                if let Some(&at) = index.get(&from) {
                    // The first message that answers the question is the reply; an agent may send
                    // more after it.
                    let agent = &mut agents[at];
                    let answers = |message: &Message| {
                        agent
                            .question
                            .as_ref()
                            .is_some_and(|question| message.reply_to == Some(question.number))
                    };
                    let keep = match &agent.reply {
                        None => true,
                        Some(reply) => !answers(reply) && answers(&message),
                    };
                    if keep {
                        agent.reply = Some(message);
                    }
                }
            }
            Way::Notice => {
                for agent in agents
                    .iter_mut()
                    .filter(|agent| names(&message.text, &agent.id))
                {
                    agent.notices.push(message.text.clone());
                }
                notices.push(message.text);
            }
        }
    }
    let log = first_present(folder, &["copy/logs/daemon.log", "daemon.log"]);
    let mut log_errors = 0;
    if let Some(path) = &log {
        let text = String::from_utf8_lossy(&std::fs::read(path)?).into_owned();
        let id = driver.as_ref().map(|driver| driver.id.as_str());
        log_errors = read_log(&text, id, &index, &mut agents);
    }
    // Facade removes a message it withdrew from the store; the log and the notices tell of it.
    let failed = failed_deliveries(&notices);
    for agent in &mut agents {
        let logged = &agent.logged;
        if agent.prompt.is_none()
            && let (Some(number), Some(reason)) = (logged.prompt_number, &logged.prompt_failed)
        {
            agent.prompt = Some(Message::withdrawn(number, String::new(), reason.clone()));
        }
        if agent.question.is_none()
            && let Some((number, at)) = logged.sent.iter().find(|(n, _)| !stored.contains(n))
        {
            let reason = failed.get(number).cloned();
            let reason = reason.unwrap_or_else(|| "the store does not keep it".into());
            agent.question = Some(Message::withdrawn(*number, at.clone(), reason));
        }
    }
    let screens = first_present(folder, &["copy/screens", "screens"]);
    for agent in &mut agents {
        agent.screen = screens
            .as_ref()
            .and_then(|screens| last_screen(&screens.join(&agent.id)))
            .map(|text| classify(&text));
    }
    if let Some(path) = first_present(folder, &["copy/driver.jsonl", "driver.jsonl"]) {
        let text = String::from_utf8_lossy(&std::fs::read(path)?).into_owned();
        read_stops(&text, &mut agents);
    }
    // Without a leftover list the run says nothing about processes left behind.
    let mut other_left = None;
    if let Some(path) = first_present(folder, &["leftovers.txt"]) {
        let text = String::from_utf8_lossy(&std::fs::read(path)?).into_owned();
        other_left = Some(read_leftovers(&text, &index, &mut agents));
    }
    // The run's window: from the driver's start to a minute after the last end.
    let created = driver
        .as_ref()
        .and_then(|driver| driver.created_at.as_deref())
        .and_then(seconds);
    let last_end = agents
        .iter()
        .filter_map(|agent| agent.exit_at.as_deref().and_then(seconds))
        .reduce(f64::max);
    let window = created.map(|from| (from, last_end.map_or(f64::MAX, |end| end + 60.0)));
    let mut logs = BTreeMap::new();
    for (name, paths) in [
        ("daemon", ["copy/logs/daemon.log", "daemon.log"]),
        ("keeper", ["copy/logs/keeper.log", "keeper.log"]),
    ] {
        if let Some(path) = first_present(folder, &paths) {
            let text = String::from_utf8_lossy(&std::fs::read(path)?).into_owned();
            logs.insert(name, log_levels(&text, window));
        }
    }
    let guard = first_present(folder, &["guard.log", "copy/guard.log"])
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| read_guard(&text))
        .unwrap_or(Value::Null);
    let label = driver.as_ref().map(Driver::label);
    let run = Run {
        tag,
        driver: label.as_deref(),
        notices: &notices,
        log_errors,
        other_left,
        logs: json!(logs),
        guard,
    };
    let summary = summarize(&run, &agents);
    let rows: Vec<Value> = agents.iter().map(row).collect();
    let report = json!({ "summary": summary, "agents": rows });
    std::fs::write(
        folder.join("report.json"),
        facade_scenarios::serde_json::to_string_pretty(&report)? + "\n",
    )?;
    std::fs::write(folder.join("report.md"), markdown(&summary, &agents))?;
    Ok(summary)
}

fn first_present(folder: &Path, names: &[&str]) -> Option<PathBuf> {
    names
        .iter()
        .map(|name| folder.join(name))
        .find(|path| path.exists())
}

fn read_agents(db: &Connection, tag: &str) -> rusqlite::Result<Vec<Agent>> {
    let mut statement = db.prepare(
        "SELECT agent_id, name, created_at, exit_at, exit_reason FROM agents
         WHERE name GLOB ?1 ORDER BY created_at, rowid",
    )?;
    let rows = statement.query_map([format!("{tag}-*")], |row| {
        Ok(Agent {
            id: row.get(0)?,
            name: row.get(1)?,
            created_at: row.get(2)?,
            exit_at: row.get(3)?,
            exit_reason: row.get(4)?,
            prompt: None,
            question: None,
            reply: None,
            notices: Vec::new(),
            logged: Logged::default(),
            screen: None,
            stop_asked: None,
            left: None,
        })
    })?;
    rows.collect()
}

/// The run's driver, named `driver-<tag>`.
struct Driver {
    id: String,
    created_at: Option<String>,
    /// Set when the driver ran on another machine than the agents.
    remote: Option<Remote>,
}

/// A driver on another machine: its machine, and a copy of that machine's store, which holds the
/// replies and notices the driver received. Agent IDs repeat between machines, so each message's
/// sending machine says who sent it.
struct Remote {
    store: Connection,
    machine_id: String,
    machine_name: String,
    /// The agents' machine, as the driver's store records their replies.
    agents_machine_id: String,
}

impl Driver {
    /// The driver's ID, with its machine's name when it ran on another machine.
    fn label(&self) -> String {
        match &self.remote {
            Some(remote) => format!("{}@{}", self.id, remote.machine_name),
            None => self.id.clone(),
        }
    }
}

/// The ID and start of the agent named `driver-<tag>` in a store.
fn find_driver(db: &Connection, tag: &str) -> Option<(String, Option<String>)> {
    db.query_row(
        "SELECT agent_id, created_at FROM agents WHERE name = ?1 ORDER BY created_at DESC LIMIT 1",
        [format!("driver-{tag}")],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .ok()
}

/// The driver in a copy of another machine's store, with both machines' IDs.
fn remote_driver(db: &Connection, store: Connection, tag: &str) -> anyhow::Result<Option<Driver>> {
    let Some((id, created_at)) = find_driver(&store, tag) else {
        return Ok(None);
    };
    let machine = |db: &Connection| {
        db.query_row("SELECT machine_id, name FROM machine", [], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
    };
    let (machine_id, machine_name) = machine(&store)?;
    let (agents_machine_id, _) = machine(db)?;
    Ok(Some(Driver {
        id,
        created_at,
        remote: Some(Remote {
            store,
            machine_id,
            machine_name,
            agents_machine_id,
        }),
    }))
}

/// Which way a message of the run went.
enum Way {
    /// From the driver to this agent.
    ToAgent(String),
    /// From this agent to the driver.
    FromAgent(String),
    /// A notice from Facade to the driver.
    Notice,
}

/// The messages between the driver and anyone, and Facade's notices to it, oldest first in each
/// store. A driver on another machine sent its messages into the agents' store and received its
/// replies and notices in its own.
fn read_messages(db: &Connection, driver: &Driver) -> rusqlite::Result<Vec<(Way, Message)>> {
    const COLUMNS: &str = "\"from\", \"to\", number, text, reply_to, at, status, reason";
    let id = driver.id.as_str();
    let Some(remote) = &driver.remote else {
        let sql = format!(
            "SELECT {COLUMNS} FROM messages WHERE \"from\" = ?1 OR \"to\" = ?1 ORDER BY number"
        );
        let rows = query_messages(db, &sql, &[id])?;
        return Ok(rows
            .into_iter()
            .map(|(from, to, message)| {
                let way = if from == id {
                    Way::ToAgent(to)
                } else if from == "facade" {
                    Way::Notice
                } else {
                    Way::FromAgent(from)
                };
                (way, message)
            })
            .collect());
    };
    let sent = format!(
        "SELECT {COLUMNS} FROM messages WHERE \"from\" = ?1 AND from_machine_id = ?2 ORDER BY number"
    );
    let received = format!(
        "SELECT {COLUMNS} FROM messages
         WHERE \"to\" = ?1 AND (\"from\" = 'facade' OR from_machine_id = ?2) ORDER BY number"
    );
    let mut found: Vec<(Way, Message)> = query_messages(db, &sent, &[id, &remote.machine_id])?
        .into_iter()
        .map(|(_, to, message)| (Way::ToAgent(to), message))
        .collect();
    for (from, _, message) in
        query_messages(&remote.store, &received, &[id, &remote.agents_machine_id])?
    {
        let way = match from.as_str() {
            "facade" => Way::Notice,
            _ => Way::FromAgent(from),
        };
        found.push((way, message));
    }
    Ok(found)
}

/// Runs a query over the messages table, giving each row's sender, recipient and message.
fn query_messages(
    db: &Connection,
    sql: &str,
    values: &[&str],
) -> rusqlite::Result<Vec<(String, String, Message)>> {
    let mut statement = db.prepare(sql)?;
    let rows = statement.query_map(rusqlite::params_from_iter(values), |row| {
        Ok((
            row.get(0)?,
            row.get(1)?,
            Message {
                number: row.get(2)?,
                text: row.get(3)?,
                reply_to: row.get(4)?,
                at: row.get(5)?,
                status: row.get(6)?,
                reason: row.get(7)?,
            },
        ))
    })?;
    rows.collect()
}

/// Whether a notice names the agent `id`, as `name (id)`, `id@machine` or `id's`.
fn names(text: &str, id: &str) -> bool {
    text.match_indices(id).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + id.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// The reason of each message whose delivery a notice says failed: "Message m<n>@… to … · Not
/// delivered" and, on its next line, why. Facade Framework 0.1.1 and earlier wrote "… failed."
fn failed_deliveries(notices: &[String]) -> BTreeMap<i64, String> {
    let mut failed = BTreeMap::new();
    for notice in notices {
        let mut lines = notice.lines();
        let Some(first) = lines.next() else {
            continue;
        };
        let Some(rest) = first.strip_prefix("Message m") else {
            continue;
        };
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(number) = digits.parse::<i64>()
            && (first.contains(" · ") || first.ends_with(" failed."))
        {
            failed.insert(
                number,
                short(lines.next().unwrap_or("no reason given"), 200),
            );
        }
    }
    failed
}

/// Reads the daemon's log lines about the run's agents into them, and returns how many error
/// lines name one of them.
fn read_log(
    text: &str,
    driver: Option<&str>,
    index: &BTreeMap<String, usize>,
    agents: &mut [Agent],
) -> usize {
    let mut errors = 0;
    for line in text.lines() {
        let Some((_, rest)) = line.split_once(' ') else {
            continue;
        };
        let Some((head, message)) = rest.split_once(": ") else {
            continue;
        };
        let level = head.rsplit(' ').next().unwrap_or("");
        let mentioned: Vec<usize> = agent_ids(message)
            .filter_map(|id| index.get(id).copied())
            .collect();
        let Some(&subject) = mentioned.first() else {
            continue;
        };
        let logged = &mut agents[subject].logged;
        if let Some(value) = between(message, "its Facade server connected ", " seconds") {
            logged.server_seconds = value.parse().ok();
        } else if let Some(value) = between(message, "ready to use ", " seconds")
            // Facade Framework 0.1.1 and earlier included a comma here.
            .or_else(|| between(message, "ready to use, ", " seconds"))
        {
            logged.ready_seconds = value.parse().ok();
        } else if let Some((_, after)) = message.split_once("was not delivered")
            // Facade Framework 0.1.1 and earlier.
            && message.contains("'s start prompt, m")
        {
            // "was not delivered: <reason>" or "was not delivered and was withdrawn: <reason>".
            let reason = after.split_once(": ").map_or(after, |(_, reason)| reason);
            logged.prompt_failed = Some(short(reason, 200));
            logged.prompt_number =
                between(message, "'s start prompt, m", ",").and_then(|number| number.parse().ok());
        } else if (message.contains(" is in Error") || message.contains(" reported an error: "))
            && logged.errors.len() < 3
        {
            logged.errors.push(short(message, 200));
        }
        // The driver's sends and stops name their agents after the driver's own ID, which a driver
        // on another machine may share with one of the agents here.
        if let Some(driver) = driver
            && let Some(rest) = message.strip_prefix(&format!("#{driver} sent m"))
        {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let to = agent_ids(rest).find_map(|id| index.get(id).copied());
            if let (Ok(number), Some(to)) = (digits.parse(), to) {
                let at = line.split(' ').next().unwrap_or("").to_string();
                agents[to].logged.sent.push((number, at));
            }
        }
        // The driver's message that failed and was not logged as sent is the agent's start prompt.
        if let Some(driver) = driver
            && let Some(rest) = message.strip_prefix(&format!("#{driver} m"))
            && let Some((number, rest)) = rest.split_once(" to ")
            && let Some((_, reason)) = rest.split_once(" failed ")
            && let (Ok(number), Some(to)) = (
                number.parse(),
                agent_ids(rest).find_map(|id| index.get(id).copied()),
            )
        {
            let logged = &mut agents[to].logged;
            if logged.sent.iter().all(|(sent, _)| *sent != number) {
                logged.prompt_failed = Some(short(reason, 200));
                logged.prompt_number = Some(number);
            }
        }
        if let Some(driver) = driver
            && let Some(rest) = message.strip_prefix(&format!("#{driver} stopped "))
        {
            for at in agent_ids(rest).filter_map(|id| index.get(id).copied()) {
                agents[at].logged.stopped_by_driver = true;
            }
        }
        if level == "warn" || level == "error" {
            errors += usize::from(level == "error");
            for &at in &mentioned {
                let warnings = &mut agents[at].logged.warnings;
                if warnings.len() < 3 {
                    warnings.push(format!("{level}: {}", short(message, 200)));
                }
            }
        }
    }
    errors
}

/// The agent IDs a log message names as `#<id>`, in order.
fn agent_ids(message: &str) -> impl Iterator<Item = &str> {
    message.split('#').skip(1).filter_map(|after| {
        let end = after
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(after.len());
        (end > 0).then(|| &after[..end])
    })
}

/// The text between `start` and the next `end` in `text`.
fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let (_, after) = text.split_once(start)?;
    Some(after.split_once(end)?.0)
}

/// The moment the driver asked each agent to stop: its first stop_agent call naming the agent by ID
/// (`a24` or `a24@machine`) or by name, from the driver's session record, one JSON entry a line.
fn read_stops(text: &str, agents: &mut [Agent]) {
    for line in text.lines() {
        let Ok(entry) = facade_scenarios::serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(at) = entry["timestamp"].as_str() else {
            continue;
        };
        let Some(content) = entry["message"]["content"].as_array() else {
            continue;
        };
        for block in content {
            let is_stop = block["type"] == "tool_use"
                && block["name"]
                    .as_str()
                    .is_some_and(|name| name.ends_with("stop_agent"));
            if !is_stop {
                continue;
            }
            let Some(target) = block["input"]["agent"].as_str() else {
                continue;
            };
            let id = target.split('@').next().unwrap_or(target);
            if let Some(agent) = agents
                .iter_mut()
                .find(|agent| agent.id == id || agent.name == id)
            {
                agent.stop_asked.get_or_insert_with(|| at.to_string());
            }
        }
    }
}

/// Reads the list of processes left after the stop: a line `  <agent> pid <pid> ...` that says a
/// process with the recorded PID runs marks that agent, unless that process started outside the
/// agent's life (the system gave the PID to a later process), and each `  pid <pid> ...` line below
/// a heading counts as another process left. Returns how many other processes it lists.
fn read_leftovers(text: &str, index: &BTreeMap<String, usize>, agents: &mut [Agent]) -> usize {
    let mut others = 0;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("pid ") {
            others += 1;
            continue;
        }
        let Some((id, rest)) = trimmed.split_once(' ') else {
            continue;
        };
        if rest.starts_with("pid ")
            && rest.contains("a process with this PID runs")
            && let Some(&at) = index.get(id)
        {
            let agent = &agents[at];
            let life = seconds(&agent.created_at).zip(agent.exit_at.as_deref().and_then(seconds));
            let reused = started(rest)
                .zip(life)
                .is_some_and(|(started, (from, to))| started < from - 5.0 || started > to + 1.0);
            if !reused {
                agents[at].left = Some(short(rest, 160));
            }
        }
    }
    others
}

/// When the process of a leftover line started, in seconds since the Unix epoch: macOS lines give
/// `(epoch <seconds>)`, Windows lines `started <FILETIME>`, in 100-nanosecond steps since 1601.
fn started(line: &str) -> Option<f64> {
    if let Some(value) = between(line, "(epoch ", ")") {
        return value.parse().ok();
    }
    let (_, after) = line.split_once("started ")?;
    let ticks: f64 = after.split_whitespace().next()?.parse().ok()?;
    Some(ticks / 10_000_000.0 - 11_644_473_600.0)
}

/// The warning and error lines of a log (`<time> <program>[<pid>] <level>: <message>`) within the
/// run's window, counted by level and by kind: the message with its numbers shown as `N`.
fn log_levels(text: &str, window: Option<(f64, f64)>) -> Value {
    let (mut warn, mut error) = (0, 0);
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for line in text.lines() {
        let Some((at, rest)) = line.split_once(' ') else {
            continue;
        };
        let Some((head, message)) = rest.split_once(": ") else {
            continue;
        };
        let level = head.rsplit(' ').next().unwrap_or("");
        if level != "warn" && level != "error" {
            continue;
        }
        if let (Some((from, to)), Some(at)) = (window, seconds(at))
            && (at < from || at > to)
        {
            continue;
        }
        if level == "warn" {
            warn += 1;
        } else {
            error += 1;
        }
        *kinds
            .entry(format!("{level}: {}", numbers_as_n(message)))
            .or_default() += 1;
    }
    let mut top: Vec<(String, usize)> = kinds.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    top.truncate(8);
    json!({ "warn": warn, "error": error, "kinds": top })
}

/// A text with each run of digits shown as `N`, cut to 140 characters.
fn numbers_as_n(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            while chars.next_if(char::is_ascii_digit).is_some() {}
            out.push('N');
        } else {
            out.push(c);
        }
    }
    short(&out, 140)
}

/// What the agent's screen last showed, replayed from its newest screen log, or None without
/// one. A log `<n>.log` continues the checkpoint `<n>.checkpoint`: the screen's size and a
/// redraw, then records of output (`output <length>` and the bytes), size changes
/// (`resize <cols> <rows>`) and ends of synchronized updates (`sync_end`).
fn last_screen(folder: &Path) -> Option<String> {
    let current = std::fs::read_to_string(folder.join("current")).ok()?;
    let current = current.trim();
    let log = std::fs::read(folder.join(format!("{current}.log"))).ok()?;
    let checkpoint = std::fs::read(folder.join(format!("{current}.checkpoint"))).ok();
    let (cols, rows, redraw) =
        checkpoint
            .as_deref()
            .and_then(read_checkpoint)
            .unwrap_or((120, 30, &[]));
    let mut screen = facade_screen::Screen::new(cols, rows, SCROLLBACK_ROWS);
    screen.feed(redraw);
    let mut rest = log
        .strip_prefix(b"facade screen log requires-own-checkpoint\n".as_slice())
        .or_else(|| log.strip_prefix(b"facade screen log\n".as_slice()))?;
    while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
        let head = std::str::from_utf8(&rest[..end]).ok()?;
        rest = &rest[end + 1..];
        if head == "sync_end" {
            screen.end_synchronized_update();
        } else if let Some(length) = head.strip_prefix("output ") {
            let length: usize = length.parse().ok()?;
            // A record cut short by the copy ends the replay.
            let Some(bytes) = rest.get(..length) else {
                break;
            };
            screen.feed(bytes);
            rest = rest.get(length + 1..).unwrap_or_default();
        } else if let Some((cols, rows)) = head
            .strip_prefix("resize ")
            .and_then(|size| size.split_once(' '))
        {
            screen.resize(cols.parse().ok()?, rows.parse().ok()?);
        } else {
            break;
        }
    }
    Some(screen.text(usize::from(screen.rows())).join("\n"))
}

/// The size and redraw of a screen checkpoint.
fn read_checkpoint(data: &[u8]) -> Option<(u16, u16, &[u8])> {
    let rest = data.strip_prefix(b"facade screen checkpoint\n".as_slice())?;
    let (line, rest) = split_line(rest)?;
    let (cols, rows) = line.strip_prefix("size ")?.split_once(' ')?;
    let (line, rest) = split_line(rest)?;
    let title: usize = line.strip_prefix("title ")?.parse().ok()?;
    let rest = rest.get(title + 1..)?;
    let (line, rest) = split_line(rest)?;
    let redraw: usize = line.strip_prefix("redraw ")?.parse().ok()?;
    Some((cols.parse().ok()?, rows.parse().ok()?, rest.get(..redraw)?))
}

fn split_line(data: &[u8]) -> Option<(&str, &[u8])> {
    let end = data.iter().position(|&byte| byte == b'\n')?;
    Some((std::str::from_utf8(&data[..end]).ok()?, &data[end + 1..]))
}

/// What the guard logged: its samples' extremes and its stop line, if any. A field `key=a/b`
/// counts `a`, and its share of `b` as `key_pct`.
fn read_guard(text: &str) -> Value {
    let mut most: BTreeMap<String, f64> = BTreeMap::new();
    let mut least: BTreeMap<String, f64> = BTreeMap::new();
    let (mut samples, mut stop) = (0, None);
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("# STOP ") {
            stop = Some(rest.to_string());
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        samples += 1;
        for field in line.split_whitespace() {
            let Some((key, value)) = field.split_once('=') else {
                continue;
            };
            let (value, whole) = value.split_once('/').unwrap_or((value, ""));
            let Ok(value) = value.trim_end_matches('%').parse::<f64>() else {
                continue;
            };
            let mut values = vec![(key.to_string(), value)];
            if let Ok(whole) = whole.parse::<f64>()
                && whole > 0.0
            {
                let share = (value * 1000.0 / whole).round() / 10.0;
                values.push((format!("{key}_pct"), share));
            }
            for (key, value) in values {
                let high = most.entry(key.clone()).or_insert(value);
                *high = high.max(value);
                let low = least.entry(key).or_insert(value);
                *low = low.min(value);
            }
        }
    }
    json!({ "samples": samples, "max": most, "min": least, "stop": stop })
}

fn says_two(text: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric())
        .any(|word| word == "2" || word.eq_ignore_ascii_case("two"))
}

fn short(text: &str, most: usize) -> String {
    let line = text.replace('\n', " ");
    match line.char_indices().nth(most) {
        Some((cut, _)) => format!("{}…", &line[..cut]),
        None => line,
    }
}

/// Seconds since the Unix epoch of a UTC time such as `2026-12-05T06:14:25.523Z`.
fn seconds(at: &str) -> Option<f64> {
    let (date, time) = at.trim_end_matches('Z').split_once('T')?;
    let mut date = date.split('-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (date.next()??, date.next()??, date.next()??);
    let mut time = time.split(':').map(|part| part.parse::<f64>().ok());
    let (hour, minute, second) = (time.next()??, time.next()??, time.next()??);
    // Days from 1970-01-01 to the date, in the proleptic Gregorian calendar.
    let year = if month <= 2 { year - 1 } else { year };
    let (era, of_era) = (year.div_euclid(400), year.rem_euclid(400));
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    Some(days as f64 * 86_400.0 + hour * 3_600.0 + minute * 60.0 + second)
}

fn spread(values: &[f64]) -> Value {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    json!({
        "p50": perf::nearest_rank(&sorted, 0.50),
        "p95": perf::nearest_rank(&sorted, 0.95),
        "max": sorted.last(),
        "count": sorted.len(),
    })
}

/// A notice's kind: its first two lines after the agent's name, with each number shown as `N`
/// and machine names left out.
fn notice_kind(text: &str) -> String {
    let text = text.lines().take(2).collect::<Vec<_>>().join(" / ");
    let text = text
        .split_once(") ")
        .map_or(text.as_str(), |(_, after)| after);
    let mut kind = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            while chars.next_if(char::is_ascii_digit).is_some() {}
            kind.push('N');
        } else if c == '@' {
            while chars
                .next_if(|c| c.is_alphanumeric() || *c == '-')
                .is_some()
            {}
        } else {
            kind.push(c);
        }
    }
    short(&kind, 140)
}

/// What the run left beside its agents.
struct Run<'a> {
    tag: &'a str,
    driver: Option<&'a str>,
    notices: &'a [String],
    log_errors: usize,
    other_left: Option<usize>,
    logs: Value,
    guard: Value,
}

fn summarize(run: &Run<'_>, agents: &[Agent]) -> Value {
    let Run {
        tag,
        driver,
        notices,
        log_errors,
        other_left,
        ..
    } = *run;
    let count = |test: &dyn Fn(&Agent) -> bool| agents.iter().filter(|agent| test(agent)).count();
    let starts: Vec<f64> = agents
        .iter()
        .filter_map(|agent| seconds(&agent.created_at))
        .collect();
    let span = match (
        starts.iter().copied().reduce(f64::min),
        starts.iter().copied().reduce(f64::max),
    ) {
        (Some(first), Some(last)) => Some(last - first),
        _ => None,
    };
    let values = |get: &dyn Fn(&Agent) -> Option<f64>| -> Vec<f64> {
        agents.iter().filter_map(get).collect()
    };
    let first_stop = agents
        .iter()
        .filter_map(|agent| agent.stop_asked.as_deref().and_then(seconds))
        .reduce(f64::min);
    let last_end = agents
        .iter()
        .filter(|agent| agent.stop_asked.is_some())
        .filter_map(|agent| agent.exit_at.as_deref().and_then(seconds))
        .reduce(f64::max);
    let stop_span = first_stop.zip(last_end).map(|(first, last)| last - first);
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for notice in notices {
        *kinds.entry(notice_kind(notice)).or_default() += 1;
    }
    let mut failures: BTreeMap<&str, usize> = BTreeMap::new();
    for agent in agents {
        if let Some((side, _)) = agent.failure() {
            *failures.entry(side).or_default() += 1;
        }
    }
    json!({
        "tag": tag,
        "driver": driver,
        "agents": agents.len(),
        "start_prompts_delivered": count(&|agent| agent.prompt.as_ref().is_some_and(Message::delivered)),
        "asked": count(&|agent| agent.question.is_some()),
        "questions_delivered": count(&|agent| agent.question.as_ref().is_some_and(Message::delivered)),
        "replied": count(&|agent| agent.reply.is_some()),
        "correct": count(&|agent| agent.correct()),
        "ended": count(&|agent| agent.exit_at.is_some()),
        "stopped_by_driver": count(&|agent| agent.logged.stopped_by_driver),
        "start_span_seconds": span,
        "server_seconds": spread(&values(&|agent| agent.logged.server_seconds)),
        "ready_seconds": spread(&values(&|agent| agent.logged.ready_seconds)),
        "reply_seconds": spread(&values(&|agent| agent.reply_seconds())),
        "stop_seconds": spread(&values(&|agent| agent.stop_seconds())),
        "stop_span_seconds": stop_span,
        "left_processes": other_left.map(|_| count(&|agent| agent.left.is_some())),
        "other_processes_left": other_left,
        "logs": run.logs,
        "in_error": count(&|agent| !agent.logged.errors.is_empty()),
        "log_error_lines": log_errors,
        "notices": { "count": notices.len(), "kinds": kinds },
        "failures": failures,
        "machine": run.guard,
    })
}

fn row(agent: &Agent) -> Value {
    let message = |message: &Option<Message>| {
        message.as_ref().map(|message| {
            json!({
                "number": message.number,
                "at": message.at,
                "status": message.status,
                "reason": message.reason,
            })
        })
    };
    let failure = agent.failure();
    json!({
        "id": agent.id,
        "name": agent.name,
        "created_at": agent.created_at,
        "server_seconds": agent.logged.server_seconds,
        "ready_seconds": agent.logged.ready_seconds,
        "start_prompt": message(&agent.prompt),
        "start_prompt_failure": agent.logged.prompt_failed,
        "question": message(&agent.question),
        "reply": agent.reply.as_ref().map(|reply| short(&reply.text, 200)),
        "correct": agent.correct(),
        "reply_seconds": agent.reply_seconds(),
        "exit_at": agent.exit_at,
        "exit_reason": agent.exit_reason,
        "stopped_by_driver": agent.logged.stopped_by_driver,
        "stop_asked": agent.stop_asked,
        "stop_seconds": agent.stop_seconds(),
        "left": agent.left,
        "notices": agent.notices,
        "errors": agent.logged.errors,
        "warnings": agent.logged.warnings,
        "screen": agent.screen,
        "failure": failure.as_ref().map(|(side, why)| json!({ "side": side, "why": why })),
    })
}

fn markdown(summary: &Value, agents: &[Agent]) -> String {
    let number = |value: &Value| match value.as_f64() {
        Some(value) => format!("{value:.1}"),
        None => "–".into(),
    };
    let spread = |key: &str| {
        let value = &summary[key];
        format!(
            "p50 {}, p95 {}, max {} (n {})",
            number(&value["p50"]),
            number(&value["p95"]),
            number(&value["max"]),
            value["count"]
        )
    };
    let mut out = String::new();
    let _ = writeln!(
        out,
        "# Fleet run {}\n",
        summary["tag"].as_str().unwrap_or("")
    );
    let _ = writeln!(
        out,
        "- Agents {}; start prompts delivered {}; asked {}; questions delivered {}; replied {}, \
         correct {}; ended {} (stopped by the driver {}).",
        summary["agents"],
        summary["start_prompts_delivered"],
        summary["asked"],
        summary["questions_delivered"],
        summary["replied"],
        summary["correct"],
        summary["ended"],
        summary["stopped_by_driver"]
    );
    let _ = writeln!(
        out,
        "- First to last start: {} s. Facade server connected after the CLI started: {} s. \
         Ready to use after the CLI started: {} s. Reply after the question: {} s.",
        number(&summary["start_span_seconds"]),
        spread("server_seconds"),
        spread("ready_seconds"),
        spread("reply_seconds")
    );
    let _ = writeln!(
        out,
        "- In Error: {}. Error lines in the daemon's log: {}. Notices to the driver: {}.",
        summary["in_error"], summary["log_error_lines"], summary["notices"]["count"]
    );
    if let Some(kinds) = summary["notices"]["kinds"].as_object() {
        for (kind, count) in kinds {
            let _ = writeln!(out, "  - {count} × {kind}");
        }
    }
    let listed = !summary["other_processes_left"].is_null();
    let left = match listed {
        true => format!(
            "{} recorded CLI processes and {} other processes",
            summary["left_processes"], summary["other_processes_left"]
        ),
        false => "not checked (no leftover list)".into(),
    };
    let _ = writeln!(
        out,
        "- Stops: first asked to last end {} s. End after the stop was asked: {} s. Left after \
         the stop: {left}.",
        number(&summary["stop_span_seconds"]),
        spread("stop_seconds"),
    );
    for (name, log) in summary["logs"].as_object().into_iter().flatten() {
        let _ = writeln!(
            out,
            "- The {name}'s log during the run: {} warnings, {} errors.",
            log["warn"], log["error"]
        );
        for kind in log["kinds"].as_array().into_iter().flatten() {
            let _ = writeln!(out, "  - {} × {}", kind[1], kind[0].as_str().unwrap_or(""));
        }
    }
    let _ = writeln!(out, "- Failures by side: {}.", summary["failures"]);
    let _ = writeln!(out, "- Machine: {}.\n", machine(&summary["machine"]));
    out.push_str(
        "| Agent | Name | Server s | Ready s | Start prompt | Question | Reply | Reply s | Ended | \
         Stop s | Left | Failure |\n\
         | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n",
    );
    let cell = |text: &str| text.replace('|', "\\|");
    let state = |message: &Option<Message>| match message {
        Some(message) if message.delivered() => format!("m{} delivered", message.number),
        Some(message) => format!(
            "m{} {}: {}",
            message.number,
            message.status,
            message.reason.as_deref().unwrap_or("")
        ),
        None => "–".into(),
    };
    let seconds =
        |value: Option<f64>| value.map_or_else(|| "–".into(), |value| format!("{value:.1}"));
    for agent in agents {
        let reply = agent
            .reply
            .as_ref()
            .map_or_else(|| "–".into(), |reply| short(&reply.text, 40));
        let ended = agent.exit_at.as_ref().map_or_else(
            || "no".into(),
            |_| agent.exit_reason.clone().unwrap_or("yes".into()),
        );
        let failure = agent
            .failure()
            .map_or_else(String::new, |(side, why)| format!("{side}: {why}"));
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            agent.id,
            cell(&agent.name),
            seconds(agent.logged.server_seconds),
            seconds(agent.logged.ready_seconds),
            cell(&state(&agent.prompt)),
            cell(&state(&agent.question)),
            cell(&reply),
            seconds(agent.reply_seconds()),
            cell(&ended),
            seconds(agent.stop_seconds()),
            match (listed, agent.left.is_some()) {
                (false, _) => "–",
                (true, true) => "yes",
                (true, false) => "no",
            },
            cell(&failure)
        );
    }
    out
}

/// The guard's samples in words: the peaks and lows of the fields each machine's guard logs.
fn machine(guard: &Value) -> String {
    if guard.is_null() {
        return "no guard log".into();
    }
    let mut parts = Vec::new();
    for (side, key, words, unit) in [
        ("max", "cpu", "CPU busy peak", "%"),
        ("max", "level", "memory pressure level peak", ""),
        ("min", "free", "free memory lowest", "%"),
        ("min", "free_mb", "free memory lowest", " MB"),
        ("max", "swap_mb", "swap peak", " MB"),
        ("max", "commit_mb", "commit peak", " MB"),
        ("max", "pagefile_mb", "page file peak", " MB"),
        ("max", "running", "agents running peak", ""),
        ("max", "consoles", "consoles peak", ""),
    ] {
        let Some(value) = guard[side][key].as_f64() else {
            continue;
        };
        // A total's share follows its value, as in "free memory lowest 3200 MB (20%)".
        match guard[side][format!("{key}_pct")].as_f64() {
            Some(share) => parts.push(format!("{words} {value}{unit} ({share}%)")),
            None => parts.push(format!("{words} {value}{unit}")),
        }
    }
    parts.push(format!("{} samples", guard["samples"]));
    if let Some(stop) = guard["stop"].as_str() {
        parts.push(format!("the guard stopped adding agents: {stop}"));
    }
    parts.join(", ")
}
