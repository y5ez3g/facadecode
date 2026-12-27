//! The flower suite's evidence (FW-253). Each send a seat makes is matched by message ID between
//! the receiving daemon's `sent m…` log line and its store receipt (MCP-11, MSG-9, MSG-10), and
//! the recipient CLI's own session shows how many times the receipt's header reached it (MSG-11).
//! The home's processes are sampled together and each is watched by PID and birth until it ends.
//! The reports are written here too.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};
use facade_base::process::ProcessIdentity;
use facade_base::time::{iso_now, parse_iso_time};
use facade_base::unix_process::{Observed, ProcessObservation};
use facade_scenarios::perf::{self, ProcessRoots, ProcessSampler, service_identity};
use facade_scenarios::serde_json::{self, Map, Value, json};
use serde::Serialize;

use super::audit::{NativeSession, Receipts};
use super::ledger::{AgentId, Reader};
use super::turns::Timestamp;

#[path = "flower_site_evidence.rs"]
pub(crate) mod sites;

#[cfg(windows)]
#[path = "flower_evidence/windows.rs"]
mod windows;

/// Ends only the observed process (ENG-25), using its platform's identity check.
fn force(watch: &ProcessObservation) -> std::io::Result<bool> {
    #[cfg(unix)]
    return watch.signal(nix::sys::signal::Signal::SIGKILL);
    #[cfg(windows)]
    windows::force(watch)
}

/// `events.jsonl`: each observation as it is made, one JSON object a line, with its kind in
/// `event` and its level's seat count in `level`.
#[derive(Clone)]
pub(super) struct Events(Arc<Mutex<File>>);

impl Events {
    pub fn create(path: &Path) -> Result<Self> {
        Ok(Self(Arc::new(Mutex::new(File::create(path)?))))
    }

    pub fn write(&self, event: &str, level: usize, row: Value) -> Result<()> {
        let mut object = match row {
            Value::Object(object) => object,
            other => Map::from_iter([("value".to_owned(), other)]),
        };
        object.insert("event".into(), json!(event));
        object.insert("level".into(), json!(level));
        let mut line = serde_json::to_vec(&object)?;
        line.push(b'\n');
        self.0.lock().expect("the event log").write_all(&line)?;
        Ok(())
    }
}

/// One agent of a level, as it was started. Its address, which holds the machine's name, and its
/// folder stay out of the reports.
#[derive(Serialize)]
pub(super) struct Seat {
    pub key: String,
    pub cli: &'static str,
    pub machine: String,
    pub id: String,
    #[serde(skip)]
    pub address: String,
    pub pid: Option<u32>,
    pub ready_seconds: Option<f64>,
    /// When its CLI's process started, by its agent's `started_at`.
    pub started_at: Option<String>,
    /// When the poll saw it ready.
    pub ready_at: Option<String>,
    /// The seat's `HOME`, which holds its CLI's configuration and sessions.
    #[serde(skip)]
    pub stage: PathBuf,
}

impl Seat {
    pub fn new(key: String, cli: &'static str, stage: PathBuf) -> Self {
        Self {
            key,
            cli,
            machine: String::new(),
            id: String::new(),
            address: String::new(),
            pid: None,
            ready_seconds: None,
            started_at: None,
            ready_at: None,
            stage,
        }
    }

    pub fn agent(&self) -> AgentId {
        AgentId {
            machine: self.machine.clone(),
            agent: self.id.clone(),
        }
    }
}

/// A daemon log line `#<from> sent m<n> to #<to>[, request <id>]`, written when the message was
/// saved in the recipient's inbox.
#[derive(Debug, Eq, PartialEq, Serialize, serde::Deserialize)]
struct Admission {
    number: i64,
    from: String,
    to: String,
    request_id: Option<String>,
    at: String,
    daemon_pid: u32,
}

impl Admission {
    fn parse(line: &str) -> Option<Self> {
        let (at, rest) = line.split_once(" daemon[")?;
        let (pid, rest) = rest.split_once("] info: #")?;
        let (message, request_id) = rest
            .split_once(", request ")
            .map_or((rest, None), |(message, id)| (message, Some(id.to_owned())));
        let (from, rest) = message.split_once(" sent m")?;
        let (number, to) = rest.split_once(" to #")?;
        Some(Self {
            number: number.parse().ok()?,
            from: from.to_owned(),
            to: to.to_owned(),
            request_id,
            at: at.to_owned(),
            daemon_pid: pid.parse().ok()?,
        })
    }
}

#[derive(Serialize, serde::Deserialize)]
struct Receipt {
    number: i64,
    from: String,
    from_machine_id: Option<String>,
    to: String,
    request_id: Option<String>,
    at: String,
    delivered_at: Option<String>,
    status: String,
    delivered_via: Option<String>,
    withdrawn: bool,
    reason: Option<String>,
    text_written: String,
    enter_written: Option<bool>,
    flower: Option<usize>,
}

impl Receipt {
    fn terminal(&self) -> bool {
        self.status == "success"
            && self.delivered_via.as_deref() == Some("terminal")
            && !self.withdrawn
            && self.delivered_at.is_some()
    }

    fn lost(&self) -> bool {
        !self.terminal()
            && (self.withdrawn || (self.status == "failure" && self.enter_written == Some(false)))
    }
}

/// The flower a message carries: its text is exactly `FLOWER <run> <n>` with n from 1 to the
/// number of flowers.
fn flower_number(text: &str, run: &str, flowers: usize) -> Option<usize> {
    let mut words = text.split(' ');
    if words.next()? != "FLOWER" || words.next()? != run {
        return None;
    }
    let number: usize = words.next()?.parse().ok()?;
    (number > 0 && number <= flowers && words.next().is_none()).then_some(number)
}

fn read_receipts(reader: &Reader, run: &str, flowers: usize) -> Result<BTreeMap<i64, Receipt>> {
    let mut statement = reader.connection().prepare(
        r#"SELECT number, "from", from_machine_id, "to", request_id, at, delivered_at, status,
                  delivered_via, withdrawn, reason, text_written, enter_written, text
           FROM messages ORDER BY number"#,
    )?;
    let mut rows = statement.query([])?;
    let mut receipts = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let receipt = Receipt {
            number: row.get(0)?,
            from: row.get(1)?,
            from_machine_id: row.get(2)?,
            to: row.get(3)?,
            request_id: row.get(4)?,
            at: row.get(5)?,
            delivered_at: row.get(6)?,
            status: row.get(7)?,
            delivered_via: row.get(8)?,
            withdrawn: row.get(9)?,
            reason: row.get(10)?,
            text_written: row.get(11)?,
            enter_written: row.get(12)?,
            flower: flower_number(row.get_ref(13)?.as_str()?, run, flowers),
        };
        receipts.insert(receipt.number, receipt);
    }
    Ok(receipts)
}

/// The first message an agent sent since `since`: its sender and its text.
pub(super) fn first_send(reader: &Reader, since: &str) -> Result<Option<(String, String)>> {
    let mut statement = reader.connection().prepare(
        r#"SELECT "from", text FROM messages
           WHERE at >= ?1 AND "from" NOT IN ('command_line', 'human') ORDER BY number LIMIT 1"#,
    )?;
    let mut rows = statement.query([since])?;
    Ok(match rows.next()? {
        Some(row) => Some((
            row.get(0)?,
            row.get::<_, Option<String>>(1)?.unwrap_or_default(),
        )),
        None => None,
    })
}

/// Whether a message saved since `since` still waits for delivery.
pub(super) fn pending(reader: &Reader, since: &str) -> Result<bool> {
    Ok(reader.connection().query_row(
        "SELECT EXISTS(SELECT 1 FROM messages WHERE status = 'pending' AND at >= ?1)",
        [since],
        |row| row.get(0),
    )?)
}

#[derive(Default, Serialize)]
struct DeliveryTotals {
    admitted: usize,
    confirmed: usize,
    lost: usize,
    unconfirmed: usize,
    missing_store_receipt: usize,
    missing_admission_log: usize,
    mismatched_admission: usize,
    duplicate_admissions: usize,
    duplicate_native_deliveries: usize,
    misdelivered: usize,
    native_expected: usize,
    native_checked: usize,
    native_not_seen: usize,
    native_outside_inputs: usize,
    native_unknown: usize,
    native_pending_inbox: usize,
    invalid_latency: usize,
}

#[derive(Serialize, serde::Deserialize)]
struct Native {
    receipts: Option<Receipts>,
    error: Option<String>,
}

/// Each seat's own session: where it holds the receipts saved since `since`, its own and any
/// other's.
fn audit_native(
    reader: &Reader,
    seats: &[Seat],
    receipts: &BTreeMap<i64, Receipt>,
    since: &str,
) -> BTreeMap<String, Native> {
    let numbers: HashSet<_> = receipts
        .values()
        .filter(|row| row.at.as_str() >= since)
        .map(|row| row.number)
        .collect();
    seats
        .iter()
        .map(|seat| {
            let result = NativeSession::in_stage(&seat.stage, reader, &seat.id)
                .and_then(|session| session.receipts(&numbers));
            let audit = match result {
                Ok(receipts) => Native {
                    receipts: Some(receipts),
                    error: None,
                },
                Err(error) => Native {
                    receipts: None,
                    error: Some(format!("{error:#}")),
                },
            };
            (seat.id.clone(), audit)
        })
        .collect()
}

#[derive(Default, Serialize)]
struct NativeCoverage {
    expected: usize,
    checked: usize,
    seen: usize,
    outside_inputs: usize,
    unknown: usize,
    duplicate_native_deliveries: usize,
}

fn source_matches(log: &Admission, receipt: &Receipt) -> bool {
    log.from == receipt.from && log.to == receipt.to && log.request_id == receipt.request_id
}

/// From the save in the recipient's inbox to the confirmed terminal submission, both on the
/// recipient daemon's clock.
fn handoff_ms(receipt: &Receipt) -> Option<f64> {
    let start = Timestamp::parse(&receipt.at)?;
    let end = Timestamp::parse(receipt.delivered_at.as_deref()?)?;
    (end >= start).then(|| end.midpoint_ms_since(start))
}

/// How one model call through the gateway ended, for the seat that made it.
pub(super) struct CallEnd {
    pub seat: String,
    pub finished_at: String,
    /// `complete`, or the outcome with the provider's end reason, such as
    /// `incomplete (max_output_tokens)`.
    pub label: String,
}

/// A flower confirmed at a seat less than this before the load ends is still on its way.
const IN_TRANSIT: Duration = Duration::from_secs(30);

/// Below this share of the load's flower time, too few flowers moved for a conclusion.
pub(super) const MOVING_LINE: f64 = 0.8;

/// One confirmed delivery of a flower to a seat during the load.
struct Pass {
    flower: usize,
    number: i64,
    to: String,
    delivered: SystemTime,
    delivered_at: String,
}

/// The passes their seat never sent on, confirmed more than `IN_TRANSIT` before the load ended,
/// and the share of the load's flower time the flowers kept moving. A flower stops at its last
/// pass when that pass is one of them.
fn stops<'a>(
    passes: &'a [Pass],
    sends: &BTreeMap<(&str, usize), Vec<&str>>,
    flowers: usize,
    since: SystemTime,
    until: SystemTime,
) -> (Vec<&'a Pass>, f64) {
    let open = until.checked_sub(IN_TRANSIT).unwrap_or(since);
    let stopped: Vec<&Pass> = passes
        .iter()
        .filter(|pass| pass.delivered < open)
        .filter(|pass| {
            !sends
                .get(&(pass.to.as_str(), pass.flower))
                .is_some_and(|sent| sent.iter().any(|at| *at > pass.delivered_at.as_str()))
        })
        .collect();
    let load = until
        .duration_since(since)
        .unwrap_or_default()
        .as_secs_f64();
    if flowers == 0 || load <= 0.0 {
        return (stopped, f64::NAN);
    }
    let mut moving = 0.0;
    for flower in 1..=flowers {
        let last = passes
            .iter()
            .filter(|pass| pass.flower == flower)
            .max_by_key(|pass| pass.delivered);
        moving += match last {
            None => 0.0,
            Some(last) if stopped.iter().any(|pass| std::ptr::eq(*pass, last)) => {
                let ran = last.delivered.duration_since(since).unwrap_or_default();
                ran.as_secs_f64().min(load)
            }
            Some(_) => load,
        };
    }
    (stopped, moving / (flowers as f64 * load))
}

/// `<at> daemon[<pid>] warn: #a8 is in Error. Its CLI keeps running`, or `… #a8 reported an
/// error: <its words>. Its CLI keeps running`: the agent, and when its CLI went into Error.
fn cli_error(line: &str) -> Option<(String, String)> {
    let (at, rest) = line.split_once(" daemon[")?;
    let (_, rest) = rest.split_once("] warn: #")?;
    let (agent, _) = rest.split_once(' ')?;
    line.ends_with(". Its CLI keeps running")
        .then(|| (agent.to_owned(), at.to_owned()))
}

/// What the daemon said of the agent in a [`cli_error`] line, such as `is in Error because its
/// Facade tools did not connect within 30 seconds of its start`.
fn cli_error_words(line: &str) -> Option<&str> {
    let (_, rest) = line.split_once("] warn: #")?;
    let (_, words) = rest.split_once(' ')?;
    words.strip_suffix(". Its CLI keeps running")
}

/// A seat that went into Error before it was ready: the time and words of the first such line.
pub(super) struct StartError<'a> {
    pub seat: &'a Seat,
    pub at: String,
    pub words: String,
}

/// The seats that went into Error before the poll saw them ready, by the daemon log, in the order
/// of their first such line; a seat that never got ready counts with its first error.
pub(super) fn start_errors<'a>(home: &Path, seats: &'a [Seat]) -> Result<Vec<StartError<'a>>> {
    let log = home.join("framework/logs/daemon.log");
    let mut lines = Vec::new();
    for line in BufReader::new(File::open(&log).context("read the daemon log")?).lines() {
        lines.push(line?);
    }
    Ok(errors_before_ready(&lines, seats))
}

/// [`start_errors`] from the daemon log's lines.
fn errors_before_ready<'a>(lines: &[String], seats: &'a [Seat]) -> Vec<StartError<'a>> {
    let by_id: HashMap<&str, &Seat> = seats
        .iter()
        .filter(|seat| !seat.id.is_empty())
        .map(|seat| (seat.id.as_str(), seat))
        .collect();
    let mut errors: Vec<StartError> = Vec::new();
    for line in lines {
        let Some((agent, at)) = cli_error(line) else {
            continue;
        };
        let Some(&seat) = by_id.get(agent.as_str()) else {
            continue;
        };
        let before = seat
            .ready_at
            .as_deref()
            .is_none_or(|ready| stamp(&at) < stamp(ready));
        if before && !errors.iter().any(|error| std::ptr::eq(error.seat, seat)) {
            let words = cli_error_words(line).unwrap_or_default().to_owned();
            errors.push(StartError { seat, at, words });
        }
    }
    errors
}

/// The first 23 characters of an ISO time, to the millisecond, which order as the times do
/// whichever way the zone is written.
fn stamp(at: &str) -> &str {
    at.get(..23).unwrap_or(at)
}

/// The load of a level: its run, its flowers, and the wall-clock times the load began and ended.
#[derive(Serialize, serde::Deserialize)]
pub(super) struct Window {
    pub run: String,
    pub flowers: usize,
    pub since: String,
    pub until: String,
    pub seconds: f64,
}

/// Matches every message of the level by number and writes one `delivery` event for each. Facade's
/// counts cover every message of the load, the flowers put in from the command line included;
/// what the models chose to send is counted apart.
pub(super) fn deliveries(
    home: &Path,
    reader: &Reader,
    seats: &[Seat],
    window: &Window,
    calls: &[CallEnd],
    events: &Events,
    level: usize,
) -> Result<Value> {
    let ids: HashSet<_> = seats.iter().map(|seat| seat.id.as_str()).collect();
    let receipts = read_receipts(reader, &window.run, window.flowers)?;
    let native = audit_native(reader, seats, &receipts, &window.since);
    let mut admissions = BTreeMap::<i64, Vec<Admission>>::new();
    let mut cli_errors = BTreeMap::<String, Vec<String>>::new();
    let log = home.join("framework/logs/daemon.log");
    for line in BufReader::new(File::open(&log).context("read the daemon log")?).lines() {
        let line = line?;
        if let Some(admission) = Admission::parse(&line) {
            admissions
                .entry(admission.number)
                .or_default()
                .push(admission);
        } else if let Some((agent, at)) = cli_error(&line) {
            cli_errors.entry(agent).or_default().push(at);
        }
    }
    let mut totals = DeliveryTotals::default();
    let mut drain_totals = DeliveryTotals::default();
    let mut native_coverage = BTreeMap::<&str, NativeCoverage>::new();
    let mut drain_coverage = BTreeMap::<&str, NativeCoverage>::new();
    let mut latency = Vec::new();
    let mut per_minute = vec![0usize; (window.seconds / 60.0).ceil().max(1.0) as usize];
    let mut seeds = 0;
    let mut seeds_confirmed = 0;
    let mut late_passes = 0;
    let mut model_non_flower = 0;
    let mut model_self_send = 0;
    let mut model_invented = 0;
    let mut received = HashSet::<(&str, usize)>::new();
    let mut flowers_seen = HashSet::new();
    let mut passes = Vec::new();
    let mut sends = BTreeMap::<(&str, usize), Vec<&str>>::new();
    let numbers: BTreeSet<_> = receipts.keys().chain(admissions.keys()).copied().collect();
    for number in numbers {
        let receipt = receipts.get(&number);
        let logs = admissions.get(&number).map_or(&[][..], Vec::as_slice);
        let Some((sender, recipient, at)) = receipt
            .map(|r| (r.from.as_str(), r.to.as_str(), r.at.as_str()))
            .or_else(|| {
                logs.first()
                    .map(|l| (l.from.as_str(), l.to.as_str(), l.at.as_str()))
            })
        else {
            continue;
        };
        if at < window.since.as_str() || !ids.contains(recipient) {
            continue;
        }
        let in_window = at < window.until.as_str();
        let admitted = !logs.is_empty();
        let from_seat =
            ids.contains(sender) && receipt.and_then(|r| r.from_machine_id.as_deref()).is_none();
        // The store keeps a send from the command line as `human` or `command_line`.
        let seed = matches!(sender, "human" | "command_line");
        if !from_seat && !seed {
            continue;
        }
        let same_admission = receipt.is_some_and(|r| logs.iter().all(|l| source_matches(l, r)));
        let terminal = receipt.is_some_and(Receipt::terminal);
        let found = native
            .get(recipient)
            .and_then(|audit| audit.receipts.as_ref());
        let native_count = found.map(|found| found.inputs.get(&number).copied().unwrap_or(0));
        let outside = terminal && found.is_some_and(|found| found.outside_inputs.contains(&number));
        let flower = receipt.and_then(|r| r.flower);
        if let (Some(receipt), Some(flower)) = (receipt, flower) {
            if from_seat {
                sends
                    .entry((receipt.from.as_str(), flower))
                    .or_default()
                    .push(receipt.at.as_str());
            }
            if in_window
                && terminal
                && let Some(delivered_at) = receipt.delivered_at.as_deref()
                && let Some(delivered) = parse_iso_time(delivered_at)
            {
                passes.push(Pass {
                    flower,
                    number,
                    to: recipient.to_owned(),
                    delivered,
                    delivered_at: delivered_at.to_owned(),
                });
            }
        }
        let timing = receipt
            .filter(|_| terminal && same_admission && admitted)
            .and_then(handoff_ms);
        // A seat that sends a flower no message brought it made it up. A message whose delivery
        // failed still counts as brought, so a delivery problem is never put on the model.
        // Messages come in the order they were saved, so a flower is brought before it is passed
        // on.
        if let Some(flower) = flower {
            if from_seat && in_window && !received.contains(&(sender, flower)) {
                model_invented += 1;
            }
            received.insert((recipient, flower));
        }
        if seed && flower.is_some() {
            seeds += 1;
            seeds_confirmed += usize::from(terminal);
        }
        if from_seat || (seed && flower.is_some()) {
            let (totals, native_coverage) = if in_window {
                (&mut totals, &mut native_coverage)
            } else {
                (&mut drain_totals, &mut drain_coverage)
            };
            totals.native_pending_inbox += usize::from(
                terminal && found.is_some_and(|f| f.pending_inputs.contains_key(&number)),
            );
            totals.admitted += usize::from(admitted);
            totals.missing_admission_log += usize::from(!admitted);
            totals.missing_store_receipt += usize::from(receipt.is_none());
            totals.mismatched_admission +=
                usize::from(admitted && receipt.is_some() && !same_admission);
            totals.duplicate_admissions += logs.len().saturating_sub(1);
            if admitted && same_admission {
                totals.confirmed += usize::from(terminal);
                totals.lost += usize::from(receipt.is_some_and(Receipt::lost));
                totals.unconfirmed += usize::from(receipt.is_some_and(|r| !terminal && !r.lost()));
                totals.invalid_latency += usize::from(terminal && timing.is_none());
            }
            let coverage = native_coverage.entry(recipient).or_default();
            coverage.expected += usize::from(terminal);
            totals.native_expected += usize::from(terminal);
            if let Some(count) = native_count {
                coverage.checked += usize::from(terminal);
                coverage.seen += usize::from(terminal && count > 0);
                totals.native_checked += usize::from(terminal);
                totals.native_not_seen += usize::from(terminal && count == 0);
                coverage.outside_inputs += usize::from(outside);
                totals.native_outside_inputs += usize::from(outside);
                let extra = count.saturating_sub(1);
                coverage.duplicate_native_deliveries += extra;
                totals.duplicate_native_deliveries += extra;
            } else if terminal {
                coverage.unknown += 1;
                totals.native_unknown += 1;
            }
            if from_seat && in_window {
                if flower.is_none() && receipt.is_some_and(|r| !r.withdrawn) {
                    model_non_flower += 1;
                }
                model_self_send += usize::from(sender == recipient);
            }
        }
        if from_seat && let (Some(flower), Some(ms)) = (flower, timing) {
            // A pass counts in the minute its submission was confirmed. Passes confirmed after
            // the load ended are counted apart.
            let delivered = receipt.and_then(|row| row.delivered_at.as_deref());
            if in_window {
                latency.push(ms);
                flowers_seen.insert(flower);
            }
            if let Some(confirmed) = delivered.filter(|stamp| *stamp < window.until.as_str())
                && let Some(start) = parse_iso_time(&window.since)
                && let Some(at) = parse_iso_time(confirmed)
                && let Ok(since) = at.duration_since(start)
                && let Some(bucket) = per_minute.get_mut((since.as_secs() / 60) as usize)
            {
                *bucket += 1;
            } else {
                late_passes += 1;
            }
        }
        events.write(
            "delivery",
            level,
            json!({
                "machine_id": reader.machine, "number": number, "admissions": logs,
                "receipt": receipt, "phase": if in_window { "load" } else { "drain" },
                "terminal_confirmed": terminal, "native_appearances": native_count,
                "handoff_ms": timing,
                "native_pending_inbox": found.and_then(|f| f.pending_inputs.get(&number)),
            }),
        )?;
    }
    latency.sort_by(f64::total_cmp);
    // A header in a seat's inputs for a message sent to another agent: delivered to the wrong one.
    let mut misdelivered = Vec::new();
    for seat in seats {
        let found = native
            .get(&seat.id)
            .and_then(|audit| audit.receipts.as_ref());
        for number in found.into_iter().flat_map(|found| found.inputs.keys()) {
            if let Some(receipt) = receipts.get(number)
                && receipt.to != seat.id
            {
                if receipt.at < window.until {
                    totals.misdelivered += 1;
                } else {
                    drain_totals.misdelivered += 1;
                }
                misdelivered.push(json!({"number": number, "to": receipt.to, "seen_by": seat.key}));
            }
        }
    }
    let (stopped, moving_share) =
        match (parse_iso_time(&window.since), parse_iso_time(&window.until)) {
            (Some(since), Some(until)) => stops(&passes, &sends, window.flowers, since, until),
            _ => (Vec::new(), f64::NAN),
        };
    // Each stop with what the model layer showed after it: the seat's next call that did not end
    // cleanly, and the daemon's Error line for its CLI.
    let stopped: Vec<_> = stopped
        .iter()
        .map(|pass| {
            let seat = seats.iter().find(|seat| seat.id == pass.to);
            let after = stamp(&pass.delivered_at);
            let model_end = seat.and_then(|seat| {
                calls
                    .iter()
                    .filter(|call| call.seat == seat.key && stamp(&call.finished_at) > after)
                    .find(|call| call.label != "complete")
                    .map(|call| call.label.as_str())
            });
            let cli_error_at = cli_errors
                .get(&pass.to)
                .and_then(|ats| ats.iter().find(|at| stamp(at) > after));
            // A message missing from the seat's session never reached its model: Facade's stop.
            let in_session = native
                .get(&pass.to)
                .and_then(|audit| audit.receipts.as_ref())
                .map(|found| found.inputs.get(&pass.number).copied().unwrap_or(0));
            json!({
                "seat": seat.map(|seat| &seat.key), "cli": seat.map(|seat| seat.cli),
                "flower": pass.flower, "number": pass.number, "delivered_at": pass.delivered_at,
                "in_session": in_session, "model_end": model_end, "cli_error_at": cli_error_at,
            })
        })
        .collect();
    let mut errors_by_cli = BTreeMap::<&str, usize>::new();
    for seat in seats {
        let errors = cli_errors.get(&seat.id).map_or(0, Vec::len);
        if errors > 0 {
            *errors_by_cli.entry(seat.cli).or_default() += errors;
        }
    }
    let passes: usize = per_minute.iter().sum();
    let mut records = BTreeMap::<&str, [BTreeMap<String, usize>; 2]>::new();
    let by_seat: BTreeMap<_, _> = seats
        .iter()
        .map(|seat| {
            let counts = native_coverage.remove(seat.id.as_str()).unwrap_or_default();
            let audit = native.get(&seat.id);
            let error = audit.and_then(|audit| audit.error.clone());
            let found = audit.and_then(|audit| audit.receipts.as_ref());
            if let Some(found) = found {
                let [inputs, other] = records.entry(seat.cli).or_default();
                for (kind, count) in &found.input_records {
                    *inputs.entry(kind.clone()).or_default() += count;
                }
                for (kind, count) in &found.other_records {
                    *other.entry(kind.clone()).or_default() += count;
                }
            }
            (
                seat.key.as_str(),
                json!({
                    "cli": seat.cli, "counts": counts, "drain_counts": drain_coverage.remove(seat.id.as_str()).unwrap_or_default(), "error": error,
                    "pending_inbox": found.map(|found| &found.pending_inputs),
                    "input_records": found.map(|found| &found.input_records),
                    "other_records": found.map(|found| &found.other_records),
                }),
            )
        })
        .collect();
    let records: BTreeMap<_, _> = records
        .into_iter()
        .map(|(cli, [inputs, other])| (cli, json!({"inputs": inputs, "other": other})))
        .collect();
    Ok(json!({
        "facade": totals,
        "drain_facade": drain_totals,
        "native_by_seat": by_seat,
        "native_records_by_cli": records,
        "misdelivered": misdelivered,
        "stopped": stopped,
        "moving_share": moving_share,
        "cli_errors_by_cli": errors_by_cli,
        "seeds": seeds,
        "seeds_confirmed": seeds_confirmed,
        "handoff_ms": {
            "count": latency.len(), "p50": perf::nearest_rank(&latency, 0.50),
            "p95": perf::nearest_rank(&latency, 0.95), "max": latency.last(),
        },
        "passes": passes,
        "passes_by_minute": per_minute,
        "passes_confirmed_after_load": late_passes,
        "passes_per_minute": (window.seconds > 0.0).then(|| passes as f64 * 60.0 / window.seconds),
        "model": {
            "non_flower_sends": model_non_flower,
            "self_sends": model_self_send,
            "made_up_sends": model_invented,
            "flowers_passed": flowers_seen.len(),
        },
    }))
}

#[derive(Serialize)]
struct ProcessExit {
    pid: u32,
    birth: String,
    role: String,
    root_pid: Option<u32>,
    first_seen_at: String,
    exit_observed_at: Option<String>,
    exit_seconds: Option<f64>,
    forced: bool,
    #[serde(skip)]
    watch: Option<ProcessObservation>,
}

impl ProcessExit {
    fn service(&self) -> bool {
        matches!(self.role.as_str(), "daemon" | "keeper")
    }
}

/// Ordered diagnostics from this tool's cleanup, without repeated polling errors.
#[derive(Debug, Default)]
struct CleanupErrors(Vec<String>);

impl CleanupErrors {
    fn record(&mut self, error: String) {
        if !self.0.contains(&error) {
            self.0.push(error);
        }
    }

    fn finish(self) -> std::result::Result<(), Self> {
        if self.0.is_empty() { Ok(()) } else { Err(self) }
    }
}

impl std::fmt::Display for CleanupErrors {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0.join("; "))
    }
}

impl std::error::Error for CleanupErrors {}

/// Every process of the home seen in a sample or a service lock, watched by PID and birth until it
/// ends, and the services' identities, whose change is a replacement.
#[derive(Default)]
pub(super) struct Processes {
    rows: BTreeMap<(u32, String), ProcessExit>,
    services: BTreeMap<&'static str, ProcessIdentity>,
    replacements: Vec<Value>,
}

impl Processes {
    fn remember(&mut self, identity: ProcessIdentity, role: &str, root: Option<u32>) -> Result<()> {
        use std::collections::btree_map::Entry;
        if let Entry::Vacant(slot) = self.rows.entry((identity.pid, identity.birth.clone())) {
            let (watch, exited) = match ProcessObservation::open(&identity)? {
                Observed::Watching(watch) => (Some(watch), None),
                Observed::Ended => (None, Some(iso_now())),
            };
            slot.insert(ProcessExit {
                pid: identity.pid,
                birth: identity.birth,
                role: role.to_owned(),
                root_pid: root,
                first_seen_at: iso_now(),
                exit_observed_at: exited,
                exit_seconds: None,
                forced: false,
                watch,
            });
        }
        Ok(())
    }

    fn services(&mut self, home: &Path) -> Result<()> {
        for role in ["daemon", "keeper"] {
            let Ok(identity) = service_identity(home, role) else {
                continue;
            };
            if let Some(prior) = self.services.get(role)
                && identity != *prior
            {
                self.replacements.push(json!({
                    "role": role, "previous": prior, "current": identity, "at": iso_now(),
                }));
            }
            self.remember(identity.clone(), role, None)?;
            self.services.insert(role, identity);
        }
        Ok(())
    }

    fn sample(&mut self, parts: &Value) -> Result<()> {
        for row in parts["owned_processes"].as_array().into_iter().flatten() {
            let Some(pid) = row["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok()) else {
                continue;
            };
            let Some(birth) = row["birth"].as_str() else {
                continue;
            };
            let root = row["root_pid"]
                .as_u64()
                .and_then(|pid| u32::try_from(pid).ok());
            let identity = ProcessIdentity {
                pid,
                birth: birth.to_owned(),
            };
            self.remember(identity, row["role"].as_str().unwrap_or("child"), root)?;
        }
        Ok(())
    }

    fn poll_exits(&mut self, since: Option<Instant>) -> Result<()> {
        self.poll_exits_with(since, ProcessObservation::ended)
            .map_err(Into::into)
    }

    fn poll_exits_with(
        &mut self,
        since: Option<Instant>,
        mut ended: impl FnMut(&ProcessObservation) -> std::io::Result<Option<bool>>,
    ) -> std::result::Result<(), CleanupErrors> {
        let mut errors = CleanupErrors::default();
        for row in self.rows.values_mut() {
            if let Some(watch) = &row.watch {
                match ended(watch) {
                    Ok(Some(true)) => {
                        row.exit_observed_at = Some(iso_now());
                        row.exit_seconds = since.map(|start| start.elapsed().as_secs_f64());
                        row.watch = None;
                    }
                    Ok(_) => {}
                    Err(error) => errors.record(format!(
                        "check process {} (birth {}): {error}",
                        row.pid, row.birth
                    )),
                }
            }
        }
        errors.finish()
    }

    /// Ends what still runs, by PID and birth, and records which (ENG-25).
    pub fn force_remaining(&mut self, began: Instant) -> Result<()> {
        self.force_remaining_with(began, force)
    }

    fn force_remaining_with(
        &mut self,
        began: Instant,
        mut terminate: impl FnMut(&ProcessObservation) -> std::io::Result<bool>,
    ) -> Result<()> {
        let mut errors = CleanupErrors::default();
        for row in self.rows.values_mut() {
            if let Some(watch) = &row.watch {
                match terminate(watch) {
                    Ok(requested) => row.forced |= requested,
                    Err(error) => errors.record(format!(
                        "force process {} (birth {}): {error}",
                        row.pid, row.birth
                    )),
                }
            }
        }
        // ENG-25: every owned identity gets its one attempt before the unchanged final wait.
        if let Err(error) = wait_for_exits(self, began, Duration::from_secs(5), true) {
            errors.record(format!("{error:#}"));
        }
        for row in self
            .rows
            .values()
            .filter(|row| row.exit_observed_at.is_none())
        {
            errors.record(format!(
                "unresolved process {} (birth {}) after the final stop deadline",
                row.pid, row.birth
            ));
        }
        errors.finish().map_err(Into::into)
    }

    fn exited(&self, services: bool) -> bool {
        self.rows
            .values()
            .filter(|row| services || !row.service())
            .all(|row| row.exit_observed_at.is_some())
    }

    /// The stop's processes: one `process` event each, and their totals.
    pub fn report(&self, home: &Path, events: &Events, level: usize) -> Result<Value> {
        for row in self.rows.values() {
            events.write("process", level, serde_json::to_value(row)?)?;
        }
        let watchdog: Vec<_> = ["keeper", "daemon"]
            .iter()
            .flat_map(|role| {
                fs::read_to_string(home.join(format!("framework/logs/{role}.log")))
                    .unwrap_or_default()
                    .lines()
                    .filter(|line| line.contains("watchdog"))
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .collect();
        let last = |services: bool| {
            self.rows
                .values()
                .filter(|row| services == row.service())
                .filter_map(|row| row.exit_seconds)
                .max_by(f64::total_cmp)
        };
        let count = |keep: &dyn Fn(&ProcessExit) -> bool| {
            self.rows.values().filter(|row| keep(row)).count()
        };
        Ok(json!({
            "processes": self.rows.len(),
            "last_seat_process_seconds": last(false),
            "services_ended_seconds": last(true),
            "still_running": count(&|row| row.exit_observed_at.is_none()),
            "unresolved": self.rows.values().filter(|row| row.exit_observed_at.is_none())
                .map(|row| json!({"pid": row.pid, "birth": row.birth, "role": row.role}))
                .collect::<Vec<_>>(),
            "forced": count(&|row| row.forced),
            "replacements": self.replacements,
            "watchdog": watchdog,
        }))
    }
}

/// Waits until the watched processes have ended, the services too when `services` is set, or
/// until `timeout`.
pub(super) fn wait_for_exits(
    processes: &mut Processes,
    began: Instant,
    timeout: Duration,
    services: bool,
) -> Result<()> {
    let deadline = Instant::now() + timeout;
    let mut errors = CleanupErrors::default();
    loop {
        if let Err(observed) = processes.poll_exits_with(Some(began), ProcessObservation::ended) {
            for error in observed.0 {
                errors.record(error);
            }
        }
        if processes.exited(services) || Instant::now() >= deadline {
            return errors.finish().map_err(Into::into);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// The level's process samples: one `sample` event each, Facade's processes added at the same
/// moment, and every PID remembered for the stop.
pub(super) struct Samples {
    sampler: ProcessSampler,
    roots: Option<ProcessRoots>,
    pub processes: Processes,
    events: Events,
    level: usize,
    load: Vec<Value>,
}

/// The values summarized over the load's samples.
const METRICS: [&str; 11] = [
    "facade_mb",
    "facade_cpu_percent",
    "facade_cpu_host_percent",
    "daemon_mb",
    "daemon_cpu_percent",
    "keeper_mb",
    "keeper_cpu_percent",
    "relays_mb",
    "relays_cpu_percent",
    "host_cpu_percent",
    "cpu_psi_some_avg10",
];

/// Preserve the sampler's Windows groups and units; consoles remain outside facade_*.
#[cfg(windows)]
const PLATFORM_METRICS: &[&str] = &[
    "facade_commit_mb",
    "daemon_commit_mb",
    "keeper_commit_mb",
    "relays_commit_mb",
    "consoles_mb",
    "consoles_commit_mb",
    "consoles_cpu_percent",
    "consoles_cpu_host_percent",
    "commit_mb",
    "commit_limit_mb",
];
#[cfg(unix)]
const PLATFORM_METRICS: &[&str] = &[];

impl Samples {
    pub fn new(events: Events, level: usize) -> Self {
        Self {
            sampler: ProcessSampler::with_processes(),
            roots: None,
            processes: Processes::default(),
            events,
            level,
            load: Vec::new(),
        }
    }

    pub fn register(&mut self, roots: ProcessRoots) {
        self.roots = Some(roots);
    }

    /// Samples the registered processes; nothing before the seats are registered.
    pub fn take(&mut self, home: &Path, phase: &str) -> Result<()> {
        let Some(roots) = &self.roots else {
            return Ok(());
        };
        self.processes.services(home)?;
        self.processes.poll_exits(None)?;
        let (at_ns, fields) = self.sampler.sample_registered(roots)?;
        let mut parts = Value::Object(fields);
        self.processes.sample(&parts)?;
        parts["cpu_psi_some_avg10"] = json!(cpu_pressure());
        self.events.write(
            "sample",
            self.level,
            json!({"at": iso_now(), "at_ns": at_ns, "phase": phase, "parts": parts}),
        )?;
        if phase == "load" {
            self.load.push(parts);
        }
        Ok(())
    }

    pub fn summary(&self, seats: &[Seat]) -> Value {
        let mut fields = BTreeMap::new();
        for key in METRICS.into_iter().chain(PLATFORM_METRICS.iter().copied()) {
            fields.insert(key, metric(self.load.iter().map(|row| row[key].as_f64())));
        }
        let available = self.load.iter().map(|row| {
            Some(row["host_mem_total_mb"].as_f64()? - row["host_mem_used_mb"].as_f64()?)
        });
        fields.insert("host_mem_available_mb", metric(available));
        let per_seat: BTreeMap<_, _> = seats
            .iter()
            .map(|seat| {
                let relay = |field: &'static str| {
                    self.load.iter().map(move |row| {
                        let root = u64::from(seat.pid?);
                        let mut found = false;
                        let mut total = 0.0;
                        for child in row["owned_processes"].as_array()? {
                            if child["role"] == "facade-mcp"
                                && child["root_pid"].as_u64() == Some(root)
                            {
                                total += child[field].as_f64()?;
                                found = true;
                            }
                        }
                        found.then_some(total)
                    })
                };
                (
                    seat.key.as_str(),
                    json!({
                        "cli": seat.cli, "mb": metric(relay("memory_mb")),
                        "cpu_cores": metric(relay("cpu_cores")),
                    }),
                )
            })
            .collect();
        json!({"samples": self.load.len(), "metrics": fields, "facade_mcp_by_seat": per_seat})
    }
}

/// Linux's CPU pressure, `some avg10`; None where the kernel has none.
fn cpu_pressure() -> Option<f64> {
    let raw = fs::read_to_string("/proc/pressure/cpu").ok()?;
    raw.lines()
        .find_map(|line| line.strip_prefix("some "))?
        .split_whitespace()
        .find_map(|part| part.strip_prefix("avg10="))?
        .parse()
        .ok()
}

fn metric(values: impl Iterator<Item = Option<f64>>) -> Value {
    let mut sorted: Vec<f64> = values.flatten().filter(|value| value.is_finite()).collect();
    sorted.sort_by(f64::total_cmp);
    let mean = (!sorted.is_empty()).then(|| sorted.iter().sum::<f64>() / sorted.len() as f64);
    json!({
        "count": sorted.len(), "min": sorted.first(), "median": perf::nearest_rank(&sorted, 0.5),
        "p95": perf::nearest_rank(&sorted, 0.95), "peak": sorted.last(), "mean": mean,
    })
}

/// The addresses `facade stop` printed a receipt for (SHELL-13).
pub(super) fn stop_receipts(text: &str) -> HashSet<&str> {
    text.lines()
        .filter_map(|line| {
            let label = line
                .strip_prefix("Stopping ")
                .or_else(|| line.strip_prefix("Stopped "))?;
            let label = label.strip_suffix('.')?;
            Some(
                label
                    .rsplit_once(" (")
                    .map_or(label, |(_, address)| address.trim_end_matches(')')),
            )
        })
        .collect()
}

/// Writes `summary.json`, `summary.txt` and `table.md` for the levels run so far.
pub(super) fn write_reports(
    out: &Path,
    manifest: &Value,
    levels: &[Value],
    finished: &str,
) -> Result<()> {
    let summary = json!({
        "suite": "flower", "run": manifest["run"], "role": manifest["role"],
        "build": manifest["build"], "finished_at": finished, "levels": levels,
    });
    perf::write_json(&out.join("summary.json"), &summary)?;
    fs::write(
        out.join("summary.txt"),
        summary_text(manifest, levels, finished),
    )?;
    fs::write(out.join("table.md"), table(manifest, levels))?;
    Ok(())
}

/// Four lines: what ran, what it looked for, when it finished, and what it found.
fn summary_text(manifest: &Value, levels: &[Value], finished: &str) -> String {
    let scenarios: Vec<_> = levels.iter().map(scenario).collect();
    let results: Vec<_> = levels.iter().map(result).collect();
    let (test, looked_for) = if manifest["plan"]["start_only"] == true {
        (
            "start",
            "how long that many CLIs take to be ready when they start at once, from the request \
             and from each CLI's start, the seats that go into Error before they are ready, and \
             Facade's CPU, memory, restarts and stop meanwhile.",
        )
    } else {
        (
            "flower",
            "messages Facade loses, delivers twice or delivers late while agents pass flowers to \
             random peers, and Facade's CPU, memory, restarts, cold start and stop under that load.",
        )
    };
    [
        format!(
            "Ran: the {test} test of {} on {}: {}.",
            text(&manifest["build"]),
            environment(manifest),
            scenarios.join("; ")
        ),
        format!("Looked for: {looked_for}"),
        format!("Finished: {finished}."),
        format!("Result: {}.", results.join(" | ")),
    ]
    .map(|line| one_line(&line))
    .join("\n")
        + "\n"
}

fn table(manifest: &Value, levels: &[Value]) -> String {
    let mut text =
        String::from("| Environment | Scenario | Metric | Value |\n| --- | --- | --- | --- |\n");
    let environment = environment(manifest);
    for level in levels {
        let scenario = scenario(level);
        for (metric, value) in rows(level) {
            text.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                cell(&environment),
                cell(&scenario),
                cell(metric),
                cell(&value)
            ));
        }
    }
    text
}

fn rows(level: &Value) -> Vec<(&'static str, String)> {
    if level["topology"] == "two_sites_one_gateway" {
        return sites::rows(level);
    }
    if level["start_only"] == true {
        return [start_rows(level), facade_rows(level)].concat();
    }
    let facade = &level["deliveries"]["facade"];
    let handoff = &level["deliveries"]["handoff_ms"];
    let model = &level["deliveries"]["model"];
    let deliveries = vec![
        ("Outcome", text(&level["outcome"])),
        ("Seats ready", ready(level)),
        (
            "Seats ready within 30 s",
            count(&level["start"]["ready_within_30_s"]),
        ),
        ("Opening turn, all seats", opening(&level["opening"])),
        (
            "Messages to the agents, confirmed",
            count(&facade["confirmed"]),
        ),
        ("Messages to the agents, lost", count(&facade["lost"])),
        (
            "Messages delivered to another agent",
            count(&facade["misdelivered"]),
        ),
        (
            "Messages to the agents, unconfirmed",
            count(&facade["unconfirmed"]),
        ),
        (
            "Sends without a log line or receipt",
            format!(
                "{} / {}",
                count(&facade["missing_admission_log"]),
                count(&facade["missing_store_receipt"])
            ),
        ),
        ("Messages in the recipients' sessions", in_sessions(facade)),
        ("Drain admissions / confirmed / lost / unconfirmed", {
            let drain = &level["deliveries"]["drain_facade"];
            format!(
                "{} / {} / {} / {}",
                count(&drain["admitted"]),
                count(&drain["confirmed"]),
                count(&drain["lost"]),
                count(&drain["unconfirmed"])
            )
        }),
        (
            "Drain native session audit",
            in_sessions(&level["deliveries"]["drain_facade"]),
        ),
        (
            "Session records holding them, per CLI",
            records(&level["deliveries"]["native_records_by_cli"]),
        ),
        ("Handoff p50", milliseconds(&handoff["p50"])),
        ("Handoff p95", milliseconds(&handoff["p95"])),
        ("Handoff max", milliseconds(&handoff["max"])),
        (
            "Passes per minute",
            decimal(&level["deliveries"]["passes_per_minute"]),
        ),
        (
            "Model side: flowers kept moving, share of the load",
            moving(&level["deliveries"]),
        ),
        (
            "Model side: flowers stopped at a seat that did not pass them on",
            stopped(&level["deliveries"]),
        ),
        (
            "Model side: turns that ended on the CLI's error",
            per_cli(&level["deliveries"]["cli_errors_by_cli"]),
        ),
    ];
    let model = vec![
        (
            "Model: sends that were not a flower",
            count(&model["non_flower_sends"]),
        ),
        ("Model: sends to itself", count(&model["self_sends"])),
        (
            "Model: sends of a flower never sent to the seat",
            count(&model["made_up_sends"]),
        ),
        (
            "Model: flowers passed at least once",
            count(&model["flowers_passed"]),
        ),
    ];
    [deliveries, facade_rows(level), model].concat()
}

/// The start of a level that ends once its seats are ready.
fn start_rows(level: &Value) -> Vec<(&'static str, String)> {
    let start = &level["start"];
    vec![
        ("Outcome", text(&level["outcome"])),
        ("Seats ready", ready(level)),
        (
            "Seats ready within 30 s of the request",
            count(&start["ready_within_30_s"]),
        ),
        (
            "Seats ready within 30 s of their CLI's start",
            count(&start["ready_within_30_s_of_process_start"]),
        ),
        (
            "Request to ready, p50 / p95 / max",
            spread(&start["request_to_ready_s"]),
        ),
        (
            "CLI start to ready, p50 / p95 / max",
            spread(&start["process_to_ready_s"]),
        ),
        (
            "Most seats starting at once",
            count(&start["most_starting_at_once"]),
        ),
        (
            "Seats in Error before ready, per CLI",
            errors_cell(&start["errors_before_ready"]),
        ),
    ]
}

/// Facade's resources and the stop, for every level.
fn facade_rows(level: &Value) -> Vec<(&'static str, String)> {
    let metrics = &level["resources"]["metrics"];
    let stop = &level["stop"];
    vec![
        (
            "Facade CPU peak (daemon, keeper, facade-mcp)",
            percent(&metrics["facade_cpu_percent"]["peak"]),
        ),
        (
            "Facade memory peak (daemon, keeper, facade-mcp)",
            mib(&metrics["facade_mb"]["peak"]),
        ),
        (
            "Daemon and keeper replacements",
            length(&stop["replacements"]),
        ),
        (
            "Lowest available memory",
            mib(&metrics["host_mem_available_mb"]["min"]),
        ),
        (
            "CPU pressure peak (some, avg10)",
            decimal(&metrics["cpu_psi_some_avg10"]["peak"]),
        ),
        (
            "Stop accepted (facade stop --all)",
            seconds(&stop["accepted_seconds"]),
        ),
        (
            "Last agent process ended, after the stop",
            seconds(&stop["last_seat_process_seconds"]),
        ),
        ("Processes ended by force", count(&stop["forced"])),
        ("Model calls through the gateway", calls(&level["gateway"])),
    ]
}

fn result(level: &Value) -> String {
    if level["topology"] == "two_sites_one_gateway" {
        return sites::result(level);
    }
    if level["start_only"] == true {
        return start_result(level);
    }
    let facade = &level["deliveries"]["facade"];
    let handoff = &level["deliveries"]["handoff_ms"];
    let metrics = &level["resources"]["metrics"];
    let stop = &level["stop"];
    format!(
        "{} agents, {}. Ready: {}, {} within 30 s. Messages to the agents: {} confirmed, {} \
         lost, {} unconfirmed, {} delivered to another agent, {}. Handoff: p50 {}, p95 {}, max \
         {}; {} passes a minute. Model side: flowers kept moving {}; {} stopped. Facade's peak: \
         {}, {}; {} daemon or keeper replacements. Stop: accepted in {}, last agent process ended \
         {} after it",
        text(&level["agents"]),
        text(&level["outcome"]),
        ready(level),
        count(&level["start"]["ready_within_30_s"]),
        count(&facade["confirmed"]),
        count(&facade["lost"]),
        count(&facade["unconfirmed"]),
        count(&facade["misdelivered"]),
        in_sessions(facade),
        milliseconds(&handoff["p50"]),
        milliseconds(&handoff["p95"]),
        milliseconds(&handoff["max"]),
        decimal(&level["deliveries"]["passes_per_minute"]),
        moving(&level["deliveries"]),
        model_stops(&level["deliveries"]).len(),
        percent(&metrics["facade_cpu_percent"]["peak"]),
        mib(&metrics["facade_mb"]["peak"]),
        length(&stop["replacements"]),
        seconds(&stop["accepted_seconds"]),
        seconds(&stop["last_seat_process_seconds"]),
    )
}

fn start_result(level: &Value) -> String {
    let start = &level["start"];
    let metrics = &level["resources"]["metrics"];
    let stop = &level["stop"];
    format!(
        "{} agents, {}. Ready: {}; {} within 30 s of the request, {} within 30 s of their CLI's \
         start. Request to ready, p50 / p95 / max: {}; from the CLI's start: {}. At most {} \
         starting at once. In Error before ready: {}. Facade's peak: {}, {}; {} daemon or keeper \
         replacements. Stop: accepted in {}, last agent process ended {} after it",
        text(&level["agents"]),
        text(&level["outcome"]),
        ready(level),
        count(&start["ready_within_30_s"]),
        count(&start["ready_within_30_s_of_process_start"]),
        spread(&start["request_to_ready_s"]),
        spread(&start["process_to_ready_s"]),
        count(&start["most_starting_at_once"]),
        errors_cell(&start["errors_before_ready"]),
        percent(&metrics["facade_cpu_percent"]["peak"]),
        mib(&metrics["facade_mb"]["peak"]),
        length(&stop["replacements"]),
        seconds(&stop["accepted_seconds"]),
        seconds(&stop["last_seat_process_seconds"]),
    )
}

fn scenario(level: &Value) -> String {
    let mix: Vec<_> = level["mix"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(cli, n)| format!("{n} {cli}"))
        .collect();
    if level["start_only"] == true {
        return format!(
            "{} agents ({}) started at once",
            text(&level["agents"]),
            mix.join(", ")
        );
    }
    format!(
        "{} agents ({}), {} flowers, {} s",
        text(&level["agents"]),
        mix.join(", "),
        text(&level["flowers"]),
        text(&level["seconds"])
    )
}

fn environment(manifest: &Value) -> String {
    if let Some(sites) = manifest["sites"].as_array() {
        return sites
            .iter()
            .map(|site| environment(&site["identity"]["hardware"]))
            .collect::<Vec<_>>()
            .join("; ");
    }
    format!(
        "{} ({} {}, {} CPUs, {} GB)",
        text(&manifest["role"]),
        text(&manifest["os"]),
        text(&manifest["arch"]),
        text(&manifest["cpus"]),
        decimal(&manifest["memory_gb"])
    )
}

fn ready(level: &Value) -> String {
    let ready = format!(
        "{}/{}",
        count(&level["start"]["ready"]),
        text(&level["agents"])
    );
    match level["start"]["all_ready_seconds"] {
        Value::Null => ready,
        ref all => format!("{ready}, all in {}", seconds(all)),
    }
}

/// `92% (line 80%)`.
fn moving(deliveries: &Value) -> String {
    deliveries["moving_share"].as_f64().map_or_else(
        || "n/a".into(),
        |share| format!("{:.0}% (line {:.0}%)", share * 100.0, MOVING_LINE * 100.0),
    )
}

/// The stops whose message reached the seat's session: the model's. A stop whose message is not
/// there counts in Facade's messages not seen.
fn model_stops(deliveries: &Value) -> Vec<&Value> {
    deliveries["stopped"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|stop| stop["in_session"] != 0)
        .collect()
}

/// `2 (codex, next call incomplete (max_output_tokens): 1; claude, no failed call: 1)`.
fn stopped(deliveries: &Value) -> String {
    if !deliveries["stopped"].is_array() {
        return "n/a".into();
    }
    let stops = model_stops(deliveries);
    let mut groups = BTreeMap::<String, usize>::new();
    for stop in &stops {
        let end = match stop["model_end"].as_str() {
            Some(end) => format!("next call {end}"),
            None => "no failed call".into(),
        };
        *groups
            .entry(format!("{}, {end}", text(&stop["cli"])))
            .or_default() += 1;
    }
    if groups.is_empty() {
        return "0".into();
    }
    let groups: Vec<_> = groups
        .iter()
        .map(|(group, stops)| format!("{group}: {stops}"))
        .collect();
    format!("{} ({})", stops.len(), groups.join("; "))
}

/// `codex 1, claude 2`, or `none`.
/// `36.50 / 45.57 / 51.04 s`: a distribution's p50, p95 and max, in seconds.
fn spread(distribution: &Value) -> String {
    let value = |name: &str| {
        distribution[name]
            .as_f64()
            .map_or_else(|| "n/a".into(), |n| format!("{n:.2}"))
    };
    format!("{} / {} / {} s", value("p50"), value("p95"), value("max"))
}

/// `9 (claude 0, codex 9, opencode 0, pi 0)`, or why the daemon log could not be read.
fn errors_cell(errors: &Value) -> String {
    match errors["error"].as_str() {
        Some(error) => format!("unknown: {error}"),
        None => format!(
            "{} ({})",
            count(&errors["seats"]),
            per_cli(&errors["by_cli"])
        ),
    }
}

fn per_cli(counts: &Value) -> String {
    let counts: Vec<_> = counts
        .as_object()
        .into_iter()
        .flatten()
        .map(|(cli, n)| format!("{cli} {}", count(n)))
        .collect();
    if counts.is_empty() {
        "none".into()
    } else {
        counts.join(", ")
    }
}

/// `11.6 s`, and how many turns ended on the CLI's error.
fn opening(opening: &Value) -> String {
    let time = seconds(&opening["seconds"]);
    match opening["ended_on_error"].as_array().map(Vec::len) {
        Some(errors) if errors > 0 => format!("{time}; {errors} ended on the CLI's error"),
        _ => time,
    }
}

/// `208 (188 complete, 18 incomplete, 2 stream_interrupted)`: the calls by how their stream ended.
fn calls(gateway: &Value) -> String {
    let Some(requests) = gateway["requests"].as_u64() else {
        return "n/a".into();
    };
    let complete = gateway["outcomes"]["complete"].as_u64().unwrap_or(0);
    let mut outcomes = vec![format!("{complete} complete")];
    for (outcome, calls) in gateway["outcomes"].as_object().into_iter().flatten() {
        if outcome != "complete" {
            outcomes.push(format!("{} {outcome}", count(calls)));
        }
    }
    format!("{requests} ({})", outcomes.join(", "))
}

fn in_sessions(facade: &Value) -> String {
    let outside = match facade["native_outside_inputs"].as_u64() {
        Some(outside) if outside > 0 => {
            format!(", {outside} of them only in records that are not inputs")
        }
        _ => String::new(),
    };
    format!(
        "{} delivered twice, {} not seen{outside} ({} checked, {} unknown, {} in pending inbox)",
        count(&facade["duplicate_native_deliveries"]),
        count(&facade["native_not_seen"]),
        count(&facade["native_checked"]),
        count(&facade["native_unknown"]),
        count(&facade["native_pending_inbox"])
    )
}

/// The kinds of input record, with their headers, such as `claude: user 15,
/// attachment/queued_command 15; codex: response_item/message/user 27`.
fn records(by_cli: &Value) -> String {
    let clis: Vec<_> = by_cli
        .as_object()
        .into_iter()
        .flatten()
        .map(|(cli, records)| {
            let kinds: Vec<_> = records["inputs"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(kind, count)| format!("{kind} {count}"))
                .collect();
            if kinds.is_empty() {
                format!("{cli}: none")
            } else {
                format!("{cli}: {}", kinds.join(", "))
            }
        })
        .collect();
    if clis.is_empty() {
        "n/a".into()
    } else {
        clis.join("; ")
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::Null => "n/a".into(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn count(value: &Value) -> String {
    value
        .as_u64()
        .map_or_else(|| "n/a".into(), |n| n.to_string())
}

fn length(value: &Value) -> String {
    value
        .as_array()
        .map_or_else(|| "n/a".into(), |rows| rows.len().to_string())
}

fn decimal(value: &Value) -> String {
    value
        .as_f64()
        .map_or_else(|| "n/a".into(), |n| format!("{n:.1}"))
}

/// Two decimals under ten seconds.
fn seconds(value: &Value) -> String {
    value.as_f64().map_or_else(
        || "n/a".into(),
        |n| {
            if n < 10.0 {
                format!("{n:.2} s")
            } else {
                format!("{n:.1} s")
            }
        },
    )
}

fn milliseconds(value: &Value) -> String {
    value
        .as_f64()
        .map_or_else(|| "n/a".into(), |ms| format!("{:.2} s", ms / 1000.0))
}

/// CPU as a share of one core.
fn percent(value: &Value) -> String {
    value
        .as_f64()
        .map_or_else(|| "n/a".into(), |n| format!("{n:.0}% of a core"))
}

fn mib(value: &Value) -> String {
    value
        .as_f64()
        .map_or_else(|| "n/a".into(), |n| format!("{n:.0} MiB"))
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cell(text: &str) -> String {
    one_line(text).replace('|', "\\|")
}

#[cfg(test)]
mod tests {
    use super::super::flower::after_stop;
    use super::*;
    use anyhow::ensure;
    use facade_scenarios::{TestHome, process_identity};
    use std::io::{self, BufRead, BufReader, Read, Write};
    use std::process::{Child, Stdio};

    /// ENG-25: exercise the real observation/termination path and the report, using only owned
    /// fixture processes. The worker is this unit test waiting on its parent's input pipe.
    #[test]
    fn forced_cleanup_reports_the_owned_exit_and_preserves_an_unregistered_worker() -> Result<()> {
        use facade_scenarios::{TestHome, process_identity};
        use std::io::Read;
        use std::process::{Child, Stdio};

        const WORKER: &str = "FACADE_FLOWER_FORCE_WORKER";
        if std::env::var_os(WORKER).is_some() {
            std::io::stdin().read_to_end(&mut Vec::new())?;
            return Ok(());
        }
        struct Worker(Child);
        impl Drop for Worker {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let home = TestHome::new("flower-force-report");
        let start = || -> Result<Worker> {
            Ok(Worker(home.command(std::env::current_exe()?)
                .args(["--exact", concat!(module_path!(), "::forced_cleanup_reports_the_owned_exit_and_preserves_an_unregistered_worker")
                    .split_once("::").context("test crate prefix")?.1])
                .env(WORKER, "1")
                .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?))
        };
        let mut tracked = start()?;
        let mut control = start()?;
        let mut ended = start()?;
        let mut processes = Processes::default();
        processes.remember(process_identity(tracked.0.id() as i32), "fixture", None)?;
        let ended_identity = process_identity(ended.0.id() as i32);
        drop(ended.0.stdin.take());
        assert!(ended.0.wait()?.success());
        processes.remember(ended_identity, "already-ended", None)?;
        processes.force_remaining(Instant::now())?;
        tracked.0.wait()?;
        assert!(control.0.try_wait()?.is_none());
        processes.force_remaining(Instant::now())?;
        let events = Events::create(&home.folder().join("events.jsonl"))?;
        let report = processes.report(&home.path, &events, 1)?;
        assert_eq!(report["processes"], 2, "{report:#}");
        assert_eq!(report["forced"], 1, "{report:#}");
        assert_eq!(report["still_running"], 0, "{report:#}");
        let rows = fs::read_to_string(home.folder().join("events.jsonl"))?;
        for line in rows.lines() {
            let row: Value = serde_json::from_str(line)?;
            assert_eq!(row["event"], "process");
            assert!(row["exit_observed_at"].is_string(), "{row:#}");
            assert!(!row["birth"].as_str().unwrap().is_empty(), "{row:#}");
        }
        Ok(())
    }

    #[test]
    fn a_daemon_send_line_gives_its_message_and_request() {
        let line = "2026-12-05T01:02:03.456Z daemon[812] info: #a3 sent m17 to #a5, request r-9";
        assert_eq!(
            Admission::parse(line),
            Some(Admission {
                number: 17,
                from: "a3".into(),
                to: "a5".into(),
                request_id: Some("r-9".into()),
                at: "2026-12-05T01:02:03.456Z".into(),
                daemon_pid: 812,
            })
        );
        let plain = "2026-12-05T01:02:03.456Z daemon[812] info: #command_line sent m2 to #a4";
        let admission = Admission::parse(plain).unwrap();
        assert_eq!(
            (admission.from.as_str(), admission.request_id),
            ("command_line", None)
        );
        assert_eq!(
            Admission::parse("2026-12-05T01:02:03.456Z daemon[812] info: other"),
            None
        );
    }

    #[test]
    fn only_the_exact_line_of_a_flower_of_this_run_is_a_flower() {
        assert_eq!(flower_number("FLOWER run-1 3", "run-1", 10), Some(3));
        assert_eq!(flower_number("FLOWER run-1 11", "run-1", 10), None);
        assert_eq!(flower_number("FLOWER run-1 0", "run-1", 10), None);
        assert_eq!(flower_number("FLOWER run-2 3", "run-1", 10), None);
        assert_eq!(flower_number("FLOWER run-1 3 extra", "run-1", 10), None);
        assert_eq!(flower_number("flower run-1 3", "run-1", 10), None);
    }

    #[test]
    fn stop_receipts_give_the_address_of_each_stopped_agent() {
        let text =
            "Stopping seat-001 (a3@desk).\nStopped seat-002 (a4@desk).\nStopping a5@desk.\nother\n";
        assert_eq!(
            stop_receipts(text),
            HashSet::from(["a3@desk", "a4@desk", "a5@desk"])
        );
    }

    #[test]
    fn a_flower_stops_where_its_seat_never_sends_it_on() {
        let at =
            |seconds: u64| format!("2026-12-05T05:{:02}:{:02}.000Z", seconds / 60, seconds % 60);
        let pass = |flower, number, to: &str, seconds| Pass {
            flower,
            number,
            to: to.to_owned(),
            delivered: parse_iso_time(&at(seconds)).unwrap(),
            delivered_at: at(seconds),
        };
        // Flower 1 moves to the end: its last seat got it 10 s before the end, still on its way.
        // Flower 2 stops at a4, which never sends it on, 8 s into the 100 s load.
        let passes = [
            pass(1, 1, "a1", 10),
            pass(1, 3, "a2", 13),
            pass(1, 9, "a3", 90),
            pass(2, 2, "a2", 5),
            pass(2, 4, "a4", 8),
        ];
        let times = [at(12), at(7), at(30), at(50)];
        let mut sends = BTreeMap::<(&str, usize), Vec<&str>>::new();
        sends.entry(("a1", 1)).or_default().push(&times[0]);
        sends.entry(("a2", 2)).or_default().push(&times[1]);
        // a2 holds flower 1 from 13 s to 30 s and still sends it on.
        sends.entry(("a2", 1)).or_default().push(&times[2]);
        // A send of another flower does not pass flower 2 on.
        sends.entry(("a4", 1)).or_default().push(&times[3]);
        let since = parse_iso_time(&at(0)).unwrap();
        let until = parse_iso_time(&at(100)).unwrap();
        let (stopped, share) = stops(&passes, &sends, 2, since, until);
        let numbers: Vec<_> = stopped.iter().map(|pass| pass.number).collect();
        assert_eq!(numbers, [4]);
        assert!((share - (100.0 + 8.0) / 200.0).abs() < 1e-9, "{share}");
        assert!(share < MOVING_LINE);
    }

    #[test]
    fn a_daemon_error_line_gives_the_agent_and_its_time() {
        let line =
            "2026-12-05T05:23:19.277Z daemon[110120] warn: #a8 is in Error. Its CLI keeps running";
        assert_eq!(
            cli_error(line),
            Some(("a8".to_owned(), "2026-12-05T05:23:19.277Z".to_owned()))
        );
        let reported = "2026-12-05T05:24:01.002Z daemon[110120] warn: #a4 reported an error: \
                        Incomplete response returned. Its CLI keeps running";
        assert_eq!(
            cli_error(reported),
            Some(("a4".to_owned(), "2026-12-05T05:24:01.002Z".to_owned()))
        );
        let send = "2026-12-05T01:02:03.456Z daemon[812] info: #a3 sent m17 to #a5, request r-9";
        assert_eq!(cli_error(send), None);
        assert_eq!(
            cli_error_words(reported),
            Some("reported an error: Incomplete response returned")
        );
        assert_eq!(
            stamp("2026-12-05T05:23:19.264+00:00"),
            "2026-12-05T05:23:19.264"
        );
    }

    #[test]
    fn a_seat_counts_once_when_it_went_into_error_before_it_was_ready() {
        let seat = |key: &str, cli, id: &str, ready: Option<&str>| {
            let mut seat = Seat::new(key.into(), cli, PathBuf::new());
            seat.id = id.into();
            seat.ready_at = ready.map(|at| format!("2026-12-05T06:10:{at}Z"));
            seat
        };
        let seats = [
            seat("seat-001", "codex", "a1", Some("40.000")),
            seat("seat-002", "claude", "a2", Some("10.000")),
            seat("seat-003", "pi", "a3", None),
        ];
        let error = |at: &str, agent: &str, words: &str| {
            format!(
                "2026-12-05T06:10:{at}Z daemon[7] warn: #{agent} {words}. Its CLI keeps running"
            )
        };
        let late = "is in Error because its Facade tools did not connect within 30 seconds of its \
                    start";
        let lines = [
            "2026-12-05T06:09:56.249Z daemon[7] info: #command_line started #a1, request r-1"
                .into(),
            error("20.000", "a2", late),
            error("30.120", "a1", late),
            error("35.000", "a1", "is in Error"),
            error(
                "31.000",
                "a3",
                "reported an error: Incomplete response returned",
            ),
            error("32.000", "a9", late),
        ];
        let errors = errors_before_ready(&lines, &seats);
        let found: Vec<_> = errors
            .iter()
            .map(|error| {
                (
                    error.seat.key.as_str(),
                    error.at.as_str(),
                    error.words.as_str(),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                ("seat-001", "2026-12-05T06:10:30.120Z", late),
                (
                    "seat-003",
                    "2026-12-05T06:10:31.000Z",
                    "reported an error: Incomplete response returned"
                ),
            ]
        );
    }

    #[test]
    fn the_summary_has_four_lines_and_the_table_four_columns() {
        let manifest = json!({"build": "0.0.5 (abc)", "role": "lab", "os": "linux", "arch": "x86_64",
            "cpus": 6, "memory_gb": 31.4});
        let level = json!({"agents": 4, "flowers": 2, "seconds": 60, "outcome": "failed: one\ntwo",
            "mix": {"claude": 1, "codex": 1, "opencode": 1, "pi": 1}});
        let text = summary_text(
            &manifest,
            std::slice::from_ref(&level),
            "2026-12-05T01:02:03.456Z",
        );
        assert_eq!(text.lines().count(), 4, "{text}");
        assert!(text.starts_with("Ran: ") && text.contains("\nResult: 4 agents, failed: one two"));
        let table = table(&manifest, &[level]);
        assert!(
            table.lines().all(|line| line.matches(" | ").count() == 3),
            "{table}"
        );
    }

    // ENG-25: a failed cleanup operation must not abandon other owned identities or prove exit.
    // The operation replacements are local to these tests; successful operations use real watches.
    const WORKER: &str = "FACADE_FLOWER_CLEANUP_WORKER";
    const READY: &str = "fw264-cleanup-worker-ready";

    /// A fixture worker, also harmless when the enclosing unit suite runs this test normally.
    #[test]
    fn fw264_owned_cleanup_worker() -> Result<()> {
        if std::env::var_os(WORKER).is_some() {
            println!("{READY}");
            std::io::stdout().flush()?;
            std::io::stdin().read_to_end(&mut Vec::new())?;
        }
        Ok(())
    }

    struct Worker {
        child: Child,
        identity: ProcessIdentity,
    }

    impl Worker {
        fn start(home: &TestHome) -> Result<Self> {
            let name = concat!(module_path!(), "::fw264_owned_cleanup_worker")
                .split_once("::")
                .context("test crate prefix")?
                .1;
            let mut child = home
                .command(std::env::current_exe()?)
                .args(["--exact", name, "--nocapture"])
                .env(WORKER, "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            let ready = BufReader::new(child.stdout.as_mut().context("worker output")?)
                .lines()
                .any(|line| line.is_ok_and(|line| line.contains(READY)));
            let worker = Self {
                identity: process_identity(child.id() as i32),
                child,
            };
            ensure!(ready, "the owned fixture did not enter its input wait");
            Ok(worker)
        }

        fn key(&self) -> (u32, String) {
            (self.identity.pid, self.identity.birth.clone())
        }

        fn running(&mut self) -> Result<bool> {
            Ok(self.child.try_wait()?.is_none())
        }

        fn exit(&mut self) -> Result<()> {
            drop(self.child.stdin.take());
            ensure!(
                self.child.wait()?.success(),
                "the fixture did not exit normally"
            );
            Ok(())
        }
    }

    impl Drop for Worker {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    fn observe(workers: &[Worker]) -> Result<Processes> {
        let mut processes = Processes::default();
        for worker in workers {
            processes.remember(worker.identity.clone(), "fixture", None)?;
        }
        Ok(processes)
    }

    fn report(home: &TestHome, processes: &Processes, errors: Vec<String>) -> Result<Value> {
        let events = Events::create(&home.folder().join("events.jsonl"))?;
        let mut report = processes.report(&home.path, &events, 1)?;
        report["errors"] = json!(errors);
        Ok(report)
    }

    #[test]
    fn fw264_force_errors_still_attempt_every_owned_identity() -> Result<()> {
        let home = TestHome::new("flower-force-error");
        let mut workers = (0..4)
            .map(|_| Worker::start(&home))
            .collect::<Result<Vec<_>>>()?;
        let mut control = Worker::start(&home)?;
        workers.sort_by_key(Worker::key);
        let mut processes = observe(&workers)?;
        let order: Vec<_> = processes.rows.keys().cloned().collect();
        let mut attempts = Vec::new();
        let error = processes
            .force_remaining_with(Instant::now(), |watch| {
                let identity = watch.identity();
                let key = (identity.pid, identity.birth.clone());
                attempts.push(key.clone());
                if key == order[0] {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "first-force-error",
                    ));
                }
                if key == order[1] {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "second-identity-error",
                    ));
                }
                force(watch)
            })
            .unwrap_err();
        let detail = format!("{error:#}");
        // This assertion distinguishes the original short-circuit loop from cleanup of every row.
        assert_eq!(attempts, order, "{detail}");
        assert!(
            detail.find("first-force-error") < detail.find("second-identity-error"),
            "{detail}"
        );
        for marker in ["first-force-error", "second-identity-error"] {
            assert_eq!(detail.matches(marker).count(), 1, "{detail}");
        }
        for worker in &workers[..2] {
            assert!(
                detail.contains(&worker.identity.pid.to_string()),
                "{detail}"
            );
            assert!(detail.contains(&worker.identity.birth), "{detail}");
        }
        for (index, worker) in workers.iter_mut().enumerate() {
            let row = &processes.rows[&worker.key()];
            if index < 2 {
                assert!(worker.running()?);
                assert!(row.watch.is_some() && row.exit_observed_at.is_none());
                assert!(!row.forced);
            } else {
                assert!(!worker.running()?);
                assert!(row.watch.is_none() && row.exit_observed_at.is_some());
                assert!(row.forced);
            }
        }
        assert!(control.running()?);
        let stop = report(&home, &processes, vec![detail])?;
        assert_eq!(stop["processes"], 4);
        assert_eq!(stop["forced"], 2);
        assert_eq!(stop["still_running"], 2);
        let unresolved = stop["unresolved"].as_array().unwrap();
        assert_eq!(unresolved.len(), 2);
        for (row, key) in unresolved.iter().zip(&order[..2]) {
            assert_eq!(row["pid"], key.0);
            assert_eq!(row["birth"], key.1);
        }
        assert!(after_stop(Ok(None), &stop).is_err());
        let events = fs::read_to_string(home.folder().join("events.jsonl"))?;
        let rows = events
            .lines()
            .map(serde_json::from_str::<Value>)
            .collect::<std::result::Result<Vec<_>, _>>()?;
        assert_eq!(rows.len(), 4);
        for (row, key) in rows.iter().zip(&order) {
            assert_eq!(row["pid"], key.0);
            assert_eq!(row["birth"], key.1);
            assert_eq!(row["event"], "process");
        }
        Ok(())
    }

    #[test]
    fn fw264_successful_force_request_with_a_survivor_is_failure() -> Result<()> {
        let home = TestHome::new("flower-force-survivor");
        let mut worker = Worker::start(&home)?;
        let mut control = Worker::start(&home)?;
        let mut processes = observe(std::slice::from_ref(&worker))?;
        let mut attempts = 0;
        let began = Instant::now();
        // A boundary fake: a successful request is not evidence that the process exited.
        let result = processes.force_remaining_with(began, |_| {
            attempts += 1;
            Ok(true)
        });
        assert_eq!(attempts, 1, "cleanup must not retry termination");
        assert!(
            began.elapsed() >= Duration::from_secs(5),
            "the existing final wait was shortened"
        );
        assert!(worker.running()? && control.running()?);
        let error = result.expect_err("an unconfirmed exit at the final deadline must fail");
        let detail = format!("{error:#}");
        assert!(
            detail.contains(&worker.identity.pid.to_string()),
            "{detail}"
        );
        assert!(detail.contains(&worker.identity.birth), "{detail}");
        let stop = report(&home, &processes, vec![detail])?;
        assert_eq!(stop["forced"], 1);
        assert_eq!(stop["still_running"], 1);
        assert_eq!(stop["unresolved"][0]["pid"], worker.identity.pid);
        assert_eq!(stop["unresolved"][0]["birth"], worker.identity.birth);
        assert!(after_stop(Ok(None), &stop).is_err());
        Ok(())
    }

    #[test]
    fn fw264_query_error_keeps_its_watch_and_records_a_later_exit() -> Result<()> {
        let home = TestHome::new("flower-exit-query-error");
        let mut workers = (0..2)
            .map(|_| Worker::start(&home))
            .collect::<Result<Vec<_>>>()?;
        let mut control = Worker::start(&home)?;
        workers.sort_by_key(Worker::key);
        let mut processes = observe(&workers)?;
        let order: Vec<_> = processes.rows.keys().cloned().collect();
        workers[1].exit()?;
        let mut attempts = Vec::new();
        let error = processes
            .poll_exits_with(Some(Instant::now()), |watch| {
                let identity = watch.identity();
                let key = (identity.pid, identity.birth.clone());
                attempts.push(key.clone());
                if key == order[0] {
                    Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "first-query-error",
                    ))
                } else {
                    watch.ended()
                }
            })
            .unwrap_err();
        let detail = format!("{error:#}");
        assert_eq!(
            attempts, order,
            "a query error must not skip the later observation"
        );
        assert!(detail.contains("first-query-error"));
        assert!(
            detail.contains(&order[0].0.to_string()) && detail.contains(&order[0].1),
            "{detail}"
        );
        assert!(processes.rows[&order[0]].watch.is_some());
        assert!(processes.rows[&order[0]].exit_observed_at.is_none());
        assert!(processes.rows[&order[1]].watch.is_none());
        assert!(processes.rows[&order[1]].exit_observed_at.is_some());
        assert!(workers[0].running()? && control.running()?);
        let stop = report(&home, &processes, vec![detail])?;
        assert_eq!(stop["still_running"], 1);
        assert_eq!(stop["forced"], 0);
        assert_eq!(stop["unresolved"][0]["pid"], order[0].0);
        assert_eq!(stop["unresolved"][0]["birth"], order[0].1);
        assert!(after_stop(Ok(None), &stop).is_err());
        Ok(())
    }

    #[test]
    fn fw264_stop_verdict_preserves_load_error_and_rejects_unresolved_exit() -> Result<()> {
        let home = TestHome::new("flower-stop-verdict");
        let mut worker = Worker::start(&home)?;
        let processes = observe(std::slice::from_ref(&worker))?;
        let mut stop = report(
            &home,
            &processes,
            vec!["first cleanup error".into(), "second cleanup error".into()],
        )?;
        let before = stop.clone();
        let error = after_stop(Err(anyhow::anyhow!("original load error")), &stop).unwrap_err();
        assert_eq!(error.to_string(), "original load error");
        assert_eq!(
            stop, before,
            "checking outcome must not discard cleanup evidence"
        );
        let error = after_stop(Ok(None), &stop).unwrap_err();
        assert!(error.to_string().contains("first cleanup error"));
        stop["errors"] = json!([]);
        assert_eq!(stop["still_running"], 1);
        assert!(worker.running()?);
        assert!(
            after_stop(Ok(None), &stop).is_err(),
            "a normal load with a survivor cannot complete"
        );
        let error = after_stop(Err(anyhow::anyhow!("original load error")), &stop).unwrap_err();
        assert_eq!(error.to_string(), "original load error");
        Ok(())
    }
}
