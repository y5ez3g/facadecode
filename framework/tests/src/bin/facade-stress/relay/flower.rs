//! `--suite flower --flower <plan.json>` (FW-253): real CLI agents pass flowers to random peers
//! with MCP `send_message`, and the run reports Facade's side of every pass.
//!
//! Each level of the plan's `agents` runs in a new Facade home under the plan's `root`, with YOLO
//! on and one entry for each of Claude Code, Codex, OpenCode and Pi, a quarter of the seats each
//! by default. Each seat is started with `facade start -d` from its own `HOME`, which holds its
//! CLI's settings and sessions; the CLI gets that environment (START-1) and reaches the plan's one
//! model through `flower_gateway.py`, which meters every request on the seat's own route. Only
//! the gateway gets the provider key: from the variable `FACADE_FLOWER_KEY`, which this program
//! takes out of its own environment as it starts, or else from the file the variable
//! `FACADE_FLOWER_KEY_FILE` names. The CLIs get a placeholder.
//!
//! A level starts every seat at once and times the cold start, checks that `agent.list` holds the
//! seats and nothing else, has each seat call `list_agents` and waits for that turn to end
//! (MSG-49), then puts the flowers `FLOWER <run> <n>` into random seats from the command line.
//! Each seat that receives one sends the same text to another seat. After the plan's `seconds`,
//! or sooner if the gateway stops at its cap or at the provider's rate limit, the gateway refuses
//! new model calls and the messages already accepted get `drain_seconds` to be delivered. Then
//! one `facade stop --all` ends the seats, and every process of the home is watched until it
//! ends. `flower_evidence.rs` reads the evidence and writes the reports.
//!
//! With `start_only`, a level ends once its seats are ready: it times the cold start of that many
//! CLIs at once, from the request and from each CLI's process start, and counts the seats that went
//! into Error before they were ready, then stops them the same way.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use facade_base::time::{iso_now, parse_iso_time};
use facade_scenarios::perf::{self, ProcessRoots};
use facade_scenarios::serde_json::{self, Map, Value, json};
use serde::{Deserialize, Serialize};

use super::super::{SuiteOptions, build_version, folder_hash};
use super::flower_evidence::{self as evidence, CallEnd, Events, Samples, Seat, Window};
use super::flower_watch::Watch;
use super::host::Host;
use super::ledger::Reader;

#[path = "flower_sites.rs"]
pub(super) mod sites;

#[path = "flower/environment.rs"]
mod environment;

const GATEWAY: &str = include_str!("../../../../../scripts/perf/flower_gateway.py");
const CLIS: [&str; 4] = ["claude", "codex", "opencode", "pi"];
/// What the CLIs send as their key; the gateway replaces it with the provider's.
const PLACEHOLDER: &str = "flower-gateway";
/// What the machine may swap out during a level before the memory guard ends it, in MB.
const SWAP_LINE_MB: f64 = 256.0;
/// The variable that may hold the provider key itself.
const PROVIDER_KEY_VARIABLE: &str = "FACADE_FLOWER_KEY";
/// The provider key [`take_provider_key`] took out of this program's environment.
static PROVIDER_KEY: OnceLock<OsString> = OnceLock::new();

/// Takes the provider key out of this program's environment, so that no command it runs, Facade's
/// among them, inherits it; [`Gateway::start`] passes it to the gateway alone. Nothing prints or
/// writes it.
///
/// # Safety
///
/// No other thread may read or write the environment meanwhile.
pub(crate) unsafe fn take_provider_key() {
    if let Some(key) = std::env::var_os(PROVIDER_KEY_VARIABLE) {
        // SAFETY: the caller keeps every other thread away from the environment.
        unsafe { std::env::remove_var(PROVIDER_KEY_VARIABLE) };
        let _ = PROVIDER_KEY.set(key);
    }
}

/// The plan file. Every field but `model`, `upstreams` and `request_cap` has a default.
#[derive(Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Plan {
    /// FW-253: two explicitly prepared test homes; absent for the original local run.
    sites: Option<sites::Plan>,
    /// A new or empty folder for the levels' homes; `<out>/homes` when absent.
    root: Option<PathBuf>,
    /// The seats of each level, increasing.
    agents: Vec<usize>,
    flowers: usize,
    seconds: u64,
    drain_seconds: u64,
    sample_seconds: u64,
    /// How long the seats may take to be ready, and then to finish the opening turn.
    ready_seconds: u64,
    /// How long the seats' processes may take to end after the stop.
    stop_seconds: u64,
    /// The level stops early once the host's available memory falls below this many MB.
    min_available_mb: u64,
    /// Each CLI's share of the seats.
    mix: BTreeMap<String, usize>,
    model: String,
    upstreams: Upstreams,
    /// The most model calls the gateway forwards in the whole run.
    request_cap: u64,
    python: PathBuf,
    /// Seeds the choice of the seats that get the flowers.
    seed: Option<u64>,
    /// Replaces a CLI's `facade.json` entry, as tests do with their test CLI.
    clis: BTreeMap<String, Value>,
    /// Ends each level once its seats are ready, with no opening and no flowers.
    start_only: bool,
    /// A folder each Codex seat's home starts as a copy of, such as a home Codex has already
    /// migrated, as the one a person's Codex agents share is.
    codex_home: Option<PathBuf>,
    /// FW-265: observe Linux service PSS through shutdown and apply the fixed hour gates.
    hour_observation: bool,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Upstreams {
    anthropic: String,
    openai: String,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            sites: None,
            root: None,
            agents: vec![100],
            flowers: 10,
            seconds: 600,
            drain_seconds: 60,
            sample_seconds: 5,
            ready_seconds: 300,
            stop_seconds: 120,
            min_available_mb: 3072,
            mix: CLIS.iter().map(|cli| ((*cli).to_owned(), 1)).collect(),
            model: String::new(),
            upstreams: Upstreams::default(),
            request_cap: 0,
            python: "python3".into(),
            seed: None,
            clis: BTreeMap::new(),
            start_only: false,
            codex_home: None,
            hour_observation: false,
        }
    }
}

impl Plan {
    fn validate(&self) -> Result<()> {
        if let Some(sites) = &self.sites {
            sites.validate(self)?;
        }
        ensure!(
            !self.hour_observation || (cfg!(target_os = "linux") && !self.start_only),
            "hour_observation needs Linux and a flower load"
        );
        // A flower goes from one seat to another; a start alone needs one seat.
        let fewest = if self.start_only { 1 } else { 2 };
        ensure!(
            !self.agents.is_empty()
                && self.agents[0] >= fewest
                && self.agents.windows(2).all(|pair| pair[0] < pair[1]),
            "agents: increasing levels of at least two seats, or one with start_only"
        );
        ensure!(self.flowers > 0, "flowers must be positive");
        ensure!(
            self.seconds > 0
                && self.sample_seconds > 0
                && self.ready_seconds > 0
                && self.stop_seconds > 0,
            "seconds, sample_seconds, ready_seconds and stop_seconds must be positive"
        );
        ensure!(!self.model.trim().is_empty(), "the plan needs a model");
        ensure!(
            !self.upstreams.anthropic.is_empty() && !self.upstreams.openai.is_empty(),
            "the plan needs upstreams.anthropic and upstreams.openai"
        );
        ensure!(self.request_cap > 0, "the plan needs a request_cap");
        ensure!(
            self.mix.keys().all(|cli| CLIS.contains(&cli.as_str()))
                && self.mix.values().any(|share| *share > 0),
            "mix: shares of claude, codex, opencode and pi"
        );
        ensure!(
            self.clis.keys().all(|cli| CLIS.contains(&cli.as_str())),
            "clis: entries for claude, codex, opencode or pi"
        );
        if let Some(home) = &self.codex_home {
            ensure!(
                home.is_dir(),
                "codex_home is not a folder: {}",
                home.display()
            );
        }
        Ok(())
    }

    fn settings(&self) -> Value {
        let mut clis: Map<String, Value> = CLIS
            .iter()
            .map(|&cli| {
                let entry = self.clis.get(cli).cloned().unwrap_or_else(|| match cli {
                    // OpenCode takes its model from its own settings (SET-12).
                    "opencode" => json!({"type": cli}),
                    "pi" => json!({"type": cli, "model": format!("flower/{}", self.model)}),
                    _ => json!({"type": cli, "model": self.model}),
                });
                (format!("flower-{cli}"), entry)
            })
            .collect();
        // ENG-24: only the four explicit flower entries may start a CLI in this test home.
        for name in [
            "claude", "codex", "opencode", "pi", "agy", "muse", "devin", "grok", "kiro-cli",
            "qoder", "omp", "copilot", "kimi",
        ] {
            clis.insert(name.into(), json!({"enabled": false}));
        }
        json!({"yolo": true, "clis": clis})
    }

    /// The CLIs whose versions the run records: those with a share of the seats that run as
    /// themselves. A probe runs the real CLI, so a CLI without seats is not run.
    fn versioned_clis(&self) -> Vec<&'static str> {
        CLIS.iter()
            .copied()
            .filter(|cli| self.mix.get(*cli).is_some_and(|share| *share > 0))
            .filter(|cli| self.runs_itself(cli))
            .collect()
    }

    /// Whether `cli` runs as itself: the plan leaves its entry alone, or keeps its type and program
    /// and changes what it passes, such as its arguments. A test CLI does not.
    fn runs_itself(&self, cli: &str) -> bool {
        self.clis
            .get(cli)
            .is_none_or(|entry| entry["type"] == cli && entry.get("program").is_none())
    }
}

/// The CLI of each seat: the shares by largest remainder, interleaved.
fn seat_clis(mix: &BTreeMap<String, usize>, seats: usize) -> Vec<&'static str> {
    let total: usize = mix.values().sum();
    let mut counts: Vec<(&'static str, usize, usize)> = CLIS
        .iter()
        .map(|&cli| {
            let share = mix.get(cli).copied().unwrap_or(0);
            (cli, seats * share / total, seats * share % total)
        })
        .collect();
    let mut left = seats - counts.iter().map(|count| count.1).sum::<usize>();
    let mut order: Vec<usize> = (0..counts.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(counts[index].2));
    for index in order {
        if left > 0 && counts[index].2 > 0 {
            counts[index].1 += 1;
            left -= 1;
        }
    }
    let mut clis = Vec::with_capacity(seats);
    while clis.len() < seats {
        for (cli, count, _) in &mut counts {
            if *count > 0 {
                clis.push(*cli);
                *count -= 1;
            }
        }
    }
    clis
}

/// SplitMix64: the seats that get the flowers, repeatable from the plan's seed.
struct Choice(u64);

impl Choice {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((mixed ^ (mixed >> 31)) % bound as u64) as usize
    }
}

struct Run {
    id: String,
    plan: Plan,
    root: PathBuf,
    script: PathBuf,
    base: Vec<(OsString, OsString)>,
    events: Events,
    choice: Choice,
    /// Model calls the gateway forwarded in earlier levels.
    forwarded: u64,
    /// The machine's swap-outs when the current level began, in MB.
    swapped_out_at_start: Option<f64>,
    watch: Option<Watch>,
    /// A station's controller closed or ended the run. Checked beside the local guard.
    cancelled: Option<Arc<std::sync::atomic::AtomicBool>>,
}

pub(crate) fn run(options: &SuiteOptions) -> Result<bool> {
    let path = options
        .flower
        .as_ref()
        .context("--suite flower needs --flower <plan.json>")?;
    let mut plan: Plan = serde_json::from_slice(&fs::read(path).context("read the flower plan")?)
        .context("parse the flower plan")?;
    plan.validate()?;
    if plan.sites.is_some() {
        return sites::run(options, plan);
    }
    // Each watched process holds a descriptor until it ends.
    facade_base::limits::raise_open_files();
    fs::create_dir_all(&options.out)?;
    let root = plan
        .root
        .clone()
        .unwrap_or_else(|| options.out.join("homes"));
    ensure!(
        !root.exists() || fs::read_dir(&root)?.next().is_none(),
        "the flower homes need a new or empty folder"
    );
    fs::create_dir_all(&root)?;
    // Every seat path starts here. Windows spells it without the `\\?\` prefix, as a login's
    // own paths are, so that a path a CLI joins with `/` still names a file.
    let root = facade_base::files::real_path(&root)?;
    environment::check_root(&root)?;
    let millis = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let id = format!("flower-{millis:x}-{:x}", std::process::id());
    let mut fields = Map::new();
    fields.insert("suite".into(), json!("flower"));
    fields.insert("run".into(), json!(id));
    fields.insert("build".into(), json!(build_version()));
    if let Some(dir) = &options.bin_dir {
        fields.insert("package_folder_hash".into(), json!(folder_hash(dir)));
    }
    // The plan without its local paths.
    let mut recorded = serde_json::to_value(&plan)?;
    for local in ["root", "python", "codex_home"] {
        recorded.as_object_mut().map(|plan| plan.remove(local));
    }
    fields.insert("plan".into(), recorded);
    let base = environment::passed();
    plan.python = environment::resolve(&plan.python, &base, &std::env::current_dir()?)?;
    fields.insert("cli_versions".into(), cli_versions(&plan, &base, &root));
    let manifest = perf::manifest(&options.role, fields);
    perf::write_json(&options.out.join("manifest.json"), &manifest)?;
    let events = Events::create(&options.out.join("events.jsonl"))?;
    let script = root.join("flower_gateway.py");
    fs::write(&script, GATEWAY)?;
    let seed = plan.seed.unwrap_or(millis);
    let mut run = Run {
        id,
        plan,
        root,
        script,
        base,
        events,
        choice: Choice(seed),
        forwarded: 0,
        swapped_out_at_start: None,
        watch: None,
        cancelled: None,
    };
    println!("== suite flower into {}", options.out.display());
    let mut levels = Vec::new();
    let mut complete = true;
    for agents in run.plan.agents.clone() {
        println!("== flower level {agents}");
        let level = run_level(&mut run, agents);
        complete = level["outcome"] == "complete";
        levels.push(level);
        evidence::write_reports(&options.out, &manifest, &levels, &iso_now())?;
        if !complete {
            break;
        }
    }
    print!("{}", fs::read_to_string(options.out.join("summary.txt"))?);
    Ok(complete)
}

/// The `--version` of each CLI that runs as itself, from its own isolated profile (ENG-24).
fn cli_versions(plan: &Plan, base: &[(OsString, OsString)], root: &Path) -> Value {
    let versions: Map<String, Value> = plan
        .versioned_clis()
        .into_iter()
        .map(|cli| {
            let output = (|| -> Result<_> {
                let seat = Seat::new("version".into(), cli, root.join("versions").join(cli));
                stage(plan, &seat, 0)?;
                let mut variables = base.to_vec();
                variables.extend(environment(plan, &seat, 0)?);
                let rule = facade_rules::find(cli).map_err(anyhow::Error::msg)?;
                Ok(
                    environment::command(Path::new(cli), rule, &variables, &seat.stage)?
                        .arg("--version")
                        .stdin(Stdio::null())
                        .output()?,
                )
            })();
            let version = match output {
                Ok(output) if output.status.success() => {
                    json!(String::from_utf8_lossy(&output.stdout).trim())
                }
                Ok(output) => json!({"error": format!("exit {}", output.status)}),
                Err(error) => json!({"error": error.to_string()}),
            };
            (cli.to_owned(), version)
        })
        .collect();
    Value::Object(versions)
}

/// One level from its new home to its report. An error ends the level, never the run's reports.
fn run_level(run: &mut Run, agents: usize) -> Value {
    run.swapped_out_at_start = perf::memory_pressure().swapped_out_mb;
    let clis = seat_clis(&run.plan.mix, agents);
    let mut mix = Map::new();
    for cli in &clis {
        let count = mix.entry(*cli).or_insert(json!(0));
        *count = json!(count.as_u64().unwrap_or(0) + 1);
    }
    let mut level = json!({
        "agents": agents, "flowers": run.plan.flowers, "seconds": run.plan.seconds,
        "start_only": run.plan.start_only, "mix": mix, "outcome": "running",
    });
    let dir = run.root.join(format!("L{agents}"));
    let mut seats: Vec<Seat> = clis
        .iter()
        .enumerate()
        .map(|(index, cli)| {
            let key = format!("seat-{:03}", index + 1);
            let stage = dir.join("seats").join(&key);
            Seat::new(key, cli, stage)
        })
        .collect();
    let outcome = match drive(run, &dir, &mut seats, &mut level) {
        Ok(outcome) => outcome,
        Err(error) if error.downcast_ref::<MemoryGuard>().is_some() => {
            format!("stopped early: {error:#}")
        }
        Err(error) if error.downcast_ref::<Inconclusive>().is_some() => {
            format!("inconclusive: {error:#}")
        }
        Err(error) => format!("failed: {error:#}"),
    };
    println!("== flower level {agents}: {outcome}");
    level["outcome"] = json!(outcome);
    level["seats"] = json!(seats);
    level
}

fn drive(run: &mut Run, dir: &Path, seats: &mut [Seat], level: &mut Value) -> Result<String> {
    let agents = seats.len();
    let home = dir.join("home");
    fs::create_dir_all(&home)?;
    fs::write(
        home.join("facade.json"),
        serde_json::to_vec_pretty(&run.plan.settings())?,
    )?;
    let cap = run.plan.request_cap.saturating_sub(run.forwarded);
    ensure!(cap > 0, "the run's request cap is spent");
    let mut gateway = Gateway::start(run, cap, agents, dir)?;
    for seat in seats.iter() {
        stage(&run.plan, seat, gateway.port)?;
    }
    let mut samples = Samples::new(run.events.clone(), agents);
    let mut controller = run.base.clone();
    controller.extend(environment::profile(&dir.join("controller"))?);
    let mut window = None;
    let loaded = match Host::open_with_environment(&home, dir, Some(controller)) {
        Ok(mut host) => {
            let loaded = (|| {
                if run.plan.hour_observation {
                    run.watch = Some(Watch::start(&home, run.events.clone(), agents)?);
                }
                load(
                    run,
                    &mut host,
                    &mut gateway,
                    &mut samples,
                    seats,
                    level,
                    &mut window,
                )
            })();
            gateway.seal();
            level["stop"] = stop(run, host, &mut samples, seats);
            loaded
        }
        Err(error) => {
            // The Host can reject its version after starting this new home's daemon. No seat
            // has started, but the service still needs an observed exit and a stop report.
            gateway.seal();
            level["stop"] = stop_unstarted(run, &home, &mut samples, agents);
            Err(error)
        }
    };
    if let Some(watch) = run.watch.take() {
        level["observation"] = watch.finish();
    }
    let (counts, calls) = gateway.finish();
    level["gateway"] = counts;
    run.forwarded += level["gateway"]["forwarded"].as_u64().unwrap_or(0);
    level["resources"] = samples.summary(seats);
    let mut evidence_error = None;
    if let Some(window) = &window {
        level["load"] = json!({
            "began_at": window.since, "ended_at": window.until, "seconds": window.seconds,
        });
        match Reader::open(&home).and_then(|reader| {
            evidence::deliveries(&home, &reader, seats, window, &calls, &run.events, agents)
        }) {
            Ok(deliveries) => level["deliveries"] = deliveries,
            Err(error) => evidence_error = Some(error),
        }
    }
    let halt = after_stop(loaded, &level["stop"])?;
    if let Some(error) = evidence_error {
        return Err(error.context("read the delivery evidence"));
    }
    if let Some(reason) = halt {
        return Ok(format!("stopped early: the gateway stopped at {reason}"));
    }
    if run.plan.hour_observation {
        let observation = &level["observation"];
        if let Some(reason) = observation["halt"].as_str() {
            return Ok(format!("stop line reached: {reason}"));
        }
        for service in ["daemon", "keeper"] {
            if observation[service]["verdict"] == "sustained_growth" {
                bail!("{service} PSS grew persistently; heap cause not established");
            }
            if observation[service]["verdict"] != "no_trend_detected_within_tolerance" {
                return Ok(format!("inconclusive: {service} memory observation"));
            }
        }
        if observation["p95_coverage_complete"] != true {
            return Ok("inconclusive: insufficient complete handoff windows".into());
        }
        for phase in ["facade", "drain_facade"] {
            let totals = &level["deliveries"][phase];
            for field in [
                "lost",
                "unconfirmed",
                "missing_store_receipt",
                "missing_admission_log",
                "mismatched_admission",
                "duplicate_admissions",
                "duplicate_native_deliveries",
                "misdelivered",
                "native_not_seen",
                "invalid_latency",
            ] {
                if totals[field].as_u64().is_some_and(|n| n > 0) {
                    bail!("{phase} audit: {field} is {}", totals[field]);
                }
            }
            if totals["native_unknown"].as_u64().is_none_or(|n| n > 0) {
                return Ok(format!("inconclusive: {phase} native audit incomplete"));
            }
        }
    }
    // Model-side stops thin the load: below the line it says too little about Facade.
    Ok(match level["deliveries"]["moving_share"].as_f64() {
        Some(share) if share < evidence::MOVING_LINE => format!(
            "inconclusive: the flowers kept moving for {:.0}% of the load, below the {:.0}% line",
            share * 100.0,
            evidence::MOVING_LINE * 100.0
        ),
        _ => "complete".to_owned(),
    })
}

/// Keep the original load failure while the completed stop report retains its cleanup evidence.
pub(super) fn after_stop(loaded: Result<Option<String>>, stop: &Value) -> Result<Option<String>> {
    let halt = loaded?;
    if let Some(error) = stop["errors"].as_array().and_then(|errors| errors.first()) {
        bail!("the stop: {}", error.as_str().unwrap_or_default());
    }
    if let Some(remaining) = stop["still_running"].as_u64().filter(|count| *count > 0) {
        bail!("the stop: {remaining} recorded processes have no confirmed exit");
    }
    Ok(halt)
}

/// From the starts to the end of the drain. `window` is set once the flowers go in.
fn load(
    run: &mut Run,
    host: &mut Host,
    gateway: &mut Gateway,
    samples: &mut Samples,
    seats: &mut [Seat],
    level: &mut Value,
    window: &mut Option<Window>,
) -> Result<Option<String>> {
    let started = start(run, host, seats, gateway.port, samples);
    level["start"] = start_summary(&host.home, seats);
    started?;
    if run.plan.start_only {
        return Ok(gateway.halt());
    }
    roster(host, seats)?;
    if let Some(watch) = &run.watch {
        watch.phase("opening");
    }
    let (seconds, errors) = opening(run, host, samples, seats)?;
    level["opening"] = json!({"seconds": seconds, "ended_on_error": errors});
    let since = iso_now();
    let began = Instant::now();
    if let Some(watch) = &run.watch {
        watch.load(began, parse_iso_time(&since).context("load timestamp")?);
    }
    *window = Some(Window {
        run: run.id.clone(),
        flowers: run.plan.flowers,
        since: since.clone(),
        until: String::new(),
        seconds: 0.0,
    });
    let flowers: Vec<_> = (1..=run.plan.flowers)
        .map(|number| {
            let seat = &seats[run.choice.below(seats.len())];
            let text = format!("FLOWER {} {number}", run.id);
            (seat.agent(), text, format!("{}-flower-{number}", run.id))
        })
        .collect();
    let held = host
        .send(flowers, "inbox")
        .and_then(|()| hold(run, host, gateway, samples, began));
    if let Some(window) = window.as_mut() {
        window.until = iso_now();
        window.seconds = began.elapsed().as_secs_f64();
    }
    if let Some(watch) = &run.watch {
        watch.phase("drain");
    }
    let halt = held?;
    gateway.seal();
    level["drain"] = drain(run, host, samples, &since)?;
    Ok(halt)
}

/// Starts every seat at once, the daemon queuing the excess (START-63), and waits until each is
/// ready for messages. A queued start returns only once its CLI runs, so the seats are watched from
/// the first start on. Every start returns before the level goes on or stops, even after an error:
/// a start still queued would begin after the stop.
fn start(
    run: &Run,
    host: &mut Host,
    seats: &mut [Seat],
    port: u16,
    samples: &mut Samples,
) -> Result<()> {
    let began = Instant::now();
    let mut children = Vec::with_capacity(seats.len());
    let mut names = HashMap::new();
    for (index, seat) in seats.iter().enumerate() {
        let workdir = seat.stage.join("work");
        let workdir = workdir.to_str().context("a seat's folder is not UTF-8")?;
        let name = format!("{}-{}", run.id, seat.key);
        let mut command = host.start_command(&name, &profile(seat), None, workdir);
        command
            .envs(environment(&run.plan, seat, port)?)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        children.push(Some(command.spawn().context("run facade start")?));
        names.insert(name, index);
    }
    let mut failures = Vec::new();
    let mut failed = None;
    let mut registered = false;
    let mut next = Instant::now();
    loop {
        for (seat, child) in seats.iter_mut().zip(children.iter_mut()) {
            let Some(running) = child else {
                continue;
            };
            if failed.is_none() && running.try_wait()?.is_none() {
                continue;
            }
            let output = child.take().context("a start")?.wait_with_output()?;
            match host.started(&profile(seat), None, &output) {
                Ok(agent) => {
                    seat.machine = agent.id.machine;
                    seat.id = agent.id.agent;
                    seat.address = agent.address;
                }
                Err(error) => failures.push(format!("{}: {error:#}", seat.key)),
            }
        }
        if !registered && children.iter().all(Option::is_none) {
            let mut roots = ProcessRoots::services(&host.home);
            for seat in seats.iter().filter(|seat| !seat.id.is_empty()) {
                let identity = host
                    .reader
                    .registered_identity(&run.id, &seat.id)
                    .map_err(|error| format!("{}: {error:#}", seat.key));
                roots.agent_identity(seat.cli, identity);
            }
            samples.register(roots);
            samples.take(&host.home, "start")?;
            registered = true;
            if let Some(error) = failed.take() {
                return Err(error);
            }
            ensure!(
                failures.is_empty(),
                "{} of {} starts failed, such as {}",
                failures.len(),
                seats.len(),
                failures[0]
            );
        }
        match watch(run, host, seats, &names, began) {
            Ok(0) if registered => return Ok(()),
            Ok(_) => {}
            Err(error) if registered => return Err(error),
            Err(error) => {
                failed = Some(error);
                continue;
            }
        }
        if registered {
            sample_due(
                samples,
                &host.home,
                "start",
                &mut next,
                run.plan.sample_seconds,
            )?;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// One round of the start's watch: lists the home's agents once, inspects the seats that list as
/// idle, and marks ready those idle with Facade's tools available. The list holds active agents
/// only, so it also inspects each seat whose start has returned but that the list leaves out, and
/// fails at once on a seat that ended before it was ready. Returns how many seats are still
/// waiting, and fails once the plan's `ready_seconds` have passed.
fn watch(
    run: &Run,
    host: &mut Host,
    seats: &mut [Seat],
    names: &HashMap<String, usize>,
    began: Instant,
) -> Result<usize> {
    memory_guard(run, "start")?;
    let reply = host
        .wire
        .call("agent.list", json!({"scope": {"kind": "local"}}));
    let listed = reply["result"]["agents"]
        .as_array()
        .with_context(|| format!("agent.list failed: {}", reply["error"]))?
        .clone();
    let mut first = String::new();
    let mut in_list = vec![false; seats.len()];
    for agent in &listed {
        let Some(&index) = agent["name"].as_str().and_then(|name| names.get(name)) else {
            continue;
        };
        in_list[index] = true;
        let seat = &mut seats[index];
        if seat.ready_at.is_some() {
            continue;
        }
        if seat.started_at.is_none() {
            seat.started_at = agent["started_at"].as_str().map(str::to_owned);
        }
        let state = agent["state"].as_str().unwrap_or("unknown");
        if !matches!(state, "idle" | "just_done" | "ended") {
            // Waiting for you can pass: the daemon answers a startup trust question itself
            // (SEC-4). So can an error the CLI recovers from. The deadline tells a state that
            // stays.
            if first.is_empty() {
                first = seat_state(seat, agent);
            }
            continue;
        }
        let address = agent["address"]
            .as_str()
            .context("a listed agent's address")?;
        let info = host.inspect(address)?;
        let state = info["state"].as_str().unwrap_or("unknown");
        if matches!(state, "idle" | "just_done") && info["tools_state"] == "available" {
            ensure!(info["yolo"] == true, "{} started without YOLO", seat.key);
            seat.ready_seconds = Some(began.elapsed().as_secs_f64());
            seat.ready_at = Some(iso_now());
            seat.pid = info["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok());
        } else if state == "ended" {
            bail!("{} before it was ready", seat_state(seat, &info));
        } else if first.is_empty() {
            first = seat_state(seat, &info);
        }
    }
    // A CLI that ends at its start takes its seat out of the list, often before any round saw it
    // there. A seat the list left out once its start has returned either ended or returned after
    // the list was read.
    for (index, seat) in seats.iter().enumerate() {
        if in_list[index] || seat.ready_at.is_some() || seat.address.is_empty() {
            continue;
        }
        let info = host.inspect(&seat.address)?;
        if info["state"] == "ended" {
            bail!("{} before it was ready", seat_state(seat, &info));
        }
        if first.is_empty() {
            first = seat_state(seat, &info);
        }
    }
    let waiting = seats.iter().filter(|seat| seat.ready_at.is_none()).count();
    if waiting > 0 && began.elapsed() >= Duration::from_secs(run.plan.ready_seconds) {
        if first.is_empty() {
            first = "one still waiting to start".into();
        }
        bail!(
            "{waiting} seats were not ready after {} s, such as {first}",
            run.plan.ready_seconds
        );
    }
    Ok(waiting)
}

/// The level's starts. `ready_within_30_s` and `request_to_ready_s` count from the request, just
/// before the first `facade start -d`; `process_to_ready_s` from each CLI's process start, the
/// agent's `started_at`, which leaves out a start's wait in the daemon's queue (START-63). Both end
/// at the poll that saw the seat ready. `most_starting_at_once` is the most seats between their
/// process start and ready at the same time, and `errors_before_ready` the seats that went into
/// Error before they were ready, by the daemon log.
fn start_summary(home: &Path, seats: &[Seat]) -> Value {
    let ready: Vec<f64> = seats.iter().filter_map(|seat| seat.ready_seconds).collect();
    let from_process: Vec<f64> = seats.iter().filter_map(process_to_ready).collect();
    let errors = evidence::start_errors(home, seats);
    let mut errors_by_cli = Map::new();
    let by_cli: Map<String, Value> = CLIS
        .iter()
        .filter_map(|&cli| {
            let own: Vec<&Seat> = seats.iter().filter(|seat| seat.cli == cli).collect();
            (!own.is_empty()).then(|| {
                let request: Vec<f64> = own.iter().filter_map(|seat| seat.ready_seconds).collect();
                let process = own
                    .iter()
                    .filter_map(|seat| process_to_ready(seat))
                    .collect();
                if let Ok(errors) = &errors {
                    let own = errors.iter().filter(|error| error.seat.cli == cli).count();
                    errors_by_cli.insert(cli.to_owned(), json!(own));
                }
                let summary = json!({
                    "seats": own.len(),
                    "ready": request.len(),
                    "request_to_ready_s": perf::distribution(request),
                    "process_to_ready_s": perf::distribution(process),
                });
                (cli.to_owned(), summary)
            })
        })
        .collect();
    let errors = match errors {
        Ok(errors) => {
            let mut words = BTreeMap::<&str, usize>::new();
            for error in &errors {
                *words.entry(&error.words).or_default() += 1;
            }
            let first: Vec<_> = errors
                .iter()
                .map(|error| {
                    json!({
                        "seat": error.seat.key, "cli": error.seat.cli, "at": error.at,
                        "words": error.words,
                    })
                })
                .collect();
            json!({"seats": errors.len(), "by_cli": errors_by_cli, "words": words, "first": first})
        }
        Err(error) => json!({"error": format!("{error:#}")}),
    };
    json!({
        "ready": ready.len(),
        "all_ready_seconds": (ready.len() == seats.len())
            .then(|| ready.iter().copied().fold(0.0, f64::max)),
        "ready_within_30_s": ready.iter().filter(|seconds| **seconds <= 30.0).count(),
        "ready_within_30_s_of_process_start":
            from_process.iter().filter(|seconds| **seconds <= 30.0).count(),
        "request_to_ready_s": perf::distribution(ready),
        "process_to_ready_s": perf::distribution(from_process),
        "most_starting_at_once": most_starting(seats),
        "errors_before_ready": errors,
        "by_cli": by_cli,
    })
}

/// Seconds from the seat's process start to the poll that saw it ready.
fn process_to_ready(seat: &Seat) -> Option<f64> {
    let started = parse_iso_time(seat.started_at.as_deref()?)?;
    let ready = parse_iso_time(seat.ready_at.as_deref()?)?;
    Some(ready.duration_since(started).ok()?.as_secs_f64())
}

/// The most seats between their process start and ready at the same time; a seat that never got
/// ready counts until the end.
fn most_starting(seats: &[Seat]) -> usize {
    let mut changes: Vec<(SystemTime, i32)> = Vec::new();
    for seat in seats {
        let Some(started) = seat.started_at.as_deref().and_then(parse_iso_time) else {
            continue;
        };
        changes.push((started, 1));
        if let Some(ready) = seat.ready_at.as_deref().and_then(parse_iso_time) {
            changes.push((ready, -1));
        }
    }
    // A seat that became ready as another started leaves first.
    changes.sort();
    let mut starting = 0;
    let mut most = 0;
    for (_, change) in changes {
        starting += change;
        most = most.max(starting);
    }
    most as usize
}

/// The home's agents, as the seats' own `list_agents` would show them, are the seats alone.
fn roster(host: &mut Host, seats: &[Seat]) -> Result<()> {
    let reply = host.wire.call("agent.list", json!({}));
    let agents = reply["result"]["agents"]
        .as_array()
        .with_context(|| format!("agent.list failed: {}", reply["error"]))?;
    let listed: HashSet<(&str, &str)> = agents
        .iter()
        .filter(|agent| agent["state"] != "ended")
        .filter_map(|agent| {
            let reference = &agent["reference"];
            Some((
                reference["machine_id"].as_str()?,
                reference["agent_id"].as_str()?,
            ))
        })
        .collect();
    let seats: HashSet<(&str, &str)> = seats
        .iter()
        .map(|seat| (seat.machine.as_str(), seat.id.as_str()))
        .collect();
    let extra = listed.difference(&seats).count();
    let missing = seats.difference(&listed).count();
    ensure!(
        extra == 0 && missing == 0,
        "agent.list differs from the seats: {extra} more, {missing} missing"
    );
    Ok(())
}

/// Asks every seat to call `list_agents` and waits until each turn has ended (MSG-49). Returns
/// the seconds, and the seats whose turn ended on their CLI's error. The text gives the rule for
/// flowers first, says that messages come by themselves after the turn, so a model does not wait
/// or poll for them, and asks for no message now; a seat that sends one ends the level.
fn opening(
    run: &Run,
    host: &mut Host,
    samples: &mut Samples,
    seats: &[Seat],
) -> Result<(f64, Vec<String>)> {
    let text = format!(
        "Facade flower test {run}. The rule: whenever a message arrives whose text is exactly \
         `FLOWER {run} <number>`, choose one agent at random from your list_agents answer, never \
         yourself, and call send_message with its address and exactly the same text. Pass on only \
         the flowers you receive: never start one or change its number. Do nothing else: do not \
         reply to the sender, run commands or edit files. Each message arrives by itself as your \
         next input once your turn has ended, so never wait or poll for one. Now call list_agents \
         once, send no message, and end your turn by writing the one word ready.",
        run = run.id
    );
    let mut before = Vec::with_capacity(seats.len());
    for seat in seats {
        before.push(host.inspect(&seat.address)?["state"].clone());
    }
    let began = Instant::now();
    let since = iso_now();
    host.send(
        seats.iter().map(|seat| {
            let ticket = format!("{}-{}-opening", run.id, seat.key);
            (seat.agent(), text.clone(), ticket)
        }),
        "delivery",
    )?;
    let deadline = began + Duration::from_secs(run.plan.ready_seconds);
    let mut worked = vec![false; seats.len()];
    let mut errors = Vec::new();
    let mut waiting: Vec<usize> = (0..seats.len()).collect();
    let mut next = Instant::now();
    while !waiting.is_empty() {
        memory_guard(run, "opening")?;
        opening_guard(host, seats, &since)?;
        let mut still = Vec::new();
        let mut first = String::new();
        for index in waiting {
            let seat = &seats[index];
            let info = host.inspect(&seat.address)?;
            match info["state"].as_str().unwrap_or("unknown") {
                "working" => {
                    worked[index] = true;
                    if first.is_empty() {
                        first = seat_state(seat, &info);
                    }
                    still.push(index);
                }
                "just_done" if worked[index] || before[index] != "just_done" => {}
                "idle" if worked[index] => {}
                // The CLI ended its turn on an error, such as a provider's incomplete reply. It
                // keeps running and takes the next message.
                "error" if worked[index] || before[index] != "error" => {
                    errors.push(seat_state(seat, &info));
                }
                "ended" => bail!("{} in its opening turn", seat_state(seat, &info)),
                _ => {
                    if first.is_empty() {
                        first = seat_state(seat, &info);
                    }
                    still.push(index);
                }
            }
        }
        waiting = still;
        if !waiting.is_empty() {
            ensure!(
                Instant::now() < deadline,
                "{} seats had not finished the opening turn after {} s, such as {first}",
                waiting.len(),
                run.plan.ready_seconds,
            );
            sample_due(
                samples,
                &host.home,
                "opening",
                &mut next,
                run.plan.sample_seconds,
            )?;
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    opening_guard(host, seats, &since)?;
    Ok((began.elapsed().as_secs_f64(), errors))
}

/// The opening asks for no message. A seat that sends one, as a model does when it makes up a
/// flower, starts flowers the level did not put in, and the others pass them on: the level stops
/// before its load, with the seat, its CLI and the text.
fn opening_guard(host: &Host, seats: &[Seat], since: &str) -> Result<()> {
    let Some((from, text)) = evidence::first_send(&host.reader, since)? else {
        return Ok(());
    };
    let sender = seats
        .iter()
        .find(|seat| seat.id == from)
        .map_or(from.clone(), |seat| format!("{} ({})", seat.key, seat.cli));
    let text: String = text.chars().take(300).collect();
    Err(Inconclusive(format!(
        "{sender} sent a message during the opening: {text}"
    ))
    .into())
}

/// Ends a level whose load would say too little about Facade; its outcome starts with
/// `inconclusive:`.
#[derive(Debug)]
struct Inconclusive(String);

impl std::fmt::Display for Inconclusive {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Inconclusive {}

/// Samples until the plan's seconds pass, or until the gateway stops; returns why it stopped.
fn hold(
    run: &Run,
    host: &Host,
    gateway: &Gateway,
    samples: &mut Samples,
    began: Instant,
) -> Result<Option<String>> {
    let until = began + Duration::from_secs(run.plan.seconds);
    let mut next = Instant::now();
    loop {
        memory_guard(run, "load")?;
        if let Some(halt) = gateway.halt() {
            return Ok(Some(halt));
        }
        let now = Instant::now();
        if now >= until {
            return Ok(None);
        }
        sample_due(
            samples,
            &host.home,
            "load",
            &mut next,
            run.plan.sample_seconds,
        )?;
        std::thread::sleep(Duration::from_millis(100).min(until - now));
    }
}

/// Gives the messages saved since the flowers went in until the drain's end to be delivered.
fn drain(run: &Run, host: &Host, samples: &mut Samples, since: &str) -> Result<Value> {
    let began = Instant::now();
    let deadline = began + Duration::from_secs(run.plan.drain_seconds);
    let mut next = Instant::now() + Duration::from_secs(run.plan.sample_seconds);
    loop {
        memory_guard(run, "drain")?;
        let pending = evidence::pending(&host.reader, since)?;
        if !pending || Instant::now() >= deadline {
            return Ok(
                json!({"seconds": began.elapsed().as_secs_f64(), "pending_at_end": pending}),
            );
        }
        sample_due(
            samples,
            &host.home,
            "drain",
            &mut next,
            run.plan.sample_seconds,
        )?;
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Ends a level before the host runs short of memory: below the plan's `min_available_mb`, at
/// macOS's memory pressure warning, or past `SWAP_LINE_MB` swapped out since the level began.
/// No more load, and the stop comes next.
#[derive(Debug)]
struct MemoryGuard(String);

impl std::fmt::Display for MemoryGuard {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for MemoryGuard {}

/// The host's memory, as the samples measure it and as the kernel reports it, against the
/// level's lines.
fn memory_guard(run: &Run, phase: &str) -> Result<()> {
    if let Some(watch) = &run.watch
        && let Some(reason) = watch.reason()
    {
        watch.noticed();
        return Err(MemoryGuard(reason).into());
    }
    ensure!(
        !run.cancelled
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)),
        "the controller ended the run during {phase}"
    );
    let machine = perf::machine();
    let available = machine.mem_total_mb - machine.mem_used_mb;
    let pressure = perf::memory_pressure();
    match memory_stop(
        run.plan.min_available_mb,
        available,
        pressure,
        run.swapped_out_at_start,
    ) {
        Some(reason) => Err(MemoryGuard(format!(
            "the memory guard: {reason}, at {} during the {phase}",
            iso_now()
        ))
        .into()),
        None => Ok(()),
    }
}

/// Why the level stops now, if it must: the available memory below `line_mb`, the kernel's
/// memory pressure at its warning level, or more than `SWAP_LINE_MB` swapped out since the
/// level began. A line of 0 turns the guard off.
fn memory_stop(
    line_mb: u64,
    available_mb: f64,
    pressure: perf::MemoryPressure,
    swapped_out_at_start: Option<f64>,
) -> Option<String> {
    if line_mb == 0 {
        return None;
    }
    if available_mb < line_mb as f64 {
        return Some(format!(
            "{available_mb:.0} MB available, below the {line_mb} MB line"
        ));
    }
    if pressure.warned {
        return Some("memory pressure at its warning level".to_owned());
    }
    let swapped = pressure.swapped_out_mb? - swapped_out_at_start?;
    (swapped > SWAP_LINE_MB).then(|| {
        format!(
            "{swapped:.0} MB swapped out since the level began, over the {SWAP_LINE_MB:.0} MB \
             line"
        )
    })
}

fn sample_due(
    samples: &mut Samples,
    home: &Path,
    phase: &str,
    next: &mut Instant,
    seconds: u64,
) -> Result<()> {
    if Instant::now() >= *next {
        samples.take(home, phase)?;
        while *next <= Instant::now() {
            *next += Duration::from_secs(seconds);
        }
    }
    Ok(())
}

/// One `facade stop --all` (SHELL-12), then every process of the home watched until it ends: the
/// seats' within `stop_seconds`, then the daemon and the keeper, which end on their own once no
/// client is left (LIFE-39). What still runs then is ended by PID. Problems are listed in
/// `errors`; the stop always runs to the end.
fn stop(run: &Run, host: Host, samples: &mut Samples, seats: &[Seat]) -> Value {
    stop_scope(run, host, samples, seats, "--all")
}

fn stop_scope(
    run: &Run,
    mut host: Host,
    samples: &mut Samples,
    seats: &[Seat],
    scope: &str,
) -> Value {
    let home = host.home.clone();
    let timeout = Duration::from_secs(run.plan.stop_seconds);
    let mut errors = Vec::new();
    // Every process of the home is known before the stop.
    if let Err(error) = samples.take(&home, "stop") {
        errors.push(format!("sample before the stop: {error:#}"));
    }
    let began = Instant::now();
    if let Some(watch) = &run.watch {
        watch.phase("stop");
    }
    let output = host.command(&["stop", scope]).output();
    let accepted_seconds = began.elapsed().as_secs_f64();
    let (status, receipts) = match &output {
        Ok(output) => {
            let text = String::from_utf8_lossy(&output.stdout);
            let receipts = evidence::stop_receipts(&text);
            let missing = seats
                .iter()
                .filter(|seat| !seat.address.is_empty())
                .filter(|seat| !receipts.contains(seat.address.as_str()))
                .count();
            if !output.status.success() {
                errors.push(format!(
                    "facade stop {scope}: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
            (output.status.code(), Some(missing))
        }
        Err(error) => {
            errors.push(format!("run facade stop {scope}: {error}"));
            (None, None)
        }
    };
    if let Err(error) = evidence::wait_for_exits(&mut samples.processes, began, timeout, false) {
        errors.push(format!("{error:#}"));
    }
    // The store records each exit before the host lets go of the agents.
    let deadline = Instant::now() + timeout;
    while host
        .reader
        .active_run_ids(&run.id)
        .is_ok_and(|active| !active.is_empty())
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(100));
    }
    if let Err(error) = host.confirm_cleanup(&run.id) {
        errors.push(format!("{error:#}"));
    }
    drop(host);
    if let Some(watch) = &run.watch {
        watch.phase("post_stop");
    }
    let mut report = finish_stop(run, &home, samples, seats.len(), began, errors);
    report["accepted_seconds"] = json!(accepted_seconds);
    report["exit_status"] = json!(status);
    report["seats_without_receipt"] = json!(receipts);
    report
}

/// ENG-25: a failed Host has released its connection but may have started this home's service.
/// No seat exists yet, so there is no Shell stop or receipt to claim.
fn stop_unstarted(run: &Run, home: &Path, samples: &mut Samples, agents: usize) -> Value {
    let mut errors = Vec::new();
    let began = Instant::now();
    samples.register(ProcessRoots::services(home));
    if let Err(error) = samples.take(home, "stop") {
        errors.push(format!("sample after the failed host: {error:#}"));
    }
    let mut report = finish_stop(run, home, samples, agents, began, errors);
    report["accepted_seconds"] = Value::Null;
    report["exit_status"] = Value::Null;
    report["seats_without_receipt"] = Value::Null;
    report
}

fn finish_stop(
    run: &Run,
    home: &Path,
    samples: &mut Samples,
    agents: usize,
    began: Instant,
    mut errors: Vec<String>,
) -> Value {
    let timeout = Duration::from_secs(run.plan.stop_seconds);
    if let Err(error) = evidence::wait_for_exits(&mut samples.processes, began, timeout, true) {
        errors.push(format!("{error:#}"));
    }
    if let Err(error) = samples.processes.force_remaining(began) {
        errors.push(format!("{error:#}"));
    }
    let mut report = samples
        .processes
        .report(home, &run.events, agents)
        .unwrap_or_else(|error| {
            errors.push(format!("{error:#}"));
            json!({})
        });
    report["errors"] = json!(errors);
    report
}

/// `seat-001 (claude) was waiting_for_you: {…}`, from `agent.inspect`.
fn seat_state(seat: &Seat, info: &Value) -> String {
    let state = info["state"].as_str().unwrap_or("unknown");
    match &info["state_detail"] {
        Value::Null => format!("{} ({}) was {state}", seat.key, seat.cli),
        detail => format!("{} ({}) was {state}: {detail}", seat.key, seat.cli),
    }
}

fn profile(seat: &Seat) -> String {
    format!("flower-{}", seat.cli)
}

fn route(port: u16, seat: &Seat) -> String {
    format!("http://127.0.0.1:{port}/{}/{}", seat.key, seat.cli)
}

/// The variable the Codex and Pi settings name for their key, set to the placeholder.
const KEY_VARIABLE: &str = "FLOWER_GATEWAY_KEY";

/// The seat's own variables, on top of the passed ones: its `HOME`, and its CLI's settings and
/// route to the gateway.
fn environment(plan: &Plan, seat: &Seat, port: u16) -> Result<Vec<(OsString, OsString)>> {
    let path = |part: &str| seat.stage.join(part).into_os_string();
    let mut variables = Vec::new();
    match seat.cli {
        "claude" => {
            variables.push(("CLAUDE_CONFIG_DIR", path("claude")));
            variables.push(("ANTHROPIC_BASE_URL", route(port, seat).into()));
            variables.push(("ANTHROPIC_AUTH_TOKEN", PLACEHOLDER.into()));
            for name in [
                "ANTHROPIC_MODEL",
                "ANTHROPIC_DEFAULT_HAIKU_MODEL",
                "ANTHROPIC_DEFAULT_SONNET_MODEL",
                "ANTHROPIC_DEFAULT_OPUS_MODEL",
                "ANTHROPIC_DEFAULT_FABLE_MODEL",
                "ANTHROPIC_SMALL_FAST_MODEL",
                "CLAUDE_CODE_SUBAGENT_MODEL",
            ] {
                variables.push((name, plan.model.clone().into()));
            }
            for name in [
                "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
                "DISABLE_TELEMETRY",
                "DISABLE_ERROR_REPORTING",
            ] {
                variables.push((name, "1".into()));
            }
        }
        "codex" => {
            variables.push(("CODEX_HOME", path("codex")));
            variables.push((KEY_VARIABLE, PLACEHOLDER.into()));
        }
        "opencode" => {
            variables.push(("OPENCODE_CONFIG", path("opencode/opencode.json")));
            for (name, part) in [
                ("XDG_CONFIG_HOME", "opencode/config"),
                ("XDG_DATA_HOME", "opencode/data"),
                ("XDG_CACHE_HOME", "opencode/cache"),
                ("XDG_STATE_HOME", "opencode/state"),
            ] {
                variables.push((name, path(part)));
            }
            variables.push(("OPENCODE_DISABLE_MODELS_FETCH", "1".into()));
        }
        "pi" => {
            variables.push(("PI_CODING_AGENT_DIR", path("pi")));
            variables.push((KEY_VARIABLE, PLACEHOLDER.into()));
        }
        _ => {}
    }
    let mut profile = environment::profile(&seat.stage)?;
    profile.extend(
        variables
            .into_iter()
            .map(|(name, value)| (OsString::from(name), value)),
    );
    Ok(profile)
}

/// Writes the seat's CLI settings: the gateway route, the plan's model, and no first-run prompts
/// that Facade does not answer itself.
fn stage(plan: &Plan, seat: &Seat, port: u16) -> Result<()> {
    let model = plan.model.as_str();
    let url = format!("{}/v1", route(port, seat));
    let write = |part: &str, text: String| -> Result<()> {
        let path = seat.stage.join(part);
        fs::create_dir_all(path.parent().context("a settings file has no folder")?)?;
        Ok(fs::write(path, text)?)
    };
    fs::create_dir_all(seat.stage.join("work"))?;
    // Each CLI's web tools are off, so no model fetches or searches the web; Pi has none.
    match seat.cli {
        // Claude Code reads its state from CLAUDE_CONFIG_DIR, or from HOME without it.
        "claude" => {
            let state = json!({"hasCompletedOnboarding": true}).to_string();
            write("claude/.claude.json", state.clone())?;
            write(
                "claude/settings.json",
                json!({"permissions": {"deny": ["WebFetch", "WebSearch"]}}).to_string(),
            )?;
            write(".claude.json", state)
        }
        "codex" => {
            // Its own copy: Codex writes to its home.
            if let Some(home) = &plan.codex_home {
                copy_folder(home, &seat.stage.join("codex"))?;
            }
            write(
                "codex/config.toml",
                format!(
                    "model = {model}\nmodel_provider = \"flower\"\nweb_search = \"disabled\"\n\n\
                     [model_providers.flower]\n\
                     name = \"flower\"\nbase_url = {url}\nenv_key = \"{KEY_VARIABLE}\"\n\
                     wire_api = \"responses\"\n",
                    model = json!(model),
                    url = json!(url),
                ),
            )
        }
        "opencode" => {
            let mut models = Map::new();
            models.insert(model.to_owned(), json!({"name": model}));
            let settings = json!({
                "$schema": "https://opencode.ai/config.json",
                "model": format!("flower/{model}"),
                "small_model": format!("flower/{model}"),
                "autoupdate": false,
                "share": "disabled",
                "tools": {"webfetch": false, "websearch": false},
                "provider": {"flower": {
                    "npm": "@ai-sdk/openai-compatible", "name": "Flower gateway",
                    "options": {"baseURL": url, "apiKey": PLACEHOLDER}, "models": models,
                }},
            });
            write("opencode/opencode.json", settings.to_string())
        }
        "pi" => {
            // Pi reads `apiKey` as a variable's name, or else as the key itself.
            let models = json!({"providers": {"flower": {
                "baseUrl": url, "api": "openai-completions", "apiKey": KEY_VARIABLE,
                "models": [{"id": model, "name": model}],
            }}});
            write("pi/models.json", models.to_string())?;
            let settings = json!({
                "defaultProvider": "flower", "defaultModel": model,
                "enableInstallTelemetry": false,
            });
            write("pi/settings.json", settings.to_string())
        }
        _ => Ok(()),
    }
}

/// `flower_gateway.py`, run by the plan's Python. Its rows go to `events.jsonl` as they come.
struct Gateway {
    child: Child,
    input: Option<ChildStdin>,
    port: u16,
    metered: Arc<Mutex<Metered>>,
    reader: Option<std::thread::JoinHandle<()>>,
}

#[derive(Default, Serialize)]
struct Metered {
    requests: u64,
    forwarded: u64,
    outcomes: BTreeMap<String, u64>,
    statuses: BTreeMap<String, u64>,
    by_cli: BTreeMap<String, u64>,
    /// Each CLI's calls by how they ended, with the provider's reason when a stream did not end
    /// cleanly, such as `incomplete (max_output_tokens)`.
    outcomes_by_cli: BTreeMap<String, BTreeMap<String, u64>>,
    /// Each CLI's lists of tools offered to the model, by name, each list once; events.jsonl
    /// holds each list as the CLI sent it.
    tools_by_cli: BTreeMap<String, Vec<Value>>,
    halt: Option<String>,
    #[serde(skip)]
    ends: Vec<CallEnd>,
}

impl Gateway {
    fn start(run: &Run, cap: u64, level: usize, dir: &Path) -> Result<Self> {
        let home = dir.join("gateway");
        let mut variables = run.base.clone();
        variables.extend(environment::profile(&home)?);
        // Only the gateway receives the provider key, or the file that holds it. Nothing here
        // prints or writes the key, and nothing here reads the file.
        if let Some(key) = PROVIDER_KEY.get() {
            variables.push((PROVIDER_KEY_VARIABLE.into(), key.clone()));
        }
        if let Some(file) = std::env::var_os("FACADE_FLOWER_KEY_FILE") {
            variables.push((
                "FACADE_FLOWER_KEY_FILE".into(),
                std::path::absolute(file)?.into(),
            ));
        }
        let mut child = environment::command(&run.plan.python, None, &variables, &home)?
            .args(["-I", "-B"])
            .arg(&run.script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("run the gateway with {}", run.plan.python.display()))?;
        let mut input = child.stdin.take().context("the gateway's input")?;
        let output = child.stdout.take().context("the gateway's output")?;
        let mut lines = BufReader::new(output).lines();
        let config = json!({
            "anthropic": run.plan.upstreams.anthropic, "openai": run.plan.upstreams.openai,
            "model": run.plan.model, "request_cap": cap,
        });
        let ready = writeln!(input, "{config}")
            .map_err(anyhow::Error::from)
            .and_then(|()| {
                let line = lines
                    .next()
                    .context("the gateway ended before it was ready")??;
                let event: Value = serde_json::from_str(&line)?;
                ensure!(
                    event["event"] == "ready",
                    "the gateway did not start: {}",
                    event["reason"].as_str().unwrap_or("no reason given")
                );
                event["port"]
                    .as_u64()
                    .and_then(|port| u16::try_from(port).ok())
                    .context("the gateway gave no port")
            });
        let port = match ready {
            Ok(port) => port,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        let metered = Arc::new(Mutex::new(Metered::default()));
        let shared = Arc::clone(&metered);
        let events = run.events.clone();
        let reader = std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                let Ok(row) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let mut metered = shared.lock().expect("the gateway's meter");
                if row["event"] == "halt" {
                    if metered.halt.is_none() {
                        metered.halt = Some(label(&row["reason"]));
                    }
                    drop(metered);
                    let _ = events.write("gateway_halt", level, row);
                    continue;
                }
                if row["event"] == "tools" {
                    metered
                        .tools_by_cli
                        .entry(label(&row["profile"]))
                        .or_default()
                        .push(row["names"].clone());
                    drop(metered);
                    let _ = events.write("model_tools", level, row);
                    continue;
                }
                metered.requests += 1;
                metered.forwarded += u64::from(row["forwarded"] == true);
                let outcome = label(&row["outcome"]);
                let end = match row["end_reason"].as_str() {
                    Some(reason) if outcome != "complete" => format!("{outcome} ({reason})"),
                    _ => outcome.clone(),
                };
                *metered.outcomes.entry(outcome).or_default() += 1;
                *metered.statuses.entry(label(&row["status"])).or_default() += 1;
                *metered.by_cli.entry(label(&row["profile"])).or_default() += 1;
                *metered
                    .outcomes_by_cli
                    .entry(label(&row["profile"]))
                    .or_default()
                    .entry(end.clone())
                    .or_default() += 1;
                if let (Some(seat), Some(finished_at)) =
                    (row["seat"].as_str(), row["finished_at"].as_str())
                {
                    metered.ends.push(CallEnd {
                        seat: seat.to_owned(),
                        finished_at: finished_at.to_owned(),
                        label: end,
                    });
                }
                drop(metered);
                let _ = events.write("model_call", level, row);
            }
        });
        Ok(Self {
            child,
            input: Some(input),
            port,
            metered,
            reader: Some(reader),
        })
    }

    fn halt(&self) -> Option<String> {
        self.metered
            .lock()
            .expect("the gateway's meter")
            .halt
            .clone()
    }

    /// Refuses new model calls; those under way finish.
    fn seal(&mut self) {
        if let Some(input) = &mut self.input {
            let _ = writeln!(input, "seal").and_then(|()| input.flush());
        }
    }

    /// Ends the gateway, which ends when its input does, and returns its counts and how each
    /// call ended.
    fn finish(mut self) -> (Value, Vec<CallEnd>) {
        drop(self.input.take());
        let deadline = Instant::now() + Duration::from_secs(5);
        while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        let mut metered = self.metered.lock().expect("the gateway's meter");
        let ends = std::mem::take(&mut metered.ends);
        (serde_json::to_value(&*metered).unwrap_or_default(), ends)
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        drop(self.input.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Copies the files and folders in `from` into `to`. A link is refused, so that the copy holds
/// no path back into `from`.
fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from).with_context(|| format!("read {}", from.display()))? {
        let entry = entry?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_folder(&source, &target)?;
        } else if kind.is_file() {
            fs::copy(&source, &target).with_context(|| format!("copy {}", source.display()))?;
        } else {
            bail!("not a file or a folder: {}", source.display());
        }
    }
    Ok(())
}

fn label(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mix_splits_by_largest_remainder_and_interleaves() {
        let even: BTreeMap<_, _> = CLIS.iter().map(|cli| ((*cli).to_owned(), 1)).collect();
        assert_eq!(
            seat_clis(&even, 6),
            ["claude", "codex", "opencode", "pi", "claude", "codex"]
        );
        let uneven = BTreeMap::from([("codex".to_owned(), 3), ("pi".to_owned(), 1)]);
        let clis = seat_clis(&uneven, 10);
        assert_eq!(clis.iter().filter(|cli| **cli == "codex").count(), 8);
        assert_eq!(clis.iter().filter(|cli| **cli == "pi").count(), 2);
    }

    #[test]
    fn a_start_counts_from_the_cli_and_the_most_starting_at_once() {
        let seat = |started: &str, ready: Option<&str>| {
            let mut seat = Seat::new(String::new(), "pi", PathBuf::new());
            seat.started_at = Some(format!("2026-12-05T06:10:{started}Z"));
            seat.ready_at = ready.map(|at| format!("2026-12-05T06:10:{at}Z"));
            seat
        };
        let mut seats = vec![
            seat("00.000", Some("10.000")),
            seat("05.000", Some("12.500")),
            // Starts as the first gets ready, which leaves first.
            seat("10.000", Some("20.000")),
        ];
        assert_eq!(process_to_ready(&seats[1]), Some(7.5));
        assert_eq!(most_starting(&seats), 2);
        // A seat never ready counts until the end.
        seats.push(seat("11.000", None));
        assert_eq!(process_to_ready(&seats[3]), None);
        assert_eq!(most_starting(&seats), 3);
    }

    #[test]
    fn the_start_example_is_a_start_only_level_of_25_seats_per_cli() {
        let example = include_str!("../../../../../scripts/perf/start.example.json");
        let plan: Plan = serde_json::from_str(example).unwrap();
        plan.validate().unwrap();
        assert!(plan.start_only);
        assert_eq!(plan.agents, [100]);
        let clis = seat_clis(&plan.mix, 100);
        for cli in CLIS {
            assert_eq!(clis.iter().filter(|seat| **seat == cli).count(), 25);
        }
    }

    #[test]
    fn a_cli_given_only_arguments_runs_itself_and_a_test_cli_does_not() {
        let plan: Plan = serde_json::from_value(json!({"clis": {
            "claude": {"type": "claude", "model": "m", "args": ["--strict-mcp-config"]},
            "codex": {"type": "fake", "program": "facade-fakecli"},
            "opencode": {"type": "opencode", "program": "opencode-build"},
        }}))
        .unwrap();
        assert!(plan.runs_itself("claude"));
        assert!(!plan.runs_itself("codex"));
        assert!(!plan.runs_itself("opencode"));
        assert!(plan.runs_itself("pi"));
    }

    #[test]
    fn the_memory_guard_stops_at_its_line_a_pressure_warning_or_swapping() {
        let calm = perf::MemoryPressure {
            warned: false,
            swapped_out_mb: Some(1000.0),
        };
        assert_eq!(memory_stop(3072, 4000.0, calm, Some(1000.0)), None);
        assert_eq!(
            memory_stop(3072, 3000.0, calm, Some(1000.0)).as_deref(),
            Some("3000 MB available, below the 3072 MB line")
        );
        let warned = perf::MemoryPressure {
            warned: true,
            ..calm
        };
        assert_eq!(
            memory_stop(3072, 4000.0, warned, Some(1000.0)).as_deref(),
            Some("memory pressure at its warning level")
        );
        let swapping = |mb| perf::MemoryPressure {
            swapped_out_mb: Some(mb),
            ..calm
        };
        assert_eq!(
            memory_stop(3072, 4000.0, swapping(1300.0), Some(1000.0)).as_deref(),
            Some("300 MB swapped out since the level began, over the 256 MB line")
        );
        // Up to the line, or without a count at the level's start, swapping stops nothing.
        assert_eq!(
            memory_stop(3072, 4000.0, swapping(1256.0), Some(1000.0)),
            None
        );
        assert_eq!(memory_stop(3072, 4000.0, swapping(1300.0), None), None);
        assert_eq!(
            memory_stop(0, 4000.0, perf::MemoryPressure::default(), None),
            None
        );
        // A line of 0 turns the guard off, a pressure warning and swapping included.
        let pressed = perf::MemoryPressure {
            warned: true,
            swapped_out_mb: Some(9000.0),
        };
        assert_eq!(memory_stop(0, 10.0, pressed, Some(0.0)), None);
    }

    #[test]
    fn a_plan_needs_its_model_upstreams_and_cap() {
        let plan: Plan = serde_json::from_value(json!({"agents": [4]})).unwrap();
        assert!(plan.validate().is_err());
        let plan: Plan = serde_json::from_value(json!({
            "agents": [4, 8], "model": "m", "request_cap": 10,
            "upstreams": {"anthropic": "https://a.example", "openai": "https://o.example"},
        }))
        .unwrap();
        plan.validate().unwrap();
        assert!(serde_json::from_value::<Plan>(json!({"agent": [4]})).is_err());
    }

    #[test]
    fn a_start_alone_may_have_one_seat_and_a_flower_load_needs_two() {
        let plan = |start_only| -> Plan {
            serde_json::from_value(json!({
                "agents": [1], "model": "m", "request_cap": 1, "start_only": start_only,
                "upstreams": {"anthropic": "https://a.example", "openai": "https://o.example"},
            }))
            .unwrap()
        };
        plan(true).validate().unwrap();
        assert_eq!(
            plan(false).validate().unwrap_err().to_string(),
            "agents: increasing levels of at least two seats, or one with start_only"
        );
    }

    #[test]
    fn only_the_clis_with_seats_are_asked_their_version() {
        let plan: Plan = serde_json::from_value(json!({"mix": {"codex": 1, "pi": 0}})).unwrap();
        assert_eq!(plan.versioned_clis(), ["codex"]);
        assert_eq!(Plan::default().versioned_clis(), CLIS);
        let plan: Plan = serde_json::from_value(json!({
            "clis": {"codex": {"type": "fake", "program": "facade-fakecli"}},
        }))
        .unwrap();
        assert_eq!(plan.versioned_clis(), ["claude", "opencode", "pi"]);
    }

    #[test]
    fn each_codex_seat_starts_from_its_own_copy_of_the_codex_home() {
        let dir =
            std::env::temp_dir().join(format!("facade-flower-codex-home-{}", std::process::id()));
        let template = dir.join("template");
        let skills = Path::new("skills").join(".system").join("marker");
        fs::create_dir_all(template.join(&skills).parent().unwrap()).unwrap();
        fs::write(template.join("state_5.sqlite"), "migrated").unwrap();
        fs::write(template.join(&skills), "skills").unwrap();
        fs::write(template.join("config.toml"), "the template's settings").unwrap();
        let plan: Plan = serde_json::from_value(json!({
            "agents": [2], "model": "m", "request_cap": 1, "start_only": true,
            "upstreams": {"anthropic": "https://a.example", "openai": "https://o.example"},
            "codex_home": template,
        }))
        .unwrap();
        plan.validate().unwrap();
        let seat_at = |key: &str, cli| Seat::new(key.into(), cli, dir.join(key));
        for seat in [
            seat_at("a", "codex"),
            seat_at("b", "codex"),
            seat_at("c", "pi"),
        ] {
            stage(&plan, &seat, 9).unwrap();
        }
        // Codex writes to its home: one seat's writes reach neither another seat nor the folder.
        fs::write(
            dir.join("a").join("codex").join("state_5.sqlite"),
            "written",
        )
        .unwrap();
        let codex = dir.join("b").join("codex");
        assert_eq!(
            fs::read_to_string(codex.join("state_5.sqlite")).unwrap(),
            "migrated"
        );
        assert_eq!(
            fs::read_to_string(template.join("state_5.sqlite")).unwrap(),
            "migrated"
        );
        assert_eq!(fs::read_to_string(codex.join(&skills)).unwrap(), "skills");
        // The seat's own settings replace the folder's.
        let settings = fs::read_to_string(codex.join("config.toml")).unwrap();
        assert!(
            settings.contains("base_url = \"http://127.0.0.1:9/b/codex/v1\""),
            "{settings}"
        );
        assert!(!dir.join("c").join("codex").exists());
        // A link in the folder is refused, not followed.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&template, template.join("link")).unwrap();
            assert!(stage(&plan, &seat_at("d", "codex"), 9).is_err());
        }
        fs::remove_dir_all(&dir).unwrap();
        let gone = Plan {
            codex_home: Some(dir),
            ..plan
        };
        assert!(
            gone.validate()
                .unwrap_err()
                .to_string()
                .starts_with("codex_home is not a folder")
        );
    }

    #[test]
    fn hour_observation_rejects_the_two_site_plan() {
        let mut plan: Plan = serde_json::from_str(include_str!(
            "../../../../../scripts/perf/flower-sites.example.json"
        ))
        .unwrap();
        // The example's two sites are Linux machines: its paths are absolute on Unix only.
        #[cfg(unix)]
        plan.validate().unwrap();
        plan.hour_observation = true;
        assert_eq!(
            plan.validate().unwrap_err().to_string(),
            "hour_observation does not support sites"
        );
    }

    #[test]
    fn the_choice_repeats_from_its_seed() {
        let draw = |seed| {
            let mut choice = Choice(seed);
            (0..8).map(|_| choice.below(5)).collect::<Vec<_>>()
        };
        assert_eq!(draw(7), draw(7));
        assert!(draw(7).iter().all(|seat| *seat < 5));
    }

    #[test]
    fn the_settings_start_each_cli_with_the_plan_model() {
        let plan = Plan {
            model: "m-1".into(),
            ..Plan::default()
        };
        let text = plan.settings().to_string();
        let settings = facade_base::settings::parse(&text, "facade.json").expect("facade.json");
        let entries = facade_rules::entries::read(&settings);
        for (cli, model) in [
            ("claude", Some("m-1")),
            ("codex", Some("m-1")),
            ("opencode", None),
            ("pi", Some("flower/m-1")),
        ] {
            let entry = facade_rules::entries::find(&entries, &format!("flower-{cli}")).expect(cli);
            assert!(entry.problems.is_empty(), "{cli}: {:?}", entry.problems);
            assert_eq!(
                entry
                    .kind
                    .and_then(|kind| kind.rule())
                    .map(|rule| rule.cli.as_str()),
                Some(cli)
            );
            let options = entry.launch_options(None, None, &[]).expect(cli);
            assert_eq!(options.model.as_deref(), model, "{cli}: {:?}", options.args);
        }
    }

    /// The key leaves this program's environment, so that a command started without clearing the
    /// environment does not inherit it, and stays for the gateway. A copy of this test program runs
    /// the check alone, so that the environment of the tests beside it stays as it is.
    #[test]
    fn take_provider_key_leaves_the_key_out_of_the_environment() {
        const COPY: &str = "FLOWER_TAKE_KEY_COPY";
        let key = OsString::from("sk-flower-take-5d1c08e2a7");
        if std::env::var_os(COPY).is_some() {
            // SAFETY: this copy runs this test alone, and no other thread uses the environment.
            unsafe { take_provider_key() };
            assert_eq!(std::env::var_os(PROVIDER_KEY_VARIABLE), None);
            assert_eq!(PROVIDER_KEY.get(), Some(&key));
            return;
        }
        let path = module_path!().split_once("::").map_or("", |(_, path)| path);
        let name = format!("{path}::take_provider_key_leaves_the_key_out_of_the_environment");
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1"])
            .env(COPY, "1")
            .env(PROVIDER_KEY_VARIABLE, &key)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stdout}{stderr}");
        // A name that matched no test would pass as well.
        assert!(stdout.contains("1 passed"), "{stdout}");
    }
}
