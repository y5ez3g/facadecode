//! The performance suites: `--suite core`, `--suite scale`, `--suite stress` (`stress.rs`),
//! `--suite quick` (`quick.rs`) and `--suite ramp` (`ramp.rs`). Each writes its samples, manifest,
//! summary and table to `--out` (see `facade_scenarios::perf`).
//!
//! The CLI is the fake CLI standing in for a real one (`--stand-in`, `grok` by default): installed
//! under that CLI's program name and drawn as it (`FAKECLI_LOOK`), so a release package reads it
//! with that CLI's own rule. Grok Build's look starts at once here (`FAKECLI_GROK_START_MS=0`),
//! in Facade and in the controls alike.
//!
//! Every Facade process of a test home is started with the `FACADE_PERF_*` variables of this
//! program's environment, which select the thread and cache settings under trial. Each cell runs in three batches; in each, every sample is taken
//! right after its control, and the cell's unavoidable part L comes from that control and from
//! the fake CLI's own key log (`FAKECLI_KEYLOG`), on the clock of `facade_base::perf::now_ns`.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio};
use std::time::{Duration, Instant};

use facade_scenarios::perf::{self, Recorder, Sample, now_ns};
use facade_scenarios::serde_json::{Map, Value, json};
use facade_scenarios::*;

#[path = "fleet_report.rs"]
pub(crate) mod fleet_report;
#[path = "quick.rs"]
mod quick;
#[path = "ramp.rs"]
mod ramp;
#[path = "real.rs"]
mod real;
#[path = "relay.rs"]
pub(crate) mod relay;
#[path = "stress.rs"]
mod stress;

/// What `--suite ramp --real` runs: the CLIs (`--clis`), the Facade home it starts them in
/// (`--home`), and their shared working folder (`--workdir`).
pub struct RealOptions {
    pub clis: PathBuf,
    pub home: PathBuf,
    pub workdir: PathBuf,
}

pub struct SuiteOptions {
    pub suite: String,
    pub samples: usize,
    pub out: PathBuf,
    pub role: String,
    /// The installed build's folder, with `facade` and `facade-mcp`; None for the workspace's.
    pub bin_dir: Option<PathBuf>,
    /// Measurement build: the test home gets the `perf` folder its processes write records to.
    pub perf: bool,
    pub stand_in: String,
    /// Agents for R2.
    pub levels: Vec<usize>,
    /// Flooding agents and how long they flood, for R3.
    pub flooders: usize,
    pub flood_seconds: u64,
    /// How long R1 samples each case.
    pub idle_seconds: u64,
    /// The wait before Enter the CLI really needs, part of S1's L; the rule's own is only noted.
    pub enter_need_ms: f64,
    /// `--suite stress`: agents taking messages, how long the load and the rest after it last, how
    /// long the warm-up is, and how often it all is sampled.
    pub load_agents: usize,
    pub load_seconds: u64,
    pub rest_seconds: u64,
    pub warmup_seconds: u64,
    pub sample_seconds: u64,
    /// After R3, how long to sample the daemon once the flooders are stopped; 0 skips it.
    pub r3_cooldown_seconds: u64,
    /// `--suite core`: the parts to run, of `s1` (with C5), `c2`, `s3` and `s5`; all when empty.
    pub only: Vec<String>,
    /// `--suite ramp` (`ramp.rs`): the load, whether `--levels` was given, how often a heavy
    /// agent prints and each gets a message, the budgets of the stop rule, how long a level is
    /// held, and how long memory is watched after the last.
    pub ramp_load: String,
    pub levels_given: bool,
    pub print_ms: u64,
    pub message_every_ms: u64,
    pub echo_budget_ms: f64,
    pub message_budget_ms: f64,
    pub hold_seconds: u64,
    pub cooldown_seconds: u64,
    /// `--suite ramp --real`: real CLIs, from the operator's own environment.
    pub real: Option<RealOptions>,
    pub relay: Option<relay::Options>,
    /// `--suite flower`: the plan file (`relay/flower.rs`).
    pub flower: Option<PathBuf>,
    pub ready_timeout_seconds: u64,
    pub busy_timeout_seconds: u64,
    /// `--suite ramp --real`: hold the first level this long instead (0: the ramp), and leave it
    /// idle this long after.
    pub soak_seconds: u64,
    pub idle_after_seconds: u64,
    /// `--suite ramp --real`: start a level's agents in waves of this many; 0 for all at once.
    pub start_wave: usize,
    /// `--suite quick`: an earlier run's `summary.json` to check against.
    pub baseline: Option<PathBuf>,
}

/// The flower suite writes its own manifest and reports, and exits 1 unless every level completes.
#[cfg(unix)]
fn flower(options: &SuiteOptions) {
    match relay::flower::run(options) {
        Ok(true) => {}
        Ok(false) => std::process::exit(1),
        Err(error) => {
            eprintln!("flower stopped: {error:#}");
            std::process::exit(1);
        }
    }
}

#[cfg(not(unix))]
fn flower(_: &SuiteOptions) {
    panic!("the flower suite runs on macOS and Linux");
}

const BATCHES: u32 = 3;

/// The variables of the settings under trial, passed to every Facade process.
const TRIAL_VARIABLES: &[&str] = &[
    "FACADE_PERF_WORKERS",
    "FACADE_PERF_BLOCKING_MAX",
    "FACADE_PERF_BLOCKING_KEEPALIVE_MS",
    "FACADE_PERF_SQLITE_CACHE_KIB",
];

fn trial_env() -> Vec<(&'static str, String)> {
    TRIAL_VARIABLES
        .iter()
        .filter_map(|name| Some((*name, std::env::var(name).ok()?)))
        .collect()
}

pub fn run(options: SuiteOptions) {
    if options.suite == "flower" {
        flower(&options);
        return;
    }
    let mut fields = Map::new();
    fields.insert("suite".into(), json!(options.suite));
    fields.insert("samples_per_cell".into(), json!(options.samples));
    fields.insert("stand_in".into(), json!(options.stand_in));
    fields.insert("measurement_build".into(), json!(options.perf));
    fields.insert("build".into(), json!(build_version()));
    if let Some(dir) = &options.bin_dir {
        fields.insert("package_folder_hash".into(), json!(folder_hash(dir)));
    }
    let trial: Map<String, Value> = trial_env()
        .into_iter()
        .map(|(name, value)| (name.to_string(), json!(value)))
        .collect();
    fields.insert("trial_settings".into(), Value::Object(trial));
    let manifest = perf::manifest(&options.role, fields);
    let mut recorder = Recorder::create(&options.out, manifest).expect("the output folder");
    println!("== suite {} into {}", options.suite, options.out.display());
    match options.suite.as_str() {
        "core" => core(&options, &mut recorder),
        "scale" => scale(&options, &mut recorder),
        "stress" => stress::stress(&options, &mut recorder),
        "quick" => quick::quick(&options, &mut recorder),
        "ramp" if options.real.is_some() => real::ramp(&options, &mut recorder),
        "ramp" => ramp::ramp(&options, &mut recorder),
        "relay" => relay::run(&options, &mut recorder),
        other => panic!("unknown suite {other}: core, scale, stress, quick, ramp, relay or flower"),
    }
    let summary = recorder.finish().expect("the summary is written");
    print!("\n{}", perf::table(&summary));
    if options.suite == "quick" {
        // Its verdict is its counts and the baseline's, not the budget.
        let Some(baseline) = &options.baseline else {
            return;
        };
        let baseline: Value = std::fs::read_to_string(baseline)
            .ok()
            .and_then(|text| facade_scenarios::serde_json::from_str(&text).ok())
            .expect("the baseline summary");
        let mut failed = quick::against_baseline(&summary, &baseline);
        failed.extend(
            summary["cells"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|cell| cell["failures"].as_u64().unwrap_or(0) > 0)
                .map(|cell| format!("{} failed: {}", cell["cell"], cell["errors"])),
        );
        if !failed.is_empty() {
            eprintln!("\nFAILED:\n  {}", failed.join("\n  "));
            std::process::exit(1);
        }
        return;
    }
    let failed: Vec<&str> = summary["cells"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|cell| cell["pass"] == false)
        .filter_map(|cell| cell["cell"].as_str())
        .collect();
    if !failed.is_empty() {
        eprintln!("\ncells that did not pass: {}", failed.join(", "));
        std::process::exit(1);
    }
}

/// `facade --version` of the build under test.
fn build_version() -> String {
    Command::new(&test_binaries().facade)
        .arg("--version")
        .output()
        .map(|out| stdout(&out).trim().to_string())
        .unwrap_or_default()
}

/// The SHA-256 of each program of the installed build, so a report names exactly what ran.
fn folder_hash(dir: &Path) -> Value {
    let mut hashes = Map::new();
    for name in ["facade", "facade-mcp"] {
        let program = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        hashes.insert(
            name.into(),
            json!(perf::file_sha256(&program).unwrap_or_default()),
        );
    }
    Value::Object(hashes)
}

fn ms_since(began: Instant) -> f64 {
    began.elapsed().as_secs_f64() * 1000.0
}

/// A test home with the stand-in installed, and the samples it records.
struct Bench<'a> {
    home: TestHome,
    options: &'a SuiteOptions,
    /// The folder with the stand-in under its CLI's program name.
    programs: PathBuf,
    keylogs: PathBuf,
}

/// An agent running the stand-in.
struct Agent {
    id: String,
    keylog: PathBuf,
}

impl<'a> Bench<'a> {
    fn new(options: &'a SuiteOptions, name: &str) -> Bench<'a> {
        let home = TestHome::new(name);
        if options.perf {
            std::fs::create_dir_all(home.path.join("perf")).expect("the perf folder");
        }
        let programs = home.folder().join("stand-in");
        install_program(&programs, &options.stand_in, &test_binaries().fakecli);
        let keylogs = home.folder().join("keylogs");
        std::fs::create_dir_all(&keylogs).expect("the key log folder");
        let bench = Bench {
            home,
            options,
            programs,
            keylogs,
        };
        // The keeper and daemon start here, with the settings under trial, before anything
        // connects.
        let output = bench
            .facade(&["daemon", "--detach"])
            .output()
            .expect("facade runs");
        assert!(output.status.success(), "the daemon: {}", stderr(&output));
        bench
    }

    fn path(&self) -> String {
        format!(
            "{}{PATH_SEPARATOR}{}",
            self.programs.display(),
            self.home.test_path()
        )
    }

    /// The program `name` (`facade`, `facade-mcp`) as a person runs it: the test home's own
    /// launcher in `framework/bin`, which the first command installed, or the build under test
    /// before that. Run from another home's folder, the program would start this home's launcher
    /// and, on Windows, wait for it: a second process start in every command.
    fn program(&self, name: &str) -> PathBuf {
        let launcher = self
            .home
            .path
            .join("framework")
            .join("bin")
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        if launcher.exists() {
            return launcher;
        }
        match name {
            "facade-mcp" => test_binaries().mcp.clone(),
            _ => test_binaries().facade.clone(),
        }
    }

    fn facade(&self, args: &[&str]) -> Command {
        let mut command = self.home.command(self.program("facade"));
        command
            .args(args)
            .env("PATH", self.path())
            .envs(trial_env())
            .stdin(Stdio::null());
        command
    }

    /// Runs `facade <args>` and times it from its start to its exit.
    fn timed(&self, args: &[&str]) -> (f64, Output) {
        let mut command = self.facade(args);
        let began = Instant::now();
        let output = command.output().expect("facade runs");
        (ms_since(began), output)
    }

    /// The stand-in's variables for agent `name`.
    fn stand_in_env(&self, name: &str) -> Vec<(&'static str, String)> {
        vec![
            ("FAKECLI_LOOK", look(&self.options.stand_in).to_string()),
            ("FAKECLI_GROK_START_MS", "0".to_string()),
            (
                "FAKECLI_KEYLOG",
                self.keylogs
                    .join(format!("{name}.keys"))
                    .display()
                    .to_string(),
            ),
        ]
    }

    /// `facade start -d --name <name> <stand-in>`: the agent, and how long the command took.
    fn start(&self, name: &str) -> Result<(Agent, f64), String> {
        self.start_with(name, &[])
    }

    /// [`Bench::start`] with more variables for the stand-in.
    fn start_with(&self, name: &str, env: &[(&str, String)]) -> Result<(Agent, f64), String> {
        let mut command = self.facade(&["start", "-d", "--name", name, &self.options.stand_in]);
        command.envs(self.stand_in_env(name));
        command.envs(env.iter().map(|(key, value)| (*key, value.as_str())));
        let began = Instant::now();
        let output = command.output().expect("facade runs");
        let took = ms_since(began);
        if !output.status.success() {
            return Err(format!("start failed: {}", stderr(&output).trim()));
        }
        let agent = Agent {
            id: started_id(&stdout(&output)),
            keylog: self.keylogs.join(format!("{name}.keys")),
        };
        Ok((agent, took))
    }

    /// Starts `name` and waits for it to be Idle.
    fn start_idle(&self, wire: &mut Wire, name: &str) -> Agent {
        let (agent, _) = self
            .start(name)
            .unwrap_or_else(|err| panic!("{name}: {err}"));
        assert!(
            wait_idle(wire, &agent.id, secs(60)),
            "{name} did not become idle: {}",
            self.home.screen(&agent.id)
        );
        agent
    }

    /// The fake CLIs' submissions that hold `token`.
    fn submissions_of(&self, token: &str) -> usize {
        self.home
            .submitted_messages()
            .iter()
            .filter(|text| text.lines().any(|line| line.trim_end() == token))
            .count()
    }

    /// Waits until the stand-in submitted `token`: how many times it did.
    fn delivered(&self, token: &str, timeout: Duration) -> usize {
        let mut count = 0;
        wait_briefly(timeout, || {
            count = self.submissions_of(token);
            count > 0
        });
        count
    }

    /// The controls taken right before a sample: `facade --version` (a process of the same
    /// program, start to exit) and a hello on a new connection to the daemon (one local round
    /// trip with its connect).
    fn control(&self, recorder: &mut Recorder, batch: u32, i: u32) -> (f64, f64) {
        let (version_ms, output) = self.timed(&["--version"]);
        let mut sample =
            Sample::new(&self.options.suite, "control.version", batch, i).total(version_ms);
        if !output.status.success() {
            sample = sample.failed("facade --version failed");
        }
        record(recorder, sample);
        let began = Instant::now();
        let answered = self.home.hello_result().is_some();
        let hello_ms = ms_since(began);
        let mut sample =
            Sample::new(&self.options.suite, "control.hello", batch, i).total(hello_ms);
        if !answered {
            sample = sample.failed("no hello");
        }
        record(recorder, sample);
        (version_ms, hello_ms)
    }

    fn per_batch(&self) -> u32 {
        (self.options.samples as u32).div_ceil(BATCHES).max(1)
    }
}

/// The fake CLI's look for a CLI's name.
fn look(cli: &str) -> &str {
    match cli {
        "kiro-cli" => "kiro",
        other => other,
    }
}

/// The machine's load average as a batch begins, in the manifest: the paired controls carry the
/// comparison, and the load says how busy the machine was meanwhile.
fn note_load(recorder: &mut Recorder, batch: u32) {
    let key = format!("load_{}_batch{batch}", now_ns());
    let _ = recorder.note(&key, json!(perf::load()));
}

fn record(recorder: &mut Recorder, sample: Sample) {
    recorder.add(&sample).expect("the sample is written");
}

/// A guest's MCP connection through `facade-mcp --guest`, read as the answers come: a call's
/// time ends when its answer's line is read.
struct Guest {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next: u64,
}

impl Guest {
    fn open(bench: &Bench) -> Guest {
        let mut command = bench.home.command(bench.program("facade-mcp"));
        let mut child = command
            .args(["--guest", "claude"])
            .env("PATH", bench.path())
            .env("CLAUDE_CODE_SESSION_ID", "perf-guest")
            .envs(trial_env())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("facade-mcp runs");
        let mut guest = Guest {
            input: child.stdin.take().expect("its input"),
            output: BufReader::new(child.stdout.take().expect("its output")),
            child,
            next: 0,
        };
        let initialized = guest.request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": { "name": "perf", "version": "1" },
            }),
        );
        assert!(initialized["result"].is_object(), "{initialized}");
        guest.write(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        let listed = guest.request("tools/list", json!({}));
        assert!(listed["result"]["tools"].is_array(), "{listed}");
        guest
    }

    fn write(&mut self, message: &Value) {
        self.input
            .write_all(format!("{message}\n").as_bytes())
            .and_then(|()| self.input.flush())
            .expect("facade-mcp takes input");
    }

    /// Sends a request and reads lines until its answer: notifications are skipped.
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let mut line = String::new();
        loop {
            line.clear();
            if self.output.read_line(&mut line).unwrap_or(0) == 0 {
                return json!({ "error": "facade-mcp ended" });
            }
            let Ok(frame) = facade_scenarios::serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if frame["id"] == id {
                return frame;
            }
        }
    }

    /// Calls a tool: its result's envelope, `{"status": ..., "data": ...}`, or the error.
    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let answer = self.request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        );
        let result = &answer["result"];
        if result["structuredContent"].is_object() {
            return result["structuredContent"].clone();
        }
        result["content"][0]["text"]
            .as_str()
            .and_then(|text| facade_scenarios::serde_json::from_str(text).ok())
            .unwrap_or(answer)
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A daemon connection read as its answers come: a call's time ends when its answer's line is
/// read. The scenario `DaemonTestClient` looks for answers every 50 ms, which would be part of
/// what is measured.
struct Wire {
    input: facade_base::paths::ClientSocket,
    output: BufReader<facade_base::paths::ClientSocket>,
    next: u64,
    hello: Value,
}

impl Wire {
    /// Connects to `home`'s daemon and says hello. A daemon just started may not listen yet, on
    /// Windows a while after `daemon --detach` returns: it tries again for up to a minute.
    fn open(home: &TestHome) -> Wire {
        Wire::open_socket(&home.daemon_socket()).unwrap_or_else(|err| {
            panic!(
                "the test daemon does not listen: {err}\n{}",
                home.daemon_log()
            )
        })
    }

    /// [`Wire::open`] for the daemon socket `socket`.
    fn open_socket(socket: &Path) -> std::io::Result<Wire> {
        let until = Instant::now() + secs(60);
        let input = loop {
            match facade_base::paths::ClientSocket::connect(socket) {
                Ok(input) => break input,
                Err(err) if Instant::now() >= until => return Err(err),
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        let output = BufReader::new(input.try_clone().expect("the connection's other end"));
        let mut wire = Wire {
            input,
            output,
            next: 0,
            hello: Value::Null,
        };
        let hello = wire.request(
            "hello",
            json!({ "api_versions": DAEMON_API_VERSIONS, "build": "test", "kind": "terminal" }),
        );
        assert!(hello["result"].is_object(), "the daemon's hello: {hello}");
        wire.hello = hello["result"].clone();
        Ok(wire)
    }

    /// Sends a request and reads lines until its answer: notifications are skipped.
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        let line = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        if self
            .input
            .write_all(format!("{line}\n").as_bytes())
            .is_err()
        {
            return json!({ "error": "the daemon's connection closed" });
        }
        let mut line = String::new();
        loop {
            line.clear();
            if self.output.read_line(&mut line).unwrap_or(0) == 0 {
                return json!({ "error": "the daemon's connection closed" });
            }
            let Ok(frame) = facade_scenarios::serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if frame["id"] == id && frame.get("method").is_none() {
                return frame;
            }
        }
    }

    fn call(&mut self, op: &str, args: Value) -> Value {
        self.request("call", json!({ "op": op, "args": args }))
    }

    /// Writes a call without waiting for its answer: its request ID.
    fn send_call(&mut self, op: &str, args: Value) -> u64 {
        self.next += 1;
        let line = json!({
            "jsonrpc": "2.0", "id": self.next, "method": "call",
            "params": { "op": op, "args": args },
        });
        let _ = self.input.write_all(format!("{line}\n").as_bytes());
        self.next
    }

    /// The next answer to arrive, notifications skipped; None once the connection closes.
    fn next_answer(&mut self) -> Option<Value> {
        let mut line = String::new();
        loop {
            line.clear();
            if self.output.read_line(&mut line).unwrap_or(0) == 0 {
                return None;
            }
            let Ok(frame) = facade_scenarios::serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if frame.get("id").is_some() && frame.get("method").is_none() {
                return Some(frame);
            }
        }
    }
}

/// Polls every millisecond: [`wait_until`]'s 50 ms would be part of what is measured.
fn wait_briefly(timeout: Duration, mut check: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + timeout;
    loop {
        if check() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        pause();
    }
}

/// A millisecond between polls. Windows sleeps at least its 15.6 ms timer tick, which would be
/// part of what is measured: there the poll yields instead, keeping a core busy while it waits.
fn pause() {
    if cfg!(windows) {
        let until = Instant::now() + Duration::from_millis(1);
        while Instant::now() < until {
            std::thread::yield_now();
        }
    } else {
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Polls the daemon for agent `id`'s state until it is Idle.
fn wait_idle(wire: &mut Wire, id: &str, timeout: Duration) -> bool {
    wait_briefly(timeout, || {
        wire.call("agent.inspect", json!({ "target": id }))["result"]["agent"]["state"] == "idle"
    })
}

/// When a starting agent's steps were first seen from the daemon, in ms from `began`: its input
/// usable on the screen, its tools connected (the relay started and initialized), and Idle.
struct StartSeen {
    input_ms: Option<f64>,
    tools_ms: Option<f64>,
    idle_ms: Option<f64>,
}

fn watch_start(wire: &mut Wire, id: &str, began: Instant, timeout: Duration) -> StartSeen {
    let mut seen = StartSeen {
        input_ms: None,
        tools_ms: None,
        idle_ms: None,
    };
    wait_briefly(timeout, || {
        let inspected = wire.call("agent.inspect", json!({ "target": id }));
        let result = &inspected["result"];
        let now = ms_since(began);
        if seen.input_ms.is_none() && result["input"]["state"] == "usable" {
            seen.input_ms = Some(now);
        }
        if seen.tools_ms.is_none() && result["agent"]["tools_state"] == "available" {
            seen.tools_ms = Some(now);
        }
        if result["agent"]["state"] == "idle" {
            seen.idle_ms = Some(now);
        }
        seen.idle_ms.is_some()
    });
    seen
}

/// A reply's two hops: the question in, until the CLI's frame after its Enter, and the reply
/// out, the rest of the round trip; only the first types into a CLI.
trait Hops {
    fn parts_of_hops(self, since: u64, cleared_ns: u64, t_ms: f64) -> Self;
}

impl Hops for Sample {
    fn parts_of_hops(self, since: u64, cleared_ns: u64, t_ms: f64) -> Self {
        let hop_in = cleared_ns.saturating_sub(since) as f64 / 1e6;
        self.part("hop_in_ms", hop_in)
            .part("hop_out_ms", (t_ms - hop_in).max(0.0))
    }
}

/// The key log: `(kind, ns)` for each read of input (`in`, `paste`, `enter`) and frame (`out`).
fn key_log(path: &Path) -> Vec<(String, u64)> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            Some((words.next()?.to_string(), words.next()?.parse().ok()?))
        })
        .collect()
}

/// The first entry of `kind` at or after `since`, from position `from`: its position and time.
fn next(log: &[(String, u64)], from: usize, kind: &str, since: u64) -> Option<(usize, u64)> {
    log.iter()
        .enumerate()
        .skip(from)
        .find(|(_, (what, at))| what == kind && *at >= since)
        .map(|(k, (_, at))| (k, *at))
}

/// What the key log shows of a message delivered after `since`: the CLI's own time (paste read to
/// the frame with the draft, plus Enter read to the frame after it), the time from the draft's
/// frame to the Enter's read, and when the cleared frame was written.
struct Delivery {
    cli_ms: f64,
    /// The CLI's parts: the paste read to the frame with the draft, the Enter read to the frame
    /// after it.
    paste_to_draft_ms: f64,
    enter_to_cleared_ms: f64,
    /// Facade's wait from the draft's frame to the Enter's read, the rule's wait in it.
    draft_to_enter_ms: f64,
    paste_ns: u64,
    cleared_ns: u64,
}

impl Delivery {
    /// The parts of a delivery that started at `since` and whose sender had its answer `t_ms`
    /// later: before the paste, the CLI's and Facade's parts, and after the cleared frame.
    fn parts(&self, since: u64, t_ms: f64) -> [(&'static str, f64); 5] {
        let before = self.paste_ns.saturating_sub(since) as f64 / 1e6;
        let cleared = self.cleared_ns.saturating_sub(since) as f64 / 1e6;
        [
            ("start_to_paste_ms", before),
            ("paste_to_draft_ms", self.paste_to_draft_ms),
            ("draft_to_enter_ms", self.draft_to_enter_ms),
            ("enter_to_cleared_ms", self.enter_to_cleared_ms),
            ("cleared_to_answer_ms", t_ms - cleared),
        ]
    }
}

fn delivery(log: &[(String, u64)], since: u64) -> Option<Delivery> {
    let (p, paste) = next(log, 0, "paste", since)?;
    let (d, draft) = next(log, p, "out", paste)?;
    let (e, enter) = next(log, d, "enter", draft)?;
    let (_, cleared) = next(log, e, "out", enter)?;
    Some(Delivery {
        cli_ms: ((draft - paste) + (cleared - enter)) as f64 / 1e6,
        paste_to_draft_ms: (draft - paste) as f64 / 1e6,
        enter_to_cleared_ms: (cleared - enter) as f64 / 1e6,
        draft_to_enter_ms: (enter - draft) as f64 / 1e6,
        paste_ns: paste,
        cleared_ns: cleared,
    })
}

/// The CLI's own time for a key read at or after `since`: the read to the frame it drew.
fn echo_cli_ms(log: &[(String, u64)], since: u64) -> Option<f64> {
    let (k, read) = next(log, 0, "in", since)?;
    let (_, drawn) = next(log, k, "out", read)?;
    Some((drawn - read) as f64 / 1e6)
}

/// The wait before Enter that the stand-in's rule asks for (`paste.enter_ms`), from the rules
/// of this source tree: the stand-in itself needs none.
fn rule_enter_ms(cli: &str) -> f64 {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../rules")
        .join(format!("{cli}.json"));
    std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| facade_scenarios::serde_json::from_str::<Value>(&text).ok())
        .and_then(|rule| rule["paste"]["enter_ms"].as_f64())
        .unwrap_or(0.0)
}

fn core(options: &SuiteOptions, recorder: &mut Recorder) {
    let bench = Bench::new(options, "perfcore");
    let mut wire = Wire::open(&bench.home);
    let agent = bench.start_idle(&mut wire, "target");
    let mut guest = Guest::open(&bench);
    // Warm-up, untimed: the first message and query of a home take paths the rest do not.
    let _ = bench.timed(&["send", "-w", &agent.id, "perf-warmup"]);
    let _ = bench.timed(&["list"]);
    let enter_rule_ms = rule_enter_ms(&options.stand_in);
    recorder
        .note("enter_rule_ms", json!(enter_rule_ms))
        .expect("the manifest is written");
    recorder
        .note("only", json!(options.only))
        .expect("the manifest is written");
    let runs = |part: &str| options.only.is_empty() || options.only.iter().any(|only| only == part);
    if runs("s1") {
        println!("== S1 send, C5 queries");
        s1_and_c5(&bench, recorder, &mut guest, &agent, enter_rule_ms);
    }
    if runs("c2") {
        println!("== C2 replies");
        c2(&bench, recorder, &mut guest, &agent);
    }
    if runs("s3") {
        println!("== S3 keystroke echo");
        s3(&bench, recorder, &agent);
    }
    if runs("s5") {
        println!("== S5 start");
        s5(&bench, recorder, &mut wire);
    }
}

/// S1 and C5, each sample after its control.
fn s1_and_c5(
    bench: &Bench,
    recorder: &mut Recorder,
    guest: &mut Guest,
    agent: &Agent,
    enter_rule_ms: f64,
) {
    let suite = &bench.options.suite;
    let cli = format!("{}-standin", bench.options.stand_in);
    for batch in 1..=BATCHES {
        note_load(recorder, batch);
        for i in 0..bench.per_batch() {
            // S1 through the Shell, `send -w`: until the CLI took it.
            let (version_ms, hello_ms) = bench.control(recorder, batch, i);
            let token = format!("perf-w-{batch}-{i}");
            let since = now_ns();
            let (t, output) = bench.timed(&["send", "-w", &agent.id, &token]);
            let count = bench.delivered(&token, secs(5));
            let cell = format!("s1.send-w.local.{cli}");
            let mut sample = Sample::new(suite, &cell, batch, i)
                .total(t)
                .part("version_ms", version_ms)
                .part("hello_ms", hello_ms)
                .part("enter_rule_ms", enter_rule_ms);
            sample.at_ns = since;
            let log = key_log(&agent.keylog);
            match delivery(&log, since) {
                Some(seen) => {
                    sample = sample.unavoidable_parts(&[
                        ("cli_ms", seen.cli_ms),
                        ("enter_need_ms", bench.options.enter_need_ms),
                        ("version_ms", version_ms),
                        ("hello_ms", hello_ms),
                    ]);
                    for (name, value) in seen.parts(since, t) {
                        sample = sample.part(name, value);
                    }
                }
                None => sample = sample.failed("the key log shows no delivery"),
            }
            if !output.status.success() {
                sample = sample.failed(format!("send -w: {}", stderr(&output).trim()));
            } else if count != 1 {
                sample = sample.failed(format!("submitted {count} times"));
            }
            record(recorder, sample);

            // S1 through MCP, `send_message`: until the sender has its receipt.
            let (_, hello_ms) = bench.control(recorder, batch, i);
            let token = format!("perf-m-{batch}-{i}");
            let since = now_ns();
            let began = Instant::now();
            let answer = guest.call("send_message", json!({ "to": agent.id, "text": token }));
            let t = ms_since(began);
            let count = bench.delivered(&token, secs(5));
            let mut sample = Sample::new(suite, &format!("s1.send_message.local.{cli}"), batch, i)
                .total(t)
                .unavoidable_parts(&[("hello_ms", hello_ms)]);
            sample.at_ns = since;
            let log = key_log(&agent.keylog);
            if let Some(seen) = delivery(&log, since) {
                sample = sample
                    .part("cli_ms", seen.cli_ms)
                    .part("delivered_ms", (seen.cleared_ns - since) as f64 / 1e6);
            }
            if answer["status"] != "success" {
                sample = sample.failed(format!("send_message: {answer}"));
            } else if count != 1 {
                sample = sample.failed(format!("submitted {count} times"));
            }
            record(recorder, sample);

            // C5: queries, each a Shell command or an MCP call, against the same controls.
            let (version_ms, hello_ms) = bench.control(recorder, batch, i);
            for (name, args) in [
                ("list", vec!["list"]),
                ("list-local", vec!["list", "--local"]),
                ("status", vec!["status"]),
                ("screen", vec!["screen", agent.id.as_str()]),
            ] {
                let (t, output) = bench.timed(&args);
                let mut sample = Sample::new(suite, &format!("c5.{name}.local"), batch, i)
                    .total(t)
                    .unavoidable_parts(&[("version_ms", version_ms), ("hello_ms", hello_ms)]);
                if !output.status.success() {
                    sample = sample.failed(format!("{name}: {}", stderr(&output).trim()));
                }
                record(recorder, sample);
            }
            for tool in ["list_agents", "read_messages"] {
                let began = Instant::now();
                let answer = guest.call(tool, json!({}));
                let t = ms_since(began);
                let mut sample = Sample::new(suite, &format!("c5.{tool}.local"), batch, i)
                    .total(t)
                    .unavoidable_parts(&[("hello_ms", hello_ms)]);
                if answer["status"] != "success" {
                    sample = sample.failed(format!("{tool}: {answer}"));
                }
                record(recorder, sample);
            }
        }
        println!("  batch {batch} done");
    }
}

/// C2: a question the stand-in answers at once (`perf-ask <n>` → `perf-reply <n>`), until the
/// answer is back: through the Shell, `send -r`, and from the guest through MCP, `send_message`
/// then `read_messages` until the reply is there. L: the stand-in's own time, the wait before
/// Enter it needs, and the controls (a process start, a hello for the question and one for the
/// reply).
fn c2(bench: &Bench, recorder: &mut Recorder, guest: &mut Guest, agent: &Agent) {
    let suite = &bench.options.suite;
    let cli = format!("{}-standin", bench.options.stand_in);
    let need = bench.options.enter_need_ms;
    for batch in 1..=BATCHES {
        note_load(recorder, batch);
        for i in 0..bench.per_batch() {
            let (version_ms, hello_ms) = bench.control(recorder, batch, i);
            let ask = format!("perf-ask r{batch}x{i}");
            let since = now_ns();
            let (t, output) = bench.timed(&["send", "-r", "-t", "30", &agent.id, &ask]);
            let mut sample =
                Sample::new(suite, &format!("c2.send-r.local.{cli}"), batch, i).total(t);
            sample.at_ns = since;
            if let Some(seen) = delivery(&key_log(&agent.keylog), since) {
                sample = sample
                    .unavoidable_parts(&[
                        ("cli_ms", seen.cli_ms),
                        ("enter_need_ms", need),
                        ("version_ms", version_ms),
                        ("hello_ms", hello_ms),
                        ("reply_hello_ms", hello_ms),
                    ])
                    .parts_of_hops(since, seen.cleared_ns, t);
            }
            let wanted = format!("perf-reply r{batch}x{i}");
            if !output.status.success() || !stdout(&output).contains(&wanted) {
                sample = sample.failed(format!(
                    "send -r: {} {}",
                    stdout(&output).trim(),
                    stderr(&output).trim()
                ));
            }
            record(recorder, sample);

            let (_, hello_ms) = bench.control(recorder, batch, i);
            let ask = format!("perf-ask g{batch}x{i}");
            let wanted = format!("perf-reply g{batch}x{i}");
            let since = now_ns();
            let began = Instant::now();
            let sent = guest.call("send_message", json!({ "to": agent.id, "text": ask }));
            let mut answered = false;
            while !answered && began.elapsed() < secs(30) {
                let read = guest.call("read_messages", json!({ "timeout_seconds": 5 }));
                answered = read.to_string().contains(&wanted);
            }
            let t = ms_since(began);
            let mut sample =
                Sample::new(suite, &format!("c2.send_message.local.{cli}"), batch, i).total(t);
            sample.at_ns = since;
            if let Some(seen) = delivery(&key_log(&agent.keylog), since) {
                sample = sample
                    .unavoidable_parts(&[
                        ("cli_ms", seen.cli_ms),
                        ("enter_need_ms", need),
                        ("hello_ms", hello_ms),
                        ("reply_hello_ms", hello_ms),
                    ])
                    .parts_of_hops(since, seen.cleared_ns, t);
            }
            if sent["status"] != "success" || !answered {
                sample = sample.failed(format!("no reply: {sent}"));
            }
            record(recorder, sample);
        }
        println!("  batch {batch} done");
    }
}

/// The stand-in's terminal input: `facade attach` to the agent, or the stand-in run directly.
fn attach_terminal(bench: &Bench, agent: &Agent) -> TestTerminal {
    let term = TestTerminal::spawn(&mut bench.facade(&["attach", &agent.id]), 100, 30);
    assert!(
        term.wait_for(secs(10), |text| !text.trim().is_empty()),
        "attach drew nothing"
    );
    term
}

/// The stand-in run directly in a terminal of its own, with its key log at `keylog`.
fn direct_terminal(bench: &Bench, keylog: &Path) -> TestTerminal {
    let program = bench.programs.join(format!(
        "{}{}",
        bench.options.stand_in,
        std::env::consts::EXE_SUFFIX
    ));
    let mut command = bench.home.command(&program);
    command
        .env("PATH", bench.path())
        .env("FAKECLI_LOOK", look(&bench.options.stand_in))
        .env("FAKECLI_GROK_START_MS", "0")
        .env("FAKECLI_KEYLOG", keylog);
    TestTerminal::spawn(&mut command, 100, 30)
}

/// Waits until `term`'s screen passes `check`: whether it did within `timeout`. First it blocks,
/// without using the CPU, until `wake` is in the output after its first `from` bytes (taken before
/// the action, so a byte already there counts); then, since the terminal's reader keeps output
/// before it draws it on the screen, it looks every 0.2 ms, taking no lock in between. On Windows
/// the block is skipped: ConPTY may send a change in pieces without the byte, and the looks spin
/// instead of sleeping the 15.6 ms timer tick.
fn until_screen(
    term: &TestTerminal,
    timeout: Duration,
    from: usize,
    wake: &[u8],
    check: impl Fn(&str) -> bool,
) -> bool {
    let end = Instant::now() + timeout;
    if !cfg!(windows) && !check(&term.text()) && !term.wait_for_bytes(from, wake, timeout) {
        return check(&term.text());
    }
    loop {
        if check(&term.text()) {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        nap(Duration::from_micros(200));
    }
}

/// A short pause: a sleep where the system's timer is fine-grained, a spin of yields on
/// Windows, whose sleeps last its 15.6 ms tick.
fn nap(pause: Duration) {
    if cfg!(windows) {
        let until = Instant::now() + pause;
        while Instant::now() < until {
            std::thread::yield_now();
        }
    } else {
        std::thread::sleep(pause);
    }
}

/// Waits until the terminal's screen passes `check`: the time it took.
fn screen_wait(
    term: &TestTerminal,
    timeout: Duration,
    check: impl Fn(&str) -> bool,
) -> Option<f64> {
    let began = Instant::now();
    // Every frame carries a control sequence.
    until_screen(term, timeout, 0, b"\x1b[", check).then(|| ms_since(began))
}

/// The draft in the input row the stand-in's looks draw, `│ ❯ <draft>  │`.
fn input_row(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (_, after) = line.split_once("❯ ")?;
        Some(
            after
                .trim_end()
                .trim_end_matches('│')
                .trim_end()
                .to_string(),
        )
    })
}

/// Types one key into `term` and times it until its input row holds exactly the draft: the
/// time and the key's start.
fn echo(term: &TestTerminal, draft: &mut String, key: u8) -> (Option<f64>, u64) {
    draft.push(key as char);
    let from = term.output_len();
    let since = now_ns();
    let began = Instant::now();
    term.send(&[key]);
    let shown = until_screen(term, secs(2), from, &[key], |text| {
        input_row(text).as_deref() == Some(draft.as_str())
    });
    (shown.then(|| ms_since(began)), since)
}

/// Submits what `term`'s input holds, and waits until it is empty again.
fn clear_input(term: &TestTerminal, draft: &mut String) {
    if input_row(&term.text()).is_some_and(|row| !row.is_empty()) {
        term.send(b"\r");
    }
    draft.clear();
    // The daemon holds keys typed after an Enter until the CLI can take input again.
    term.wait_for(secs(5), |text| {
        input_row(text).is_some_and(|row| row.is_empty())
    });
    std::thread::sleep(Duration::from_millis(300));
}

/// S3: a key's echo through `facade attach`, each after the same key into the stand-in run
/// directly (the control: the CLI's own echo and one terminal).
fn s3(bench: &Bench, recorder: &mut Recorder, agent: &Agent) {
    let suite = &bench.options.suite;
    let cli = format!("{}-standin", bench.options.stand_in);
    let control_log = bench.keylogs.join("direct-echo.keys");
    for batch in 1..=BATCHES {
        note_load(recorder, batch);
        let attach = attach_terminal(bench, agent);
        let direct = direct_terminal(bench, &control_log);
        screen_wait(&direct, secs(10), input_drawn);
        let (mut draft, mut direct_draft) = (String::new(), String::new());
        clear_input(&attach, &mut draft);
        for i in 0..bench.per_batch() {
            let key = b'a' + (i % 26) as u8;
            let (control, control_since) = echo(&direct, &mut direct_draft, key);
            let mut sample = Sample::new(suite, &format!("control.echo.direct.{cli}"), batch, i);
            sample = match control {
                Some(ms) => sample.total(ms),
                None => sample.failed("no echo"),
            };
            if let Some(cli_ms) = echo_cli_ms(&key_log(&control_log), control_since) {
                sample = sample.part("cli_ms", cli_ms);
            }
            record(recorder, sample);

            let (t, since) = echo(&attach, &mut draft, key);
            let mut sample = Sample::new(suite, &format!("s3.echo.attach.local.{cli}"), batch, i);
            sample.at_ns = since;
            sample = match t {
                Some(ms) => sample.total(ms),
                None => sample.failed("no echo"),
            };
            if let Some(control) = control {
                sample = sample.unavoidable_parts(&[("control_ms", control)]);
            }
            if let Some(cli_ms) = echo_cli_ms(&key_log(&agent.keylog), since) {
                sample = sample.part("cli_ms", cli_ms);
            }
            record(recorder, sample);
            if i % 13 == 12 {
                clear_input(&attach, &mut draft);
                clear_input(&direct, &mut direct_draft);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        clear_input(&attach, &mut draft);
        // Ctrl-] detaches.
        attach.send(b"\x1d");
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// S5: `facade start -d` until the agent is Idle, each after the control: the stand-in started
/// directly in a terminal until it draws its input.
fn s5(bench: &Bench, recorder: &mut Recorder, wire: &mut Wire) {
    let suite = &bench.options.suite;
    let cli = format!("{}-standin", bench.options.stand_in);
    let control_log = bench.keylogs.join("direct-start.keys");
    for batch in 1..=BATCHES {
        note_load(recorder, batch);
        for i in 0..bench.per_batch() {
            let began = Instant::now();
            let direct = direct_terminal(bench, &control_log);
            let drawn = screen_wait(&direct, secs(10), input_drawn);
            let control = drawn.map(|_| ms_since(began));
            let screen = direct.text();
            drop(direct);
            let mut sample = Sample::new(suite, &format!("control.start.direct.{cli}"), batch, i);
            sample = match control {
                Some(ms) => sample.total(ms),
                None => sample.failed(format!(
                    "no input drawn within 10 s; the screen: {:?}",
                    screen.trim()
                )),
            };
            record(recorder, sample);

            let name = format!("s{batch}x{i}");
            let since = now_ns();
            let began = Instant::now();
            let mut sample = Sample::new(suite, &format!("s5.start-d.local.{cli}"), batch, i);
            sample.at_ns = since;
            match bench.start(&name) {
                Ok((agent, command_ms)) => {
                    let start = watch_start(wire, &agent.id, began, secs(30));
                    sample = match start.idle_ms {
                        Some(idle) => sample.total(idle).part("command_ms", command_ms),
                        None => sample.failed("not idle within 30 s"),
                    };
                    for (name, value) in
                        [("input_ms", start.input_ms), ("tools_ms", start.tools_ms)]
                    {
                        if let Some(value) = value {
                            sample = sample.part(name, value);
                        }
                    }
                    if let Some(control) = control {
                        sample = sample.unavoidable_parts(&[("control_ms", control)]);
                    }
                    let _ = bench.timed(&["stop", &agent.id]);
                }
                Err(err) => sample = sample.failed(err),
            }
            record(recorder, sample);
        }
        println!("  batch {batch} done");
    }
}

/// Whether the stand-in's screen shows its input, ready: the prompt its looks draw, and no start
/// still under way.
fn input_drawn(text: &str) -> bool {
    text.contains('❯') && !text.contains("Starting session")
}

/// Each process of the home by kind: daemon, keeper, relay (`facade-mcp`), OpenConsole, CLI.
struct Processes {
    daemon: Option<i32>,
    keeper: Option<i32>,
    relays: Vec<i32>,
    consoles: Vec<i32>,
}

fn processes(home: &TestHome) -> Processes {
    let mut found = Processes {
        daemon: home.daemon_pid(),
        keeper: home.keeper_pid(),
        relays: Vec::new(),
        consoles: Vec::new(),
    };
    for pid in home.processes() {
        let Some(name) = perf::process_name(pid) else {
            continue;
        };
        if name.starts_with("facade-mcp") {
            found.relays.push(pid);
        } else if name.eq_ignore_ascii_case("OpenConsole.exe") {
            found.consoles.push(pid);
        }
    }
    found
}

/// Memory and resources of the home's Facade processes as sample parts: daemon, keeper, the
/// relays' total and median, OpenConsole's total, and all of them together.
fn usage_parts(home: &TestHome) -> Map<String, Value> {
    let found = processes(home);
    let mut parts = Map::new();
    let mut total = 0.0;
    for (name, pid) in [("daemon", found.daemon), ("keeper", found.keeper)] {
        if let Some(pid) = pid {
            let usage = perf::usage(pid);
            total += usage.mb;
            parts.extend(usage.parts(name));
        }
    }
    for (name, pids) in [("relay", &found.relays), ("console", &found.consoles)] {
        let mut each: Vec<f64> = pids.iter().map(|pid| perf::memory_mb(*pid)).collect();
        each.retain(|mb| mb.is_finite());
        each.sort_by(f64::total_cmp);
        let sum: f64 = each.iter().sum();
        total += sum;
        parts.insert(format!("{name}s"), json!(each.len()));
        parts.insert(format!("{name}s_mb"), json!(sum));
        if let Some(median) = perf::nearest_rank(&each, 0.5) {
            parts.insert(format!("{name}_mb"), json!(median));
        }
    }
    parts.insert("total_mb".into(), json!(total));
    parts
}

fn resource_sample(
    suite: &str,
    cell: &str,
    batch: u32,
    i: u32,
    parts: Map<String, Value>,
) -> Sample {
    let mut sample = Sample::new(suite, cell, batch, i);
    sample.parts = parts;
    sample
}

fn scale(options: &SuiteOptions, recorder: &mut Recorder) {
    let runs = |part: &str| options.only.is_empty() || options.only.iter().any(|only| only == part);
    if runs("r1") {
        println!("== R1 idle, one agent");
        r1(options, recorder);
    }
    if runs("r2") {
        println!("== R2 agents");
        r2(options, recorder);
    }
    if options.flooders > 0 && runs("r3") {
        println!("== R3 {} flooding agents", options.flooders);
        r3(options, recorder);
    }
}

/// Samples the daemon and keeper every second for `seconds`, and their CPU over the whole.
fn sample_idle(bench: &Bench, recorder: &mut Recorder, cell: &str, batch: u32, seconds: u64) {
    let suite = &bench.options.suite;
    // From the lock records: asking the daemon would be activity that keeps it awake.
    let pid = |service: &str| bench.home.lock_record(service).map(|(pid, _)| pid);
    let (Some(daemon), Some(keeper)) = (pid("daemon"), pid("keeper")) else {
        record(
            recorder,
            Sample::new(suite, cell, batch, 0).failed("the daemon or keeper is not running"),
        );
        return;
    };
    let cpu_before = perf::cpu_seconds(daemon) + perf::cpu_seconds(keeper);
    let began = Instant::now();
    for i in 0..seconds as u32 {
        let next = began + Duration::from_secs(u64::from(i) + 1);
        let mut parts = perf::usage(daemon).parts("daemon");
        parts.extend(perf::usage(keeper).parts("keeper"));
        let total = parts["daemon_mb"].as_f64().unwrap_or(f64::NAN)
            + parts["keeper_mb"].as_f64().unwrap_or(f64::NAN);
        parts.insert("total_mb".into(), json!(total));
        record(recorder, resource_sample(suite, cell, batch, i, parts));
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
    let cpu = perf::cpu_seconds(daemon) + perf::cpu_seconds(keeper) - cpu_before;
    let mut parts = Map::new();
    parts.insert(
        "cpu_percent".into(),
        json!(100.0 * cpu / began.elapsed().as_secs_f64()),
    );
    record(
        recorder,
        resource_sample(suite, &format!("{cell}.cpu"), batch, 0, parts),
    );
}

/// R1: keeper and daemon idle, with one idle agent (its relay and CLI belong to R2), and with
/// none, inside the 30 s before the daemon sleeps. Three times each.
fn r1(options: &SuiteOptions, recorder: &mut Recorder) {
    let bench = Bench::new(options, "perfidle");
    let mut wire = Wire::open(&bench.home);
    let agent = bench.start_idle(&mut wire, "idle");
    drop(wire);
    // The start's timers settle first.
    std::thread::sleep(secs(10));
    for batch in 1..=BATCHES {
        note_load(recorder, batch);
        sample_idle(
            &bench,
            recorder,
            "r1.idle.one-agent",
            batch,
            options.idle_seconds,
        );
    }
    let _ = bench.timed(&["stop", &agent.id]);
    for batch in 1..=BATCHES {
        note_load(recorder, batch);
        // A command wakes the daemon; it sleeps 30 s after, with no agent.
        let _ = bench.timed(&["list"]);
        std::thread::sleep(secs(2));
        sample_idle(
            &bench,
            recorder,
            "r1.idle.no-agent",
            batch,
            25.min(options.idle_seconds),
        );
        let sleeps = wait_until(secs(60), || !socket_exists(&bench.home.daemon_socket()));
        recorder
            .note(&format!("r1_daemon_slept_{batch}"), json!(sleeps))
            .expect("the manifest is written");
    }
}

/// R2: the daemon's memory with 1, 10, 50 and 100 idle agents, each relay's, and the daemon's
/// slope per agent.
fn r2(options: &SuiteOptions, recorder: &mut Recorder) {
    let bench = Bench::new(options, "perfagents");
    let suite = &options.suite;
    let mut wire = Wire::open(&bench.home);
    let mut agents = 0;
    let mut points: Vec<(f64, f64)> = Vec::new();
    for &level in &options.levels {
        while agents < level {
            bench.start_idle(&mut wire, &format!("r{agents}"));
            agents += 1;
        }
        std::thread::sleep(secs(20));
        let cell = format!("r2.agents-{level}");
        let mut daemon = Vec::new();
        for batch in 1..=BATCHES {
            for i in 0..5 {
                let mut parts = usage_parts(&bench.home);
                parts.insert("agents".into(), json!(level));
                if let Some(mb) = parts.get("daemon_mb").and_then(Value::as_f64) {
                    daemon.push(mb);
                }
                record(recorder, resource_sample(suite, &cell, batch, i, parts));
                std::thread::sleep(secs(2));
            }
        }
        daemon.sort_by(f64::total_cmp);
        if let Some(median) = perf::nearest_rank(&daemon, 0.5) {
            points.push((level as f64, median));
        }
        println!("  {level} agents");
    }
    let mut parts = Map::new();
    parts.insert("daemon_mb_per_agent".into(), json!(slope(&points)));
    record(recorder, resource_sample(suite, "r2.slope", 1, 0, parts));
}

/// Least-squares slope of `(x, y)`.
fn slope(points: &[(f64, f64)]) -> Option<f64> {
    let n = points.len() as f64;
    if points.len() < 2 {
        return None;
    }
    let mx = points.iter().map(|p| p.0).sum::<f64>() / n;
    let my = points.iter().map(|p| p.1).sum::<f64>() / n;
    let sxy: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let sxx: f64 = points.iter().map(|p| (p.0 - mx) * (p.0 - mx)).sum();
    (sxx > 0.0).then(|| sxy / sxx)
}

/// R3: `--flooders` agents printing continuously for `--flood-seconds`, while keys are echoed
/// through `facade attach` and messages sent with `send -w` to one quiet agent; the Facade
/// processes' memory every 5 s.
fn r3(options: &SuiteOptions, recorder: &mut Recorder) {
    let bench = Bench::new(options, "perfflood");
    let suite = &options.suite;
    bench
        .home
        .add_custom_cli_with("flood", &test_binaries().fakecli, &["--flood"]);
    let mut wire = Wire::open(&bench.home);
    let quiet = bench.start_idle(&mut wire, "quiet");
    for k in 0..options.flooders {
        let name = format!("flood{k}");
        let output = bench
            .facade(&["start", "-d", "--name", &name, "flood"])
            .output()
            .expect("facade runs");
        assert!(output.status.success(), "{name}: {}", stderr(&output));
    }
    std::thread::sleep(secs(5));
    let term = attach_terminal(&bench, &quiet);
    let mut draft = String::new();
    clear_input(&term, &mut draft);
    let began = Instant::now();
    let end = began + Duration::from_secs(options.flood_seconds);
    let daemon = bench.home.daemon_pid();
    let mut cpu_at = (Instant::now(), daemon.map_or(0.0, perf::cpu_seconds));
    let (mut keys, mut messages, mut round) = (0u32, 0u32, 0u32);
    let mut next_usage = Instant::now();
    while Instant::now() < end {
        let batch = 1
            + (began.elapsed().as_secs_f64() / options.flood_seconds as f64 * f64::from(BATCHES))
                .min(f64::from(BATCHES - 1)) as u32;
        for _ in 0..10 {
            let key = b'a' + (keys % 26) as u8;
            let (t, since) = echo(&term, &mut draft, key);
            let mut sample = Sample::new(suite, "r3.echo.attach", batch, keys);
            sample.at_ns = since;
            sample = match t {
                Some(ms) => sample.total(ms),
                None => sample.failed("no echo"),
            };
            record(recorder, sample);
            keys += 1;
            std::thread::sleep(Duration::from_millis(20));
        }
        clear_input(&term, &mut draft);
        for _ in 0..2 {
            let token = format!("perf-flood-{messages}");
            let since = now_ns();
            let (t, output) = bench.timed(&["send", "-w", &quiet.id, &token]);
            let count = bench.delivered(&token, secs(5));
            let mut sample = Sample::new(suite, "r3.send-w", batch, messages).total(t);
            sample.at_ns = since;
            if !output.status.success() {
                sample = sample.failed(format!("send -w: {}", stderr(&output).trim()));
            } else if count != 1 {
                sample = sample.failed(format!("submitted {count} times"));
            }
            record(recorder, sample);
            messages += 1;
        }
        if Instant::now() >= next_usage {
            next_usage += secs(5);
            let mut parts = usage_parts(&bench.home);
            if let Some(daemon) = daemon {
                let now = (Instant::now(), perf::cpu_seconds(daemon));
                let cpu = 100.0 * (now.1 - cpu_at.1) / (now.0 - cpu_at.0).as_secs_f64();
                parts.insert("daemon_cpu_percent".into(), json!(cpu));
                cpu_at = now;
            }
            record(
                recorder,
                resource_sample(suite, "r3.memory", batch, round, parts),
            );
            round += 1;
        }
    }
    term.send(b"\x1d");
    std::thread::sleep(Duration::from_millis(300));
    drop(term);
    if options.r3_cooldown_seconds > 0 {
        cooldown(&bench, recorder, options);
    }
}

/// After the flood: the flooders stopped through Facade, the quiet agent and the same daemon
/// left running, the daemon's memory and threads every second for `--r3-cooldown` seconds.
fn cooldown(bench: &Bench, recorder: &mut Recorder, options: &SuiteOptions) {
    let suite = &options.suite;
    let names: Vec<String> = (0..options.flooders).map(|k| format!("flood{k}")).collect();
    let mut args = vec!["stop"];
    args.extend(names.iter().map(String::as_str));
    let (stop_ms, output) = bench.timed(&args);
    let mut stopped = Sample::new(suite, "r3.cooldown.stop", 1, 0).total(stop_ms);
    if !output.status.success() {
        stopped = stopped.failed(format!("stop: {}", stderr(&output).trim()));
    }
    record(recorder, stopped);
    let pid = |service: &str| bench.home.lock_record(service).map(|(pid, _)| pid);
    let (Some(daemon), Some(keeper)) = (pid("daemon"), pid("keeper")) else {
        record(
            recorder,
            Sample::new(suite, "r3.cooldown", 1, 0).failed("the daemon or keeper is not running"),
        );
        return;
    };
    let began = Instant::now();
    for i in 0..options.r3_cooldown_seconds as u32 {
        std::thread::sleep(
            (began + Duration::from_secs(u64::from(i) + 1))
                .saturating_duration_since(Instant::now()),
        );
        let mut parts = perf::usage(daemon).parts("daemon");
        parts.extend(perf::usage(keeper).parts("keeper"));
        parts.insert("seconds".into(), json!(began.elapsed().as_secs_f64()));
        record(recorder, resource_sample(suite, "r3.cooldown", 1, i, parts));
    }
}
