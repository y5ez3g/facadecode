//! Tracks runs that still use shared project files installed by earlier versions. The driver can
//! retire those files once the last run of that CLI in the project ends.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use facade_base::files::real_path;
use facade_kernel::interface::catalog::{Catalog, Cli};
use facade_kernel::interface::project;

/// Maps each run ID to its CLI and the resolved project path.
type Usage = HashMap<String, (&'static Cli, PathBuf)>;

pub(super) struct Placed {
    usage: Mutex<Usage>,
    records: PathBuf,
}

impl Placed {
    pub(super) fn new(records: PathBuf) -> Self {
        Self {
            usage: Mutex::default(),
            records,
        }
    }

    pub(super) fn used(&self, id: &str, cli: &'static Cli, cwd: &Path) {
        if let Ok(project) = real_path(cwd) {
            let mut usage = self.usage.lock().unwrap();
            usage.insert(id.into(), (cli, project));
        }
    }

    pub(super) fn released(&self, id: &str) {
        if !self.usage.lock().unwrap().contains_key(id) {
            return;
        }
        facade_base::test_points::gate_for_test("before-placed-retire");
        let mut usage = self.usage.lock().unwrap();
        if let Some((cli, project)) = usage.remove(id) {
            self.retire(&usage, cli, &project);
        }
    }

    /// Tries every unused CLI and project pair, even if an earlier cleanup failed. The daemon runs
    /// this before accepting calls, so it reads the rules for all CLIs only if the records folder
    /// contains at least one entry.
    pub(super) fn unused(&self, catalog: &Catalog) {
        let recorded =
            fs::read_dir(&self.records).is_ok_and(|mut records| records.next().is_some());
        if !recorded {
            return;
        }
        let usage = self.usage.lock().unwrap();
        for (cli, project) in project::placed_projects(catalog, &self.records) {
            self.retire(&usage, cli, &project);
        }
    }

    fn retire(&self, usage: &Usage, cli: &Cli, folder: &Path) {
        let mut others = usage.values();
        if others.any(|(user, at)| user.name() == cli.name() && at == folder) {
            return;
        }
        let (level, text) = match project::retire_placed(cli, &self.records, folder) {
            Ok(None) => return,
            Ok(Some(why)) => ("info", why),
            Err(error) => ("warn", error),
        };
        facade_base::log::write("daemon", level, &text);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use facade_base::model::error::ErrorBody;
    use facade_kernel::interface::catalog::{self, Registration};
    use facade_kernel::interface::launch;
    use facade_kernel::interface::reading;
    use facade_kernel::interface::session;
    use serde::{Deserialize, Deserializer};
    use serde_json::json;

    use super::*;
    use facade_base::test_support::TestFolder;

    thread_local! {
        /// The number of times this test thread has read a CLI's rules.
        static READ: Cell<usize> = const { Cell::new(0) };
    }

    /// Records a project in `<records>/<name>`, and adds each call to retire it to
    /// `<records>/<name>-retired`.
    #[derive(Deserialize)]
    struct Placing {
        #[serde(deserialize_with = "counted")]
        name: String,
        fails: bool,
    }

    fn counted<'de, D: Deserializer<'de>>(name: D) -> Result<String, D::Error> {
        READ.set(READ.get() + 1);
        String::deserialize(name)
    }

    impl catalog::Program for Placing {}
    impl launch::Launch for Placing {
        fn prepare(&self, _: &launch::Run, _: &mut launch::LaunchPlan) -> Result<(), ErrorBody> {
            Ok(())
        }
    }
    impl session::Session for Placing {}
    impl reading::Reading for Placing {}

    impl project::Project for Placing {
        fn placed_projects(&self, records: &Path) -> Vec<PathBuf> {
            let project = fs::read_to_string(records.join(&self.name));
            project.into_iter().map(PathBuf::from).collect()
        }

        fn retire_placed(&self, records: &Path, _: &Path) -> Result<Option<String>, String> {
            let calls = records.join(format!("{}-retired", self.name));
            let before = fs::read_to_string(&calls).unwrap_or_default();
            fs::write(calls, before + "x").unwrap();
            if self.fails {
                return Err("in use".into());
            }
            Ok(None)
        }
    }

    /// Two CLIs that placed something in the same project. The first cannot retire it.
    struct Fixture {
        _home: TestFolder,
        catalog: &'static Catalog,
        placed: Placed,
        project: PathBuf,
    }

    impl Fixture {
        fn new(test: &str) -> Self {
            let home = TestFolder::new(test);
            let (project, records) = (home.join("project"), home.join("records"));
            fs::create_dir(&project).unwrap();
            fs::create_dir(&records).unwrap();
            let project = real_path(&project).unwrap();
            let registration = |(order, name): (u32, &'static str)| {
                fs::write(records.join(name), project.to_str().unwrap()).unwrap();
                let json = json!({
                    "format": 1,
                    "catalog": { "cli": name, "display_name": name, "order": order },
                    "program": { "name": name },
                    "launch": { "arguments": { "reserved": [] } },
                    "project": {},
                    "mcp": {},
                    "session": { "capture": "none" },
                    "typing": {},
                    "reading": {},
                    "own": { "name": name, "fails": order == 1 },
                });
                Registration::new::<Placing>(name, json.to_string().leak())
            };
            let registrations: Vec<_> = [(1, "one"), (2, "two")].map(registration).into();
            Self {
                catalog: Box::leak(Box::new(Catalog::new(registrations.leak()))),
                placed: Placed::new(records),
                project,
                _home: home,
            }
        }

        fn used(&self, id: &str, cli: &str) {
            let cli = self.catalog.get(cli).unwrap().unwrap();
            self.placed.used(id, cli, &self.project);
        }

        /// How often each CLI was asked to retire what it placed.
        fn retired(&self) -> [usize; 2] {
            ["one", "two"].map(|name| {
                let calls = self.placed.records.join(format!("{name}-retired"));
                fs::read_to_string(calls).map_or(0, |calls| calls.len())
            })
        }
    }

    #[test]
    fn only_the_last_run_of_a_cli_has_that_cli_retire_what_it_placed() {
        let fixture = Fixture::new("placed-last-run");
        fixture.used("a1", "one");
        fixture.used("a2", "two");
        fixture.used("a3", "two");
        fixture.placed.released("a2");
        fixture.placed.released("a4");
        assert_eq!(fixture.retired(), [0, 0]);
        fixture.placed.released("a3");
        assert_eq!(fixture.retired(), [0, 1]);
        fixture.placed.released("a1");
        fixture.placed.released("a1");
        assert_eq!(fixture.retired(), [1, 1]);
    }

    #[test]
    fn recovery_reads_the_rules_of_the_clis_only_for_a_record() {
        let fixture = Fixture::new("placed-no-record");
        let records = fixture.placed.records.clone();
        fs::remove_dir_all(&records).unwrap();
        fixture.placed.unused(fixture.catalog);
        fs::create_dir(&records).unwrap();
        fixture.placed.unused(fixture.catalog);
        assert_eq!(READ.get(), 0, "no folder, then an empty one");
        fs::write(records.join("one"), fixture.project.to_str().unwrap()).unwrap();
        fixture.placed.unused(fixture.catalog);
        assert_eq!((READ.get(), fixture.retired()), (2, [1, 0]));
    }

    #[test]
    fn recovery_retires_only_what_no_run_uses_and_goes_on_after_a_failure() {
        let fixture = Fixture::new("placed-recover");
        fixture.placed.unused(fixture.catalog);
        assert_eq!(fixture.retired(), [1, 1]);
        fixture.used("a1", "two");
        fixture.placed.unused(fixture.catalog);
        assert_eq!(fixture.retired(), [2, 1]);
    }
}
