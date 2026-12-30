//! Durable facts about this home's machine connections and the names it has seen.

use std::collections::HashMap;
use std::sync::Arc;

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::records::store::Store;

/// The SSH destination and optional Facade home saved for a machine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SavedConnection {
    pub(crate) machine_id: String,
    pub(crate) ssh_destination: String,
    pub(crate) remote_home: Option<String>,
}

/// A saved SSH connection and its normalized login arguments.
pub(crate) struct SavedSsh {
    pub(crate) config: SavedConnection,
    pub(crate) argv: Vec<String>,
    pub(crate) reader: Option<SavedReader>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SavedReader {
    UnixCommand,
    UnixShell,
    WindowsShell,
}

pub(crate) struct MachineObservation<'a> {
    pub(crate) machine_id: &'a str,
    pub(crate) name: &'a str,
    pub(crate) remembered_route: Option<&'a [String]>,
}

pub(super) fn add_tables(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "CREATE TABLE saved_connections (
            machine_id TEXT PRIMARY KEY,
            ssh_destination TEXT NOT NULL,
            remote_home TEXT,
            ssh_args TEXT
        );
        CREATE TABLE known_machines (
            machine_id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            last_seen TEXT
        );
        CREATE TABLE remembered_routes (machine_id TEXT PRIMARY KEY, route TEXT NOT NULL);
        CREATE TABLE legacy_machines (machine_id TEXT PRIMARY KEY, name TEXT NOT NULL);",
    )
}

fn read_connection(row: &Row<'_>) -> rusqlite::Result<SavedConnection> {
    Ok(SavedConnection {
        machine_id: row.get(0)?,
        ssh_destination: row.get(1)?,
        remote_home: row.get(2)?,
    })
}

pub(super) fn add_saved_ssh_reader(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch("ALTER TABLE saved_connections ADD COLUMN remote_reader TEXT")
}

fn read_saved_ssh(row: &Row<'_>) -> rusqlite::Result<SavedSsh> {
    let config = read_connection(row)?;
    let args: Option<String> = row.get(3)?;
    let argv = match args {
        Some(args) => serde_json::from_str(&args).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                3,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        None => vec![config.ssh_destination.clone()],
    };
    let reader: Option<String> = row.get(4)?;
    let reader = match reader.as_deref() {
        Some("unix_command") => Some(SavedReader::UnixCommand),
        Some("unix_shell") => Some(SavedReader::UnixShell),
        Some("windows_shell") => Some(SavedReader::WindowsShell),
        _ => None,
    };
    Ok(SavedSsh {
        config,
        argv,
        reader,
    })
}

/// A handle to the tables owned by `network`. They store this machine's name, saved SSH connections
/// and the machines and routes the daemon has seen. Every method blocks.
pub(crate) struct MachineTable(Arc<Store>);

impl MachineTable {
    pub(super) fn new(store: Arc<Store>) -> MachineTable {
        MachineTable(store)
    }

    pub(crate) fn saved_ssh(&self) -> anyhow::Result<Vec<SavedSsh>> {
        self.0.with(
            || "read saved SSH connections".into(),
            |connection| {
                connection
                    .prepare(
                        "SELECT machine_id, ssh_destination, remote_home, ssh_args, remote_reader
                FROM saved_connections ORDER BY machine_id",
                    )?
                    .query_map([], read_saved_ssh)?
                    .collect()
            },
        )
    }

    pub(crate) fn save_verified_ssh(
        &self,
        saved: &SavedSsh,
        name: &str,
        expected_machine_id: Option<&str>,
    ) -> anyhow::Result<(SavedSsh, bool)> {
        let args = serde_json::to_string(&saved.argv)?;
        let config = &saved.config;
        let replace = expected_machine_id == Some(config.machine_id.as_str());
        self.0.transaction(
            || format!("save the SSH connection to {}", config.machine_id),
            |connection| {
                let existed = connection
                    .query_row(
                        "SELECT 1 FROM saved_connections WHERE machine_id = ?1",
                        [&config.machine_id],
                        |_| Ok(()),
                    )
                    .optional()?
                    .is_some();
                connection.execute(
                    "INSERT INTO saved_connections (machine_id, ssh_destination, remote_home, ssh_args)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(machine_id) DO UPDATE SET
                         ssh_destination = excluded.ssh_destination,
                         remote_home = excluded.remote_home,
                         ssh_args = excluded.ssh_args,
                         remote_reader = NULL
                     WHERE ?5",
                    params![
                        config.machine_id,
                        config.ssh_destination,
                        config.remote_home,
                        args,
                        replace
                    ],
                )?;
                let kept = connection.query_row(
                    "SELECT machine_id, ssh_destination, remote_home, ssh_args, remote_reader
                     FROM saved_connections WHERE machine_id = ?1",
                    [&config.machine_id],
                    read_saved_ssh,
                )?;
                // A newly saved connection is the first direct one, even to a machine already
                // seen through another machine's routes.
                let first = if kept.config == *config && kept.argv == saved.argv {
                    remember_machine(connection, &config.machine_id, name)?;
                    !existed
                } else {
                    false
                };
                Ok((kept, first))
            },
        )
    }

    pub(crate) fn remember_ssh_reader(&self, id: &str, reader: SavedReader) -> anyhow::Result<()> {
        let reader = match reader {
            SavedReader::UnixCommand => "unix_command",
            SavedReader::UnixShell => "unix_shell",
            SavedReader::WindowsShell => "windows_shell",
        };
        self.0.with(
            || "remember a saved SSH reader".into(),
            |connection| {
                connection.execute(
                    "UPDATE saved_connections SET remote_reader = ?2 WHERE machine_id = ?1",
                    params![id, reader],
                )
            },
        )?;
        Ok(())
    }

    /// NET-4, STORE-2. Persist reachable machines and path changes from one publication.
    pub(crate) fn remember_topology<'a>(
        &self,
        machines: impl Iterator<Item = MachineObservation<'a>>,
        retired_routes: &[String],
    ) -> anyhow::Result<()> {
        let mut observed = Vec::new();
        for machine in machines {
            let route = machine
                .remembered_route
                .map(serde_json::to_string)
                .transpose()?;
            observed.push((machine, route));
        }
        if observed.is_empty() && retired_routes.is_empty() {
            return Ok(());
        }
        self.0.transaction(|| "remember the machine topology".into(), |transaction| {
            if !retired_routes.is_empty() {
                let mut retire = transaction.prepare_cached("DELETE FROM remembered_routes WHERE machine_id = ?1")?;
                for id in retired_routes {
                    retire.execute([id])?;
                }
            }
            let mut contact = transaction.prepare_cached(
                "INSERT INTO known_machines (machine_id, name, last_seen) VALUES (?1, ?2, ?3)
                 ON CONFLICT(machine_id) DO UPDATE SET name = excluded.name, last_seen = excluded.last_seen",
            )?;
            let mut path = transaction.prepare_cached(
                "INSERT INTO remembered_routes(machine_id, route) VALUES (?1, ?2)
                 ON CONFLICT(machine_id) DO UPDATE SET route = excluded.route WHERE route <> excluded.route",
            )?;
            let last_seen = facade_base::time::iso_now();
            for (machine, route) in observed {
                contact.execute(params![machine.machine_id, machine.name, last_seen])?;
                if let Some(route) = route {
                    path.execute(params![machine.machine_id, route])?;
                }
            }
            #[cfg(debug_assertions)]
            facade_base::test_points::gate_for_test("before-topology-commit");
            Ok(())
        })
    }

    pub(crate) fn remembered_routes(&self) -> anyhow::Result<Vec<(String, Vec<String>)>> {
        self.0.with(
            || "read saved routes".into(),
            |connection| {
                connection
                    .prepare("SELECT machine_id, route FROM remembered_routes")?
                    .query_map([], |row| {
                        let route: String = row.get(1)?;
                        let route = serde_json::from_str(&route).map_err(|error| {
                            rusqlite::Error::FromSqlConversionFailure(
                                1,
                                rusqlite::types::Type::Text,
                                Box::new(error),
                            )
                        })?;
                        Ok((row.get(0)?, route))
                    })?
                    .collect()
            },
        )
    }

    pub(crate) fn machine_last_seen(&self) -> anyhow::Result<HashMap<String, String>> {
        self.0.with(|| "read machine contact times".into(), |connection| {
            connection.prepare("SELECT machine_id, last_seen FROM known_machines WHERE last_seen IS NOT NULL")?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect()
        })
    }

    pub(crate) fn rename_machine(&self, name: &str) -> anyhow::Result<()> {
        self.0.with(
            || "save this machine's name".to_string(),
            |connection| {
                connection.execute("UPDATE machine SET name = ?1 WHERE singleton = 1", [name])
            },
        )?;
        Ok(())
    }

    pub(crate) fn delete_connection(&self, machine_id: &str) -> anyhow::Result<Option<SavedSsh>> {
        self.0.transaction(
            || format!("delete the saved connection to {machine_id}"),
            |connection| {
                connection
                    .query_row(
                        "DELETE FROM saved_connections WHERE machine_id = ?1
                         RETURNING machine_id, ssh_destination, remote_home, ssh_args, remote_reader",
                        [machine_id],
                        read_saved_ssh,
                    )
                    .optional()
            },
        )
    }

    /// Remembers the name now advertised for a machine. Returns true on first sighting.
    pub(crate) fn remember_machine(&self, machine_id: &str, name: &str) -> anyhow::Result<bool> {
        self.0.transaction(
            || format!("remember the name of machine {machine_id}"),
            |transaction| remember_machine(transaction, machine_id, name),
        )
    }

    pub(crate) fn known_machine_names(&self) -> anyhow::Result<HashMap<String, String>> {
        self.0.with(
            || "read the known machine names".to_string(),
            |connection| {
                connection
                    .prepare("SELECT machine_id, name FROM known_machines")?
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect()
            },
        )
    }
}

fn remember_machine(
    connection: &Connection,
    machine_id: &str,
    name: &str,
) -> rusqlite::Result<bool> {
    let last_seen = facade_base::time::iso_now();
    let inserted = connection.execute(
        "INSERT INTO known_machines (machine_id, name, last_seen) VALUES (?1, ?2, ?3)
         ON CONFLICT(machine_id) DO NOTHING",
        params![machine_id, name, last_seen],
    )?;
    if inserted == 0 {
        connection.execute(
            "UPDATE known_machines SET name = ?2, last_seen = ?3 WHERE machine_id = ?1",
            params![machine_id, name, last_seen],
        )?;
    }
    Ok(inserted == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use facade_base::test_support::TestFolder;

    /// NET-4, STORE-2. A rejected route rolls back the contact rows and any retirement in the batch.
    #[test]
    fn a_topology_batch_reopens_as_one_complete_version() {
        let framework = TestFolder::new("machine-topology");
        let open = || Store::open(&framework, &[]).unwrap().store;
        let old_path = ["old-hop".into(), "leaf".into()];
        let new_path = ["new-hop".into(), "leaf".into()];
        let retired_path = ["old-hop".into(), "former".into()];
        let store = open();
        store
            .machine_table()
            .remember_machine("offline", "offline")
            .unwrap();
        store
            .machine_table()
            .remember_topology(
                [
                    MachineObservation {
                        machine_id: "direct",
                        name: "old-direct",
                        remembered_route: None,
                    },
                    MachineObservation {
                        machine_id: "leaf",
                        name: "old-leaf",
                        remembered_route: Some(&old_path),
                    },
                    MachineObservation {
                        machine_id: "former",
                        name: "former-peer",
                        remembered_route: Some(&retired_path),
                    },
                ]
                .into_iter(),
                &[],
            )
            .unwrap();
        let old_contact = "2000-01-01T00:00:00.000Z";
        store
            .with(
                || "prepare the previous topology".into(),
                |db| {
                    db.execute("UPDATE known_machines SET last_seen = ?1", [old_contact])?;
                    db.execute_batch(
                        "CREATE TRIGGER reject_test_route BEFORE UPDATE ON remembered_routes
                 BEGIN SELECT RAISE(ABORT, 'test route refusal'); END;",
                    )
                },
            )
            .unwrap();
        let update = |table: &MachineTable| {
            table.remember_topology(
                [
                    MachineObservation {
                        machine_id: "direct",
                        name: "new-direct",
                        remembered_route: None,
                    },
                    MachineObservation {
                        machine_id: "leaf",
                        name: "new-leaf",
                        remembered_route: Some(&new_path),
                    },
                ]
                .into_iter(),
                &["former".into()],
            )
        };

        let error = update(&store.machine_table()).unwrap_err();
        assert!(
            error.to_string().contains("test route refusal"),
            "{error:#}"
        );
        drop(store);
        let store = open();
        let names = store.machine_table().known_machine_names().unwrap();
        assert_eq!(names["direct"], "old-direct");
        assert_eq!(names["leaf"], "old-leaf");
        let saved: HashMap<_, _> = store
            .machine_table()
            .remembered_routes()
            .unwrap()
            .into_iter()
            .collect();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved["leaf"], old_path);
        assert_eq!(saved["former"], retired_path);
        for contact in store.machine_table().machine_last_seen().unwrap().values() {
            assert_eq!(contact, old_contact);
        }
        store
            .with(
                || "allow the next topology".into(),
                |db| db.execute_batch("DROP TRIGGER reject_test_route"),
            )
            .unwrap();
        update(&store.machine_table()).unwrap();
        drop(store);

        let store = open();
        let names = store.machine_table().known_machine_names().unwrap();
        assert_eq!(names["direct"], "new-direct");
        assert_eq!(names["leaf"], "new-leaf");
        assert_eq!(names["offline"], "offline");
        assert_eq!(names["former"], "former-peer");
        assert_eq!(
            store.machine_table().remembered_routes().unwrap(),
            [("leaf".into(), new_path.to_vec())]
        );
        let contacts = store.machine_table().machine_last_seen().unwrap();
        assert!(contacts["direct"].as_str() > old_contact);
        assert_eq!(contacts["leaf"], contacts["direct"]);
        assert_eq!(contacts["offline"], old_contact);
    }

    #[test]
    fn a_version_seven_saved_route_migrates_without_a_reader() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE saved_connections (
                machine_id TEXT PRIMARY KEY,
                ssh_destination TEXT NOT NULL,
                remote_home TEXT,
                ssh_args TEXT
             );
             INSERT INTO saved_connections VALUES ('peer', 'lab', NULL, '[\"lab\"]');
             CREATE TABLE agents (agent_id TEXT PRIMARY KEY);
             CREATE TABLE messages (message_id TEXT PRIMARY KEY);
             CREATE TABLE machine (singleton INTEGER PRIMARY KEY, machine_id TEXT, name TEXT);
             INSERT INTO machine VALUES (1, 'local', 'lab');
             PRAGMA user_version = 7;",
        )
        .unwrap();
        // NET-54 and STORE-4. The saved default home continues to use discovery.
        crate::records::store::migrate(&mut db).unwrap();
        assert_eq!(
            db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .unwrap(),
            crate::records::store::SCHEMA_VERSION
        );
        let saved = db
            .query_row(
                "SELECT machine_id, ssh_destination, remote_home, ssh_args, remote_reader
                 FROM saved_connections",
                [],
                read_saved_ssh,
            )
            .unwrap();
        assert_eq!(saved.config.machine_id, "peer");
        assert_eq!(saved.argv, ["lab"]);
        assert_eq!(saved.config.remote_home, None);
        assert_eq!(saved.reader, None);
    }

    #[test]
    fn the_first_saved_connection_is_first_for_a_machine_seen_through_routes() {
        let framework = TestFolder::new("first-saved-connection");
        let store = Store::open(&framework, &[]).unwrap().store;
        let machine_id = "5b0f3c2e-8a8e-4c55-9d1b-6f0d3e5a7c11";
        // Another machine's routes showed this one before it had a connection of its own.
        assert!(
            store
                .machine_table()
                .remember_machine(machine_id, "ssh-eu")
                .unwrap()
        );
        let ssh = SavedSsh {
            config: SavedConnection {
                machine_id: machine_id.into(),
                ssh_destination: "tester@eu".into(),
                remote_home: None,
            },
            argv: vec!["tester@eu".into()],
            reader: None,
        };
        let (_, first) = store
            .machine_table()
            .save_verified_ssh(&ssh, "ssh-eu", None)
            .unwrap();
        assert!(first, "a newly saved connection is the first direct one");
        let (_, again) = store
            .machine_table()
            .save_verified_ssh(&ssh, "ssh-eu", None)
            .unwrap();
        assert!(!again, "saving the same connection again is not");
    }

    #[test]
    fn a_saved_connection_changes_only_with_the_expected_machine_id() {
        let framework = TestFolder::new("saved-connections");
        let store = Store::open(&framework, &[]).unwrap().store;
        let saved = [
            SavedConnection {
                machine_id: "20992f22-a645-4b31-acbe-3bdaa29dead0".into(),
                ssh_destination: "desk".into(),
                remote_home: None,
            },
            SavedConnection {
                machine_id: "7164b21c-c4d6-4406-817b-e4860fb1eb63".into(),
                ssh_destination: "user@gpu".into(),
                remote_home: Some("/var/lib/facade".into()),
            },
        ];
        for connection in &saved {
            let ssh = SavedSsh {
                config: connection.clone(),
                argv: vec![connection.ssh_destination.clone()],
                reader: None,
            };
            let (kept, first) = store
                .machine_table()
                .save_verified_ssh(&ssh, &connection.ssh_destination, None)
                .unwrap();
            assert_eq!(kept.config, *connection);
            assert_eq!(kept.argv, ssh.argv);
            assert!(first);
        }
        // NET-54. Replacing one route clears its learned reader.
        store
            .machine_table()
            .remember_ssh_reader(&saved[0].machine_id, SavedReader::UnixCommand)
            .unwrap();
        store
            .machine_table()
            .remember_ssh_reader(&saved[1].machine_id, SavedReader::UnixCommand)
            .unwrap();
        let replacement = SavedSsh {
            config: SavedConnection {
                ssh_destination: "another-desk".into(),
                remote_home: Some("/tmp/other-facade".into()),
                ..saved[0].clone()
            },
            argv: vec!["-p".into(), "2222".into(), "another-desk".into()],
            reader: None,
        };
        let (kept, _) = store
            .machine_table()
            .save_verified_ssh(&replacement, "new-desk", None)
            .unwrap();
        assert_eq!(kept.config, saved[0]);
        let (_, first) = store
            .machine_table()
            .save_verified_ssh(&replacement, "new-desk", Some(&saved[0].machine_id))
            .unwrap();
        assert!(!first);

        drop(store);
        let store = Store::open(&framework, &[]).unwrap().store;
        let restored = store.machine_table().saved_ssh().unwrap();
        assert_eq!(restored[0].config, replacement.config);
        assert_eq!(restored[0].argv, replacement.argv);
        assert_eq!(restored[0].reader, None);
        assert_eq!(restored[1].config, saved[1]);
        assert_eq!(restored[1].reader, Some(SavedReader::UnixCommand));
        assert_eq!(
            store.machine_table().known_machine_names().unwrap()[&saved[0].machine_id],
            "new-desk"
        );
        for connection in restored {
            let id = &connection.config.machine_id;
            let removed = store
                .machine_table()
                .delete_connection(id)
                .unwrap()
                .unwrap();
            assert_eq!(removed.config, connection.config);
            assert_eq!(removed.argv, connection.argv);
            assert!(
                store
                    .machine_table()
                    .delete_connection(id)
                    .unwrap()
                    .is_none()
            );
        }
        assert!(store.machine_table().saved_ssh().unwrap().is_empty());
    }
}
