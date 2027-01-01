//! Plays recordings to the actor. Its loop runs on the test's clock, so nothing here depends on how
//! the actor reads a screen or types a message: it gets output, a message and the person's keys,
//! and shows the bytes for the CLI, the message's outcome, the card and the state.
//!
//! The rows are data, `cases/replays.json` and `cases/starts.json` in each driver's folder.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use facade_base::api_v1::Size;
use facade_base::model::agent::{HowEnded, ManagedAgentState};
use facade_base::model::message::{DeliveryFailure, DeliveryStatus, Sender};
use facade_base::model::terminal::{TerminalColors, display_line};
use facade_base::process::{ProcessExit, ProcessState};
use facade_base::terminal::{TestCli, test_terminal};
use facade_base::test_support::TestFolder;
use facade_kernel::interface::Cli;
use facade_kernel::interface::reading::{self, Ready, Report};
use facade_kernel::interface::typing::drops_final_breaks;
use serde::Deserialize;
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::time::Instant;

use super::viewers::SizeRequest;
use super::{Actor, Begins, Links, new_actor};
use crate::runtime::agent::state::Kept;
use crate::runtime::agent::typist::MessageTyping;
use crate::runtime::agent::{
    ActorStart, AgentCommand, FIRST_RUN, Input, MAX_QUEUED_COMMANDS, ScreenStart, Shared,
    StateStart, Status, Submission, recover_screen,
};
use crate::runtime::catalog::{catalog, cli_if_valid};
use crate::runtime::events::{Reporter, RunId};
use crate::runtime::test_support::ledger::{
    DELIVERY_LIMIT, Messages, Settled, message, messages, number, post_new,
};

/// How far the clock moves after a record of a recording without times.
const STEP: Duration = Duration::from_millis(20);
/// How long a state or a card may take to follow what the screen shows.
const FOLLOWS: Duration = Duration::from_secs(5);
/// How long the actor may take to write a symbol beside the person's line, or to leave it out.
const BESIDE: Duration = Duration::from_secs(5);
/// How long the player waits for a message: a paste that began moves its deadline once.
const GIVE_UP: Duration = Duration::from_secs(65);

const SYMBOL: char = '📨';
const TAKEN_BACK: &str = "📨\x7f";
/// Enter as a Windows console gives it, down and up.
const CONSOLE_ENTER: &str = "\x1b[13;28;13;1;0;1_\x1b[13;28;13;0;0;1_";

/// One entry of a screen log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Record<'a> {
    Output(&'a [u8]),
    Resize(u16, u16),
    /// A synchronized update ended at its time limit.
    SyncEnd,
}

impl<'a> Record<'a> {
    /// The bytes of an output.
    pub(super) fn output(self) -> &'a [u8] {
        match self {
            Record::Output(bytes) => bytes,
            other => panic!("{other:?} is no output"),
        }
    }
}

/// The records of a log that holds output only.
pub(super) fn recorded_output(log: &[u8]) -> Vec<&[u8]> {
    records(log).into_iter().map(Record::output).collect()
}

/// The records of a screen log, in order.
pub(super) fn records(log: &[u8]) -> Vec<Record<'_>> {
    let records = parse_log(log);
    assert!(
        records.iter().all(|r| !matches!(r, Record::Resize(..))),
        "fixed-size journal"
    );
    records
}

fn parse_log(log: &[u8]) -> Vec<Record<'_>> {
    let start = log.iter().position(|&byte| byte == b'\n').unwrap() + 1;
    assert!(matches!(
        &log[..start],
        b"facade screen log\n" | b"facade screen log requires-own-checkpoint\n"
    ));
    let mut rest = &log[start..];
    let mut records = Vec::new();
    while !rest.is_empty() {
        let end = rest.iter().position(|&byte| byte == b'\n').unwrap();
        let head = std::str::from_utf8(&rest[..end]).unwrap();
        rest = &rest[end + 1..];
        records.push(if head == "sync_end" {
            Record::SyncEnd
        } else if let Some(size) = head.strip_prefix("resize ") {
            let (cols, rows) = size.split_once(' ').unwrap();
            Record::Resize(cols.parse().unwrap(), rows.parse().unwrap())
        } else {
            let length = head.strip_prefix("output ").unwrap().parse().unwrap();
            let (output, tail) = rest.split_at(length);
            rest = tail.strip_prefix(b"\n").unwrap();
            Record::Output(output)
        });
    }
    records
}

/// Gives the actor one record, with the read boundary it was recorded with.
pub(super) fn feed(actor: &mut Actor, record: Record<'_>) {
    match record {
        // Some builds logged a read that brought nothing.
        Record::Output(b"") => {}
        Record::Output(bytes) => {
            let event = actor.terminal.replay_read(bytes);
            actor.take_terminal(event);
        }
        Record::Resize(cols, rows) => actor.take_size(SizeRequest::Direct(Size { cols, rows })),
        Record::SyncEnd => actor.end_sync(),
    }
}

/// A recording and the right values.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    /// Platform, columns and scenario.
    name: String,
    /// The log's path in the CLI's `cases` folder, without its ending.
    log: String,
    /// The last record to play.
    last: usize,
    /// Columns and rows, for a log that begins on an empty screen.
    size: Option<(u16, u16)>,
    /// The CLI ran on Windows.
    #[serde(default)]
    windows: bool,
    /// What the person types after a record. On Windows it can be the console's key records.
    #[serde(default)]
    keys: Vec<(usize, String)>,
    #[serde(default)]
    letters: Vec<Letter>,
    /// The line on the agent's card after a record, or null where it must show none.
    #[serde(default)]
    card: Vec<(usize, Option<String>)>,
    #[serde(default)]
    state: Vec<(usize, ManagedAgentState)>,
    /// Facade stops the CLI after the last record.
    #[serde(default)]
    stops: bool,
}

/// A message, and the records that show what the actor wrote of it. Each is held back until the
/// actor has written that. The one after the row's last record is in no recording: the row ends
/// once the actor has written that.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Letter {
    /// The record after which it is offered.
    after: usize,
    text: String,
    /// The first record after the CLI got what its driver asks for before a message (MSG-33).
    first: Option<usize>,
    /// The records that show its symbol beside the person's line, and the line without it.
    beside: Option<(usize, usize)>,
    /// None for a recording made before the symbol went first: the player draws it.
    symbol: Option<usize>,
    body: Option<usize>,
    /// Hold this record for Enter. Without it, hold the record at `gone`.
    enter: Option<usize>,
    /// The first new work report after Enter. It can be the only evidence of delivery
    /// or precede the complete frame at `gone` (MSG-35).
    works: Option<usize>,
    /// The first complete frame showing the original box clear. None if no frame shows it.
    /// Without `works`, one past the end when the recording stops at Enter.
    gone: Option<usize>,
    /// Why it is not delivered.
    result: Option<DeliveryFailure>,
}

/// What is wrong when a message counts as delivered with nothing to show it.
const TOO_EARLY: &str = "delivered with no new work report, and the message still in the input";

/// Stands for a key that gives no text, such as an arrow or Escape.
const KEY: char = '\u{fffc}';

/// The keys and text in the bytes written to a CLI, in the order they came: text as it is, a line
/// break in a paste as `\n`, Enter as `\r`, Backspace as `\x7f`, and [`KEY`]. Paste marks and the
/// terminal's answers to the CLI's questions are left out.
fn keys(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    // First the console's key records, as the characters they give.
    let mut plain = Vec::new();
    let mut rest = &*text;
    while let Some(next) = rest.chars().next() {
        if let Some((fields, tail)) = key_record(rest) {
            let [key, _, unit, down, held, _] = fields;
            // Shift, Ctrl and Alt make Enter a line break. NumLock and CapsLock do not.
            if down == 1 && key == 13 && held & 0x1f != 0 {
                plain.push(u16::from(b'\n'));
            } else if down == 1 && unit != 0 {
                // The console gives Backspace as 8.
                plain.push(if unit == 8 { 0x7f } else { unit });
            } else if down == 1 && !matches!(key, 16..=18) {
                // Shift, Ctrl and Alt alone give nothing.
                plain.push(KEY as u16);
            }
            rest = tail;
        } else {
            plain.extend(next.encode_utf16(&mut [0; 2]).iter());
            rest = &rest[next.len_utf8()..];
        }
    }
    let plain = String::from_utf16_lossy(&plain);
    let (mut rest, mut keys, mut pasting) = (&*plain, String::new(), false);
    while let Some(next) = rest.chars().next() {
        rest = &rest[next.len_utf8()..];
        match next {
            '\x1b' => {
                let end = match rest.chars().next() {
                    Some('[') => rest[1..]
                        .find(|c: char| ('@'..='~').contains(&c))
                        .map(|at| at + 2),
                    Some('O') => Some(rest.len().min(2)),
                    Some(']' | 'P' | '_') => rest
                        .find("\x1b\\")
                        .map(|at| at + 2)
                        .or_else(|| rest.find('\x07').map(|at| at + 1)),
                    _ => Some(0),
                };
                // The rest of a sequence that is under way comes with the next write.
                let Some(end) = end else { break };
                match &rest[..end] {
                    "[200~" => pasting = true,
                    "[201~" => pasting = false,
                    sequence if is_answer(sequence) => {}
                    _ => keys.push(KEY),
                }
                rest = &rest[end..];
            }
            '\r' if pasting => keys.push('\n'),
            other => keys.push(other),
        }
    }
    keys
}

/// Whether a sequence, without its Escape, is one that a terminal sends by itself: what it is, its
/// modes, cursor, size and colors, and whether it has the focus.
fn is_answer(sequence: &str) -> bool {
    matches!(
        sequence.as_bytes(),
        [b']' | b'P' | b'_', ..]
            | [b'[', b'?', .., b'u']
            | [b'[', b'I' | b'O']
            | [b'[', .., b'c' | b'n' | b'R' | b't']
            | [b'[', .., b'$', b'y']
    )
}

/// The text, Enter and Backspace among the [`keys`].
fn typed(bytes: &[u8]) -> String {
    keys(bytes).replace(KEY, "")
}

/// The six fields of a console key record that `text` starts with, and what follows it.
fn key_record(text: &str) -> Option<([u16; 6], &str)> {
    let (fields, tail) = text.strip_prefix("\x1b[")?.split_once('_')?;
    let fields: Vec<u16> = fields
        .split(';')
        .map(|field| field.parse().ok())
        .collect::<Option<_>>()?;
    Some((fields.try_into().ok()?, tail))
}

/// An agent whose CLI is a recording.
struct Player {
    actor: Actor,
    cli: TestCli,
    commands: mpsc::Sender<AgentCommand>,
    mailbox: mpsc::Receiver<AgentCommand>,
    messages: Arc<Messages>,
    /// All bytes the CLI got.
    input: Vec<u8>,
    /// Records at which the actor withdrew a recorded probe (MSG-33).
    withdrawals: Vec<usize>,
    _home: TestFolder,
}

impl Player {
    /// The agent as it starts on an empty screen, or as a daemon recovers it from `checkpoint`.
    async fn start(cli_name: &str, row: &Row, checkpoint: Option<Vec<u8>>) -> Player {
        let home = TestFolder::new("replay");
        let folder = home.join("screen");
        let rule = Some(cli_name.to_owned());
        let recovered = checkpoint.is_some();
        let screen = if let Some(checkpoint) = checkpoint {
            assert!(row.size.is_none(), "the checkpoint gives the size");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("1.checkpoint"), checkpoint).unwrap();
            std::fs::write(folder.join("1.log"), b"facade screen log\n").unwrap();
            std::fs::write(folder.join("current"), b"1\n").unwrap();
            let screen = recover_screen(&folder, "a1", None, true, &|| {});
            assert!(screen.log.is_some(), "the checkpoint is readable");
            ScreenStart::Recovered {
                screen: Box::new(screen.screen),
                log: screen.log,
                restart_size: None,
            }
        } else {
            ScreenStart::New(folder.clone())
        };
        let (cols, rows) = match &screen {
            ScreenStart::Recovered { screen, .. } => (screen.cols(), screen.rows()),
            _ => row.size.expect("a log without a checkpoint has a size"),
        };
        let (master, cli) = test_terminal(cols, rows).unwrap();
        let status = Status {
            process: ProcessState::Running,
            pid: Some(1),
            cols: Some(cols),
            rows: Some(rows),
            ..Status::new(if recovered {
                ManagedAgentState::Unknown
            } else {
                ManagedAgentState::Starting
            })
        };
        let links = Links {
            shared: Arc::new(Shared::new(status.clone())),
            room: Arc::new(Notify::new()),
            exit: watch::channel(None).0,
            settled: watch::channel(false).0,
            output: watch::channel(()).0,
            events: Reporter::new(RunId(FIRST_RUN)).0,
            first_relay: watch::channel(None).1,
        };
        let (messages, _) = messages();
        let start = ActorStart {
            id: "a1".into(),
            status,
            master: Some(master),
            screen,
            untouched_input: !recovered,
            colors: TerminalColors::default(),
            rule,
            resume_reports: None,
            allow_auto_answer: false,
            launch_command: None,
            deliveries: messages.delivery_handle(),
            state: StateStart {
                folder: folder.clone(),
                kept: Kept::read(&folder),
                started: Instant::now(),
                process: None,
                start_slot: None,
            },
        };
        let mut actor = new_actor(start, links, recovered).unwrap();
        // Type as on the recording's system.
        actor.typist.type_as_on(row.windows);
        actor.record_state();
        let begins = if recovered {
            Begins::Recovered
        } else {
            Begins::New {
                allow_auto_answer: false,
            }
        };
        Box::pin(actor.begin(begins, TerminalColors::default())).await;
        actor.publish_state();
        let (commands, mailbox) = mpsc::channel(MAX_QUEUED_COMMANDS);
        Player {
            actor,
            cli,
            commands,
            mailbox,
            messages,
            input: Vec::new(),
            withdrawals: Vec::new(),
            _home: home,
        }
    }

    /// Lets the actor's loop run until `done`, at most until `limit`. The clock moves only while
    /// the actor waits, and stands still inside a synchronized update: a log says itself where one
    /// ended at its time limit.
    async fn run_until(&mut self, limit: Instant, done: impl Fn(&Player) -> bool) -> bool {
        loop {
            self.take_input();
            if done(self) {
                return true;
            }
            if self.is_updating() {
                return false;
            }
            tokio::select! {
                biased;
                more = self.actor.turn(&mut self.mailbox) => assert!(more, "the actor ended"),
                () = tokio::time::sleep_until(limit) => return false,
            }
        }
    }

    fn is_updating(&self) -> bool {
        let screen = self.actor.screen().screen();
        screen.synchronized_update_deadline().is_some()
    }

    async fn run_for(&mut self, time: Duration) {
        self.run_until(Instant::now() + time, |_| false).await;
    }

    /// Reads what the actor wrote since the last call.
    fn take_input(&mut self) {
        let written = self.actor.terminal.written() as usize;
        while self.input.len() < written {
            let mut bytes = vec![0; written - self.input.len()];
            let read = self.cli.read_input(&mut bytes).unwrap();
            assert!(read > 0, "the terminal closed");
            self.input.extend(&bytes[..read]);
        }
    }

    /// What was typed so far, including every symbol and Backspace.
    fn typed(&self) -> String {
        typed(&self.input)
    }

    async fn give(&mut self, input: Input) {
        let (reply, taken) = oneshot::channel();
        let command = AgentCommand::WriteInput {
            input,
            run: FIRST_RUN,
            reply,
        };
        self.commands.send(command).await.unwrap();
        self.run_for(Duration::ZERO).await;
        // Inside an update the loop does not run: the actor takes the command itself.
        if let Ok(command) = self.mailbox.try_recv() {
            assert!(self.actor.take_command(command).await);
            self.actor.end_turn().await;
        }
        taken.await.unwrap().expect("the agent takes input");
    }

    fn status(&self) -> Status {
        self.actor.links.shared.show()
    }

    /// Checks that the card shows `text` soon after record `at`.
    async fn shows_card(&mut self, at: usize, text: Option<&str>, wrong: &mut Wrong) {
        let card = |player: &Player| player.status().said.map(|said| said.text);
        let limit = Instant::now() + FOLLOWS;
        let shows = |player: &Player| card(player).as_deref() == text;
        if text.is_none() {
            // It must stay empty.
            self.run_until(limit, |player| card(player).is_some()).await;
        }
        if !self.run_until(limit, shows).await {
            let text = format!("record {at}: the card says {:?}, not {text:?}", card(self));
            wrong.push(format!("Card: {text}"));
        }
    }

    /// Draws the symbol where the cursor stands, as the CLI does once it is typed.
    async fn draw_symbol(&mut self) {
        let (col, row) = self.actor.screen().screen().cursor();
        let (col, row) = (col + 1, row + 1);
        let frame = format!("\x1b[?2026h\x1b[K{SYMBOL}\x1b[{row};{col}H\x1b[?2026l");
        feed(&mut self.actor, Record::Output(frame.as_bytes()));
        self.actor.end_turn().await;
    }
}

/// A message under way.
struct Offered<'a> {
    letter: &'a Letter,
    settled: watch::Receiver<Option<Settled>>,
    /// When the player stops waiting for it.
    limit: Instant,
    /// What stands before it in the CLI's input stream.
    before: String,
    /// Where a probe can go, before the person's later keys.
    probe_at: usize,
    /// A record actually fed after the Enter proved delivery (MSG-35).
    evidence: bool,
    /// It as it is typed, up to its Enter.
    input: String,
}

/// How far a message was typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Symbol,
    Body,
    Enter,
}

impl Letter {
    /// The text as it is typed (MSG-33): without the line breaks at its end where the CLI's rule
    /// drops them, and with a space after it unless it ends in white space.
    fn input(&self, cli_name: &str, windows: bool) -> String {
        let cli = cli_if_valid(Some(cli_name)).expect("a CLI's folder");
        let (mut text, whole) = (&*self.text, self.text.trim_end());
        if drops_final_breaks(cli, windows) && text[whole.len()..].contains(['\n', '\r']) {
            text = whole;
        }
        let space = if text.ends_with(char::is_whitespace) {
            ""
        } else {
            " "
        };
        format!("{text}{space}")
    }

    /// What the actor still writes after the row's last record.
    fn beyond(&self, last: usize) -> Option<Stage> {
        let held = [
            (self.symbol, Stage::Symbol),
            (self.body, Stage::Body),
            (self.gone, Stage::Enter),
        ];
        let beyond = held.into_iter().find(|(held, _)| *held == Some(last + 1));
        beyond.map(|(_, stage)| stage)
    }
}

impl Offered<'_> {
    /// None while it is under way, then why it failed, if it did.
    fn outcome(&self) -> Option<Option<DeliveryFailure>> {
        self.settled.borrow().as_ref().map(|settled| {
            let (Settled::Kept(message) | Settled::Withdrawn(message)) = settled;
            let delivered = message.delivery.status == DeliveryStatus::Success;
            (!delivered).then(|| message.delivery.reason.unwrap_or(DeliveryFailure::Unknown))
        })
    }

    fn early(&self) -> bool {
        !self.evidence && self.outcome() == Some(None)
    }

    /// Whether exactly this much of it was typed so far.
    fn has(&self, player: &Player, stage: Stage) -> bool {
        let typed = player.typed();
        let Some(part) = typed.strip_prefix(&self.before) else {
            return false;
        };
        match stage {
            Stage::Symbol => part == "📨",
            Stage::Body => part == self.input,
            Stage::Enter => part.strip_suffix('\r') == Some(&self.input),
        }
    }

    /// Runs the actor until it typed the message up to `stage`, or gave it up.
    async fn reach(&self, player: &mut Player, stage: Stage) -> Result<(), String> {
        let done = |player: &Player| self.has(player, stage) || self.outcome().is_some();
        player.run_until(self.limit, done).await;
        if self.has(player, stage) {
            player.run_for(STEP).await;
        }
        if self.has(player, stage) {
            return Ok(());
        }
        Err(format!(
            "held for {stage:?}: typed {:?}, outcome {:?}, state {:?}",
            player.typed(),
            self.outcome(),
            player.status().state
        ))
    }
}

/// A draft permits only its recorded probe. A question permits no keys from Facade.
struct Hands {
    /// The length of the [`keys`] written when it began.
    from: usize,
    /// The person's keys, plus any probe allowed beside the draft.
    expected: String,
}

impl Hands {
    fn off(&self, player: &Player) -> bool {
        let keys = keys(&player.input);
        keys.get(self.from..)
            .is_some_and(|rest| self.expected.starts_with(rest))
    }
}

/// The line that stands after a person typed `keys`.
fn line_after(mut line: String, keys: &str) -> String {
    for key in keys.chars() {
        match key {
            '\r' | '\x15' => line.clear(),
            '\x7f' => _ = line.pop(),
            // Escape and arrow keys count in the input stream but add no text to a draft.
            KEY => {}
            other => line.push(other),
        }
    }
    line
}

/// When each record of a recording came, in milliseconds from its start. A time after the last
/// record is the recording's end. Empty for a recording without times.
#[derive(Default)]
struct Times(BTreeMap<usize, f64>);

impl Times {
    /// Reads `record,milliseconds` lines, after a line of names.
    fn read(text: &str) -> Times {
        let time = |line: &str| {
            let (record, time) = line.trim().split_once(',')?;
            Some((record.parse().ok()?, time.parse().ok()?))
        };
        let times = text
            .lines()
            .skip(1)
            .map(|line| time(line).expect("a record's time"));
        Times(times.collect())
    }

    /// How long after record `at` the next one came.
    fn after(&self, at: usize) -> Duration {
        match (self.0.get(&at), self.0.get(&(at + 1))) {
            (Some(this), Some(next)) => Duration::from_secs_f64((next - this) / 1000.0),
            _ => STEP,
        }
    }
}

type Wrong = Vec<String>;

/// Plays `row` to its end, or to the first record that the actor's writes never reach, and checks
/// what holds for every row.
async fn play(
    cli_name: &str,
    row: &Row,
    log: &[u8],
    checkpoint: Option<Vec<u8>>,
    times: &Times,
) -> Wrong {
    let records = parse_log(log);
    assert!(row.last <= records.len(), "the log has fewer records");
    let cli = cli_if_valid(Some(cli_name)).expect("a CLI's folder");
    row.validate(cli, &records);
    let mut player = Player::start(cli_name, row, checkpoint).await;
    let mut wrong = Wrong::default();
    let whole = play_records(&mut player, cli_name, row, &records, times, &mut wrong).await;
    let typed = player.typed();
    for letter in &row.letters {
        if typed.matches(letter.text.trim_end()).count() > 1 {
            wrong.push(format!("a message went in twice: {typed:?}"));
        }
    }
    let enters = |text: &str| text.matches('\r').count();
    let person: usize = row
        .keys
        .iter()
        .map(|(_, text)| enters(&keys(text.as_bytes())))
        .sum();
    let delivered = row.letters.iter().filter(|letter| letter.result.is_none());
    if enters(&typed) > person + delivered.count() {
        wrong.push(format!("an Enter too many: {typed:?}"));
    }
    let expected = right_input(cli_name, row, &player.withdrawals);
    if whole && typed != expected {
        let text = format!("typed {typed:?}, not {expected:?}");
        if row.letters.is_empty() {
            wrong.push(text);
        } else {
            wrong.push(format!("Delivery: {text}"));
        }
    }
    wrong
}

/// The person's keys, withdrawn probes and delivered messages in their recorded order.
fn right_input(cli_name: &str, row: &Row, withdrawals: &[usize]) -> String {
    let person = row.keys.iter();
    let person = person.map(|(after, text)| (*after, typed(text.as_bytes())));
    let letters = row.letters.iter().filter(|letter| letter.result.is_none());
    let letters = letters.map(|letter| {
        let shows = letter.symbol.or(letter.body).unwrap_or(letter.after);
        let input = match letter.beyond(row.last) {
            Some(Stage::Symbol) => SYMBOL.to_string(),
            Some(Stage::Body) => letter.input(cli_name, row.windows),
            _ => letter.input(cli_name, row.windows) + "\r",
        };
        (shows, input)
    });
    // Each withdrawal precedes any keys the person gives after that record.
    let probes = withdrawals.iter().map(|&at| (at, TAKEN_BACK.to_owned()));
    let mut parts: Vec<_> = probes.chain(person).chain(letters).collect();
    parts.sort_by_key(|(at, _)| *at);
    parts.into_iter().map(|(_, text)| text).collect()
}

/// Whether the row was played whole.
async fn play_records(
    player: &mut Player,
    cli_name: &str,
    row: &Row,
    records: &[Record<'_>],
    times: &Times,
    wrong: &mut Wrong,
) -> bool {
    let mut under_way: Option<Offered<'_>> = None;
    let mut line = String::new();
    let mut hands: Option<Hands> = None;
    let mut question: Option<Hands> = None;
    // Records that show a symbol the actor did not write, and take it back.
    let mut left_out = 0..=0;
    // What a delivered message puts on the card.
    let mut sent: Option<String> = None;
    for at in 0..=row.last {
        if let Some(offered) = &mut under_way {
            let letter = offered.letter;
            if letter.first == Some(at) {
                let cli = cli_if_valid(Some(cli_name)).expect("a CLI's folder");
                let Ready::After(first) =
                    reading::before_typing(cli, &player.actor.screen().frame())
                else {
                    wrong.push(format!("record {at}: the driver asks for nothing first"));
                    return false;
                };
                let got = |player: &Player| player.input.ends_with(first.as_bytes());
                if !player.run_until(offered.limit, got).await {
                    wrong.push(format!("Delivery: record {at}: {first:?} was not written"));
                    return false;
                }
            }
            if let Some((shown, gone)) = letter.beside {
                // MSG-33. Only one symbol may follow the keys present at the offer. Hold
                // the removal frame for exactly one Backspace at that same position.
                let prefix = &offered.before[..offered.probe_at];
                if at == shown {
                    let expected = format!("{prefix}{SYMBOL}");
                    let limit = Instant::now() + BESIDE;
                    let tried = player.run_until(limit, |p| p.typed() == expected).await;
                    if tried {
                        if let Some(hands) = &mut hands {
                            hands.expected.push('\x7f');
                        }
                    } else {
                        if player.typed() != prefix {
                            let typed = player.typed();
                            wrong.push(format!("Delivery: record {at}: unexpected keys {typed:?}"));
                            return false;
                        }
                        left_out = shown..=gone;
                        if let Some(hands) = &mut hands {
                            assert_eq!(hands.expected.pop(), Some(SYMBOL));
                        }
                    }
                } else if at == gone && !left_out.contains(&at) {
                    let expected = format!("{prefix}{TAKEN_BACK}");
                    let withdrawn = |p: &Player| p.typed() == expected;
                    if !player.run_until(offered.limit, withdrawn).await {
                        let text = "expected one symbol and one Backspace beside the draft";
                        let typed = player.typed();
                        wrong.push(format!("Delivery: record {at}: {text}, got {typed:?}"));
                        return false;
                    }
                    player.withdrawals.push(at);
                    offered.before.insert_str(offered.probe_at, TAKEN_BACK);
                }
            }
            if !left_out.contains(&at) {
                let stages = [
                    (letter.symbol.or(letter.body), Stage::Symbol),
                    (letter.body, Stage::Body),
                    (letter.enter.or(letter.gone), Stage::Enter),
                ];
                for (gate, stage) in stages {
                    if gate != Some(at) {
                        continue;
                    }
                    let reached = offered.reach(player, stage).await;
                    if offered.early() {
                        wrong.push(format!("record {at}: {TOO_EARLY}"));
                        return false;
                    }
                    if let Err(text) = reached {
                        wrong.push(format!("Delivery: record {at}: {text}"));
                        return false;
                    }
                    if stage == Stage::Enter && letter.works.is_some() {
                        assert!(
                            !player.actor.state.native_working(),
                            "already working at Enter"
                        );
                    }
                    if stage == Stage::Symbol && letter.symbol.is_none() {
                        player.draw_symbol().await;
                    }
                }
            }
        }
        if let Some((_, state)) = row.state.iter().find(|(after, _)| *after == at) {
            if question.as_ref().is_some_and(|hands| !hands.off(player)) {
                let text = format!("record {at}: Facade typed while a question showed");
                wrong.push(text);
                return false;
            }
            // From before the record that shows it: a key may answer that very frame.
            question = (*state == ManagedAgentState::WaitingForYou).then(|| Hands {
                from: keys(&player.input).len(),
                expected: String::new(),
            });
        }
        if at > 0 && !left_out.contains(&at) {
            if under_way.as_ref().is_some_and(Offered::early) {
                wrong.push(format!("record {at}: {TOO_EARLY}"));
                return false;
            }
            let proves_delivery = under_way.as_ref().is_some_and(|offered| {
                let letter = offered.letter;
                !offered.evidence && [letter.works, letter.gone].contains(&Some(at))
            });
            if proves_delivery && !under_way.as_ref().unwrap().has(player, Stage::Enter) {
                wrong.push(format!("record {at}: no Enter before delivery evidence"));
                return false;
            }
            feed(&mut player.actor, records[at - 1]);
            if proves_delivery {
                under_way.as_mut().unwrap().evidence = true;
            }
            player.actor.end_turn().await;
            player.run_for(times.after(at)).await;
        }
        for (_, text) in row.keys.iter().filter(|(after, _)| *after == at) {
            if line.is_empty() {
                hands = Some(Hands {
                    from: keys(&player.input).len(),
                    expected: String::new(),
                });
            }
            line = line_after(line, &keys(text.as_bytes()));
            for hands in hands.iter_mut().chain(&mut question) {
                hands.expected.push_str(&keys(text.as_bytes()));
            }
            let bytes = if row.windows {
                text.replace('\r', CONSOLE_ENTER)
            } else {
                text.clone()
            };
            player.give(Input::Raw(bytes.into_bytes())).await;
            player.run_for(STEP).await;
            if line.is_empty() {
                hands = None;
            }
        }
        for letter in row.letters.iter().filter(|letter| letter.after == at) {
            assert!(under_way.is_none(), "one message at a time");
            let (kept, settled) = post_new(&player.messages, message(0, "a1"));
            let deadline = Instant::now() + DELIVERY_LIMIT;
            let submission = Submission {
                text: letter.text.clone(),
                sender: Sender::person(),
            };
            // Keys that come while it waits go before it.
            let shows = letter.symbol.or(letter.body);
            let ahead = row
                .keys
                .iter()
                .filter(|(after, _)| *after > at && shows.is_none_or(|shows| *after < shows))
                .map(|(_, text)| typed(text.as_bytes()));
            let mut before = player.typed();
            let probe_at = before.len();
            before.extend(ahead);
            if letter.beside.is_some()
                && let Some(hands) = &mut hands
            {
                hands.expected.push(SYMBOL);
            }
            let typing =
                MessageTyping::new(letter.text.clone(), number(&kept), deadline, submission);
            player.give(Input::Message(typing)).await;
            under_way = Some(Offered {
                letter,
                settled,
                limit: Instant::now() + GIVE_UP,
                before,
                probe_at,
                evidence: false,
                input: letter.input(cli_name, row.windows),
            });
        }
        if let Some(offered) = &under_way {
            let beyond = offered.letter.beyond(row.last).filter(|_| at == row.last);
            if let Some(stage) = beyond {
                if let Err(text) = offered.reach(player, stage).await {
                    let text = format!("the end: {text}");
                    wrong.push(format!("Delivery: {text}"));
                }
                if stage == Stage::Enter {
                    // The message still stands there: it must not count as delivered.
                    player.run_for(FOLLOWS).await;
                }
            } else if at == row.last {
                player
                    .run_until(offered.limit, |_| offered.outcome().is_some())
                    .await;
            }
            if offered.early() {
                wrong.push(format!("record {at}: {TOO_EARLY}"));
                return false;
            }
            // Keep a truncated letter under observation through the last card and state waits.
            if beyond.is_none()
                && let Some(outcome) = offered.outcome()
            {
                if outcome != offered.letter.result {
                    wrong.push(format!(
                        "Delivery: record {at}: the message ended in {outcome:?}, not {:?}",
                        offered.letter.result
                    ));
                }
                if outcome.is_none() {
                    sent = Some(display_line(&offered.letter.text, 1024));
                }
                under_way = None;
            } else if beyond.is_none() && at == row.last {
                let text = format!("record {at}: the message is still under way");
                wrong.push(format!("Delivery: {text}"));
            }
        }
        // Inside an update the clock stands still, so the card is looked at once it closed.
        if !player.is_updating()
            && let Some(text) = sent.take()
        {
            player.shows_card(at, Some(&text), wrong).await;
        }
        for (_, text) in row.card.iter().filter(|(after, _)| *after == at) {
            player.shows_card(at, text.as_deref(), wrong).await;
        }
        for (_, state) in row.state.iter().filter(|(after, _)| *after == at) {
            let limit = Instant::now() + FOLLOWS;
            let shows = |player: &Player| player.status().state == *state;
            if !player.run_until(limit, shows).await {
                let now = player.status().state;
                let text = format!("record {at}: the state is {now:?}, not {state:?}");
                wrong.push(format!("State: {text}"));
            }
        }
        if under_way.as_ref().is_some_and(Offered::early) {
            wrong.push(format!("record {at}: {TOO_EARLY}"));
            return false;
        }
        for (hands, when) in [
            (&hands, "while the person's line stands"),
            (&question, "while a question shows"),
        ] {
            if hands.as_ref().is_some_and(|hands| !hands.off(player)) {
                let typed = player.typed();
                wrong.push(format!("record {at}: Facade typed {when}: {typed:?}"));
                return false;
            }
        }
    }
    if sent.is_some() {
        let text = "the row ends inside an update, so the card was not checked";
        wrong.push(format!("Card: {text}"));
    }
    if row.stops {
        let exit = ProcessExit {
            code: Some(0),
            signal: None,
            reason: None,
            at: "2026-12-28T00:00:00.000Z".into(),
        };
        let stopped = AgentCommand::ProcessExited {
            run: FIRST_RUN,
            exit,
            stopped: true,
            stopped_by: None,
        };
        assert!(player.actor.take_command(stopped).await);
        player.actor.end_turn().await;
        player.run_for(FOLLOWS).await;
        let status = player.status();
        let how = status.state_detail.and_then(|detail| detail.how);
        if (status.state, how) != (ManagedAgentState::Ended, Some(HowEnded::Stopped)) {
            let text = format!("the end: the state is {:?}, {how:?}", status.state);
            wrong.push(format!("State: {text}"));
        }
    }
    true
}

fn present(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(err) => panic!("{}: {err}", path.display()),
    }
}

/// An absent companion file is optional. An unreadable one is a broken recording.
fn read_case(cases: &Path, relative: &Path) -> Option<Vec<u8>> {
    assert!(
        relative
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    );
    let path = cases.join(relative);
    if !present(&path) {
        return None;
    }
    let file = path.canonicalize().unwrap();
    assert!(file.starts_with(cases), "outside cases: {}", file.display());
    Some(std::fs::read(file).unwrap())
}

impl Row {
    fn validate(&self, cli: &Cli, records: &[Record<'_>]) {
        assert!(self.last > 0);
        assert!(self.card.iter().all(|(at, _)| *at <= self.last));
        assert!(self.state.iter().all(|(at, _)| *at <= self.last));
        assert!(self.keys.iter().all(|(at, _)| *at <= self.last));
        for letter in &self.letters {
            assert!(letter.after <= self.last);
            assert!(letter.first.is_none_or(|at| at <= self.last));
            assert!(letter.enter.is_none_or(|at| at <= self.last));
            for at in [letter.works, letter.gone].into_iter().flatten() {
                if at <= self.last {
                    assert!(
                        at > 0
                            && matches!(records[at - 1], Record::Output(bytes) if !bytes.is_empty()),
                        "delivery evidence must be nonempty output at {at}"
                    );
                }
            }
            let mut previous = letter.after;
            let gates = [
                letter.first,
                letter.symbol,
                letter.body,
                letter.enter,
                letter.gone,
            ];
            for at in gates.into_iter().flatten() {
                assert!(previous < at && at <= self.last + 1, "invalid gate {at}");
                previous = at;
            }
            if let Some((shown, gone)) = letter.beside {
                assert!(letter.after < shown && shown < gone && gone <= self.last);
                assert!(gone < letter.symbol.or(letter.body).unwrap_or(self.last + 1));
            }
            if let Some(at) = letter.works {
                let enter = letter.enter.expect("work requires an explicit Enter gate");
                assert!(letter.body.is_some() && enter <= at && at <= self.last);
                assert!(
                    letter
                        .gone
                        .is_none_or(|gone| at < gone && gone <= self.last)
                );

                // A report that began before Enter cannot confirm this send. Parse only the
                // response, including any report split across several output records.
                let mut screen = facade_screen::Screen::new(80, 24, 0);
                let first = (enter..=at).find(|&i| {
                    let Record::Output(bytes) = records[i - 1] else {
                        return false;
                    };
                    let mut working = false;
                    screen.feed_observing(bytes, &mut |event| {
                        if let facade_screen::FeedEvent::Status {
                            event: facade_screen::StatusEvent::Report(report),
                            screen,
                            ..
                        } = event
                            && report.state == Some(facade_screen::ReportedState::Working)
                        {
                            let work = Report::Working(report.text.clone());
                            working |=
                                reading::on_report(cli, &work, &screen.view().into()).is_none();
                        }
                    });
                    working
                });
                assert_eq!(
                    first,
                    Some(at),
                    "expected the first work report after Enter"
                );
            }
        }
    }
}

async fn judge(cli_name: &str, cases: &Path, row: &Row) -> Vec<String> {
    let log = PathBuf::from(format!("{}.log", row.log));
    let checkpoint = read_case(cases, &log.with_extension("checkpoint"));
    let times = read_case(cases, &log.with_extension("times.csv"))
        .map(|bytes| Times::read(std::str::from_utf8(&bytes).unwrap()))
        .unwrap_or_default();
    let log = read_case(cases, &log).expect("missing replay log");
    play(cli_name, row, &log, checkpoint, &times).await
}

/// Plays every row of one CLI and returns those that are wrong.
fn play_cli(folder: &Path) -> Vec<String> {
    let cli_name = folder.file_name().unwrap().to_str().unwrap();
    let cases = folder.join("cases");
    let rows = read_case(&cases, Path::new("replays.json")).unwrap();
    let rows: Vec<Row> =
        serde_json::from_slice(&rows).unwrap_or_else(|err| panic!("{cli_name}: {err}"));
    assert!(!rows.is_empty(), "{cli_name}: empty replays.json");
    let mut wrong = Vec::new();
    for row in &rows {
        let played = std::panic::catch_unwind(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .start_paused(true)
                .build()
                .unwrap()
                .block_on(judge(cli_name, &cases, row))
        });
        let found = played.unwrap_or_else(|panic| {
            let text = panic.downcast_ref::<String>().cloned();
            let text = text.or_else(|| panic.downcast_ref::<&str>().map(|&text| text.into()));
            vec![format!("panicked: {}", text.unwrap_or_default())]
        });
        wrong.extend(
            found
                .iter()
                .map(|text| format!("{cli_name}, {}: {text}", row.name)),
        );
    }
    wrong
}

/// START-42, MSG-28. Plays each row of `starts.json` until the prompt goes. That is after the row's
/// last record, the first with the input box, even if the CLI reports Idle before or under a
/// question.
#[tokio::test(start_paused = true)]
async fn start_42_the_prompt_waits_for_the_input_box_in_recorded_starts() {
    let drivers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../drivers/src");
    let mut played = 0;
    for cli in catalog().clis() {
        let Ok(cases) = drivers.join(cli.name()).join("cases").canonicalize() else {
            continue;
        };
        let rows = read_case(&cases, Path::new("starts.json"));
        let rows = rows.map(|rows| serde_json::from_slice::<Vec<Row>>(&rows).unwrap());
        for row in rows.unwrap_or_default() {
            let read = |kind| read_case(&cases, Path::new(&format!("{}.{kind}", row.log)));
            let times =
                read("times.csv").map(|times| Times::read(std::str::from_utf8(&times).unwrap()));
            let (times, log) = (times.unwrap_or_default(), read("log").unwrap());
            let mut player = Player::start(cli.name(), &row, None).await;
            let (ready, mut let_go) = oneshot::channel();
            let text = "a first task".into();
            let waits = AgentCommand::AwaitPrompt { text, ready };
            assert!(player.actor.take_command(waits).await);
            let mut last = 0;
            for (at, record) in (1..).zip(parse_log(&log)) {
                feed(&mut player.actor, record);
                player.actor.end_turn().await;
                player.run_for(times.after(at)).await;
                last = at;
                if let_go.try_recv().is_ok() {
                    break;
                }
            }
            assert_eq!(last, row.last, "{}, {}", cli.name(), row.name);
            played += 1;
        }
    }
    assert!(played > 0);
}

/// Plays every row in the drivers' folders and reports all differences together.
#[test]
fn every_recording_gives_its_right_values() {
    let cases = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../drivers/src")
        .canonicalize()
        .unwrap();
    let folders: Vec<PathBuf> = std::fs::read_dir(&cases)
        .unwrap()
        .map(Result::unwrap)
        .filter(|entry| entry.file_type().unwrap().is_dir())
        .map(|entry| entry.path())
        .filter(|folder| {
            let dir = folder.join("cases");
            if !present(&dir) {
                return false;
            }
            assert_eq!(dir.canonicalize().unwrap(), dir);
            present(&dir.join("replays.json"))
        })
        .collect();
    assert!(!folders.is_empty(), "no replay rows in {}", cases.display());
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let playing: Vec<_> = folders
            .iter()
            .map(|folder| scope.spawn(|| play_cli(folder)))
            .collect();
        playing
            .into_iter()
            .flat_map(|cli| cli.join().unwrap())
            .collect()
    });
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
