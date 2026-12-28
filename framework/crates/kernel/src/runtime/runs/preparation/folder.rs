//! Private files for one run. Choosing a path never creates it, so a resume can prepare its
//! command line before retiring the previous run's files. An ended run keeps only its session file
//! and its launch notes, for as long as its agent is listed (START-56).

use std::collections::HashSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use facade_kernel::interface::launch;
use facade_kernel::interface::session::SESSION_FILE;

use crate::runtime::catalog::catalog;

pub(super) const LAUNCH_NOTES: &str = "launch-notes.json";
/// Where versions before 0.1.2 noted an answered trust question: an empty file of its own.
const AUTOMATIC_TRUST: &str = "automatic-trust";
/// Where versions before 0.1.2 noted why the run's project entry could not be added.
const ENTRY_REFUSED: &str = "entry-refused";
/// What stays of an ended run: the session, which a resume continues, and the launch notes.
const KEPT: [&str; 4] = [SESSION_FILE, LAUNCH_NOTES, AUTOMATIC_TRUST, ENTRY_REFUSED];

/// The private file plan carried by a prepared run. Only preparation interprets it.
#[derive(Clone, Default)]
pub(crate) struct RunFiles {
    folder: Option<PathBuf>,
    session: Option<Option<String>>,
    contents: Vec<(String, String)>,
}

impl RunFiles {
    /// A new folder for a run of agent `id`: `<runs>/<id>/<random>`, which [`is_run_folder`] knows.
    pub(super) fn new(runs: &Path, id: &str) -> Self {
        let name = format!("{:016x}", facade_base::system::random_u64());
        Self {
            folder: Some(runs.join(id).join(name)),
            ..Self::default()
        }
    }

    /// The file of the run's launch notes, where it has a folder.
    pub(crate) fn launch_notes(&self) -> Option<PathBuf> {
        let folder = self.folder.as_ref()?;
        Some(folder.join(LAUNCH_NOTES))
    }

    pub(super) fn path(&self) -> &Path {
        self.folder.as_deref().expect("a rule has a run folder")
    }

    pub(super) fn fill(&mut self, session: Option<Option<&str>>, contents: Vec<(String, String)>) {
        self.session = session.map(|value| value.map(str::to_owned));
        self.contents = contents;
    }

    pub(super) fn create(&self) -> anyhow::Result<()> {
        let Some(at) = &self.folder else {
            return Ok(());
        };
        private_folder(at)?;
        if let Some(session) = &self.session {
            let path = session_file(at);
            let reported = session
                .as_deref()
                .map(facade_kernel::interface::session::Reported::saved);
            facade_kernel::interface::session::write_session_file(&path, reported.as_ref())
                .map_err(|error| anyhow::anyhow!("could not write {}: {error}", path.display()))?;
        }
        for (name, text) in &self.contents {
            let path = at.join(name);
            let write = || -> io::Result<()> {
                if let Some(parent) = path.parent().filter(|parent| *parent != at) {
                    private_folder(parent)?;
                }
                let mut file = facade_base::files::private_options()
                    .write(true)
                    .create_new(true)
                    .open(&path)?;
                file.write_all(text.as_bytes())
            };
            write()
                .map_err(|error| anyhow::anyhow!("could not write {}: {error}", path.display()))?;
        }
        Ok(())
    }
}

/// Deletes the files of an ended run, or of a run that did not start, and keeps [`KEPT`]. One that
/// cannot be deleted goes as a later daemon starts, or with the folder.
pub(super) fn retire(run: &Path) {
    // A link in the folder's place would lead to files that are not the run's.
    if !std::fs::symlink_metadata(run).is_ok_and(|found| found.is_dir()) {
        return;
    }
    end_run(run);
    let entries = match std::fs::read_dir(run) {
        Ok(entries) => entries,
        Err(error) => return warn(&format!("could not read {}: {error}", run.display())),
    };
    for entry in entries.flatten() {
        if KEPT.iter().any(|kept| entry.file_name() == *kept) {
            continue;
        }
        if let Err(error) = delete(&entry) {
            warn(&format!(
                "could not delete {} of an ended run: {error}",
                entry.path().display()
            ));
        }
    }
}

/// Has the drivers remove what a run left outside its folder, whose files say what that is.
fn end_run(run: &Path) {
    for failure in launch::end_run(catalog(), run) {
        warn(&failure);
    }
}

/// Deletes a file, a folder with all it holds, or a link alone.
fn delete(entry: &std::fs::DirEntry) -> io::Result<()> {
    let path = entry.path();
    if entry.file_type()?.is_dir() {
        return std::fs::remove_dir_all(path);
    }
    // Windows deletes a link to a folder as it does a folder.
    std::fs::remove_file(&path).or_else(|error| std::fs::remove_dir(&path).map_err(|_| error))
}

fn warn(message: &str) {
    facade_base::log::write("daemon", "warn", message);
}

fn private_folder(path: &Path) -> io::Result<()> {
    facade_base::files::create_private_folder_all(path)
}

/// Whether `path` is where [`RunFiles::new`] puts a run's folder under `runs`. Both paths are
/// canonical.
pub(super) fn is_run_folder(runs: &Path, path: &Path) -> bool {
    path.parent().and_then(Path::parent) == Some(runs)
}

pub(super) fn session_file(folder: &Path) -> PathBuf {
    folder.join(SESSION_FILE)
}

pub(super) fn find(runs: &Path, id: &str) -> Option<PathBuf> {
    facade_kernel::interface::session::run_folder(runs, id)
}

const TRUSTED: &str = "Answered the workspace trust prompt because YOLO was on.";

/// What the launch notes say of a run without Facade Framework's tools.
pub(super) fn without_tools(why: &str) -> String {
    format!("Could not configure Facade Framework tools for this run: {why}.")
}

/// Adds to the launch notes in `file` that the CLI took Facade's answer to its trust question.
pub(crate) fn note_automatic_trust(file: &Path) -> io::Result<()> {
    add_note(file, TRUSTED.into())
}

/// Adds `note` to the launch notes in `file`. The file is replaced whole, so that a reader never
/// finds half of it.
pub(super) fn add_note(file: &Path, note: String) -> io::Result<()> {
    let mut notes: Vec<String> = serde_json::from_slice(&std::fs::read(file)?)?;
    notes.push(note);
    let staged = file.with_extension("json.tmp");
    facade_base::files::create_private_file(&staged)?.write_all(&serde_json::to_vec(&notes)?)?;
    std::fs::rename(staged, file)
}

pub(super) fn launch_notes(run: &Path) -> Vec<String> {
    let mut notes: Vec<String> = std::fs::read(run.join(LAUNCH_NOTES))
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default();
    if run.join(AUTOMATIC_TRUST).is_file() {
        notes.push(TRUSTED.into());
    }
    if let Ok(why) = std::fs::read_to_string(run.join(ENTRY_REFUSED)) {
        notes.push(without_tools(&why));
    }
    notes
}

pub(super) fn remove(runs: &Path, id: &str) -> io::Result<()> {
    let folder = runs.join(id);
    if let Ok(children) = std::fs::read_dir(&folder) {
        for child in children
            .flatten()
            .filter(|child| child.file_type().is_ok_and(|kind| kind.is_dir()))
        {
            end_run(&child.path());
        }
    }
    if let Err(error) = std::fs::remove_dir_all(folder)
        && error.kind() != io::ErrorKind::NotFound
    {
        return Err(error);
    }
    Ok(())
}

pub(super) fn discard_unrecorded(runs: &Path, kept: &HashSet<String>) -> io::Result<()> {
    let entries = match std::fs::read_dir(runs) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    for entry in entries {
        let entry = entry?;
        let id = entry.file_name().to_string_lossy().into_owned();
        if kept.contains(&id) {
            continue;
        }
        facade_base::log::write(
            "daemon",
            "info",
            &format!("deleting the run folders of {id}: it has no agent record"),
        );
        remove(runs, &id)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use facade_base::test_support::TestFolder;

    use super::*;

    /// The names in `folder`, in order.
    fn names(folder: &Path) -> Vec<String> {
        let entries = std::fs::read_dir(folder).unwrap();
        let mut names: Vec<String> = entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// The folder a run is given is a run folder; its agent's folder and a folder inside it are not.
    #[test]
    fn a_new_run_s_folder_is_a_run_folder() {
        let runs = Path::new("/home/framework/runs");
        let folder = RunFiles::new(runs, "a1").path().to_owned();
        assert!(is_run_folder(runs, &folder));
        assert!(!is_run_folder(runs, &runs.join("a1")));
        assert!(!is_run_folder(runs, &folder.join("plugin")));
        assert!(!is_run_folder(&runs.join("a1"), &folder));
    }

    /// START-19: what happens to a run as it starts joins its launch notes, in their one file.
    #[test]
    fn what_happens_as_a_run_starts_joins_its_launch_notes() {
        let run = TestFolder::new("run-notes");
        let file = run.join(LAUNCH_NOTES);
        std::fs::write(&file, r#"["Uses the facade server."]"#).unwrap();
        let why = "the file is not a JSON object that Facade Framework can read";
        add_note(&file, without_tools(why)).unwrap();
        note_automatic_trust(&file).unwrap();
        assert_eq!(
            launch_notes(&run),
            [
                "Uses the facade server.",
                "Could not configure Facade Framework tools for this run: the file is not a JSON object that Facade Framework can read.",
                "Answered the workspace trust prompt because YOLO was on.",
            ]
        );
        assert_eq!(names(&run), [LAUNCH_NOTES]);
    }

    /// START-55, START-56: an ended run keeps its session and its launch notes, also those that an
    /// earlier version kept in files of their own. The rest goes, even where a driver cannot read
    /// its own record there. A link goes and what it leads to stays, as does what the keeper noted
    /// of the run beside its folder.
    #[test]
    fn an_ended_run_keeps_only_its_session_and_launch_notes() {
        let folder = TestFolder::new("run-ended");
        let (run, theirs) = (folder.join("a1/run"), folder.join("theirs"));
        std::fs::create_dir_all(run.join("plugin/hooks")).unwrap();
        std::fs::create_dir(&theirs).unwrap();
        // The last is Kiro's record of the agent file that an earlier version placed in the project.
        let own = [
            "mcp.json",
            "plugin/hooks/hooks.json",
            ".session.7.0",
            "workspace-file.json",
        ];
        for name in own.iter().chain(&[SESSION_FILE, AUTOMATIC_TRUST]) {
            std::fs::write(run.join(name), "").unwrap();
        }
        std::fs::write(run.join(LAUNCH_NOTES), r#"["Uses the facade server."]"#).unwrap();
        std::fs::write(run.join(ENTRY_REFUSED), "it is not JSON").unwrap();
        std::fs::write(theirs.join("file"), "theirs").unwrap();
        std::fs::write(folder.join("a1/creator-stop"), "").unwrap();
        #[cfg(unix)]
        for (link, to) in [("folder", theirs.clone()), ("file", theirs.join("file"))] {
            std::os::unix::fs::symlink(to, run.join(link)).unwrap();
        }

        assert_eq!(launch::end_run(catalog(), &run).len(), 1);
        retire(&run);

        let mut kept = KEPT.to_vec();
        kept.sort();
        assert_eq!(names(&run), kept);
        assert_eq!(
            launch_notes(&run),
            [
                "Uses the facade server.",
                "Answered the workspace trust prompt because YOLO was on.",
                "Could not configure Facade Framework tools for this run: it is not JSON.",
            ]
        );
        assert_eq!(names(&theirs), ["file"]);
        assert_eq!(names(&folder.join("a1")), ["creator-stop", "run"]);
    }

    /// The run folders of agents without records go. Those of agents with records stay.
    #[test]
    fn a_run_without_a_record_loses_its_private_folder() {
        let runs = facade_base::test_support::TestFolder::new("runs-noted");
        let (gone, kept) = (RunFiles::new(&runs, "a1"), RunFiles::new(&runs, "a2"));
        gone.create().unwrap();
        kept.create().unwrap();
        discard_unrecorded(&runs, &HashSet::from(["a2".to_string()])).unwrap();
        assert!(
            !runs.join("a1").exists(),
            "the folders of an agent without a record go"
        );
        assert!(kept.path().exists(), "those of an agent with a record stay");
    }

    #[test]
    fn a_run_s_folder_is_new_and_private_and_only_one_counts() {
        let runs = facade_base::test_support::TestFolder::new("runs");
        let (mut first, mut second) = (RunFiles::new(&runs, "a1"), RunFiles::new(&runs, "a1"));
        assert_ne!(
            first.folder, second.folder,
            "every run gets a folder of its own"
        );
        let files = [
            ("mcp.json".into(), "{}".into()),
            ("plugin/index.mjs".into(), "export {}".into()),
        ];
        first.fill(
            Some(Some("86da4482-2bae-4a45-b193-a5664c19826a")),
            files.to_vec(),
        );
        first.create().unwrap();
        assert_eq!(find(&runs, "a1"), Some(first.path().to_owned()));
        assert!(session_file(first.path()).exists());
        for folder in [first.path(), &first.path().join("plugin")] {
            assert!(
                facade_base::test_support::is_private(folder).unwrap(),
                "{}",
                folder.display()
            );
        }
        for file in [
            session_file(first.path()),
            first.path().join("mcp.json"),
            first.path().join("plugin/index.mjs"),
        ] {
            assert!(
                facade_base::test_support::is_private(&file).unwrap(),
                "{}",
                file.display()
            );
        }
        second.fill(None, vec![]);
        second.create().unwrap();
        assert!(
            !session_file(second.path()).exists(),
            "a run whose CLI reports no session has no session file"
        );
        assert_eq!(find(&runs, "a1"), None, "two folders prove no single run");
        remove(&runs, "a1").unwrap();
        remove(&runs, "a1").unwrap();
        assert!(!runs.join("a1").exists());
        std::fs::remove_dir_all(&runs).unwrap();
    }
}
