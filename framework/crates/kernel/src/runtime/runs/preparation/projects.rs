//! Tracks each running agent's CLI and project folder. Notifies the driver when a run starts or
//! ends in that folder so it can add or remove shared entries.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use facade_base::files::real_path;
use facade_base::install::HeldPrograms;
use facade_kernel::interface::Cli;
use facade_kernel::interface::launch::Project;

/// A map from each running agent's ID to its CLI and the real path of its project folder.
type Running = HashMap<String, (&'static Cli, PathBuf)>;

pub(super) struct Projects {
    /// The Facade home path as it appears in the shared entries.
    home: PathBuf,
    held: Arc<HeldPrograms>,
    /// The map of running agents. Hold this lock only while reading or updating the map. Release it
    /// before waiting for a lock in `updating`.
    running: Mutex<Running>,
    /// One lock per CLI, keyed by name. Hold the CLI's lock while adding a run to `running` or
    /// removing it, counting the remaining runs and updating project files. This serializes starts
    /// and exits for each CLI. Drivers for different CLIs can update files concurrently, so no two
    /// drivers may write to the same file.
    updating: Mutex<HashMap<&'static str, Arc<Mutex<()>>>>,
}

impl Projects {
    pub(super) fn new(home: PathBuf, held: Arc<HeldPrograms>) -> Self {
        Self {
            home,
            held,
            running: Mutex::default(),
            updating: Mutex::default(),
        }
    }

    /// Registers a run of `cli` in `cwd` for agent `id` and calls the driver's
    /// [`on_start`](facade_kernel::interface::launch::Launch::on_start).
    pub(super) fn started(
        &self,
        id: &str,
        cli: &'static Cli,
        cwd: &Path,
        shared_tools: bool,
    ) -> Result<Vec<String>, String> {
        // Most CLIs share no project entries, so failure to resolve the folder must not prevent a
        // run from starting.
        let folder = real_path(cwd).unwrap_or_else(|_| cwd.to_owned());
        self.update(cli, &folder, |project| {
            let run = (cli, folder.clone());
            self.running.lock().unwrap().insert(id.to_owned(), run);
            cli.on_start(project, shared_tools)
        })
    }

    /// Registers agent `id`'s run of `cli` in `cwd` after recovery from an earlier daemon.
    pub(super) fn recovered(&self, id: &str, cli: &'static Cli, cwd: &Path) {
        if let Ok(folder) = real_path(cwd) {
            let updating = self.updating(cli);
            let _updating = updating.lock().unwrap();
            let run = (cli, folder);
            self.running.lock().unwrap().insert(id.to_owned(), run);
        }
    }

    /// Removes agent `id` from the count of running agents and tells the driver that the run has
    /// ended.
    pub(super) fn released(&self, id: &str) {
        let run = self.running.lock().unwrap().get(id).cloned();
        if let Some((cli, folder)) = run {
            self.ended(cli, &folder, Some(id));
        }
    }

    /// Deletes earlier versions' records of writes to project files. For each CLI in `known`, calls
    /// `on_end` once per distinct project folder whose path can be resolved. The last run may have
    /// ended while the daemon was down, or an earlier cleanup attempt may have failed.
    pub(super) fn unused(&self, known: impl IntoIterator<Item = (&'static Cli, PathBuf)>) {
        self.delete_records();
        let mut seen = HashSet::new();
        for (cli, cwd) in known {
            if let Ok(folder) = real_path(&cwd)
                && seen.insert((cli.name(), folder.clone()))
            {
                self.ended(cli, &folder, None);
            }
        }
    }

    /// Deletes earlier versions' records of writes to project files (STORE-16). Keeps each
    /// `.original` file because it may be the only copy of the original contents.
    fn delete_records(&self) {
        let records = self.home.join("framework/project-entries");
        for record in fs::read_dir(&records).into_iter().flatten().flatten() {
            let path = record.path();
            if path.extension().is_none_or(|kind| kind != "original") {
                let _ = fs::remove_file(path);
            }
        }
        let _ = fs::remove_dir(records);
    }

    /// Removes agent `id` from the count if an ID was supplied. Calls the driver's
    /// [`on_end`](facade_kernel::interface::launch::Launch::on_end) with the number of runs of
    /// `cli` left in `folder`. Logs the reason if cleanup fails.
    fn ended(&self, cli: &'static Cli, folder: &Path, id: Option<&str>) {
        let ended = self.update(cli, folder, |project| {
            let other_runs = {
                let mut running = self.running.lock().unwrap();
                id.map(|id| running.remove(id));
                let users = running.values();
                users
                    .filter(|(user, at)| user.name() == cli.name() && at == folder)
                    .count()
            };
            cli.on_end(project, other_runs)
        });
        if let Err(why) = ended {
            facade_base::log::write("daemon", "warn", &why);
        }
    }

    /// Runs `work` in the project `folder` while holding the lock that protects the project files
    /// for `cli`.
    fn update<T>(
        &self,
        cli: &'static Cli,
        folder: &Path,
        work: impl FnOnce(&Project<'_>) -> T,
    ) -> T {
        // Looking up these paths can restore a missing program under a lock shared by all CLIs.
        let (facade, facade_mcp) = (self.held.facade_launcher(), self.held.facade_mcp());
        let updating = self.updating(cli);
        let _updating = updating.lock().unwrap();
        work(&Project {
            folder,
            home: &self.home.to_string_lossy(),
            facade: &facade.to_string_lossy(),
            facade_mcp: &facade_mcp.to_string_lossy(),
        })
    }

    /// Returns the lock for `cli` in `updating`.
    fn updating(&self, cli: &'static Cli) -> Arc<Mutex<()>> {
        let mut locks = self.updating.lock().unwrap();
        locks.entry(cli.name()).or_default().clone()
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::time::Duration;

    use facade_base::model::error::ErrorBody;
    use facade_base::process::ProcessExit;
    use facade_base::test_support::TestFolder;
    use facade_kernel::interface::history::{History, SavedSession};
    use facade_kernel::interface::launch::{Launch, LaunchPlan, Run};
    use facade_kernel::interface::reading::Reading;
    use facade_kernel::interface::session::Session;
    use facade_kernel::interface::tools::Tools;
    use facade_kernel::interface::{Catalog, Program, Registration};
    use serde::Deserialize;
    use serde_json::json;
    use tokio::time::Instant;

    use super::super::tests::preparation;
    use super::*;
    use crate::runtime::runs::Runs;

    /// A test CLI whose driver appends a record of each hook call to the file `<name>` in the
    /// project folder. If `<name>.wait` exists in that folder, the call waits up to 10 seconds for
    /// it to disappear. The test fails if the file is still there.
    #[derive(Deserialize)]
    struct Recording {
        name: String,
        fails: bool,
    }

    impl Recording {
        fn record(&self, project: &Project<'_>, call: &str) -> Result<(), String> {
            let calls = project.folder.join(&self.name);
            let calls = fs::OpenOptions::new().create(true).append(true).open(calls);
            writeln!(calls.unwrap(), "{call}").unwrap();
            let wait = project.folder.join(format!("{}.wait", self.name));
            assert!(soon(|| !wait.exists()), "{} stays", wait.display());
            if self.fails {
                return Err("in use".into());
            }
            Ok(())
        }
    }

    /// Waits up to 10 seconds for `done` to return `true`. Returns `true` if it does and `false` on
    /// timeout.
    fn soon(done: impl Fn() -> bool) -> bool {
        let limit = Instant::now() + Duration::from_secs(10);
        while !done() {
            if Instant::now() > limit {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        true
    }

    impl Program for Recording {}
    impl Reading for Recording {}
    impl Tools for Recording {}
    impl Session for Recording {
        fn history(&self, _: &History) -> Result<Vec<SavedSession>, ErrorBody> {
            Ok(Vec::new())
        }
    }
    impl Launch for Recording {
        fn prepare(&self, _: &Run, _: &mut LaunchPlan) -> Result<(), ErrorBody> {
            Ok(())
        }

        fn on_start(&self, project: &Project<'_>, tools: bool) -> Result<Vec<String>, String> {
            self.record(project, &format!("start, shared tools: {tools}"))?;
            Ok(vec![format!("{} {}", self.name, project.home)])
        }

        fn on_end(&self, project: &Project<'_>, other_runs: usize) -> Result<(), String> {
            self.record(project, &format!("end, other runs: {other_runs}"))
        }
    }

    struct Fixture {
        home: TestFolder,
        catalog: &'static Catalog,
        runs: Runs,
    }

    impl Fixture {
        /// Creates a fixture with two CLIs, `one` and `two`, and a folder named `project`. Both
        /// `on_start` and `on_end` always fail for `two`.
        fn new(test: &str) -> Self {
            let home = TestFolder::new(test);
            fs::create_dir(home.join("project")).unwrap();
            let registrations: Vec<_> = [(1, "one"), (2, "two")]
                .map(|(order, name): (u32, &'static str)| {
                    let json = json!({
                        "format": 1,
                        "catalog": { "cli": name, "display_name": name, "order": order },
                        "program": { "name": name },
                        "launch": { "arguments": { "reserved": [] } },
                        "tools": {},
                        "session": {},
                        "typing": {},
                        "reading": {},
                        "own": { "name": name, "fails": name == "two" },
                    });
                    Registration::new::<Recording>(name, json.to_string().leak())
                })
                .into();
            Self {
                catalog: Box::leak(Box::new(Catalog::new(registrations.leak()))),
                runs: Runs::new(&home, preparation(&home).held).0,
                home,
            }
        }

        fn projects(&self) -> &Projects {
            &self.runs.preparation.projects
        }

        fn cli(&self, name: &str) -> &'static Cli {
            self.catalog.get(name).unwrap().unwrap()
        }

        fn started(&self, id: &str, cli: &str, folder: &str) -> Result<Vec<String>, String> {
            let folder = self.home.join(folder);
            self.projects().started(id, self.cli(cli), &folder, true)
        }

        /// Returns the calls recorded by the driver for `cli` in `project` since the previous read,
        /// then deletes the file.
        fn calls(&self, cli: &str) -> Vec<String> {
            let file = self.home.join("project").join(cli);
            let calls = fs::read_to_string(&file).unwrap_or_default();
            let _ = fs::remove_file(file);
            calls.lines().map(str::to_owned).collect()
        }

        /// Starts a run of `cli` for agent `a1` on a test terminal and abandons the run to simulate
        /// a failure to save it. Recording the exit releases the run.
        fn abandoned(&self, cli: &str) {
            let _ = self.started("a1", cli, "project");
            assert_eq!(self.calls(cli), ["start, shared tools: true"]);
            let (terminal, _cli) = facade_base::terminal::test_terminal(80, 24).unwrap();
            self.runs.start_on("a1", 1, terminal, Arc::new(|_| {}));
            self.runs.abandon("a1");
        }

        fn record_exit(&self) {
            let exit = ProcessExit {
                code: Some(0),
                signal: None,
                reason: None,
                at: "2026-12-28T00:00:00.000Z".into(),
            };
            self.runs.record_exit("a1", exit);
        }

        /// Whether the previous run of agent `a1` was released by `deadline` so the next run could
        /// start.
        async fn run_released(&self, deadline: Instant) -> bool {
            self.runs.ended_run_released("a1", deadline).await
        }
    }

    /// START-39. When a run ends, the driver gets the number of other runs of the same CLI in the
    /// project folder. Different paths to the same folder count as one folder. Runs of other CLIs
    /// do not count.
    #[test]
    fn a_driver_learns_how_many_other_runs_of_its_cli_remain() {
        let fixture = Fixture::new("projects-other-runs");
        fixture.started("a1", "one", "project").unwrap();
        fixture.started("a2", "one", "project/../project").unwrap();
        fixture.started("a3", "two", "project").unwrap_err();
        assert_eq!(fixture.calls("one"), ["start, shared tools: true"; 2]);
        assert_eq!(fixture.calls("two"), ["start, shared tools: true"]);
        for ended in ["a1", "a1", "a4", "a2"] {
            fixture.projects().released(ended);
        }
        let ends = ["end, other runs: 1", "end, other runs: 0"];
        assert_eq!(fixture.calls("one"), ends);
        fixture.projects().released("a3");
        assert_eq!(fixture.calls("two"), ["end, other runs: 0"]);
    }

    /// Each start returns the driver's launch notes or the reason the run cannot use the tools.
    /// Retrying a start for the same agent does not add another run to the count.
    #[test]
    fn a_start_gets_the_driver_s_answer() {
        let fixture = Fixture::new("projects-answer");
        let noted = vec![format!("one {}", fixture.home.display())];
        assert_eq!(fixture.started("a1", "one", "project"), Ok(noted));
        let refused = Err("in use".to_owned());
        assert_eq!(fixture.started("a2", "two", "project"), refused);
        let (two, folder) = (fixture.cli("two"), fixture.home.join("project"));
        let again = fixture.projects().started("a2", two, &folder, false);
        assert_eq!(again, refused);
        fixture.projects().released("a2");
        let calls = [
            "start, shared tools: true",
            "start, shared tools: false",
            "end, other runs: 0",
        ];
        assert_eq!(fixture.calls("two"), calls);
    }

    /// A run of one CLI can start and end while the driver for another CLI is still updating project
    /// files.
    #[test]
    fn a_slow_driver_holds_up_no_other_cli() {
        let fixture = Arc::new(Fixture::new("projects-slow-driver"));
        let project = fixture.home.join("project");
        fs::write(project.join("one.wait"), "").unwrap();
        let starting = Arc::clone(&fixture);
        let slow = std::thread::spawn(move || starting.started("a1", "one", "project"));
        assert!(soon(|| slow.is_finished() || project.join("one").exists()));
        let _ = fixture.started("a2", "two", "project");
        fixture.projects().released("a2");
        assert_eq!(fixture.calls("two").len(), 2);
        assert!(!slow.is_finished(), "{:?}", slow.join());
        fs::remove_file(project.join("one.wait")).unwrap();
        slow.join().unwrap().unwrap();
    }

    /// START-39. The next run of an agent waits for the previous run's `on_end` to return.
    /// Otherwise, cleanup could remove entries the new run needs.
    #[tokio::test]
    async fn an_ended_run_is_held_until_its_driver_is_done() {
        let fixture = Arc::new(Fixture::new("projects-order"));
        let project = fixture.home.join("project");
        fixture.abandoned("one");
        fs::write(project.join("one.wait"), "").unwrap();
        let ended = Arc::clone(&fixture);
        let ending = tokio::task::spawn_blocking(move || ended.record_exit());
        assert!(soon(|| ending.is_finished() || project.join("one").exists()));
        assert!(!fixture.run_released(Instant::now()).await);
        fs::remove_file(project.join("one.wait")).unwrap();
        let limit = Instant::now() + Duration::from_secs(10);
        assert!(fixture.run_released(limit).await);
        assert_eq!(fixture.calls("one"), ["end, other runs: 0"]);
        ending.await.unwrap();
    }

    /// START-39. A cleanup failure does not prevent the same agent's next run from starting.
    #[tokio::test]
    async fn an_ended_run_is_let_go_even_if_its_driver_fails() {
        let fixture = Fixture::new("projects-failed-end");
        fixture.abandoned("two");
        fixture.record_exit();
        assert_eq!(fixture.calls("two"), ["end, other runs: 0"]);
        assert!(fixture.run_released(Instant::now()).await);
    }

    /// STORE-15, STORE-16. At startup, the daemon deletes the records that 0.1.0 and 0.1.1 wrote.
    /// It keeps `.original` files because each may be the only copy of the original contents.
    #[test]
    fn store_16_the_records_of_earlier_versions_go_and_their_copies_stay() {
        let fixture = Fixture::new("projects-records");
        let records = fixture.home.join("framework/project-entries");
        fs::create_dir(&records).unwrap();
        for name in ["1f.json", "1f.original", "2e.json"] {
            fs::write(records.join(name), "kept").unwrap();
        }
        fixture.projects().unused([]);
        let left = fs::read_dir(&records).unwrap();
        let left: Vec<_> = left.map(|file| file.unwrap().file_name()).collect();
        assert_eq!(left, ["1f.original"]);
        fs::remove_file(records.join("1f.original")).unwrap();
        fixture.projects().unused([]);
        assert!(!records.exists());
    }

    /// START-39. After recovery, each driver receives one `on_end` call per known project folder
    /// the daemon can resolve, with the number of recovered runs of its CLI there. The daemon
    /// continues with the other folders if a folder is missing or a driver returns an error.
    #[test]
    fn recovery_tells_each_driver_about_the_folders_of_its_cli() {
        let fixture = Fixture::new("projects-recovery");
        let folder = fixture.home.join("project");
        let (one, two) = (fixture.cli("one"), fixture.cli("two"));
        let known = [
            (one, fixture.home.join("gone")),
            (two, folder.clone()),
            (one, folder.clone()),
            (one, folder.clone()),
        ];
        fixture.projects().recovered("a1", one, &folder);
        fixture.projects().unused(known);
        assert_eq!(fixture.calls("one"), ["end, other runs: 1"]);
        assert_eq!(fixture.calls("two"), ["end, other runs: 0"]);
        fixture.projects().released("a1");
        assert_eq!(fixture.calls("one"), ["end, other runs: 0"]);
    }
}
