//! The original managed process of each native relay (SEC-25, STORE-4).

use std::sync::Arc;

use facade_base::process::ProcessIdentity;
use facade_base::unix_process::{self, Presence};
use rusqlite::{Connection, OptionalExtension, params};

use super::Store;

pub(super) fn add_table(
    connection: &Connection,
    legacy_relays: Option<(&str, &str)>,
) -> rusqlite::Result<()> {
    connection.execute_batch(
        "CREATE TABLE native_relay_bindings (
            scope TEXT NOT NULL,
            relay_pid INTEGER NOT NULL,
            relay_birth TEXT NOT NULL,
            agent_id TEXT NOT NULL,
            cli_pid INTEGER NOT NULL,
            cli_birth TEXT NOT NULL,
            PRIMARY KEY (scope, relay_pid, relay_birth)
        ) WITHOUT ROWID;
        ALTER TABLE machine ADD COLUMN legacy_relay_scope TEXT;
        ALTER TABLE machine ADD COLUMN legacy_relay_cutoff TEXT;",
    )?;
    if let Some((scope, cutoff)) = legacy_relays {
        connection.execute(
            "UPDATE machine SET legacy_relay_scope = ?1, legacy_relay_cutoff = ?2
             WHERE singleton = 1",
            params![scope, cutoff],
        )?;
    }
    Ok(())
}

pub(super) fn legacy_cutoff(
    connection: &Connection,
    scope: &str,
) -> rusqlite::Result<Option<String>> {
    connection.query_row(
        "SELECT CASE WHEN legacy_relay_scope = ?1 THEN legacy_relay_cutoff END
         FROM machine WHERE singleton = 1",
        [scope],
        |row| row.get(0),
    )
}

/// The binding is stable across daemon-local run generations.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct NativeRelayBinding {
    pub(crate) agent_id: String,
    pub(crate) process: ProcessIdentity,
}

pub(crate) struct NativeRelayTable(Arc<Store>);

impl NativeRelayTable {
    pub(super) fn new(store: Arc<Store>) -> Self {
        Self(store)
    }

    pub(crate) fn cutoff(&self) -> Option<&str> {
        self.0.legacy_relay_cutoff.as_deref()
    }

    fn scope(&self) -> anyhow::Result<&str> {
        self.0
            .native_relay_scope
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("process birth scope is unavailable"))
    }

    pub(crate) fn find(
        &self,
        relay: &ProcessIdentity,
    ) -> anyhow::Result<Option<NativeRelayBinding>> {
        let Some(scope) = self.0.native_relay_scope.as_deref() else {
            return Ok(None);
        };
        self.0.with(
            || "read a native relay binding".into(),
            |connection| find(connection, scope, relay),
        )
    }

    /// An occupied key can only confirm the original binding, including when two connections race.
    pub(crate) fn keep(
        &self,
        relay: &ProcessIdentity,
        binding: &NativeRelayBinding,
    ) -> anyhow::Result<bool> {
        let scope = self.scope()?;
        self.0.with(
            || "save a native relay binding".into(),
            |connection| {
                let inserted = connection
                    .prepare_cached(
                        "INSERT INTO native_relay_bindings
                        (scope, relay_pid, relay_birth, agent_id, cli_pid, cli_birth)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT (scope, relay_pid, relay_birth) DO NOTHING",
                    )?
                    .execute(params![
                        scope,
                        relay.pid,
                        relay.birth,
                        binding.agent_id,
                        binding.process.pid,
                        binding.process.birth,
                    ])?;
                Ok(inserted == 1 || find(connection, scope, relay)?.as_ref() == Some(binding))
            },
        )
    }

    /// A living relay keeps its original binding even when its run ends. Never hold the SQLite
    /// lock while checking process liveness. Delete only exact keys in one commit.
    pub(crate) fn sweep(&self) -> anyhow::Result<()> {
        let Some(scope) = self.0.native_relay_scope.as_deref() else {
            return Ok(());
        };
        let keys = self.0.with(
            || "list native relay bindings".into(),
            |connection| {
                let mut statement = connection.prepare_cached(
                    "SELECT scope, relay_pid, relay_birth FROM native_relay_bindings",
                )?;
                statement
                    .query_map([], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            ProcessIdentity {
                                pid: row.get(1)?,
                                birth: row.get(2)?,
                            },
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()
            },
        )?;
        let ended: Vec<_> = keys
            .into_iter()
            .filter(|(saved_scope, relay)| {
                saved_scope != scope || matches!(unix_process::presence(relay), Ok(Presence::Ended))
            })
            .collect();
        if ended.is_empty() {
            return Ok(());
        }
        self.0.transaction(
            || "prune native relay bindings".into(),
            |connection| {
                let mut delete = connection.prepare_cached(
                    "DELETE FROM native_relay_bindings
                     WHERE scope = ?1 AND relay_pid = ?2 AND relay_birth = ?3",
                )?;
                for (saved_scope, relay) in ended {
                    delete.execute(params![saved_scope, relay.pid, relay.birth])?;
                }
                Ok(())
            },
        )
    }
}

fn find(
    connection: &Connection,
    scope: &str,
    relay: &ProcessIdentity,
) -> rusqlite::Result<Option<NativeRelayBinding>> {
    connection
        .prepare_cached(
            "SELECT agent_id, cli_pid, cli_birth FROM native_relay_bindings
         WHERE scope = ?1 AND relay_pid = ?2 AND relay_birth = ?3",
        )?
        .query_row(params![scope, relay.pid, relay.birth], |row| {
            Ok(NativeRelayBinding {
                agent_id: row.get(0)?,
                process: ProcessIdentity {
                    pid: row.get(1)?,
                    birth: row.get(2)?,
                },
            })
        })
        .optional()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_native_relay_key_keeps_its_original_run_until_that_relay_ends() {
        let table = Store::in_memory().native_relay_table();
        let relay = unix_process::own_identity().unwrap();
        let reused = ProcessIdentity {
            pid: relay.pid,
            birth: format!("{}_previous", relay.birth),
        };
        let binding = NativeRelayBinding {
            agent_id: "a1".into(),
            process: ProcessIdentity {
                pid: 1,
                birth: "run".into(),
            },
        };
        let different_run = NativeRelayBinding {
            agent_id: binding.agent_id.clone(),
            process: ProcessIdentity {
                pid: 1,
                birth: "resumed".into(),
            },
        };

        // SEC-25: a repeated keep confirms the same run. A conflict cannot change its actor.
        assert!(table.keep(&relay, &binding).unwrap());
        assert!(table.keep(&relay, &binding).unwrap());
        assert!(!table.keep(&relay, &different_run).unwrap());
        assert_eq!(table.find(&reused).unwrap(), None);
        assert!(table.keep(&reused, &different_run).unwrap());

        table.sweep().unwrap();
        assert_eq!(table.find(&relay).unwrap(), Some(binding));
        assert_eq!(table.find(&reused).unwrap(), None);
    }
}
