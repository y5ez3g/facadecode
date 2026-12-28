//! Private files for one run. Choosing a path never creates it, so a resume can prepare its
//! command line before retiring the previous run's files.

use std::collections::HashSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::projection;

pub(super) const LAUNCH_NOTES: &str = "launch-notes.json";
const AUTOMATIC_TRUST: &str = "automatic-trust";
const KIMI_OVERLAY: &str = "kimi-home";
/// Why the run's project entry could not be added as it started.
const ENTRY_REFUSED: &str = "entry-refused";

/// The private file plan carried by a prepared run. Only preparation interprets it.
#[derive(Clone, Default)]
pub(crate) struct RunFiles {
    folder: Option<PathBuf>,
    session: Option<Option<String>>,
    contents: Vec<(String, String)>,
    links: Vec<(String, PathBuf)>,
}

impl RunFiles {
    /// A new folder for a run of agent `id`: `<runs>/<id>/<random>`, which [`is_run_folder`] knows.
    pub(super) fn new(runs: &Path, id: &str) -> Self {
        let name = format!("{:016x}", facade_base::random_u64());
        Self {
            folder: Some(runs.join(id).join(name)),
            ..Self::default()
        }
    }

    pub(crate) fn trust_note(&self) -> Option<PathBuf> {
        self.folder
            .as_ref()
            .map(|folder| folder.join(AUTOMATIC_TRUST))
    }

    pub(super) fn path(&self) -> &Path {
        self.folder.as_deref().expect("a rule has a run folder")
    }

    pub(super) fn fill(&mut self, session: Option<Option<&str>>, contents: Vec<(String, String)>) {
        self.session = session.map(|value| value.map(str::to_owned));
        self.contents = contents;
    }

    pub(super) fn set_links(&mut self, links: Vec<(String, PathBuf)>) {
        self.links = links;
    }

    pub(super) fn create(&self) -> anyhow::Result<()> {
        let Some(at) = &self.folder else {
            return Ok(());
        };
        private_folder(at)?;
        for (name, target) in &self.links {
            let relative = Path::new(name);
            if relative.is_absolute()
                || relative
                    .components()
                    .any(|part| !matches!(part, std::path::Component::Normal(_)))
            {
                anyhow::bail!("link path {name} does not stay inside the run folder");
            }
            let link = at.join(relative);
            if let Some(parent) = link.parent().filter(|parent| *parent != at) {
                private_folder(parent)?;
            }
            private_folder(target).map_err(|error| {
                anyhow::anyhow!("could not create link target {}: {error}", target.display())
            })?;
            if std::fs::symlink_metadata(&link).is_ok() {
                facade_base::files::remove_directory_link(&link).map_err(|error| {
                    anyhow::anyhow!("could not replace link {}: {error}", link.display())
                })?;
            }
            facade_base::files::create_directory_link(target, &link).map_err(|error| {
                anyhow::anyhow!(
                    "could not link {} to {}: {error}",
                    link.display(),
                    target.display()
                )
            })?;
        }
        if let Some(session) = &self.session {
            let path = session_file(at);
            let reported = session.as_deref().map(facade_rules::Reported::saved);
            match facade_rules::write_session_file(&path, reported.as_ref()) {
                Ok(()) => {}
                Err(facade_rules::WriteFailure::NotWritten(error)) => {
                    anyhow::bail!("could not write {}: {error}", path.display());
                }
                Err(failure) => facade_base::log::write(
                    "daemon",
                    "warn",
                    &format!("{}: {failure}", path.display()),
                ),
            }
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

pub(super) fn retire_run_files(run: &Path) {
    // SEC-48: unlink directory links first, touching only the link objects. Ordinary overlay files
    // refuse with InvalidInput and stay as ordinary run files until the run folder is removed.
    if let Ok(entries) = std::fs::read_dir(run.join(KIMI_OVERLAY)) {
        for entry in entries.flatten() {
            match facade_base::files::remove_directory_link(&entry.path()) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::InvalidInput => {}
                Err(error) => facade_base::log::write(
                    "daemon",
                    "warn",
                    &format!(
                        "could not remove the directory link at {}: {error}",
                        entry.path().display()
                    ),
                ),
            }
        }
    }
    if let Err(error) = projection::retire(run) {
        facade_base::log::write(
            "daemon",
            "warn",
            &format!(
                "could not retire the workspace file of {}: {error}",
                run.display()
            ),
        );
    }
    let plugin = run.join(facade_rules::AGY_PLUGIN_ROOT);
    if let Err(error) = std::fs::remove_dir_all(&plugin)
        && error.kind() != io::ErrorKind::NotFound
    {
        facade_base::log::write(
            "daemon",
            "warn",
            &format!(
                "could not remove the private plugin at {}: {error}",
                plugin.display()
            ),
        );
    }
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
    folder.join(facade_rules::SESSION_FILE)
}

pub(super) fn find(runs: &Path, id: &str) -> Option<PathBuf> {
    facade_rules::run_folder(runs, id)
}

/// Records a prompt that the CLI acknowledged after Facade sent the answer.
pub(crate) fn note_automatic_trust(path: &Path) -> io::Result<()> {
    match facade_base::files::private_options()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

/// Records why the run's project entry could not be added as it started, for its launch notes.
pub(super) fn note_entry_refused(run: &Path, why: &str) -> io::Result<()> {
    let mut file = facade_base::files::private_options()
        .write(true)
        .create(true)
        .truncate(true)
        .open(run.join(ENTRY_REFUSED))?;
    file.write_all(why.as_bytes())
}

/// LIFE-48: the hook outcome joins the existing launch-note array; MCP keeps its own refusal.
pub(super) fn note_session_entry(run: &Path, result: &Result<(), String>) -> io::Result<()> {
    let file = run.join(LAUNCH_NOTES);
    let mut notes: Vec<String> = serde_json::from_slice(&std::fs::read(&file)?)?;
    notes.push(match result {
        Ok(()) => "Added a SessionStart hook to track the CLI session.".into(),
        Err(why) => {
            format!("Facade Framework will not track CLI session changes for this run: {why}")
        }
    });
    let bytes = serde_json::to_vec(&notes)?;
    facade_base::files::private_options()
        .write(true)
        .truncate(true)
        .open(file)?
        .write_all(&bytes)
}

pub(super) fn launch_notes(run: &Path) -> Vec<String> {
    let mut notes: Vec<String> = std::fs::read(run.join(LAUNCH_NOTES))
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default();
    if run.join(AUTOMATIC_TRUST).is_file() {
        notes.push("Answered the workspace trust prompt because YOLO was on.".into());
    }
    if let Ok(why) = std::fs::read_to_string(run.join(ENTRY_REFUSED)) {
        notes.push(format!(
            "Could not configure Facade Framework tools for this run: {why}."
        ));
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
            retire_run_files(&child.path());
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
    use super::*;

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

    /// A project entry refused as the run started shows in its launch notes, with why.
    #[test]
    fn a_refused_entry_shows_in_the_launch_notes() {
        let run = crate::test_folder::TestFolder::new("run-entry-refused");
        std::fs::write(run.join(LAUNCH_NOTES), r#"["Uses the facade server."]"#).unwrap();
        assert_eq!(launch_notes(&run), ["Uses the facade server."]);
        note_entry_refused(
            &run,
            "the file is not a JSON object that Facade Framework can read",
        )
        .unwrap();
        assert_eq!(
            launch_notes(&run),
            [
                "Uses the facade server.",
                "Could not configure Facade Framework tools for this run: the file is not a JSON object that Facade Framework can read."
            ]
        );
    }

    /// The run folders of agents without records go. Those of agents with records stay.
    #[test]
    fn a_run_without_a_record_loses_its_private_folder() {
        let runs = crate::test_folder::TestFolder::new("runs-noted");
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
        let runs = crate::test_folder::TestFolder::new("runs");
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
                facade_base::files::is_private(folder).unwrap(),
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
                facade_base::files::is_private(&file).unwrap(),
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

    /// SEC-48: retiring, removing and recovering a run unlinks its directory links without ever
    /// deleting a session or credential target or what the run wrote through the link.
    #[test]
    fn run_links_leave_target_markers_intact_on_retirement_and_removal() {
        let root = crate::test_folder::TestFolder::new("run-link-targets");
        let runs = root.join("runs");
        let sessions = root.join("person-kimi/sessions");
        let credentials = root.join("person-kimi/credentials");
        for target in [&sessions, &credentials] {
            std::fs::create_dir_all(target.join("nested")).unwrap();
            std::fs::write(target.join("marker.txt"), b"keep me").unwrap();
            std::fs::write(target.join("nested/keep.txt"), b"nested").unwrap();
        }
        let links = vec![
            ("kimi-home/sessions".to_string(), sessions.clone()),
            ("kimi-home/credentials".to_string(), credentials.clone()),
        ];
        let contents = vec![
            (
                "kimi-home/config.toml".to_string(),
                "default_model = \"m\"\n".to_string(),
            ),
            ("kimi-home/mcp.json".to_string(), "{}".to_string()),
        ];
        let check_targets = || {
            for target in [&sessions, &credentials] {
                assert_eq!(
                    std::fs::read(target.join("marker.txt")).unwrap(),
                    b"keep me",
                    "{}",
                    target.display()
                );
                assert!(target.join("nested/keep.txt").is_file());
                assert!(target.join("written-through.json").is_file());
            }
        };

        // Retirement removes the link objects and keeps the targets, then removal removes the run.
        let mut retired = RunFiles::new(&runs, "a1");
        retired.fill(None, contents.clone());
        retired.set_links(links.clone());
        retired.create().unwrap();
        let retired_path = retired.path().to_path_buf();
        assert!(std::fs::symlink_metadata(retired_path.join("kimi-home/sessions")).is_ok());
        assert_eq!(
            std::fs::read_to_string(retired_path.join("kimi-home/sessions/marker.txt")).unwrap(),
            "keep me"
        );
        std::fs::write(
            retired_path.join("kimi-home/sessions/written-through.json"),
            "{}",
        )
        .unwrap();
        std::fs::write(
            retired_path.join("kimi-home/credentials/written-through.json"),
            "{}",
        )
        .unwrap();
        retire_run_files(&retired_path);
        assert!(!retired_path.join("kimi-home/sessions").exists());
        assert!(std::fs::symlink_metadata(retired_path.join("kimi-home/sessions")).is_err());
        check_targets();
        remove(&runs, "a1").unwrap();
        assert!(!runs.join("a1").exists());
        check_targets();

        // Direct removal, and recovery of an unrecorded run, also leave every target intact.
        let mut direct = RunFiles::new(&runs, "a2");
        direct.fill(None, contents);
        direct.set_links(links);
        direct.create().unwrap();
        std::fs::write(
            direct
                .path()
                .join("kimi-home/sessions/written-through.json"),
            "{}",
        )
        .unwrap();
        std::fs::write(
            direct
                .path()
                .join("kimi-home/credentials/written-through.json"),
            "{}",
        )
        .unwrap();
        discard_unrecorded(&runs, &HashSet::new()).unwrap();
        assert!(!runs.join("a2").exists());
        check_targets();

        std::fs::remove_dir_all(&runs).unwrap();
    }
}
