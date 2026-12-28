//! The normal path of each CLI Facade Framework starts by name, with the test CLI standing in for it: it is
//! listed, gets Facade Framework's tools and instructions, takes its first message and a
//! message of any writing, reports its session, and is resumed in exactly that session, as is a
//! session saved outside Facade Framework. The stand-in reads what the run was given where its CLI reads it
//! and starts nothing when that is missing.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

const FIRST: &str = "019e4482-2bae-7a45-b193-a5664c19826a";
const OUTSIDE: &str = "019e4482-2bae-7a45-b193-a5664c19826b";
const AT: &str = "2026-11-23T00:00:00.000Z";

/// Chinese, an emoji of several code points, a combining mark, and more lines than one.
const ANY_WRITING: &str = "你好，世界 👩‍💻\ncafe\u{301} — “quoted”\n第三行 🇯🇵";

/// What a CLI's run must hold, as its CLI reads it.
struct Provider {
    cli: &'static str,
    display_name: &'static str,
    native: Native,
    /// The words of every launch.
    launch: &'static [&'static str],
    /// The words of a launch with YOLO on, and with it off.
    yolo: [&'static [&'static str]; 2],
    /// The ID of a session of the CLI's, as it spells one.
    id: fn(&str) -> String,
    /// Checks the run's tool approvals and any startup settings it was allowed to add.
    approves_only_facade: fn(&Given, Startup),
    /// Files of the person's own settings, from their home.
    own_settings: &'static [(&'static str, &'static str)],
    /// Checks that the run keeps the person's own settings, where it gives the CLI a copy.
    keeps_own_settings: fn(&Given),
    /// Saves a session of the project as the CLI does.
    save: fn(&Place, id: &str, name: &str),
}

struct Startup {
    trust_folder: bool,
    suppress_updates: bool,
}

/// Where a stand-in runs: its home, its project in that home, and the folder for temporary files.
struct Place {
    user: PathBuf,
    project: PathBuf,
    tmp: PathBuf,
}

/// What a run was given.
struct Given<'a> {
    args: &'a [String],
    home: &'a Path,
    user: &'a Path,
    project: &'a Path,
}

impl Given<'_> {
    /// The JSON file the arguments name after `option`.
    fn file(&self, option: &str) -> Value {
        let file = option_value(self.args, option).unwrap();
        facade_scenarios::serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
    }

    /// The Facade Framework server, as `mcpServers.facade`.
    fn server(&self, provider: &Provider) -> Value {
        provider
            .native
            .mcp_settings(self.args, self.home, self.user, self.project)
            .unwrap()
            .expect("the run's configuration")["mcpServers"]["facade"]
            .clone()
    }
}

const UUID: fn(&str) -> String = |id| id.to_string();

const OMP: Provider = Provider {
    cli: "omp",
    display_name: "Oh My Pi",
    native: Native::Omp,
    launch: &[],
    yolo: [
        &["--approval-mode", "yolo"],
        &["--approval-mode", "always-ask"],
    ],
    id: UUID,
    approves_only_facade: |given, _| {
        let overlay = given.file("--config");
        let mut approved: Vec<&String> = overlay["tools"]["approval"]
            .as_object()
            .unwrap()
            .keys()
            .collect();
        let mut wanted: Vec<String> = facade_tools()
            .iter()
            .map(|tool| format!("mcp__facade_managed_facade_{tool}"))
            .collect();
        approved.sort();
        wanted.sort();
        assert_eq!(approved, wanted.iter().collect::<Vec<_>>(), "{overlay}");
        let values = overlay["tools"]["approval"].as_object().unwrap();
        assert!(values.values().all(|value| value == "allow"), "{overlay}");
        assert!(
            overlay["tools"].get("approvalMode").is_none(),
            "{overlay}: the approval mode is the launch's"
        );
        assert!(overlay.get("composer").is_none(), "{overlay}");
    },
    own_settings: &[(".omp/agent/config.yml", "tools:\n  approvalMode: write\n")],
    keeps_own_settings: |_| {},
    save: |place, id, name| {
        save_omp_session(place, id, &omp_session_head(id, &place.project, name, AT));
    },
};

const DEVIN: Provider = Provider {
    cli: "devin",
    display_name: "Devin",
    native: Native::Devin,
    launch: &["--process-model", "in-process"],
    yolo: [&["--permission-mode", "dangerous"], &[]],
    id: UUID,
    approves_only_facade: |given, startup| {
        let config = given.file("--config");
        assert_eq!(
            config["permissions"],
            json!({ "allow": ["Read(docs/**)", "mcp__facade__*"], "deny": ["Exec(rm)"] }),
            "the person's own rules and Facade Framework's one"
        );
        let trust_args: Vec<_> = given
            .args
            .iter()
            .filter(|word| word.starts_with("--respect-workspace-trust"))
            .map(String::as_str)
            .collect();
        let trust = startup
            .trust_folder
            .then_some("--respect-workspace-trust=false");
        assert_eq!(trust_args.as_slice(), trust.as_slice(), "{:?}", given.args);
        assert_eq!(
            config.get("auto_update"),
            startup.suppress_updates.then_some(&json!(false)),
            "{config}"
        );
    },
    own_settings: &[
        (
            ".config/devin/config.json",
            r#"{"theme":"own","permissions":{"allow":["Read(docs/**)"],"deny":["Exec(rm)"]},"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"exit 0"}]}]}}"#,
        ),
        (
            ".config/devin/mcp_config.json",
            r#"{"mcpServers":{"own":{"command":"own-server"}}}"#,
        ),
        (".config/devin/models-example.json", "{}"),
        // A folder of another program's in the configuration folder the run stands in for.
        (".config/git/config", "[user]\n\tname = Own\n"),
    ],
    keeps_own_settings: |given| {
        let config = given.file("--config");
        assert_eq!(config["theme"], "own");
        assert_eq!(
            config["hooks"]["SessionStart"][0]["hooks"][0]["command"],
            "exit 0"
        );
    },
    save: |place, id, name| {
        let folder = place.user.join(if cfg!(windows) {
            "AppData/Local/devin"
        } else {
            ".local/share/devin"
        });
        std::fs::create_dir_all(&folder).unwrap();
        let db = rusqlite::Connection::open(folder.join("sessions.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT NOT NULL,
             title TEXT, hidden INTEGER NOT NULL DEFAULT 0, last_activity_at INTEGER NOT NULL)",
        )
        .unwrap();
        db.execute(
            "INSERT INTO sessions VALUES (?1, ?2, ?3, 0, 1795392000)",
            [id, &place.project.to_string_lossy(), name],
        )
        .unwrap();
    },
};

const QODER: Provider = Provider {
    cli: "qoder",
    display_name: "Qoder",
    native: Native::Qoder,
    launch: &[],
    yolo: [&["--permission-mode", "bypass_permissions"], &[]],
    id: UUID,
    approves_only_facade: |given, startup| {
        let servers = given.file("--mcp-config");
        assert_eq!(servers["mcpServers"].as_object().unwrap().len(), 1);
        assert_eq!(servers["mcpServers"]["facade"]["trust"], true);
        let settings = given.file("--settings");
        let permissions = startup
            .trust_folder
            .then(|| json!({ "trustDirectories": [given.project] }));
        assert_eq!(
            settings.get("permissions"),
            permissions.as_ref(),
            "{settings}"
        );
        assert_eq!(
            settings.get("general"),
            startup
                .suppress_updates
                .then_some(&json!({ "enableAutoUpdate": false })),
            "{settings}"
        );
        assert!(settings["hooks"].is_object(), "{settings}");
        let expected_keys =
            1 + usize::from(startup.trust_folder) + usize::from(startup.suppress_updates);
        assert_eq!(
            settings.as_object().unwrap().len(),
            expected_keys,
            "{settings}"
        );
    },
    own_settings: &[(
        ".qoder/settings.json",
        r#"{"permissions":{"allow":["Read"]}}"#,
    )],
    keeps_own_settings: |_| {},
    save: |place, id, name| {
        let folder: String = place
            .project
            .to_string_lossy()
            .encode_utf16()
            .map(|unit| match u8::try_from(unit) {
                Ok(byte) if byte.is_ascii_alphanumeric() => char::from(byte),
                _ => '-',
            })
            .collect();
        let folder = place.user.join(".qoder/projects").join(folder);
        std::fs::create_dir_all(&folder).unwrap();
        let user = qoder_record(id, "user", "the first prompt", &place.project);
        let answer = qoder_record(id, "assistant", "the answer", &place.project);
        let title = json!({ "type": "custom-title", "sessionId": id, "customTitle": name });
        std::fs::write(
            folder.join(format!("{id}.jsonl")),
            format!("{user}{answer}{title}\n"),
        )
        .unwrap();
    },
};

const GROK: Provider = Provider {
    cli: "grok",
    display_name: "Grok Build",
    native: Native::Grok,
    // `--no-auto-update` goes only to unattended launches.
    launch: &[],
    yolo: [
        &["--always-approve"],
        &[
            "--permission-mode",
            "default",
            "--allow",
            "MCPTool(facade__*)",
        ],
    ],
    id: UUID,
    // With YOLO off the run allows Facade Framework's own tools and no others; an unattended YOLO
    // start trusts the folder.
    approves_only_facade: |given, startup| {
        let allowed: Vec<_> = given
            .args
            .windows(2)
            .filter(|pair| pair[0] == "--allow")
            .map(|pair| pair[1].as_str())
            .collect();
        let yolo = words_found(given.args, &["--always-approve"]) == 1;
        let expected: &[&str] = if yolo { &[] } else { &["MCPTool(facade__*)"] };
        assert_eq!(allowed, expected, "{:?}", given.args);
        assert_eq!(
            words_found(given.args, &["--trust"]) == 1,
            startup.trust_folder,
            "{:?}",
            given.args
        );
    },
    own_settings: &[
        (
            ".grok/config.toml",
            "[mcp_servers.own]\ncommand = \"own-server\"\n",
        ),
        (
            ".cursor/mcp.json",
            r#"{"mcpServers":{"facade":{"command":"own-facade"}}}"#,
        ),
    ],
    keeps_own_settings: |_| {},
    save: |place, id, name| {
        save_grok_session(&place.user, id, &place.project, Some(name), true);
    },
};

const KIRO: Provider = Provider {
    cli: "kiro-cli",
    display_name: "Kiro",
    native: Native::Kiro,
    launch: &["chat", "--v3"],
    yolo: [&["--trust-all-tools"], &[]],
    id: |id| format!("sess_{id}"),
    approves_only_facade: |given, _| {
        let agent = kiro_agent(given.args, given.user, given.project)
            .unwrap()
            .unwrap();
        assert_eq!(agent["name"], "facade");
        assert_eq!(
            agent["permissions"],
            json!({ "rules": [
                { "capability": "mcp", "match": ["facade/*"], "effect": "allow" },
            ] })
        );
        assert!(agent.get("prompt").is_none(), "{agent}");
    },
    own_settings: &[
        (
            ".kiro/settings/mcp.json",
            r#"{"mcpServers":{"own":{"command":"own-server"}}}"#,
        ),
        ("project/.kiro/agents/own.json", r#"{"name":"own"}"#),
    ],
    keeps_own_settings: |_| {},
    save: |place, id, name| {
        save_kiro_session(&place.user, id, &place.project, name, None);
    },
};

/// Saves Oh My Pi session `id` of the project with the file's `head`.
fn save_omp_session(place: &Place, id: &str, head: &str) {
    // Upstream's session-paths.ts: a folder under the home is named by its path from there.
    let folder = place.user.join(".omp/agent/sessions/-project");
    std::fs::create_dir_all(&folder).unwrap();
    let user = omp_message(1, "user", "the first prompt", AT);
    let answer = omp_message(2, "assistant", "the answer", AT);
    std::fs::write(
        folder.join(format!("2026-11-23T00-00-00-000Z_{id}.jsonl")),
        format!("{head}{user}{answer}"),
    )
    .unwrap();
}

const PROVIDERS: [&Provider; 5] = [&DEVIN, &GROK, &KIRO, &QODER, &OMP];

/// The names of the tools Facade Framework gives a run.
fn facade_tools() -> Vec<String> {
    let definitions: Vec<Value> =
        facade_scenarios::serde_json::from_str(facade_base::tools::DEFINITIONS).unwrap();
    definitions
        .iter()
        .filter_map(|tool| Some(tool["name"].as_str()?.to_string()))
        .collect()
}

/// A home with the stand-in installed under the CLI's program name.
struct Stand {
    provider: &'static Provider,
    home: TestHome,
    place: Place,
    path: String,
}

impl Stand {
    fn new(provider: &'static Provider, test: &str) -> Stand {
        let home = TestHome::new(&format!("{}-{test}", provider.cli));
        let programs = home.folder().join("programs");
        install_program(&programs, provider.cli, &test_binaries().fakecli);
        let path = format!("{}{PATH_SEPARATOR}{}", programs.display(), home.test_path());
        let user = home.user_home();
        std::fs::create_dir_all(user.join("project")).unwrap();
        let place = Place {
            project: facade_base::files::real_path(&user.join("project")).unwrap(),
            tmp: home.folder().join("tmp"),
            user,
        };
        std::fs::create_dir_all(&place.tmp).unwrap();
        Stand {
            provider,
            home,
            place,
            path,
        }
    }

    fn args_file(&self) -> PathBuf {
        self.home.folder().join("stand-in.args")
    }

    fn mcp_initialize_file(&self) -> PathBuf {
        self.home.folder().join("stand-in.initialize")
    }

    fn keys_file(&self) -> PathBuf {
        self.home.folder().join("stand-in.keys")
    }

    /// The variables the stand-in and its CLI's history are read with.
    fn env(&self) -> Vec<(&'static str, String)> {
        let transcripts = self.home.folder().join("transcripts");
        std::fs::create_dir_all(&transcripts).unwrap();
        vec![
            ("PATH", self.path.clone()),
            ("HOME", self.place.user.display().to_string()),
            ("TMPDIR", self.place.tmp.display().to_string()),
            ("FAKECLI_LOOK", self.provider.cli.to_string()),
            ("FAKECLI_HINT", "ctrl+t to change".to_string()),
            ("FAKECLI_ARGS", self.args_file().display().to_string()),
            (
                "FAKECLI_MCP_INITIALIZE",
                self.mcp_initialize_file().display().to_string(),
            ),
            ("FAKECLI_TRANSCRIPTS", transcripts.display().to_string()),
            ("FAKECLI_LOG", self.home.fake_log.display().to_string()),
        ]
    }

    /// The command's isolated launch environment, supplied through the test protocol call.
    fn protocol_env(&self) -> std::collections::BTreeMap<&'static str, String> {
        let mut env = std::collections::BTreeMap::new();
        #[cfg(windows)]
        env.extend(
            PASSED_THROUGH
                .iter()
                .filter_map(|&name| std::env::var(name).ok().map(|value| (name, value))),
        );
        env.extend(self.home.isolating_env());
        env.extend(self.env());
        env
    }

    /// Starts the CLI as `ada` in the project through the protocol, its new session `session`.
    fn start(
        &self,
        session: Option<&str>,
        prompt: Option<&str>,
        (cols, rows): (u16, u16),
    ) -> Value {
        let mut env = self.protocol_env();
        if let Some(session) = session {
            env.insert("FAKECLI_SESSION", session.to_string());
        }
        let mut args = json!({
            "name": "ada", "cli": self.provider.cli, "folder": self.place.project, "env": env,
            "size": { "cols": cols, "rows": rows },
        });
        if let Some(prompt) = prompt {
            args["prompt"] = json!(prompt);
            if self.provider.native == Native::Kiro {
                args["env"]["FAKECLI_KEYS"] = json!(self.keys_file());
                // More than two 100 ms reads, within the existing one-second echo cap.
                args["env"]["FAKECLI_KIRO_SPACE_DELAY_MS"] = json!("450");
            }
        }
        let started = connect(&self.home).call("agent.start", args);
        assert!(started["result"].is_object(), "{started}");
        started["result"]["agent"].clone()
    }

    /// Runs `facade` in the project, as the person does.
    fn facade(&self, args: &[&str], more: &[(&str, &str)]) -> String {
        let output = self.run(args, more);
        assert!(
            output.status.success(),
            "facade {args:?}: {}{}",
            stdout(&output),
            stderr(&output)
        );
        stdout(&output)
    }

    fn run(&self, args: &[&str], more: &[(&str, &str)]) -> std::process::Output {
        self.home
            .command(&test_binaries().facade)
            .envs(self.env())
            .envs(more.iter().copied())
            .current_dir(&self.place.project)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    /// The arguments the stand-in was started with; the file goes, for the next start.
    fn arguments(&self) -> Vec<String> {
        let file = self.args_file();
        let mut args = None;
        assert!(
            wait_until(LOADED_TIMEOUT, || {
                args = std::fs::read_to_string(&file)
                    .ok()
                    .and_then(|text| facade_scenarios::serde_json::from_str(&text).ok());
                args.is_some()
            }),
            "the stand-in did not start: {}",
            self.home.daemon_log()
        );
        std::fs::remove_file(&file).unwrap();
        args.unwrap()
    }

    fn row_of(&self, agent: &Value) -> Value {
        let id = agent["reference"]["agent_id"].as_str().unwrap();
        self.home.agent_record(id).unwrap_or_default()
    }

    fn row(&self, name: &str) -> Value {
        self.home.agent_from_watch(name).unwrap_or_default()
    }

    /// Waits until the agent's record reads `value` at `field`.
    fn reads(&self, name: &str, field: &str, value: &str) {
        assert!(
            wait_until(secs(30), || self.row(name)[field] == value),
            "{}: {field} is not {value}: {}\n{}\n{}",
            self.provider.cli,
            self.row(name),
            self.home.screen(name),
            self.home.daemon_log()
        );
    }

    /// Sends `text` to the agent and requires that the CLI took it once, as it was written.
    fn send(&self, name: &str, text: &str) {
        let before = self.home.submitted_messages().len();
        let sent = self.run(&["send", name, text, "-w"], &[]);
        let received = sent.status.success()
            && wait_until(secs(10), || self.home.submitted_messages().len() > before);
        let taken = self.home.submitted_messages();
        assert!(
            received && taken.len() == before + 1,
            "{}: {}{}\n{taken:?}\n{}\n{}",
            self.provider.cli,
            stdout(&sent),
            stderr(&sent),
            self.home.inspect_agent(name)["input"],
            self.home.screen(name)
        );
        let (_, body) = taken[before].split_once('\n').expect("a header line");
        assert_eq!(body, format!("{text} "));
    }

    /// Checks what a launch with YOLO on or off was given, and that its tools connected through it.
    fn is_wired(&self, name: &str, args: &[String], yolo: bool, unattended: bool) {
        let provider = self.provider;
        self.reads(name, "tools_state", "available");
        let given = Given {
            args,
            home: &self.home.path,
            user: &self.place.user,
            project: &self.place.project,
        };
        let [on, off] = provider.yolo;
        let (with, without) = if yolo { (on, off) } else { (off, on) };
        assert_eq!(words_found(args, provider.launch), 1, "{args:?}");
        assert_eq!(words_found(args, with), 1, "{args:?}");
        assert!(
            without.is_empty() || words_found(args, without) == 0,
            "{args:?}"
        );
        let server = given.server(provider);
        if cfg!(windows) && matches!(provider.native, Native::Devin | Native::Grok | Native::Kiro) {
            // SEC-21, SEC-43: a fresh Windows shared entry runs the relay itself.
            let program = Path::new(server["command"].as_str().unwrap());
            assert_eq!(program.file_name().unwrap(), "facade-mcp.exe");
            assert_eq!(server["args"], json!(["--run-credential-from-env"]));
        } else {
            assert!(
                server["args"].to_string().contains("--run-credential"),
                "{}'s run has a credential of its own",
                provider.cli
            );
        }
        if matches!(provider.native, Native::Devin | Native::Kiro) {
            // The entry the runs in the project share holds no run's identity: Devin's
            // and Kiro's environment carries the run's home and credential to its launcher.
            assert!(server.get("env").is_none(), "{server}");
        } else {
            assert!(server["env"]["FACADE_HOME"].is_string());
        }
        let inspection = self.home.inspect_agent(name);
        let notes = inspection["launch_notes"].as_array().unwrap();
        let describes = |fragment: &str| {
            notes
                .iter()
                .any(|line| line.as_str().unwrap().contains(fragment))
        };
        assert!(describes("Set FACADE_HOME "), "{inspection}");
        assert!(
            describes("Configured the ") && describes(" MCP server to "),
            "{inspection}"
        );
        for word in provider.launch.iter().chain(with) {
            if word.starts_with("--") {
                assert!(describes(word), "{word}: {inspection}");
            }
        }
        if provider.native == Native::Kiro {
            assert!(
                describes("Added the shared facade agent profile at .kiro/agents/facade.json"),
                "{inspection}"
            );
        }
        if let Some(credential) = server["args"]
            .as_array()
            .and_then(|args| args.windows(2).find(|pair| pair[0] == "--run-credential"))
            .and_then(|pair| pair[1].as_str())
        {
            assert!(!describes(credential));
        }
        let initialize = self.mcp_initialize_file();
        assert!(wait_until(secs(5), || initialize.is_file()));
        let reply: Value =
            facade_scenarios::serde_json::from_str(&std::fs::read_to_string(initialize).unwrap())
                .unwrap();
        let instructions = reply["result"]["instructions"].as_str().unwrap_or_default();
        assert!(instructions.contains("Your address is "), "{reply}");
        let yolo_line = if yolo { "YOLO is on" } else { "YOLO is off" };
        assert!(instructions.contains(yolo_line), "{reply}");
        (provider.approves_only_facade)(
            &given,
            Startup {
                trust_folder: yolo && unattended,
                suppress_updates: unattended,
            },
        );
        (provider.keeps_own_settings)(&given);
    }

    /// Writes the person's own settings.
    fn write_own_settings(&self) {
        for (file, text) in self.provider.own_settings {
            let file = self.own_settings_file(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
    }

    fn own_settings_file(&self, file: &str) -> PathBuf {
        let file = Path::new(file);
        if cfg!(windows) && self.provider.native == Native::Devin {
            return self.place.user.join("AppData/Roaming").join(
                file.strip_prefix(".config")
                    .expect("Devin's own files are under the configuration root"),
            );
        }
        self.place.user.join(file)
    }
}

/// How many times `words` stand in `args`, one after another.
fn words_found(args: &[String], words: &[&str]) -> usize {
    if words.is_empty() {
        return 1;
    }
    args.windows(words.len())
        .filter(|found| *found == words)
        .count()
}

/// Starts the CLI with a first message, sends it one of any writing, and resumes exactly its
/// session. The person's own settings stay as they wrote them, and the project keeps no file of the
/// run's.
fn starts_takes_messages_and_resumes_its_session(provider: &'static Provider) {
    let stand = Stand::new(provider, "normal");
    stand.write_own_settings();
    let before = files_in(&stand.place.project);
    let session = (provider.id)(FIRST);
    let resume = provider.native.resume_option();

    let prompt = "say hi\nthen continue";
    let agent = stand.start(Some(&session), Some(prompt), (120, 30));
    assert_eq!(agent["cli"], provider.cli, "{agent}");
    let id = agent["reference"]["agent_id"].clone();
    let args = stand.arguments();
    // Facade Framework names Grok Build's new session itself.
    let session = match provider.native {
        Native::Grok => option_value(&args, "-s")
            .expect("a named session")
            .to_string(),
        _ => session,
    };
    stand.is_wired("ada", &args, true, false);
    assert_eq!(words_found(&args, &[resume]), 0, "a new session");
    assert!(
        wait_until(secs(30), || !stand.home.submitted_messages().is_empty()),
        "{}: {}\n{}\n{}",
        provider.cli,
        stand.home.inspect_agent("ada")["input"],
        stand.home.screen("ada"),
        stand.home.daemon_log()
    );
    let first = stand.home.submitted_messages();
    assert_eq!(first.len(), 1, "{first:?}");
    let (_, body) = first[0].split_once('\n').expect("a header line");
    assert_eq!(body, prompt);
    if provider.native == Native::Kiro {
        let keys = std::fs::read(stand.keys_file()).unwrap();
        let paste = keys
            .strip_prefix(b" \x7f\x1b[200~")
            .and_then(|keys| keys.strip_suffix(b"\x1b[201~\r"))
            .unwrap_or_else(|| panic!("expected Space, Backspace, paste, and Enter: {keys:?}"));
        assert!(!paste.contains(&0x1b), "{keys:?}");
    }
    // The CLI saved the session with its first message.
    stand.reads("ada", "session", &session);
    if matches!(
        provider.native,
        Native::Devin | Native::Kiro | Native::Qoder
    ) {
        retry_after_clearing_a_draft(&stand);
    }
    stand.send("ada", ANY_WRITING);
    stand.send("ada", "one line");

    let pid = stand.row("ada")["pid"].clone();
    stand.facade(&["stop", "ada"], &[]);
    stand.home.wait_for_agent_end("ada");
    keeps_no_file(&stand, &before);
    if provider.native == Native::Grok {
        let folder = grok_session(&stand.place.user, &session);
        let meta = grok_metadata(&folder);
        assert!(meta["updatedAtMs"].is_number(), "{meta}");
        assert!(meta.get("title").is_none(), "{meta}");
        assert!(folder.join("session.sqlite").is_file());
        for wire in [&mut connect(&stand.home), &mut editor_of(&stand.home)] {
            let items = saved_sessions(wire, &stand.place.project);
            assert_eq!(items.len(), 1, "{items:?}");
            assert_eq!(
                items[0]["target"],
                json!({ "kind": "agent", "reference": agent["reference"] }),
                "{items:?}"
            );
        }
    }
    stand.facade(&["resume", "-d", "ada"], &[]);
    let args = stand.arguments();
    assert_eq!(words_found(&args, &[resume, &session]), 1, "{args:?}");
    assert_eq!(
        args.iter().filter(|word| **word == session).count(),
        1,
        "{args:?}"
    );
    stand.is_wired("ada", &args, true, true);
    let resumed = stand.row("ada");
    assert_eq!(resumed["reference"]["agent_id"], id, "{resumed}");
    assert_ne!(resumed["pid"], pid, "{resumed}");
    assert!(wait_for_screen_text(
        &stand.home,
        "ada",
        &format!("session {session}")
    ));
    stand.reads("ada", "session", &session);
    stand.send("ada", ANY_WRITING);
    stand.facade(&["stop", "ada"], &[]);
    stand.home.wait_for_agent_end("ada");
    keeps_no_file(&stand, &before);
    for (file, text) in provider.own_settings {
        let file = stand.own_settings_file(file);
        assert_eq!(std::fs::read_to_string(file).unwrap(), *text);
    }
}

fn retry_after_clearing_a_draft(stand: &Stand) {
    let draft = stand.provider.native.empty_words();
    let mut wire = connect(&stand.home);
    type_raw(&mut wire, "ada", draft);
    assert!(
        wait_until(secs(5), || {
            stand.home.inspect_agent("ada")["input"]["state"] == "draft"
                && stand.home.screen("ada").contains(draft)
        }),
        "{}",
        stand.home.inspect_agent("ada")["input"]
    );
    let before = stand.home.submitted_messages();
    let message = "send this after I clear the draft";
    // Check the held-draft receipt (MSG-29) with the test client's separate wait.
    let held = wire.call_ok(
        "agent.send",
        json!({ "to": "ada", "text": message, "wait_for": "delivery", "time_left_ms": 4_000 }),
    );
    let delivery = &held["message"]["delivery"];
    assert_eq!(delivery["reason"], "input_draft", "{held}");
    assert_eq!(delivery["text_written"], "none", "{held}");
    assert_eq!(delivery["enter_written"], false, "{held}");
    assert_eq!(held["withdrawn"], true, "{held}");
    assert_eq!(stand.home.submitted_messages(), before);
    assert!(stand.home.screen("ada").contains(draft));
    type_raw(&mut wire, "ada", "\x03");
    stand.send("ada", message);
}

fn editor_of(home: &TestHome) -> DaemonTestClient {
    let mut wire = DaemonTestClient::open(home);
    let hello = wire.hello("ide", DAEMON_API_VERSIONS, json!({}));
    assert_eq!(hello["result"]["api_version"], 1, "{hello}");
    wire
}

fn grok_metadata(folder: &Path) -> Value {
    let meta = std::fs::read_to_string(folder.join("meta.json")).unwrap();
    facade_scenarios::serde_json::from_str(&meta).unwrap()
}

/// The project has the files it had `before` the run, once the run's are gone.
fn keeps_no_file(stand: &Stand, before: &[PathBuf]) {
    assert!(
        wait_until(secs(30), || files_in(&stand.place.project) == before),
        "{:?}\n{}",
        files_in(&stand.place.project),
        stand.home.daemon_log()
    );
}

/// The files in `folder`, from there. A folder the run removes while it is read holds none.
fn files_in(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return found,
        Err(error) => panic!("reading {}: {error}", folder.display()),
    };
    for entry in entries.flatten() {
        match entry.path().is_dir() {
            true => found.extend(files_in(&entry.path())),
            false => found.push(entry.path()),
        }
    }
    found.sort();
    found
}

/// A launch with YOLO off gets its words, and Facade Framework's own tools stay the only ones approved.
fn asks_with_yolo_off(provider: &'static Provider) {
    let stand = Stand::new(provider, "asks");
    stand.write_own_settings();
    std::fs::write(stand.home.path.join("facade.json"), r#"{"yolo": false}"#).unwrap();
    stand.start(Some(&(provider.id)(FIRST)), None, (120, 30));
    let args = stand.arguments();
    stand.is_wired("ada", &args, false, false);
}

/// The sessions of `folder` that can be resumed.
fn saved_sessions(wire: &mut DaemonTestClient, folder: &Path) -> Vec<Value> {
    let list = wire.call_ok(
        "agent.resume_list",
        json!({ "scope": { "kind": "local" }, "folder": folder, "folder_scope": "all" }),
    );
    list["items"].as_array().unwrap().clone()
}

/// A session the person saved outside Facade Framework is listed for its folder alone, under its native name,
/// and resumed exactly.
fn resumes_a_session_saved_outside(provider: &'static Provider) {
    resume_external_session(provider, None);
}

fn resume_external_session(provider: &'static Provider, profile: Option<&str>) {
    let stand = Stand::new(provider, "outside");
    let session = (provider.id)(OUTSIDE);
    if let Some(profile) = profile {
        save_kiro_session(
            &stand.place.user,
            &session,
            &stand.place.project,
            "修复构建",
            Some(profile),
        );
    } else {
        (provider.save)(&stand.place, &session, "修复构建");
    }
    stand.facade(&["daemon", "--detach"], &[]);
    let env = stand.protocol_env();
    let mut wire = connect(&stand.home);
    let items = saved_sessions(&mut wire, &stand.place.project);
    assert_eq!(items.len(), 1, "{items:?}\n{}", stand.home.daemon_log());
    let target = items[0]["target"].clone();
    assert_eq!(
        (&target["kind"], &target["cli"], &target["session"]),
        (&json!("session"), &json!(provider.cli), &json!(session))
    );
    assert!(
        items[0].to_string().contains("修复构建"),
        "its native name: {items:?}"
    );
    let other = stand.place.user.join("another");
    std::fs::create_dir_all(&other).unwrap();
    assert_eq!(saved_sessions(&mut wire, &other), Vec::<Value>::new());
    let resumed = wire.call(
        "agent.resume",
        json!({ "target": target, "env": env, "size": { "cols": 120, "rows": 30 } }),
    );
    let agent = &resumed["result"]["agent"];
    assert_eq!(agent["session"], session, "{resumed}");
    let args = stand.arguments();
    let resume = provider.native.resume_option();
    assert_eq!(words_found(&args, &[resume, &session]), 1, "{args:?}");
    if provider.native == Native::Kiro && profile.is_none() {
        // START-60: Facade leaves an unmanaged session's profile to Kiro.
        assert!(
            wait_until(secs(10), || stand.row_of(agent)["tools_state"]
                == "unavailable"),
            "{}",
            stand.row_of(agent)
        );
        assert_eq!(words_found(&args, &["--agent"]), 0, "{args:?}");
    } else {
        if profile.is_some() {
            assert_eq!(option_value(&args, "--agent"), Some("facade"));
        }
        assert!(
            wait_until(secs(30), || stand.row_of(agent)["tools_state"]
                == "available"),
            "{}",
            stand.row_of(agent)
        );
    }
}

/// The CLIs are listed under their own names, after those of earlier releases.
#[test]
fn each_cli_is_listed_under_its_name() {
    let home = TestHome::new("providers");
    let clis = connect(&home).call_ok("cli.list", json!({}))["clis"].clone();
    for provider in PROVIDERS {
        let rows: Vec<&Value> = clis
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["cli"] == provider.cli)
            .collect();
        assert_eq!(rows.len(), 1, "{}: {clis}", provider.cli);
        assert_eq!(rows[0]["display_name"], provider.display_name);
    }
    let names: Vec<&str> = PROVIDERS.iter().map(|provider| provider.cli).collect();
    let listed: Vec<&str> = clis
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["cli"].as_str())
        .filter(|cli| *cli != "fake")
        .collect();
    let earlier = ["claude", "codex", "agy", "muse", "opencode", "pi"];
    assert_eq!(
        listed,
        [&earlier[..], &names[..], &["copilot", "kimi"]].concat(),
        "in this order"
    );
    // What a model reads of the CLIs it can start.
    home.start_named_fake("ada", &[]);
    let mut ada = McpTestClient::open_configured(&home, "a1");
    let tools = ada.request("tools/list", json!({}))["result"]["tools"].clone();
    let start = tools
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "start_agent")
        .unwrap();
    let says = start["inputSchema"]["properties"]["cli"]["description"]
        .as_str()
        .unwrap();
    let words: Vec<&str> = says
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '-')
        .collect();
    for cli in listed {
        assert!(words.contains(&cli), "{cli}: {says}");
    }
}

#[test]
fn shell_starts_built_ins_by_their_cli_command_names() {
    for provider in PROVIDERS {
        let stand = Stand::new(provider, "command-name");
        stand.write_own_settings();
        let session = (provider.id)(FIRST);
        stand.facade(
            &["start", "-d", "--name", "ada", provider.cli],
            &[("FAKECLI_SESSION", &session)],
        );
        let args = stand.arguments();
        assert_eq!(stand.row("ada")["cli"], provider.cli);
        stand.is_wired("ada", &args, true, true);
    }
}

#[test]
fn shell_refuses_retired_built_in_cli_names() {
    let home = TestHome::new("retired-cli-names");
    let programs = home.folder().join("programs");
    let path = format!("{}{PATH_SEPARATOR}{}", programs.display(), home.test_path());
    for name in ["agent", "kiro-cli", "qoder"] {
        install_program(&programs, name, &test_binaries().fakecli);
    }
    // Cursor's `agent` is no longer built in, though a program of that name is installed.
    for name in ["agent", "cursor", "cursor-agent", "kiro", "qodercli"] {
        let denied = home
            .command(&test_binaries().facade)
            .args(["start", "-d", name])
            .env("PATH", &path)
            .output()
            .unwrap();
        assert!(!denied.status.success(), "{name}: {}", stdout(&denied));
        let error = stderr(&denied);
        assert!(
            error.contains(&format!("CLI {name:?} is not configured.")),
            "{error}"
        );
    }
}

/// Reads a JSON file the fake CLI writes atomically by renaming it away first.
fn take_kimi_json(file: &Path) -> Value {
    let taken = file.with_extension("taken");
    let mut found = None;
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            if std::fs::rename(file, &taken).is_err() {
                return false;
            }
            if let Ok(text) = std::fs::read_to_string(&taken)
                && let Ok(value) = facade_scenarios::serde_json::from_str::<Value>(&text)
            {
                found = Some(value);
                let _ = std::fs::remove_file(&taken);
                return true;
            }
            false
        }),
        "fake CLI did not write JSON to {}",
        file.display()
    );
    found.unwrap()
}

/// Runs a Kimi hook command with the CLI's environment and standard input.
fn run_kimi_hook(home: &TestHome, command: &str, input: &Value) -> std::process::Output {
    #[cfg(unix)]
    let mut shell = {
        let mut shell = std::process::Command::new("/bin/sh");
        shell.args(["-c", command]);
        shell
    };
    #[cfg(windows)]
    let mut shell = {
        use std::os::windows::process::CommandExt;
        let mut shell = std::process::Command::new("cmd.exe");
        shell.arg("/C").raw_arg(command);
        shell
    };
    shell
        .envs(home.isolating_env())
        .env("FACADE_HOME", &home.path);
    let mut child = shell
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// Kimi Code's normal managed path with the test CLI in its place (SET-6, SET-7, START-11,
/// START-20, START-67, SEC-2, SEC-18, SEC-48): canonical discovery, the run-private home overlay,
/// links back to the person's sessions and credentials, MCP tools through the overlay server with
/// its run token, the SessionStart hook's session report, and resume with `--session`.
#[test]
fn kimi_starts_with_its_overlay_connects_tools_and_resumes_its_session() {
    const KIMI_ID: &str = "session_15cf782b-f01d-4725-ae82-acbc533080b3";
    let home = TestHome::new("kimi-provider");
    let args_file = home.folder().join("kimi.args");
    let env_file = home.folder().join("kimi.env");
    let user = home.user_home().join(".kimi-code");
    std::fs::create_dir_all(user.join("sessions")).unwrap();
    std::fs::create_dir_all(user.join("credentials")).unwrap();
    std::fs::write(user.join("sessions/marker.txt"), b"session marker").unwrap();
    std::fs::write(user.join("credentials/marker.txt"), b"credential marker").unwrap();
    let own_files = [
        (
            "config.toml",
            "default_model = \"own-model\"\n[ui]\ntheme = \"dark\"\n",
        ),
        (
            "mcp.json",
            r#"{"mcpServers":{"own-server":{"command":"own-mcp","args":["--serve"]}}}"#,
        ),
        ("tui.toml", "[upgrade]\nauto_install = true\n"),
    ];
    for (name, text) in own_files {
        std::fs::write(user.join(name), text).unwrap();
    }
    std::fs::write(
        home.path.join("facade.json"),
        json!({ "yolo": true, "clis": { "kimi": {
            "program": test_binaries().fakecli, "model": "kimi-test-model",
            "env": {
                "FAKECLI_ARGS": args_file, "FAKECLI_ENV": env_file, "FAKECLI_STATUS": "1",
                "FAKECLI_ENV_KEYS": "KIMI_CODE_HOME,KIMI_CODE_NO_AUTO_UPDATE,KIMI_CODE_TRUST_WORKSPACE,KIMI_CODE_EXPERIMENTAL_PROMPT_PREDICTION,PI_PROGRAM_STATUS",
            },
        } } })
        .to_string(),
    )
    .unwrap();

    home.run_facade_ok(&["start", "-d", "--name", "ada", "kimi"]);
    let args: Vec<String> =
        facade_scenarios::serde_json::from_value(take_kimi_json(&args_file)).unwrap();
    let env = take_kimi_json(&env_file);
    assert_eq!(words_found(&args, &["--auto"]), 1, "{args:?}");
    assert_eq!(option_value(&args, "--model"), Some("kimi-test-model"));
    assert!(
        !args
            .iter()
            .any(|word| word == "-p" || word == "--prompt" || word == "--yolo"),
        "{args:?}"
    );
    assert_eq!(env["KIMI_CODE_NO_AUTO_UPDATE"], "1");
    assert_eq!(env["KIMI_CODE_TRUST_WORKSPACE"], "1");
    assert_eq!(env["KIMI_CODE_EXPERIMENTAL_PROMPT_PREDICTION"], "0");
    assert_eq!(env["PI_PROGRAM_STATUS"], "1");

    let overlay = PathBuf::from(env["KIMI_CODE_HOME"].as_str().unwrap());
    assert_eq!(overlay.file_name().unwrap(), "kimi-home");
    in_run_folder(overlay.parent().unwrap(), &home.path)
        .expect("KIMI_CODE_HOME is in the run folder");
    assert_eq!(home.agent_from_watch("ada").unwrap()["cli"], "kimi");
    let inspected = home.inspect_agent("ada");
    assert_eq!(inspected["rule"], "kimi", "{inspected}");

    let config: toml::Table = std::fs::read_to_string(overlay.join("config.toml"))
        .unwrap()
        .parse::<toml::Table>()
        .unwrap();
    assert_eq!(config["default_model"].as_str(), Some("own-model"));
    assert_eq!(config["ui"]["theme"].as_str(), Some("dark"));
    assert!(
        config["permission"]["rules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|rule| rule["decision"].as_str() == Some("allow")
                && rule["pattern"].as_str() == Some("mcp__facade__*")),
        "{config}"
    );
    let session_hook = config["hooks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|hook| hook["event"].as_str() == Some("SessionStart"))
        .filter_map(|hook| hook["command"].as_str())
        .find(|command| command.contains("session-start"))
        .expect("Kimi's SessionStart reporting hook")
        .to_owned();
    let mcp_text = std::fs::read_to_string(overlay.join("mcp.json")).unwrap();
    let mcp: Value = facade_scenarios::serde_json::from_str(&mcp_text).unwrap();
    assert_eq!(mcp["mcpServers"]["own-server"]["command"], "own-mcp");
    let server = &mcp["mcpServers"]["facade"];
    assert_eq!(server["deferred"], json!(false), "{server}");
    assert!(server.get("type").is_none(), "{server}");
    assert_eq!(
        server["env"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["FACADE_HOME"]
    );
    assert!(
        server["args"]
            .as_array()
            .unwrap()
            .iter()
            .any(|arg| arg == "--run-credential"),
        "{server}"
    );

    std::fs::write(overlay.join("sessions/through-link.txt"), b"linked write").unwrap();
    assert_eq!(
        std::fs::read(user.join("sessions/through-link.txt")).unwrap(),
        b"linked write"
    );
    assert!(overlay.join("credentials/marker.txt").is_file());

    let relay = mcp_command(&mcp, &home.path, |program| home.command(program)).unwrap();
    let mut tools = McpTestClient::spawn(&home, relay);
    assert!(
        wait_until(secs(15), || home
            .agent_from_watch("ada")
            .is_some_and(|row| row["tools_state"] == "available")),
        "{}",
        home.inspect_agent("ada")
    );
    let reply = tools.call("list_agents", json!({}));
    assert_eq!(reply["status"], "success", "{reply}");
    assert!(reply.to_string().contains("ada"), "{reply}");
    let input =
        json!({ "hook_event_name": "SessionStart", "session_id": KIMI_ID, "source": "startup" });
    let hooked = run_kimi_hook(&home, &session_hook, &input);
    assert!(
        hooked.status.success(),
        "{}",
        String::from_utf8_lossy(&hooked.stderr)
    );
    type_raw(&mut connect(&home), "ada", " ");
    assert!(
        wait_until(secs(30), || home
            .agent_from_watch("ada")
            .is_some_and(|row| row["session"] == KIMI_ID)),
        "{}",
        home.inspect_agent("ada")
    );
    let (_, status) = tools.close(secs(10));
    assert!(status.success());

    let first_pid = home.agent_from_watch("ada").unwrap()["pid"].clone();
    home.run_facade_ok(&["stop", "ada"]);
    home.wait_for_agent_end("ada");
    home.run_facade_ok(&["resume", "-d", "ada"]);
    let resumed: Vec<String> =
        facade_scenarios::serde_json::from_value(take_kimi_json(&args_file)).unwrap();
    assert_eq!(
        words_found(&resumed, &["--session", KIMI_ID]),
        1,
        "{resumed:?}"
    );
    assert_eq!(option_value(&resumed, "--model"), Some("kimi-test-model"));
    assert_eq!(words_found(&resumed, &["--auto"]), 1);
    assert!(wait_until(secs(30), || {
        let row = home.agent_from_watch("ada").unwrap_or_default();
        row["pid"] != first_pid && row["session"] == KIMI_ID
    }));

    home.run_facade_ok(&["stop", "ada"]);
    home.wait_for_agent_end("ada");
    home.remove_agent("ada");
    for (name, text) in own_files {
        assert_eq!(std::fs::read_to_string(user.join(name)).unwrap(), *text);
    }
    assert_eq!(
        std::fs::read(user.join("sessions/marker.txt")).unwrap(),
        b"session marker"
    );
    assert_eq!(
        std::fs::read(user.join("credentials/marker.txt")).unwrap(),
        b"credential marker"
    );
    assert_eq!(
        std::fs::read(user.join("sessions/through-link.txt")).unwrap(),
        b"linked write"
    );
}

#[test]
fn devin_starts_takes_messages_and_resumes_its_session() {
    starts_takes_messages_and_resumes_its_session(&DEVIN);
}

/// START-39, STORE-16, DAPI-8. Keep the original and give the local Shell a copy it can restore.
#[test]
fn project_configuration_is_kept_until_startup_can_restore_it() {
    let stand = Stand::new(&DEVIN, "restore-config");
    let config = stand.place.project.join(".devin/mcp_config.local.json");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    let original = b"{ \"mcpServers\": {} }\n";
    std::fs::write(&config, original).unwrap();
    stand.start(None, None, (80, 24));
    let managed = std::fs::read(&config).unwrap();
    assert_ne!(managed, original);
    let backups = files_in(&stand.home.path.join("framework/project-entries"));
    let [backup] = backups.as_slice() else {
        panic!("expected one backup, found {backups:?}");
    };
    let saved = std::fs::read(backup).unwrap();
    let record: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(
        facade_base::base64::decode(record["original"].as_str().unwrap()).unwrap(),
        original
    );

    #[cfg(windows)]
    let lock = {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
        // Allow reading the configuration but prevent replacing it while it is open.
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&config)
            .unwrap()
    };
    #[cfg(unix)]
    let blocked = {
        let directory = config.with_extension("json.facade-tmp");
        std::fs::create_dir(&directory).unwrap();
        directory
    };

    stand.facade(&["stop", "ada"], &[]);
    assert!(
        wait_until(LOADED_TIMEOUT, || stand.home.daemon_log().lines().any(
            |line| { line.contains(" warn: ") && line.contains(&*config.to_string_lossy()) }
        )),
        "the daemon did not report the failed restore"
    );
    assert_eq!(
        std::fs::read(backup).expect("the original must survive"),
        saved
    );
    assert_eq!(std::fs::read(&config).unwrap(), managed);

    let previous_pid = stand.home.daemon_pid().unwrap();
    stand.home.kill_home_processes();
    let retried = stand.run(&["list", "--local"], &[]);
    assert!(retried.status.success(), "{}", stderr(&retried));
    let restarted_pid = stand.home.daemon_pid().unwrap();
    assert_ne!(restarted_pid, previous_pid);
    let copy = backup.with_extension("original");
    let prefix = "Could not restore the project configuration at ";
    let instruction = ". Please copy it back to restore the configuration.";
    let diagnostics = stderr(&retried);
    let (warning, (failure, reported_copy)) = diagnostics
        .lines()
        .find_map(|line| {
            let body = line.strip_prefix(prefix)?.strip_suffix(instruction)?;
            Some((line, body.split_once(". The original is saved at ")?))
        })
        .unwrap_or_else(|| panic!("the Shell did not report the failed restore: {diagnostics}"));
    let (reported_config, reason) = failure.split_once(": ").unwrap();
    // Path equality accepts both directory separators on Windows.
    assert_eq!(Path::new(reported_config), config.as_path());
    assert_eq!(Path::new(reported_copy), copy.as_path());
    assert!(!reason.is_empty());
    assert!(!stdout(&retried).contains(prefix));
    assert!(!stand.home.daemon_log().contains(instruction));
    let status = stand.run(&["status"], &[]);
    assert!(status.status.success(), "{}", stderr(&status));
    assert!(stderr(&status).lines().any(|line| line == warning));
    let mut editor = DaemonTestClient::open(&stand.home);
    let hello = editor.hello("ide", DAEMON_API_VERSIONS, json!({}));
    assert_eq!(hello["result"]["api_version"], 1);
    assert!(hello["result"].get("project_restore_warnings").is_none());
    drop(editor);
    assert_eq!(std::fs::read(backup).unwrap(), saved);
    assert_eq!(std::fs::read(&copy).unwrap(), original);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&copy).unwrap().permissions().mode() & 0o077,
            0
        );
    }
    assert_eq!(std::fs::read(&config).unwrap(), managed);

    #[cfg(windows)]
    drop(lock);
    #[cfg(unix)]
    std::fs::remove_dir(blocked).unwrap();
    stand.home.kill_home_processes();
    let restored = stand.run(&["list", "--local"], &[]);
    assert!(restored.status.success(), "{}", stderr(&restored));
    assert!(!stderr(&restored).contains(prefix));
    assert_ne!(stand.home.daemon_pid().unwrap(), restarted_pid);
    assert_eq!(std::fs::read(config).unwrap(), original);
    assert!(!backup.exists());
    assert!(!copy.exists());
}

#[test]
fn devin_asks_with_yolo_off() {
    asks_with_yolo_off(&DEVIN);
}

#[test]
fn a_session_devin_saved_outside_facade_is_resumed() {
    resumes_a_session_saved_outside(&DEVIN);
}

#[test]
fn messages_of_every_size_reach_devin() {
    messages_of_every_size_arrive(&DEVIN);
}

#[test]
fn grok_starts_takes_messages_and_resumes_its_session() {
    starts_takes_messages_and_resumes_its_session(&GROK);
}

/// Grok Build saves a session once a prompt was sent in it: the ID a run started with and never
/// prompted is not resumed.
#[test]
fn grok_cannot_resume_a_session_without_a_prompt() {
    let stand = Stand::new(&GROK, "startup-only");
    let agent = stand.start(None, None, (120, 30));
    let args = stand.arguments();
    let session = option_value(&args, "-s")
        .expect("a named session")
        .to_string();
    stand.reads("ada", "session", &session);
    let live = stand
        .home
        .listed_agent("ada")
        .expect("the running Grok Build");
    assert_eq!(live["reference"], agent["reference"], "{live}");
    assert_eq!(stand.row_of(&agent)["process"], "running");
    let folder = grok_session(&stand.place.user, &session);
    let meta = grok_metadata(&folder);
    assert_eq!(
        meta["workspacePaths"],
        json!([stand.place.project]),
        "{meta}"
    );
    assert!(meta.get("updatedAtMs").is_none(), "{meta}");
    assert!(!folder.join("session.sqlite").exists());

    stand.facade(&["stop", "ada"], &[]);
    stand.reads("ada", "process", "ended");
    let ended = stand.row_of(&agent);
    assert_eq!(ended["session"], json!(session), "{ended}");
    assert!(stand.home.submitted_messages().is_empty());
    let mut wire = connect(&stand.home);
    assert!(saved_sessions(&mut wire, &stand.place.project).is_empty());
    assert!(saved_sessions(&mut editor_of(&stand.home), &stand.place.project).is_empty());
    for target in [
        json!({ "kind": "agent", "reference": agent["reference"] }),
        json!({ "kind": "selector", "selector": "ada", "folder": stand.place.project }),
    ] {
        let env = stand.protocol_env();
        let refused = wire.call(
            "agent.resume",
            json!({ "target": target, "env": env, "size": { "cols": 120, "rows": 30 } }),
        );
        assert_eq!(
            refused["error"]["data"]["reason"], "unavailable",
            "{refused}"
        );
        assert!(
            refused["error"]["message"]
                .as_str()
                .unwrap()
                .contains("the CLI has not saved one"),
            "{refused}"
        );
        assert_eq!(stand.row_of(&agent), ended);
        assert!(!stand.args_file().exists(), "Grok Build started again");
    }
}

/// The trust question waits for the person's permission and takes `y`; the box takes nothing
/// while Grok Build starts its session, then takes the person's first turn while Facade
/// Framework's server is still starting. A message waits behind the person's draft, and a tool
/// approval card waits for permission.
#[test]
fn grok_accepts_typing_before_its_tools_connect() {
    let stand = Stand::new(&GROK, "trust-and-tools");
    let keys = stand.home.folder().join("keys");
    let mut command = stand.home.command(&test_binaries().facade);
    command
        .args(["start", "--name", "ada", GROK.cli])
        .current_dir(&stand.place.project)
        .envs(stand.env())
        .env("FAKECLI_GROK_TRUST", "1")
        .env("FAKECLI_GROK_START_MS", "1500")
        .env("FAKECLI_MCP_DELAY_MS", "7000")
        .env("FAKECLI_KEYS", &keys);
    let mut term = TestTerminal::spawn(&mut command, 120, 40);
    let inspected = || stand.home.inspect_agent("ada")["input"].clone();
    let input = || inspected()["state"].clone();
    assert!(
        term.wait_for(LOADED_TIMEOUT, |text| text
            .contains("Do you trust the contents of this directory?")),
        "{}",
        term.text()
    );
    assert!(
        wait_until(secs(5), || input() == "interaction"),
        "{}",
        inspected()
    );
    term.send(b"y");
    assert!(
        term.wait_for(secs(5), |text| text.contains("Starting session")),
        "{}",
        term.text()
    );
    assert_ne!(input(), "usable", "{}", term.text());
    assert!(
        term.wait_for(LOADED_TIMEOUT, |text| !text.contains("Starting session")
            && text.contains("Grok 4.7")),
        "{}",
        term.text()
    );
    assert!(
        wait_until(secs(5), || input() == "usable"),
        "{}",
        inspected()
    );
    term.send(b"first-");
    term.send(b"turn\r");
    assert!(
        wait_until(secs(5), || stand.home.submitted_messages()
            == ["first-turn"]),
        "{:?}\n{}",
        stand.home.submitted_messages(),
        term.text()
    );
    assert!(
        !stand.mcp_initialize_file().exists(),
        "the first turn arrived after the server connected"
    );
    stand.reads("ada", "tools_state", "available");

    term.send(b"abcd");
    assert!(
        wait_until(secs(5), || input() == "draft"),
        "{}\n{}",
        inspected(),
        term.text()
    );
    stand.facade(&["send", "ada", "after the draft"], &[]);
    assert!(term.wait_for(secs(5), |text| text.contains("abcd")));
    term.send(b"\r");
    assert!(
        wait_until(LOADED_TIMEOUT, || stand.home.submitted_messages().len()
            == 3),
        "{:?}\n{}",
        stand.home.submitted_messages(),
        term.text()
    );
    let sent = stand.home.submitted_messages();
    assert_eq!(&sent[..2], ["first-turn", "abcd"]);
    assert!(sent[2].ends_with("\nafter the draft "), "{sent:?}");

    term.send(b"/fake menu (Facade) List Agents\r");
    assert!(
        term.wait_for(secs(5), |text| text.contains("Allow (Facade) List Agents?")),
        "{}",
        term.text()
    );
    assert!(
        wait_until(secs(5), || input() == "interaction"
            && stand.row("ada")["state"] == "waiting_for_you"),
        "{}\n{}",
        inspected(),
        stand.row("ada")
    );
    term.send(b"\r");
    assert!(
        wait_until(secs(5), || input() == "usable"),
        "{}",
        inspected()
    );

    term.send(b"\x1d");
    assert!(
        term.wait_exit(secs(10))
            .is_some_and(|status| status.success())
    );
    let raw = std::fs::read(keys).unwrap();
    let raw = String::from_utf8_lossy(&raw);
    assert!(raw.starts_with("yfirst-turn\r"), "{raw:?}");
}

#[test]
fn grok_asks_with_yolo_off() {
    asks_with_yolo_off(&GROK);
}

#[test]
fn a_session_grok_saved_outside_facade_is_resumed() {
    resumes_a_session_saved_outside(&GROK);
}

#[test]
fn messages_of_every_size_reach_grok() {
    messages_of_every_size_arrive(&GROK);
}

/// MSG-34 and MSG-35. A full transcript must leave room for the composer as it grows. The
/// recording gives the right margin shared by the real transcript and frame.
#[test]
fn grok_takes_each_wrapped_message_once_when_its_transcript_fills() {
    use unicode_width::UnicodeWidthStr;

    let real: Value = facade_scenarios::serde_json::from_str(include_str!(
        "../../crates/rules/tests/input/grok-wrapped-message.json"
    ))
    .unwrap();
    let real = &real[0];
    let upper = real["rows"][0]["cells"].as_str().unwrap();
    let margin = real["cols"].as_u64().unwrap() as usize - upper.width();
    let sender = "Wrap Regression Verification Sender";
    let machine = "wrapped-screen-regression-host";
    for cols in [80_u16, 120] {
        let stand = Stand::new(&GROK, "wrapped-transcript");
        let mut env = stand.protocol_env();
        let keys = stand.keys_file();
        env.insert("FAKECLI_KEYS", keys.display().to_string());
        env.insert("FAKECLI_GROK_START_MS", "0".into());
        let started = connect(&stand.home).call(
            "agent.start",
            json!({
                "name": "ada", "cli": "grok", "folder": stand.place.project, "env": env,
                "size": { "cols": cols, "rows": 30 },
            }),
        );
        assert!(started["result"].is_object(), "{started}");
        stand.reads("ada", "tools_state", "available");
        let hello = stand.home.hello_result().unwrap();
        stand.home.run_facade_ok(&[
            "machine",
            "rename",
            hello["machine_id"].as_str().unwrap(),
            machine,
        ]);
        // Start just before m10000 so the test fills the screen without ten thousand sends.
        rusqlite::Connection::open(stand.home.path.join("framework/facade.db"))
            .unwrap()
            .execute("UPDATE message_numbers SET next = 9988", [])
            .unwrap();
        let mut guest = McpTestClient::open_guest(&stand.home, "claude", &[]);
        let roster = guest.call("list_agents", json!({}));
        let address = roster["data"]["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|agent| agent["type"] == "guest")
            .unwrap()["id"]
            .as_str()
            .unwrap();
        stand.home.run_facade_ok(&["rename", address, sender]);

        let mut expected = Vec::new();
        let mut expected_keys = String::new();
        // MSG-33: the Windows byte capture includes the Alt modifier as Escape.
        let line_break = if cfg!(windows) { "\x1b\r" } else { "\r" };
        for number in 9988..=10001 {
            let id = format!("m{number}");
            let body = if number == 10000 {
                "A single line keeps wrapping inside the composer. ".repeat(14)
            } else {
                format!("message {id}")
            };
            let body = body.trim_end();
            let sent = guest.call("send_message", json!({"to": "ada", "text": body}));
            assert_eq!(sent["status"], "success", "{sent}");
            assert_eq!(sent["data"]["id"], format!("{id}@{machine}"), "{sent}");
            let draft = format!("📨 Message {id} from {sender} ({address})\n{body} ");
            expected_keys.push_str(&format!(
                "\x1b[200~{}\x1b[201~\r",
                draft.replace('\n', line_break)
            ));
            expected.push(draft);
            assert!(
                wait_until(LOADED_TIMEOUT, || stand.home.submitted_messages().len()
                    >= expected.len()),
                "{id} at {cols} columns:\n{}",
                stand.home.screen("ada")
            );
        }
        assert_eq!(stand.home.submitted_messages(), expected, "{cols} columns");
        assert_eq!(
            std::fs::read(&keys).unwrap(),
            expected_keys.as_bytes(),
            "each draft got exactly one Enter at {cols} columns"
        );
        let screen = stand.home.run_facade_ok(&["screen", "-n", "30", "ada"]);
        let (transcript, frame) = screen.split_once("  ╭").unwrap();
        let top = frame.lines().next().unwrap().trim_end();
        let right = usize::from(cols) - margin;
        assert!(top.ends_with('╮'), "{screen}");
        assert_eq!(top.width() + 3, right, "{screen}");
        assert_eq!(
            transcript.lines().map(|line| line.trim_end().width()).max(),
            Some(right),
            "the filled transcript respects the recorded right margin:\n{screen}"
        );
    }
}

#[test]
fn kiro_starts_takes_messages_and_resumes_its_session() {
    starts_takes_messages_and_resumes_its_session(&KIRO);
}

#[test]
fn a_kiro_session_can_recreate_its_facade_profile_under_a_new_agent() {
    resume_external_session(&KIRO, Some("facade-0123456789abcdef"));
}

/// START-36, START-39, SEC-42, SEC-43: two runs share a file and authenticate separately.
#[test]
fn two_kiro_runs_in_one_folder_share_one_facade_agent() {
    let stand = Stand::new(&KIRO, "shared-agent");
    let own = stand.place.project.join("notes.txt");
    let contents = b"The person's project file.\n";
    std::fs::write(&own, contents).unwrap();
    let kiro = stand.place.project.join(".kiro");
    let entry = kiro.join("agents/facade.json");
    let mut shared = Vec::new();
    for (name, id) in [("ada", FIRST), ("bryn", OUTSIDE)] {
        let session = (KIRO.id)(id);
        let initialize = stand.home.folder().join(format!("{name}.initialize"));
        let start = stand.facade(
            &["start", "-d", "--name", name, "kiro-cli"],
            &[
                ("FAKECLI_SESSION", &session),
                ("FAKECLI_MCP_INITIALIZE", initialize.to_str().unwrap()),
            ],
        );
        let args = stand.arguments();
        assert_eq!(option_value(&args, "--agent"), Some("facade"));
        stand.reads(name, "session", &session);
        stand.reads(name, "tools_state", "available");
        assert!(wait_until(secs(5), || initialize.is_file()));
        let reply = std::fs::read_to_string(initialize).unwrap();
        let address = started_ref(&start);
        assert!(
            reply.contains(&format!("Your address is {address}.")),
            "{reply}"
        );
        let current = std::fs::read(&entry).unwrap();
        if shared.is_empty() {
            shared = current;
        } else {
            assert_eq!(current, shared);
        }
        assert_eq!(files_in(&kiro), std::slice::from_ref(&entry));
    }
    stand.send("ada", "for Ada");
    stand.send("bryn", "for Bryn");
    stand.facade(&["stop", "ada"], &[]);
    assert_eq!(std::fs::read(&entry).unwrap(), shared);
    stand.facade(&["stop", "bryn"], &[]);
    assert!(wait_until(secs(30), || !kiro.exists()));
    assert_eq!(std::fs::read(own).unwrap(), contents);
}

/// SEC-42: the person's own facade.json keeps its bytes and the launch note names it.
#[test]
fn a_person_s_kiro_facade_agent_keeps_the_shared_entry_out() {
    let stand = Stand::new(&KIRO, "foreign-agent");
    let file = stand.place.project.join(".kiro/agents/facade.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let theirs = "{ \"name\": \"facade\", \"prompt\": \"Check the build\" }\n";
    std::fs::write(&file, theirs).unwrap();
    stand.start(None, None, (120, 30));
    let args = stand.arguments();
    assert_eq!(option_value(&args, "--agent"), None, "{args:?}");
    stand.reads("ada", "tools_state", "unavailable");
    let status = stand.home.inspect_agent("ada");
    assert!(
        status["launch_notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| {
                note.as_str().is_some_and(|note| {
                    note.contains(
                        "facade.json is an existing Kiro agent profile that does not match this \
                         Facade Framework installation",
                    )
                })
            }),
        "{status}"
    );
    stand.facade(&["stop", "ada"], &[]);
    assert_eq!(std::fs::read_to_string(file).unwrap(), theirs);
}

#[test]
fn kiro_uses_the_agent_selected_in_workspace_settings() {
    let stand = Stand::new(&KIRO, "workspace-agent");
    let settings = stand.place.project.join(".kiro/settings/cli.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let preferences = r#"{"chat.defaultAgent": "project-reviewer"}"#;
    std::fs::write(&settings, preferences).unwrap();

    let agent = stand.start(None, None, (120, 30));
    let args = stand.arguments();
    assert_eq!(option_value(&args, "--agent"), None, "{args:?}");
    assert_eq!(stand.row_of(&agent)["tools_state"], "unavailable");
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), preferences);
}

#[test]
fn kiro_asks_with_yolo_off() {
    asks_with_yolo_off(&KIRO);
}

#[test]
fn a_session_kiro_saved_outside_facade_is_resumed() {
    resumes_a_session_saved_outside(&KIRO);
}

#[test]
fn messages_of_every_size_reach_kiro() {
    messages_of_every_size_arrive(&KIRO);
}

#[test]
fn qoder_starts_takes_messages_and_resumes_its_session() {
    starts_takes_messages_and_resumes_its_session(&QODER);
}

#[test]
fn qoder_asks_with_yolo_off() {
    asks_with_yolo_off(&QODER);
}

#[test]
fn a_session_qoder_saved_outside_facade_is_resumed() {
    resumes_a_session_saved_outside(&QODER);
}

#[test]
fn messages_of_every_size_reach_qoder() {
    messages_of_every_size_arrive(&QODER);
}

#[test]
fn oh_my_pi_starts_takes_messages_and_resumes_its_session() {
    starts_takes_messages_and_resumes_its_session(&OMP);
}

#[test]
fn oh_my_pi_asks_with_yolo_off() {
    asks_with_yolo_off(&OMP);
}

#[test]
fn a_session_oh_my_pi_saved_outside_facade_is_resumed() {
    resumes_a_session_saved_outside(&OMP);
}

#[test]
fn messages_of_every_size_reach_oh_my_pi() {
    messages_of_every_size_arrive(&OMP);
}

#[test]
fn oh_my_pi_keeps_an_explicit_pi_composer() {
    let stand = Stand::new(&OMP, "pi-composer");
    let config = stand.place.project.join("composer.json");
    let contents = r#"{"composer":{"shape":"pi"}}"#;
    std::fs::write(&config, contents).unwrap();
    stand.facade(
        &[
            "start",
            "-d",
            "--name",
            "ada",
            "omp",
            "--config",
            config.to_str().unwrap(),
        ],
        &[],
    );
    let args = stand.arguments();
    let configs: Vec<_> = args
        .windows(2)
        .filter(|pair| pair[0] == "--config")
        .map(|pair| &pair[1])
        .collect();
    assert_eq!(configs.len(), 2, "{args:?}");
    assert_eq!(configs[0], config.to_str().unwrap());
    let overlay: Value =
        facade_scenarios::serde_json::from_slice(&std::fs::read(configs[1]).unwrap()).unwrap();
    assert!(overlay.get("composer").is_none(), "{overlay}");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), contents);
    stand.reads("ada", "tools_state", "available");
    assert!(wait_for_screen_text(&stand.home, "ada", "────────"));
    stand.send("ada", "typed into the configured composer");
}

/// An Oh My Pi session saved before its name had a line of its own is listed by the name in its
/// header.
#[test]
fn a_session_an_older_oh_my_pi_saved_is_listed() {
    let stand = Stand::new(&OMP, "legacy");
    let head = omp_legacy_session_head(OUTSIDE, &stand.place.project, "旧会话", AT);
    save_omp_session(&stand.place, OUTSIDE, &head);
    stand.facade(&["daemon", "--detach"], &[]);
    let items = saved_sessions(&mut connect(&stand.home), &stand.place.project);
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["target"]["session"], OUTSIDE);
    assert!(items[0].to_string().contains("旧会话"), "{items:?}");
}

/// The extension a run gives Oh My Pi, run with Node where there is one: what it reports on each
/// event is what Facade Framework's screen reads, and a session without a file clears the report.
#[test]
fn oh_my_pi_s_extension_reports_its_turns_and_its_session() {
    let stand = Stand::new(&OMP, "extension");
    stand.start(None, None, (120, 30));
    let args = stand.arguments();
    let extension = Path::new(option_value(&args, "--extension").unwrap());
    let report = omp_report_file(&args, &stand.home.path).unwrap().unwrap();
    let saved = stand.home.folder().join("saved.jsonl");
    let run = |events: &str| {
        let script = format!(
            "import load from {};
            const on = {{}};
            load({{ on: (event, handler) => (on[event] ??= []).push(handler) }});
            const ctx = file => ({{ hasUI: true, sessionManager: {{
                getSessionId: () => {}, getSessionFile: () => file }} }});
            const emit = (event, data = {{}}, file = {}) =>
                (on[event] ?? []).forEach(handler => handler(data, ctx(file)));
            {events}",
            json!(format!("file://{}", extension.display())),
            json!(FIRST.to_uppercase()),
            json!(saved),
        );
        stand
            .home
            .command("node")
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .args(["--input-type=module", "-e", &script])
            .output()
    };
    let Ok(output) = run(
        "emit('session_start'); emit('agent_start'); emit('tool_approval_requested');
         emit('tool_approval_resolved');
         emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop' }] });
         emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'error' }] });",
    ) else {
        eprintln!("node is not installed: the extension is not run");
        return;
    };
    assert!(output.status.success(), "{}", stderr(&output));
    let states: Vec<_> = facade_screen::Screen::new(80, 24, 0)
        .feed(&output.stdout)
        .status
        .into_iter()
        .map(|event| match event {
            facade_screen::StatusEvent::Report(report) => (report.state, report.kind),
            other => panic!("{other:?}"),
        })
        .collect();
    use facade_screen::{BlockKind, ReportedState::*};
    assert_eq!(
        states,
        [
            (Some(Idle), None),
            (Some(Working), None),
            (Some(Blocked), Some(BlockKind::Permission)),
            (Some(Working), None),
            (Some(Done), None),
            (Some(Error), None),
        ]
    );
    assert_eq!(
        std::fs::read_to_string(&report).unwrap(),
        format!("{FIRST}\n{}\n", saved.display())
    );
    let output = run("emit('session_switch', {}, null);").unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(std::fs::read_to_string(&report).unwrap(), "");
}

/// A draft that fills Oh My Pi's composer may have rows out of sight, which nothing shows, so
/// Facade Framework does not know what it holds: a message waits, and goes in alone once the draft is gone.
#[test]
fn a_draft_that_fills_oh_my_pi_s_composer_is_never_typed_over() {
    // The default band shows 11 content rows at 80 by 24. Two smaller pastes stay visible.
    let stand = Stand::new(&OMP, "full");
    stand.start(None, None, (80, 24));
    stand.reads("ada", "tools_state", "available");
    assert!(wait_for_screen_text(&stand.home, "ada", "╰─"));
    let lines: Vec<String> = (1..=11).map(|line| format!("my line {line}")).collect();
    let paste = format!(
        "\x1b[200~{}\r\x1b[201~\x1b[200~{}\x1b[201~",
        lines[..6].join("\r"),
        lines[6..].join("\r")
    );
    type_raw(&mut connect(&stand.home), "ada", &paste);
    assert!(wait_for_screen_text(&stand.home, "ada", "my line 11"));
    let input = stand.home.inspect_agent("ada")["input"].clone();
    assert_eq!(input["state"], "unknown", "{input}");
    stand.facade(&["send", "ada", "hello"], &[]);
    std::thread::sleep(secs(3));
    assert_eq!(stand.home.submitted_messages(), Vec::<String>::new());
    let screen = stand.home.screen("ada");
    assert!(
        lines.iter().all(|line| screen.contains(line)) && !screen.contains("hello"),
        "{screen}"
    );
    stand.facade(&["type", "ada", "--key", "Ctrl+C"], &[]);
    assert!(
        wait_until(secs(30), || !stand.home.submitted_messages().is_empty()),
        "{}",
        stand.home.screen("ada")
    );
    let taken = stand.home.submitted_messages();
    assert!(
        taken.len() == 1 && taken[0].ends_with("\nhello "),
        "{taken:?}"
    );
}

/// Messages of every size reach the CLI in a small terminal and a large one: those its input shows
/// whole, those that fill it or scroll it, and those it shows as a placeholder.
fn messages_of_every_size_arrive(provider: &'static Provider) {
    let lines = |count: usize| {
        let lines: Vec<String> = (1..=count).map(|line| format!("line {line}")).collect();
        lines.join("\n")
    };
    let words = |characters: usize| {
        // MSG-34: A clipped Windows console paste needs a unique visible ending.
        let words: String = (1..=characters.div_ceil(19))
            .map(|part| format!("words in part {part:04} "))
            .collect();
        words.trim_end().to_owned()
    };
    let mut failed = Vec::new();
    for (size, (cols, rows)) in [("small", (80, 24)), ("large", (120, 50))] {
        for (what, text) in [
            ("3 lines", lines(3)),
            ("8 lines", lines(8)),
            ("9 lines", lines(9)),
            ("20 lines", lines(20)),
            ("500 characters", words(500)),
            ("700 characters", words(700)),
            ("900 characters", words(900)),
            ("2000 characters", words(2000)),
        ] {
            // Devin shows every paste whole, and its frame's height is not known.
            if provider.native == Native::Devin && text.len() > 1000 {
                continue;
            }
            let stand = Stand::new(provider, size);
            stand.start(None, None, (cols, rows));
            stand.reads("ada", "tools_state", "available");
            stand.home.run_facade(&["send", "ada", &text, "-w"]);
            let received = wait_until(secs(10), || !stand.home.submitted_messages().is_empty());
            let taken = stand.home.submitted_messages();
            let whole = received && taken.len() == 1 && taken[0].ends_with(&format!("\n{text} "));
            if !whole {
                let input = stand.home.inspect_agent("ada")["input"].clone();
                failed.push(format!("{what} at {cols}x{rows}: {input}"));
            }
        }
    }
    assert!(failed.is_empty(), "{}: {failed:#?}", provider.cli);
}

/// Devin reads the person's own configuration folder, where its commands find the person's other
/// programs' settings, and an agent it starts through Facade Framework's tools gets that folder too.
#[cfg(unix)]
#[test]
fn an_agent_devin_starts_gets_the_person_s_configuration_folder() {
    let stand = Stand::new(&DEVIN, "nested");
    stand.write_own_settings();
    let own = stand.place.user.join(".config");
    let printed = stand.home.folder().join("child.env");
    let script = format!(
        "env | awk '/^(XDG_CONFIG_HOME|FACADE_DEVIN_ORIGINAL_CONFIG_HOME)=/' > '{0}.part'; mv '{0}.part' '{0}'; sleep 60",
        printed.display()
    );
    stand
        .home
        .add_custom_cli_with("child-sh", &shell(), &["-c", &script]);
    stand.start(None, None, (120, 30));
    stand.reads("ada", "tools_state", "available");
    let pid = stand.row("ada")["pid"].as_i64().unwrap() as i32;
    let devin = facade_base::unix_process::environment(&process_identity(pid))
        .unwrap()
        .unwrap();
    assert_eq!(PathBuf::from(&devin["XDG_CONFIG_HOME"]), own);
    let args = stand.arguments();
    let given = Given {
        args: &args,
        home: &stand.home.path,
        user: &stand.place.user,
        project: &stand.place.project,
    };
    let config = json!({ "mcpServers": { "facade": given.server(&DEVIN) } });
    // Devin gives the launcher the run's credential through its environment.
    let relay = mcp_command(&config, &stand.home.path, |program| {
        let mut command = stand.home.command(program);
        command.env("FACADE_RUN_TOKEN", &devin["FACADE_RUN_TOKEN"]);
        command
    });
    let mut tools = McpTestClient::spawn(&stand.home, relay.unwrap());
    let started = tools.call(
        "start_agent",
        json!({ "name": "child", "cli": "child-sh", "folder": stand.place.project }),
    );
    assert_eq!(started["status"], "success", "{started}");
    let checks_environment = || {
        assert!(
            wait_until(secs(30), || printed.exists()),
            "{}",
            stand.home.daemon_log()
        );
        let child = std::fs::read_to_string(&printed).unwrap();
        assert_eq!(child.trim(), format!("XDG_CONFIG_HOME={}", own.display()));
        std::fs::remove_file(&printed).unwrap();
    };
    checks_environment();

    let start = stand
        .home
        .command(&test_binaries().facade)
        .envs(&devin)
        .current_dir(&stand.place.project)
        .args(["start", "-d", "--name", "terminal-child", "child-sh"])
        .output()
        .unwrap();
    assert!(
        start.status.success(),
        "{}{}",
        stdout(&start),
        stderr(&start)
    );
    checks_environment();
}
