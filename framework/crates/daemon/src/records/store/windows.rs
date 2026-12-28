//! The `windows` table keeps each logical editor window's last instance and description for
//! recovery and workspace rebinding. The daemon lists the terminal window separately.
//! `agent_windows` stays empty. 0.1.0 and 0.1.1 read it with every agent record.

#[cfg(test)]
use std::sync::Arc;

use rusqlite::Connection;
#[cfg(test)]
use rusqlite::params;

#[cfg(test)]
use crate::records::log;
#[cfg(test)]
use crate::records::store::{Store, WindowDescription, WindowRow};

pub(super) fn add_table(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "CREATE TABLE windows (
			window_id TEXT PRIMARY KEY,
			label TEXT NOT NULL,
			environment TEXT NOT NULL,
			workspace TEXT,
			folders TEXT NOT NULL,
			branch_prefix TEXT,
			sequence INTEGER NOT NULL,
			instance TEXT NOT NULL
		);
		CREATE TABLE agent_windows (
			agent_id TEXT NOT NULL,
			machine_id TEXT NOT NULL,
			window_id TEXT NOT NULL,
			PRIMARY KEY (agent_id, machine_id, window_id)
		);
		CREATE INDEX agent_windows_by_window ON agent_windows (machine_id, window_id);",
    )
}

/// A handle for testing that the persisted window rows can still be read and written.
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct WindowTable(Arc<Store>);

#[cfg(test)]
impl WindowTable {
    pub(super) fn new(store: Arc<Store>) -> WindowTable {
        WindowTable(store)
    }

    /// Writes the logical window and its binding. Environment variables and colors live in memory.
    pub(crate) fn save_logical_window(&self, row: &WindowRow) -> anyhow::Result<()> {
        let window = &row.description;
        let folders = serde_json::to_string(&window.folders)?;
        let sequence = i64::try_from(row.sequence)?;
        self.0.with(
            || format!("save window {}", row.window_id),
            |connection| {
                connection.execute(
                    "INSERT OR REPLACE INTO windows \
                     (window_id, label, environment, workspace, folders, branch_prefix, sequence, instance) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        row.window_id,
                        window.name,
                        window.environment,
                        window.workspace,
                        folders,
                        window.branch_prefix,
                        sequence,
                        window.instance_id,
                    ],
                )
            },
        )?;
        Ok(())
    }

    /// Saved logical windows, in allocation order, with the last instance of each binding.
    pub(crate) fn logical_windows(&self) -> anyhow::Result<Vec<WindowRow>> {
        let rows = self.0.with(
            || "read the windows".to_string(),
            |connection| {
                let mut statement = connection.prepare(
                    "SELECT window_id, sequence, instance, label, environment, workspace, folders, \
                     branch_prefix FROM windows ORDER BY sequence, window_id",
                )?;
                let rows = statement.query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, Option<String>>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, Option<String>>(7)?,
                    ))
                })?;
                Ok(rows.collect::<Vec<_>>())
            },
        )?;
        let mut windows = Vec::new();
        for row in rows {
            let read = row.map_err(anyhow::Error::from).and_then(
                |(
                    window_id,
                    sequence,
                    instance_id,
                    name,
                    environment,
                    workspace,
                    folders,
                    branch_prefix,
                )| {
                    Ok(WindowRow {
                        window_id,
                        sequence: u64::try_from(sequence)?,
                        description: WindowDescription {
                            instance_id,
                            name,
                            environment,
                            workspace,
                            folders: serde_json::from_str(&folders)?,
                            branch_prefix,
                            env: None,
                        },
                    })
                },
            );
            match read {
                Ok(window) => windows.push(window),
                Err(err) => log(
                    "warn",
                    &format!("skipping a window this build cannot read: {err}"),
                ),
            }
        }
        Ok(windows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(instance_id: &str, workspace: &str) -> WindowDescription {
        WindowDescription {
            instance_id: instance_id.into(),
            name: format!("{instance_id} (Workspace)"),
            environment: "ssh-remote+devbox".into(),
            workspace: Some(workspace.into()),
            folders: vec!["/work/app".into(), "/work/lib".into()],
            branch_prefix: Some("user1/".into()),
            env: None,
        }
    }

    /// A logical window keeps its allocation order and description across reopening.
    #[test]
    fn a_window_keeps_its_logical_id_and_latest_instance() {
        let framework = facade_base::test_support::TestFolder::new("windowsreopen");
        let store = Store::open(&framework, &[]).unwrap().store;
        let mut kept = WindowRow {
            window_id: "win-1".into(),
            sequence: 1,
            description: window("first-instance", "workspace"),
        };
        let windows = store.window_table();
        windows.save_logical_window(&kept).unwrap();
        kept.description = WindowDescription {
            instance_id: "later-instance".into(),
            name: "renamed".into(),
            folders: vec!["/work/app".into()],
            env: Some(std::collections::BTreeMap::from([(
                "PATH".into(),
                "/custom".into(),
            )])),
            ..kept.description
        };
        windows.save_logical_window(&kept).unwrap();
        drop(windows);
        drop(store);

        let store = Store::open(&framework, &[]).unwrap().store;
        let rows = store.window_table().logical_windows().unwrap();
        let [row] = rows.as_slice() else {
            panic!("expected one logical window");
        };
        assert_eq!(row.window_id, kept.window_id);
        assert_eq!(row.sequence, kept.sequence);
        kept.description.env = None;
        assert_eq!(row.description, kept.description);
    }
}
