//! facade-perf-remote: cross-machine and cold-connect timings of Facade Framework, run from the
//! initiating machine against the routes a manifest lists. Not part of `cargo test`; run it from
//! `framework/`:
//!
//! `cargo run --release -p facade-scenarios --bin facade-perf-remote -- --manifest <file> --out <folder>
//! [--cells s2,s3,s4] [--route <role>]... [--samples <n>] [--batches 3]`
//!
//! `--summarize <folder>` writes a finished run's `cold.json` and `cold.md` again from its samples.
//!
//! Cells (`--cells`, comma-separated):
//! - `s2`: `send -w` to an idle stand-in agent on the remote machine, paired with the same to a local
//!   one, in alternating order, each pair with a ping of the route's host for its round trip.
//!   Round trips = (remote - local) / RTT; residual = remote - local - one RTT.
//! - `s3`: keystroke echo through `facade attach` to the remote agent and to the local one, key by
//!   key in alternating order. Residual = remote - local - RTT.
//! - `s4`: cold connect. Ends the initiating home's SSH session to that machine, then runs one
//!   `send -w` or `list --machine` (alternating), paired with a control: `ssh` with the options
//!   Facade gives a saved machine and the same login shell, timed until `printf` of a marker comes
//!   back. Extra = operation - control.
//! - `s4-send`: as `s4`, with a cold `send` in turn with the two, which returns once the message
//!   is in the inbox: against `send -w`, admission apart from delivery.
//! - `s4-empty`: the cold `list --machine` of a route whose two homes run no agent. The warm-up
//!   listing wakes both daemons and opens the session, which is then ended; the cold listing must
//!   answer and be empty. Each is paired with the `s4` control, in the same alternating order. The cell
//!   runs alone, in rounds that take one pair on every route in turn, the order reversed every
//!   other round, so that the builds of the routes share each period of the network. Its routes
//!   take the same number of pairs, 24 by default.
//! - `natural`: as `s4`, but after the session closed by itself (10 idle minutes); waits for that.
//!   Nothing else may use the route meanwhile; run it in its own process, on routes other cells do
//!   not use at the time.
//! - `start`: `start -d --machine` until the agent is Idle, paired with a remote start of the same
//!   stand-in under the control's `ssh -t`, timed until its first output.
//! - `query`: `list --machine` and `status` with the session open, each with an RTT.
//! - `wake`: `list --machine` and `start -d --machine` while the remote daemon sleeps: no agents
//!   there and idle over 30 s. Needs a route whose remote home no other cell keeps agents in
//!   (`"wake": true` in the route).
//!
//! The manifest (JSON) names the initiator's role, the `facade` program under test and the routes:
//! `{"initiator": "us", "facade": "/abs/facade", "routes": [{"role": "asia", "home": "/abs/test/home",
//! "machine": "asia", "cli": "fake", "rtt": {"host": "h"}, "samples": {"s2": 100,
//! "s3": 100, "s4": 30, "natural": 3, "start": 30, "query": 30, "wake": 10}}]}`. `home` is the
//! initiating Facade home of that route, whose saved machine `machine` the run reaches. Optional:
//! `rtt`, the host to ping (by default the host `ssh -G` gives for the saved arguments); a route's own
//! `facade`, a build to compare with the others'; `control_program` and `prompt`, the stand-in's
//! program and input prompt for the start control (`facade-fakecli`, and the prompt of the CLI's rule); `delay_rtt_ms`, the
//! round trip of a fixed-delay route, which the run refuses unless its measured round trip matches,
//! so its delay must be switched on before the run; `stand_in`, a real CLI's name (`grok`) under
//! which the fake CLI stands in on a release package without the `fake` rule. Then the route's
//! `cli` and `control_program` default to that name; on this machine the run links the manifest's
//! `fakecli` (an absolute path) under that name in `<out>/stand-in` and puts it first on the PATH of
//! the route's commands with the look's variables, which a local start carries to its agent. A
//! remote agent's environment comes from its login shell, so the remote login PATH needs the
//! script `facade-perf-remote --print-stand-in <cli> <fakecli path there>` prints, named `<cli>`.
//! Batches go through the routes in turn.
//!
//! Output in `--out`: `samples.jsonl`, one sample a line, and `manifest.json`, the run's
//! conditions. Both name machines by their role only. Each operation's sample carries
//! `op_start_ns` and `op_end_ns`, when the command started and had exited on the clock of this
//! machine's performance records, and a send's `message_id`, so that they join with the records
//! of a measurement build. Round trips are by ping (`rtt_ms`); on Linux each sample also has
//! `tcp_rtt_ms`, the smallest round trip the kernel saw on the route's SSH session (`ss -tinp`),
//! with round trips and residuals against it. On a public route a ping can take a few
//! milliseconds longer than that TCP path, so a residual against the ping can come out negative.
//! `manifest.json` gets `parts`: p50 and p95 of each cell's round trips, residuals and extras;
//! and `agent_records`: per route, the agent records of the initiating and the remote home (total,
//! running), read from their stores after the run's cleanup. Each sample checks its result: a message
//! arrives exactly once with its text, an echo comes back, a listing names the agent.
//!
//! A run with cold connects also writes `cold.json` and `cold.md`. Per cold cell and route: the
//! samples that passed and failed, the operation's extra time over its control (p50 and p95 with
//! their 95% intervals), the extra less the session's TCP round trip, and the medians of the
//! control and the operation. Per cell, each later route's saving against the first of the run's
//! routes, over the pairs taken in the same batch with the same number, as the median and its 95%
//! interval.
//!
//! The run uses only the homes the manifest names, never the account's own `~/.facade`, and ends
//! only processes it can tie to those homes: the SSH session is the `ssh` child of the home's
//! daemon whose arguments carry that home's control path and the route's destination. Every agent
//! it starts is named `perf-<run mark>-…`; however the run ends (done, an error, SIGINT, SIGTERM or
//! SIGHUP), it lists each route's home on this machine and on the route's machine, stops every
//! running agent with its mark, and says which.

#[cfg(not(unix))]
fn main() {
    eprintln!("facade-perf-remote runs on macOS and Linux initiators");
    std::process::exit(2);
}

#[cfg(unix)]
fn main() {
    if let Err(error) = unix::run() {
        eprintln!("facade-perf-remote: {error:#}");
        std::process::exit(1);
    }
}

#[cfg(unix)]
mod unix {
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::fd::FromRawFd;
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
    use std::sync::{OnceLock, mpsc};
    use std::time::{Duration, Instant};

    use anyhow::{Context, anyhow, bail, ensure};
    use facade_base::perf::now_ns;
    use facade_base::ssh::{RemoteSystem, SshMode, ssh_control_dir, ssh_login_args};
    use facade_scenarios::perf::{
        Recorder, Sample, distribution, manifest, nearest_rank, read_samples, write_json,
    };
    use facade_scenarios::serde_json::{self, Map, Value, json};
    use facade_scenarios::{Table, install_program};

    const SUITE: &str = "remote";
    /// Unrecorded pairs before a cell's first batch.
    const WARM_UP: usize = 3;
    /// How long a session stays open after its last work (`network/activity.rs`), and a margin.
    const NATURAL_IDLE_LIMIT: Duration = Duration::from_secs(15 * 60);
    /// A daemon with no agents exits after 30 idle seconds; the wake cell waits this long.
    const SLEEP_AFTER: Duration = Duration::from_secs(40);
    const ECHO_LIMIT: Duration = Duration::from_secs(3);
    const CONTROL_LIMIT: Duration = Duration::from_secs(60);

    // ---------------------------------------------------------------------------------------------
    // Options and manifest

    struct Options {
        manifest: PathBuf,
        out: PathBuf,
        cells: Vec<String>,
        routes: Vec<String>,
        samples: Option<usize>,
        batches: usize,
        /// A finished run's folder, whose cold report is written again.
        summarize: Option<PathBuf>,
    }

    fn options() -> anyhow::Result<Options> {
        parse_options(
            std::env::args_os()
                .skip(1)
                .map(|arg| arg.to_string_lossy().into_owned()),
        )
    }

    fn parse_options(mut args: impl Iterator<Item = String>) -> anyhow::Result<Options> {
        let mut options = Options {
            manifest: PathBuf::new(),
            out: PathBuf::new(),
            cells: ["s2", "s3", "s4"].map(String::from).to_vec(),
            routes: Vec::new(),
            samples: None,
            batches: 3,
            summarize: None,
        };
        while let Some(arg) = args.next() {
            if arg == "--print-stand-in" {
                let (Some(cli), Some(fakecli)) = (args.next(), args.next()) else {
                    bail!("--print-stand-in takes a CLI and the fake CLI's path");
                };
                print!("{}", stand_in_script(&cli, &fakecli));
                std::process::exit(0);
            }
            let mut value = || args.next().ok_or_else(|| anyhow!("{arg} takes a value"));
            match arg.as_str() {
                "--manifest" => options.manifest = value()?.into(),
                "--out" => options.out = value()?.into(),
                "--cells" => {
                    options.cells = value()?.split(',').map(str::to_string).collect();
                }
                "--route" => options.routes.push(value()?),
                "--samples" => options.samples = Some(value()?.parse()?),
                "--batches" => options.batches = value()?.parse()?,
                "--summarize" => options.summarize = Some(value()?.into()),
                other => bail!(
                    "unknown option {other}; see the comment at the top of facade-perf-remote.rs"
                ),
            }
        }
        if options.summarize.is_some() {
            return Ok(options);
        }
        ensure!(
            !options.manifest.as_os_str().is_empty() && !options.out.as_os_str().is_empty(),
            "--manifest and --out are required"
        );
        ensure!(options.batches >= 1, "--batches must be at least 1");
        for cell in &options.cells {
            ensure!(
                [
                    "s2", "s3", "s4", "s4-send", "s4-empty", "natural", "start", "query", "wake"
                ]
                .contains(&cell.as_str()),
                "unknown cell {cell}"
            );
        }
        ensure!(
            options.cells.len() == 1 || !options.cells.iter().any(|cell| cell == "s4-empty"),
            "s4-empty runs alone: the other cells start agents, and its routes must run none"
        );
        Ok(options)
    }

    struct Route {
        role: String,
        facade: Facade,
        machine: String,
        cli: String,
        /// The stand-in's program and its input prompt, for the start control.
        control_program: String,
        prompt: String,
        /// The host whose ping gives the route's round trip.
        rtt: String,
        samples: Map<String, Value>,
        saved: SavedSsh,
        wake: bool,
        /// The fixed round trip of a delayed route, which must be switched on before its run.
        delay: Option<f64>,
    }

    impl Route {
        fn count(&self, cell: &str, options: &Options) -> usize {
            options.samples.unwrap_or_else(|| {
                self.samples
                    .get(cell)
                    .and_then(Value::as_u64)
                    .unwrap_or(match cell {
                        "s2" | "s3" => 100,
                        "s4" | "start" | "query" => 30,
                        // The pairs of each build at each delay in the 0.0.4 comparison.
                        "s4-empty" => 24,
                        "natural" => 3,
                        _ => 10,
                    }) as usize
            })
        }
    }

    fn routes(manifest: &Value, options: &Options) -> anyhow::Result<(String, Vec<Route>)> {
        let initiator = manifest["initiator"]
            .as_str()
            .context("the manifest names no initiator role")?
            .to_string();
        let program = PathBuf::from(manifest["facade"].as_str().unwrap_or("facade"));
        let own_home = std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".facade"));
        let mut routes = Vec::new();
        for entry in manifest["routes"]
            .as_array()
            .context("the manifest has no routes")?
        {
            let role = entry["role"].as_str().context("a route has no role")?;
            if !options.routes.is_empty() && !options.routes.iter().any(|r| r == role) {
                continue;
            }
            let home = PathBuf::from(entry["home"].as_str().context("a route has no home")?);
            ensure!(
                home.is_absolute(),
                "route {role}: the home must be absolute"
            );
            ensure!(
                own_home.as_deref() != Some(home.as_path()),
                "route {role}: refusing the account's own ~/.facade; give a test home"
            );
            let machine = entry["machine"]
                .as_str()
                .context("a route has no machine")?
                .to_string();
            let saved = saved_ssh(&home, &machine).with_context(|| format!("route {role}"))?;
            let stand_in = entry["stand_in"].as_str();
            let rtt = match entry.get("rtt") {
                Some(rtt) => rtt["host"].as_str().context("rtt.host")?.to_string(),
                None => effective_host(&saved.argv).with_context(|| format!("route {role}"))?,
            };
            routes.push(Route {
                role: role.to_string(),
                facade: Facade {
                    // A route may run its own build, as a candidate beside a baseline does.
                    program: entry["facade"]
                        .as_str()
                        .map_or_else(|| program.clone(), PathBuf::from),
                    home,
                    env: match stand_in {
                        Some(cli) => local_stand_in(manifest, options, cli)?,
                        None => Vec::new(),
                    },
                },
                machine,
                control_program: entry["control_program"]
                    .as_str()
                    .or(stand_in)
                    .unwrap_or("facade-fakecli")
                    .to_string(),
                prompt: match entry["prompt"].as_str() {
                    Some(prompt) => prompt.to_string(),
                    None => rule_prompt(entry["cli"].as_str().or(stand_in).unwrap_or("fake"))
                        .with_context(|| format!("route {role}: give its \"prompt\""))?,
                },
                cli: entry["cli"]
                    .as_str()
                    .or(stand_in)
                    .context("a route names no cli and no stand_in")?
                    .to_string(),
                rtt,
                samples: entry["samples"].as_object().cloned().unwrap_or_default(),
                saved,
                wake: entry["wake"].as_bool().unwrap_or(false),
                delay: entry["delay_rtt_ms"].as_f64(),
            });
        }
        ensure!(!routes.is_empty(), "no route selected");
        Ok((initiator, routes))
    }

    /// The saved SSH arguments of `machine` in `home`, read from its store without writing.
    struct SavedSsh {
        argv: Vec<String>,
        destination: String,
        default_home: bool,
        /// The remote home the machine was added with, if any.
        remote_home: Option<String>,
    }

    fn saved_ssh(home: &Path, machine: &str) -> anyhow::Result<SavedSsh> {
        let connection = rusqlite::Connection::open_with_flags(
            home.join("framework/facade.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .context("could not open the home's store")?;
        let (destination, remote_home, args): (String, Option<String>, Option<String>) = connection
            .query_row(
                "SELECT s.ssh_destination, s.remote_home, s.ssh_args FROM saved_connections s
                     LEFT JOIN known_machines k ON k.machine_id = s.machine_id
                     WHERE k.name = ?1 OR s.machine_id = ?1",
                [machine],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .with_context(|| format!("no saved machine {machine} in the home"))?;
        let argv = match args {
            Some(args) => serde_json::from_str(&args)?,
            None => vec![destination.clone()],
        };
        Ok(SavedSsh {
            argv,
            destination,
            default_home: remote_home.is_none(),
            remote_home,
        })
    }

    /// The host OpenSSH resolves for the saved arguments.
    fn effective_host(argv: &[String]) -> anyhow::Result<String> {
        let out = Command::new("ssh").arg("-G").args(argv).output()?;
        ensure!(out.status.success(), "ssh -G failed");
        let text = String::from_utf8_lossy(&out.stdout);
        let field = |name: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(name).map(|v| v.trim().to_string()))
        };
        field("hostname ").context("ssh -G gave no hostname")
    }

    // ---------------------------------------------------------------------------------------------
    // The stand-in

    /// The input prompt `cli`'s rule reads, which the start control waits for.
    fn rule_prompt(cli: &str) -> Option<String> {
        use facade_rules::InputRule;
        match &facade_rules::find(cli).ok()??.input {
            InputRule::Frame(frame) => Some(frame.prompt.clone()),
            InputRule::Prompt(prompt) => Some(prompt.prompt.clone()),
            InputRule::PromptRow { prompt, .. } => Some(prompt.clone()),
            _ => None,
        }
    }

    /// The fake CLI's look for the CLI it stands in for.
    fn look(cli: &str) -> &str {
        match cli {
            "kiro-cli" => "kiro",
            other => other,
        }
    }

    /// The variables that make the fake CLI look like `cli` and start at once.
    fn stand_in_variables(cli: &str) -> [(String, String); 2] {
        [
            ("FAKECLI_LOOK".into(), look(cli).into()),
            ("FAKECLI_GROK_START_MS".into(), "0".into()),
        ]
    }

    /// The stand-in for a remote login's PATH, where the agent's environment comes from the login
    /// shell, not from the starting command: a script named `cli` that sets the look and runs the
    /// fake CLI with every word the rule gives it. `--print-stand-in <cli> <fakecli>` prints it.
    fn stand_in_script(cli: &str, fakecli: &str) -> String {
        let variables = stand_in_variables(cli).map(|(name, value)| format!("{name}={value}"));
        format!(
            "#!/bin/sh\n{} exec '{}' \"$@\"\n",
            variables.join(" "),
            fakecli.replace('\'', "'\\''")
        )
    }

    /// The stand-in on this machine: the fake CLI under `cli`'s program name in the run's own
    /// folder, first on the PATH of the route's commands, with the look's variables, which a local
    /// start carries to its agent.
    fn local_stand_in(
        manifest: &Value,
        options: &Options,
        cli: &str,
    ) -> anyhow::Result<Vec<(String, String)>> {
        let fakecli = PathBuf::from(
            manifest["fakecli"]
                .as_str()
                .context("a route with a stand_in needs the manifest's \"fakecli\" program")?,
        );
        ensure!(
            fakecli.is_absolute() && fakecli.is_file(),
            "the manifest's fakecli must be an absolute path to the program"
        );
        let folder = std::path::absolute(&options.out)?.join("stand-in");
        // Routes of one run, and runs into one folder, share the link.
        match std::fs::read_link(folder.join(cli)) {
            Ok(linked) => ensure!(
                linked == fakecli,
                "{} already links another program",
                folder.join(cli).display()
            ),
            Err(_) => install_program(&folder, cli, &fakecli),
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![folder];
        paths.extend(std::env::split_paths(&path));
        let mut env = vec![(
            "PATH".to_string(),
            std::env::join_paths(paths)?.to_string_lossy().into_owned(),
        )];
        env.extend(stand_in_variables(cli));
        Ok(env)
    }

    // ---------------------------------------------------------------------------------------------
    // Samples

    /// What the cells change in a sample as they measure it.
    trait Taking {
        fn fail(&mut self, error: impl std::fmt::Display);
        fn put(&mut self, name: &str, value: impl Into<Value>);
    }

    impl Taking for Sample {
        /// Keeps the first failure.
        fn fail(&mut self, error: impl std::fmt::Display) {
            if self.ok {
                self.ok = false;
                self.error = Some(error.to_string());
            }
        }

        fn put(&mut self, name: &str, value: impl Into<Value>) {
            self.parts.insert(name.to_string(), value.into());
        }
    }

    fn taken(cell: String, batch: usize, i: usize) -> Sample {
        Sample::new(SUITE, &cell, batch as u32, i as u32)
    }

    struct Samples {
        recorder: Recorder,
        counts: BTreeMap<String, (usize, usize)>,
        /// The round trips, residuals and extras of each cell's samples that passed.
        parts: BTreeMap<String, BTreeMap<String, Vec<f64>>>,
    }

    /// The parts summarized in the manifest's `parts`, per cell, as p50 and p95.
    const SUMMARIZED: &[&str] = &[
        "rtt_ms",
        "tcp_rtt_ms",
        "round_trips",
        "residual_ms",
        "round_trips_tcp",
        "residual_tcp_ms",
        "control_ms",
        "extra_ms",
        "extra_round_trips",
        "extra_round_trips_tcp",
    ];

    impl Samples {
        /// p50 and p95 by nearest rank of each summarized part, per cell.
        fn parts_summary(&self) -> Value {
            let mut cells = Map::new();
            for (cell, parts) in &self.parts {
                let mut summary = Map::new();
                for (name, values) in parts {
                    let mut sorted = values.clone();
                    sorted.sort_by(f64::total_cmp);
                    summary.insert(
                        name.clone(),
                        json!({
                            "n": sorted.len(),
                            "p50": nearest_rank(&sorted, 0.5),
                            "p95": nearest_rank(&sorted, 0.95),
                        }),
                    );
                }
                cells.insert(cell.clone(), Value::Object(summary));
            }
            Value::Object(cells)
        }

        fn add(&mut self, sample: Sample) {
            self.recorder
                .add(&sample)
                .expect("could not write samples.jsonl");
            if sample.ok {
                let cell = self.parts.entry(sample.cell.clone()).or_default();
                for name in SUMMARIZED {
                    if let Some(value) = sample.parts.get(*name).and_then(Value::as_f64) {
                        cell.entry(name.to_string()).or_default().push(value);
                    }
                }
            }
            let count = self.counts.entry(sample.cell.clone()).or_default();
            count.0 += 1;
            if !sample.ok {
                count.1 += 1;
                eprintln!(
                    "  {} {}.{} failed: {}",
                    sample.cell,
                    sample.batch,
                    sample.i,
                    sample.error.as_deref().unwrap_or_default()
                );
            }
        }
    }

    fn ms(since: Instant) -> f64 {
        since.elapsed().as_secs_f64() * 1000.0
    }

    fn token(kind: &str) -> String {
        format!("pr4{kind}{:x}", now_ns() & 0xff_ffff_ffff)
    }

    // ---------------------------------------------------------------------------------------------
    // Facade commands

    #[derive(Clone)]
    struct Facade {
        program: PathBuf,
        home: PathBuf,
        /// Variables for every command: a local start carries them to its agent.
        env: Vec<(String, String)>,
    }

    struct Run {
        ms: f64,
        /// When the command started and when it had exited, on the clock of this machine's
        /// performance records.
        start_ns: u64,
        end_ns: u64,
        ok: bool,
        stdout: String,
        stderr: String,
    }

    impl Run {
        /// The message ID a send's receipt names: `Saved m7 in …` or `Delivered m7 to …`.
        fn message_id(&self) -> Option<&str> {
            let mut words = self.stdout.split_whitespace();
            matches!(words.next(), Some("Saved" | "Delivered"))
                .then(|| words.next())
                .flatten()
        }

        /// Records the command's times, and a send's message, for joining with the records.
        fn note(&self, sample: &mut Sample) {
            sample.put("op_start_ns", self.start_ns);
            sample.put("op_end_ns", self.end_ns);
            if let Some(id) = self.message_id() {
                sample.put("message_id", id);
            }
        }
    }

    impl Run {
        fn check(&self, what: &str) -> anyhow::Result<&str> {
            ensure!(
                self.ok,
                "{what} failed: {}",
                self.stderr.trim().lines().last().unwrap_or("no output")
            );
            Ok(&self.stdout)
        }
    }

    impl Facade {
        fn command(&self, args: &[&str]) -> Command {
            let mut command = Command::new(&self.program);
            for (name, _) in std::env::vars_os() {
                if name.to_string_lossy().starts_with("FACADE_") {
                    command.env_remove(name);
                }
            }
            command
                .env("FACADE_HOME", &self.home)
                .envs(self.env.iter().map(|(name, value)| (name, value)))
                .args(args)
                .stdin(Stdio::null());
            command
        }

        /// Runs one command, timed from before its start until it exits.
        fn run(&self, args: &[&str]) -> Run {
            let mut command = self.command(args);
            let start_ns = now_ns();
            let began = Instant::now();
            let output = command.output();
            let took = ms(began);
            let end_ns = now_ns();
            match output {
                Ok(out) => Run {
                    ms: took,
                    start_ns,
                    end_ns,
                    ok: out.status.success(),
                    stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                    stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
                },
                Err(error) => Run {
                    ms: took,
                    start_ns,
                    end_ns,
                    ok: false,
                    stdout: String::new(),
                    stderr: error.to_string(),
                },
            }
        }

        fn daemon_pid(&self) -> Option<i32> {
            let text = std::fs::read_to_string(self.home.join("framework/daemon.lock")).ok()?;
            let record: Value = serde_json::from_str(text.trim()).ok()?;
            record["pid"].as_i64().map(|pid| pid as i32)
        }

        /// Starts `cli` in the background and returns its reference.
        fn start(
            &self,
            name: &str,
            machine: Option<&str>,
            cli: &str,
        ) -> anyhow::Result<(String, Run)> {
            ensure!(
                !STOPPING.load(Ordering::SeqCst),
                "the run is stopping, so it starts no agent"
            );
            let mut args = vec!["start", "-d", "-n", name];
            if let Some(machine) = machine {
                args.extend(["--machine", machine]);
            }
            args.push(cli);
            let run = self.run(&args);
            let out = run.check("start")?;
            let reference = started_reference(out)
                .with_context(|| format!("unexpected start receipt: {out:?}"))?;
            Ok((reference, run))
        }

        fn state(&self, reference: &str, machine: Option<&str>) -> anyhow::Result<Option<String>> {
            let run = match machine {
                Some(machine) => self.run(&["list", "--machine", machine]),
                None => self.run(&["list", "--local"]),
            };
            let table = Table::parse(run.check("list")?);
            Ok(table
                .row("Reference", reference)
                .map(|row| table.cell(row, "State").to_string()))
        }

        fn wait_idle(&self, reference: &str, machine: Option<&str>) -> anyhow::Result<()> {
            let end = Instant::now() + Duration::from_secs(60);
            loop {
                if self.state(reference, machine)?.as_deref() == Some("Idle") {
                    return Ok(());
                }
                ensure!(
                    Instant::now() < end,
                    "{reference} did not become Idle within 60 s"
                );
                std::thread::sleep(Duration::from_millis(100));
            }
        }

        /// How often `token` shows on the agent's screen.
        fn shown(&self, reference: &str, token: &str) -> anyhow::Result<usize> {
            let run = self.run(&["screen", "-n", "400", reference]);
            Ok(run.check("screen")?.matches(token).count())
        }

        /// Checks that `token`, sent once, arrived once.
        fn arrived_once(&self, reference: &str, token: &str) -> anyhow::Result<()> {
            let mut seen = 0;
            for _ in 0..10 {
                seen = self.shown(reference, token)?;
                if seen > 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            ensure!(
                seen == 1,
                "the message shows {seen} times on the recipient's screen"
            );
            Ok(())
        }

        fn send_wait(&self, reference: &str, text: &str) -> Run {
            self.run(&["send", "-w", "-t", "60", reference, text])
        }
    }

    fn started_reference(out: &str) -> Option<String> {
        let line = out.lines().next()?;
        let (opening, rest) = line.rsplit_once(" (")?;
        opening.strip_prefix("Started ")?;
        let reference = rest.strip_suffix(") in the background.")?;
        reference.contains('@').then(|| reference.to_string())
    }

    /// Agents the run started, stopped when it ends however it ends.
    struct Agents<'a> {
        started: Vec<(&'a Facade, String)>,
        /// Set when a cell is done with its agents; otherwise they are stopped on an error's way
        /// out, and that is said.
        done: bool,
    }

    impl<'a> Agents<'a> {
        fn new(started: Vec<(&'a Facade, String)>) -> Self {
            Agents {
                started,
                done: false,
            }
        }

        /// Stops the agents at the normal end of their cells.
        fn end(mut self) {
            self.done = true;
        }
    }

    impl Drop for Agents<'_> {
        fn drop(&mut self) {
            for (facade, reference) in self.started.drain(..).rev() {
                let run = facade.run(&["stop", &reference]);
                if !run.ok {
                    eprintln!("cleanup: could not stop {reference}: {}", run.stderr.trim());
                } else if !self.done {
                    eprintln!("cleanup: stopped {reference}");
                }
            }
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Network

    /// One ping of the route's host: its round trip as `ping` reports it. Not a TCP connect to
    /// its SSH server: an OpenSSH server since 9.8 penalizes a source whose connections end before
    /// they log in, and then refuses its real logins for a while.
    fn rtt_ms(route: &Route) -> Option<f64> {
        let mut command = Command::new("ping");
        command.args(["-n", "-c", "1"]);
        // How long to wait for the answer: seconds on Linux, milliseconds on macOS.
        #[cfg(target_os = "linux")]
        command.args(["-W", "5"]);
        #[cfg(not(target_os = "linux"))]
        command.args(["-W", "5000"]);
        let out = command.arg(&route.rtt).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let time = text.split("time=").nth(1)?;
        time.split(|c: char| c != '.' && !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()
    }

    /// The smallest round trip the kernel saw on the route's own SSH session (`minrtt` of
    /// `ss -tinp`, Linux): the path the session takes. Only the session's connection counts: another
    /// home's may be older than a change of the route's delay. Its smoothed round trip is no
    /// measure: delayed acknowledgements raise it on a quiet session. On a public route a ping can
    /// take longer than this path. None elsewhere, or without an open session.
    fn tcp_rtt_ms(route: &Route) -> Option<f64> {
        if !cfg!(target_os = "linux") {
            return None;
        }
        let session = session_processes(route).ok()?;
        let out = Command::new("ss")
            .args(["-tinp", "state", "established", "dst", &route.rtt])
            .output()
            .ok()?;
        // Each connection is a line naming its process (`users:(("ssh",pid=42,fd=3))`), then a
        // line of its figures.
        let mut ours = false;
        let mut values = Vec::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if line.contains("users:(") {
                ours = session
                    .iter()
                    .any(|pid| line.contains(&format!("pid={pid},")));
            } else if ours {
                values.extend(
                    line.split_whitespace()
                        .filter_map(|word| word.strip_prefix("minrtt:")?.parse::<f64>().ok()),
                );
            }
        }
        median(values)
    }

    /// The parts of a sample that is one round trip over its local pair: against the ping, and
    /// against the session's TCP round trip where there is one.
    fn pair_parts(sample: &mut Sample, extra: f64, rtt: f64, tcp: Option<f64>) {
        sample.put("rtt_ms", rtt);
        sample.put("expected_round_trips", 1);
        sample.put("round_trips", extra / rtt);
        sample.put("residual_ms", extra - rtt);
        if let Some(tcp) = tcp {
            sample.put("tcp_rtt_ms", tcp);
            sample.put("round_trips_tcp", extra / tcp);
            sample.put("residual_tcp_ms", extra - tcp);
        }
    }

    fn median(mut values: Vec<f64>) -> Option<f64> {
        values.retain(|v| v.is_finite());
        values.sort_by(f64::total_cmp);
        values.get(values.len() / 2).copied()
    }

    /// The `ssh` processes that carry this home's session to the route's machine: children of the
    /// home's daemon whose arguments carry the home's control path and the destination.
    fn session_processes(route: &Route) -> anyhow::Result<Vec<i32>> {
        let Some(daemon) = route.facade.daemon_pid() else {
            return Ok(Vec::new());
        };
        let control =
            ssh_control_dir(&route.facade.home)?.context("this system has no SSH control path")?;
        let control = control.to_string_lossy().into_owned();
        Ok(children(daemon)?
            .into_iter()
            .filter(|(_, args)| {
                args.iter().any(|arg| arg.contains(&control))
                    && args.contains(&route.saved.destination)
            })
            .map(|(pid, _)| pid)
            .collect())
    }

    /// The child processes of `parent`, each with its arguments.
    #[cfg(target_os = "linux")]
    fn children(parent: i32) -> anyhow::Result<Vec<(i32, Vec<String>)>> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir("/proc")? {
            let entry = entry?;
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.parse::<i32>().ok())
            else {
                continue;
            };
            let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
                continue;
            };
            // The command name is in parentheses and may hold spaces: the fields follow its end.
            let Some(after) = stat.rsplit_once(')').map(|(_, after)| after) else {
                continue;
            };
            let ppid = after
                .split_whitespace()
                .nth(1)
                .and_then(|p| p.parse::<i32>().ok());
            if ppid != Some(parent) {
                continue;
            }
            let Ok(cmdline) = std::fs::read(entry.path().join("cmdline")) else {
                continue;
            };
            let args = cmdline
                .split(|&b| b == 0)
                .filter(|a| !a.is_empty())
                .map(|a| String::from_utf8_lossy(a).into_owned())
                .collect();
            found.push((pid, args));
        }
        Ok(found)
    }

    /// The child processes of `parent`, each with its arguments as `ps` gives them, split at spaces.
    #[cfg(not(target_os = "linux"))]
    fn children(parent: i32) -> anyhow::Result<Vec<(i32, Vec<String>)>> {
        let out = Command::new("ps")
            .args(["-A", "-ww", "-o", "pid=,ppid=,args="])
            .output()?;
        ensure!(out.status.success(), "ps failed");
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                let pid = words.next()?.parse().ok()?;
                let ppid: i32 = words.next()?.parse().ok()?;
                (ppid == parent).then(|| (pid, words.map(str::to_string).collect()))
            })
            .collect())
    }

    fn exists(pid: i32) -> bool {
        // SAFETY: signal 0 only checks the process.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    /// Ends the home's session to the route's machine. Returns how many processes it ended, after
    /// their parent, the daemon, collected them.
    fn end_session(route: &Route) -> anyhow::Result<usize> {
        let pids = session_processes(route)?;
        for &pid in &pids {
            // SAFETY: a signal to a process this home's daemon started for this route.
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
        let end = Instant::now() + Duration::from_secs(5);
        while pids.iter().any(|&pid| exists(pid)) {
            ensure!(
                Instant::now() < end,
                "the ended SSH session was not collected within 5 s"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(pids.len())
    }

    /// The control's `ssh`: the options Facade gives the saved machine, on a fresh connection,
    /// through the same login command. `terminal` asks for a remote terminal, as a CLI needs.
    fn control_ssh(route: &Route, terminal: bool) -> anyhow::Result<Control> {
        ensure!(
            !STOPPING.load(Ordering::SeqCst),
            "the run is stopping, so it starts no control"
        );
        let mut words: Vec<OsString> = ["-o", "ControlMaster=no", "-o", "ControlPath=none"]
            .map(OsString::from)
            .to_vec();
        if terminal {
            words.insert(0, "-tt".into());
        }
        let login = ssh_login_args(&route.saved.argv, SshMode::Saved, None, RemoteSystem::Unix)?;
        // `-T` would take back the terminal `-tt` asks for.
        words.extend(login.into_iter().filter(|word| !(terminal && word == "-T")));
        let child = Command::new("ssh")
            .args(&words)
            .env("LC_ALL", "C")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("could not start ssh")?;
        CONTROLS.lock().unwrap().push(child.id());
        Ok(Control(child))
    }

    /// The control logins under way, which a signal ends with the run: a login with a terminal
    /// keeps its remote program, and itself, running when only its input closes.
    static CONTROLS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

    /// A control's `ssh`, ended when dropped.
    struct Control(Child);

    impl std::ops::Deref for Control {
        type Target = Child;
        fn deref(&self) -> &Child {
            &self.0
        }
    }

    impl std::ops::DerefMut for Control {
        fn deref_mut(&mut self) -> &mut Child {
            &mut self.0
        }
    }

    impl Drop for Control {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
            let id = self.0.id();
            CONTROLS.lock().unwrap().retain(|pid| *pid != id);
        }
    }

    /// The control: the login prints a marker; timed from the start of `ssh` until the marker
    /// arrives.
    fn control(route: &Route) -> anyhow::Result<f64> {
        let began = Instant::now();
        let mut child = control_ssh(route, false)?;
        let mut output = Output::of(&mut child);
        let mut stdin = child.stdin.take().unwrap();
        let marker = marker(&mut stdin);
        let arrived = output.wait_for(marker.as_bytes(), CONTROL_LIMIT);
        let took = ms(began);
        drop(stdin);
        let _ = child.kill();
        let _ = child.wait();
        ensure!(arrived, "the control's marker did not arrive");
        Ok(took)
    }

    /// Asks the login shell to print a marker, and returns it. Its two halves meet only in the
    /// output, so the command's own echo never matches.
    fn marker(stdin: &mut impl Write) -> String {
        let nonce = token("c");
        let _ = stdin.write_all(format!("printf '%s-%s\\n' pr4mark {nonce}\n").as_bytes());
        format!("pr4mark-{nonce}")
    }

    /// The CLI's own start on the remote machine: in a logged-in terminal there, from the line
    /// that starts the stand-in until its input prompt shows. One round trip and the CLI's start.
    fn cli_start_control(route: &Route) -> anyhow::Result<f64> {
        let mut child = control_ssh(route, true)?;
        let mut output = Output::of(&mut child);
        let mut stdin = child.stdin.take().unwrap();
        // The terminal's size, which `ssh` cannot take from a pipe. The fake CLI wants a Facade
        // home of its own: a folder no relay belongs to starts it alone, as the CLI runs in a
        // terminal without Facade. Then wait for the login.
        let _ = stdin.write_all(
            b"stty cols 100 rows 30; export FACADE_HOME=\"$HOME/.cache/facade-perf-control\"; \
              mkdir -p \"$FACADE_HOME\"\n",
        );
        let marker = marker(&mut stdin);
        let logged_in = output.wait_for(marker.as_bytes(), CONTROL_LIMIT);
        let mut took = None;
        if logged_in {
            output.drain(Duration::from_millis(200));
            let began = Instant::now();
            let _ = stdin.write_all(format!("exec {}\n", route.control_program).as_bytes());
            if output.wait_for(route.prompt.as_bytes(), CONTROL_LIMIT) {
                took = Some(ms(began));
            }
        }
        drop(stdin);
        let _ = child.kill();
        let _ = child.wait();
        ensure!(logged_in, "the control's login did not print its marker");
        took.with_context(|| format!("{} did not show its prompt", route.control_program))
    }

    /// The shown text of a child's output, read as it comes.
    struct Output {
        chunks: mpsc::Receiver<Vec<u8>>,
        text: Text,
        seen: Vec<u8>,
    }

    impl Output {
        fn of(child: &mut Child) -> Output {
            let mut stdout = child.stdout.take().unwrap();
            let (sender, chunks) = mpsc::channel();
            std::thread::spawn(move || {
                let mut buffer = [0u8; 16384];
                while let Ok(count) = stdout.read(&mut buffer) {
                    if count == 0 || sender.send(buffer[..count].to_vec()).is_err() {
                        break;
                    }
                }
            });
            Output {
                chunks,
                text: Text::Plain,
                seen: Vec::new(),
            }
        }

        /// Waits until `wanted` is in the text shown since the last drain.
        fn wait_for(&mut self, wanted: &[u8], limit: Duration) -> bool {
            let end = Instant::now() + limit;
            loop {
                if self
                    .seen
                    .windows(wanted.len())
                    .any(|window| window == wanted)
                {
                    return true;
                }
                let Some(left) = end.checked_duration_since(Instant::now()) else {
                    return false;
                };
                match self.chunks.recv_timeout(left) {
                    Ok(chunk) => {
                        let text = &mut self.text;
                        self.seen
                            .extend(chunk.iter().filter_map(|&byte| text.shown(byte)));
                    }
                    Err(_) => return false,
                }
            }
        }

        /// Reads what comes for `how_long`, and forgets everything shown so far.
        fn drain(&mut self, how_long: Duration) {
            self.wait_for(b"\0never", how_long);
            self.seen.clear();
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Cells

    /// A route's agents for one batch: the remote one, and a local one where a cell compares
    /// with it. They are stopped when the batch is over, so that no two routes' agents run at
    /// once: a CLI whose settings are the account's own, such as Grok Build's, takes Facade's
    /// tools from one home at a time.
    struct Setup<'a> {
        local: Option<String>,
        remote: String,
        agents: Agents<'a>,
    }

    impl Setup<'_> {
        fn local(&self) -> &str {
            self.local
                .as_deref()
                .expect("the cell compares with a local agent")
        }
    }

    fn setup(route: &Route, with_local: bool) -> anyhow::Result<Setup<'_>> {
        let mut agents = Agents::new(Vec::new());
        let local = if with_local {
            let (local, _) = route.facade.start(&agent_name("l"), None, &route.cli)?;
            agents.started.push((&route.facade, local.clone()));
            Some(local)
        } else {
            None
        };
        let (remote, _) = route
            .facade
            .start(&agent_name("r"), Some(&route.machine), &route.cli)?;
        agents.started.push((&route.facade, remote.clone()));
        if let Some(local) = &local {
            route.facade.wait_idle(local, None)?;
        }
        route.facade.wait_idle(&remote, Some(&route.machine))?;
        Ok(Setup {
            local,
            remote,
            agents,
        })
    }

    /// S2: hot remote `send -w` against local, paired.
    fn s2(
        route: &Route,
        setup: &Setup,
        batch: usize,
        count: usize,
        out: &mut Samples,
        record: bool,
    ) {
        for i in 0..count {
            let rtt = rtt_ms(route);
            let tcp = tcp_rtt_ms(route);
            let mut remote = taken(format!("s2.send-w.remote.{}", route.role), batch, i);
            let mut local = taken(format!("s2.send-w.local.{}", route.role), batch, i);
            let send = |sample: &mut Sample, reference: &str| {
                let text = token("s");
                let run = route.facade.send_wait(reference, &text);
                sample.t_ms = run.ms;
                if let Err(error) = run.check("send -w") {
                    sample.fail(error);
                } else if let Err(error) = route.facade.arrived_once(reference, &text) {
                    sample.fail(error);
                }
            };
            if i % 2 == 0 {
                send(&mut local, setup.local());
                send(&mut remote, &setup.remote);
            } else {
                send(&mut remote, &setup.remote);
                send(&mut local, setup.local());
            }
            if !record {
                continue;
            }
            match rtt {
                Some(rtt) => {
                    let extra = remote.t_ms - local.t_ms;
                    remote.put("local_ms", local.t_ms);
                    pair_parts(&mut remote, extra, rtt, tcp);
                    remote.l_ms = Some(local.t_ms + rtt);
                    if !local.ok {
                        remote.put("pair_failed", true);
                    }
                }
                None => remote.fail("no RTT: the ping of the route failed"),
            }
            out.add(local);
            out.add(remote);
        }
    }

    /// An attached terminal: `facade attach` on a pseudo-terminal of the driver's.
    struct Attached {
        child: Child,
        master: File,
        text: Text,
    }

    /// Where the terminal's output stands between text and control sequences, across reads.
    #[derive(Clone, Copy)]
    enum Text {
        Plain,
        Escape,
        Csi,
        String,
        StringEscape,
    }

    impl Text {
        /// Takes one output byte, and returns it when it is shown text.
        fn shown(&mut self, byte: u8) -> Option<u8> {
            *self = match (*self, byte) {
                (Text::Plain, 0x1b) => Text::Escape,
                (Text::Plain, _) => return (byte >= 0x20).then_some(byte),
                (Text::Escape, b'[') => Text::Csi,
                (Text::Escape, b']' | b'P' | b'_' | b'^' | b'X') => Text::String,
                // Sequences with intermediates, such as `ESC ( B`.
                (Text::Escape, 0x20..=0x2f) => Text::Escape,
                (Text::Escape, _) => Text::Plain,
                (Text::Csi, 0x40..=0x7e) => Text::Plain,
                (Text::Csi, _) => Text::Csi,
                (Text::String, 0x07) => Text::Plain,
                (Text::String, 0x1b) => Text::StringEscape,
                (Text::String, _) => Text::String,
                (Text::StringEscape, b'\\') => Text::Plain,
                (Text::StringEscape, _) => Text::String,
            };
            None
        }
    }

    impl Attached {
        fn open(facade: &Facade, reference: &str) -> anyhow::Result<Attached> {
            let size = nix::pty::Winsize {
                ws_row: 30,
                ws_col: 100,
                ws_xpixel: 0,
                ws_ypixel: 0,
            };
            let pty = nix::pty::openpty(Some(&size), None)?;
            let terminal = File::from(pty.slave);
            let mut command = facade.command(&["attach", reference]);
            command
                .stdin(terminal.try_clone()?)
                .stdout(terminal.try_clone()?)
                .stderr(terminal);
            // SAFETY: setsid and the controlling-terminal ioctl are async-signal-safe and only
            // touch the child.
            unsafe {
                command.pre_exec(|| {
                    libc::setsid();
                    libc::ioctl(0, libc::TIOCSCTTY as _, 0);
                    Ok(())
                });
            }
            let child = command.spawn()?;
            drop(command);
            let mut attached = Attached {
                child,
                master: File::from(pty.master),
                text: Text::Plain,
            };
            ensure!(
                !attached.read(Duration::from_secs(10)).is_empty(),
                "the attached terminal showed nothing within 10 s"
            );
            attached.drain(Duration::from_millis(1500));
            Ok(attached)
        }

        fn read(&mut self, timeout: Duration) -> Vec<u8> {
            let mut poll = libc::pollfd {
                fd: self.master.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one valid pollfd for the duration of the call.
            let ready = unsafe { libc::poll(&mut poll, 1, timeout.as_millis() as i32) };
            let mut buffer = [0u8; 65536];
            match ready {
                1.. => self
                    .master
                    .read(&mut buffer)
                    .map(|n| buffer[..n].to_vec())
                    .unwrap_or_default(),
                _ => Vec::new(),
            }
        }

        fn drain(&mut self, how_long: Duration) {
            let end = Instant::now() + how_long;
            while Instant::now() < end {
                self.read(Duration::from_millis(20));
            }
        }

        /// Writes one key and times its echo.
        /// Writes one key and times its echo: the key among the text the terminal shows, not
        /// inside a control sequence such as a color's `m`.
        fn echo(&mut self, key: u8) -> Option<f64> {
            let began = Instant::now();
            self.master.write_all(&[key]).ok()?;
            loop {
                let left = ECHO_LIMIT.checked_sub(began.elapsed())?;
                let bytes = self.read(left);
                if bytes.iter().any(|&byte| self.text.shown(byte) == Some(key)) {
                    return Some(ms(began));
                }
            }
        }
    }

    impl Drop for Attached {
        fn drop(&mut self) {
            // Ctrl-] detaches.
            let _ = self.master.write_all(b"\x1d");
            let end = Instant::now() + Duration::from_secs(2);
            while Instant::now() < end {
                if let Ok(Some(_)) = self.child.try_wait() {
                    return;
                }
                self.read(Duration::from_millis(20));
            }
            // The attach this run started.
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// S3: keystroke echo through `facade attach`, remote against local, key by key.
    fn s3(route: &Route, setup: &Setup, batch: usize, count: usize, out: &mut Samples) {
        let opened = Attached::open(&route.facade, setup.local()).and_then(|local| {
            Attached::open(&route.facade, &setup.remote).map(|remote| (local, remote))
        });
        let (mut local, mut remote) = match opened {
            Ok(both) => both,
            Err(error) => {
                let mut sample = taken(format!("s3.echo.remote.{}", route.role), batch, 0);
                sample.fail(format!("could not attach: {error:#}"));
                out.add(sample);
                return;
            }
        };
        let mut rtt = rtt_ms(route);
        let mut tcp = tcp_rtt_ms(route);
        for i in 0..count {
            let key = b'a' + (i % 13) as u8;
            if i % 13 == 0 && i > 0 {
                // Submit the draft, so the input never grows past a line, and let it settle.
                let _ = local.master.write_all(b"\r");
                let _ = remote.master.write_all(b"\r");
                local.drain(Duration::from_millis(300));
                remote.drain(Duration::from_millis(600));
                rtt = rtt_ms(route);
                tcp = tcp_rtt_ms(route);
            }
            let mut r = taken(format!("s3.echo.remote.{}", route.role), batch, i);
            let mut l = taken(format!("s3.echo.local.{}", route.role), batch, i);
            let (lt, rt) = if i % 2 == 0 {
                let lt = local.echo(key);
                (lt, remote.echo(key))
            } else {
                let rt = remote.echo(key);
                (local.echo(key), rt)
            };
            match lt {
                Some(t) => l.t_ms = t,
                None => l.fail("no echo within 3 s"),
            }
            match rt {
                Some(t) => r.t_ms = t,
                None => r.fail("no echo within 3 s"),
            }
            match (rtt, lt) {
                (Some(rtt), Some(lt)) => {
                    r.put("local_ms", lt);
                    let extra = r.t_ms - lt;
                    pair_parts(&mut r, extra, rtt, tcp);
                    r.l_ms = Some(lt + rtt);
                }
                (None, _) => r.fail("no RTT: the ping of the route failed"),
                (_, None) => r.put("pair_failed", true),
            }
            out.add(l);
            out.add(r);
            local.drain(Duration::from_millis(20));
            remote.drain(Duration::from_millis(20));
        }
        // Submit what is left, so the input is empty again: a message is not delivered over a
        // draft.
        let _ = local.master.write_all(b"\r");
        let _ = remote.master.write_all(b"\r");
        local.drain(Duration::from_millis(600));
        remote.drain(Duration::from_millis(1000));
    }

    /// One cold operation: `send -w` to the remote agent or `list --machine`, checked.
    /// What a cold connect runs first.
    #[derive(Clone, Copy)]
    enum Cold {
        List,
        /// `send -w`: until the CLI took the message.
        SendWait,
        /// `send`: until the message is in the inbox, before its delivery.
        Send,
    }

    impl Cold {
        fn name(self) -> &'static str {
            match self {
                Cold::List => "list",
                Cold::SendWait => "send-w",
                Cold::Send => "send",
            }
        }
    }

    /// One cold operation, checked: a send arrives once, a listing names the remote agent.
    fn cold_operation(route: &Route, setup: &Setup, op: Cold, sample: &mut Sample) {
        let text = token("k");
        let run = match op {
            Cold::List => route.facade.run(&["list", "--machine", &route.machine]),
            Cold::SendWait => route.facade.send_wait(&setup.remote, &text),
            Cold::Send => route
                .facade
                .run(&["send", "-t", "60", &setup.remote, &text]),
        };
        sample.t_ms = run.ms;
        run.note(sample);
        let checked = match op {
            Cold::List => run.check("list --machine").and_then(|out| {
                ensure!(
                    Table::parse(out).row("Reference", &setup.remote).is_some(),
                    "the listing does not name the remote agent"
                );
                Ok(())
            }),
            Cold::SendWait | Cold::Send => run
                .check(op.name())
                .map(drop)
                .and_then(|()| route.facade.arrived_once(&setup.remote, &text)),
        };
        if let Err(error) = checked {
            sample.fail(error);
        }
    }

    fn cold_parts(
        route: &Route,
        sample: &mut Sample,
        control: anyhow::Result<f64>,
        rtt: Option<f64>,
    ) {
        if let Ok(reopened) = session_processes(route) {
            sample.put("session_reopened", !reopened.is_empty());
        }
        sample.put("default_home", route.saved.default_home);
        match control {
            Ok(control) => {
                sample.put("control_ms", control);
                sample.put("extra_ms", sample.t_ms - control);
                sample.l_ms = Some(control);
                if let Some(rtt) = rtt {
                    sample.put("rtt_ms", rtt);
                    sample.put("extra_round_trips", (sample.t_ms - control) / rtt);
                }
                if let Some(tcp) = tcp_rtt_ms(route) {
                    sample.put("tcp_rtt_ms", tcp);
                    sample.put("extra_round_trips_tcp", (sample.t_ms - control) / tcp);
                }
            }
            Err(error) => sample.fail(format!("control failed: {error:#}")),
        }
    }

    /// S4: controlled cold connects, each paired with a control.
    fn s4(
        route: &Route,
        setup: &Setup,
        batch: usize,
        count: usize,
        ops: &[Cold],
        out: &mut Samples,
    ) {
        for i in 0..count {
            let op = ops[(batch + i) % ops.len()];
            let cell = format!("s4.{}", op.name());
            cold_pair(route, &cell, "s4.control", batch, i, out, |sample| {
                cold_operation(route, setup, op, sample)
            });
        }
    }

    /// S4 on machines that run no agent: one pair of an `s4-empty` round.
    fn s4_empty(route: &Route, batch: usize, i: usize, out: &mut Samples) {
        let list = |sample: &mut Sample| empty_listing(route, sample);
        cold_pair(route, "s4.empty", "s4.empty.control", batch, i, out, list);
    }

    /// One cold connect of `cell`, paired with its control, recorded as `control_cell`: a warm-up
    /// `list --machine` opens the session, which is ended; then `operate` and the control run, in
    /// the order the pair's number gives.
    fn cold_pair(
        route: &Route,
        cell: &str,
        control_cell: &str,
        batch: usize,
        i: usize,
        out: &mut Samples,
        operate: impl FnOnce(&mut Sample),
    ) {
        let mut sample = taken(format!("{cell}.{}", route.role), batch, i);
        // Open the session, so there is one to end.
        let warm = route.facade.run(&["list", "--machine", &route.machine]);
        if let Err(error) = warm.check("warm-up list") {
            sample.fail(error);
            out.add(sample);
            return;
        }
        match end_session(route) {
            Ok(0) => {
                sample.fail("no open session to end");
                out.add(sample);
                return;
            }
            Ok(ended) => sample.put("ended_processes", ended as u64),
            Err(error) => {
                sample.fail(error);
                out.add(sample);
                return;
            }
        }
        let rtt = rtt_ms(route);
        let control_first = ((batch + i) / 2) % 2 == 1;
        let control_result = if control_first {
            let control_result = control(route);
            operate(&mut sample);
            control_result
        } else {
            operate(&mut sample);
            control(route)
        };
        let mut control_sample = taken(format!("{control_cell}.{}", route.role), batch, i);
        match &control_result {
            Ok(t) => control_sample.t_ms = *t,
            Err(error) => control_sample.fail(format!("{error:#}")),
        }
        sample.put("control_first", control_first);
        cold_parts(route, &mut sample, control_result, rtt);
        out.add(control_sample);
        out.add(sample);
    }

    /// A cold `list --machine` of a machine that runs no agent, checked: the machine answers and
    /// lists none. An empty listing writes nothing to stdout; a machine that does not answer fails
    /// the command.
    fn empty_listing(route: &Route, sample: &mut Sample) {
        let run = route.facade.run(&["list", "--machine", &route.machine]);
        sample.t_ms = run.ms;
        run.note(sample);
        let checked = run.check("list --machine").and_then(|out| {
            ensure!(
                out.trim().is_empty(),
                "the machine runs agents: {}",
                out.lines().next().unwrap_or_default()
            );
            Ok(())
        });
        if let Err(error) = checked {
            sample.fail(error);
        }
    }

    /// The `s4-empty` rounds: each takes one pair on every route in turn, the order reversed every
    /// other round, so that the routes' builds share each period of the network and neither always
    /// goes first.
    fn rounds(routes: &[Route], options: &Options, out: &mut Samples) -> anyhow::Result<()> {
        let count = routes[0].count("s4-empty", options);
        ensure!(
            routes
                .iter()
                .all(|route| route.count("s4-empty", options) == count),
            "the routes of s4-empty must take the same number of pairs"
        );
        let mut round = 0;
        for batch in 1..=options.batches {
            for i in 0..batch_share(count, options.batches, batch) {
                for index in round_order(routes.len(), round) {
                    s4_empty(&routes[index], batch, i, out);
                }
                round += 1;
            }
        }
        Ok(())
    }

    /// The routes' order in round `round`, counted from 0: as listed, reversed in odd rounds.
    fn round_order(routes: usize, round: usize) -> Vec<usize> {
        let mut order: Vec<usize> = (0..routes).collect();
        if round % 2 == 1 {
            order.reverse();
        }
        order
    }

    /// The samples of `total` that batch `batch` (from 1) of `batches` takes: the first batches
    /// take one more where `total` does not divide evenly.
    fn batch_share(total: usize, batches: usize, batch: usize) -> usize {
        total / batches + usize::from(batch <= total % batches)
    }

    /// The run's first cold connect on a route, a single observation of its own, before any other
    /// remote work of the run: only local commands come before it, so a home freshly added has
    /// learned nothing from a cold connect yet. `list --local` wakes the local daemon without SSH;
    /// a session still open from the machine's addition is ended.
    fn first_cold(route: &Route, out: &mut Samples) {
        let mut sample = taken(format!("s4.first.list.{}", route.role), 0, 0);
        let awake = route.facade.run(&["list", "--local"]);
        match awake
            .check("list --local")
            .map(drop)
            .and_then(|()| end_session(route))
        {
            Ok(ended) => {
                sample.put("ended_processes", ended as u64);
                let rtt = rtt_ms(route);
                sample.at_ns = now_ns();
                let run = route.facade.run(&["list", "--machine", &route.machine]);
                sample.t_ms = run.ms;
                if let Err(error) = run.check("list --machine") {
                    sample.fail(error);
                }
                let control_result = control(route);
                cold_parts(route, &mut sample, control_result, rtt);
            }
            Err(error) => sample.fail(error),
        }
        out.add(sample);
    }

    /// Restarts the home's daemon the way it ends by itself: with no agents and the session ended,
    /// it exits after 30 idle seconds. `list --local` then starts the next one without SSH, so the
    /// samples after it include no local start.
    fn restart_daemon(route: &Route) -> anyhow::Result<()> {
        end_session(route)?;
        let pid = route
            .facade
            .daemon_pid()
            .context("the home's daemon does not run")?;
        let end = Instant::now() + Duration::from_secs(120);
        while exists(pid) {
            ensure!(
                Instant::now() < end,
                "the daemon did not exit within 120 s: something of this home keeps it awake"
            );
            std::thread::sleep(Duration::from_millis(500));
        }
        route
            .facade
            .run(&["list", "--local"])
            .check("list --local")?;
        Ok(())
    }

    /// The natural check: the session closes after 10 idle minutes by itself, then the operation.
    fn natural(route: &Route, setup: &Setup, batch: usize, count: usize, out: &mut Samples) {
        for i in 0..count {
            let op = [Cold::List, Cold::SendWait][(batch + i) % 2];
            let mut sample = taken(format!("s4.natural.{}.{}", op.name(), route.role), batch, i);
            let warm = route.facade.run(&["list", "--machine", &route.machine]);
            let idle_from = Instant::now();
            if let Err(error) = warm.check("warm-up list") {
                sample.fail(error);
                out.add(sample);
                continue;
            }
            eprintln!(
                "  {}: waiting for the session to close by itself",
                route.role
            );
            let closed = loop {
                match session_processes(route) {
                    Ok(pids) if pids.is_empty() => break true,
                    Ok(_) if idle_from.elapsed() > NATURAL_IDLE_LIMIT => break false,
                    Ok(_) => std::thread::sleep(Duration::from_secs(2)),
                    Err(_) => break false,
                }
            };
            sample.put("idle_s", idle_from.elapsed().as_secs_f64());
            if !closed {
                sample.fail("the session did not close by itself within 15 minutes");
                out.add(sample);
                continue;
            }
            let rtt = rtt_ms(route);
            sample.at_ns = now_ns();
            cold_operation(route, setup, op, &mut sample);
            let control_result = control(route);
            cold_parts(route, &mut sample, control_result, rtt);
            out.add(sample);
        }
    }

    /// Remote start to Idle, paired with the stand-in's own start in a terminal there.
    fn start(route: &Route, batch: usize, count: usize, out: &mut Samples) {
        for i in 0..count {
            let mut sample = taken(format!("s5.start-d.remote.{}", route.role), batch, i);
            let rtt = rtt_ms(route);
            let control_first = i % 2 == 1;
            let control_result = control_first.then(|| cli_start_control(route));
            let name = agent_name("s");
            sample.at_ns = now_ns();
            let began = Instant::now();
            match route.facade.start(&name, Some(&route.machine), &route.cli) {
                Ok((reference, run)) => {
                    let agents = Agents::new(vec![(&route.facade, reference.clone())]);
                    sample.put("receipt_ms", run.ms);
                    match route.facade.wait_idle(&reference, Some(&route.machine)) {
                        Ok(()) => sample.t_ms = ms(began),
                        Err(error) => sample.fail(error),
                    }
                    agents.end();
                }
                Err(error) => sample.fail(error),
            }
            let control_result = control_result.unwrap_or_else(|| cli_start_control(route));
            let mut control_sample = taken(format!("s5.control.remote.{}", route.role), batch, i);
            match control_result {
                Ok(control) => {
                    control_sample.t_ms = control;
                    sample.put("control_ms", control);
                    sample.put("extra_ms", sample.t_ms - control);
                    sample.l_ms = Some(control);
                }
                Err(error) => {
                    control_sample.fail(format!("{error:#}"));
                    sample.fail(format!("control failed: {error:#}"));
                }
            }
            if let Some(rtt) = rtt {
                sample.put("rtt_ms", rtt);
            }
            sample.put("control_first", control_first);
            // Idle is seen through polls of `list --machine`: each adds up to one listing's time.
            sample.put("idle_by_polling", true);
            out.add(control_sample);
            out.add(sample);
        }
    }

    /// `list --machine` and `status` with the session open.
    fn query(route: &Route, setup: &Setup, batch: usize, count: usize, out: &mut Samples) {
        for i in 0..count {
            let rtt = rtt_ms(route);
            let mut list = taken(format!("c5.list.remote.{}", route.role), batch, i);
            cold_operation(route, setup, Cold::List, &mut list);
            let mut status = taken(format!("c5.status.{}", route.role), batch, i);
            let run = route.facade.run(&["status"]);
            status.t_ms = run.ms;
            if let Err(error) = run.check("status") {
                status.fail(error);
            }
            let mut local = taken(format!("c5.list.local.{}", route.role), batch, i);
            let run = route.facade.run(&["list", "--local"]);
            local.t_ms = run.ms;
            match run.check("list --local") {
                Ok(out) if Table::parse(out).row("Reference", setup.local()).is_none() => {
                    local.fail("the listing does not name the local agent")
                }
                Ok(_) => {}
                Err(error) => local.fail(error),
            }
            if let Some(rtt) = rtt {
                list.put("local_ms", local.t_ms);
                let extra = list.t_ms - local.t_ms;
                pair_parts(&mut list, extra, rtt, tcp_rtt_ms(route));
                list.l_ms = Some(local.t_ms + rtt);
                status.put("rtt_ms", rtt);
            }
            out.add(local);
            out.add(list);
            out.add(status);
        }
    }

    /// Wake: the remote daemon sleeps (no agents there, idle past 30 s); the session is closed so
    /// it cannot keep the remote daemon awake.
    fn wake(route: &Route, batch: usize, count: usize, out: &mut Samples) {
        for i in 0..count {
            let start = i % 2 == 1;
            let what = if start { "start-d" } else { "list" };
            let mut sample = taken(format!("c6.wake.{what}.{}", route.role), batch, i);
            if let Err(error) = end_session(route) {
                sample.fail(error);
                out.add(sample);
                continue;
            }
            std::thread::sleep(SLEEP_AFTER);
            let rtt = rtt_ms(route);
            sample.at_ns = now_ns();
            if start {
                let name = agent_name("w");
                let began = Instant::now();
                match route.facade.start(&name, Some(&route.machine), &route.cli) {
                    Ok((reference, run)) => {
                        let agents = Agents::new(vec![(&route.facade, reference.clone())]);
                        sample.put("receipt_ms", run.ms);
                        match route.facade.wait_idle(&reference, Some(&route.machine)) {
                            Ok(()) => sample.t_ms = ms(began),
                            Err(error) => sample.fail(error),
                        }
                        agents.end();
                    }
                    Err(error) => sample.fail(error),
                }
            } else {
                let run = route.facade.run(&["list", "--machine", &route.machine]);
                sample.t_ms = run.ms;
                if let Err(error) = run.check("list --machine") {
                    sample.fail(error);
                }
            }
            if let Some(rtt) = rtt {
                sample.put("rtt_ms", rtt);
            }
            sample.put("default_home", route.saved.default_home);
            out.add(sample);
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Cleanup: every agent the run started is stopped, however the run ends

    /// Set once the run is ending: no agent starts after it.
    static STOPPING: AtomicBool = AtomicBool::new(false);

    /// This run's mark, in the name of every agent it starts.
    fn run_mark() -> &'static str {
        static MARK: OnceLock<String> = OnceLock::new();
        MARK.get_or_init(|| {
            format!(
                "{:05x}",
                (now_ns() ^ u64::from(std::process::id())) & 0xfffff
            )
        })
    }

    /// A new agent's name: `perf-<run>-<kind><n>`.
    fn agent_name(kind: &str) -> String {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        format!("perf-{}-{kind}{n}", run_mark())
    }

    /// Where a route's agents run, for the cleanup.
    #[derive(Clone)]
    struct Place {
        role: String,
        facade: Facade,
        machine: String,
    }

    /// Stops every running agent that carries this run's mark, on this machine and on each route's
    /// machine, as each route's home lists them, and says what it stopped. It finds agents whose
    /// start answered too late to be recorded, too.
    fn clean_up(places: &[Place]) {
        let mark = format!("perf-{}-", run_mark());
        let mut seen = std::collections::BTreeSet::new();
        for place in places {
            for args in [
                vec!["list", "--local"],
                vec!["list", "--machine", place.machine.as_str()],
            ] {
                let run = place.facade.run(&args);
                if !run.ok {
                    eprintln!(
                        "cleanup: route {}: `{}` failed: {}",
                        place.role,
                        args.join(" "),
                        run.stderr.trim()
                    );
                    continue;
                }
                let table = Table::parse(&run.stdout);
                if !["Name", "Reference"]
                    .iter()
                    .all(|label| table.header.iter().any(|given| given == label))
                {
                    continue;
                }
                for row in &table.rows {
                    let name = table.cell(row, "Name");
                    let reference = table.cell(row, "Reference");
                    if !name.starts_with(&mark)
                        || !seen.insert((place.facade.home.clone(), reference.to_string()))
                    {
                        continue;
                    }
                    let stop = place.facade.run(&["stop", reference]);
                    if stop.ok {
                        eprintln!(
                            "cleanup: stopped {reference} ({name}, route {})",
                            place.role
                        );
                    } else {
                        eprintln!(
                            "cleanup: could not stop {reference} ({name}, route {}): {}",
                            place.role,
                            stop.stderr.trim()
                        );
                    }
                }
            }
        }
    }

    /// The write end of the pipe the signal handler wakes the cleanup through.
    static SIGNAL_PIPE: AtomicI32 = AtomicI32::new(-1);

    extern "C" fn on_signal(signal: libc::c_int) {
        let byte = signal as u8;
        // SAFETY: write is async-signal-safe; the descriptor stays open for the process's life.
        unsafe {
            libc::write(
                SIGNAL_PIPE.load(Ordering::SeqCst),
                (&raw const byte).cast(),
                1,
            )
        };
    }

    /// On SIGINT, SIGTERM or SIGHUP: clean up, then exit with 128 + the signal's number.
    fn clean_up_on_signals(places: Vec<Place>) -> anyhow::Result<()> {
        let mut ends = [0; 2];
        // SAFETY: pipe fills the two descriptors it is given.
        ensure!(
            unsafe { libc::pipe(ends.as_mut_ptr()) } == 0,
            "could not make the signal pipe"
        );
        SIGNAL_PIPE.store(ends[1], Ordering::SeqCst);
        // SAFETY: the read end is this program's own, used by this thread only.
        let mut read = unsafe { File::from_raw_fd(ends[0]) };
        std::thread::spawn(move || {
            let mut signal = [0u8];
            if read.read_exact(&mut signal).is_ok() {
                STOPPING.store(true, Ordering::SeqCst);
                eprintln!(
                    "facade-perf-remote: stopped by signal {}; stopping the agents this run started",
                    signal[0]
                );
                for pid in CONTROLS.lock().unwrap().iter() {
                    // SAFETY: a signal to an ssh this run started and has not collected.
                    unsafe { libc::kill(*pid as libc::pid_t, libc::SIGTERM) };
                    eprintln!("cleanup: ended control ssh {pid}");
                }
                clean_up(&places);
                // A control the measuring thread started meanwhile goes too.
                for pid in CONTROLS.lock().unwrap().iter() {
                    // SAFETY: as above.
                    unsafe { libc::kill(*pid as libc::pid_t, libc::SIGTERM) };
                    eprintln!("cleanup: ended control ssh {pid}");
                }
                std::process::exit(128 + i32::from(signal[0]));
            }
        });
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            // SAFETY: the handler only writes one byte to a pipe.
            unsafe { libc::signal(signal, on_signal as *const () as libc::sighandler_t) };
        }
        Ok(())
    }

    // ---------------------------------------------------------------------------------------------
    // Agent records

    /// How many agent records each end of a route holds, at the end of the run (its own agents
    /// included): a cold connect carries the remote home's records, ended ones too, so its time
    /// grows with them. Both stores are read only: this machine's directly, the remote one through
    /// a login with the control's SSH options and the remote `python3`. Counted after the run's
    /// cleanup: the remote count opens an SSH connection of its own, though no Facade session.
    fn agent_records(route: &Route) -> Value {
        const COUNT: &str = "SELECT COUNT(*), COALESCE(SUM(exit_at IS NULL), 0) FROM agents";
        let local = rusqlite::Connection::open_with_flags(
            route.facade.home.join("framework/facade.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .ok()
        .and_then(|db| {
            db.query_row(COUNT, [], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            })
            .ok()
        });
        let remote = remote_agent_records(route, COUNT);
        json!({
            "initiating_total": local.map(|counts| counts.0),
            "initiating_running": local.map(|counts| counts.1),
            "remote_total": remote.map(|counts| counts.0),
            "remote_running": remote.map(|counts| counts.1),
        })
    }

    /// The remote home's agent records, total and running, read from its store.
    fn remote_agent_records(route: &Route, count: &str) -> Option<(u64, u64)> {
        let home = match &route.saved.remote_home {
            Some(home) => format!("'{}'", home.replace('\'', "'\\''")),
            None => "\"$HOME/.facade\"".to_string(),
        };
        let mut child = control_ssh(route, false).ok()?;
        let mut output = Output::of(&mut child);
        let mut stdin = child.stdin.take()?;
        let script = format!(
            "python3 - {home} <<'PR4COUNT'\nimport sqlite3, sys\n\
             db = sqlite3.connect('file:' + sys.argv[1] + '/framework/facade.db?mode=ro', uri=True)\n\
             total, running = db.execute('{count}').fetchone()\n\
             print('pr4' + 'count', total, running, 'pr4' + 'end')\nPR4COUNT\nexit\n"
        );
        let _ = stdin.write_all(script.as_bytes());
        let found = output.wait_for(b"pr4end", CONTROL_LIMIT);
        drop(stdin);
        let _ = child.kill();
        let _ = child.wait();
        if !found {
            return None;
        }
        let text = String::from_utf8_lossy(&output.seen).into_owned();
        let mut words = text.split("pr4count ").nth(1)?.split_whitespace();
        Some((words.next()?.parse().ok()?, words.next()?.parse().ok()?))
    }

    // ---------------------------------------------------------------------------------------------
    // The cold report

    /// The cold cell and the route of a sample's cell name, `s4.<what>.<role>`, by the longest
    /// role of the run it ends with. None for a control and for the other cells.
    fn cold_cell<'a>(cell: &str, roles: &[&'a str]) -> Option<(String, &'a str)> {
        let rest = cell.strip_prefix("s4.")?;
        let role = *roles
            .iter()
            .filter(|role| {
                rest.strip_suffix(**role)
                    .is_some_and(|what| what.len() > 1 && what.ends_with('.'))
            })
            .max_by_key(|role| role.len())?;
        let what = &rest[..rest.len() - role.len() - 1];
        (what != "control" && !what.ends_with(".control")).then(|| (format!("s4.{what}"), role))
    }

    /// A sample's named part, where it has one.
    fn part(sample: &Sample, name: &str) -> Option<f64> {
        sample.parts.get(name).and_then(Value::as_f64)
    }

    /// The cold connects of a run, from its manifest and samples: per cold cell and route, and per
    /// cell each later route's saving against the first (the comment at the top says what each
    /// gives). A saving is the first route's extra less the other's, so a cheaper cold connect
    /// saves a positive amount.
    fn cold_report(manifest: &Value, samples: &[Sample]) -> Value {
        let routes: Vec<(&Value, &str)> = manifest["routes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|route| Some((route, route["role"].as_str()?)))
            .collect();
        let roles: Vec<&str> = routes.iter().map(|(_, role)| *role).collect();
        let mut cells: Vec<String> = Vec::new();
        let mut groups: BTreeMap<(String, &str), Vec<&Sample>> = BTreeMap::new();
        for sample in samples {
            let Some((cell, role)) = cold_cell(&sample.cell, &roles) else {
                continue;
            };
            if !cells.contains(&cell) {
                cells.push(cell.clone());
            }
            groups.entry((cell, role)).or_default().push(sample);
        }
        let passed = |cell: &str, role: &str| -> Vec<&Sample> {
            groups
                .get(&(cell.to_string(), role))
                .into_iter()
                .flatten()
                .copied()
                .filter(|sample| sample.ok)
                .collect()
        };
        let mut rows = Vec::new();
        for cell in &cells {
            for (route, role) in &routes {
                let Some(group) = groups.get(&(cell.clone(), *role)) else {
                    continue;
                };
                let kept = passed(cell, role);
                let each = |value: fn(&Sample) -> Option<f64>| {
                    distribution(kept.iter().filter_map(|sample| value(sample)).collect())
                };
                let less_tcp = each(|s| Some(part(s, "extra_ms")? - part(s, "tcp_rtt_ms")?));
                rows.push(json!({
                    "cell": cell,
                    "route": role,
                    "build": route["build"],
                    "delay_rtt_ms": route["delay_rtt_ms"],
                    "passed": kept.len(),
                    "failed": group.len() - kept.len(),
                    "extra_ms": each(|s| part(s, "extra_ms")),
                    "extra_less_tcp_rtt_ms": less_tcp,
                    "control_ms": each(|s| part(s, "control_ms")),
                    "operation_ms": each(|s| Some(s.t_ms)),
                }));
            }
        }
        // Each passed pair's extra by its batch and number.
        let extras = |cell: &str, role: &str| -> BTreeMap<(u32, u32), f64> {
            passed(cell, role)
                .into_iter()
                .filter_map(|sample| Some(((sample.batch, sample.i), part(sample, "extra_ms")?)))
                .collect()
        };
        let mut pairs = Vec::new();
        if let Some((first, others)) = roles.split_first() {
            for cell in &cells {
                let baseline = extras(cell, first);
                for role in others {
                    let candidate = extras(cell, role);
                    let savings: Vec<f64> = baseline
                        .iter()
                        .filter_map(|(key, extra)| Some(extra - candidate.get(key)?))
                        .collect();
                    if savings.is_empty() {
                        continue;
                    }
                    pairs.push(json!({
                        "cell": cell,
                        "baseline": first,
                        "candidate": role,
                        "pairs": savings.len(),
                        "saving_ms": distribution(savings),
                    }));
                }
            }
        }
        json!({ "cells": rows, "pairs": pairs })
    }

    /// `cold.md`: the report's cells, then its savings.
    fn cold_table(report: &Value) -> String {
        let ms = |value: &Value| {
            value
                .as_f64()
                .map_or_else(|| "-".to_string(), |v| format!("{v:.1}"))
        };
        let text_of = |value: &Value| value.as_str().unwrap_or("-").to_string();
        let mut text = String::from(
            "| Cell | Route | Build | Fixed RTT ms | Passed | Failed | Extra p50 / p95 ms | \
             Extra less TCP RTT p50 ms | Control p50 ms | Operation p50 ms |\n\
             | --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n",
        );
        for row in report["cells"].as_array().into_iter().flatten() {
            text.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} / {} | {} | {} | {} |\n",
                text_of(&row["cell"]),
                text_of(&row["route"]),
                text_of(&row["build"]),
                ms(&row["delay_rtt_ms"]),
                row["passed"],
                row["failed"],
                ms(&row["extra_ms"]["p50"]),
                ms(&row["extra_ms"]["p95"]),
                ms(&row["extra_less_tcp_rtt_ms"]["p50"]),
                ms(&row["control_ms"]["p50"]),
                ms(&row["operation_ms"]["p50"]),
            ));
        }
        let pairs = report["pairs"].as_array().into_iter().flatten();
        for (index, pair) in pairs.enumerate() {
            if index == 0 {
                text.push_str(
                    "\n| Cell | Baseline | Candidate | Pairs | Saving p50 ms (95% interval) |\n\
                     | --- | --- | --- | ---: | ---: |\n",
                );
            }
            let saving = &pair["saving_ms"];
            let interval = &saving["p50_interval"];
            // Below six pairs no two ranks hold the median with 95% certainty.
            let interval = if interval["exact"].as_bool() == Some(true) {
                format!("{} to {}", ms(&interval["low"]), ms(&interval["high"]))
            } else {
                "too few pairs".to_string()
            };
            text.push_str(&format!(
                "| {} | {} | {} | {} | {} ({interval}) |\n",
                text_of(&pair["cell"]),
                text_of(&pair["baseline"]),
                text_of(&pair["candidate"]),
                pair["pairs"],
                ms(&saving["p50"]),
            ));
        }
        text
    }

    /// Writes `cold.json` and `cold.md` into a run's folder from its manifest and samples, and
    /// returns the table; None when the run took no cold connect.
    fn write_cold_report(folder: &Path) -> anyhow::Result<Option<String>> {
        let manifest: Value = serde_json::from_str(
            &std::fs::read_to_string(folder.join("manifest.json"))
                .context("could not read the run's manifest.json")?,
        )
        .context("the run's manifest.json is not JSON")?;
        let samples = read_samples(&folder.join("samples.jsonl"))
            .context("could not read the run's samples.jsonl")?;
        let report = cold_report(&manifest, &samples);
        if report["cells"].as_array().is_none_or(Vec::is_empty) {
            return Ok(None);
        }
        write_json(&folder.join("cold.json"), &report)?;
        let table = cold_table(&report);
        std::fs::write(folder.join("cold.md"), &table)?;
        Ok(Some(table))
    }

    // ---------------------------------------------------------------------------------------------
    // The run

    fn command_line(program: &Path, args: &[&str]) -> Option<String> {
        let out = Command::new(program).args(args).output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// What the manifest adds to the machine's own description: the build and the routes, by role.
    fn fields(routes: &[Route]) -> Map<String, Value> {
        let mut fields = Map::new();
        fields.insert("suite".into(), json!(SUITE));
        fields.insert(
            "build".into(),
            json!(command_line(&routes[0].facade.program, &["--version"])),
        );
        fields.insert(
            "routes".into(),
            json!(
                routes
                    .iter()
                    .map(|route| json!({
                        "role": route.role,
                        "build": command_line(&route.facade.program, &["--version"]),
                        "default_home": route.saved.default_home,
                        "delay_rtt_ms": route.delay,
                    }))
                    .collect::<Vec<_>>()
            ),
        );
        fields
    }

    pub fn run() -> anyhow::Result<()> {
        let options = options()?;
        if let Some(folder) = &options.summarize {
            match write_cold_report(folder)? {
                Some(table) => print!("{table}"),
                None => bail!("the run in {} took no cold connect", folder.display()),
            }
            return Ok(());
        }
        let plan: Value = serde_json::from_str(
            &std::fs::read_to_string(&options.manifest).context("could not read the manifest")?,
        )
        .context("the manifest is not JSON")?;
        let (initiator, routes) = routes(&plan, &options)?;
        let places: Vec<Place> = routes
            .iter()
            .map(|route| Place {
                role: route.role.clone(),
                facade: route.facade.clone(),
                machine: route.machine.clone(),
            })
            .collect();
        clean_up_on_signals(places.clone())?;
        eprintln!(
            "run mark {}: agent names start perf-{}-",
            run_mark(),
            run_mark()
        );
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            measure(options, initiator, routes)
        }));
        STOPPING.store(true, Ordering::SeqCst);
        clean_up(&places);
        if let Ok(Ok((out, routes))) = &outcome {
            // After the cleanup, so the counts hold no running agent of this run.
            let records: Map<String, Value> = routes
                .iter()
                .map(|route| (route.role.clone(), agent_records(route)))
                .collect();
            let mut manifest: Value =
                serde_json::from_str(&std::fs::read_to_string(out.join("manifest.json"))?)?;
            manifest["agent_records"] = Value::Object(records);
            facade_scenarios::perf::write_json(&out.join("manifest.json"), &manifest)?;
        }
        match outcome {
            Ok(result) => result.map(drop),
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }

    /// The run's cells; on success, its output folder and routes, for the agent records.
    fn measure(
        options: Options,
        initiator: String,
        routes: Vec<Route>,
    ) -> anyhow::Result<(PathBuf, Vec<Route>)> {
        let mut rtts: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        for route in &routes {
            let values = (0..10).filter_map(|_| rtt_ms(route)).collect::<Vec<_>>();
            ensure!(
                !values.is_empty(),
                "route {}: its host does not answer ping",
                route.role
            );
            // A fixed-delay route must have its delay switched on: the measured round trip
            // shows it.
            if let (Some(delay), Some(measured)) = (route.delay, median(values.clone())) {
                ensure!(
                    measured >= 0.8 * delay && measured <= 1.2 * delay + 5.0,
                    "route {}: the round trip is {measured:.1} ms, not the route's {delay} ms; \
                     switch its delay first",
                    route.role
                );
            }
            rtts.insert(route.role.clone(), values);
        }
        let mut samples = Samples {
            recorder: Recorder::create(&options.out, manifest(&initiator, fields(&routes)))?,
            counts: BTreeMap::new(),
            parts: BTreeMap::new(),
        };
        let wants = |cell: &str| options.cells.iter().any(|c| c == cell);
        let empty = wants("s4-empty");
        // `s4-send` adds a cold `send` to the cold connects, which returns once the message is in
        // the inbox: its time against `send -w` separates admission from delivery.
        let cold_cells = wants("s4") || wants("s4-send");
        let cold: &[Cold] = if wants("s4-send") {
            &[Cold::List, Cold::SendWait, Cold::Send]
        } else {
            &[Cold::List, Cold::SendWait]
        };
        let needs_agents = cold_cells || ["s2", "s3", "natural", "query"].iter().any(|c| wants(c));
        // Each route's agents and warm-ups first, then the batches, each going through every route
        // in turn, so that routes compared with each other (a baseline and a candidate build)
        // see the same period of the network.
        let mut restarted = Vec::new();
        for route in &routes {
            eprintln!(
                "route {} ({} home)",
                route.role,
                if route.saved.default_home {
                    "default"
                } else {
                    "given"
                }
            );
            if wants("wake") && !route.wake {
                bail!(
                    "route {}: the wake cell needs \"wake\": true in the route",
                    route.role
                );
            }
            if cold_cells || empty || wants("natural") {
                first_cold(route, &mut samples);
                if route.saved.default_home {
                    // What a build learned about a machine without a given home must outlast its
                    // daemon: the samples come from the next one.
                    restart_daemon(route)
                        .with_context(|| format!("route {}: daemon restart", route.role))?;
                    restarted.push(json!(route.role));
                }
            }
        }
        if empty {
            rounds(&routes, &options, &mut samples)?;
        }
        let with_local = ["s2", "s3", "query"].iter().any(|c| wants(c));
        for batch in 1..=options.batches {
            for route in &routes {
                let setup = if needs_agents {
                    Some(
                        setup(route, with_local)
                            .with_context(|| format!("route {}: setup", route.role))?,
                    )
                } else {
                    None
                };
                // For the start and wake cells without the run's agents, one local agent keeps the
                // initiating daemon awake, so that only the remote side starts or wakes.
                let awake = match &setup {
                    None if wants("start") || wants("wake") => {
                        let name = agent_name("a");
                        let (local, _) = route.facade.start(&name, None, &route.cli)?;
                        let agents = Agents::new(vec![(&route.facade, local.clone())]);
                        route.facade.wait_idle(&local, None)?;
                        Some(agents)
                    }
                    _ => None,
                };
                if let Some(setup) = &setup
                    && batch == 1
                    && setup.local.is_some()
                {
                    // Warm the local and remote paths; nothing recorded.
                    s2(route, setup, 0, WARM_UP, &mut samples, false);
                }
                let share =
                    |cell: &str| batch_share(route.count(cell, &options), options.batches, batch);
                if let Some(setup) = &setup {
                    if wants("s2") {
                        s2(route, setup, batch, share("s2"), &mut samples, true);
                    }
                    if wants("s3") {
                        s3(route, setup, batch, share("s3"), &mut samples);
                    }
                    if cold_cells {
                        s4(route, setup, batch, share("s4"), cold, &mut samples);
                    }
                    if wants("query") {
                        query(route, setup, batch, share("query"), &mut samples);
                    }
                    if wants("natural") {
                        natural(route, setup, batch, share("natural"), &mut samples);
                    }
                }
                if wants("start") {
                    start(route, batch, share("start"), &mut samples);
                }
                if wants("wake") {
                    wake(route, batch, share("wake"), &mut samples);
                }
                if let Some(setup) = setup {
                    setup.agents.end();
                }
                if let Some(awake) = awake {
                    awake.end();
                }
            }
        }
        for route in &routes {
            if let Some(values) = (0..10).map(|_| rtt_ms(route)).collect::<Option<Vec<_>>>() {
                rtts.get_mut(&route.role).unwrap().extend(values);
            }
        }
        let rtt = json!(
            rtts.into_iter()
                .map(|(role, values)| (
                    role,
                    json!({ "median": median(values.clone()), "n": values.len() })
                ))
                .collect::<Map<_, _>>()
        );
        samples.recorder.note("rtt_ms", rtt)?;
        samples.recorder.note("parts", samples.parts_summary())?;
        samples
            .recorder
            .note("daemon_restarted_after_first_cold", json!(restarted))?;
        for (cell, (n, failed)) in &samples.counts {
            eprintln!("{cell}: {n} samples, {failed} failed");
        }
        samples.recorder.finish()?;
        if let Some(table) = write_cold_report(&options.out)? {
            eprint!("{table}");
        }
        Ok((options.out, routes))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn shown(output: &[u8]) -> Vec<u8> {
            let mut text = Text::Plain;
            output.iter().filter_map(|&byte| text.shown(byte)).collect()
        }

        #[test]
        fn control_sequences_are_not_shown_text() {
            assert_eq!(shown(b"\x1b[?2026h\x1b[1;5H\x1b[38;5;2mab\x1b[0m"), b"ab");
            assert_eq!(shown(b"\x1b]0;title m\x07c\x1b]8;;x\x1b\\d\x1b(Be"), b"cde");
        }

        #[test]
        fn a_background_receipt_gives_the_reference() {
            assert_eq!(
                started_reference("Started perf-r-1 (a7@asia) in the background.\n").as_deref(),
                Some("a7@asia")
            );
            assert_eq!(started_reference("Could not start"), None);
        }

        #[test]
        fn the_start_control_waits_for_the_prompt_of_the_stand_in_s_rule() {
            assert_eq!(rule_prompt("grok").as_deref(), Some("\u{276f}"));
            assert_eq!(rule_prompt("qoder").as_deref(), Some(">"));
        }

        fn parsed(words: &[&str]) -> anyhow::Result<Options> {
            parse_options(words.iter().map(|word| word.to_string()))
        }

        fn refusal(words: &[&str]) -> String {
            match parsed(words) {
                Ok(_) => panic!("{words:?} was accepted"),
                Err(error) => error.to_string(),
            }
        }

        #[test]
        fn the_empty_roster_cell_runs_alone() {
            let run = ["--manifest", "m.json", "--out", "out"];
            let options = parsed(&[&run[..], &["--cells", "s4-empty"]].concat()).unwrap();
            assert_eq!(options.cells, ["s4-empty"]);
            assert!(
                refusal(&[&run[..], &["--cells", "s4,s4-empty"]].concat()).contains("runs alone")
            );
            assert!(refusal(&[&run[..], &["--cells", "s9"]].concat()).contains("unknown cell s9"));
        }

        #[test]
        fn summarize_needs_only_the_run_s_folder() {
            let options = parsed(&["--summarize", "runs/120ms"]).unwrap();
            assert_eq!(options.summarize, Some(PathBuf::from("runs/120ms")));
            assert!(refusal(&["--cells", "s4"]).contains("--manifest and --out are required"));
        }

        #[test]
        fn rounds_alternate_the_routes_and_batches_share_the_pairs() {
            assert_eq!(round_order(2, 0), [0, 1]);
            assert_eq!(round_order(2, 1), [1, 0]);
            assert_eq!(round_order(3, 3), [2, 1, 0]);
            assert_eq!(
                (1..=3).map(|b| batch_share(24, 3, b)).collect::<Vec<_>>(),
                [8, 8, 8]
            );
            assert_eq!(
                (1..=3).map(|b| batch_share(25, 3, b)).collect::<Vec<_>>(),
                [9, 8, 8]
            );
        }

        #[test]
        fn the_example_manifest_compares_two_builds_at_one_delay() {
            let example: Value = serde_json::from_str(include_str!(
                "../../../scripts/perf/cold-connect.example.json"
            ))
            .unwrap();
            let routes = example["routes"].as_array().unwrap();
            assert_eq!(routes.len(), 2);
            for route in routes {
                for field in ["role", "facade", "home", "machine", "cli"] {
                    assert!(route[field].is_string(), "a route without {field}: {route}");
                }
                assert_eq!(route["delay_rtt_ms"], routes[0]["delay_rtt_ms"]);
                assert_eq!(route["samples"]["s4-empty"], 24);
            }
            assert_ne!(routes[0]["facade"], routes[1]["facade"]);
        }

        #[test]
        fn a_cold_cell_ends_with_the_longest_role_it_names() {
            let roles = ["asia", "x-asia", "b", "a.b"];
            let cell = |name: &str| cold_cell(name, &roles);
            assert_eq!(cell("s4.list.asia"), Some(("s4.list".into(), "asia")));
            assert_eq!(cell("s4.empty.x-asia"), Some(("s4.empty".into(), "x-asia")));
            assert_eq!(
                cell("s4.natural.send-w.a.b"),
                Some(("s4.natural.send-w".into(), "a.b"))
            );
            assert_eq!(cell("s4.first.list.b"), Some(("s4.first.list".into(), "b")));
            for other in [
                "s4.control.asia",
                "s4.empty.control.asia",
                "s4.asia",
                "s4.list.europe",
                "s2.send-w.remote.asia",
            ] {
                assert_eq!(cell(other), None, "{other}");
            }
        }

        /// A cold sample of `cell` whose extra over its control is `extra` ms, on a route whose
        /// session's TCP round trip is 120 ms, with a control of 400 ms.
        fn cold(cell: &str, batch: u32, i: u32, extra: f64) -> Sample {
            Sample::new(SUITE, cell, batch, i)
                .total(400.0 + extra)
                .part("control_ms", 400.0)
                .part("extra_ms", extra)
                .part("tcp_rtt_ms", 120.0)
        }

        fn two_builds() -> Value {
            json!({ "routes": [
                { "role": "old", "build": "facade 0.0.4", "delay_rtt_ms": 120.0 },
                { "role": "new", "build": "facade 0.0.5", "delay_rtt_ms": 120.0 },
            ]})
        }

        fn rounds_of_two_builds() -> Vec<Sample> {
            let mut samples = vec![
                cold("s4.first.list.old", 0, 0, 300.0),
                cold("s4.first.list.new", 0, 0, 250.0),
            ];
            for i in 0..9 {
                let f = f64::from(i);
                samples.push(cold("s4.empty.control.old", 1, i, 0.0));
                samples.push(cold("s4.empty.old", 1, i, 190.0 + f));
                samples.push(cold("s4.empty.control.new", 1, i, 0.0));
                let new = cold("s4.empty.new", 1, i, 130.0 + f);
                // The last pair of the candidate failed: its baseline sample pairs with nothing.
                samples.push(if i == 8 {
                    new.failed("list --machine failed")
                } else {
                    new
                });
            }
            samples
        }

        #[test]
        fn the_cold_report_gives_each_build_s_extra_and_the_paired_saving() {
            let report = cold_report(&two_builds(), &rounds_of_two_builds());
            let rows = report["cells"].as_array().unwrap();
            let row = |cell: &str, route: &str| {
                rows.iter()
                    .find(|row| row["cell"] == cell && row["route"] == route)
                    .unwrap_or_else(|| panic!("no row for {cell} on {route}: {report}"))
            };
            assert_eq!(
                rows.len(),
                4,
                "controls are no cells of their own: {report}"
            );
            let old = row("s4.empty", "old");
            assert_eq!((&old["passed"], &old["failed"]), (&json!(9), &json!(0)));
            assert_eq!(old["build"], "facade 0.0.4");
            // Nine extras from 190 to 198: the fifth.
            assert_eq!(old["extra_ms"]["p50"], 194.0);
            let new = row("s4.empty", "new");
            assert_eq!((&new["passed"], &new["failed"]), (&json!(8), &json!(1)));
            assert_eq!(new["extra_ms"]["p50"], 133.0);
            assert_eq!(new["extra_less_tcp_rtt_ms"]["p50"], 13.0);
            assert_eq!(new["control_ms"]["p50"], 400.0);
            assert_eq!(new["operation_ms"]["p50"], 533.0);
            let pairs = report["pairs"].as_array().unwrap();
            let saving = pairs
                .iter()
                .find(|pair| pair["cell"] == "s4.empty")
                .unwrap();
            assert_eq!(
                (&saving["baseline"], &saving["candidate"]),
                (&json!("old"), &json!("new"))
            );
            assert_eq!(saving["pairs"], 8);
            assert_eq!(saving["saving_ms"]["p50"], 60.0);
            assert_eq!(saving["saving_ms"]["p50_interval"]["exact"], true);
        }

        #[test]
        fn the_cold_table_shows_the_rows_and_says_when_too_few_pairs() {
            let table = cold_table(&cold_report(&two_builds(), &rounds_of_two_builds()));
            assert!(
                table.contains(
                    "| s4.empty | new | facade 0.0.5 | 120.0 | 8 | 1 | 133.0 / 137.0 | 13.0 | \
                     400.0 | 533.0 |"
                ),
                "{table}"
            );
            assert!(
                table.contains("| s4.empty | old | new | 8 | 60.0 (60.0 to 60.0) |"),
                "{table}"
            );
            assert!(
                table.contains("| s4.first.list | old | new | 1 | 50.0 (too few pairs) |"),
                "{table}"
            );
        }

        #[test]
        fn a_finished_run_is_summarized_from_its_folder() {
            let dir = std::env::temp_dir().join(format!("facade-perf-cold-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            write_json(&dir.join("manifest.json"), &two_builds()).unwrap();
            let lines: String = rounds_of_two_builds()
                .iter()
                .map(|sample| format!("{}\n", sample.to_json()))
                .collect();
            std::fs::write(dir.join("samples.jsonl"), lines).unwrap();
            let table = write_cold_report(&dir).unwrap().unwrap();
            assert_eq!(std::fs::read_to_string(dir.join("cold.md")).unwrap(), table);
            let written: Value =
                serde_json::from_str(&std::fs::read_to_string(dir.join("cold.json")).unwrap())
                    .unwrap();
            assert_eq!(written["pairs"][1]["saving_ms"]["p50"], 60.0);
            // A run without cold connects has no report.
            std::fs::write(dir.join("samples.jsonl"), "").unwrap();
            assert_eq!(write_cold_report(&dir).unwrap(), None);
            std::fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn the_remote_stand_in_sets_the_look_and_passes_every_word() {
            assert_eq!(
                stand_in_script("grok", "/home/t/.local/bin/facade-fakecli"),
                "#!/bin/sh\nFAKECLI_LOOK=grok FAKECLI_GROK_START_MS=0 exec \
                 '/home/t/.local/bin/facade-fakecli' \"$@\"\n"
            );
        }
    }
}
