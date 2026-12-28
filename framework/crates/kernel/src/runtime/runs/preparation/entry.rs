//! Project entries: Facade Framework's `facade` server and native session hook files, which the
//! runs in that folder share while any of them runs. An entry holds no run's identity. The
//! kernel says what the entry looks like in the file; this keeps the file. The person's own content stays:
//! after the last run that uses the entry, a file unchanged since Facade wrote it gets back what it
//! held before, and a changed one loses only Facade's entry. Only a file or folder that did not
//! exist before Facade's first write goes. A record of each write in the Facade home lets a daemon
//! that starts again, or a newer build that takes over, do the same.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use facade_base::base64;
use facade_base::files::{create_private_folder_all, private_options, real_path};
use facade_kernel::interface::project::{EntryFormat, ProjectEntry};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(super) struct Entries {
    state: Mutex<State>,
    /// The records of Facade's writes: `framework/project-entries/` in the home.
    records: PathBuf,
    /// Failed retries waiting for the local Shell to show how to restore the file.
    warnings: Mutex<BTreeMap<PathBuf, String>>,
}

#[derive(Default)]
struct State {
    /// Every file a run holds, by agent. One run can share both MCP and session hook entries.
    users: HashMap<String, BTreeMap<PathBuf, ProjectEntry>>,
    /// What Facade's latest write changed in each file while runs use it.
    written: HashMap<PathBuf, Written>,
}

/// What Facade's latest write of an entry changed in its file: the record kept in the home.
#[derive(Clone, Deserialize, Serialize)]
struct Written {
    /// The record's format, `RECORD_VERSION`.
    version: u32,
    /// The file, under its folder's real path.
    file: PathBuf,
    /// The file's bytes just before Facade's latest write, in base64; None where it did not exist.
    original: Option<String>,
    /// Whether Facade made the parent, retained for builds that only tracked one level.
    folder_made: bool,
    /// STORE-16: how many consecutive parent folders Facade made, starting at the file.
    #[serde(default)]
    folder_levels_made: usize,
    /// SEC-42: a whole JSON file is recognized by its value, including after recovery.
    #[serde(default)]
    whole_json: bool,
    /// What Facade's latest write left in the file, in base64.
    written: String,
}

const RECORD_VERSION: u32 = 1;

impl Written {
    fn folders(&self) -> usize {
        self.folder_levels_made.max(usize::from(self.folder_made))
    }

    /// The file holds what Facade's latest write left in it.
    fn left(&self, current: &[u8]) -> bool {
        let Ok(written) = base64::decode(&self.written) else {
            return false;
        };
        if !self.whole_json {
            return written == current;
        }
        // The recorded path can use different casing than an existing directory. A link at any
        // level could redirect cleanup away from the original project.
        if self.file.ancestors().any(|path| {
            fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink())
        }) {
            return false;
        }
        serde_json::from_slice::<serde_json::Value>(&written).is_ok_and(|written| {
            serde_json::from_slice::<serde_json::Value>(current)
                .is_ok_and(|current| current == written)
        })
    }
}

impl Entries {
    pub(super) fn new(records: PathBuf) -> Entries {
        Entries {
            state: Mutex::default(),
            records,
            warnings: Mutex::default(),
        }
    }

    pub(super) fn warnings(&self) -> Vec<String> {
        self.warnings.lock().unwrap().values().cloned().collect()
    }

    /// Has run `id` in `cwd` use `entry`, adding it where its file does not hold it. Returns why
    /// the run cannot have it.
    pub(super) fn hold(&self, id: &str, cwd: &Path, entry: &ProjectEntry) -> Result<(), String> {
        let file = file_of(cwd, entry)?;
        let mut state = self.state.lock().unwrap();
        entry.check_links(&file)?;
        // STORE-16. Reuse an entry left by a failed cleanup and retry cleanup when the last run
        // ends. Otherwise, finish cleanup before a new write can replace the backup.
        if !state.written.contains_key(&file)
            && let Some(written) = self.read_record(&file)
            && !state
                .users
                .values()
                .any(|entries| entries.contains_key(&file))
        {
            if fs::read(&file).is_ok_and(|current| entry.is_in(&current)) {
                state.written.insert(file.clone(), written);
            } else {
                self.restore_unused(&written, Some(entry))
                    .map_err(|error| format!("{} could not be written: {error}", file.display()))?;
            }
        }
        let (before, text) = added(&file, entry)?;
        if let Some(text) = text {
            let earlier = state.written.get(&file).cloned();
            let folders = file
                .ancestors()
                .skip(1)
                .take(entry.file.components().count().saturating_sub(1))
                .take_while(|folder| !folder.exists())
                .count()
                .max(earlier.as_ref().map_or(0, Written::folders));
            // What the file held just before this write is what it gets back: someone who saved it
            // without the entry while a run used it made that theirs.
            let written = Written {
                version: RECORD_VERSION,
                file: file.clone(),
                original: before.as_deref().map(base64::encode),
                folder_made: folders > 0,
                folder_levels_made: folders,
                whole_json: entry.format() == EntryFormat::Whole,
                written: base64::encode(text.as_bytes()),
            };
            // The record comes first: a daemon that ends between the two finds a record whose
            // bytes the file does not hold, and leaves the file alone.
            self.keep_record(&written)
                .map_err(|error| format!("{} could not be recorded: {error}", file.display()))?;
            if let Err(error) = write(&file, text.as_bytes()) {
                match &earlier {
                    Some(earlier) => drop(self.keep_record(earlier)),
                    None => self.drop_record(&file),
                }
                return Err(format!("{} could not be written: {error}", file.display()));
            }
            state.written.insert(file.clone(), written);
        }
        state
            .users
            .entry(id.into())
            .or_default()
            .insert(file, entry.clone());
        Ok(())
    }

    /// A run `id` in `cwd` that recovery found running uses `entry` where its file holds it: this
    /// build's entry, or what the record says Facade's latest write left there.
    pub(super) fn recovered(&self, id: &str, cwd: &Path, entry: &ProjectEntry) {
        let Ok(file) = file_of(cwd, entry) else {
            return;
        };
        if entry.check_links(&file).is_err() {
            return;
        }
        let Ok(current) = fs::read(&file) else {
            return;
        };
        let mut state = self.state.lock().unwrap();
        let written = state
            .written
            .get(&file)
            .cloned()
            .or_else(|| self.read_record(&file));
        // An entry of this home's values is this home's, however the file lays it out
        // (`ProjectEntry::is_in`), which the run started with.
        if entry.is_in(&current) || written.as_ref().is_some_and(|it| it.left(&current)) {
            if let Some(written) = written {
                state.written.insert(file.clone(), written);
            }
            state
                .users
                .entry(id.into())
                .or_default()
                .insert(file, entry.clone());
        }
    }

    /// STORE-16. After recovery, clean up recorded files that no active run uses. The last run may
    /// have ended while the daemon was down, or cleanup may have failed. Call `known` only if such
    /// files exist. It supplies the entries this build can identify in changed files. Keep
    /// unreadable records and records for files whose cleanup fails.
    pub(super) fn unused(&self, known: impl FnOnce() -> Vec<ProjectEntry>) {
        let state = self.state.lock().unwrap();
        let Ok(records) = fs::read_dir(&self.records) else {
            return;
        };
        let mut unused = Vec::new();
        for record in records.flatten() {
            let path = record.path();
            if path.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            let Some(written) = read_record_file(&path) else {
                continue;
            };
            let file = &written.file;
            if path != self.record_path(file)
                || state
                    .users
                    .values()
                    .any(|entries| entries.contains_key(file))
            {
                continue;
            }
            unused.push(written);
        }
        if unused.is_empty() {
            return;
        }
        let known = known();
        unused.sort_by_key(|written| std::cmp::Reverse(written.file.components().count()));
        for written in unused {
            let entry = known
                .iter()
                .find(|entry| written.file.ends_with(&entry.file));
            let _ = self.restore_unused(&written, entry);
        }
    }

    /// Cleans up a recorded file that no active run uses. `entry` is `None` if this build has no
    /// matching project entry.
    fn restore_unused(&self, written: &Written, entry: Option<&ProjectEntry>) -> io::Result<()> {
        let file = &written.file;
        let done = match fs::read(file) {
            Ok(current) => {
                let done = take_back(file, &current, Some(written), entry);
                // Restoring the original would overwrite later edits. Do not suggest it for a
                // changed file.
                if let Err(error) = &done
                    && written.left(&current)
                {
                    self.warn_failed_restore(written, error);
                }
                done
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => {
                log_unread(file, &error);
                self.warn_failed_restore(written, &error);
                return Err(error);
            }
        };
        self.finish_cleanup(file, done)
    }

    /// Run `id` is done with its entry. After the last run using it, the file gets back what it
    /// held before Facade's latest write where nobody changed it since; otherwise only Facade's
    /// entry comes out. Only files and folders Facade made are removed. A failed restore keeps
    /// the record (STORE-16).
    pub(super) fn released(&self, id: &str) {
        let mut state = self.state.lock().unwrap();
        let Some(entries) = state.users.remove(id) else {
            return;
        };
        // Child files go first, so their empty folders do not block a sibling's parent cleanup.
        let mut entries: Vec<_> = entries.into_iter().collect();
        entries.sort_by_key(|(file, _)| std::cmp::Reverse(file.components().count()));
        for (file, entry) in entries {
            if !state
                .users
                .values()
                .any(|entries| entries.contains_key(&file))
            {
                self.release_file(&mut state, file, entry);
            }
        }
    }

    fn release_file(&self, state: &mut State, file: PathBuf, entry: ProjectEntry) {
        let written = state.written.remove(&file);
        let current = match fs::read(&file) {
            Ok(current) => current,
            // The file is gone, and Facade's entry with it.
            Err(error) if error.kind() == ErrorKind::NotFound => {
                self.drop_record(&file);
                return;
            }
            Err(error) => {
                log_unread(&file, &error);
                return;
            }
        };
        let done = take_back(&file, &current, written.as_ref(), Some(&entry));
        let _ = self.finish_cleanup(&file, done);
    }

    fn finish_cleanup(&self, file: &Path, done: io::Result<()>) -> io::Result<()> {
        match &done {
            Ok(()) => self.drop_record(file),
            Err(error) => log_failure(file, error),
        }
        done
    }

    fn record_path(&self, file: &Path) -> PathBuf {
        let key = Sha256::digest(file.as_os_str().as_encoded_bytes());
        self.records.join(format!("{key:x}.json"))
    }

    fn read_record(&self, file: &Path) -> Option<Written> {
        read_record_file(&self.record_path(file)).filter(|written| written.file == file)
    }

    /// STORE-16. The recovery copy contains the original bytes the person can copy back.
    fn warn_failed_restore(&self, written: &Written, error: &io::Error) {
        let Some(original) = written.original.as_deref() else {
            return;
        };
        let file = &written.file;
        let backup = self.record_path(file).with_extension("original");
        let copied = base64::decode(original)
            .map_err(io::Error::other)
            .and_then(|bytes| {
                if fs::read(&backup).is_ok_and(|saved| saved == bytes) {
                    Ok(())
                } else {
                    keep_private(&backup, &bytes)
                }
            });
        if let Err(error) = copied {
            facade_base::log::write(
                "daemon",
                "warn",
                &format!("{} could not be recorded: {error}", backup.display()),
            );
            return;
        }
        let warning = format!(
            "Could not restore the project configuration at {}: {error}. The original is saved at \
             {}. Please copy it back to restore the configuration.",
            file.display(),
            backup.display(),
        );
        self.warnings.lock().unwrap().insert(file.clone(), warning);
    }

    fn keep_record(&self, written: &Written) -> io::Result<()> {
        create_private_folder_all(&self.records)?;
        let path = self.record_path(&written.file);
        keep_private(
            &path,
            &serde_json::to_vec(written).map_err(io::Error::other)?,
        )
    }

    fn drop_record(&self, file: &Path) {
        self.warnings.lock().unwrap().remove(file);
        let record = self.record_path(file);
        match fs::remove_file(record.with_extension("original")) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            // Keep the record so startup can retry removing a recovery copy still in use.
            Err(_) => return,
        }
        let _ = fs::remove_file(record);
    }
}

/// Publishes a complete record or copy, readable by its user alone.
fn keep_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let staged = path.with_added_extension("facade-tmp");
    let _ = fs::remove_file(&staged);
    let saved = private_options()
        .write(true)
        .create_new(true)
        .open(&staged)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&staged, path)
        });
    if saved.is_err() {
        let _ = fs::remove_file(&staged);
    }
    saved
}

/// A record this build can use: of its format and naming an absolute file.
fn read_record_file(path: &Path) -> Option<Written> {
    let written: Written = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (written.version == RECORD_VERSION && written.file.is_absolute()).then_some(written)
}

/// START-39. Cleans up `file` after its last use. If `current` matches the write recorded in
/// `written`, restore the previous state. Otherwise, take out only an unchanged `entry` from a
/// merge-format file. Preserve edited entries and edited whole files.
fn take_back(
    file: &Path,
    current: &[u8],
    written: Option<&Written>,
    entry: Option<&ProjectEntry>,
) -> io::Result<()> {
    if let Some(written) = written
        && written.left(current)
    {
        return restore(written);
    }
    // Any whole file left here belongs to the person. This includes a matching file that already
    // existed before the first run and has no write record.
    let whole = entry.is_some_and(|entry| entry.format() == EntryFormat::Whole);
    let rest = entry
        .filter(|_| !whole)
        .and_then(|entry| entry.take_out(current));
    match (rest, written) {
        (Some((_, true)), Some(written)) if written.original.is_none() => {
            remove(file, written.folders())
        }
        (Some((rest, _)), _) => write(file, rest.as_bytes()),
        (None, None) if whole => Ok(()),
        (None, _) => {
            log_kept(file);
            Ok(())
        }
    }
}

/// Puts back what the file held before Facade's latest write: its bytes, or no file, and no
/// folder where Facade made it.
fn restore(written: &Written) -> io::Result<()> {
    match &written.original {
        Some(original) => write(
            &written.file,
            &base64::decode(original).map_err(io::Error::other)?,
        ),
        None => remove(&written.file, written.folders()),
    }
}

fn log_kept(file: &Path) {
    facade_base::log::write(
        "daemon",
        "info",
        &format!(
            "the facade server in {} was changed since Facade added it. Facade kept it.",
            file.display()
        ),
    );
}

fn log_unread(file: &Path, error: &io::Error) {
    facade_base::log::write(
        "daemon",
        "warn",
        &format!(
            "could not read {} to take the facade server out of it: {error}",
            file.display()
        ),
    );
}

fn log_failure(file: &Path, error: &io::Error) {
    facade_base::log::write(
        "daemon",
        "warn",
        &format!(
            "could not take the facade server out of {}: {error}",
            file.display()
        ),
    );
}

/// The entry's file for runs in `cwd`, under the folder's real path, so that runs naming one
/// folder differently share one entry.
fn file_of(cwd: &Path, entry: &ProjectEntry) -> Result<PathBuf, String> {
    let folder = real_path(cwd).map_err(|error| format!("{}: {error}", cwd.display()))?;
    Ok(folder.join(&entry.file))
}

/// The file's bytes, None where it does not exist, and its text with the entry added, None where
/// it holds the entry already; or why it cannot have the entry. The kernel says why for its content.
fn added(file: &Path, entry: &ProjectEntry) -> Result<(Option<Vec<u8>>, Option<String>), String> {
    let before = match fs::read(file) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(format!("Could not read {}: {error}", file.display())),
    };
    let text = entry.add(file, before.as_deref())?;
    Ok((before, text))
}

/// Replaces the file with `bytes` whole, so that a reader never sees part of it. On Unix the file
/// keeps its mode from the first byte: one only its owner may read stays so.
fn write(file: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(".facade-tmp");
    let staged = file.with_file_name(name);
    let _ = fs::remove_file(&staged);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    let mode = match fs::metadata(file) {
        Ok(metadata) => Some(std::os::unix::fs::PermissionsExt::mode(
            &metadata.permissions(),
        )),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    #[cfg(unix)]
    if let Some(mode) = mode {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, mode & 0o777);
    }
    let replaced = options.open(&staged).and_then(|mut staged_file| {
        staged_file.write_all(bytes)?;
        // The mask of new files' modes must not narrow the file's own.
        #[cfg(unix)]
        if let Some(mode) = mode {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&staged, fs::Permissions::from_mode(mode & 0o7777))?;
        }
        fs::rename(&staged, file)
    });
    if replaced.is_err() {
        let _ = fs::remove_file(&staged);
    }
    replaced
}

/// Removes a file Facade made and its empty parent folders that Facade made.
fn remove(file: &Path, folders: usize) -> io::Result<()> {
    fs::remove_file(file)?;
    for folder in file.ancestors().skip(1).take(folders) {
        // Another file keeps its folder.
        if fs::remove_dir(folder).is_err() {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use facade_base::test_support::TestFolder;
    use facade_kernel::interface::hooks::HookHost;
    use facade_kernel::interface::project::{EntryFormat, recover};
    use serde_json::json;

    /// Where Grok Build's project file holds the shared server.
    const GROK_TABLE: &[&str] = &["mcp_servers", "facade"];

    fn known(cli: &str) -> &'static facade_kernel::interface::catalog::Cli {
        crate::runtime::catalog::cli_if_valid(Some(cli)).unwrap()
    }

    /// The entry that gives the runs of `cli` in one project the tools.
    fn shared_entry(cli: &str) -> ProjectEntry {
        let host = HookHost {
            facade: "facade",
            home: Some("/home/.facade"),
        };
        let recovered = recover(known(cli), None, "facade-mcp", host);
        recovered.entries.tools.unwrap()
    }

    fn paired_entries() -> [ProjectEntry; 2] {
        [
            ProjectEntry::toml(
                ".grok/config.toml",
                GROK_TABLE,
                json!({ "command": "facade-mcp" }),
            ),
            ProjectEntry::profile(
                ".grok/hooks/facade.json",
                json!({ "hooks": { "SessionStart": [] } }),
                "is another profile",
                "Added the profile.",
            ),
        ]
    }

    /// LIFE-48, STORE-16: one run holds both files, and recovery preserves both until the last user.
    #[test]
    fn multiple_entries_stay_for_concurrent_runs_and_restore_after_recovery() {
        let (_home, cwd) = project("entry-multiple");
        let entries = Entries::new(records(&cwd));
        let pair = paired_entries();
        for id in ["a1", "a2"] {
            for entry in &pair {
                entries.hold(id, &cwd, entry).unwrap();
            }
        }
        entries.released("a1");
        for entry in &pair {
            assert!(cwd.join(&entry.file).is_file());
        }
        let restarted = Entries::new(records(&cwd));
        for entry in &pair {
            restarted.recovered("a2", &cwd, entry);
        }
        restarted.unused(|| unreachable!("a2 uses every file, so no driver is asked"));
        for entry in &pair {
            assert!(cwd.join(&entry.file).is_file());
        }
        restarted.released("a2");
        assert!(!cwd.join(".grok").exists());
        assert_eq!(fs::read_dir(records(&cwd)).unwrap().count(), 0);
    }

    /// Version 1 records still restore each file, including the earlier one-level encoding.
    #[test]
    fn multiple_unused_entries_restore_with_existing_recovery_records() {
        let (_home, cwd) = project("entry-multiple-unused");
        let entries = Entries::new(records(&cwd));
        let pair = paired_entries();
        for entry in &pair {
            entries.hold("a1", &cwd, entry).unwrap();
        }
        let record = entries.record_path(&file_of(&cwd, &pair[0]).unwrap());
        let mut old: serde_json::Value =
            serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
        assert_eq!(old["version"], 1);
        old.as_object_mut().unwrap().remove("folder_levels_made");
        old.as_object_mut().unwrap().remove("whole_json");
        fs::write(record, old.to_string()).unwrap();
        Entries::new(records(&cwd)).unused(|| pair.to_vec());
        assert!(!cwd.join(".grok").exists());
        assert_eq!(fs::read_dir(records(&cwd)).unwrap().count(), 0);
    }

    /// A refused second file never loses the first hold, and a user edit survives the last release.
    #[test]
    fn a_hook_conflict_and_user_edit_preserve_the_independent_mcp_entry() {
        let (_home, cwd) = project("entry-multiple-conflict");
        let entries = Entries::new(records(&cwd));
        let [mcp, hook] = paired_entries();
        let hook_file = cwd.join(&hook.file);
        fs::create_dir_all(hook_file.parent().unwrap()).unwrap();
        let theirs = r#"{"hooks":{"UserPromptSubmit":[]}}"#;
        fs::write(&hook_file, theirs).unwrap();
        entries.hold("a1", &cwd, &mcp).unwrap();
        assert!(entries.hold("a1", &cwd, &hook).is_err());
        assert!(cwd.join(&mcp.file).is_file());
        entries.released("a1");
        assert!(!cwd.join(&mcp.file).exists());
        assert_eq!(fs::read_to_string(&hook_file).unwrap(), theirs);

        fs::remove_file(&hook_file).unwrap();
        entries.hold("a2", &cwd, &mcp).unwrap();
        entries.hold("a2", &cwd, &hook).unwrap();
        fs::write(&hook_file, theirs).unwrap();
        entries.released("a2");
        assert!(!cwd.join(&mcp.file).exists());
        assert_eq!(fs::read_to_string(&hook_file).unwrap(), theirs);
        assert_eq!(fs::read_dir(records(&cwd)).unwrap().count(), 0);
    }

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
                entry: ProjectEntry::toml(".grok/config.toml", GROK_TABLE, server),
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
            EntryFormat::Whole => unreachable!("these fixtures merge the person's content"),
        }
    }

    fn project(test: &str) -> (TestFolder, PathBuf) {
        let home = TestFolder::new(test);
        let cwd = home.join("project");
        fs::create_dir_all(&cwd).unwrap();
        (home, cwd)
    }

    /// The records' folder in the home of the project `cwd`.
    fn records(cwd: &Path) -> PathBuf {
        cwd.with_file_name("project-entries")
    }

    #[test]
    fn the_entry_is_written_shared_and_removed_with_what_facade_made() {
        for format in formats() {
            let (_home, cwd) = project("entry-own");
            let (entry, file) = (&format.entry, cwd.join(&format.entry.file));
            let entries = Entries::new(records(&cwd));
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

    /// START-39, SEC-42, STORE-16: both Kiro runs hold the same whole file. After recovery a
    /// reformat still counts as that file, and only the parent folders Facade made go with it.
    #[test]
    fn a_kiro_entry_is_shared_and_retires_after_its_last_run() {
        for existing in [None, Some(".kiro"), Some(".KIRO")] {
            let (_home, cwd) = project("entry-kiro");
            let kiro = cwd.join(".kiro");
            let existing = existing.map(|name| cwd.join(name));
            if let Some(folder) = &existing {
                fs::create_dir(folder).unwrap();
            }
            let keep_kiro = kiro.is_dir();
            let entry = shared_entry("kiro-cli");
            let file = cwd.join(&entry.file);
            let entries = Entries::new(records(&cwd));
            entries.hold("a1", &cwd, &entry).unwrap();
            let contents: serde_json::Value =
                serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            let reformatted = contents.to_string();
            fs::write(&file, &reformatted).unwrap();
            entries.hold("a2", &cwd, &entry).unwrap();
            assert_eq!(fs::read_to_string(&file).unwrap(), reformatted);

            drop(entries);
            let entries = Entries::new(records(&cwd));
            entries.recovered("a1", &cwd, &entry);
            entries.recovered("a2", &cwd, &entry);
            entries.unused(|| vec![entry.clone()]);
            entries.released("a1");
            assert_eq!(fs::read_to_string(&file).unwrap(), reformatted);
            entries.released("a2");
            assert!(!file.exists());
            assert!(!file.parent().unwrap().exists());
            assert_eq!(kiro.is_dir(), keep_kiro);
            assert!(existing.is_none_or(|folder| folder.is_dir()));
        }
    }

    /// SEC-42: a whole file Facade found in place or that the person changed stays as it is.
    #[test]
    fn a_kiro_entry_is_removed_only_when_facade_wrote_its_value() {
        let (_home, cwd) = project("entry-kiro-owned");
        let entry = shared_entry("kiro-cli");
        let file = cwd.join(&entry.file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let own = file.with_file_name("own.json");
        let theirs = "{ \"name\": \"own\" }\n";
        fs::write(&own, theirs).unwrap();
        let same = entry.add(&file, None).unwrap().unwrap();
        fs::write(&file, &same).unwrap();
        let entries = Entries::new(records(&cwd));
        entries.hold("a1", &cwd, &entry).unwrap();
        entries.released("a1");
        assert_eq!(fs::read_to_string(&file).unwrap(), same);

        fs::remove_file(&file).unwrap();
        entries.hold("a1", &cwd, &entry).unwrap();
        let edited = same.replace("\"description\": \"Facade\"", "\"description\": \"Mine\"");
        assert!(!entry.is_in(edited.as_bytes()));
        fs::write(&file, &edited).unwrap();
        entries.released("a1");
        assert_eq!(fs::read_to_string(&file).unwrap(), edited);
        assert_eq!(fs::read_to_string(&own).unwrap(), theirs);

        // The daemon also preserves the edited file after a crash (STORE-16).
        fs::remove_file(&file).unwrap();
        entries.hold("a1", &cwd, &entry).unwrap();
        fs::write(&file, &edited).unwrap();
        Entries::new(records(&cwd)).unused(|| vec![entry]);
        assert_eq!(fs::read_to_string(&file).unwrap(), edited);
        assert_eq!(fs::read_dir(records(&cwd)).unwrap().count(), 0);
    }

    /// STORE-16: the older record's single folder flag still restores its file and folder.
    #[test]
    fn a_project_entry_record_with_only_the_old_folder_flag_still_restores() {
        let (_home, cwd) = project("entry-old-record");
        let entry = shared_entry("devin");
        let file = file_of(&cwd, &entry).unwrap();
        let entries = Entries::new(records(&cwd));
        entries.hold("a1", &cwd, &entry).unwrap();
        let path = entries.record_path(&file);
        let mut record: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        record.as_object_mut().unwrap().remove("folder_levels_made");
        record.as_object_mut().unwrap().remove("whole_json");
        fs::write(path, serde_json::to_vec(&record).unwrap()).unwrap();
        drop(entries);
        Entries::new(records(&cwd)).unused(|| vec![entry]);
        assert!(!file.parent().unwrap().exists());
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
            let entries = Entries::new(records(&cwd));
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

    /// SEC-42, STORE-16. In the home folder, Grok Build rewrites `~/.grok/config.toml` when it
    /// saves settings. Later runs share Facade's table, and a restarted daemon still tracks its
    /// users. Even after a computer restart, cleanup takes out only that table and preserves the
    /// saved settings.
    #[test]
    fn a_toml_file_the_cli_saved_again_loses_only_facade_s_table() {
        let (_home, cwd) = project("entry-saved-by-cli");
        let server = json!({
            "command": "/bin/sh",
            "args": ["-c", "token=$FACADE_RUN_TOKEN\nexec \"$1\"", "facade-mcp"],
            "env": { "FACADE_RUN_TOKEN": "${FACADE_RUN_TOKEN}", "FACADE_HOME": "${FACADE_HOME}" },
        });
        let entry = ProjectEntry::toml(".grok/config.toml", GROK_TABLE, server);
        let file = cwd.join(&entry.file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "[cli]\nchannel = \"unified\"\n").unwrap();
        let settings = "[cli]\nchannel = \"unified\"\n\n[ui]\npermission_mode = \"ask\"\n";
        let saved_by_cli = format!(
            "{settings}\n[mcp_servers.facade]\ncommand = \"/bin/sh\"\nargs = [\n    \"-c\",\n    \
             \"\"\"\ntoken=$FACADE_RUN_TOKEN\nexec \"$1\"\"\"\",\n    \"facade-mcp\",\n]\n\n\
             [mcp_servers.facade.env]\nFACADE_RUN_TOKEN = \"${{FACADE_RUN_TOKEN}}\"\n\
             FACADE_HOME = \"${{FACADE_HOME}}\"\n"
        );
        let entries = Entries::new(records(&cwd));
        entries.hold("a1", &cwd, &entry).unwrap();
        fs::write(&file, &saved_by_cli).unwrap();
        entries.hold("a2", &cwd, &entry).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), saved_by_cli, "shared");
        entries.released("a1");
        entries.released("a2");
        assert_eq!(fs::read_to_string(&file).unwrap(), settings);

        entries.hold("a3", &cwd, &entry).unwrap();
        fs::write(&file, &saved_by_cli).unwrap();
        let recovered = Entries::new(records(&cwd));
        recovered.recovered("a3", &cwd, &entry);
        recovered.released("a3");
        assert_eq!(fs::read_to_string(&file).unwrap(), settings);

        recovered.hold("a4", &cwd, &entry).unwrap();
        fs::write(&file, &saved_by_cli).unwrap();
        Entries::new(records(&cwd)).unused(|| vec![entry]);
        assert_eq!(fs::read_to_string(&file).unwrap(), settings);
        assert_eq!(fs::read_dir(records(&cwd)).unwrap().count(), 0);
    }

    #[test]
    fn the_person_s_file_and_folder_stay_as_they_were() {
        for format in formats() {
            let (_home, cwd) = project("entry-person");
            let (entry, file) = (&format.entry, cwd.join(&format.entry.file));
            let folder = file.parent().unwrap();
            fs::create_dir_all(folder).unwrap();
            let entries = Entries::new(records(&cwd));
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
            let entries = Entries::new(records(&cwd));
            for theirs in [format.their_facade, format.unreadable] {
                fs::write(&file, theirs).unwrap();
                let why = entries.hold("a1", &cwd, entry).unwrap_err();
                assert!(
                    why.contains("Facade Framework tools are unavailable for this run"),
                    "{why}"
                );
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
            let entries = Entries::new(records(&cwd));
            entries.hold("a1", &cwd, entry).unwrap();
            entries.hold("a2", &other, entry).unwrap();
            entries.released("a1");
            assert!(file.is_file(), "a2 uses the same entry");
            entries.released("a2");
            assert!(!file.exists());

            // A run that recovery finds running keeps the entry until it ends, and the record of
            // Facade's write puts back what was there: no file and no folder.
            entries.hold("a3", &cwd, entry).unwrap();
            let recovered = Entries::new(records(&cwd));
            recovered.recovered("a3", &other, entry);
            recovered.released("a3");
            assert!(!file.parent().unwrap().exists(), "{:?}", entry.format());
        }
    }

    /// A daemon that starts again, after a restart or an upgrade, puts back exactly what the file
    /// held after the last run, from the record of Facade's write; the record goes.
    #[test]
    fn a_daemon_that_starts_again_puts_back_exactly_what_the_file_held() {
        for format in formats() {
            let (_home, cwd) = project("entry-restart");
            let (entry, file) = (&format.entry, cwd.join(&format.entry.file));
            let folder = file.parent().unwrap();
            fs::create_dir_all(folder).unwrap();
            for theirs in format.held {
                fs::write(&file, theirs).unwrap();
                Entries::new(records(&cwd)).hold("a1", &cwd, entry).unwrap();
                let restarted = Entries::new(records(&cwd));
                restarted.recovered("a1", &cwd, entry);
                restarted.released("a1");
                assert_eq!(fs::read_to_string(&file).unwrap(), theirs, "the same bytes");
            }
            fs::remove_file(&file).unwrap();
            fs::remove_dir(folder).unwrap();
            Entries::new(records(&cwd)).hold("a1", &cwd, entry).unwrap();
            let restarted = Entries::new(records(&cwd));
            restarted.recovered("a1", &cwd, entry);
            restarted.released("a1");
            assert!(
                !folder.exists(),
                "{:?}: Facade made the file and folder",
                entry.format()
            );
            assert_eq!(fs::read_dir(records(&cwd)).unwrap().count(), 0);
        }
    }

    /// START-39, STORE-16. If the person saves a file without the shared entry while a run is using
    /// it, the daemon leaves the file as saved and continues recovering the other runs.
    #[test]
    fn recovery_goes_on_past_a_file_saved_without_the_entry() {
        for format in formats() {
            for theirs in format.held {
                let (_home, cwd) = project("entry-lost");
                let (entry, file) = (&format.entry, cwd.join(&format.entry.file));
                let next = cwd.join("next");
                fs::create_dir(&next).unwrap();
                let entries = Entries::new(records(&cwd));
                entries.hold("a1", &cwd, entry).unwrap();
                entries.hold("a2", &next, entry).unwrap();
                fs::write(&file, theirs).unwrap();
                let restarted = Entries::new(records(&cwd));
                restarted.recovered("a1", &cwd, entry);
                restarted.recovered("a2", &next, entry);
                restarted.unused(|| vec![entry.clone()]);
                assert!(next.join(&entry.file).is_file(), "a2 still uses its own");
                restarted.released("a1");
                restarted.released("a2");
                assert_eq!(fs::read_to_string(&file).unwrap(), theirs);
                assert_eq!(fs::read_dir(&next).unwrap().count(), 0);
                assert_eq!(fs::read_dir(records(&cwd)).unwrap().count(), 0);
            }
        }
    }

    /// START-39, STORE-16. If the last run ends while the daemon is down, the next daemon restores
    /// an unchanged file, takes out only Facade's entry from a changed file and deletes both
    /// records.
    #[test]
    fn a_file_whose_runs_ended_while_no_daemon_ran_is_put_back_as_the_daemon_starts() {
        for format in formats() {
            let (_home, cwd) = project("entry-unused");
            let (entry, file) = (&format.entry, cwd.join(&format.entry.file));
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, format.held[2]).unwrap();
            Entries::new(records(&cwd)).hold("a1", &cwd, entry).unwrap();
            Entries::new(records(&cwd)).unused(|| vec![entry.clone()]);
            assert_eq!(fs::read_to_string(&file).unwrap(), format.held[2]);

            Entries::new(records(&cwd)).hold("a1", &cwd, entry).unwrap();
            let changed = with_another_server(&format, &fs::read_to_string(&file).unwrap());
            fs::write(&file, &changed).unwrap();
            Entries::new(records(&cwd)).unused(|| vec![entry.clone()]);
            let left = fs::read_to_string(&file).unwrap();
            assert!(!entry.is_in(left.as_bytes()), "{left}");
            assert!(left.contains(format.another_server), "{left}");
            assert_eq!(fs::read_dir(records(&cwd)).unwrap().count(), 0);
        }
    }

    /// Reformats `text` without changing its values.
    fn laid_out_again(format: &Format, text: &str) -> String {
        match format.entry.format() {
            EntryFormat::Json => text.parse::<serde_json::Value>().unwrap().to_string(),
            EntryFormat::Toml => text.parse::<toml::Table>().unwrap().to_string(),
            EntryFormat::Whole => unreachable!("these fixtures merge the person's content"),
        }
    }

    /// START-39, STORE-16. Cleanup after a crash must leave the same file contents and parent
    /// folder as cleanup when the last run ends, even if the file was edited or deleted.
    #[test]
    fn store_16_a_crash_leaves_a_project_as_the_last_run_s_end_does() {
        let changes = [
            "nothing",
            "another server",
            "another layout",
            "Facade's entry edited",
            "Facade's entry gone",
            "the file gone",
        ];
        for format in formats() {
            let entry = &format.entry;
            for held in [None].into_iter().chain(format.held.map(Some)) {
                for change in changes {
                    let [ended, crashed] = [false, true].map(|crashed| {
                        let (_home, cwd) = project("entry-crash");
                        let file = cwd.join(&entry.file);
                        if let Some(held) = held {
                            fs::create_dir_all(file.parent().unwrap()).unwrap();
                            fs::write(&file, held).unwrap();
                        }
                        let entries = Entries::new(records(&cwd));
                        entries.hold("a1", &cwd, entry).unwrap();
                        let text = fs::read_to_string(&file).unwrap();
                        let saved = match change {
                            "nothing" => text,
                            "another server" => with_another_server(&format, &text),
                            "another layout" => laid_out_again(&format, &text),
                            "Facade's entry edited" => text.replace("launcher", "edited"),
                            _ => format.held[1].into(),
                        };
                        fs::write(&file, saved).unwrap();
                        if change == "the file gone" {
                            fs::remove_file(&file).unwrap();
                        }
                        if crashed {
                            Entries::new(records(&cwd)).unused(|| vec![entry.clone()]);
                        } else {
                            entries.released("a1");
                        }
                        assert_eq!(fs::read_dir(records(&cwd)).unwrap().count(), 0);
                        let folder = file.parent().unwrap().exists();
                        (folder, fs::read_to_string(&file).ok())
                    });
                    let case = format!("{:?}: {held:?}, then {change}", entry.format());
                    assert_eq!(ended, crashed, "{case}");
                    let left = crashed.1.unwrap_or_default();
                    assert!(!entry.is_in(left.as_bytes()), "{case}: {left}");
                }
            }
        }
    }

    /// STORE-16. If the daemon cannot take Facade's entry out of a changed file, it keeps the
    /// record. It skips the recovery copy because restoring it would overwrite later edits. A new
    /// run can reuse the entry and trigger cleanup when it ends.
    #[test]
    fn store_16_a_changed_file_that_cannot_be_written_waits_for_the_next_try() {
        for format in formats() {
            for next_run in [false, true] {
                let (_home, cwd) = project("entry-blocked");
                let (entry, file) = (&format.entry, cwd.join(&format.entry.file));
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(&file, format.held[2]).unwrap();
                Entries::new(records(&cwd)).hold("a1", &cwd, entry).unwrap();
                let changed = with_another_server(&format, &fs::read_to_string(&file).unwrap());
                fs::write(&file, &changed).unwrap();
                // Block the write by creating a folder at the temporary file's path.
                let blocked = file.with_added_extension("facade-tmp");
                fs::create_dir(&blocked).unwrap();
                let entries = Entries::new(records(&cwd));
                entries.unused(|| vec![entry.clone()]);
                assert_eq!(fs::read_to_string(&file).unwrap(), changed);
                assert!(entries.warnings().is_empty());
                let record = entries.record_path(&file_of(&cwd, entry).unwrap());
                assert!(record.is_file());
                assert!(!record.with_extension("original").exists());
                if next_run {
                    entries.hold("a2", &cwd, entry).unwrap();
                    assert_eq!(fs::read_to_string(&file).unwrap(), changed);
                }

                fs::remove_dir(blocked).unwrap();
                if next_run {
                    entries.released("a2");
                } else {
                    Entries::new(records(&cwd)).unused(|| vec![entry.clone()]);
                }
                let left = fs::read_to_string(&file).unwrap();
                assert!(!entry.is_in(left.as_bytes()), "{left}");
                assert!(left.contains(format.another_server), "{left}");
                assert!(!record.exists());
            }
        }
    }

    /// A folder Facade made goes with the file, though a later write found it there.
    #[test]
    fn a_folder_facade_made_goes_though_a_later_write_found_it() {
        for format in formats() {
            let (_home, cwd) = project("entry-folder-made");
            let (entry, file) = (&format.entry, cwd.join(&format.entry.file));
            let entries = Entries::new(records(&cwd));
            entries.hold("a1", &cwd, entry).unwrap();
            // The person deletes the file while a1 runs, and a2's write finds Facade's folder.
            fs::remove_file(&file).unwrap();
            entries.hold("a2", &cwd, entry).unwrap();
            entries.released("a1");
            entries.released("a2");
            assert!(!file.parent().unwrap().exists(), "{:?}", entry.format());
        }
    }

    /// A file keeps its mode through Facade's writes, one only its owner may read too; a symbolic
    /// link stays as it is, and the run has no Facade tools.
    #[cfg(unix)]
    #[test]
    fn a_file_keeps_its_mode_and_a_symbolic_link_stays_as_it_is() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |file: &Path| fs::metadata(file).unwrap().permissions().mode() & 0o777;
        for format in formats() {
            let (home, cwd) = project("entry-mode");
            let (entry, file) = (&format.entry, cwd.join(&format.entry.file));
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            let entries = Entries::new(records(&cwd));
            for kept in [0o600, 0o664] {
                fs::write(&file, format.held[2]).unwrap();
                fs::set_permissions(&file, fs::Permissions::from_mode(kept)).unwrap();
                entries.hold("a1", &cwd, entry).unwrap();
                assert_eq!(mode(&file), kept, "{:?}", entry.format());
                entries.released("a1");
                assert_eq!(mode(&file), kept);
                assert_eq!(fs::read_to_string(&file).unwrap(), format.held[2]);

                entries.hold("a1", &cwd, entry).unwrap();
                let changed = with_another_server(&format, &fs::read_to_string(&file).unwrap());
                fs::write(&file, &changed).unwrap();
                entries.released("a1");
                assert_eq!(mode(&file), kept, "taking the entry out of a changed file");
            }

            let theirs = home.join("their-config");
            fs::write(&theirs, format.held[2]).unwrap();
            fs::remove_file(&file).unwrap();
            std::os::unix::fs::symlink(&theirs, &file).unwrap();
            let why = entries.hold("a2", &cwd, entry).unwrap_err();
            assert!(why.contains("is a symbolic link"), "{why}");
            assert!(
                why.contains("Facade Framework tools are unavailable for this run"),
                "{why}"
            );
            entries.released("a2");
            assert!(fs::symlink_metadata(&file).unwrap().is_symlink());
            assert_eq!(fs::read_to_string(&theirs).unwrap(), format.held[2]);
        }
    }
}
