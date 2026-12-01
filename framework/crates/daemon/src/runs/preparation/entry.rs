//! A project shared entry: Facade Framework's `facade` server in a project MCP file of the CLI's, which
//! the runs in that folder share while any of them runs (Devin's on Windows). The entry holds no
//! run's identity. The person's own content in the file stays as it is, the entry goes after the
//! last run that uses it, and an entry that someone changed stays.

use std::collections::HashMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{Map, Value};

const SERVERS: &str = "mcpServers";
const SERVER: &str = "facade";

/// The entry each run uses, by agent.
#[derive(Default)]
pub(super) struct Entries {
    users: Mutex<HashMap<String, (PathBuf, Value)>>,
}

impl Entries {
    /// Has run `id` use `entry` in `file`, adding it where the file names no `facade` server.
    /// Returns why the run cannot have it.
    pub(super) fn hold(&self, id: &str, file: &Path, entry: &Value) -> Result<(), String> {
        let mut users = self.users.lock().unwrap();
        let mut config = read(file)?;
        let servers = config
            .entry(SERVERS)
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
            .ok_or_else(|| format!("{} has an {SERVERS} that is not an object", file.display()))?;
        match servers.get(SERVER) {
            Some(theirs) if theirs == entry => {}
            Some(_) => {
                return Err(format!(
                    "{} names a {SERVER} server that is not Facade's; Facade leaves it as it is, and the run has no Facade tools",
                    file.display()
                ));
            }
            None => {
                servers.insert(SERVER.into(), entry.clone());
                write(file, &config)
                    .map_err(|error| format!("{} could not be written: {error}", file.display()))?;
            }
        }
        users.insert(id.into(), (file.into(), entry.clone()));
        Ok(())
    }

    /// A recovered run `id` uses `entry` where `file` holds it.
    pub(super) fn recovered(&self, id: &str, file: &Path, entry: &Value) {
        if read(file).is_ok_and(|config| config[SERVERS][SERVER] == *entry) {
            let mut users = self.users.lock().unwrap();
            users.insert(id.into(), (file.into(), entry.clone()));
        }
    }

    /// Run `id` is done with its entry. After the last run using it, the entry goes, with what
    /// only it filled: an empty server table, and a file and folder Facade alone left.
    pub(super) fn released(&self, id: &str) {
        let mut users = self.users.lock().unwrap();
        let Some((file, entry)) = users.remove(id) else {
            return;
        };
        if users.values().any(|(other, _)| *other == file) {
            return;
        }
        let Ok(mut config) = read(&file) else {
            return;
        };
        let Some(servers) = config.get_mut(SERVERS).and_then(Value::as_object_mut) else {
            return;
        };
        if servers.get(SERVER) != Some(&entry) {
            facade_base::log::write(
                "daemon",
                "info",
                &format!(
                    "the facade server in {} was changed since Facade added it. Facade kept it.",
                    file.display()
                ),
            );
            return;
        }
        servers.shift_remove(SERVER);
        if servers.is_empty() {
            config.shift_remove(SERVERS);
        }
        let removed = if config.is_empty() {
            fs::remove_file(&file).map(|()| {
                if let Some(folder) = file.parent() {
                    // Another file keeps its folder.
                    let _ = fs::remove_dir(folder);
                }
            })
        } else {
            write(&file, &config)
        };
        if let Err(error) = removed {
            facade_base::log::write(
                "daemon",
                "warn",
                &format!(
                    "could not remove the facade server from {}: {error}",
                    file.display()
                ),
            );
        }
    }
}

/// The file's JSON object, an empty one where it does not exist. Devin's files are plain JSON;
/// one that is not stays as it is.
fn read(file: &Path) -> Result<Map<String, Value>, String> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Map::new()),
        Err(error) => return Err(format!("{} could not be read: {error}", file.display())),
    };
    match serde_json::from_str(&text) {
        Ok(Value::Object(config)) => Ok(config),
        _ => Err(format!(
            "{} is not a JSON object Facade can read; Facade leaves it as it is, and the run has no Facade tools",
            file.display()
        )),
    }
}

/// Replaces the file with `config` whole, so that a reader never sees part of it.
fn write(file: &Path, config: &Map<String, Value>) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let staged = file.with_extension("json.facade-tmp");
    let text = format!("{:#}\n", Value::Object(config.clone()));
    fs::write(&staged, text)?;
    fs::rename(&staged, file).inspect_err(|_| {
        let _ = fs::remove_file(&staged);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_folder::TestFolder;
    use serde_json::json;

    fn entry() -> Value {
        json!({ "command": "powershell.exe", "args": ["-EncodedCommand", "Facade's launcher"] })
    }

    #[test]
    fn the_entry_is_written_shared_and_removed_after_the_last_run() {
        let home = TestFolder::new("devin-entry-own");
        let file = home.join("project/.devin/mcp_config.local.json");
        let entries = Entries::default();
        entries.hold("a1", &file, &entry()).unwrap();
        let written: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(written, json!({ "mcpServers": { "facade": entry() } }));
        entries.hold("a2", &file, &entry()).unwrap();
        entries.released("a1");
        assert!(file.is_file(), "a2 still uses it");
        entries.released("a2");
        assert!(!file.exists());
        assert!(!home.join("project/.devin").exists());
        assert!(home.join("project").is_dir());
    }

    #[test]
    fn the_person_s_content_stays_and_their_own_facade_server_is_a_conflict() {
        let home = TestFolder::new("devin-entry-person");
        let file = home.join("project/.devin/mcp_config.local.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let theirs = json!({ "mcpServers": { "db": { "command": "db-mcp" } }, "note": "mine" });
        fs::write(&file, theirs.to_string()).unwrap();
        let entries = Entries::default();
        entries.hold("a1", &file, &entry()).unwrap();
        let written: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(written["mcpServers"]["db"], theirs["mcpServers"]["db"]);
        assert_eq!(written["note"], "mine");
        entries.released("a1");
        let left: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(left, theirs);

        let own = json!({ "mcpServers": { "facade": { "command": "their-server" } } });
        fs::write(&file, own.to_string()).unwrap();
        let why = entries.hold("a2", &file, &entry()).unwrap_err();
        assert!(why.contains("not Facade's"), "{why}");
        fs::write(&file, "{ // a comment\n}").unwrap();
        let why = entries.hold("a3", &file, &entry()).unwrap_err();
        assert!(why.contains("not a JSON object"), "{why}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "{ // a comment\n}");
    }

    #[test]
    fn a_changed_entry_stays_and_a_recovered_run_keeps_its_entry() {
        let home = TestFolder::new("devin-entry-changed");
        let file = home.join("project/.devin/mcp_config.local.json");
        let entries = Entries::default();
        entries.hold("a1", &file, &entry()).unwrap();
        let recovered = Entries::default();
        recovered.recovered("a1", &file, &entry());
        recovered.released("a1");
        assert!(!file.exists(), "the recovered run was its last user");

        entries.released("a1");
        entries.hold("a2", &file, &entry()).unwrap();
        let edited = json!({ "mcpServers": { "facade": { "command": "edited" } } });
        fs::write(&file, edited.to_string()).unwrap();
        entries.released("a2");
        let left: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(left, edited);
    }
}
