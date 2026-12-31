//! An isolated Facade home whose processes and files are cleaned up after each test.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use facade_base::process::ProcessIdentity;
use serde_json::{Value, json};

use crate::*;

/// What keeps a test's agents inside the test: the test's `PATH`, home and CLI settings folders,
/// and the test's folder.
#[derive(Clone, Debug)]
pub struct Isolation {
    /// [`TestHome::isolating_env`].
    pub env: Vec<(&'static str, String)>,
    folder: PathBuf,
}

impl Isolation {
    /// Whether `value` for variable `name` keeps a process inside the test: a `PATH` of the
    /// programs under test, the system's folders and folders of the test's own, and a home or
    /// settings folder inside the test's folder.
    pub fn keeps_inside(&self, name: &str, value: &str) -> bool {
        let inside = |folder: &str| Path::new(folder).starts_with(&self.folder);
        match name {
            "PATH" => {
                let allowed = self
                    .env
                    .iter()
                    .find(|(name, _)| *name == "PATH")
                    .map(|(_, path)| path.as_str())
                    .unwrap_or_default();
                value.split(PATH_SEPARATOR).all(|folder| {
                    allowed.split(PATH_SEPARATOR).any(|ok| ok == folder) || inside(folder)
                })
            }
            // A timing switch for the test's own Facade Framework, not a folder.
            "FACADE_TEST_SESSION_IDLE_MS" => true,
            _ => inside(value),
        }
    }

    /// Gives the agent of an `agent.start` or `agent.resume` call the test's variables the call
    /// does not name, and stops the test where it names one that leads outside the test. Other
    /// messages, and arguments a test malforms on purpose, pass as they are.
    pub fn apply(&self, message: &mut Value) {
        if message["method"] != "call"
            || !matches!(
                message["params"]["op"].as_str(),
                Some("agent.start" | "agent.resume")
            )
        {
            return;
        }
        let Some(args) = message["params"]["args"].as_object_mut() else {
            return;
        };
        let Some(env) = args
            .entry("env")
            .or_insert_with(|| json!({}))
            .as_object_mut()
        else {
            return;
        };
        for (name, value) in &self.env {
            match env.get(*name) {
                Some(Value::String(given)) => assert!(
                    self.keeps_inside(name, given),
                    "a test's agent must stay inside the test, but its {name} is {given}"
                ),
                Some(_) => {}
                None => drop(env.insert(name.to_string(), json!(value))),
            }
        }
    }
}

/// An agent started by `facade start`.
#[derive(Clone, Debug)]
pub struct TestAgent {
    /// The agent ID, such as `a1`.
    pub id: String,
    /// The address the start printed, such as `a1@laptop`. A bare ID or name is looked up on every
    /// reachable machine; the address names this agent alone.
    pub address: String,
    pub pid: i32,
    pub process: ProcessIdentity,
}

static HOMES: AtomicU64 = AtomicU64::new(0);

/// The settings entry of the test's shell as a custom program: [`TestHome::shell_cli`].
pub const SHELL_CLI: &str = "sh";

/// The settings entry of the fake CLI as a custom program: [`TestHome::start_plain`].
const PLAIN_CLI: &str = "plain";

/// How long a machine session stays open after its last work in a test home.
const SESSION_IDLE: std::time::Duration = std::time::Duration::from_secs(30);

/// Gives a daemon the idle delay of a shipped build instead, for a scenario whose connection has to
/// stay open by itself.
pub const SHIPPED_SESSION_IDLE: (&str, &str) = ("FACADE_TEST_SESSION_IDLE_MS", "600000");

/// What a running agent's terminal takes in the daemon: its actor's handles on it, and its run's.
pub const TERMINAL_HANDLES: usize = if cfg!(windows) { 6 + 4 } else { 2 + 1 };

/// Reads the Ref in the first line of a managed agent's background start or resume receipt.
pub fn started_ref(out: &str) -> &str {
    let line = out.lines().next().expect("a background receipt");
    let (opening, address) = line
        .rsplit_once(" (")
        .unwrap_or_else(|| panic!("expected a named agent in the receipt: {out:?}"));
    assert!(
        opening.starts_with("Started ") || opening.starts_with("Resumed "),
        "unexpected background receipt: {out:?}"
    );
    let reference = address
        .strip_suffix(") in the background.")
        .unwrap_or_else(|| panic!("expected a background receipt: {out:?}"));
    let (id, machine) = reference
        .split_once('@')
        .unwrap_or_else(|| panic!("expected a machine address: {out:?}"));
    assert!(
        !machine.is_empty() && !machine.starts_with("id:") && !machine.contains(['@', '\r', '\n']),
        "unexpected machine selector: {out:?}"
    );
    assert!(
        id.strip_prefix('a').is_some_and(
            |number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        ),
        "unexpected start output: {out:?}"
    );
    reference
}

/// The machine-local ID in a background start or resume receipt.
pub fn started_id(out: &str) -> String {
    started_ref(out).split_once('@').unwrap().0.to_string()
}

/// A table that a `facade` command printed: its header's labels, and each row's cells, split where
/// the header's columns begin. Every cell is padded to its column and three spaces part the columns,
/// so a column begins where a header label follows three spaces.
#[derive(Clone, Debug)]
pub struct Table {
    pub header: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

impl Table {
    pub fn parse(text: &str) -> Table {
        let mut lines = text.lines();
        let header = lines.next().unwrap_or_default();
        let chars: Vec<char> = header.chars().collect();
        let starts: Vec<usize> = (0..chars.len())
            .filter(|&at| {
                chars[at] != ' ' && (at == 0 || (at >= 3 && chars[at - 3..at] == [' '; 3]))
            })
            .collect();
        let split = |line: &str| -> Vec<String> {
            let chars: Vec<char> = line.chars().collect();
            starts
                .iter()
                .enumerate()
                .map(|(n, &start)| {
                    let end = match starts.get(n + 1) {
                        Some(&next) => next.min(chars.len()),
                        None => chars.len(),
                    };
                    let cell: String = chars[start.min(end)..end].iter().collect();
                    cell.trim_end().to_string()
                })
                .collect()
        };
        Table {
            header: split(header),
            rows: lines.map(split).collect(),
        }
    }

    /// The cell of `row` under the header `label`.
    pub fn cell<'a>(&self, row: &'a [String], label: &str) -> &'a str {
        let at = self
            .header
            .iter()
            .position(|given| given == label)
            .unwrap_or_else(|| panic!("no column {label} in {:?}", self.header));
        row.get(at).map(String::as_str).unwrap_or_default()
    }

    /// The first row whose cell under `label` is `value`.
    pub fn row(&self, label: &str, value: &str) -> Option<&[String]> {
        self.rows
            .iter()
            .find(|row| self.cell(row, label) == value)
            .map(Vec::as_slice)
    }

    /// The cells under `label`, one per row.
    pub fn column(&self, label: &str) -> Vec<&str> {
        self.rows.iter().map(|row| self.cell(row, label)).collect()
    }
}

/// A test's isolated Facade home and cleanup guard.
pub struct TestHome {
    pub path: PathBuf,
    /// The working folder for test agents.
    pub project: PathBuf,
    /// The shared message log for this home's fake CLIs.
    pub fake_log: PathBuf,
}

impl TestHome {
    pub fn new(test: &str) -> TestHome {
        Self::with_home_name(test, "home")
    }

    /// Its parent can be used as the login home to exercise the default Facade home.
    pub fn new_default(test: &str) -> TestHome {
        Self::with_home_name(test, ".facade")
    }

    fn with_home_name(test: &str, home_name: &str) -> TestHome {
        facade_base::test_support::reject_live_home();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or_default();
        let n = HOMES.fetch_add(1, Ordering::Relaxed);
        // Its components again, so that a `TMPDIR` ending in `/` gives no `//` that the paths
        // Facade Framework reports would not contain.
        let base = std::env::temp_dir()
            .components()
            .collect::<std::path::PathBuf>()
            .join(format!("fcs-{test}-{}-{n}-{nanos:x}", std::process::id()));
        let path = base.join(home_name);
        let project = base.join("project");
        facade_base::files::create_private_folder_all(&path)
            .expect("could not create the test Facade home");
        std::fs::create_dir_all(&project).expect("could not create the test project folder");
        if let Some(log) = std::env::var_os("FACADE_SCENARIO_HOME_LOG") {
            let mut log = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log)
                .unwrap();
            log.write_all(format!("{}\n", path.display()).as_bytes())
                .unwrap();
        }
        TestHome {
            fake_log: base.join("fake.log"),
            path,
            project,
        }
    }

    /// Installs a debug fault switch in this test home.
    pub fn fault(&self, name: &str, value: &str) {
        let mut folder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
        folder
            .recursive(true)
            .create(self.path.join("framework"))
            .unwrap();
        std::fs::write(self.path.join("framework").join(name), value).unwrap();
    }

    /// Creates a command for this Facade home, with an environment of [`PASSED_THROUGH`] and the
    /// test's own variables alone.
    pub fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        command.env_clear();
        for name in PASSED_THROUGH {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        // This test's PATH, home and CLI settings folders in place of the person's, which the
        // agents it starts get too.
        command.envs(self.isolating_env());
        command
            .env("FACADE_HOME", &self.path)
            .env("FAKECLI_LOG", &self.fake_log)
            .current_dir(&self.project);
        // A home's programs link to the test binaries: a copy in each test's home would fill the
        // Linux test volume, and macOS checks each fresh copy the first time it runs, for a second
        // or more. The tests of the copy path, which release builds take, remove the switch.
        command.env("FACADE_TEST_LINK_PROGRAMS", "1");
        // Every runner starts as many CLIs at once, whatever its cores (START-63); the tests of
        // the queue set their own limit.
        command.env("FACADE_TEST_START_LIMIT", "32");
        command
    }

    /// The folder this test owns: its Facade home, its project, and the home of its processes.
    pub fn folder(&self) -> &Path {
        self.path
            .parent()
            .expect("a test's Facade home lies in the test's folder")
    }

    /// The home of this test's processes and agents, inside the test's folder, so that no CLI reads
    /// or writes the person's settings. It holds the folders the CLIs keep their settings in.
    pub fn user_home(&self) -> PathBuf {
        let user = self.folder().join("user");
        for settings in [".config", ".claude", ".codex"] {
            std::fs::create_dir_all(user.join(settings))
                .expect("could not create the test's home folder");
        }
        user
    }

    /// Saves Claude Code session `id` of this test's project, as Claude Code saves a session whose
    /// first prompt is `prompt`, so that `facade resume` lists it.
    pub fn save_claude_session(&self, id: &str, prompt: &str) {
        let project = facade_base::files::real_path(&self.project).unwrap();
        let folder: String = project
            .to_string_lossy()
            .chars()
            .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
            .collect();
        let history = self.user_home().join(".claude/projects").join(folder);
        std::fs::create_dir_all(&history).unwrap();
        let record = json!({
            "type": "user", "sessionId": id, "cwd": project,
            "message": { "role": "user", "content": prompt },
        });
        std::fs::write(history.join(format!("{id}.jsonl")), format!("{record}\n")).unwrap();
    }

    pub(crate) fn fixture_bin(&self) -> PathBuf {
        self.folder().join("fixture-bin")
    }

    /// The `PATH` of this test's processes and agents: any fixtures installed for this home,
    /// the programs under test, then the system's folders. Real CLIs' install folders are omitted.
    pub fn test_path(&self) -> String {
        let programs = test_binaries()
            .fakecli
            .parent()
            .expect("the programs' folder")
            .display()
            .to_string();
        std::iter::once(self.fixture_bin())
            .filter(|folder| folder.is_dir())
            .map(|folder| folder.display().to_string())
            .chain(std::iter::once(programs))
            .chain(system_folders())
            .collect::<Vec<_>>()
            .join(PATH_SEPARATOR)
    }

    /// What keeps a process inside this test: its `PATH`, its home, and the folders the CLIs keep
    /// their settings in.
    pub fn isolating_env(&self) -> Vec<(&'static str, String)> {
        let user = self.user_home();
        let under = |settings: &str| user.join(settings).display().to_string();
        let mut env = vec![
            ("PATH", self.test_path()),
            ("HOME", user.display().to_string()),
            ("XDG_CONFIG_HOME", under(".config")),
            ("CLAUDE_CONFIG_DIR", under(".claude")),
            ("CODEX_HOME", under(".codex")),
            // The administrator's settings of Qwen Code are outside any home.
            (QWEN_SETTINGS, under(".qwen/administrator.json")),
            // Machine sessions close after 30 idle seconds here, not the shipped ten minutes, so
            // the tests of the idle close stay quick.
            (
                "FACADE_TEST_SESSION_IDLE_MS",
                SESSION_IDLE.as_millis().to_string(),
            ),
        ];
        env.extend(home_variables(&user));
        env
    }

    /// What keeps the agents this test starts through the protocol inside it.
    pub fn isolation(&self) -> Isolation {
        Isolation {
            env: self.isolating_env(),
            folder: self.folder().to_path_buf(),
        }
    }

    pub fn run_facade(&self, args: &[&str]) -> Output {
        self.command(&test_binaries().facade)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .expect("could not run facade")
    }

    /// Runs `facade <args>`, requires success, and returns stdout.
    pub fn run_facade_ok(&self, args: &[&str]) -> String {
        let output = self.until_started(|| self.run_facade(args));
        assert!(
            output.status.success(),
            "facade {args:?} failed: {}{}",
            stdout(&output),
            stderr(&output)
        );
        stdout(&output)
    }

    /// Runs a `facade` command again while it says the daemon is still starting, or did not start,
    /// within its 10 seconds: a daemon starting on a loaded machine can take longer, the command
    /// did nothing, and the next one finds that daemon. Tests of what such a command says run it
    /// once, with `run_facade`.
    fn until_started(&self, mut run: impl FnMut() -> Output) -> Output {
        let until = std::time::Instant::now() + LOADED_TIMEOUT;
        loop {
            let output = run();
            let starting = [
                "Facade Framework is still starting",
                "The Facade Framework service did not start within",
            ]
            .iter()
            .any(|said| stderr(&output).contains(said));
            if output.status.success() || !starting || std::time::Instant::now() >= until {
                return output;
            }
        }
    }

    /// Starts a fake CLI agent in the background.
    pub fn start_fake(&self, name: &str) -> TestAgent {
        self.start_fake_with(name, &[])
    }

    /// Starts a fake CLI agent with extra environment variables, such as `FAKECLI_NAME`. Facade Framework
    /// starts only the CLIs a machine's settings list, so it starts the test CLI by its rule.
    pub fn start_fake_with(&self, name: &str, env: &[(&str, &str)]) -> TestAgent {
        self.start_named_fake(name, env)
    }

    /// Lists `program` in this home's settings as the custom program `name`, keeping what the
    /// settings file has. Facade Framework starts only the CLIs a machine's settings list; a custom program
    /// runs as it is, without a rule, Facade Framework's tools or a session.
    pub fn add_custom_cli(&self, name: &str, program: &Path) {
        self.add_custom_cli_with(name, program, &[]);
    }

    /// [`TestHome::add_custom_cli`], with the words its entry gives the program every start.
    pub fn add_custom_cli_with(&self, name: &str, program: &Path, args: &[&str]) {
        self.add_cli(
            name,
            json!({ "type": "custom", "program": program, "args": args }),
        );
    }

    /// Sets the entry for `name` to `entry` in this home's `facade.json`, preserving the other
    /// settings.
    fn add_cli(&self, name: &str, entry: Value) {
        let file = self.path.join("facade.json");
        let mut settings: Value = match std::fs::read_to_string(&file) {
            // The commented template Facade Framework writes where the file was missing sets nothing.
            Ok(text) if text == facade_drivers::catalog().settings_template() => json!({}),
            Ok(text) => serde_json::from_str(&text).expect("the test's facade.json is JSON"),
            Err(_) => json!({}),
        };
        settings["clis"][name] = entry;
        std::fs::write(
            &file,
            format!("{}\n", serde_json::to_string_pretty(&settings).unwrap()),
        )
        .unwrap();
    }

    /// The custom program `sh`, the test's shell, for an agent that runs a script: `facade start
    /// sh -c <script>`.
    pub fn shell_cli(&self) -> &'static str {
        self.add_custom_cli(SHELL_CLI, &shell());
        SHELL_CLI
    }

    /// Starts the fake CLI by its rule's name, `fake`, which finds `facade-fakecli` on the test
    /// programs' `PATH`.
    pub fn start_named_fake(&self, name: &str, env: &[(&str, &str)]) -> TestAgent {
        let mut env = env.to_vec();
        let path = self.path_with_test_programs();
        env.push(("PATH", &path));
        self.start_in_background(name, "fake", &env)
    }

    /// Starts the fake CLI with the rules for `cli` and uses `cli` as the agent's name.
    pub fn start_as(&self, cli: &str, env: &[(&str, &str)]) -> TestAgent {
        let program = &test_binaries().fakecli;
        self.add_cli(cli, json!({ "type": cli, "program": program }));
        self.start_in_background(cli, cli, env)
    }

    /// Starts `count` fake CLIs as a custom program, without a rule and so without an MCP server, and
    /// waits until each drew its input. Returns their IDs.
    pub fn start_plain(&self, count: usize) -> Vec<String> {
        self.add_custom_cli(PLAIN_CLI, &test_binaries().fakecli);
        let mut wire = connect(self);
        let agents: Vec<String> = (0..count)
            .map(|_| {
                let started = wire.call_ok(
                    "agent.start",
                    json!({
                        "cli": PLAIN_CLI, "folder": self.project,
                        "size": { "cols": 80, "rows": 24 },
                    }),
                );
                let id = started["agent"]["reference"]["agent_id"].as_str();
                id.expect("a started agent").to_string()
            })
            .collect();
        for agent in &agents {
            assert!(wait_for_screen_text(self, agent, "❯"), "{agent} drew");
        }
        agents
    }

    /// The handles the daemon holds open.
    pub fn daemon_handles(&self) -> usize {
        open_handles(self.daemon_pid().expect("a running daemon"))
    }

    /// Waits until the daemon holds at most `most` handles open: its threads end seconds after their
    /// last work. A client of the test's keeps the daemon from ending meanwhile.
    #[track_caller]
    pub fn expect_daemon_handles(&self, most: usize) {
        let _client = connect(self);
        let mut open = 0;
        assert!(
            wait_until(LOADED_TIMEOUT, || {
                open = self.daemon_handles();
                open <= most
            }),
            "{open} handles stay open, {} more than were to be",
            open - most
        );
    }

    /// The folder of agent `id`'s run.
    pub fn run_folder(&self, id: &str) -> PathBuf {
        facade_kernel::interface::session::run_folder(&self.path.join("framework/runs"), id)
            .expect("the agent has one run folder")
    }

    /// The names in the folder of agent `id`'s run, in order.
    pub fn run_files(&self, id: &str) -> Vec<String> {
        let entries = std::fs::read_dir(self.run_folder(id)).unwrap();
        let mut names: Vec<String> = entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Waits until the folder of agent `id`'s ended run holds `files` alone.
    #[track_caller]
    pub fn expect_run_files(&self, id: &str, files: &[&str]) {
        assert!(
            wait_until(LOADED_TIMEOUT, || self.run_files(id) == files),
            "{id}'s run keeps {:?}\n{}",
            self.run_files(id),
            self.daemon_log()
        );
    }

    /// `facade`, run with an empty home folder of the test's own, so that no CLI settings of the
    /// person running the tests are read.
    pub fn facade_in_an_empty_home(&self) -> Command {
        let own = self.project.parent().unwrap().join("home");
        std::fs::create_dir_all(&own).unwrap();
        let mut command = self.command(&test_binaries().facade);
        command
            .env("HOME", &own)
            .env("XDG_CONFIG_HOME", own.join(".config"));
        command
    }

    /// This test's `PATH`, which has the folder of the programs under test first: see
    /// [`TestHome::test_path`].
    pub fn path_with_test_programs(&self) -> String {
        self.test_path()
    }

    /// Runs `facade start -d --name <name> <cli>` without a terminal and waits for the agent's input
    /// box.
    fn start_in_background(&self, name: &str, cli: &str, env: &[(&str, &str)]) -> TestAgent {
        let mut command = self.command(&test_binaries().facade);
        // Background start prints a reference; the agent keeps running.
        command
            .args(["start", "-d", "--name", name, cli])
            .stdin(Stdio::null());
        for (key, value) in env {
            command.env(key, value);
        }
        let output = self.until_started(|| command.output().expect("could not run facade"));
        assert!(
            output.status.success(),
            "facade start {name} failed: {}{}",
            stdout(&output),
            stderr(&output)
        );
        let agent = self.started_agent(&stdout(&output));
        // Allow up to 30 seconds for parallel tests on a busy machine; return as soon as the
        // condition holds. The address names this agent where a connected machine has one of the
        // same name or ID.
        assert!(
            wait_until(secs(30), || self.screen(&agent.address).contains("❯")),
            "{name} did not draw its input box: {}",
            self.screen(&agent.address)
        );
        agent
    }

    /// The active roster and its machine query outcomes.
    pub fn agent_list(&self) -> Value {
        connect(self).call_ok("agent.list", json!({}))
    }

    pub fn listed_agent(&self, name: &str) -> Option<Value> {
        let listed = self.agent_list();
        listed["agents"]
            .as_array()?
            .iter()
            .find(|agent| agent["name"] == name)
            .cloned()
    }

    /// Starts with a first message from the terminal caller.
    pub fn start_with_prompt(
        &self,
        name: &str,
        cli: &str,
        prompt: &str,
        overrides: &[(&str, &str)],
    ) -> Value {
        // Forward the same isolated environment the Shell start sent, including the system
        // variables the fake coding CLI's subprocesses need.
        let mut command = self.command(&test_binaries().facade);
        command.envs(overrides.iter().copied());
        let env = command
            .get_envs()
            .filter_map(|(name, value)| Some((name.to_str()?, value?.to_str()?)))
            .collect::<std::collections::BTreeMap<_, _>>();
        connect(self).call(
            "agent.start",
            json!({
                "name": name, "cli": cli, "prompt": prompt, "folder": self.project,
                "env": env, "size": { "cols": 120, "rows": 30 },
            }),
        )
    }

    // MSG-39. Use one Backspace per character of an ordinary typed line.
    // Ctrl+C and deleting a paste both leave an uncertain edit.
    pub fn erase_typed(&self, to: &str, draft: &str) {
        assert!(self.screen(to).contains(draft));
        crate::type_raw(
            &mut connect(self),
            to,
            &"\x7f".repeat(draft.chars().count()),
        );
    }

    // MSG-41. After a restart only the flag survives: the line is uncertain, and the next
    // symbol checks it. Clear the person's text so that no message waits behind it.
    pub fn release_recovered_draft(&self, to: &str, draft: &str) {
        assert!(wait_until(secs(10), || self.screen(to).contains(draft)));
        self.run_facade_ok(&["type", to, "--key", "Ctrl+C"]);
        assert!(wait_until(secs(10), || !self.screen(to).contains(draft)));
        assert!(!self.submitted_messages().iter().any(|s| s.contains(draft)));
    }

    pub fn inspect_agent(&self, target: &str) -> Value {
        connect(self).call_ok("agent.inspect", json!({ "target": target }))
    }

    pub fn remove_agent(&self, target: &str) {
        connect(self).call_ok("agent.remove", json!({ "target": target }));
    }

    /// The agent named in the background start or resume receipt, and the
    /// process its record names.
    pub fn started_agent(&self, out: &str) -> TestAgent {
        let id = started_id(out);
        let address = started_ref(out).to_string();
        let record = self
            .agent_record(&id)
            .unwrap_or_else(|| panic!("{id} is not listed"));
        let process = process_of(&record);
        TestAgent {
            id,
            address,
            pid: process.pid as i32,
            process,
        }
    }

    /// The record of the agent with this ID, from the `agents` topic.
    pub fn agent_record(&self, id: &str) -> Option<Value> {
        self.agents()
            .into_iter()
            .find(|agent| agent["reference"]["agent_id"] == id)
    }

    /// The table `facade list` prints.
    pub fn list_table(&self) -> Table {
        Table::parse(&self.run_facade_ok(&["list"]))
    }

    /// The State `facade list` shows for the named agent, if it is listed.
    pub fn list_state(&self, name: &str) -> Option<String> {
        let table = self.list_table();
        let row = table.row("Name", name)?;
        Some(table.cell(row, "State").to_string())
    }

    pub fn screen(&self, agent: &str) -> String {
        stdout(&self.run_facade(&["screen", agent]))
    }

    /// MSG-35. Observing a CLI submission can precede the daemon's receipt.
    /// Reading the inbox to check would itself deliver a message.
    pub fn wait_for_terminal_delivery(&self, number: i64) {
        let store = rusqlite::Connection::open(self.path.join("framework/facade.db")).unwrap();
        assert!(
            wait_until(secs(10), || store
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM messages WHERE number = ?1 \
             AND status = 'success' AND delivered_via = 'terminal')",
                    [number],
                    |row| row.get::<_, bool>(0)
                )
                .unwrap()),
            "m{number} has no terminal receipt"
        );
    }

    /// Reads submitted fake CLI messages in log order.
    pub fn submitted_messages(&self) -> Vec<String> {
        std::fs::read_to_string(&self.fake_log)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter_map(|entry| entry["text"].as_str().map(str::to_string))
            .collect()
    }

    /// The PID of the daemon that answers `hello`, if one does. It starts nothing. To tell two daemons
    /// apart, use [`TestHome::daemon`].
    pub fn daemon_pid(&self) -> Option<i32> {
        self.hello_result()
            .and_then(|hello| hello["pid"].as_i64())
            .map(|pid| pid as i32)
    }

    /// The daemon that answers `hello`, if one does, as its lock records it. It starts nothing. On
    /// Windows the next daemon can have the same PID; its birth value still differs.
    pub fn daemon(&self) -> Option<ProcessIdentity> {
        let answers = self.daemon_pid()?;
        let (pid, birth) = self.lock_record("daemon")?;
        (pid == answers).then_some(ProcessIdentity {
            pid: pid as u32,
            birth,
        })
    }

    /// Finds this test's processes: those whose environment selects its Facade home, and those
    /// of its folder ([`processes_in`]).
    pub fn processes(&self) -> Vec<i32> {
        processes_with("FACADE_HOME", &self.path)
            .into_iter()
            .chain(self.path.parent().map(processes_in).unwrap_or_default())
            .filter(|pid| *pid != std::process::id() as i32)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// The process ID and birth value recorded in `framework/<service>.lock`, if the record is complete.
    pub fn lock_record(&self, service: &str) -> Option<(i32, String)> {
        let text =
            std::fs::read_to_string(self.path.join(format!("framework/{service}.lock"))).ok()?;
        let record: Value = serde_json::from_str(text.trim()).ok()?;
        Some((
            record["pid"].as_i64()? as i32,
            record["birth"].as_str()?.to_string(),
        ))
    }

    /// The keeper socket for this Facade home.
    pub fn keeper_socket(&self) -> PathBuf {
        facade_base::paths::keeper_socket_for(&self.path)
            .expect("could not locate the socket folder")
    }

    /// The daemon socket for this Facade home.
    pub fn daemon_socket(&self) -> PathBuf {
        facade_base::paths::daemon_socket_for(&self.path)
            .expect("could not locate the socket folder")
    }
}

impl TestHome {
    /// Stops all processes belonging to this Facade home, preserving its files.
    pub fn kill_home_processes(&self) {
        // Pause the processes before killing them so they cannot react to each other's exits.
        // Repeat until no processes remain, including those started during cleanup.
        for _ in 0..10 {
            let processes = self.processes();
            let identities: Vec<_> = processes.iter().map(|pid| process_identity(*pid)).collect();
            if processes.is_empty() {
                break;
            }
            for pid in &processes {
                pause_process(*pid);
            }
            for pid in &processes {
                kill_process(*pid);
            }
            wait_until(secs(3), || {
                identities.iter().all(|identity| !alive(identity))
            });
        }
    }
}

impl Drop for TestHome {
    fn drop(&mut self) {
        self.kill_home_processes();
        // Remove sockets left by killed processes.
        let _ = std::fs::remove_file(self.keeper_socket());
        let _ = std::fs::remove_file(self.daemon_socket());
        facade_base::ssh::remove_ssh_control_dir(&self.path);
        if std::env::var_os("FACADE_SCENARIO_KEEP").is_none()
            && let Some(base) = self.path.parent()
        {
            let _ = std::fs::remove_dir_all(base);
        }
    }
}

impl TestHome {
    /// Reads daemon details from hello, or None if no daemon responds.
    pub fn hello_result(&self) -> Option<Value> {
        let stream = facade_base::sockets::ClientSocket::connect(self.daemon_socket()).ok()?;
        stream.set_read_timeout(Some(secs(5))).ok()?;
        let mut writer = stream.try_clone().ok()?;
        let mut reader = BufReader::new(stream);
        let hello = json!({
            "jsonrpc": "2.0", "id": 1, "method": "hello",
            "params": { "api_versions": DAEMON_API_VERSIONS, "build": "test", "kind": "terminal" },
        });
        writer.write_all(format!("{hello}\n").as_bytes()).ok()?;
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let response: Value = serde_json::from_str(&line).ok()?;
        response
            .get("result")
            .filter(|hello| hello["api_version"] == 1)
            .cloned()
    }

    /// The keeper PID reported by the daemon.
    pub fn keeper_pid(&self) -> Option<i32> {
        self.hello_result()
            .and_then(|status| status["keeper"]["pid"].as_i64())
            .map(|pid| pid as i32)
    }

    /// The complete agent list from the `agents` topic.
    pub fn agents(&self) -> Vec<Value> {
        let mut wire = DaemonTestClient::open(self);
        let welcome = wire.hello("terminal", DAEMON_API_VERSIONS, json!({}));
        assert_eq!(welcome["result"]["api_version"], 1, "{welcome}");
        let watching = wire.request("watch", json!({ "topic": "agents", "args": {} }));
        assert!(watching.get("result").is_some(), "{watching}");
        watching["result"]["snapshot"]["agents"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    /// The agent record matching this name.
    pub fn agent_from_watch(&self, name: &str) -> Option<Value> {
        self.agents()
            .into_iter()
            .find(|agent| agent["name"] == name)
    }

    /// Waits until the `agents` watch shows `process` as `ended` and `exit` as an object.
    /// The watch can show `ended` before the CLI exits if the daemon has accepted a stop (DAPI-13).
    #[track_caller]
    pub fn wait_for_agent_end(&self, name: &str) {
        assert!(
            wait_until(LOADED_TIMEOUT, || self.agent_from_watch(name).is_some_and(
                |agent| agent["process"] == "ended" && agent["exit"].is_object()
            )),
            "{name} did not end"
        );
    }

    /// The keeper log content.
    pub fn keeper_log(&self) -> String {
        std::fs::read_to_string(self.path.join("framework/logs/keeper.log")).unwrap_or_default()
    }

    /// The daemon log content, from every daemon of this Facade home.
    pub fn daemon_log(&self) -> String {
        std::fs::read_to_string(self.path.join("framework/logs/daemon.log")).unwrap_or_default()
    }

    /// How many daemons of this home a relay of agent `id` connected to: each logs the first
    /// connection of a run (START-44).
    pub fn relay_connections(&self, id: &str) -> usize {
        let connected = format!("#{id}: its Facade server connected ");
        self.daemon_log().matches(&connected).count()
    }

    /// Waits until a relay of the agent named `name` has connected to a daemon.
    #[track_caller]
    pub fn wait_for_relay(&self, name: &str) {
        let connected = || {
            self.agent_from_watch(name).is_some_and(|agent| {
                let id = agent["reference"]["agent_id"].as_str();
                id.is_some_and(|id| self.relay_connections(id) > 0)
            })
        };
        assert!(
            wait_until(LOADED_TIMEOUT, connected),
            "no relay of {name} connected: {:?}\n{}",
            self.agent_from_watch(name),
            self.daemon_log()
        );
    }

    /// Starts the daemon with extra environment variables, which the keeper it starts and every
    /// later daemon inherit, and waits for it to answer.
    pub fn start_facade_with(&self, env: &[(&str, &str)]) {
        let mut command = self.command(&test_binaries().facade);
        command.args(["daemon", "--detach"]).stdin(Stdio::null());
        for (key, value) in env {
            command.env(key, value);
        }
        let output = command.output().expect("could not run facade");
        assert!(
            output.status.success(),
            "facade daemon --detach failed: {}",
            stderr(&output)
        );
        assert!(
            wait_until(LOADED_TIMEOUT, || self.hello_result().is_some()),
            "the daemon did not start"
        );
    }

    /// Kills the daemon at once and returns which process it was.
    pub fn kill_daemon(&self) -> ProcessIdentity {
        let daemon = self.daemon().expect("expected a running daemon");
        kill_process(daemon.pid as i32);
        daemon
    }

    /// Waits for a replacement daemon to respond to hello after recovery finishes, for `timeout` or
    /// as long as a loaded machine may take, whichever is longer: each caller waits for one that
    /// has to come. Returns the replacement.
    pub fn wait_for_daemon_after(
        &self,
        old: ProcessIdentity,
        timeout: std::time::Duration,
    ) -> Option<ProcessIdentity> {
        let mut found = None;
        wait_until(timeout.max(LOADED_TIMEOUT), || {
            found = self.daemon().filter(|daemon| *daemon != old);
            found.is_some()
        });
        found
    }

    /// The process IDs of the daemons the keeper started, in order, from its log.
    pub fn started_daemons(&self) -> Vec<i32> {
        self.keeper_log()
            .lines()
            .filter_map(|line| {
                line.split("started daemon ")
                    .nth(1)?
                    .split_whitespace()
                    .next()?
                    .parse()
                    .ok()
            })
            .collect()
    }
}

impl TestHome {
    /// Waits for the task-local boundary marker, without holding up the service's other tasks.
    pub fn wait_for_gate(&self, point: &str) {
        let reached = wait_until(LOADED_TIMEOUT, || {
            self.path
                .join(format!("framework/reached-{point}"))
                .exists()
        });
        // The keeper's log says whether it saw the daemon end, and when it started the next.
        assert!(
            reached,
            "did not reach {point}:\n{}\nThe keeper's log:\n{}",
            self.daemon_log(),
            self.keeper_log()
        );
    }

    pub fn release_gate(&self, point: &str) {
        std::fs::write(self.path.join(format!("framework/release-{point}")), "").unwrap();
    }

    /// Waits for both service sockets to disappear, then confirms both processes ended. Starts no
    /// service while waiting. The daemon exits after 30 idle seconds, once any machine session it
    /// has open closed after its own 30 idle seconds here, and a service removes its socket as the
    /// last thing it does: the waits leave room above both for a loaded machine.
    pub fn wait_for_idle_exit(&self) {
        assert!(
            wait_until(LOADED_TIMEOUT + SESSION_IDLE, || !socket_exists(
                &self.daemon_socket()
            ) && !socket_exists(
                &self.keeper_socket()
            )),
            "services did not exit: {}\n{}",
            self.daemon_log(),
            self.keeper_log()
        );
        for service in ["keeper", "daemon"] {
            if let Some((pid, birth)) = self.lock_record(service) {
                let identity = ProcessIdentity {
                    pid: pid as u32,
                    birth,
                };
                assert!(
                    wait_until(LOADED_TIMEOUT, || !alive(&identity)),
                    "{service} still runs after its socket disappeared"
                );
            }
        }
    }
}

/// Installs a stand-in for `cli` in `bin`. It writes one argument per line and moves the completed
/// file to `argv` so a test never reads a partial list. It then writes a blank line every half
/// second to prompt the daemon to check the session file.
pub fn stand_in(bin: &Path, cli: &str, argv: &Path) {
    let script = format!(
        "#!/bin/sh\nfor arg in \"$@\"; do printf '%s\\n' \"$arg\"; done > '{0}.part'\nmv \
         '{0}.part' '{0}'\nwhile echo; do sleep 0.5; done\n",
        argv.display()
    );
    install_script(bin, cli, &script);
}

/// The arguments a stand-in that writes `argv` started with. The file goes, for the next start.
pub fn arguments(argv: &Path) -> Vec<String> {
    assert!(
        wait_until(LOADED_TIMEOUT, || argv.exists()),
        "the stand-in did not start"
    );
    let args = std::fs::read_to_string(argv)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    std::fs::remove_file(argv).unwrap();
    args
}

/// Kills the daemon, as a crash would, and waits for the next daemon the keeper starts.
pub fn crash(home: &TestHome) {
    let old = home.kill_daemon();
    home.wait_for_daemon_after(old, secs(30))
        .expect("the keeper starts the next daemon");
}

/// Submits `text` with Enter, as `facade type --enter` does.
pub fn submit(home: &TestHome, name: &str, text: &str) {
    home.run_facade_ok(&["type", name, text, "--enter"]);
}

/// The copyable address Facade Framework gives the agent with this ID, such as `a1@host`.
pub fn address(home: &TestHome, id: &str) -> String {
    home.agent_record(id).expect("the agent is recorded")["address"]
        .as_str()
        .expect("an address")
        .to_string()
}

#[cfg(test)]
mod tests {
    use crate::{TestHome, socket_exists};

    /// Cleanup must remove both sockets, including when processes were still running.
    #[test]
    fn a_test_home_s_end_removes_its_sockets() {
        let (keeper, daemon) = {
            let home = TestHome::new("socketsdrop");
            home.start_fake("w1");
            assert!(socket_exists(&home.keeper_socket()) && socket_exists(&home.daemon_socket()));
            (home.keeper_socket(), home.daemon_socket())
        };
        assert!(
            !socket_exists(&keeper) && !socket_exists(&daemon),
            "sockets remain after Facade home cleanup: keeper {} daemon {}",
            socket_exists(&keeper),
            socket_exists(&daemon)
        );
    }
}
