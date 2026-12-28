//! Keeps agent records, agent and message numbers, messages, guests and editor windows in
//! `$FACADE_HOME/framework/facade.db`, with SQLite in WAL mode and `synchronous=FULL`.
//!
//! The daemon alone holds the connection. Other modules use table handles and cannot start their
//! own transactions. Each call blocks the calling thread. Before waiting for the connection, the
//! store calls `blocking_in_place` so Tokio's multithreaded runtime can run other tasks on another
//! thread. Callers need no wrapper. The store uses one transaction for each write that spans
//! tables, such as saving an agent with its initial prompt or deleting an agent or Guest with its
//! inbox. When settling a message, it writes the result in the same transaction only if the caller
//! is still present.
//!
//! The first open creates the schema, seeds the counters and records this machine's ID in one
//! transaction. Agent numbers start above every agent the keeper holds. A CLI the keeper holds
//! without a record belongs to a start or removal that was cut short, or to a store that was lost,
//! and recovery stops it.
//!
//! An exit's reason is kept by name, and a name this build does not know reads as unknown. A rule
//! or session this build cannot read leaves the agent without it and the row as it is. A row that
//! cannot be read at all is logged and skipped, and its ID still keeps the run, screen files and
//! session files that go with it from cleanup. A database that cannot be read stops the start.

mod guests;
mod integrations;
mod machines;
mod messages;
mod native_relays;
pub mod saved;
mod windows;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use facade_base::model::message::{Message, MessageRef};
use facade_base::process::{EndReason, ProcessExit, ProcessIdentity};
use facade_base::task::blocking_in_place;
use facade_base::{files, process};
use facade_kernel::interface::entries::LaunchOptions;
use rusqlite::config::DbConfig;
use rusqlite::{Connection, Row, params};

use crate::records::{log, time_limits};

pub(crate) use guests::{GuestRecord, GuestTable};
pub(crate) use machines::{
    MachineObservation, MachineTable, SavedConnection, SavedReader, SavedSsh,
};
pub(crate) use messages::{
    CommandRequest, Gone, InboxPage, Kept, KeptMessage, MessageTable, SendRoute, SendRouteBinding,
    Settlement, Withdrawal, number_of,
};
pub(crate) use native_relays::{NativeRelayBinding, NativeRelayTable};

/// The schema version written to SQLite's `user_version` after migration.
pub(crate) const SCHEMA_VERSION: i64 = 10;
/// The oldest schema version used by a released build. New stores start with this version's tables.
const OLDEST_VERSION: i64 = 7;
const FILE_NAME: &str = "facade.db";

const SCHEMA: &str = "
	CREATE TABLE numbers (next INTEGER NOT NULL);
	CREATE TABLE message_numbers (next INTEGER NOT NULL);
	CREATE TABLE agents (
		agent_id TEXT PRIMARY KEY,
		name TEXT NOT NULL,
		cli TEXT NOT NULL,
		cwd TEXT NOT NULL,
		pid INTEGER NOT NULL,
		created_at TEXT NOT NULL,
		exit_code INTEGER,
		exit_signal TEXT,
		exit_at TEXT,
		exit_reason TEXT,
		rule TEXT,
		session TEXT,
		creator TEXT,
		creator_machine_id TEXT,
		start_machine_id TEXT NOT NULL,
		start_window_id TEXT,
		root TEXT NOT NULL,
		root_machine_id TEXT NOT NULL,
		yolo INTEGER NOT NULL,
		request_id TEXT,
		prompt INTEGER,
		result_message_id TEXT,
		result_message_machine_id TEXT,
		location_id TEXT NOT NULL,
		location_machine_id TEXT,
		location_window_id TEXT,
		started_at TEXT,
		run_auth_version INTEGER,
		run_auth_birth TEXT,
		run_credential_digest BLOB,
		creation_source TEXT,
		launch_options TEXT,
		launch_command TEXT,
		creator_stop TEXT
	);
	CREATE TABLE agent_removals (agent_id TEXT PRIMARY KEY, expired INTEGER NOT NULL);
	CREATE TABLE machine (
		singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
		machine_id TEXT NOT NULL,
		name TEXT NOT NULL
	);
";

#[cfg(feature = "perf")]
pub(crate) fn perf_number<T: std::str::FromStr>(name: &str) -> anyhow::Result<Option<T>> {
    match std::env::var(name) {
        Ok(value) => value
            .parse()
            .map(Some)
            .map_err(|_| anyhow::anyhow!("{name} has an invalid numeric value")),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(err) => Err(anyhow::anyhow!("could not read {name}: {err}")),
    }
}

/// An agent's lasting record. Its checkpoint and screen log keep its title and terminal size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentRecord {
    pub(crate) agent_id: String,
    pub(crate) name: String,
    pub(crate) cli: String,
    pub(crate) cwd: String,
    pub(crate) pid: u32,
    pub(crate) run_birth: Option<String>,
    pub(crate) created_at: String,
    pub(crate) exit: Option<ProcessExit>,
    /// The CLI rule the agent was started by, by name: proof that its start used that rule, which
    /// `cli` alone is not.
    pub(crate) rule: Option<String>,
    /// The session its CLI last reported.
    pub(crate) session: Option<String>,
    /// The agent that started it, none where the person did.
    pub(crate) creator: Option<String>,
    pub(crate) creator_machine_id: Option<String>,
    pub(crate) start_machine_id: String,
    /// The first agent of its creation tree.
    pub(crate) root: String,
    pub(crate) root_machine_id: String,
    /// Its run's YOLO.
    pub(crate) yolo: bool,
    /// The creator's own ID of its start, where it gave one: the same ID within the hour answers
    /// this agent again.
    pub(crate) request_id: Option<String>,
    /// The number of its start's prompt, which a repeated start answers again. The result the
    /// prompt owes, where it owes one, has the next number.
    pub(crate) prompt: Option<u64>,
    /// Its location's ID: the location its folder is, or the innermost one its folder is inside.
    pub(crate) location_id: String,
}

/// A request is scoped to its caller and the machine holding the start.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct StartKey {
    pub(crate) machine_id: String,
    pub(crate) agent_id: Option<String>,
    pub(crate) request_id: String,
}

/// The record and the receipts kept for a repeated start.
pub(crate) struct KeptStart {
    pub(crate) agent_id: String,
    pub(crate) prompt: Option<u64>,
    pub(crate) result: Option<MessageRef>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum CreationSource {
    Agent,
    CommandLine,
    VsCode,
}

impl CreationSource {
    fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::CommandLine => "command_line",
            Self::VsCode => "vs_code",
        }
    }
}

pub(crate) struct InitialLaunch<'a> {
    pub(crate) source: CreationSource,
    pub(crate) options: &'a LaunchOptions,
    pub(crate) relay: &'a RelayRunRecord,
    pub(crate) command: Option<&'a str>,
}

#[derive(Default)]
pub(crate) struct LaunchDetails {
    pub(crate) started_at: Option<String>,
    pub(crate) source: Option<CreationSource>,
    pub(crate) options: Option<LaunchOptions>,
    /// The native session name Facade last read for the agent's session (DAPI-17, DAPI-22).
    pub(crate) session_name: Option<String>,
}

/// The SQL projection keeps the launch options encoded until the connection is unlocked.
struct StoredLaunchDetails {
    started_at: Option<String>,
    source: Option<CreationSource>,
    options: Option<String>,
    session_name: Option<String>,
}

impl StoredLaunchDetails {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        let source: Option<String> = row.get(1)?;
        let creator: Option<String> = row.get(3)?;
        let start_window: Option<String> = row.get(4)?;
        let start_machine: Option<String> = row.get(5)?;
        let source = match source.as_deref() {
            Some("agent") => Some(CreationSource::Agent),
            Some("command_line") => Some(CreationSource::CommandLine),
            Some("vs_code") => Some(CreationSource::VsCode),
            None if creator.is_some() => Some(CreationSource::Agent),
            None if start_window.is_some() => Some(CreationSource::VsCode),
            None if start_machine.is_some() => Some(CreationSource::CommandLine),
            _ => None,
        };
        Ok(Self {
            started_at: row.get(0)?,
            source,
            options: row.get(2)?,
            session_name: row.get::<_, Option<String>>(6).ok().flatten(),
        })
    }

    fn decode(self) -> LaunchDetails {
        LaunchDetails {
            started_at: self.started_at,
            source: self.source,
            options: self
                .options
                .and_then(|data| serde_json::from_str(&data).ok()),
            session_name: self.session_name,
        }
    }
}

/// The run identity retained for a reconnecting relay. It is never part of an agent view.
pub(crate) struct RelayRunRecord {
    pub(crate) process: ProcessIdentity,
    pub(crate) digest: Option<[u8; 32]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RemovalCause {
    Expired,
    Removed,
}

/// The store as the daemon's start reads it.
pub(crate) struct OpenedStore {
    pub(crate) store: Arc<Store>,
    pub(crate) machine_id: String,
    pub(crate) machine_name: String,
    /// Every record this build can read.
    pub(crate) records: Vec<AgentRecord>,
    /// Every agent ID in the table, also of the rows this build cannot read.
    pub(crate) agent_ids: HashSet<String>,
}

/// `facade.db`, with its one connection.
pub(crate) struct Store {
    connection: Mutex<Connection>,
    native_relay_scope: Option<String>,
    #[cfg(test)]
    connection_locks: AtomicUsize,
}

impl Store {
    /// Opens the store in `framework`, initializing it the first time with agent numbers above every
    /// agent in `held`, the CLIs the keeper holds. Blocks. A database that cannot be read fails.
    pub(crate) fn open(framework: &Path, held: &[String]) -> anyhow::Result<OpenedStore> {
        let path = framework.join(FILE_NAME);
        make_private(framework, &path).map_err(|err| {
            anyhow::anyhow!("could not make {} private: {err}", framework.display())
        })?;
        let mut connection = Connection::open(&path)
            .map_err(|err| anyhow::anyhow!("could not open {}: {err}", path.display()))?;
        let unreadable =
            |err: rusqlite::Error| anyhow::anyhow!("could not read {}: {err}", path.display());
        // Leave a rejected store's committed WAL in place when this connection closes.
        connection
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .map_err(unreadable)?;
        let (has_tables, version): (bool, i64) = connection
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table'),
                        (SELECT user_version FROM pragma_user_version)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(unreadable)?;
        anyhow::ensure!(
            !has_tables || version >= OLDEST_VERSION,
            "Facade Framework cannot open {}. The database uses an unsupported format from an early \
             development build.",
            path.display()
        );
        connection
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)
            .map_err(unreadable)?;
        let mode: String = connection
            .pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))
            .map_err(unreadable)?;
        anyhow::ensure!(
            mode.eq_ignore_ascii_case("wal"),
            "could not use write-ahead logging for {}: SQLite chose {mode}",
            path.display()
        );
        connection
            .pragma_update(None, "synchronous", "FULL")
            .map_err(unreadable)?;
        // The store sets the same page-cache target on every platform (ARCH-3, STORE-2).
        let cache_kib = 2_000;
        #[cfg(feature = "perf")]
        let cache_kib = {
            let measured: Option<i32> = perf_number("FACADE_PERF_SQLITE_CACHE_KIB")?;
            anyhow::ensure!(
                measured.is_none_or(|kib| kib > 0),
                "FACADE_PERF_SQLITE_CACHE_KIB must be positive"
            );
            measured.unwrap_or(cache_kib)
        };
        connection
            .pragma_update(None, "cache_size", -cache_kib)
            .map_err(unreadable)?;
        if has_tables {
            migrate(&mut connection)
                .map_err(|err| anyhow::anyhow!("could not migrate {}: {err}", path.display()))?;
        } else {
            initialize(&mut connection, held)
                .map_err(|err| anyhow::anyhow!("could not initialize {}: {err}", path.display()))?;
        }
        let (machine_id, machine_name) = connection
            .query_row(
                "SELECT machine_id, name FROM machine WHERE singleton = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(unreadable)?;
        let (records, agent_ids) = read_records(&connection).map_err(unreadable)?;
        Ok(OpenedStore {
            store: Arc::new(Store {
                connection: Mutex::new(connection),
                native_relay_scope: process::birth_scope().ok(),
                #[cfg(test)]
                connection_locks: AtomicUsize::new(0),
            }),
            machine_id,
            machine_name,
            records,
            agent_ids,
        })
    }

    fn lock_connection(&self) -> MutexGuard<'_, Connection> {
        let connection = self.connection.lock().unwrap();
        #[cfg(test)]
        self.connection_locks.fetch_add(1, Ordering::Relaxed);
        connection
    }

    /// Runs `work` in one transaction and commits it. Blocks.
    fn transaction<T>(
        &self,
        what: impl FnOnce() -> String,
        work: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> anyhow::Result<T> {
        blocking_in_place(|| {
            let mut connection = self.lock_connection();
            let done = connection.transaction().and_then(|transaction| {
                let value = work(&transaction)?;
                let committing = facade_base::perf_now!();
                transaction.commit()?;
                facade_base::perf_count!(
                    "sqlite.commit",
                    facade_base::perf::now_ns().saturating_sub(committing)
                );
                Ok(value)
            });
            done.map_err(|err| anyhow::anyhow!("could not {}: {err}", what()))
        })
    }

    /// Runs one statement's `work` on the connection. Blocks.
    fn with<T>(
        &self,
        what: impl FnOnce() -> String,
        work: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> anyhow::Result<T> {
        blocking_in_place(|| {
            let connection = self.lock_connection();
            // A measurement build counts a statement that changed rows as a commit, timed with it.
            #[cfg(feature = "perf")]
            let (changes, began) = (connection.total_changes(), facade_base::perf::now_ns());
            let result = work(&connection);
            #[cfg(feature = "perf")]
            if connection.total_changes() != changes {
                facade_base::perf::count(
                    "sqlite.commit",
                    facade_base::perf::now_ns().saturating_sub(began),
                );
            }
            result.map_err(|err| anyhow::anyhow!("could not {}: {err}", what()))
        })
    }

    /// Releases SQLite's unused pager memory. Blocks.
    pub(super) fn release_cache(&self) -> anyhow::Result<()> {
        self.with(
            || "release unused database cache".to_owned(),
            Connection::release_memory,
        )
    }

    /// Returns a handle to the table that allocates agent numbers.
    pub(super) fn number_table(self: &Arc<Self>) -> NumberTable {
        NumberTable(self.clone())
    }

    pub(crate) fn agent_table(self: &Arc<Self>) -> AgentTable {
        AgentTable(self.clone())
    }

    pub(crate) fn machine_table(self: &Arc<Self>) -> MachineTable {
        MachineTable::new(self.clone())
    }

    pub(crate) fn message_table(self: &Arc<Self>) -> MessageTable {
        MessageTable::new(self.clone())
    }

    pub(crate) fn guest_table(self: &Arc<Self>) -> GuestTable {
        GuestTable::new(self.clone())
    }

    pub(crate) fn native_relay_table(self: &Arc<Self>) -> NativeRelayTable {
        NativeRelayTable::new(self.clone())
    }

    /// Makes every later write fail, as a store that cannot be written does, until it is turned
    /// off again. For tests.
    #[cfg(test)]
    pub(crate) fn set_read_only(&self, read_only: bool) {
        self.connection
            .lock()
            .unwrap()
            .pragma_update(None, "query_only", read_only)
            .unwrap();
    }

    /// Damages the store with `sql` so that later reads fail. For tests.
    #[cfg(test)]
    pub(crate) fn damage(&self, sql: &str) {
        self.connection.lock().unwrap().execute_batch(sql).unwrap();
    }

    /// A store in memory, as an empty `facade.db` starts, for tests that need no file.
    #[cfg(test)]
    pub(crate) fn in_memory() -> Arc<Store> {
        let mut connection = Connection::open_in_memory().unwrap();
        initialize(&mut connection, &[]).unwrap();
        Arc::new(Store {
            connection: Mutex::new(connection),
            native_relay_scope: process::birth_scope().ok(),
            connection_locks: AtomicUsize::new(0),
        })
    }

    #[cfg(test)]
    pub(crate) fn count_selects(&self) -> Arc<AtomicUsize> {
        use rusqlite::trace::{TraceEvent, TraceEventCodes};

        let selects = Arc::new(AtomicUsize::new(0));
        let counted = selects.clone();
        self.connection
            .lock()
            .unwrap()
            .trace_v2(
                TraceEventCodes::SQLITE_TRACE_STMT,
                Some(move |event: TraceEvent<'_>| {
                    if let TraceEvent::Stmt(_, sql) = event
                        && sql.trim_start().starts_with("SELECT ")
                    {
                        counted.fetch_add(1, Ordering::Relaxed);
                    }
                }),
            )
            .unwrap();
        selects
    }

    #[cfg(test)]
    pub(crate) fn connection_locks(&self) -> usize {
        self.connection_locks.load(Ordering::Relaxed)
    }
}

/// A handle to agent records and the reasons for agent removals. Every method blocks.
pub(crate) struct AgentTable(Arc<Store>);

impl AgentTable {
    /// Commits agent `agent_id`'s new name. Blocks.
    pub(crate) fn rename(&self, agent_id: &str, name: &str) -> anyhow::Result<()> {
        self.0.with(
            || format!("save the name of {agent_id}"),
            |connection| {
                connection.execute(
                    "UPDATE agents SET name = ?1 WHERE agent_id = ?2",
                    [name, agent_id],
                )
            },
        )?;
        Ok(())
    }

    /// Commits a new agent record and its initial members together. Blocks.
    #[cfg(test)]
    pub(crate) fn insert(&self, record: &AgentRecord) -> anyhow::Result<()> {
        self.insert_launch(record, None)
    }

    pub(crate) fn insert_launch(
        &self,
        record: &AgentRecord,
        launch: Option<&InitialLaunch<'_>>,
    ) -> anyhow::Result<()> {
        self.0.transaction(
            || format!("save the record of {}", record.agent_id),
            |connection| {
                insert_record(connection, record)?;
                if let Some(launch) = launch {
                    write_launch(connection, &record.agent_id, launch)?;
                }
                Ok(())
            },
        )
    }

    /// Commits a new agent record with its start's prompt, in one transaction: the prompt takes the
    /// next message number, and where it `owes_result`, the number after it is kept for its result.
    /// Returns the numbered prompt and its result's number. Blocks.
    #[cfg(test)]
    pub(crate) fn insert_with_prompt(
        &self,
        record: &AgentRecord,
        prompt: &Message,
        owes_result: bool,
        reserved: Option<&MessageRef>,
    ) -> anyhow::Result<(Message, Option<MessageRef>)> {
        self.insert_launch_with_prompt(record, prompt, owes_result, reserved, None)
    }

    pub(crate) fn insert_launch_with_prompt(
        &self,
        record: &AgentRecord,
        prompt: &Message,
        owes_result: bool,
        reserved: Option<&MessageRef>,
        launch: Option<&InitialLaunch<'_>>,
    ) -> anyhow::Result<(Message, Option<MessageRef>)> {
        let reserved = reserved
            .map(|reference| {
                messages::result_number(reference)
                    .map(|number| (reference.machine_id.as_str(), number))
            })
            .transpose()?;
        self.0.transaction(
            || format!("save the record of {} with its prompt", record.agent_id),
            |transaction| {
                insert_record(transaction, record)?;
                if let Some(launch) = launch {
                    write_launch(transaction, &record.agent_id, launch)?;
                }
                let prompt = messages::insert(transaction, prompt)?;
                let number = number_of(&prompt);
                transaction.execute(
                    "UPDATE agents SET prompt = ?1 WHERE agent_id = ?2",
                    params![number as i64, record.agent_id],
                )?;
                let owed = owes_result
                    .then(|| messages::owe_result(transaction, number, reserved))
                    .transpose()?;
                if let Some(reference) = &owed {
                    transaction.execute(
                        "UPDATE agents SET result_message_id = ?1, result_message_machine_id = ?2 WHERE agent_id = ?3",
                        params![reference.message_id, reference.machine_id, record.agent_id],
                    )?;
                }
                Ok((prompt, owed))
            },
        )
    }

    /// Finds the original start record and receipt for `key` within the past hour. Calculates the
    /// cutoff before waiting for the connection, so the wait does not count against the hour.
    pub(crate) fn find_start(&self, key: &StartKey) -> anyhow::Result<Option<KeptStart>> {
        let since = time_limits::an_hour_ago();
        self.0.with(
            || "read a repeated start".to_string(),
            |connection| {
                let mut statement = connection.prepare(
                    "SELECT agent_id, prompt, result_message_id, result_message_machine_id FROM agents
                     WHERE request_id = ?1 AND creator IS ?2 AND start_machine_id = ?3
                     AND created_at >= ?4 ORDER BY created_at LIMIT 1",
                )?;
                let mut rows = statement.query(params![key.request_id, key.agent_id, key.machine_id, since])?;
                let Some(row) = rows.next()? else { return Ok(None); };
                let prompt: Option<i64> = row.get(1)?;
                let result: Option<String> = row.get(2)?;
                let machine: Option<String> = row.get(3)?;
                let reference = result.zip(machine).map(|(message_id, machine_id)| MessageRef { machine_id, message_id });
                Ok(Some(KeptStart {
                    agent_id: row.get(0)?,
                    prompt: prompt.map(|number| number as u64),
                    result: reference,
                }))
            },
        )
    }

    /// Commits the first exit and any notice for a local creator together. Blocks.
    pub(crate) fn record_exit(
        &self,
        agent_id: &str,
        exit: &ProcessExit,
        notice: Option<&Message>,
    ) -> anyhow::Result<(bool, Option<Message>)> {
        #[cfg(debug_assertions)]
        if facade_base::test_points::failing_for_test("fail-exit-commit") {
            facade_base::test_points::mark_for_test("failed-exit-commit");
            anyhow::bail!("the exit store is temporarily unavailable");
        }
        self.0.transaction(
            || format!("save the exit of {agent_id}"),
            |transaction| {
                if !write_exit(transaction, agent_id, None, exit)? {
                    return Ok((false, None));
                }
                let notice = match notice {
                    Some(notice) if messages::recipient_there(transaction, &notice.to)? => {
                        Some(messages::insert(transaction, notice)?)
                    }
                    _ => None,
                };
                Ok((true, notice))
            },
        )
    }

    /// Commits the resumed process identity independently of its relay credential. A missing
    /// `started_at` means an uncommitted keeper run was recovered.
    pub(crate) fn record_restart(
        &self,
        agent_id: &str,
        process: &ProcessIdentity,
        yolo: bool,
        started_at: Option<&str>,
        credential_digest: Option<&[u8; 32]>,
        command: Option<&str>,
    ) -> anyhow::Result<()> {
        #[cfg(debug_assertions)]
        if facade_base::test_points::failing_for_test("fail-restart-commit") {
            anyhow::bail!("the agent store is temporarily unavailable");
        }
        self.0.with(
            || format!("save the resumed run of {agent_id}"),
            |connection| {
                connection.execute(
                    "UPDATE agents SET pid = ?2, yolo = ?3, exit_code = NULL, \
                     exit_signal = NULL, exit_at = NULL, exit_reason = NULL, \
                     started_at = COALESCE(?4, started_at), \
                     run_auth_version = 3, run_auth_birth = ?5, run_credential_digest = ?6, \
                     launch_command = ?7 \
                     WHERE agent_id = ?1",
                    params![
                        agent_id,
                        process.pid,
                        yolo,
                        started_at,
                        process.birth,
                        credential_digest.map(|digest| digest.as_slice()),
                        command,
                    ],
                )
            },
        )?;
        Ok(())
    }

    /// The recorded active relay identity, where the current keeper run supplied one.
    pub(crate) fn relay_run(&self, agent_id: &str) -> anyhow::Result<Option<RelayRunRecord>> {
        use rusqlite::OptionalExtension;

        self.0.with(
            || format!("read the relay identity of {agent_id}"),
            |connection| {
                connection
                    .query_row(
                        "SELECT pid, run_auth_birth, run_credential_digest FROM agents \
                     WHERE agent_id = ?1 AND exit_at IS NULL AND run_auth_birth IS NOT NULL",
                        [agent_id],
                        |row| {
                            Ok(RelayRunRecord {
                                process: ProcessIdentity {
                                    pid: row.get(0)?,
                                    birth: row.get(1)?,
                                },
                                digest: row
                                    .get::<_, Option<Vec<u8>>>(2)?
                                    .and_then(|digest| digest.try_into().ok()),
                            })
                        },
                    )
                    .optional()
            },
        )
    }

    pub(crate) fn launch_details(&self, agent_id: &str) -> anyhow::Result<LaunchDetails> {
        use rusqlite::OptionalExtension;

        let details = self.0.with(
            || format!("read the launch details of {agent_id}"),
            |connection| {
                connection
                    .query_row(
                        "SELECT started_at, creation_source, launch_options, creator, start_window_id,
                                start_machine_id, session_name FROM agents WHERE agent_id = ?1",
                        [agent_id],
                        StoredLaunchDetails::read,
                    )
                    .optional()
            },
        )?;
        Ok(details.map(StoredLaunchDetails::decode).unwrap_or_default())
    }

    /// Reads the selected agents' committed launch details in one SQLite snapshot. Blocks.
    /// A single JSON parameter keeps the query independent of SQLite's parameter limit.
    pub(crate) fn launch_details_for(
        &self,
        agent_ids: &[&str],
    ) -> anyhow::Result<HashMap<String, LaunchDetails>> {
        if agent_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let ids = serde_json::to_string(agent_ids)?;
        let rows = self.0.with(
            || "read the selected agents' launch details".to_owned(),
            |connection| {
                let mut query = connection.prepare_cached(
                    "SELECT started_at, creation_source, launch_options, creator, start_window_id,
                            start_machine_id, session_name, agent_id FROM agents
                     WHERE agent_id IN (SELECT value FROM json_each(?1))",
                )?;
                query
                    .query_map([ids], |row| {
                        Ok((row.get(7)?, StoredLaunchDetails::read(row)?))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()
            },
        )?;
        Ok(rows
            .into_iter()
            .map(|(id, details)| (id, details.decode()))
            .collect())
    }

    pub(crate) fn launch_command(&self, agent_id: &str) -> anyhow::Result<Option<String>> {
        use rusqlite::OptionalExtension;

        self.0.with(
            || format!("read the launch command of {agent_id}"),
            |connection| {
                connection
                    .query_row(
                        "SELECT launch_command FROM agents WHERE agent_id = ?1",
                        [agent_id],
                        |row| row.get::<_, Option<String>>(0),
                    )
                    .optional()
                    .map(Option::flatten)
            },
        )
    }

    /// Commits the session an agent's CLI reported. A different session needs its own name
    /// (DAPI-17). Blocks.
    pub(crate) fn record_session(
        &self,
        agent_id: &str,
        session: Option<&str>,
    ) -> anyhow::Result<()> {
        #[cfg(debug_assertions)]
        if facade_base::test_points::failing_for_test("fail-session-commit") {
            anyhow::bail!("the agent store is temporarily unavailable");
        }
        self.0.with(
            || format!("save the session of {agent_id}"),
            |connection| {
                connection.execute(
                    "UPDATE agents SET session = ?1, \
                     session_name = CASE WHEN session IS NOT ?1 THEN NULL ELSE session_name END \
                     WHERE agent_id = ?2",
                    params![session, agent_id],
                )
            },
        )?;
        Ok(())
    }

    /// Saves the native name only while the record still holds the session that was read.
    /// Returns true where the name changed. Blocks. (DAPI-17, DAPI-22)
    pub(crate) fn record_session_name(
        &self,
        agent_id: &str,
        session: &str,
        name: Option<&str>,
        only_missing: bool,
    ) -> anyhow::Result<bool> {
        let changed = self.0.with(
            || format!("save the session name of {agent_id}"),
            |connection| {
                connection.execute(
                    "UPDATE agents SET session_name = ?1 \
                     WHERE agent_id = ?2 AND session = ?3 AND session_name IS NOT ?1 \
                       AND (NOT ?4 OR session_name IS NULL)",
                    params![name, agent_id, session, only_missing],
                )
            },
        )?;
        Ok(changed > 0)
    }

    /// Deletes an agent's record and its inbox, in one transaction. The messages it sent stay in
    /// their recipients' inboxes. For a listed agent, `cause` saves why it disappeared, for stable
    /// Pin lookups. An agent that was never listed has none. Returns the messages deleted. Blocks.
    pub(crate) fn delete(
        &self,
        agent_id: &str,
        cause: Option<RemovalCause>,
    ) -> anyhow::Result<Vec<Gone>> {
        self.0.transaction(
            || format!("delete the record of {agent_id}"),
            |transaction| {
                if let Some(cause) = cause {
                    transaction.execute(
                        "INSERT INTO agent_removals (agent_id, expired)
                         SELECT agent_id, ?2 FROM agents WHERE agent_id = ?1",
                        params![agent_id, cause == RemovalCause::Expired],
                    )?;
                }
                transaction.execute("DELETE FROM agents WHERE agent_id = ?1", [agent_id])?;
                messages::delete_inbox(transaction, agent_id, &time_limits::an_hour_ago())
            },
        )
    }

    pub(crate) fn removal_cause(&self, agent_id: &str) -> anyhow::Result<Option<RemovalCause>> {
        use rusqlite::OptionalExtension;

        self.0.with(
            || format!("read the removal cause of {agent_id}"),
            |connection| {
                connection
                    .query_row(
                        "SELECT expired FROM agent_removals WHERE agent_id = ?1",
                        [agent_id],
                        |row| {
                            Ok(if row.get(0)? {
                                RemovalCause::Expired
                            } else {
                                RemovalCause::Removed
                            })
                        },
                    )
                    .optional()
            },
        )
    }
}

/// The handle of the agent number counter: records alone hands numbers out.
#[derive(Clone)]
pub(super) struct NumberTable(Arc<Store>);

impl NumberTable {
    /// Takes the next agent number and commits the counter. A start that fails still uses its
    /// number up. Blocks.
    pub(super) fn allocate_number(&self) -> anyhow::Result<u64> {
        let number: i64 = self.0.with(
            || "allocate an agent number".to_string(),
            |connection| {
                connection.query_row(
                    "UPDATE numbers SET next = next + 1 RETURNING next - 1",
                    [],
                    |row| row.get(0),
                )
            },
        )?;
        Ok(number as u64)
    }
}

/// Makes `framework/`, the database and its WAL and SHM files private: they name each agent's CLI and
/// folder. SQLite gives the files it creates the database file's permissions.
fn make_private(framework: &Path, database: &Path) -> std::io::Result<()> {
    files::make_private(framework)?;
    files::private_options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(database)?;
    for suffix in ["", "-wal", "-shm"] {
        let file = PathBuf::from(format!("{}{suffix}", database.display()));
        if let Err(err) = files::make_private(&file)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            return Err(err);
        }
    }
    Ok(())
}

/// An exit's reason as it is kept. A reason this build does not know is never written.
fn reason_name(exit: &ProcessExit) -> Option<&'static str> {
    exit.reason
        .filter(|reason| *reason != EndReason::Unknown)
        .map(EndReason::as_str)
}

/// A repeat exit leaves the first exit and its inbox record intact. A removed agent stays removed.
fn write_exit(
    connection: &Connection,
    agent_id: &str,
    pid: Option<u32>,
    exit: &ProcessExit,
) -> rusqlite::Result<bool> {
    let changed = connection.execute(
        "UPDATE agents SET exit_code = ?1, exit_signal = ?2, exit_at = ?3, exit_reason = ?4, \
         run_auth_birth = NULL, run_credential_digest = NULL \
         WHERE agent_id = ?5 AND exit_at IS NULL AND (?6 IS NULL OR pid = ?6)",
        params![
            exit.code,
            exit.signal,
            exit.at,
            reason_name(exit),
            agent_id,
            pid
        ],
    )?;
    if changed == 1 {
        connection.execute(
            "UPDATE messages SET paste_draft = NULL WHERE \"to\" = ?1 AND paste_draft IS NOT NULL \
             AND status = 'pending'",
            [agent_id],
        )?;
    }
    Ok(changed == 1)
}

/// Writes `record` as a new row of `agents`.
fn insert_record(connection: &Connection, record: &AgentRecord) -> rusqlite::Result<()> {
    let exit = record.exit.as_ref();
    connection.execute(
        "INSERT INTO agents (agent_id, name, cli, cwd, pid, created_at, exit_code, exit_signal, \
         exit_at, exit_reason, rule, session, creator, creator_machine_id, start_machine_id, root, \
         root_machine_id, yolo, request_id, prompt, location_id, started_at, run_auth_version) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, \
         ?19, ?20, ?21, ?6, 3)",
        params![
            record.agent_id,
            record.name,
            record.cli,
            record.cwd,
            record.pid,
            record.created_at,
            exit.and_then(|exit| exit.code),
            exit.and_then(|exit| exit.signal.clone()),
            exit.map(|exit| exit.at.clone()),
            exit.and_then(reason_name),
            record.rule,
            record.session,
            record.creator,
            record.creator_machine_id,
            record.start_machine_id,
            record.root,
            record.root_machine_id,
            record.yolo,
            record.request_id,
            record.prompt.map(|number| number as i64),
            record.location_id,
        ],
    )?;
    Ok(())
}

fn write_launch(
    connection: &Connection,
    id: &str,
    launch: &InitialLaunch<'_>,
) -> rusqlite::Result<()> {
    let auth = launch.relay;
    let options = serde_json::to_string(launch.options)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    connection.execute(
        "UPDATE agents SET creation_source = ?2, launch_options = ?3, run_auth_birth = ?4,
         run_credential_digest = ?5, launch_command = ?6 WHERE agent_id = ?1",
        params![
            id,
            launch.source.as_str(),
            options,
            auth.process.birth,
            auth.digest.as_ref().map(|digest| digest.as_slice()),
            launch.command,
        ],
    )?;
    Ok(())
}

/// The number of agent ID `id`, such as 3 for `a3`, to sort by; the largest for anything else.
pub(super) fn agent_number(id: &str) -> u64 {
    let digits = id.strip_prefix('a').unwrap_or("");
    digits.parse().unwrap_or(u64::MAX)
}

/// Creates the tables, initializes the counters and sets the schema version in one transaction
/// (STORE-4). The first available agent number exceeds every number held by the keeper.
fn initialize(connection: &mut Connection, held: &[String]) -> rusqlite::Result<()> {
    let next = held
        .iter()
        .filter_map(|id| agent_number(id).checked_add(1))
        .max()
        .unwrap_or(1);
    let transaction = connection.transaction()?;
    transaction.execute_batch(SCHEMA)?;
    integrations::add_table(&transaction)?;
    machines::add_tables(&transaction)?;
    messages::add_table(&transaction)?;
    windows::add_table(&transaction)?;
    guests::add_table(&transaction)?;
    transaction.execute("INSERT INTO numbers (next) VALUES (?1)", [next as i64])?;
    transaction.execute("INSERT INTO message_numbers (next) VALUES (1)", [])?;
    let hostname = facade_base::system::hostname().unwrap_or_default();
    let machine_name = facade_base::address::default_machine_name(&hostname);
    transaction.execute(
        "INSERT INTO machine (singleton, machine_id, name) VALUES (1, ?1, ?2)",
        params![facade_base::system::random_uuid(), machine_name],
    )?;
    apply_migrations(&transaction, OLDEST_VERSION)?;
    transaction.commit()
}

/// Migrates an older store to `SCHEMA_VERSION` in one transaction (STORE-4).
fn migrate(connection: &mut Connection) -> rusqlite::Result<()> {
    let version = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= SCHEMA_VERSION {
        return Ok(());
    }
    let transaction = connection.transaction()?;
    apply_migrations(&transaction, version)?;
    transaction.commit()
}

/// Applies all migrations after `version`. New stores use the same migrations so that their tables
/// match those of upgraded stores.
fn apply_migrations(connection: &Connection, version: i64) -> rusqlite::Result<()> {
    if version < 8 {
        // NET-54, DAPI-17, DAPI-22. Remember the SSH reader for the next connection and the last
        // session name reported by the CLI.
        machines::add_saved_ssh_reader(connection)?;
        connection.execute("ALTER TABLE agents ADD COLUMN session_name TEXT", [])?;
    }
    if version < 9 {
        native_relays::add_table(connection)?;
    }
    if version < 10 {
        messages::migrate_delivery_seen(connection)?;
    }
    connection.pragma_update(None, "user_version", SCHEMA_VERSION)
}

/// Every record this build can read, and every agent ID in the table.
fn read_records(connection: &Connection) -> rusqlite::Result<(Vec<AgentRecord>, HashSet<String>)> {
    let agent_ids = connection
        .prepare("SELECT CAST(agent_id AS TEXT) FROM agents")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<HashSet<String>>>()?;
    let mut statement = connection.prepare("SELECT CAST(agent_id AS TEXT), * FROM agents")?;
    let mut rows = statement.query([])?;
    let mut records = Vec::new();
    while let Some(row) = rows.next()? {
        match read_record(row) {
            Ok(record) => records.push(record),
            Err(err) => {
                let id: Option<String> = row.get(0).ok();
                log(
                    "warn",
                    &format!(
                        "skipping the agent record {} that this build cannot read: {err}; its run \
                         is left alone",
                        id.as_deref().unwrap_or("with no ID")
                    ),
                );
            }
        }
    }
    Ok((records, agent_ids))
}

fn read_record(row: &Row) -> rusqlite::Result<AgentRecord> {
    // A value this build cannot read leaves the agent without it; the row keeps it.
    fn optional<T: rusqlite::types::FromSql>(row: &Row, column: &str) -> Option<T> {
        row.get::<_, Option<T>>(column).ok().flatten()
    }
    let agent_id: String = row.get("agent_id")?;
    let exit_at: Option<String> = row.get("exit_at")?;
    let (code, signal) = (row.get("exit_code")?, row.get("exit_signal")?);
    let reason: Option<String> = row.get("exit_reason")?;
    let pid = row.get("pid")?;
    let run_birth = optional::<String>(row, "run_auth_birth");
    Ok(AgentRecord {
        name: row.get("name")?,
        cli: row.get("cli")?,
        cwd: row.get("cwd")?,
        pid,
        run_birth,
        created_at: row.get("created_at")?,
        exit: exit_at.map(|at| ProcessExit {
            code,
            signal,
            reason: reason.as_deref().map(EndReason::from_name),
            at,
        }),
        rule: optional(row, "rule"),
        session: optional::<String>(row, "session").filter(|session| {
            crate::records::catalog::catalog()
                .canonical_session_id(session)
                .is_some_and(|id| id == *session)
        }),
        creator: optional(row, "creator"),
        creator_machine_id: optional(row, "creator_machine_id"),
        start_machine_id: row.get("start_machine_id")?,
        root: row.get("root")?,
        root_machine_id: row.get("root_machine_id")?,
        yolo: row.get("yolo")?,
        request_id: optional(row, "request_id"),
        prompt: optional::<i64>(row, "prompt").map(|number| number as u64),
        location_id: row.get("location_id")?,
        agent_id,
    })
}

/// The table handles' methods on the store itself, so that the store's tests read as one.
#[cfg(test)]
impl Store {
    pub(crate) fn insert_message(
        self: &Arc<Self>,
        message: &Message,
        request_id: Option<&str>,
    ) -> anyhow::Result<Kept> {
        self.message_table()
            .insert_message(message, request_id, false, None)
    }
    pub(crate) fn test_machine_id(&self) -> String {
        self.connection
            .lock()
            .unwrap()
            .query_row("SELECT machine_id FROM machine", [], |row| row.get(0))
            .unwrap()
    }

    pub(crate) fn find_request(
        self: &Arc<Self>,
        from: &str,
        to: &str,
        request_id: &str,
    ) -> anyhow::Result<Option<KeptMessage>> {
        self.message_table()
            .find_request(&self.test_machine_id(), from, to, request_id)
    }
    pub(crate) fn settle_messages(
        self: &Arc<Self>,
        settled: &[(u64, &facade_base::model::message::Delivery)],
        results: &[(u64, Message)],
    ) -> anyhow::Result<Settlement> {
        self.message_table()
            .settle_messages(settled, results, Withdrawal::Unstarted(&[]))
    }
    pub(crate) fn message(self: &Arc<Self>, number: u64) -> anyhow::Result<Option<Message>> {
        self.message_table().message(number)
    }
    pub(crate) fn begin_prompt(
        self: &Arc<Self>,
        number: u64,
        deadline: &str,
        from_name: Option<&str>,
    ) -> anyhow::Result<bool> {
        self.message_table()
            .begin_prompt(number, deadline, from_name)
    }
    pub(crate) fn delete_inbox(&self, owner: &str) -> anyhow::Result<Vec<Gone>> {
        self.transaction(
            || "delete an inbox".to_string(),
            |transaction| messages::delete_inbox(transaction, owner, &time_limits::an_hour_ago()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{assert_lets_other_tasks_run, framework, record};

    #[test]
    fn agent_numbers_sort_by_value_and_names_come_last() {
        assert_eq!(["a3", "a12", "Coil"].map(agent_number), [3, 12, u64::MAX]);
    }

    #[test]
    fn the_store_opens_with_the_shared_page_cache_target() {
        let framework = framework("cache-target");
        let opened = Store::open(&framework, &[]).unwrap();
        let cache_kib: i32 = opened
            .store
            .connection
            .lock()
            .unwrap()
            .pragma_query_value(None, "cache_size", |row| row.get(0))
            .unwrap();
        assert_eq!(
            cache_kib, -2_000,
            "STORE-2: one cache target on every platform"
        );
    }

    #[test]
    fn records_numbers_and_exits_survive_a_reopen_and_a_number_is_never_handed_out_twice() {
        let framework = framework("reopen");
        let opened = Store::open(&framework, &[]).unwrap();
        assert!(opened.records.is_empty());
        let machine_id = opened.machine_id;
        let store = opened.store;
        assert_eq!(store.number_table().allocate_number().unwrap(), 1);
        store.agent_table().insert(&record("a1")).unwrap();
        // A failed start still consumes the number committed for it.
        assert_eq!(store.number_table().allocate_number().unwrap(), 2);
        let exit = ProcessExit {
            code: None,
            signal: Some("SIGHUP".into()),
            reason: None,
            at: "2026-11-09T17:25:40.017Z".into(),
        };
        store.agent_table().record_exit("a1", &exit, None).unwrap();
        drop(store);
        let opened = Store::open(&framework, &[]).unwrap();
        assert_eq!(opened.machine_id, machine_id);
        assert_eq!(
            opened.records,
            vec![AgentRecord {
                exit: Some(exit.clone()),
                ..record("a1")
            }]
        );
        assert_eq!(
            opened.store.number_table().allocate_number().unwrap(),
            3,
            "numbers continue after a reopen and skip the uncommitted start"
        );
        opened.store.agent_table().delete("a1", None).unwrap();
        opened
            .store
            .agent_table()
            .record_exit("a1", &exit, None)
            .unwrap();
        assert!(
            Store::open(&framework, &[]).unwrap().records.is_empty(),
            "an exit after removal must not bring the record back"
        );
    }

    /// STORE-6. If a store has tables and a schema version below 7, the daemon must refuse to open
    /// it and leave the contents of both the database and its WAL unchanged. Development builds
    /// used these versions. An interrupted first start of 0.1.1 or an earlier release can also
    /// leave a store at version 0.
    #[test]
    fn a_store_older_than_version_seven_is_rejected_without_changing_its_files() {
        let framework = framework("old-development");
        let database = framework.join("facade.db");
        let wal = framework.join("facade.db-wal");
        let connection = Connection::open(&database).unwrap();
        connection
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .unwrap();
        connection
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 PRAGMA user_version = 6;
                 CREATE TABLE numbers (next INTEGER NOT NULL);
                 INSERT INTO numbers VALUES (3);
                 PRAGMA wal_checkpoint(TRUNCATE);
                 UPDATE numbers SET next = 7;",
            )
            .unwrap();
        drop(connection);
        let original = std::fs::read(&database).unwrap();
        let original_wal = std::fs::read(&wal).unwrap();
        assert!(!original_wal.is_empty());
        let error = Store::open(&framework, &[])
            .err()
            .expect("accepted an old store");
        assert_eq!(
            error.to_string(),
            format!(
                "Facade Framework cannot open {}. The database uses an unsupported format from an \
                 early development build.",
                database.display()
            )
        );
        assert!(
            std::fs::read(&database).unwrap() == original,
            "the database changed"
        );
        assert!(
            std::fs::read(&wal).unwrap() == original_wal,
            "the WAL changed"
        );
    }

    #[test]
    fn a_new_store_numbers_agents_above_the_keeper_s_and_records_none_of_them() {
        let framework = framework("adopt");
        // An interrupted initialization leaves a database file. Retry initialization rather than
        // treating the empty schema as initialized.
        Connection::open(framework.join("facade.db"))
            .unwrap()
            .execute_batch("PRAGMA journal_mode=WAL;")
            .unwrap();
        let opened = Store::open(&framework, &["a4".into(), "a9".into()]).unwrap();
        assert!(opened.records.is_empty());
        assert_eq!(opened.store.number_table().allocate_number().unwrap(), 10);
    }

    /// DAPI-28. For one hour, only the original caller can look up a start by its request ID.
    #[test]
    fn a_start_is_found_by_its_request_for_an_hour() {
        let store = Store::in_memory();
        let started = |id: &str, minutes: u64| AgentRecord {
            request_id: Some(format!("request-of-{id}")),
            created_at: facade_base::time::iso_time(
                std::time::SystemTime::now() - std::time::Duration::from_secs(minutes * 60),
            ),
            ..record(id)
        };
        let find = |id: &str, creator: Option<&str>| {
            let key = StartKey {
                machine_id: record(id).start_machine_id,
                agent_id: creator.map(str::to_owned),
                request_id: format!("request-of-{id}"),
            };
            let kept = store.agent_table().find_start(&key).unwrap();
            kept.map(|kept| kept.agent_id)
        };
        store.agent_table().insert(&started("a1", 59)).unwrap();
        store.agent_table().insert(&started("a2", 61)).unwrap();
        assert_eq!(find("a1", None).as_deref(), Some("a1"));
        assert_eq!(find("a1", Some("a9")), None);
        assert_eq!(find("a2", None), None);
    }

    /// Even with one worker, the runtime can run another task while a statement or transaction
    /// waits for the connection.
    #[test]
    fn a_call_that_waits_for_the_store_lets_other_tasks_run() {
        let store = Store::in_memory();
        let calls: [fn(&AgentTable); 2] = [
            |table| assert_eq!(table.removal_cause("a1").unwrap(), None),
            |table| assert!(table.delete("a1", None).unwrap().is_empty()),
        ];
        for call in calls {
            let table = store.agent_table();
            let held = store.connection.lock().unwrap();
            assert_lets_other_tasks_run(held, move || call(&table));
        }
    }

    #[test]
    fn a_row_this_build_cannot_read_stays_as_it_is_and_still_names_its_agent() {
        let framework = framework("unreadable");
        let store = Store::open(&framework, &[]).unwrap().store;
        store.agent_table().insert(&record("a1")).unwrap();
        store.agent_table().insert(&record("a2")).unwrap();
        drop(store);
        let connection = Connection::open(framework.join("facade.db")).unwrap();
        connection
            .execute(
                "UPDATE agents SET pid = 'not a number' WHERE agent_id = 'a2'",
                [],
            )
            .unwrap();
        drop(connection);
        for _ in 0..2 {
            let opened = Store::open(&framework, &[]).unwrap();
            assert_eq!(
                opened
                    .records
                    .iter()
                    .map(|record| record.agent_id.as_str())
                    .collect::<Vec<_>>(),
                ["a1"]
            );
            assert!(
                opened.agent_ids.contains("a2"),
                "the unreadable row still names its agent"
            );
        }
        let connection = Connection::open(framework.join("facade.db")).unwrap();
        let kept: String = connection
            .query_row("SELECT pid FROM agents WHERE agent_id = 'a2'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(kept, "not a number", "the row must not be rewritten");
    }

    #[test]
    fn an_exit_reason_this_build_does_not_know_keeps_the_agent_ended_and_the_stored_name() {
        let framework = framework("reason");
        let store = Store::open(&framework, &[]).unwrap().store;
        store.agent_table().insert(&record("a1")).unwrap();
        let closed = ProcessExit {
            code: None,
            signal: None,
            reason: Some(EndReason::TerminalClosed),
            at: "2026-11-10T00:00:00.000Z".into(),
        };
        store
            .agent_table()
            .record_exit("a1", &closed, None)
            .unwrap();
        store.agent_table().insert(&record("a2")).unwrap();
        drop(store);
        let connection = Connection::open(framework.join("facade.db")).unwrap();
        connection
            .execute(
                "UPDATE agents SET exit_at = 'later', exit_reason = 'eaten_by_a_grue' \
                 WHERE agent_id = 'a2'",
                [],
            )
            .unwrap();
        drop(connection);
        let opened = Store::open(&framework, &[]).unwrap();
        let exits: Vec<Option<EndReason>> = opened
            .records
            .iter()
            .map(|record| record.exit.as_ref().and_then(|exit| exit.reason))
            .collect();
        assert_eq!(
            exits,
            [Some(EndReason::TerminalClosed), Some(EndReason::Unknown)],
            "the row stays readable and ended"
        );
        drop(opened);
        let connection = Connection::open(framework.join("facade.db")).unwrap();
        let kept: String = connection
            .query_row(
                "SELECT exit_reason FROM agents WHERE agent_id = 'a2'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(kept, "eaten_by_a_grue", "the stored name is not rewritten");
    }

    /// An agent's creator, the first agent of its tree and its run's YOLO survive a reopen as they
    /// were written.
    #[test]
    fn an_agent_s_creation_tree_and_yolo_survive_a_reopen() {
        let framework = framework("tree");
        let store = Store::open(&framework, &[]).unwrap().store;
        let child = AgentRecord {
            creator: Some("a1".into()),
            creator_machine_id: Some("creator-machine".into()),
            root: "a1".into(),
            root_machine_id: "root-machine".into(),
            yolo: false,
            ..record("a2")
        };
        store.agent_table().insert(&record("a1")).unwrap();
        store.agent_table().insert(&child).unwrap();
        drop(store);
        let mut records = Store::open(&framework, &[]).unwrap().records;
        records.sort_by(|a, b| a.agent_id.cmp(&b.agent_id));
        assert_eq!(records, [record("a1"), child]);
    }

    #[test]
    fn a_resume_s_commit_sets_the_process_and_clears_the_exit_and_a_session_never_brings_a_record_back()
     {
        let framework = framework("restart");
        let store = Store::open(&framework, &[]).unwrap().store;
        store.agent_table().insert(&record("a1")).unwrap();
        let exit = ProcessExit {
            code: Some(1),
            signal: None,
            reason: None,
            at: "2026-11-09T17:25:40.017Z".into(),
        };
        store.agent_table().record_exit("a1", &exit, None).unwrap();
        store
            .agent_table()
            .record_session("a1", Some("86da4482-2bae-4a45-b193-a5664c19826a"))
            .unwrap();
        store
            .agent_table()
            .record_restart(
                "a1",
                &ProcessIdentity {
                    pid: 77,
                    birth: "123456789".into(),
                },
                false,
                Some("2026-11-09T17:26:00.123Z"),
                None,
                None,
            )
            .unwrap();
        drop(store);
        let opened = Store::open(&framework, &[]).unwrap();
        let session = Some("86da4482-2bae-4a45-b193-a5664c19826a".into());
        let resumed = AgentRecord {
            pid: 77,
            run_birth: Some("123456789".into()),
            session,
            yolo: false,
            ..record("a1")
        };
        assert_eq!(opened.records, [resumed]);
        opened.store.agent_table().delete("a1", None).unwrap();
        opened
            .store
            .agent_table()
            .record_session("a1", None)
            .unwrap();
        opened
            .store
            .agent_table()
            .record_restart(
                "a1",
                &ProcessIdentity {
                    pid: 78,
                    birth: "123456790".into(),
                },
                true,
                Some("2026-11-09T17:27:00.123Z"),
                None,
                None,
            )
            .unwrap();
        assert!(
            Store::open(&framework, &[]).unwrap().records.is_empty(),
            "a late write must not bring the record back"
        );
    }

    #[test]
    fn an_adopted_resume_keeps_the_identity_used_by_the_keepers_stop_receipt() {
        let framework = framework("adopted-resume-stop");
        let store = Store::open(&framework, &[]).unwrap().store;
        store.agent_table().insert(&record("a1")).unwrap();
        let previous = ProcessIdentity {
            pid: 77,
            birth: "123456788".into(),
        };
        store
            .agent_table()
            .record_restart(
                "a1",
                &previous,
                false,
                Some("2026-11-09T17:26:00.123Z"),
                Some(&[5; 32]),
                None,
            )
            .unwrap();
        let exit = ProcessExit {
            code: Some(0),
            signal: None,
            reason: None,
            at: "2026-11-09T17:27:00.123Z".into(),
        };
        store.agent_table().record_exit("a1", &exit, None).unwrap();

        let process = ProcessIdentity {
            pid: 78,
            birth: "123456789".into(),
        };
        store
            .agent_table()
            .record_restart("a1", &process, false, None, None, None)
            .unwrap();
        facade_base::stop_receipt::record(&framework, "a1", &process).unwrap();
        drop(store);

        let opened = Store::open(&framework, &[]).unwrap();
        let record = &opened.records[0];
        assert_eq!(record.pid, process.pid);
        assert_eq!(record.run_birth.as_deref(), Some(process.birth.as_str()));
        let identity = opened.store.agent_table().relay_run("a1").unwrap().unwrap();
        assert_eq!(identity.process, process);
        assert_eq!(identity.digest, None);
        assert!(facade_base::stop_receipt::exists(&framework, "a1", &identity.process).unwrap());
    }

    #[test]
    fn a_rule_or_session_this_build_cannot_read_leaves_the_agent_without_it_and_the_row_as_it_is() {
        let framework = framework("oddcolumns");
        let store = Store::open(&framework, &[]).unwrap().store;
        store.agent_table().insert(&record("a1")).unwrap();
        store.agent_table().insert(&record("a2")).unwrap();
        drop(store);
        let connection = Connection::open(framework.join("facade.db")).unwrap();
        connection
            .execute(
                "UPDATE agents SET rule = X'FF', session = 'not-a-session' WHERE agent_id = 'a1'",
                [],
            )
            .unwrap();
        connection
            .execute(
                "UPDATE agents SET session = '86DA4482-2BAE-4A45-B193-A5664C19826A' \
                 WHERE agent_id = 'a2'",
                [],
            )
            .unwrap();
        drop(connection);
        let opened = Store::open(&framework, &[]).unwrap();
        let fields: Vec<(Option<String>, Option<String>)> = opened
            .records
            .iter()
            .map(|record| (record.rule.clone(), record.session.clone()))
            .collect();
        assert_eq!(
            fields,
            [(None, None), (Some("claude".into()), None)],
            "both agents stay listed without what cannot be read"
        );
        drop(opened);
        let connection = Connection::open(framework.join("facade.db")).unwrap();
        let kept: (Vec<u8>, String) = connection
            .query_row(
                "SELECT rule, session FROM agents WHERE agent_id = 'a1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            kept,
            (vec![0xFF], "not-a-session".to_string()),
            "the stored values are not rewritten"
        );
    }

    #[test]
    fn a_database_that_cannot_be_read_is_an_error_not_an_empty_store() {
        let framework = framework("garbage");
        std::fs::write(framework.join("facade.db"), vec![b'x'; 4096]).unwrap();
        assert!(Store::open(&framework, &["a1".into()]).is_err());
    }

    /// Message numbers count on their own from 1 and continue after a reopen. A new name survives
    /// a reopen.
    #[test]
    fn message_numbers_and_new_names_survive_a_reopen() {
        let framework = framework("messages");
        let store = Store::open(&framework, &[]).unwrap().store;
        let message = || crate::test_support::message(0, "a2");
        let numbered = |store: &Arc<Store>| {
            store
                .insert_message(&message(), None)
                .unwrap()
                .into_message()
                .message_id
        };
        assert_eq!(
            (numbered(&store), numbered(&store)),
            ("m1".to_string(), "m2".to_string())
        );
        assert_eq!(
            store.number_table().allocate_number().unwrap(),
            1,
            "agent numbers count on their own"
        );
        store.agent_table().insert(&record("a1")).unwrap();
        store.agent_table().rename("a1", "Renamed").unwrap();
        drop(store);
        let opened = Store::open(&framework, &[]).unwrap();
        assert_eq!(numbered(&opened.store), "m3");
        assert_eq!(opened.records[0].name, "Renamed");
    }

    /// Every table, index and column of a store, to compare two stores' layouts.
    fn layout(path: &Path) -> Vec<String> {
        let db = Connection::open(path).unwrap();
        let tables: Vec<(String, String)> = db
            .prepare(
                "SELECT type, name FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%' ORDER BY name",
            )
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let mut layout = Vec::new();
        for (kind, name) in tables {
            layout.push(format!("{kind} {name}"));
            if kind == "table" {
                let mut columns = db
                    .prepare(
                        "SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info(?1)",
                    )
                    .unwrap();
                let rows = columns
                    .query_map([&name], |row| {
                        Ok(format!(
                            "  {}.{} {} notnull={} default={:?} pk={}",
                            name,
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, i64>(2)?,
                            row.get::<_, Option<String>>(3)?,
                            row.get::<_, i64>(4)?,
                        ))
                    })
                    .unwrap();
                layout.extend(rows.map(Result::unwrap));
            }
        }
        layout
    }

    /// STORE-4, STORE-15, DAPI-17: a store Facade Framework 0.0.2 wrote (`user_version` 7, from
    /// `framework/tests/tests/fixtures/store-v7.sql`) migrates and gains a null
    /// `agents.session_name`; its rows stay, and its layout is a new store's.
    #[test]
    fn a_version_seven_store_gains_an_empty_session_name_and_matches_a_new_store() {
        let old = framework("v7-session-name");
        {
            let db = Connection::open(old.join(FILE_NAME)).unwrap();
            db.execute_batch(include_str!(
                "../../../../../tests/tests/fixtures/store-v7.sql"
            ))
            .unwrap();
            let version: i64 = db
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap();
            assert_eq!(version, 7);
        }
        let opened = Store::open(&old, &[]).unwrap();
        let ids: Vec<_> = opened
            .records
            .iter()
            .map(|record| record.agent_id.as_str())
            .collect();
        assert_eq!(ids, ["a1"]);
        assert_eq!(
            opened.records[0].session.as_deref(),
            Some("86da4482-2bae-4a45-b193-a5664c19826a")
        );
        assert_eq!(
            opened
                .store
                .agent_table()
                .launch_details("a1")
                .unwrap()
                .session_name,
            None
        );
        drop(opened);
        let db = Connection::open(old.join(FILE_NAME)).unwrap();
        let (version, unnamed): (i64, i64) = db
            .query_row(
                "SELECT (SELECT user_version FROM pragma_user_version),
                        (SELECT count(*) FROM agents WHERE session_name IS NULL)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((version, unnamed), (SCHEMA_VERSION, 1));
        drop(db);

        let new = framework("new-session-name");
        drop(Store::open(&new, &[]).unwrap());
        let migrated = layout(&old.join(FILE_NAME));
        assert!(
            migrated
                .iter()
                .any(|line| line.contains("agents.session_name TEXT notnull=0")),
            "{migrated:#?}"
        );
        assert_eq!(migrated, layout(&new.join(FILE_NAME)));
    }

    /// STORE-4. Migration preserves all rows from schema versions 7, 8 and 9, used by releases
    /// 0.0.2, 0.0.3 and 0.0.4 respectively.
    #[test]
    fn a_migrated_store_keeps_every_row() {
        let rows = |db: &Connection| -> Vec<String> {
            let tables: Vec<String> = db
                .prepare(
                    "SELECT name FROM sqlite_schema WHERE type = 'table'
                     AND name NOT LIKE 'sqlite_%' ORDER BY name",
                )
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            let mut rows = Vec::new();
            for table in tables {
                let mut statement = db.prepare(&format!("SELECT * FROM {table}")).unwrap();
                let names: Vec<String> = statement.column_names().map(String::from).collect();
                let mut found = statement.query([]).unwrap();
                while let Some(row) = found.next().unwrap() {
                    let mut line = table.clone();
                    for (at, name) in names.iter().enumerate() {
                        let value: rusqlite::types::Value = row.get(at).unwrap();
                        // Ignore `NULL` values so that columns added by later migrations do not
                        // affect the comparison.
                        if value != rusqlite::types::Value::Null {
                            line.push_str(&format!(" {name}={value:?}"));
                        }
                    }
                    rows.push(line);
                }
            }
            rows
        };
        for version in OLDEST_VERSION..SCHEMA_VERSION {
            let framework = framework(&format!("keeps-rows-{version}"));
            let database = framework.join(FILE_NAME);
            let before = {
                let db = Connection::open(&database).unwrap();
                db.execute_batch(include_str!(
                    "../../../../../tests/tests/fixtures/store-v7.sql"
                ))
                .unwrap();
                db.execute_batch(
                    r#"INSERT INTO messages (number, "from", "to", text, at, status, text_written)
                       VALUES (1, 'a1', 'a2', 'hello', '2026-11-09T17:22:06.123Z', 'success', 'full');
                       INSERT INTO saved_connections VALUES ('peer', 'lab', NULL, '["lab"]');
                       INSERT INTO known_machines VALUES ('peer', 'lab', '2026-11-09T17:22:07.123Z');
                       INSERT INTO remembered_routes VALUES ('leaf', '["peer","leaf"]');"#,
                )
                .unwrap();
                if version > 7 {
                    machines::add_saved_ssh_reader(&db).unwrap();
                    db.execute("ALTER TABLE agents ADD COLUMN session_name TEXT", [])
                        .unwrap();
                }
                if version > 8 {
                    native_relays::add_table(&db).unwrap();
                }
                db.pragma_update(None, "user_version", version).unwrap();
                rows(&db)
            };
            assert!(!before.is_empty());
            drop(Store::open(&framework, &[]).unwrap());
            let db = Connection::open(&database).unwrap();
            assert_eq!(rows(&db), before, "version {version}");
            let migrated: i64 = db
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap();
            assert_eq!(migrated, SCHEMA_VERSION, "version {version}");
        }
    }

    /// DAPI-17, DAPI-22: the session name Facade read is kept with the record across a reopen,
    /// and a write that changes nothing says so.
    #[test]
    fn a_session_name_is_kept_with_its_record_across_a_reopen() {
        const SESSION: &str = "86da4482-2bae-4a45-b193-a5664c19826a";
        let framework = framework("session-name");
        let store = Store::open(&framework, &[]).unwrap().store;
        store.agent_table().insert(&record("a1")).unwrap();
        store
            .agent_table()
            .record_session("a1", Some(SESSION))
            .unwrap();
        assert_eq!(
            store
                .agent_table()
                .launch_details("a1")
                .unwrap()
                .session_name,
            None
        );
        assert!(
            store
                .agent_table()
                .record_session_name("a1", SESSION, Some("Fix the login page"), false)
                .unwrap()
        );
        assert!(
            !store
                .agent_table()
                .record_session_name("a1", SESSION, Some("Fix the login page"), false)
                .unwrap()
        );
        assert!(
            !store
                .agent_table()
                .record_session_name("a9", SESSION, Some("No record"), false)
                .unwrap()
        );
        drop(store);
        let store = Store::open(&framework, &[]).unwrap().store;
        assert_eq!(
            store
                .agent_table()
                .launch_details("a1")
                .unwrap()
                .session_name
                .as_deref(),
            Some("Fix the login page")
        );
        assert!(
            store
                .agent_table()
                .record_session_name("a1", SESSION, None, false)
                .unwrap()
        );
        assert_eq!(
            store
                .agent_table()
                .launch_details("a1")
                .unwrap()
                .session_name,
            None
        );
    }
}
