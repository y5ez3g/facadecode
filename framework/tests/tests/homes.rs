//! Several Facade homes on one computer: each has its own services, and its agents' hooks, tools and
//! commands reach no other's.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use facade_base::process::ProcessIdentity;
use facade_scenarios::serde_json::{self, Value, json};
use facade_scenarios::*;

const CLIS: [&str; 14] = [
    "claude", "codex", "agy", "muse", "opencode", "pi", "devin", "grok", "kiro-cli", "qoder",
    "omp", "copilot", "kimi", "qwen",
];

/// A Facade home whose agents run in `project`.
struct Side<'a> {
    home: &'a TestHome,
    project: &'a Path,
    path: String,
}

/// A run of `cli`, with what its process was given.
struct Run {
    cli: &'static str,
    name: String,
    id: String,
    process: ProcessIdentity,
    args: Vec<String>,
    env: BTreeMap<String, String>,
}

impl<'a> Side<'a> {
    fn new(home: &'a TestHome, project: &'a Path) -> Self {
        std::fs::write(home.path.join("facade.json"), r#"{"yolo":true}"#).unwrap();
        let programs = home.folder().join("programs");
        for cli in CLIS {
            install_program(&programs, cli, &test_binaries().fakecli);
        }
        let path = format!("{}{PATH_SEPARATOR}{}", programs.display(), home.test_path());
        Side {
            home,
            project,
            path,
        }
    }

    fn start(&self, cli: &'static str, name: &str) -> Run {
        let captured = self.home.folder().join(format!("{name}.args"));
        let started = self
            .home
            .command(&test_binaries().facade)
            .current_dir(self.project)
            .env("PATH", &self.path)
            .env("FAKECLI_ARGS", &captured)
            .args(["start", "-d", "--name", name, cli])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(started.status.success(), "{cli}: {}", stderr(&started));
        let mut args = None;
        assert!(
            wait_until(LOADED_TIMEOUT, || {
                args = std::fs::read(&captured)
                    .ok()
                    .and_then(|text| serde_json::from_slice(&text).ok());
                args.is_some()
            }),
            "{cli} did not start"
        );
        let agent = self.home.agent_from_watch(name).unwrap();
        let process = process_identity(agent["pid"].as_i64().unwrap() as i32);
        let env = facade_base::process::environment(&process)
            .unwrap()
            .expect("the CLI runs");
        Run {
            cli,
            name: name.into(),
            id: agent["reference"]["agent_id"].as_str().unwrap().into(),
            process,
            args: args.unwrap(),
            env,
        }
    }

    fn launcher(&self) -> PathBuf {
        self.home
            .path
            .join("framework")
            .join("bin")
            .join(program_name("facade"))
    }

    /// The files the run was given: in its own folder, and those the project's runs share.
    fn files(&self, run: &Run) -> Vec<PathBuf> {
        let mut files = files_under(&self.home.path.join("framework/runs").join(&run.id));
        let shared = match run.cli {
            "devin" => ".devin",
            "grok" => ".grok",
            "kiro-cli" => ".kiro",
            "kimi" => ".kimi-code",
            _ => return files,
        };
        files.extend(files_under(&self.project.join(shared)));
        files
    }

    /// Facade Framework's server as the run's CLI reads it, `{ command, args, env }`.
    fn entry(&self, run: &Run) -> Value {
        let after = |prefix: &str| {
            (run.args.iter().find_map(|word| word.strip_prefix(prefix)))
                .unwrap_or_else(|| panic!("{} has no {prefix}: {:?}", run.cli, run.args))
        };
        let file = |path: &Path| -> Value {
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
        };
        if let Some(native) = Native::of(run.cli) {
            let user = self.home.user_home();
            let config = native
                .mcp_settings(&run.args, &self.home.path, &user, self.project)
                .unwrap()
                .unwrap_or_else(|| panic!("{} has no server", run.cli));
            return config["mcpServers"]["facade"].clone();
        }
        match run.cli {
            "codex" => {
                let lines: Vec<&str> = (run.args.iter())
                    .filter_map(|word| word.strip_prefix("mcp_servers.facade."))
                    .collect();
                let table: toml::Table = lines.join("\n").parse().unwrap();
                serde_json::to_value(table).unwrap()
            }
            "muse" => serde_json::from_str(after("mcpServers.facade_managed=")).unwrap(),
            "opencode" => {
                let config: Value =
                    serde_json::from_str(&run.env["OPENCODE_CONFIG_CONTENT"]).unwrap();
                let server = &config["mcp"]["facade"];
                let words = server["command"].as_array().unwrap();
                json!({ "command": words[0], "args": words[1..], "env": server["environment"] })
            }
            "pi" => {
                let extension = (run.args.iter())
                    .find(|word| word.ends_with("facade-pi.mjs"))
                    .unwrap();
                let text = std::fs::read_to_string(extension).unwrap();
                let entry = text.lines().find_map(|line| {
                    (line
                        .trim()
                        .strip_prefix("pi.registerMcpServer(\"facade\", "))?
                    .strip_suffix(");")
                });
                serde_json::from_str(entry.unwrap()).unwrap()
            }
            cli => {
                let config = match cli {
                    "agy" => Path::new(option_value(&run.args, "--add-dir").unwrap())
                        .join(AGY_PLUGIN)
                        .join("mcp_config.json"),
                    "copilot" => after("--additional-mcp-config=@").into(),
                    _ => option_value(&run.args, "--mcp-config").unwrap().into(),
                };
                file(&config)["mcpServers"]["facade"].clone()
            }
        }
    }

    /// The hook commands the run was given, each for a shell.
    fn hooks(&self, run: &Run) -> Vec<String> {
        let files = self.files(run);
        let mut hooks: Vec<String> = (run.args.iter().cloned())
            .chain(files.iter().filter_map(|f| std::fs::read_to_string(f).ok()))
            .flat_map(|text| hook_lines(&text, &self.launcher()))
            .collect();
        hooks.sort();
        hooks.dedup();
        hooks
    }

    /// START-67: nothing the run was given names the `other` home, its server and hooks reach its
    /// own daemon and session file though `FACADE_HOME` names the other, and so does a command in
    /// its terminal. `session` is a session its CLI reports.
    fn keeps_to_itself(&self, run: &Run, other: &Side, names: &[&str], session: &str) {
        let cli = run.cli;
        let foreign = other.home.folder().display().to_string();
        let foreign = [foreign.replace('\\', "\\\\"), foreign];
        let given = (run.args.iter().cloned())
            .chain(
                run.env
                    .iter()
                    .map(|(name, value)| format!("{name}={value}")),
            )
            .chain(
                (self.files(run).into_iter()).filter_map(|file| std::fs::read_to_string(file).ok()),
            )
            .chain([self.entry(run).to_string()]);
        for text in given {
            assert!(
                !foreign.iter().any(|path| text.contains(path)),
                "{cli} was given the other home: {text}"
            );
        }

        let entry = self.entry(run);
        let mut relay = Command::new(entry["command"].as_str().unwrap());
        relay
            .env_clear()
            .envs(&run.env)
            .env("FACADE_HOME", &other.home.path)
            .args((entry["args"].as_array().unwrap().iter()).map(|word| word.as_str().unwrap()));
        for (name, value) in entry["env"].as_object().into_iter().flatten() {
            let value = value.as_str().unwrap();
            // Muse Code and Grok Build fill a reference from their own environment.
            let reference = value.strip_prefix("${").and_then(|v| v.strip_suffix('}'));
            relay.env(name, reference.map_or(value, |name| &run.env[name]));
        }
        let mut tools = McpTestClient::spawn(self.home, relay);
        let reply = tools.call("list_agents", json!({}));
        assert_eq!(reply["status"], "success", "{cli}: {reply}");
        let mut listed: Vec<&str> = (reply["data"]["agents"].as_array().unwrap().iter())
            .filter(|agent| agent["type"] == "managed")
            .map(|agent| agent["name"].as_str().unwrap())
            .collect();
        listed.sort();
        let mut own = names.to_vec();
        own.sort();
        assert_eq!(listed, own, "{cli}'s tools reach its own daemon");

        let shell = Command::new(self.launcher())
            .env_clear()
            .envs(&run.env)
            .current_dir(self.project)
            .args(["list", "--local"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(shell.status.success(), "{cli}: {}", stderr(&shell));
        let table = Table::parse(&stdout(&shell));
        let mut listed = table.column("Name");
        listed.sort();
        assert_eq!(listed, own, "a command in {cli}'s terminal");

        self.hooks_keep_to_it(run, other, session);
    }

    fn hooks_keep_to_it(&self, run: &Run, other: &Side, session: &str) {
        let cli = run.cli;
        // Kiro reports no other form.
        let session = match cli {
            "kiro-cli" => &format!("sess_{session}"),
            _ => session,
        };
        let own = self.home.path.display().to_string();
        let sessions = |side: &Side| -> Vec<(PathBuf, Vec<u8>)> {
            (files_under(&side.home.path.join("framework/runs")).into_iter())
                .filter(|file| file.file_name().is_some_and(|name| name == "session"))
                .map(|file| (file.clone(), std::fs::read(file).unwrap()))
                .collect()
        };
        let before = sessions(other);
        let mut commands: Vec<(String, Command)> = (self.hooks(run).into_iter())
            .map(|hook| {
                let command = hook_shell(self.home, cli, &hook);
                (hook, command)
            })
            .collect();
        // Qoder and Qwen Code run a program with arguments, not a shell's command.
        let settings = match cli {
            "qoder" => option_value(&run.args, "--settings"),
            "qwen" => run.env.get(QWEN_SETTINGS).map(String::as_str),
            _ => None,
        };
        if let Some(settings) = settings {
            for words in start_programs(Path::new(settings), &self.home.path).unwrap() {
                let mut command = Command::new(&words[0]);
                command.args(&words[1..]);
                commands.push((words.join(" "), command));
            }
        }
        // The first three report their session from an extension, which writes the run's own file.
        // Kimi Code reports it in the terminal.
        assert_eq!(
            commands.is_empty(),
            matches!(cli, "pi" | "opencode" | "omp" | "kimi"),
            "{cli}'s hooks"
        );
        for (hook, mut command) in commands {
            #[cfg(windows)]
            let text = powershell_script(&hook).unwrap_or_else(|| hook.clone());
            #[cfg(unix)]
            let text = hook.clone();
            assert!(
                text.contains("--home") && text.contains(&own),
                "{cli}'s hook names its home: {text}"
            );
            // Grok Build's hook works only below the run's own CLI process (LIFE-48).
            if cli == "grok" {
                continue;
            }
            command
                .env_clear()
                .envs(&run.env)
                .env("MUSE_SESSION_ID", session)
                .current_dir(self.project)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            // A hook that names no file goes by its run's environment, where another home's path
            // makes it another home's run. A CLI can leave the variable out.
            match text.contains(&run.id_folder(self.home)) {
                true => command.env("FACADE_HOME", &other.home.path),
                false => command.env_remove("FACADE_HOME"),
            };
            let mut child = command.spawn().unwrap();
            let input = if cli == "agy" {
                resume::antigravity_start(session, session)
            } else {
                json!({
                    "hook_event_name": "SessionStart", "session_id": session, "source": "startup",
                })
            };
            let _ = child
                .stdin
                .take()
                .unwrap()
                .write_all(input.to_string().as_bytes());
            let output = child.wait_with_output().unwrap();
            assert!(
                output.status.success(),
                "{cli}'s hook {text}: {}",
                stderr(&output)
            );
            if text.contains("session-start") {
                let file = resume::session_file(self.home, &run.id);
                let recorded = std::fs::read_to_string(file).unwrap();
                assert!(
                    recorded.contains(session),
                    "{cli}'s hook {text}: {recorded}"
                );
            }
        }
        assert_eq!(sessions(other), before, "{cli}'s hooks left the other home");
        for side in [self, other] {
            let log = side.home.path.join("framework/logs/hook.log");
            assert!(!log.exists(), "{cli}: {}", log.display());
        }
    }

    /// Stops the home's agents and waits until its services have ended by themselves.
    fn stop(&self) {
        self.home.run_facade_ok(&["stop", "--local"]);
        self.home.wait_for_idle_exit();
        assert!(
            wait_until(secs(10), || self.home.processes().is_empty()),
            "left running: {:?}",
            self.home.processes()
        );
    }
}

impl Run {
    /// How a path into this run's folder begins.
    fn id_folder(&self, home: &TestHome) -> String {
        let runs = home.path.join("framework").join("runs").join(&self.id);
        runs.display().to_string()
    }
}

fn names(runs: &[Run]) -> Vec<&str> {
    runs.iter().map(|run| run.name.as_str()).collect()
}

/// The files in the person's folder of `home`, apart from the caches that Windows PowerShell keeps
/// there once it has run a hook.
fn person_s_files(home: &TestHome) -> Vec<PathBuf> {
    let user = home.user_home();
    let caches = user.join("AppData").join("Local").join("Microsoft");
    let mut files = files_under(&user);
    files.retain(|file| !file.starts_with(&caches));
    files.sort();
    files
}

/// A session ID that no other run reports.
fn session(number: usize) -> String {
    format!("96da4482-2bae-4a45-b193-{number:012x}")
}

/// START-67: two homes run every CLI at the same time. The tools, hooks and commands of each run
/// reach its own home alone. When one home stops, the other goes on, and what both leave lies in
/// their homes.
#[test]
fn start_67_two_homes_run_every_cli_without_reaching_each_other() {
    let homes = [TestHome::new("home-left"), TestHome::new("home-right")];
    let [left, right] = [&homes[0], &homes[1]].map(|home| Side::new(home, &home.project));
    let user = homes.each_ref().map(person_s_files);
    let start = |side: &Side, which: &str| -> Vec<Run> {
        CLIS.map(|cli| side.start(cli, &format!("{cli}-{which}")))
            .into()
    };
    let (lefts, rights) = (start(&left, "left"), start(&right, "right"));
    let mut reported = 0;
    for (side, runs, other) in [(&left, &lefts, &right), (&right, &rights, &left)] {
        for run in runs {
            reported += 1;
            side.keeps_to_itself(run, other, &names(runs), &session(reported));
        }
    }

    left.stop();
    for run in &rights {
        assert!(
            alive(&run.process),
            "{} ended with the other home",
            run.name
        );
        reported += 1;
        right.keeps_to_itself(run, &left, &names(&rights), &session(reported));
    }
    assert!(
        !socket_exists(&homes[0].daemon_socket()),
        "nothing in the other home woke the stopped one"
    );
    right.stop();
    for (home, user) in homes.iter().zip(user) {
        let project = files_under(&home.project);
        assert!(project.is_empty(), "left in the project: {project:?}");
        assert_eq!(person_s_files(home), user, "the person's files");
    }
}

/// SEC-42: Devin, Grok Build, Kimi Code and Kiro share one entry in a folder, which names one home.
/// The runs of a second home there get no tools and say so. They leave the entry as it is, during
/// and after their time, and a run after the first home's runs end gets its own.
#[test]
fn sec_42_a_second_home_in_a_folder_leaves_the_first_ones_entries_alone() {
    // The folder lies in neither home's own, as a test home ends every process in its folder.
    let shared = TestHome::new("home-shared");
    let homes = [TestHome::new("home-first"), TestHome::new("home-second")];
    let [first, second] = [&homes[0], &homes[1]].map(|home| Side::new(home, &shared.project));
    let clis = ["devin", "grok", "kiro-cli", "kimi"];
    let entries = || -> Vec<(PathBuf, Vec<u8>)> {
        let mut entries: Vec<_> = (files_under(&shared.project).into_iter())
            .map(|file| (file.clone(), std::fs::read(file).unwrap()))
            .collect();
        entries.sort();
        entries
    };
    let firsts = clis.map(|cli| first.start(cli, &format!("{cli}-first")));
    let placed = entries();
    assert!(placed.len() >= clis.len(), "{placed:?}");
    let seconds = clis.map(|cli| second.start(cli, &format!("{cli}-second")));
    for run in &seconds {
        let inspection = second.home.inspect_agent(&run.name);
        assert_eq!(
            inspection["agent"]["tools_state"], "unavailable",
            "{inspection}"
        );
        assert!(
            (inspection["launch_notes"].as_array().unwrap().iter())
                .any(|note| (note.as_str().unwrap())
                    .starts_with("Could not configure Facade Framework tools for this run: ")),
            "{inspection}"
        );
    }
    assert_eq!(entries(), placed, "the second home's starts");
    second.stop();
    assert_eq!(entries(), placed, "the second home's end");
    for (number, run) in firsts.iter().enumerate() {
        assert!(
            alive(&run.process),
            "{} ended with the other home",
            run.name
        );
        first.keeps_to_itself(run, &second, &names(&firsts), &session(number));
    }
    first.stop();
    assert_eq!(entries(), [], "what the first home's runs shared");

    let later = clis.map(|cli| second.start(cli, &format!("{cli}-later")));
    for (number, run) in later.iter().enumerate() {
        second.keeps_to_itself(run, &first, &names(&later), &session(number + clis.len()));
    }
    second.stop();
    assert_eq!(entries(), [], "what the second home's runs shared");
}
