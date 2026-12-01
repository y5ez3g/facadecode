//! A project shared entry: Facade Framework's `facade` server in a project MCP file of the CLI's, which
//! the runs in that folder share while any of them runs (Devin's on Windows). The entry holds no
//! run's identity. Rules say what the entry looks like in the file; this keeps the file. The
//! person's own content stays: after the last run that uses the entry, a file unchanged since
//! Facade wrote it gets back what it held before, and a changed one loses only Facade's entry.
//! Only a file or folder that did not exist before Facade's first write goes.

use std::collections::HashMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use facade_base::files::real_path;
use facade_rules::ProjectEntry;

#[derive(Default)]
pub(super) struct Entries {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The file each run's entry is in, by agent, with the entry.
    users: HashMap<String, (PathBuf, ProjectEntry)>,
    /// What Facade's first write changed in each file while runs use it.
    written: HashMap<PathBuf, Written>,
}

struct Written {
    /// The file's bytes just before Facade's latest write; None where it did not exist.
    original: Option<Vec<u8>>,
    /// One of Facade's writes made the file's folder.
    folder_made: bool,
    /// What Facade's latest write left in the file.
    bytes: Vec<u8>,
}

impl Entries {
    /// Has run `id` in `cwd` use `entry`, adding it where its file does not hold it. Returns why
    /// the run cannot have it.
    pub(super) fn hold(&self, id: &str, cwd: &Path, entry: &ProjectEntry) -> Result<(), String> {
        let file = file_of(cwd, entry)?;
        let mut state = self.state.lock().unwrap();
        let (before, text) = added(&file, entry)?;
        if let Some(text) = text {
            let folder_made = file.parent().is_some_and(|folder| !folder.exists());
            write(&file, text.as_bytes())
                .map_err(|error| format!("{} could not be written: {error}", file.display()))?;
            // What the file held just before this write is what it gets back: someone who saved it
            // without the entry while a run used it made that theirs.
            let written = state.written.entry(file.clone()).or_insert(Written {
                original: None,
                folder_made: false,
                bytes: Vec::new(),
            });
            written.original = before;
            written.folder_made |= folder_made;
            written.bytes = text.into_bytes();
        }
        state.users.insert(id.into(), (file, entry.clone()));
        Ok(())
    }

    /// A run `id` in `cwd` that recovery found running uses `entry` where its file holds it.
    pub(super) fn recovered(&self, id: &str, cwd: &Path, entry: &ProjectEntry) {
        let Ok(file) = file_of(cwd, entry) else {
            return;
        };
        // An identical entry is this home's (`ProjectEntry::is_in`), which the run started with.
        if fs::read(&file).is_ok_and(|bytes| entry.is_in(&bytes)) {
            let mut state = self.state.lock().unwrap();
            state.users.insert(id.into(), (file, entry.clone()));
        }
    }

    /// Run `id` is done with its entry. After the last run using it, the file gets back what it
    /// held before Facade's first write where nobody changed it since; otherwise only Facade's
    /// entry comes out. A file and folder go only where Facade made them.
    pub(super) fn released(&self, id: &str) {
        let mut state = self.state.lock().unwrap();
        let Some((file, entry)) = state.users.remove(id) else {
            return;
        };
        if state.users.values().any(|(other, _)| *other == file) {
            return;
        }
        let written = state.written.remove(&file);
        let current = match fs::read(&file) {
            Ok(current) => current,
            // The file is gone, and Facade's entry with it.
            Err(error) if error.kind() == ErrorKind::NotFound => return,
            Err(error) => {
                facade_base::log::write(
                    "daemon",
                    "warn",
                    &format!(
                        "could not read {} to take the facade server out of it: {error}",
                        file.display()
                    ),
                );
                return;
            }
        };
        let done = match written {
            Some(Written {
                original,
                folder_made,
                bytes,
            }) if current == bytes => match original {
                Some(original) => write(&file, &original),
                None => remove(&file, folder_made),
            },
            written => {
                let Some((rest, empty)) = entry.take_out(&current) else {
                    facade_base::log::write(
                        "daemon",
                        "info",
                        &format!(
                            "the facade server in {} was changed since Facade added it. Facade kept it.",
                            file.display()
                        ),
                    );
                    return;
                };
                match written {
                    Some(Written {
                        original: None,
                        folder_made,
                        ..
                    }) if empty => remove(&file, folder_made),
                    _ => write(&file, rest.as_bytes()),
                }
            }
        };
        if let Err(error) = done {
            facade_base::log::write(
                "daemon",
                "warn",
                &format!(
                    "could not take the facade server out of {}: {error}",
                    file.display()
                ),
            );
        }
    }
}

/// The entry's file for runs in `cwd`, under the folder's real path, so that runs naming one
/// folder differently share one entry.
fn file_of(cwd: &Path, entry: &ProjectEntry) -> Result<PathBuf, String> {
    let folder = real_path(cwd).map_err(|error| format!("{}: {error}", cwd.display()))?;
    Ok(folder.join(&entry.file))
}

/// The file's bytes, None where it does not exist, and its text with the entry added, None where
/// it holds the entry already; or why it cannot have the entry, which rules say.
fn added(file: &Path, entry: &ProjectEntry) -> Result<(Option<Vec<u8>>, Option<String>), String> {
    let before = match fs::read(file) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(format!("{} could not be read: {error}", file.display())),
    };
    let text = entry.add(file, before.as_deref())?;
    Ok((before, text))
}

/// Replaces the file with `bytes` whole, so that a reader never sees part of it.
fn write(file: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let staged = file.with_extension("json.facade-tmp");
    fs::write(&staged, bytes)?;
    fs::rename(&staged, file).inspect_err(|_| {
        let _ = fs::remove_file(&staged);
    })
}

/// Removes a file Facade made, and its folder where Facade made that too and nothing else is in it.
fn remove(file: &Path, folder_made: bool) -> io::Result<()> {
    fs::remove_file(file)?;
    if folder_made && let Some(folder) = file.parent() {
        // Another file keeps its folder.
        let _ = fs::remove_dir(folder);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_folder::TestFolder;
    use facade_rules::EntryFormat;
    use serde_json::json;

    /// Each format a project entry takes, with the person's content of that format: what a file
    /// may hold, what it may hold once they changed it beside Facade's entry, a server of their own
    /// named `facade`, and text Facade cannot add to.
    struct Format {
        entry: ProjectEntry,
        held: [&'static str; 3],
        another_server: &'static str,
        their_facade: &'static str,
        unreadable: &'static str,
    }

    fn formats() -> [Format; 2] {
        let server = json!({ "command": "/bin/sh", "args": ["-c", "launcher", "facade-mcp"] });
        [
            Format {
                entry: ProjectEntry::json(".devin/mcp_config.local.json", server.clone()),
                held: ["{}", "{ \"mcpServers\": {} }", "{\"note\":\"mine\"}"],
                another_server: "\"db\"",
                their_facade: r#"{"mcpServers":{"facade":{"command":"their-server"}}}"#,
                unreadable: "{ // a comment\n}",
            },
            Format {
                entry: ProjectEntry::toml(".grok/config.toml", server),
                held: [
                    "",
                    "# mine\n[mcp_servers]\n",
                    "model = \"m\" # no final line break",
                ],
                another_server: "[mcp_servers.db]",
                their_facade: "[mcp_servers.facade]\ncommand = \"their-server\"\n",
                unreadable: "model = ",
            },
        ]
    }

    /// `text` with another server of the person's beside Facade's entry, as they would edit it.
    fn with_another_server(format: &Format, text: &str) -> String {
        match format.entry.format() {
            EntryFormat::Json => {
                let mut config: serde_json::Value = serde_json::from_str(text).unwrap();
                config["mcpServers"]["db"] = json!({ "command": "db-mcp" });
                config.to_string()
            }
            EntryFormat::Toml => format!("{text}\n[mcp_servers.db]\ncommand = \"db-mcp\"\n"),
        }
    }

    fn project(test: &str) -> (TestFolder, PathBuf) {
        let home = TestFolder::new(test);
        let cwd = home.join("project");
        fs::create_dir_all(&cwd).unwrap();
        (home, cwd)
    }

    #[test]
    fn the_entry_is_written_shared_and_removed_with_what_facade_made() {
        for format in formats() {
            let (_home, cwd) = project("entry-own");
            let (entry, file) = (&format.entry, cwd.join(&format.entry.file));
            let entries = Entries::default();
            entries.hold("a1", &cwd, entry).unwrap();
            assert!(entry.is_in(&fs::read(&file).unwrap()));
            entries.hold("a2", &cwd, entry).unwrap();
            entries.released("a1");
            assert!(file.is_file(), "a2 still uses it");
            entries.released("a2");
            assert!(!file.exists(), "{:?}", entry.format());
            assert!(!file.parent().unwrap().exists(), "Facade made the folder");
        }
    }

    /// A file the person saved without Facade's entry while a run used it gets back what they
    /// saved, not what it held before Facade's first write.
    #[test]
    fn a_file_saved_meanwhile_keeps_what_the_person_saved() {
        for format in formats() {
            let (_home, cwd) = project("entry-saved-meanwhile");
            let (entry, file) = (&format.entry, cwd.join(&format.entry.file));
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, format.held[2]).unwrap();
            let entries = Entries::default();
            entries.hold("a1", &cwd, entry).unwrap();
            let saved = format.held[1];
            fs::write(&file, saved).unwrap();
            entries.hold("a2", &cwd, entry).unwrap();
            assert!(entry.is_in(&fs::read(&file).unwrap()));
            entries.released("a1");
            entries.released("a2");
            assert_eq!(
                fs::read_to_string(&file).unwrap(),
                saved,
                "{:?}",
                entry.format()
            );
        }
    }

    #[test]
    fn the_person_s_file_and_folder_stay_as_they_were() {
        for format in formats() {
            let (_home, cwd) = project("entry-person");
            let (entry, file) = (&format.entry, cwd.join(&format.entry.file));
            let folder = file.parent().unwrap();
            fs::create_dir_all(folder).unwrap();
            let entries = Entries::default();
            for theirs in format.held {
                fs::write(&file, theirs).unwrap();
                entries.hold("a1", &cwd, entry).unwrap();
                entries.released("a1");
                assert_eq!(fs::read_to_string(&file).unwrap(), theirs, "the same bytes");
            }
            fs::remove_file(&file).unwrap();
            entries.hold("a1", &cwd, entry).unwrap();
            entries.released("a1");
            assert!(!file.exists());
            assert!(folder.is_dir(), "the person's empty folder stays");

            // A file the person changed meanwhile loses only Facade's entry.
            fs::write(&file, format.held[2]).unwrap();
            entries.hold("a1", &cwd, entry).unwrap();
            let changed = with_another_server(&format, &fs::read_to_string(&file).unwrap());
            fs::write(&file, &changed).unwrap();
            entries.released("a1");
            let left = fs::read_to_string(&file).unwrap();
            assert!(!entry.is_in(left.as_bytes()), "{left}");
            assert!(left.contains(format.another_server), "{left}");

            // An entry the person changed stays.
            fs::remove_file(&file).unwrap();
            entries.hold("a1", &cwd, entry).unwrap();
            let edited = fs::read_to_string(&file)
                .unwrap()
                .replace("launcher", "edited");
            fs::write(&file, &edited).unwrap();
            entries.released("a1");
            assert_eq!(fs::read_to_string(&file).unwrap(), edited);
        }
    }

    #[test]
    fn a_file_facade_cannot_read_or_a_server_of_the_person_s_keeps_the_entry_out() {
        for format in formats() {
            let (_home, cwd) = project("entry-conflict");
            let (entry, file) = (&format.entry, cwd.join(&format.entry.file));
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            let entries = Entries::default();
            for theirs in [format.their_facade, format.unreadable] {
                fs::write(&file, theirs).unwrap();
                let why = entries.hold("a1", &cwd, entry).unwrap_err();
                assert!(why.contains("the run has no Facade tools"), "{why}");
                assert_eq!(fs::read_to_string(&file).unwrap(), theirs);
            }
            entries.released("a1");
            assert!(file.is_file(), "a refused run uses nothing");
        }
    }

    #[test]
    fn runs_naming_one_folder_differently_share_one_entry() {
        for format in formats() {
            let (home, cwd) = project("entry-spelling");
            let entry = &format.entry;
            let file = cwd.join(&entry.file);
            let other = home.join("other spelling");
            #[cfg(unix)]
            std::os::unix::fs::symlink(&cwd, &other).unwrap();
            #[cfg(windows)]
            std::os::windows::fs::symlink_dir(&cwd, &other).unwrap();
            let entries = Entries::default();
            entries.hold("a1", &cwd, entry).unwrap();
            entries.hold("a2", &other, entry).unwrap();
            entries.released("a1");
            assert!(file.is_file(), "a2 uses the same entry");
            entries.released("a2");
            assert!(!file.exists());

            // A run that recovery finds running keeps the entry until it ends. What the file held
            // before is not known after the restart, so only Facade's entry comes out.
            entries.hold("a3", &cwd, entry).unwrap();
            let recovered = Entries::default();
            recovered.recovered("a3", &other, entry);
            recovered.released("a3");
            assert!(!entry.is_in(&fs::read(&file).unwrap()));
        }
    }
}
