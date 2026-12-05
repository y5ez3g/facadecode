//! One test-home observer per site. The coordinator consumes their newline-delimited captures.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use facade_scenarios::perf::{self, Sample};
use facade_scenarios::serde_json::{self, Value, json};
use facade_scenarios::{stderr, use_installed_build};
use serde::{Deserialize, Serialize};

use super::audit::{self, Audit};
use super::capture::{Capture, Observer};
use super::host::{self, Host};
use super::ledger::{AgentRoot, Reader};
use super::native::{self, Trace};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    pub sites: Vec<RemoteSite>,
    #[serde(default)]
    pub ssh_rtt: HashMap<String, Vec<String>>,
    pub ssh_links: Option<Vec<[String; 2]>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RemoteSite {
    pub role: String,
    pub machine: String,
    pub workdir: String,
    /// A command that ends with the remote executable, `--relay-station` and its local config.
    pub worker: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SiteConfig {
    role: String,
    home: PathBuf,
    workdir: PathBuf,
    bin_dir: PathBuf,
    #[serde(default)]
    ssh_rtt: HashMap<String, Vec<String>>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Identity {
    pub machine: String,
    pub role: String,
    pub build: String,
    pub hardware: Value,
}

impl Plan {
    pub fn read(path: &Path, local: &str) -> Result<Self> {
        let plan: Self = serde_json::from_reader(fs::File::open(path)?)?;
        ensure!(
            (1..=2).contains(&plan.sites.len()),
            "zigzag needs two or three sites"
        );
        let mut roles = HashSet::from([local]);
        for site in &plan.sites {
            ensure!(
                role_name(&site.role) && roles.insert(&site.role),
                "duplicate or invalid zigzag role"
            );
            ensure!(
                !site.machine.is_empty() && !site.workdir.is_empty() && !site.worker.is_empty(),
                "{} needs its machine, workdir and worker",
                site.role
            );
        }
        if let Some(links) = &plan.ssh_links {
            let mut pairs = HashSet::new();
            for [source, target] in links {
                ensure!(
                    source != target
                        && roles.contains(source.as_str())
                        && roles.contains(target.as_str()),
                    "SSH link must connect two distinct station roles"
                );
                ensure!(
                    pairs.insert((source.min(target), source.max(target))),
                    "duplicate SSH link"
                );
            }
            ensure!(
                pairs.len() >= roles.len() - 1,
                "the SSH links must connect the stations"
            );
        }
        Ok(plan)
    }
}

pub(super) fn role_name(role: &str) -> bool {
    !role.is_empty()
        && role
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

impl RemoteSite {
    pub fn identify(&self) -> Result<Identity> {
        let id: Identity = self.call(&["identify"])?;
        ensure!(
            id.role == self.role,
            "{} worker identified as a different role",
            self.role
        );
        Ok(id)
    }

    pub fn call<T: for<'de> Deserialize<'de>>(&self, args: &[&str]) -> Result<T> {
        let mut process = Pipe::open(&self.worker, args, false)
            .with_context(|| format!("{}: start station worker", self.role))?;
        let value = process
            .recv(Duration::from_secs(120))
            .with_context(|| format!("{} station {}", self.role, args[0]))?;
        Ok(serde_json::from_str(&value)?)
    }

    pub fn audit(&self, tag: &str, numbers: &[i64]) -> Result<Vec<Audit>> {
        let numbers: Vec<String> = numbers.iter().map(ToString::to_string).collect();
        let mut args = vec!["audit", tag];
        args.extend(numbers.iter().map(String::as_str));
        self.call(&args)
    }

    pub fn native_turns(&self, tag: &str, agents: &[&str]) -> Result<Vec<Trace>> {
        let mut args = vec!["native-turns", tag];
        args.extend_from_slice(agents);
        self.call(&args)
    }

    pub fn start_observer(&self, expected: &str, args: &[&str]) -> Result<RemoteObserver> {
        let mut argv = vec!["observe"];
        argv.extend(args);
        let mut pipe = Pipe::open(&self.worker, &argv, false)?;
        let header = pipe
            .recv(Duration::from_secs(30))
            .with_context(|| format!("{}: observer startup", self.role))?;
        let header: Identity = serde_json::from_str(&header)?;
        ensure!(
            header.role == self.role && header.machine == expected,
            "{} observer opened a different test database",
            self.role
        );
        Ok(RemoteObserver {
            pipe,
            machine: header.machine,
            role: header.role,
            last_frame: Instant::now(),
            drained: false,
        })
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Frame {
    pub phase: String,
    pub capture: Capture,
    pub echoes: Vec<Value>,
    pub drained: bool,
}

pub(super) struct RemoteObserver {
    pipe: Pipe,
    pub machine: String,
    pub role: String,
    last_frame: Instant,
    pub drained: bool,
}

impl RemoteObserver {
    pub fn poll(&mut self) -> Result<Vec<Frame>> {
        let mut result = Vec::new();
        loop {
            match self.pipe.output.try_recv() {
                Ok(line) => {
                    let frame: Frame = serde_json::from_str(&line?)?;
                    self.drained |= frame.drained;
                    self.last_frame = Instant::now();
                    result.push(frame);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) if !result.is_empty() => break,
                Err(TryRecvError::Disconnected) => bail!("{} observer disconnected", self.role),
            }
        }
        ensure!(
            self.last_frame.elapsed() < Duration::from_secs(15),
            "{} observer stopped reporting",
            self.role
        );
        Ok(result)
    }
}

pub(super) struct Pipe {
    child: Child,
    output: Receiver<std::io::Result<String>>,
}

impl Pipe {
    pub(super) fn open(program: &[String], args: &[&str], open_input: bool) -> Result<Self> {
        let (program, prefix) = program.split_first().context("empty station command")?;
        let mut child = Command::new(program)
            .args(prefix)
            .args(args)
            .stdin(if open_input {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .spawn()?;
        let stdout = child.stdout.take().context("station output")?;
        let (send, output) = mpsc::sync_channel(32);
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self { child, output })
    }

    pub(super) fn recv(&mut self, by: Duration) -> Result<String> {
        match self.output.recv_timeout(by) {
            Ok(line) => Ok(line?),
            Err(RecvTimeoutError::Disconnected) => bail!("station command closed its output"),
            Err(RecvTimeoutError::Timeout) => bail!("station command timed out"),
        }
    }

    /// FW-253: phase commands use the station's existing standard-input pipe.
    #[cfg(unix)]
    pub(super) fn send(&mut self, value: &Value) -> Result<()> {
        let input = self
            .child
            .stdin
            .as_mut()
            .context("station input is closed")?;
        writeln!(input, "{value}")?;
        input.flush()?;
        Ok(())
    }

    #[cfg(unix)]
    pub(super) fn poll(&mut self) -> Result<Option<String>> {
        match self.output.try_recv() {
            Ok(line) => Ok(Some(line?)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => bail!("station output closed"),
        }
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(super) fn identity(host: &Host, role: &str) -> Result<Identity> {
    let out = host.command(&["--version"]).output()?;
    ensure!(
        out.status.success(),
        "identify the installed Facade package"
    );
    Ok(Identity {
        machine: host.reader.machine.clone(),
        role: role.into(),
        build: String::from_utf8(out.stdout)?.trim().to_owned(),
        hardware: perf::manifest(role, Default::default()),
    })
}

pub(super) fn rtt(command: &[String]) -> Result<Vec<f64>> {
    let mut pipe = Pipe::open(command, &[], true)?;
    let mut input = pipe.child.stdin.take().context("SSH echo input")?;
    let mut samples = Vec::new();
    for seq in 0..=8 {
        let nonce = format!("relay-echo-{seq}");
        let began = Instant::now();
        writeln!(input, "{nonce}")?;
        input.flush()?;
        let echo = pipe.recv(Duration::from_secs(if seq == 0 { 30 } else { 10 }))?;
        ensure!(echo == nonce, "SSH RTT probe returned an unexpected marker");
        if seq > 0 {
            samples.push(began.elapsed().as_secs_f64() * 1000.0);
        }
    }
    Ok(samples)
}

/// One source clock measures the Shell call through terminal confirmation (SHELL-17).
pub(super) fn send_w(home: &Path, workdir: &Path, to: &str) -> Result<f64> {
    let mut command = host::command(
        home,
        workdir,
        &[
            "send",
            "-w",
            "--timeout",
            "30",
            to,
            "Relay calibration. Reply locally with OK. Do not send a Facade message.",
        ],
    );
    let began = Instant::now();
    let result = command.output()?;
    let elapsed = began.elapsed().as_secs_f64() * 1000.0;
    ensure!(
        result.status.success(),
        "relay send -w calibration: {}",
        stderr(&result).trim()
    );
    Ok(elapsed)
}

pub(super) fn cli(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let conf = args.next().context("station config path")?;
    let args: Vec<String> = args
        .map(|word| {
            word.into_string().map_err(|_| {
                anyhow::anyhow!("station arguments after the config path must be UTF-8")
            })
        })
        .collect::<Result<_>>()?;
    let mut words = args.iter().map(String::as_str);
    let config: SiteConfig = serde_json::from_reader(fs::File::open(conf)?)?;
    let action = words.next().context("station action")?;
    ensure!(role_name(&config.role), "invalid station role");
    let home = host::test_home(&config.home)?;
    let workdir = config.workdir.canonicalize()?;
    let mut out = BufWriter::new(std::io::stdout().lock());
    if action == "audit" {
        let tag = words.next().context("relay tag")?;
        let numbers = words.map(str::parse).collect::<Result<Vec<i64>, _>>()?;
        write_frame(
            &mut out,
            &audit::turns(&home, &Reader::open(&home)?, tag, &numbers),
        )?;
        return Ok(());
    }
    if action == "native-turns" {
        let tag = words.next().context("relay tag")?;
        let agents = words.collect::<Vec<_>>();
        return write_frame(
            &mut out,
            &native::read(&home, &Reader::open(&home)?, tag, &agents),
        );
    }
    if action == "rtt" {
        let target = words.next().context("peer role for SSH RTT")?;
        let argv = config
            .ssh_rtt
            .get(target)
            .context("no measured SSH route for this peer")?;
        return write_frame(&mut out, &rtt(argv)?);
    }
    // SAFETY: this process has only the main thread before selecting the package.
    unsafe {
        std::env::remove_var("FACADE_HOME");
        std::env::remove_var("FACADE_AGENT");
    }
    let programs =
        std::env::temp_dir().join(format!("facade-relay-station-{}", std::process::id()));
    use_installed_build(&config.bin_dir, &programs);
    match action {
        "identify" => write_frame(
            &mut out,
            &identity(&Host::open(&home, &workdir)?, &config.role)?,
        ),
        "send-w" => {
            let target = words.next().context("calibration recipient")?;
            write_frame(&mut out, &send_w(&home, &workdir, target)?)
        }
        "cleanup" => {
            let run = words.next().context("relay run for cleanup")?;
            ensure!(
                run.starts_with("relay-") && role_name(run),
                "invalid relay run"
            );
            let reader = Reader::open(&home)?;
            let machine = reader.machine.replace('-', "");
            let targets = reader
                .active_run_ids(run)?
                .into_iter()
                .map(|id| format!("{id}@{machine}"))
                .collect::<Vec<_>>();
            for chunk in targets.chunks(32) {
                let mut args = vec!["stop"];
                args.extend(chunk.iter().map(String::as_str));
                let _ = host::command(&home, &workdir, &args).output()?;
            }
            write_frame(&mut out, &reader.active_run_ids(run)?.len())
        }
        "observe" => observe(&config, &home, &workdir, words, &mut out),
        _ => bail!("unknown station action"),
    }
}

fn observe<'a>(
    config: &SiteConfig,
    home: &Path,
    workdir: &Path,
    mut args: impl Iterator<Item = &'a str>,
    out: &mut impl Write,
) -> Result<()> {
    let tag = args.next().context("relay tag")?;
    let run = args.next().context("relay run")?;
    let level: usize = args.next().context("relay level")?.parse()?;
    let probe = args.next().context("relay probe ID")?;
    let address = args.next().context("relay probe address")?;
    let limit: u64 = args.next().context("observer time limit")?.parse()?;
    let ids = args.next().context("relay process roster")?;
    let profiles = args.next().context("relay process profiles")?;
    let ids: Vec<_> = ids.split(',').collect();
    let profiles: [String; 4] = serde_json::from_str(profiles)?;
    ensure!(
        ids.len() == level + 1 && ids.last() == Some(&probe),
        "station roster differs from the relay level"
    );
    let roots = ids
        .into_iter()
        .enumerate()
        .map(|(seat, id)| AgentRoot {
            id: id.to_owned(),
            profile: profiles[if seat == level {
                3
            } else {
                seat % profiles.len()
            }]
            .clone(),
        })
        .collect();
    let mut observer = Observer::open(home, &config.role, level, tag, run, roots)?;
    let rule = observer.reader.rule(probe)?;
    let id = Identity {
        machine: observer.reader.machine.clone(),
        role: config.role.clone(),
        build: String::new(),
        hardware: Value::Null,
    };
    let mut command = Some(host::command(home, workdir, &["attach", address]));
    let cell = format!("relay.L{level}.echo.{}", config.role);
    let running = AtomicBool::new(true);
    let failed = AtomicBool::new(false);
    let stop_prefix = format!("{tag}-stop-");
    let deadline = Instant::now() + Duration::from_secs(limit);
    write_frame(out, &id)?;
    std::thread::scope(|scope| -> Result<()> {
        let (running, failed) = (&running, &failed);
        let mut echo = None;
        let mut stopped = HashSet::new();
        let mut phase = "baseline";
        let result = (|| {
            while Instant::now() < deadline {
                let capture = observer.poll(phase)?;
                let mut next_phase = phase;
                for row in &capture.batch.deliveries {
                    if row
                        .request
                        .as_ref()
                        .is_some_and(|id| id.starts_with(&stop_prefix))
                    {
                        next_phase = "drain";
                        if row.settled() {
                            stopped.insert(row.number);
                        }
                    } else if next_phase == "baseline" && row.baton.is_some() {
                        next_phase = "load";
                    }
                }
                let ended = capture.ended.is_some();
                let drained = stopped.len() >= level;
                let echo_failed = failed.load(Ordering::Acquire);
                let mut echoes = Vec::new();
                if next_phase == "load"
                    && let Some(command) = command.take()
                {
                    let (rule, cell) = (&rule, &cell);
                    echo = Some(
                        scope.spawn(move || super::echo(command, rule, cell, running, failed)),
                    );
                }
                if (next_phase == "drain" || echo_failed || ended)
                    && let Some(echo) = echo.take()
                {
                    running.store(false, Ordering::Release);
                    echoes.extend(
                        echo.join()
                            .map_err(|_| anyhow::anyhow!("remote echo probe panic"))?
                            .iter()
                            .map(Sample::to_json),
                    );
                }
                write_frame(
                    out,
                    &Frame {
                        phase: phase.into(),
                        capture,
                        echoes,
                        drained,
                    },
                )?;
                if ended {
                    break;
                }
                phase = if drained { "idle" } else { next_phase };
                std::thread::sleep(Duration::from_millis(500));
            }
            Ok(())
        })();
        running.store(false, Ordering::Release);
        result
    })
}

fn write_frame(out: &mut impl Write, frame: &impl Serialize) -> Result<()> {
    serde_json::to_writer(&mut *out, frame)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

pub(super) fn ssh_echo() -> Result<()> {
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        ensure!(
            line.strip_prefix("relay-echo-")
                .and_then(|n| n.parse::<u32>().ok())
                .is_some(),
            "invalid SSH echo marker"
        );
        writeln!(out, "{line}")?;
        out.flush()?;
    }
    Ok(())
}

#[derive(Serialize)]
pub(super) struct Link {
    pub source: String,
    pub target: String,
    pub rtt_ms: Vec<f64>,
}

impl Link {
    pub fn joins(&self, a: &str, b: &str) -> bool {
        (self.source == a && self.target == b) || (self.source == b && self.target == a)
    }
}

pub(super) fn network_summary(links: &[&Link], local: &[f64], remote: &[f64]) -> Value {
    let median = |values: &[f64]| {
        let mut values = values.to_vec();
        values.sort_by(f64::total_cmp);
        perf::nearest_rank(&values, 0.5)
    };
    let ssh: f64 = links.iter().filter_map(|link| median(&link.rtt_ms)).sum();
    let residuals: Option<Vec<f64>> = median(local).map(|control| {
        remote
            .iter()
            .map(|elapsed| elapsed - ssh - control)
            .collect()
    });
    json!({ "ssh_links": links, "source_local_send_w_ms": local, "cross_send_w_ms": remote,
        "ssh_link_p50_sum_ms": ssh, "source_local_p50_ms": median(local),
        "cross_p50_ms": median(remote),
        "over_local_and_ssh_ms": residuals,
        "over_local_and_ssh_p50_ms": residuals.as_deref().and_then(median),
    })
}

pub(super) type Network = BTreeMap<String, Value>;
