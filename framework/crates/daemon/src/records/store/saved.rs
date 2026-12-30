//! Reads the store for callers that must not start the daemon. These functions never create,
//! migrate or write to the database. They return `None` if the requested record is missing or
//! cannot be read.

use std::path::Path;

use facade_base::files;
use facade_base::paths::framework_folder;
use rusqlite::{Connection, OpenFlags, params};

use crate::records::store::FILE_NAME;

/// Returns the saved name of this machine.
pub fn machine_name() -> Option<String> {
    machine_name_in(&framework_folder().ok()?)
}

fn machine_name_in(framework: &Path) -> Option<String> {
    let db = open(framework)?;
    db.query_row("SELECT name FROM machine WHERE singleton = 1", [], |row| {
        row.get(0)
    })
    .ok()
}

/// Returns the CLI rule name from the record for `agent` (START-17). Hook commands from 0.1.0 and
/// 0.1.1 can omit the CLI's name.
pub fn agent_cli(agent: &str) -> Option<String> {
    agent_cli_in(&framework_folder().ok()?, agent)
}

fn agent_cli_in(framework: &Path, agent: &str) -> Option<String> {
    let db = open(framework)?;
    db.query_row(
        "SELECT rule FROM agents WHERE agent_id = ?1",
        params![agent],
        |row| row.get(0),
    )
    .ok()
}

/// Even after the daemon exits normally when idle, the write-ahead log (WAL) can hold the latest
/// rows or an entire table. SQLite must read the WAL if it is nonempty.
fn open(framework: &Path) -> Option<Connection> {
    let path = framework.join(FILE_NAME);
    let wal = framework.join(format!("{FILE_NAME}-wal"));
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_URI;
    let uri = if std::fs::metadata(wal).is_ok_and(|wal| wal.len() > 0) {
        format!("{}?mode=ro&readonly_shm=1", files::sqlite_file_uri(&path)?)
    } else {
        files::immutable_uri(&path)?
    };
    Connection::open_with_flags(uri, flags).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::store::Store;
    use crate::test_support::{framework, record};

    /// `facade start --help` needs the saved machine name even when the daemon is asleep. Reading
    /// the name must not create a store.
    #[test]
    fn the_saved_machine_name_is_read_without_creating_a_store() {
        let framework = framework("saved-name");
        assert!(machine_name_in(&framework).is_none());
        assert!(!framework.join(FILE_NAME).exists());
        let opened = Store::open(&framework, &[]).unwrap();
        assert_eq!(machine_name_in(&framework), Some(opened.machine_name));
    }

    /// Checks that a hook can read the CLI rule name from the agent's record without creating a
    /// store. An agent that runs a custom program has no rule name (START-17).
    #[test]
    fn start_17_a_hook_reads_the_cli_of_an_agent() {
        let framework = framework("agent-cli");
        assert!(agent_cli_in(&framework, "a1").is_none());
        assert!(!framework.join(FILE_NAME).exists());
        let store = Store::open(&framework, &[]).unwrap().store;
        for (id, rule) in [("a1", Some("kiro-cli")), ("a2", None)] {
            let mut agent = record(id);
            agent.rule = rule.map(str::to_string);
            store.agent_table().insert(&agent).unwrap();
            assert_eq!(agent_cli_in(&framework, id).as_deref(), rule);
        }
        assert!(agent_cli_in(&framework, "a3").is_none());
    }

    /// STORE-2. A hook can read a store that the daemon has not migrated yet, and leaves it as it
    /// is.
    #[test]
    fn a_session_hook_does_not_migrate_an_older_store() {
        let framework = framework("agent-cli-old");
        let file = framework.join(FILE_NAME);
        let connection = Connection::open(&file).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE agents (agent_id TEXT, rule TEXT); \
            INSERT INTO agents VALUES ('a1', 'grok'); PRAGMA user_version = 9;",
            )
            .unwrap();
        drop(connection);
        let before = std::fs::read(&file).unwrap();
        assert_eq!(agent_cli_in(&framework, "a1").as_deref(), Some("grok"));
        assert_eq!(before, std::fs::read(&file).unwrap());
    }
}
