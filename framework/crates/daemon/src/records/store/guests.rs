//! The `guests` table: each guest's record, so that a daemon started anew lists it again with its
//! number, its inbox and its YOLO. A guest's row is written as it joins and goes with its inbox when
//! the guest ends (`GuestTable::delete_guest`). Its environment stays in memory.

use std::sync::Arc;

use rusqlite::{Connection, params};

use crate::records::store::{Gone, Store, messages};
use crate::records::time_limits;

/// A guest's record as the store keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GuestRecord {
    pub(crate) agent_id: String,
    pub(crate) name: String,
    pub(crate) cli: String,
    /// Its relay process, `relay-<pid>-<birth>`.
    pub(crate) session: String,
    pub(crate) cwd: String,
    pub(crate) created_at: String,
    /// When it joined, in UTC ISO 8601 with milliseconds. A machine restart since then ended it.
    pub(crate) heard_at: String,
    /// The machine's YOLO when it joined. Off where the row has none.
    pub(crate) yolo: bool,
}

pub(super) fn add_table(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "CREATE TABLE guests (
			agent_id TEXT PRIMARY KEY,
			name TEXT NOT NULL,
			cli TEXT NOT NULL,
			session TEXT NOT NULL,
			cwd TEXT NOT NULL,
			created_at TEXT NOT NULL,
			heard_at TEXT NOT NULL,
			yolo INTEGER
		);",
    )
}

/// The handle of the `guests` table, which the daemon's guests own. Every method blocks.
#[derive(Clone)]
pub(crate) struct GuestTable(Arc<Store>);

impl GuestTable {
    pub(super) fn new(store: Arc<Store>) -> GuestTable {
        GuestTable(store)
    }

    /// Commits a guest's record as it joins.
    pub(crate) fn keep_guest(&self, guest: &GuestRecord) -> anyhow::Result<()> {
        self.0.with(
            || format!("keep the record of guest {}", guest.agent_id),
            |connection| {
                connection.execute(
                    "INSERT INTO guests (agent_id, name, cli, session, cwd, created_at, heard_at, yolo) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        guest.agent_id,
                        guest.name,
                        guest.cli,
                        guest.session,
                        guest.cwd,
                        guest.created_at,
                        guest.heard_at,
                        guest.yolo,
                    ],
                )
            },
        )?;
        Ok(())
    }

    /// Changes only the name of a guest that is still present.
    pub(in crate::records) fn rename_guest(
        &self,
        agent_id: &str,
        name: &str,
    ) -> anyhow::Result<bool> {
        self.0.with(
            || format!("save the name of guest {agent_id}"),
            |connection| {
                connection
                    .execute(
                        "UPDATE guests SET name = ?2 WHERE agent_id = ?1",
                        [agent_id, name],
                    )
                    .map(|count| count == 1)
            },
        )
    }

    /// Every guest's record, by number.
    pub(crate) fn guests(&self) -> anyhow::Result<Vec<GuestRecord>> {
        self.0.with(
            || "read the guests".to_string(),
            |connection| {
                let mut statement = connection.prepare(
                    "SELECT agent_id, name, cli, session, cwd, created_at, heard_at, yolo FROM guests \
                     ORDER BY CAST(substr(agent_id, 2) AS INTEGER)",
                )?;
                let rows = statement.query_map([], |row| {
                    Ok(GuestRecord {
                        agent_id: row.get(0)?,
                        name: row.get(1)?,
                        cli: row.get(2)?,
                        session: row.get(3)?,
                        cwd: row.get(4)?,
                        created_at: row.get(5)?,
                        heard_at: row.get(6)?,
                        yolo: row.get::<_, Option<bool>>(7)?.unwrap_or(false),
                    })
                })?;
                rows.collect()
            },
        )
    }

    /// Deletes a guest's record and its inbox, in one transaction. The messages it sent stay in
    /// their recipients' inboxes. Returns the messages deleted. Blocks.
    pub(crate) fn delete_guest(&self, agent_id: &str) -> anyhow::Result<Vec<Gone>> {
        self.0.transaction(
            || format!("delete the record of guest {agent_id}"),
            |transaction| {
                transaction.execute("DELETE FROM guests WHERE agent_id = ?1", [agent_id])?;
                messages::delete_inbox(transaction, agent_id, &time_limits::an_hour_ago())
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guest(number: u64, yolo: bool) -> GuestRecord {
        GuestRecord {
            agent_id: format!("a{number}"),
            name: format!("Guest {number}"),
            cli: "claude".into(),
            session: format!("relay-{number}-birth"),
            cwd: "/w".into(),
            created_at: "2026-11-01T00:00:00.000Z".into(),
            heard_at: "2026-11-01T00:00:00.000Z".into(),
            yolo,
        }
    }

    /// A guest's record is read back as it joined, YOLO included. A row with no YOLO reads as off,
    /// and the record's deletion takes its inbox with it.
    #[test]
    fn a_guest_s_record_is_kept_with_its_yolo_and_deleted_with_its_inbox() {
        let store = Store::in_memory();
        let kept = [guest(9, false), guest(10, true)];
        for record in kept.iter().rev() {
            store.guest_table().keep_guest(record).unwrap();
        }
        assert_eq!(store.guest_table().guests().unwrap(), kept, "by number");
        store
            .connection
            .lock()
            .unwrap()
            .execute("UPDATE guests SET yolo = NULL", [])
            .unwrap();
        assert!(
            store
                .guest_table()
                .guests()
                .unwrap()
                .iter()
                .all(|guest| !guest.yolo)
        );
        store
            .insert_message(&crate::test_support::message(0, "a9"), None)
            .unwrap();
        store.guest_table().delete_guest("a9").unwrap();
        assert_eq!(store.guest_table().guests().unwrap().len(), 1);
        assert!(
            store.message_table().inbox("a9").unwrap().is_empty(),
            "its inbox went with it"
        );
    }
}
