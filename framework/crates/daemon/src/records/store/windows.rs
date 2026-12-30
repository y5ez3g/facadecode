//! The `windows` and `agent_windows` tables from earlier builds. This build no longer populates
//! them. Versions 0.1.0 and 0.1.1 read `agent_windows` with every agent record.

use rusqlite::Connection;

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
