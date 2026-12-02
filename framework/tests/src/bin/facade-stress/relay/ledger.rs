//! Inboxes and send routes are read on the machines that stamped them (MSG-9, MSG-10, MSG-44).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use facade_base::process::ProcessIdentity;
use facade_base::time::{iso_time, parse_iso_time};
use facade_scenarios::perf::{Recorder, Sample};
use facade_scenarios::serde_json::json;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use super::turns::{Observation, Turn};

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub(super) struct AgentId {
    pub machine: String,
    pub agent: String,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub(super) struct Baton {
    pub id: String,
    pub value: u64,
}

impl Baton {
    pub fn parse(text: &str, tag: &str) -> Option<Self> {
        let mut words = text.trim().split_ascii_whitespace();
        if words.next()? != "Baton" {
            return None;
        }
        let id = words.next()?;
        let suffix = id.strip_prefix(tag)?.strip_prefix('-')?;
        let (serial, direction) = suffix.rsplit_once('-')?;
        if !["f", "r"].contains(&direction)
            || serial.parse::<u64>().is_err()
            || words.next()? != "number"
        {
            return None;
        }
        let value = words.next()?.parse().ok()?;
        words.next().is_none().then(|| Self {
            id: id.into(),
            value,
        })
    }

    pub fn text(&self) -> String {
        format!("Baton {} number {}", self.id, self.value)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Delivery {
    pub number: i64,
    pub sender: AgentId,
    pub recipient: AgentId,
    pub request: Option<String>,
    pub baton: Option<Baton>,
    pub at: String,
    pub confirmed: Option<String>,
    pub status: String,
    pub reason: Option<String>,
    pub withdrawn: bool,
    pub text_written: String,
    pub enter_written: Option<bool>,
    typed: bool,
}

impl Delivery {
    pub fn settled(&self) -> bool {
        self.status != "pending" || self.withdrawn
    }

    pub fn confirmed_baton(&self) -> bool {
        self.baton.is_some() && self.status == "success" && self.typed && !self.withdrawn
    }

    pub fn failed(&self) -> bool {
        self.withdrawn || self.status == "failure"
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct SendRoute {
    pub sender: AgentId,
    pub recipient: AgentId,
    pub request: String,
    pub at: String,
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub(super) struct Batch {
    pub deliveries: Vec<Delivery>,
    pub routes: Vec<SendRoute>,
    pub observations: Vec<Observation>,
    pub subscription_issue: Option<String>,
}

impl Batch {
    pub fn is_empty(&self) -> bool {
        self.deliveries.is_empty()
            && self.routes.is_empty()
            && self.observations.is_empty()
            && self.subscription_issue.is_none()
    }
}

/// The SQLite reader owns no writes. One short read transaction takes each increment and
/// rechecks the unsettled receipts by primary key, including withdrawals whose text was cleared.
pub(super) struct Reader {
    db: Connection,
    pub machine: String,
    number: i64,
    route: i64,
    pending: HashMap<i64, Option<Baton>>,
}

pub(super) struct AgentRoot {
    pub id: String,
    pub profile: String,
}

const COLUMNS: &str = r#"number, "from", from_machine_id, "to", request_id, text, at,
    delivered_at, status, reason, withdrawn, delivered_via, text_written, enter_written"#;

impl Reader {
    pub fn open(test_home: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(
            test_home.join("framework/facade.db"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .context("open the test home's inbox read-only")?;
        db.busy_timeout(Duration::from_millis(500))?;
        let machine = db.query_row("SELECT machine_id FROM machine", [], |row| row.get(0))?;
        let mut reader = Self {
            db,
            machine,
            number: 0,
            route: 0,
            pending: HashMap::new(),
        };
        reader.checkpoint()?;
        Ok(reader)
    }

    pub fn checkpoint(&mut self) -> Result<()> {
        let read = self.db.transaction()?;
        let number = read.query_row("SELECT coalesce(max(number),0) FROM messages", [], |row| {
            row.get(0)
        })?;
        let route = read.query_row(
            "SELECT coalesce(max(rowid),0) FROM send_routes",
            [],
            |row| row.get(0),
        )?;
        read.commit()?;
        self.number = number;
        self.route = route;
        self.pending.clear();
        Ok(())
    }

    pub fn has_active_agents(&self) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM agents WHERE exit_at IS NULL)",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn active_run_ids(&self, run: &str) -> Result<Vec<String>> {
        let mut rows = self
            .db
            .prepare("SELECT agent_id FROM agents WHERE exit_at IS NULL AND name GLOB ?1")?;
        let members = rows.query_map([format!("{run}-*")], |row| row.get(0))?;
        Ok(members.collect::<rusqlite::Result<_>>()?)
    }

    pub fn registered_identity(&self, run: &str, agent: &str) -> Result<ProcessIdentity> {
        let mut find = self.db.prepare_cached(
            "SELECT pid, run_auth_birth, exit_at FROM agents WHERE agent_id = ?1 AND name GLOB ?2",
        )?;
        let pattern = format!("{run}-*");
        let (pid, birth, exit): (u32, Option<String>, Option<String>) = find
            .query_row([agent, pattern.as_str()], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .context("read the relay agent's process record")?;
        anyhow::ensure!(exit.is_none(), "agent exited before the resource baseline");
        let birth = birth
            .filter(|birth| !birth.is_empty())
            .context("no recorded birth for the relay process")?;
        Ok(ProcessIdentity { pid, birth })
    }

    pub fn first_exit(&self, agents: &[AgentRoot]) -> Result<Option<String>> {
        let mut find = self.db.prepare_cached(
            "SELECT coalesce(exit_reason, exit_signal, cast(exit_code AS TEXT), 'ended') FROM agents
             WHERE agent_id = ?1 AND exit_at IS NOT NULL",
        )?;
        for agent in agents {
            let exit: Option<String> = find.query_row([&agent.id], |row| row.get(0)).optional()?;
            if let Some(exit) = exit {
                return Ok(Some(format!("{} {}: {exit}", agent.profile, agent.id)));
            }
        }
        Ok(None)
    }

    pub fn rule(&self, agent: &str) -> Result<String> {
        Ok(self.db.query_row(
            "SELECT coalesce(rule, cli) FROM agents WHERE agent_id = ?1",
            [agent],
            |row| row.get(0),
        )?)
    }

    pub fn native_session(&self, agent: &str) -> Result<(String, String)> {
        self.db.query_row(
            "SELECT coalesce(rule, cli), session FROM agents WHERE agent_id = ?1 AND session IS NOT NULL",
            [agent],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).context("no saved session for this relay agent")
    }

    pub fn receipt(&self, number: i64, tag: &str) -> Result<Delivery> {
        let mut row = self
            .db
            .prepare_cached(&format!("SELECT {COLUMNS} FROM messages WHERE number = ?1"))?;
        Ok(row.query_row([number], |row| read_delivery(row, &self.machine, tag))?)
    }

    pub fn poll(&mut self, tag: &str) -> Result<Batch> {
        let read = self.db.transaction()?;
        let mut last_number = self.number;
        let mut last_route = self.route;
        let mut batch = Batch::default();
        {
            let mut added = read.prepare_cached(&format!(
                "SELECT {COLUMNS} FROM messages WHERE number > ?1 ORDER BY number"
            ))?;
            let mut rows = added.query([self.number])?;
            while let Some(row) = rows.next()? {
                let delivery = read_delivery(row, &self.machine, tag)?;
                last_number = delivery.number;
                batch.deliveries.push(delivery);
            }
        }
        {
            let mut update =
                read.prepare_cached(&format!("SELECT {COLUMNS} FROM messages WHERE number = ?1"))?;
            for (number, baton) in &self.pending {
                let delivery = update
                    .query_row([number], |row| read_delivery(row, &self.machine, tag))
                    .optional()?;
                let Some(mut delivery) = delivery else {
                    anyhow::bail!("unsettled receipt m{number} disappeared from its test inbox");
                };
                if delivery.settled() {
                    delivery.baton = delivery.baton.or_else(|| baton.clone());
                    batch.deliveries.push(delivery);
                }
            }
        }
        {
            let mut added = read.prepare_cached(
                "SELECT rowid, sender, request_id, machine_id, agent_id, at
                 FROM send_routes WHERE rowid > ?1 ORDER BY rowid",
            )?;
            let mut rows = added.query([self.route])?;
            while let Some(row) = rows.next()? {
                last_route = row.get(0)?;
                batch.routes.push(SendRoute {
                    sender: AgentId {
                        machine: self.machine.clone(),
                        agent: row.get(1)?,
                    },
                    request: row.get(2)?,
                    recipient: AgentId {
                        machine: row.get(3)?,
                        agent: row.get(4)?,
                    },
                    at: row.get(5)?,
                });
            }
        }
        read.commit()?;
        self.number = last_number;
        self.route = last_route;
        for row in &batch.deliveries {
            if row.settled() {
                self.pending.remove(&row.number);
            } else {
                self.pending.insert(row.number, row.baton.clone());
            }
        }
        Ok(batch)
    }
}

fn read_delivery(row: &Row<'_>, machine: &str, tag: &str) -> rusqlite::Result<Delivery> {
    let text = row.get_ref(5)?.as_str()?;
    Ok(Delivery {
        number: row.get(0)?,
        sender: AgentId {
            machine: row
                .get::<_, Option<String>>(2)?
                .unwrap_or_else(|| machine.to_owned()),
            agent: row.get(1)?,
        },
        recipient: AgentId {
            machine: machine.to_owned(),
            agent: row.get(3)?,
        },
        request: row.get(4)?,
        at: row.get(6)?,
        confirmed: row.get(7)?,
        status: row.get(8)?,
        reason: row.get(9)?,
        withdrawn: row.get(10)?,
        // The receipt serializes DeliveredVia::TypedIntoInput as "terminal".
        typed: row.get::<_, Option<String>>(11)?.as_deref() == Some("terminal"),
        text_written: row.get(12)?,
        enter_written: row.get(13)?,
        baton: Baton::parse(text, tag),
    })
}

pub(super) struct Ledger {
    roles: HashMap<String, String>,
    ring: HashSet<AgentId>,
    seed_prefix: String,
    pub deliveries: Vec<Delivery>,
    message_index: HashMap<(String, i64), usize>,
    routes: HashMap<(AgentId, String, AgentId), String>,
    pub steps: HashMap<AgentId, usize>,
    confirmed: HashMap<Baton, usize>,
    pub duplicate_candidates: Vec<(usize, usize)>,
    pub subscription_issues: BTreeMap<String, String>,
    turns: HashMap<AgentId, HashMap<Baton, Turn>>,
}

#[derive(Default, Serialize)]
pub(super) struct SplitCoverage {
    eligible: usize,
    split: usize,
    idle: usize,
    waited: usize,
    percent: f64,
}

struct Split {
    ready_at: SystemTime,
    facade_ms: f64,
    wait_ms: Option<f64>,
}

impl Ledger {
    pub fn new(roles: HashMap<String, String>, ring: HashSet<AgentId>, tag: &str) -> Self {
        Self {
            roles,
            ring,
            seed_prefix: format!("{tag}-seed-"),
            deliveries: Vec::new(),
            message_index: HashMap::new(),
            routes: HashMap::new(),
            steps: HashMap::new(),
            confirmed: HashMap::new(),
            duplicate_candidates: Vec::new(),
            subscription_issues: BTreeMap::new(),
            turns: HashMap::new(),
        }
    }

    /// A withdrawal keeps the request and endpoints even if its baton was never sampled.
    pub fn belongs(&self, row: &Delivery) -> bool {
        self.ring.contains(&row.recipient)
            && (self.ring.contains(&row.sender)
                || row
                    .request
                    .as_ref()
                    .is_some_and(|id| id.starts_with(&self.seed_prefix)))
    }

    pub fn ingest(
        &mut self,
        machine: &str,
        batch: Batch,
        mut observe: impl FnMut(&Delivery, bool, usize),
    ) {
        if let Some(issue) = batch.subscription_issue {
            self.subscription_issues
                .insert(self.machine_role(machine).to_owned(), issue);
        }
        for mut observation in batch.observations {
            let agent = AgentId {
                machine: machine.to_owned(),
                agent: observation.agent.clone(),
            };
            if self.ring.contains(&agent)
                && let Some(baton) = observation.baton.take()
            {
                self.turns
                    .entry(agent)
                    .or_default()
                    .entry(baton)
                    .or_default()
                    .observe(observation);
            }
        }
        for route in batch.routes {
            if self.ring.contains(&route.sender) && self.ring.contains(&route.recipient) {
                self.routes
                    .insert((route.sender, route.request, route.recipient), route.at);
            }
        }
        for row in batch.deliveries {
            if !self.belongs(&row) {
                continue;
            }
            let key = (row.recipient.machine.clone(), row.number);
            let fresh = !self.message_index.contains_key(&key);
            let index = *self
                .message_index
                .entry(key)
                .or_insert(self.deliveries.len());
            if !fresh && self.deliveries[index].settled() {
                continue;
            }
            observe(&row, fresh, index);
            if row.confirmed_baton() {
                let baton = row.baton.as_ref().expect("confirmed baton");
                if let Some(previous) = self.confirmed.insert(baton.clone(), index) {
                    self.duplicate_candidates.push((previous, index));
                }
            }
            if fresh {
                if row.baton.is_some() && self.ring.contains(&row.sender) {
                    *self.steps.entry(row.sender.clone()).or_default() += 1;
                }
                self.deliveries.push(row);
            } else {
                self.deliveries[index] = row;
            }
        }
    }

    pub fn role(&self, agent: &AgentId) -> &str {
        self.machine_role(&agent.machine)
    }

    pub fn machine_role(&self, machine: &str) -> &str {
        self.roles.get(machine).map_or("unknown", String::as_str)
    }

    pub fn is_ring_member(&self, agent: &AgentId) -> bool {
        self.ring.contains(agent)
    }

    pub fn observed_ready(&self, agent: &AgentId, baton: &Baton) -> Option<SystemTime> {
        self.turns.get(agent)?.get(baton)?.ready()
    }

    pub fn record(
        &self,
        level: usize,
        recorder: &mut Recorder,
    ) -> Result<BTreeMap<String, SplitCoverage>> {
        type Forward<'a> = HashMap<(&'a AgentId, &'a str, u64), Option<SystemTime>>;
        let mut forwards: Forward<'_> = HashMap::new();
        let mut inboxes: HashMap<&AgentId, Vec<(&Delivery, SystemTime)>> = HashMap::new();
        let mut coverage = BTreeMap::<_, SplitCoverage>::new();
        let mut incomplete_inboxes = HashSet::new();
        for row in &self.deliveries {
            if let Some(baton) = &row.baton {
                if let Some(request) = &row.request
                    && let Some(at) = self.routes.get(&(
                        row.sender.clone(),
                        request.clone(),
                        row.recipient.clone(),
                    ))
                {
                    forwards
                        .entry((&row.sender, &baton.id, baton.value))
                        .and_modify(|entry| *entry = None)
                        .or_insert_with(|| parse_iso_time(at));
                }
                if row.confirmed_baton() {
                    if self.ring.contains(&row.sender) {
                        coverage.entry(self.direction(row)).or_default().eligible += 1;
                    }
                    if let Some(confirmed) = row.confirmed.as_deref().and_then(parse_iso_time) {
                        inboxes
                            .entry(&row.recipient)
                            .or_default()
                            .push((row, confirmed));
                    } else {
                        incomplete_inboxes.insert(&row.recipient);
                    }
                }
            }
        }
        for (recipient, inbox) in &mut inboxes {
            inbox.sort_by_key(|(row, confirmed)| (*confirmed, row.number));
            let mut previous = None;
            for (row, confirmed) in inbox.iter().copied() {
                let baton = row.baton.as_ref().expect("a confirmed baton");
                let before = previous.replace((baton, confirmed));
                if self.ring.contains(&row.sender)
                    && let Some(admitted) = parse_iso_time(&row.at)
                    && let Some(delivery) = millis(admitted, confirmed)
                {
                    self.timing(recorder, level, "delivery", row, delivery, None)?;
                    if !incomplete_inboxes.contains(recipient)
                        && let Some((prior, prior_confirmed)) = before
                        && let Some(split) =
                            self.split(recipient, prior, prior_confirmed, admitted, confirmed)
                    {
                        let counts = coverage.entry(self.direction(row)).or_default();
                        counts.split += 1;
                        let ready = Some(split.ready_at);
                        self.timing(
                            recorder,
                            level,
                            "facade_delivery",
                            row,
                            split.facade_ms,
                            ready,
                        )?;
                        if let Some(wait) = split.wait_ms {
                            counts.waited += 1;
                            self.timing(recorder, level, "waiting_for_agent", row, wait, ready)?;
                        } else {
                            counts.idle += 1;
                            self.timing(
                                recorder,
                                level,
                                "idle_delivery",
                                row,
                                split.facade_ms,
                                ready,
                            )?;
                        }
                    }
                }
                let next = baton
                    .value
                    .checked_add(1)
                    .and_then(|next| forwards.get(&(&row.recipient, baton.id.as_str(), next)))
                    .copied()
                    .flatten();
                if let Some(next) = next.and_then(|time| millis(confirmed, time)) {
                    self.timing(recorder, level, "step", row, next, None)?;
                }
            }
        }
        for counts in coverage.values_mut() {
            counts.percent = 100.0 * counts.split as f64 / counts.eligible as f64;
        }
        Ok(coverage)
    }

    fn split(
        &self,
        recipient: &AgentId,
        prior: &Baton,
        prior_confirmed: SystemTime,
        admitted: SystemTime,
        confirmed: SystemTime,
    ) -> Option<Split> {
        let ready_at = self.observed_ready(recipient, prior)?;
        // A prior submission still pending at admission can also contain Facade queue time.
        // A coalesced ready state that arrived after confirmation cannot split this receipt.
        if prior_confirmed > admitted
            || ready_at <= prior_confirmed
            || ready_at >= confirmed
            || ready_at == admitted
        {
            return None;
        }
        Some(Split {
            ready_at,
            facade_ms: millis(admitted.max(ready_at), confirmed)?,
            wait_ms: millis(admitted, ready_at),
        })
    }

    fn direction(&self, row: &Delivery) -> String {
        let receiver = self.role(&row.recipient);
        let sender = if self.ring.contains(&row.sender) {
            self.role(&row.sender)
        } else {
            "seed"
        };
        format!("{sender}-{receiver}")
    }

    fn timing(
        &self,
        recorder: &mut Recorder,
        level: usize,
        metric: &str,
        row: &Delivery,
        value: f64,
        ready_at: Option<SystemTime>,
    ) -> Result<()> {
        let mut sample = Sample::new(
            "relay",
            &format!("relay.L{level}.{metric}.{}", self.direction(row)),
            1,
            u32::try_from(row.number).unwrap_or(u32::MAX),
        )
        .total(value);
        sample
            .parts
            .insert("receipt".into(), json!(format!("m{}", row.number)));
        sample
            .parts
            .insert("receiver".into(), json!(row.recipient.agent));
        sample.parts.insert("admitted_at".into(), json!(row.at));
        sample
            .parts
            .insert("confirmed_at".into(), json!(row.confirmed));
        if let Some(ready) = ready_at {
            sample
                .parts
                .insert("ready_observed_at".into(), json!(iso_time(ready)));
        }
        recorder.add(&sample)?;
        Ok(())
    }
}

fn millis(begin: SystemTime, end: SystemTime) -> Option<f64> {
    end.duration_since(begin)
        .ok()
        .map(|duration| duration.as_secs_f64() * 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_planned_root_reports_an_exit_missing_identity_or_wrong_scope() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE agents (agent_id TEXT PRIMARY KEY, name TEXT, pid INTEGER,
                 run_auth_birth TEXT, exit_at TEXT);
             INSERT INTO agents VALUES ('a1', 'relay-demo-10-0', 21, 'saved-birth', NULL);
             INSERT INTO agents VALUES ('a2', 'relay-demo-10-1', 22, NULL, '2026-01-01T00:00:00Z');
             INSERT INTO agents VALUES ('a3', 'relay-other-10-0', 23, 'other-birth', NULL);
             INSERT INTO agents VALUES ('a4', 'relay-unrecorded-10-0', 24, NULL, NULL);",
        )?;
        let reader = Reader {
            db,
            machine: "test".into(),
            number: 0,
            route: 0,
            pending: HashMap::new(),
        };
        assert_eq!(
            reader.registered_identity("relay-demo", "a1")?,
            ProcessIdentity {
                pid: 21,
                birth: "saved-birth".into()
            }
        );
        assert_eq!(
            reader
                .registered_identity("relay-demo", "a2")
                .unwrap_err()
                .to_string(),
            "agent exited before the resource baseline"
        );
        assert!(reader.registered_identity("relay-demo", "a3").is_err());
        assert_eq!(
            reader
                .registered_identity("relay-unrecorded", "a4")
                .unwrap_err()
                .to_string(),
            "no recorded birth for the relay process"
        );
        assert_eq!(reader.active_run_ids("relay-demo")?, ["a1"]);
        Ok(())
    }

    #[test]
    fn polls_a_receipt_once_then_retains_its_baton_when_withdrawal_clears_the_text() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            r#"CREATE TABLE messages (number INTEGER PRIMARY KEY, "from", from_machine_id, "to",
                request_id, text, at, delivered_at, status, reason, withdrawn, delivered_via,
                text_written, enter_written);
                CREATE TABLE send_routes (sender, request_id, machine_id, agent_id, at);"#,
        )?;
        let mut reader = Reader {
            db,
            machine: "receiver".into(),
            number: 0,
            route: 0,
            pending: HashMap::new(),
        };
        reader.db.execute_batch(
            "INSERT INTO messages VALUES (1, 'a1', 'sender', 'a2', 'first',
                'Baton demo-1-f number 4', '2026-01-01T12:00:00.000Z',
                '2026-01-01T12:00:00.009Z', 'success', NULL, 0, 'terminal', 'all', 1);
            INSERT INTO messages VALUES (2, 'a1', 'sender', 'a2', 'second',
                'Baton demo-2-r number 7', '2026-01-01T12:00:01.000Z',
                NULL, 'pending', NULL, 0, NULL, 'none', NULL);",
        )?;
        let batch = reader.poll("demo")?;
        assert!(batch.deliveries[0].confirmed_baton());
        assert!(!batch.deliveries[1].settled());
        assert!(reader.poll("demo")?.deliveries.is_empty());
        reader.db.execute_batch(
            "UPDATE messages SET status = 'failure', reason = 'submission_unconfirmed',
             withdrawn = 1, text = '' WHERE number = 2;",
        )?;
        let batch = reader.poll("demo")?;
        let [row] = batch.deliveries.as_slice() else {
            panic!("expected one updated receipt: {batch:?}");
        };
        assert!(row.failed());
        assert_eq!(row.baton.as_ref().unwrap().value, 7);
        assert!(reader.poll("demo")?.deliveries.is_empty());
        Ok(())
    }

    #[test]
    fn joins_a_step_on_the_actor_clock_even_when_peer_clocks_are_days_apart() -> Result<()> {
        let agent = |machine: &str| AgentId {
            machine: machine.into(),
            agent: "a1".into(),
        };
        let left = agent("left");
        let right = agent("right");
        let receipt =
            |sender: &AgentId, recipient: &AgentId, value, at: &str, confirmed: &str| Delivery {
                number: 1,
                sender: sender.clone(),
                recipient: recipient.clone(),
                request: Some(format!("request-{value}")),
                baton: Some(Baton {
                    id: "demo-1-f".into(),
                    value,
                }),
                at: at.into(),
                confirmed: Some(confirmed.into()),
                status: "success".into(),
                reason: None,
                withdrawn: false,
                text_written: "all".into(),
                enter_written: Some(true),
                typed: true,
            };
        let into_right = receipt(
            &left,
            &right,
            7,
            "2026-01-01T00:00:00.000Z",
            "2026-01-01T00:00:00.009Z",
        );
        let into_left = receipt(
            &right,
            &left,
            8,
            "2026-01-17T00:00:00.000Z",
            "2026-01-17T00:00:00.017Z",
        );
        let route = SendRoute {
            sender: right.clone(),
            recipient: left.clone(),
            request: "request-8".into(),
            at: "2026-01-01T00:00:00.058Z".into(),
        };
        let roles = ["left", "right"]
            .into_iter()
            .map(|name| (name.into(), name.into()))
            .collect();
        let mut ledger = Ledger::new(roles, HashSet::from([left, right]), "demo");
        ledger.ingest(
            "right",
            Batch {
                deliveries: vec![into_right, into_left],
                routes: vec![route],
                ..Batch::default()
            },
            |_, _, _| {},
        );
        assert_eq!(ledger.deliveries.len(), 2);
        let temp = facade_scenarios::TestHome::new("relay-clock");
        let folder = temp.folder().join("samples");
        let mut record = Recorder::create(&folder, json!({}))?;
        ledger.record(2, &mut record)?;
        let samples = facade_scenarios::perf::read_samples(&folder.join("samples.jsonl"))?;
        let step = samples
            .iter()
            .find(|sample| sample.cell == "relay.L2.step.left-right")
            .unwrap();
        assert_eq!(step.t_ms, 49.0);
        Ok(())
    }

    #[test]
    fn a_send_during_a_turn_does_not_make_the_next_receipt_an_idle_delivery() -> Result<()> {
        use facade_base::model::agent::AgentState;

        let agent = |id: &str| AgentId {
            machine: "test".into(),
            agent: id.into(),
        };
        let a = agent("a1");
        let b = agent("a2");
        let at = |ms| format!("2026-01-01T00:00:00.{ms:03}Z");
        let prior = Baton {
            id: "demo-1-f".into(),
            value: 6,
        };
        let receipt =
            |number, sender: &AgentId, recipient: &AgentId, baton, admit, confirm| Delivery {
                number,
                sender: sender.clone(),
                recipient: recipient.clone(),
                baton: Some(baton),
                request: Some(format!("request-{number}")),
                at: at(admit),
                confirmed: Some(at(confirm)),
                status: "success".into(),
                reason: None,
                withdrawn: false,
                text_written: "all".into(),
                enter_written: Some(true),
                typed: true,
            };
        let observation = |state, ms| Observation {
            agent: b.agent.clone(),
            state,
            at: at(ms),
            submission_at: Some(at(9)),
            baton: Some(prior.clone()),
        };
        let mut ledger = Ledger::new(
            HashMap::from([("test".into(), "test".into())]),
            HashSet::from([a.clone(), b.clone()]),
            "demo",
        );
        ledger.ingest(
            "test",
            Batch {
                deliveries: vec![
                    receipt(1, &a, &b, prior.clone(), 0, 9),
                    receipt(
                        2,
                        &b,
                        &a,
                        Baton {
                            value: 7,
                            ..prior.clone()
                        },
                        27,
                        35,
                    ),
                    receipt(
                        3,
                        &a,
                        &b,
                        Baton {
                            id: "demo-2-f".into(),
                            value: 2,
                        },
                        30,
                        90,
                    ),
                ],
                routes: vec![SendRoute {
                    sender: b.clone(),
                    recipient: a,
                    request: "request-2".into(),
                    at: at(25),
                }],
                observations: vec![
                    observation(AgentState::Working, 15),
                    observation(AgentState::JustDone, 80),
                ],
                subscription_issue: None,
            },
            |_, _, _| {},
        );
        let temp = facade_scenarios::TestHome::new("relay-busy-tail");
        let folder = temp.folder().join("samples");
        let mut recorder = Recorder::create(&folder, json!({}))?;
        let coverage = ledger.record(2, &mut recorder)?;
        let covered = &coverage["test-test"];
        assert_eq!(
            (
                covered.eligible,
                covered.split,
                covered.idle,
                covered.waited
            ),
            (3, 1, 0, 1)
        );
        let samples = facade_scenarios::perf::read_samples(&folder.join("samples.jsonl"))?;
        assert!(
            samples
                .iter()
                .all(|sample| !sample.cell.contains("idle_delivery"))
        );
        let duration = |metric| {
            samples
                .iter()
                .find(|s| s.cell == format!("relay.L2.{metric}.test-test"))
                .unwrap()
                .t_ms
        };
        assert_eq!(duration("step"), 16.0);
        assert_eq!(duration("waiting_for_agent"), 50.0);
        assert_eq!(duration("facade_delivery"), 10.0);
        Ok(())
    }
}
