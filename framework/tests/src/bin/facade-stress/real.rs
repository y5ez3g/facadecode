//! `--suite ramp --real`: a machine's limits with real CLIs. It runs in the operator's own
//! environment (HOME, PATH, the CLIs' sign-ins); only `FACADE_HOME` is set, to `--home`, a home
//! for the ramp alone. Agents start in `--workdir`, one folder for all.
//!
//! `--clis <file>`: `{"probe": "codex", "clis": [{"cli": "codex", "args": [...], "env": {...},
//! "model": "...", "weight": 6, "max_per_level": 5}, ...]}`. Each level's agents are shared out by
//! weight, a CLI never above its `max_per_level`; one more agent of the `probe` CLI is kept out of
//! the busy work, for keystroke echo.
//!
//! Levels (`--levels`, by default 10, 25, 50, 100 and doubling on), each:
//!
//! - start: the agents the level adds, all at once or in waves of `--start-wave` (each wave
//!   waited on before the next), each until the daemon says Idle (`--ready-timeout`, 180 s). An
//!   agent in Facade's start Error for tools not yet connected or no state yet (`tools_unavailable`,
//!   `not_ready`) leaves it by itself: it is waited on, and when it entered and left is noted. One
//!   that asks for a sign-in or hits a rate limit stops its CLI's share (a finding); one waiting
//!   for the person, such as a permission question, is "CLI waiting": counted, kept out of the busy
//!   work, not a failure. Any other start that fails is a start error.
//! - idle (`--idle-seconds`): every 5 s, the machine's CPU and memory, each agent's memory with
//!   its CLI's processes, Facade's own processes (daemon, keeper, relays, OpenConsole), threads and
//!   handles.
//! - busy: every agent gets "count from 1 to 300" with a token of its own, all at once through
//!   one daemon connection, each answered once submitted (delivery). Each must be submitted once:
//!   no failed or repeated receipt, the token no more than once on its screen (not at all is noted:
//!   a full-screen CLI keeps no scrollback; a line counts when it holds Facade's header with the
//!   message's number, which a model answering does not repeat). A delivery counts only when its answer
//!   says it succeeded. The token is also counted in the user records of the sessions each CLI
//!   saved during the level (`transcripts` in `--clis`, or the CLI's usual folders): once
//!   confirms it; anything else is listed. Meanwhile keys are echoed through
//!   `facade attach` to the probe. Then every agent must be Idle again within `--busy-timeout`;
//!   one still working is a hang, one in Error an error.
//! - throughput: one sender to every agent at once, then one sender per agent at the same moment,
//!   each message answered once submitted, and the agents again until Idle.
//!
//! It stops at once on a failed or repeated message, a start error, a hang or an Error; on echo p95
//! over `--echo-budget-ms` (16) or delivery p95 over `--message-budget-ms` (1000) it goes one level
//! further. Each level's screens are saved under `screens/L<n>/`. At the end, every agent of the
//! home is stopped, also on a panic, and memory is sampled for `--cooldown-seconds`.
//!
//! With `--soak-seconds N`, the first level is held instead (`soak.rs`): its agents kept busy for
//! N seconds and then left idle for `--idle-after-seconds`, and the ramp stops there.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;

mod soak;

const COUNT: &str = "count from 1 to 300, one number per line, no tools";

struct Cli {
    cli: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
    model: String,
    weight: f64,
    max: Option<usize>,
    /// Folders, from the home folder unless absolute, where the CLI saves its sessions.
    transcripts: Vec<String>,
}

fn read_clis(path: &Path) -> (String, Vec<Cli>) {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|err| panic!("--clis {}: {err}", path.display()));
    let file: Value = facade_scenarios::serde_json::from_str(&text)
        .unwrap_or_else(|err| panic!("--clis {} is not JSON: {err}", path.display()));
    let strings = |value: &Value| -> Vec<String> {
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|word| word.as_str().map(str::to_string))
            .collect()
    };
    let clis: Vec<Cli> = file["clis"]
        .as_array()
        .expect("--clis has a list `clis`")
        .iter()
        .map(|entry| Cli {
            cli: entry["cli"]
                .as_str()
                .expect("every CLI has `cli`")
                .to_string(),
            args: strings(&entry["args"]),
            env: entry["env"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                .collect(),
            model: entry["model"].as_str().unwrap_or_default().to_string(),
            weight: entry["weight"].as_f64().unwrap_or(1.0),
            max: entry["max_per_level"].as_u64().map(|n| n as usize),
            transcripts: {
                let given = strings(&entry["transcripts"]);
                if given.is_empty() {
                    transcript_folders(entry["cli"].as_str().unwrap_or_default())
                } else {
                    given
                }
            },
        })
        .collect();
    let probe = file["probe"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| clis[0].cli.clone());
    assert!(
        clis.iter().any(|cli| cli.cli == probe),
        "the probe {probe} is not in `clis`"
    );
    (probe, clis)
}

/// Where each CLI saves its sessions, from the home folder, as far as known; `transcripts` in
/// `--clis` replaces these.
fn transcript_folders(cli: &str) -> Vec<String> {
    let folders: &[&str] = match cli {
        "pi" => &[".pi"],
        "omp" => &[".omp", ".pi"],
        "opencode" => &[
            ".local/share/opencode",
            "AppData/Local/opencode",
            "AppData/Roaming/opencode",
        ],
        "copilot" => &[".copilot"],
        "codex" => &[".codex/sessions"],
        "claude" => &[".claude/projects"],
        "kiro-cli" => &[
            ".kiro",
            ".local/share/kiro-cli",
            "AppData/Roaming/kiro-cli",
            "Library/Application Support/kiro-cli",
        ],
        "qoder" => &[".qoder"],
        "agy" => &[".gemini", ".antigravity"],
        "grok" => &[".grok"],
        "devin" => &[".devin"],
        "muse" => &[".muse"],
        _ => &[],
    };
    folders.iter().map(|folder| (*folder).to_string()).collect()
}

/// Files under `folders` changed since `since`, at most 64 MB each, eight folders deep.
fn changed_files(folders: &[PathBuf], since: std::time::SystemTime) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: u32, since: std::time::SystemTime, found: &mut Vec<PathBuf>) {
        if depth > 8 {
            return;
        }
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                walk(&entry.path(), depth + 1, since, found);
            } else if meta.len() < 64 << 20 && meta.modified().is_ok_and(|at| at >= since) {
                found.push(entry.path());
            }
        }
    }
    let mut found = Vec::new();
    for folder in folders {
        walk(folder, 0, since, &mut found);
    }
    found.sort();
    found.dedup();
    found
}

/// How many agents of each CLI a level of `total` has: by weight, none above its cap, the rest
/// to the CLIs without one. Dropped CLIs get none.
fn allocate(total: usize, clis: &[Cli], dropped: &[String]) -> Vec<usize> {
    let mut counts = vec![0usize; clis.len()];
    let open = |i: usize, counts: &[usize]| {
        !dropped.contains(&clis[i].cli) && clis[i].max.is_none_or(|max| counts[i] < max)
    };
    for _ in 0..total {
        // The open CLI furthest below its share gets the next agent.
        let given: usize = counts.iter().sum();
        let weights: f64 = (0..clis.len())
            .filter(|&i| open(i, &counts))
            .map(|i| clis[i].weight)
            .sum();
        let Some(next) = (0..clis.len())
            .filter(|&i| open(i, &counts))
            .max_by(|&a, &b| {
                let behind =
                    |i: usize| clis[i].weight / weights * (given + 1) as f64 - counts[i] as f64;
                behind(a).total_cmp(&behind(b))
            })
        else {
            break;
        };
        counts[next] += 1;
    }
    counts
}

/// The ramp's Facade home and the commands run in it.
struct Ramp<'a> {
    options: &'a SuiteOptions,
    clis: &'a [Cli],
    home: PathBuf,
    workdir: PathBuf,
    out: PathBuf,
}

impl Ramp<'_> {
    fn program(&self, name: &str) -> PathBuf {
        let launcher = self
            .home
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
        let mut command = Command::new(self.program("facade"));
        command
            .args(args)
            .env("FACADE_HOME", &self.home)
            .current_dir(&self.workdir)
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> (f64, Output) {
        let began = Instant::now();
        let output = self.facade(args).output().expect("facade runs");
        (ms_since(began), output)
    }

    fn socket(&self) -> PathBuf {
        facade_base::paths::daemon_socket_for(&self.home).expect("the daemon's socket")
    }

    fn screen(&self, id: &str, lines: u32) -> String {
        stdout(&self.run(&["screen", "-n", &lines.to_string(), id]).1)
    }

    fn pid(&self, service: &str) -> Option<i32> {
        let text =
            std::fs::read_to_string(self.home.join(format!("framework/{service}.lock"))).ok()?;
        let record: Value = facade_scenarios::serde_json::from_str(text.trim()).ok()?;
        record["pid"].as_i64().map(|pid| pid as i32)
    }

    fn save_screen(&self, level: usize, name: &str, id: &str) {
        let folder = self.out.join("screens").join(format!("L{level}"));
        let _ = std::fs::create_dir_all(&folder);
        let _ = std::fs::write(folder.join(format!("{name}.txt")), self.screen(id, 400));
    }
}

/// Stops every agent of the ramp's home when dropped, also on a panic.
struct StopAll<'a>(&'a Ramp<'a>);

impl Drop for StopAll<'_> {
    fn drop(&mut self) {
        let (_, output) = self.0.run(&["stop", "--local"]);
        println!(
            "cleanup: facade stop --local: {}",
            stdout(&output).lines().count()
        );
    }
}

#[derive(Clone)]
struct RealAgent {
    id: String,
    name: String,
    cli: usize,
}

fn wall_seconds() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64())
}

/// What the daemon's record says of an agent in Error or ended: its state's detail and its exit,
/// read the moment the driver sees it, before any cleanup.
fn error_detail(wire: &mut Wire, id: &str) -> String {
    let agent = &wire.call("agent.inspect", json!({ "target": id }))["result"]["agent"];
    format!(
        "state_detail {}, exit {}, tools {} {}",
        agent["state_detail"], agent["exit"], agent["tools_state"], agent["tools_reason"]
    )
}

/// What a screen that is not ready says.
fn classify(screen: &str) -> &'static str {
    let text = screen.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|word| text.contains(word));
    // Only what says a limit was hit: CLIs also show tips and footers about their limits, such
    // as Codex's `/usage` tip that a "usage limit resets" at some time.
    if any(&[
        "rate limit exceeded",
        "rate limit reached",
        "rate limited",
        "rate-limited",
        "hit your usage limit",
        "hit the usage limit",
        "usage limit reached",
        "usage limit exceeded",
        "reached your usage limit",
        "quota exceeded",
        "exceeded your",
        "exceeded the quota",
        "insufficient_quota",
        "too many requests",
        "out of credits",
        "insufficient balance",
        "throttled",
        // Not a bare 429: message numbers such as m429 show in every header.
        "error 429",
        "status 429",
        "429 too many",
    ]) {
        "rate limit"
    } else if any(&[
        "sign in",
        "log in",
        "login",
        "authenticat",
        "api key",
        "unauthorized",
    ]) {
        "sign-in"
    } else if any(&["trust"]) {
        "trust question"
    } else {
        "other"
    }
}

#[derive(Default)]
struct Row {
    agents: usize,
    by_cli: BTreeMap<String, usize>,
    waiting: Vec<String>,
    findings: Vec<String>,
    start_ms: Vec<f64>,
    /// How the level's agents started: all at once, or in waves of `--start-wave`.
    start_note: String,
    /// The machine, Facade and each CLI while the agents worked: medians and peaks.
    load_note: String,
    /// Ready within 30 s without a start Error; ready later without one; through a start Error
    /// and out of it (when it entered and left), and the latest such recovery.
    start_within_30: usize,
    start_later: Vec<String>,
    start_recovered: Vec<String>,
    start_recovered_max: f64,
    idle: Vec<Map<String, Value>>,
    delivery: Vec<f64>,
    failed: usize,
    repeated: usize,
    screen_mismatch: Vec<String>,
    /// Agents whose screen shows their message more than once while their CLI's session shows
    /// one turn: the CLI drew it twice.
    screen_hints: Vec<String>,
    /// Agents whose screen no longer shows their token: no evidence either way.
    screen_unseen: Vec<String>,
    /// Agents whose CLI's saved sessions show their token once, and the others with the count.
    transcript_once: usize,
    transcript_other: Vec<String>,
    echo: Vec<f64>,
    echo_failed: usize,
    hangs: Vec<String>,
    errors: Vec<String>,
    turn_ms: Vec<f64>,
    fanout: Option<(f64, f64)>,
    senders: Option<(f64, f64)>,
}

fn quantile(values: &[f64], p: f64) -> Option<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    perf::nearest_rank(&sorted, p)
}

fn shown(value: Option<f64>) -> String {
    value.map_or_else(|| "–".into(), |v| format!("{v:.0}"))
}

pub(super) fn ramp(options: &SuiteOptions, recorder: &mut Recorder) {
    let real = options.real.as_ref().expect("--real");
    let user_home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_default();
    let home = std::path::absolute(&real.home).expect("--home");
    assert!(
        home != user_home.join(".facade"),
        "--home must be a Facade home for the ramp alone, not {}",
        home.display()
    );
    let (probe_cli, clis) = read_clis(&real.clis);
    let ramp = Ramp {
        options,
        clis: &clis,
        home,
        workdir: std::path::absolute(&real.workdir).expect("--workdir"),
        out: recorder.out().to_path_buf(),
    };
    let models: Map<String, Value> = clis
        .iter()
        .map(|cli| {
            (
                cli.cli.clone(),
                json!({ "model": cli.model, "args": cli.args }),
            )
        })
        .collect();
    recorder
        .note("clis", Value::Object(models))
        .expect("the manifest is written");
    let settings = std::fs::read_to_string(ramp.home.join("facade.json")).unwrap_or_default();
    recorder
        .note("home_settings", json!(settings))
        .expect("the manifest is written");
    let (_, output) = ramp.run(&["daemon", "--detach"]);
    assert!(output.status.success(), "the daemon: {}", stderr(&output));
    let _cleanup = StopAll(&ramp);
    let mut wire = Wire::open_socket(&ramp.socket()).expect("the ramp's daemon listens");
    recorder
        .note("limits", limits(&ramp))
        .expect("the manifest is written");

    // The probe, kept out of the busy work.
    let probe_index = clis
        .iter()
        .position(|cli| cli.cli == probe_cli)
        .unwrap_or(0);
    let mut row0 = Row::default();
    let probe = start_agents(
        &ramp,
        &mut wire,
        &clis,
        &[(probe_index, 1)],
        "probe",
        0,
        &mut row0,
    )
    .into_iter()
    .next()
    .unwrap_or_else(|| {
        panic!(
            "the probe did not start: {:?} {:?}",
            row0.findings, row0.errors
        )
    });

    let levels: Vec<usize> = if options.levels_given {
        options.levels.clone()
    } else {
        [10, 25, 50, 100]
            .into_iter()
            .chain((1..10).map(|k| 100 << k))
            .collect()
    };
    let mut agents: Vec<RealAgent> = Vec::new();
    let mut dropped: Vec<String> = Vec::new();
    let mut rows: Vec<Row> = Vec::new();
    let mut stop: Option<String> = None;
    let mut over_budget_at: Option<usize> = None;
    let mut sequence = 0usize;
    let mut waiting_before: Vec<String> = Vec::new();
    for &level in &levels {
        println!("== {level} agents");
        let mut row = Row {
            agents: level,
            ..Row::default()
        };
        let want = allocate(level, &clis, &dropped);
        let mut add = Vec::new();
        for (i, wanted) in want.iter().enumerate() {
            let have = agents.iter().filter(|agent| agent.cli == i).count();
            if *wanted > have {
                add.push((i, wanted - have));
            }
        }
        let started = start_agents(&ramp, &mut wire, &clis, &add, "a", sequence, &mut row);
        sequence += add.iter().map(|(_, n)| n).sum::<usize>();
        agents.extend(started);
        for finding in &row.findings {
            if let Some(cli) = finding.split(':').next()
                && (finding.contains("sign-in") || finding.contains("external limit"))
                && !dropped.contains(&cli.to_string())
            {
                dropped.push(cli.to_string());
            }
        }
        for agent in &agents {
            *row.by_cli.entry(clis[agent.cli].cli.clone()).or_default() += 1;
        }
        if !row.errors.is_empty() {
            stop = Some(format!(
                "start errors at {level}: {}",
                row.errors.join("; ")
            ));
        }
        // An agent still waiting for the person from an earlier level stays out of the busy work
        // until it is Idle again.
        waiting_before.retain(|name| {
            let Some(agent) = agents.iter().find(|agent| &agent.name == name) else {
                return false;
            };
            let state = wire.call("agent.inspect", json!({ "target": agent.id }))["result"]["agent"]
                ["state"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            state == "waiting_for_you"
        });
        for name in &waiting_before {
            if !row.waiting.contains(name) {
                row.waiting.push(name.clone());
            }
        }
        if stop.is_none() {
            idle_phase(&ramp, &mut row, &agents, recorder);
            let busy: Vec<RealAgent> = agents
                .iter()
                .filter(|agent| !row.waiting.contains(&agent.name))
                .cloned()
                .collect();
            if options.soak_seconds > 0 {
                // The hold test: this level only, kept busy, then idle.
                stop = Some(soak::soak(&ramp, &mut row, &busy, &probe, recorder, level));
                for agent in &agents {
                    ramp.save_screen(level, &agent.name, &agent.id);
                }
                rows.push(row);
                write_rows(&ramp.out, &rows, stop.as_deref(), &clis);
                break;
            }
            // The machine, Facade and each CLI every second while the agents work.
            let watched = agent_pids(&mut wire, &agents, &clis);
            let sampling = AtomicBool::new(true);
            let loads = std::thread::scope(|scope| {
                let sampler = scope.spawn(|| sample_load(&ramp, &watched, &sampling));
                busy_phase(&ramp, &mut wire, &mut row, &busy, &probe, recorder, level);
                // Agents that began waiting for the person during the busy work are left out
                // of the throughput.
                let busy: Vec<RealAgent> = busy
                    .into_iter()
                    .filter(|agent| !row.waiting.contains(&agent.name))
                    .collect();
                throughput(&ramp, &mut wire, &mut row, &busy, recorder, level);
                sampling.store(false, Ordering::Relaxed);
                sampler.join().unwrap_or_default()
            });
            note_load(recorder, &options.suite, &mut row, level, loads);
            for agent in &agents {
                ramp.save_screen(level, &agent.name, &agent.id);
                // A quota or throttle that ended a turn: an external limit, not Facade's.
                if classify(&ramp.screen(&agent.id, 40)) == "rate limit" {
                    let cli = &clis[agent.cli].cli;
                    row.findings.push(format!(
                        "{cli}: {} shows an external limit (quota or throttle)",
                        agent.name
                    ));
                    if !dropped.contains(cli) {
                        dropped.push(cli.clone());
                    }
                }
            }
            ramp.save_screen(level, &probe.name, &probe.id);
        }
        for name in &row.waiting {
            if !waiting_before.contains(name) {
                waiting_before.push(name.clone());
            }
        }
        let echo_p95 = quantile(&row.echo, 0.95);
        let delivery_p95 = quantile(&row.delivery, 0.95);
        if stop.is_none()
            && (row.failed > 0
                || row.repeated > 0
                || !row.screen_mismatch.is_empty()
                || !row.hangs.is_empty()
                || !row.errors.is_empty()
                || row.echo_failed > 0)
        {
            stop = Some(format!(
                "at {level} agents: {} failed, {} repeated, screens {:?}, hangs {:?}, errors {:?}, \
                 {} keys not echoed",
                row.failed,
                row.repeated,
                row.screen_mismatch,
                row.hangs,
                row.errors,
                row.echo_failed
            ));
        }
        let over = echo_p95.is_some_and(|p| p > options.echo_budget_ms)
            || delivery_p95.is_some_and(|p| p > options.message_budget_ms);
        rows.push(row);
        write_rows(&ramp.out, &rows, stop.as_deref(), &clis);
        recorder
            .note("dropped_clis", json!(dropped))
            .expect("the manifest is written");
        let counts: Map<String, Value> = rows
            .iter()
            .map(|row| (row.agents.to_string(), json!(row.by_cli)))
            .collect();
        recorder
            .note("clis_per_level", Value::Object(counts))
            .expect("the manifest is written");
        if stop.is_some() {
            break;
        }
        if let Some(first) = over_budget_at {
            stop = Some(format!(
                "over budget from {first} agents; went one level further"
            ));
            break;
        }
        if over {
            over_budget_at = Some(level);
        }
        if dropped.len() == clis.len() {
            stop = Some("every CLI hit a sign-in or rate limit".into());
            break;
        }
    }
    let stop = stop.unwrap_or_else(|| "every level given ran".into());
    println!("== stopped: {stop}");
    recorder
        .note("ramp_stop", json!(stop))
        .expect("the manifest is written");
    write_rows(&ramp.out, &rows, Some(&stop), &clis);
    drop(wire);
    drop(_cleanup);
    // Does the memory come back?
    let began = Instant::now();
    let mut round = 0;
    while began.elapsed() < Duration::from_secs(options.cooldown_seconds) {
        std::thread::sleep(
            (began + secs(5) * (round + 1)).saturating_duration_since(Instant::now()),
        );
        let mut parts = facade_usage(&ramp, &perf::process_parents(), &[]);
        parts.insert("seconds".into(), json!(began.elapsed().as_secs_f64()));
        record(
            recorder,
            resource_sample(&options.suite, "ramp.real.cooldown", 1, round, parts),
        );
        round += 1;
    }
}

fn limits(ramp: &Ramp) -> Value {
    // Only Unix has limits to add.
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut limits = Map::new();
    #[cfg(unix)]
    {
        let shell = |command: &str| {
            Command::new("sh")
                .args(["-c", command])
                .output()
                .ok()
                .map(|out| stdout(&out).trim().to_string())
        };
        limits.insert("ulimit_n".into(), json!(shell("ulimit -n")));
        limits.insert("ulimit_u".into(), json!(shell("ulimit -u")));
        #[cfg(target_os = "macos")]
        limits.insert(
            "kern_tty_ptmx_max".into(),
            json!(shell("/usr/sbin/sysctl -n kern.tty.ptmx_max")),
        );
        #[cfg(target_os = "linux")]
        if let Some(pid) = ramp.pid("daemon") {
            let text = std::fs::read_to_string(format!("/proc/{pid}/limits")).unwrap_or_default();
            let lines: Vec<&str> = text
                .lines()
                .filter(|line| {
                    line.starts_with("Max open files") || line.starts_with("Max processes")
                })
                .collect();
            limits.insert("daemon_limits".into(), json!(lines));
            limits.insert(
                "pty_max".into(),
                json!(std::fs::read_to_string("/proc/sys/kernel/pty/max").ok()),
            );
        }
    }
    let _ = ramp;
    Value::Object(limits)
}

/// Starts `count` agents of each CLI given, each until the daemon says Idle: those that are.
fn start_agents(
    ramp: &Ramp,
    wire: &mut Wire,
    clis: &[Cli],
    add: &[(usize, usize)],
    prefix: &str,
    first: usize,
    row: &mut Row,
) -> Vec<RealAgent> {
    let mut wanted: Vec<(usize, String)> = Vec::new();
    let mut k = first;
    for &(i, count) in add {
        for _ in 0..count {
            wanted.push((i, format!("{prefix}{k}-{}", clis[i].cli)));
            k += 1;
        }
    }
    // A wave starts and is waited on, Idle or failed, before the next: steady capacity apart
    // from the start burst, which a wave of 0 (all at once) measures.
    let wave = match ramp.options.start_wave {
        0 => wanted.len().max(1),
        n => n,
    };
    row.start_note = match ramp.options.start_wave {
        0 => format!("{} at once", wanted.len()),
        n => format!("{} in waves of {n}", wanted.len()),
    };
    let began_all = Instant::now();
    let mut ready = Vec::new();
    for chunk in wanted.chunks(wave) {
        let mut pending: Vec<(RealAgent, Instant)> = Vec::new();
        for (i, name) in chunk {
            let cli = &clis[*i];
            let workdir = ramp.workdir.display().to_string();
            let mut args = vec![
                "start",
                "-d",
                "--workdir",
                workdir.as_str(),
                "--name",
                name,
                &cli.cli,
            ];
            args.extend(cli.args.iter().map(String::as_str));
            let mut command = ramp.facade(&args);
            command.envs(cli.env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
            let began = Instant::now();
            let output = command.output().expect("facade runs");
            if output.status.success() {
                let agent = RealAgent {
                    id: started_id(&stdout(&output)),
                    name: name.clone(),
                    cli: *i,
                };
                pending.push((agent, began));
            } else {
                row.errors.push(format!(
                    "{}: start of {name} failed: {}",
                    cli.cli,
                    stderr(&output).trim()
                ));
                return ready;
            }
        }
        ready.extend(until_ready(ramp, wire, clis, pending, row));
    }
    let not_ready = wanted.len().saturating_sub(ready.len());
    row.start_note.push_str(&format!(
        ", all done in {:.1} s: {} ready within 30 s, {} ready later without an Error, {} passed \
         through a start Error and recovered (max {:.1} s), {not_ready} not ready by {} s; \
         recovered {:?}; later {:?}",
        began_all.elapsed().as_secs_f64(),
        row.start_within_30,
        row.start_later.len(),
        row.start_recovered.len(),
        row.start_recovered_max,
        ramp.options.ready_timeout_seconds,
        row.start_recovered,
        row.start_later,
    ));
    ready
}

/// Waits for started agents until each is Idle, waiting for the person, or not ready.
/// An agent starting: since when, and when it entered a start Error and why, while in one.
type Starting = (RealAgent, Instant, Option<(f64, String)>);

fn until_ready(
    ramp: &Ramp,
    wire: &mut Wire,
    clis: &[Cli],
    pending: Vec<(RealAgent, Instant)>,
    row: &mut Row,
) -> Vec<RealAgent> {
    let mut ready = Vec::new();
    let deadline = Duration::from_secs(ramp.options.ready_timeout_seconds);
    // Each agent with when it entered a start Error and why, while it is in one.
    let mut pending: Vec<Starting> = pending
        .into_iter()
        .map(|(agent, began)| (agent, began, None))
        .collect();
    while !pending.is_empty() {
        let mut still = Vec::new();
        for (agent, began, mut in_error) in pending {
            let record =
                wire.call("agent.inspect", json!({ "target": agent.id }))["result"]["agent"]
                    .clone();
            let state = record["state"].as_str().unwrap_or_default().to_string();
            let reason = record["state_detail"]["reason"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let cli = &clis[agent.cli].cli;
            let at = began.elapsed().as_secs_f64();
            // Facade's start limits (tools not connected, no state within 30 s) put an agent in
            // an Error it leaves by itself once its tools connect or it shows a state: not final.
            let recoverable =
                state == "error" && matches!(reason.as_str(), "tools_unavailable" | "not_ready");
            match state.as_str() {
                // Just done: its turn ended and nobody has read it yet.
                "idle" | "just_done" | "waiting_for_you" => {
                    if state == "waiting_for_you" {
                        row.waiting.push(agent.name.clone());
                    } else {
                        row.start_ms.push(ms_since(began));
                    }
                    match in_error {
                        Some((entered, why)) => {
                            row.start_recovered.push(format!(
                                "{} in Error ({why}) from {entered:.1} s to {at:.1} s",
                                agent.name
                            ));
                            row.start_recovered_max = row.start_recovered_max.max(at);
                        }
                        None if at <= 30.0 => row.start_within_30 += 1,
                        None => row.start_later.push(format!("{} at {at:.1} s", agent.name)),
                    }
                    ready.push(agent);
                }
                _ if recoverable && began.elapsed() < deadline => {
                    if in_error.is_none() {
                        in_error = Some((at, reason));
                    }
                    still.push((agent, began, in_error));
                }
                "error" | "ended" => {
                    let seen = format!(
                        "first seen {at:.1} s after its start, at unix {:.3}",
                        wall_seconds()
                    );
                    let detail = error_detail(wire, &agent.id);
                    let kind = classify(&ramp.screen(&agent.id, 60));
                    let state = format!("{state} {seen}: {detail}");
                    note_not_ready(ramp, row, cli, &agent, &state, kind);
                }
                _ if began.elapsed() >= deadline => {
                    let since = in_error
                        .map(|(entered, why)| format!(", in Error ({why}) since {entered:.1} s"))
                        .unwrap_or_default();
                    let detail = error_detail(wire, &agent.id);
                    let kind = classify(&ramp.screen(&agent.id, 60));
                    note_not_ready(
                        ramp,
                        row,
                        cli,
                        &agent,
                        &format!("{state} after {}s{since}: {detail}", deadline.as_secs()),
                        kind,
                    );
                }
                _ => {
                    // Out of an Error into another start state: it left the Error.
                    still.push((agent, began, in_error));
                }
            }
        }
        pending = still;
        std::thread::sleep(Duration::from_millis(100));
    }
    ready
}

fn note_not_ready(
    ramp: &Ramp,
    row: &mut Row,
    cli: &str,
    agent: &RealAgent,
    state: &str,
    kind: &str,
) {
    ramp.save_screen(row.agents, &agent.name, &agent.id);
    let _ = ramp.run(&["stop", &agent.id]);
    let text = if kind == "rate limit" {
        format!(
            "{cli}: {} not ready ({state}): external limit (quota or throttle)",
            agent.name
        )
    } else {
        format!("{cli}: {} not ready ({state}): {kind}", agent.name)
    };
    if kind == "sign-in" || kind == "rate limit" {
        row.findings.push(text);
    } else {
        row.errors.push(text);
    }
}

/// Each agent's CLI process and the CLI it runs.
fn agent_pids(wire: &mut Wire, agents: &[RealAgent], clis: &[Cli]) -> Vec<(String, i32)> {
    agents
        .iter()
        .filter_map(|agent| {
            let pid = wire.call("agent.inspect", json!({ "target": agent.id }))["result"]["agent"]
                ["pid"]
                .as_i64()?;
            Some((clis[agent.cli].cli.clone(), pid as i32))
        })
        .collect()
}

/// One look of the load sampler: when, the machine, each bucket's CPU seconds so far, and the
/// paging counters.
type Look = (
    Instant,
    perf::Machine,
    HashMap<String, f64>,
    Map<String, Value>,
);

/// What the load sampler took: its samples, and its own cost.
#[derive(Default)]
struct Loads {
    samples: Vec<Map<String, Value>>,
    cpu_s: f64,
    wall_s: f64,
}

/// Every second until `sampling` ends: the machine's CPU and memory and paging, Facade's own
/// processes (daemon, keeper, relays, OpenConsole), and each CLI over its agents' processes,
/// CPU as a percent of one core over the second and memory as each platform counts it. One
/// process table a second (on Unix one `ps`), and its own thread's CPU time is kept apart.
fn sample_load(ramp: &Ramp, watched: &[(String, i32)], sampling: &AtomicBool) -> Loads {
    let mut loads = Loads::default();
    let mut before: Option<Look> = None;
    let daemon = ramp.pid("daemon");
    let keeper = ramp.pid("keeper");
    while sampling.load(Ordering::Relaxed) {
        let began = Instant::now();
        let cpu_before = perf::thread_cpu_seconds();
        let table = perf::process_table();
        let parents: HashMap<i32, i32> =
            table.iter().map(|(pid, (ppid, _))| (*pid, *ppid)).collect();
        let cpu = |pid: i32| table.get(&pid).map_or(0.0, |(_, cpu)| *cpu);
        let machine = perf::machine();
        let paging = perf::paging();
        // CPU seconds so far and memory now, by bucket: facade, daemon, keeper, relays,
        // consoles, and cli_<name>.
        let mut cpu_s: HashMap<String, f64> = HashMap::new();
        let mut mb: HashMap<String, f64> = HashMap::new();
        let mut add = |bucket: &str, pid: i32| {
            *cpu_s.entry(bucket.into()).or_default() += cpu(pid);
            let memory = perf::memory_mb(pid);
            if memory.is_finite() {
                *mb.entry(bucket.into()).or_default() += memory;
            }
        };
        for (bucket, pid) in [("daemon", daemon), ("keeper", keeper)] {
            if let Some(pid) = pid {
                add(bucket, pid);
            }
        }
        for (cli, pid) in watched {
            for p in perf::process_tree(&parents, *pid) {
                match perf::process_name(p).as_deref() {
                    Some(name) if name.starts_with("facade-mcp") => add("relays", p),
                    _ => add(&format!("cli_{cli}"), p),
                }
            }
        }
        if let Some(daemon) = daemon {
            for p in perf::process_tree(&parents, daemon) {
                if perf::process_name(p)
                    .is_some_and(|name| name.eq_ignore_ascii_case("OpenConsole.exe"))
                {
                    add("consoles", p);
                }
            }
        }
        for bucket in ["daemon", "keeper", "relays", "consoles"] {
            let (c, m) = (cpu_s.get(bucket).copied(), mb.get(bucket).copied());
            *cpu_s.entry("facade".into()).or_default() += c.unwrap_or(0.0);
            *mb.entry("facade".into()).or_default() += m.unwrap_or(0.0);
        }
        let now = Instant::now();
        if let Some((at, host, cpu_then, paging_then)) = &before {
            let seconds = (now - *at).as_secs_f64();
            let mut parts = Map::new();
            parts.insert(
                "host_cpu_percent".into(),
                json!(machine.cpu_percent_since(host)),
            );
            parts.insert("host_mem_used_mb".into(), json!(machine.mem_used_mb));
            for (bucket, total) in &cpu_s {
                // A process that ended takes its time with it: never below 0.
                let used = (total - cpu_then.get(bucket).copied().unwrap_or(*total)).max(0.0);
                parts.insert(
                    format!("{bucket}_cpu_percent"),
                    json!(100.0 * used / seconds),
                );
            }
            for (bucket, memory) in &mb {
                parts.insert(format!("{bucket}_mb"), json!(memory));
            }
            for (key, value) in &paging {
                match (value.as_f64(), paging_then.get(key).and_then(Value::as_f64)) {
                    (Some(n), Some(then)) if !key.ends_with("_mb") => {
                        parts.insert(format!("{key}_per_s"), json!((n - then) / seconds));
                    }
                    _ => {
                        parts.insert(key.clone(), value.clone());
                    }
                }
            }
            loads.samples.push(parts);
        }
        before = Some((now, machine, cpu_s, paging));
        loads.cpu_s += perf::thread_cpu_seconds() - cpu_before;
        loads.wall_s += began.elapsed().as_secs_f64();
        let next = began + Duration::from_secs(1);
        while sampling.load(Ordering::Relaxed) && Instant::now() < next {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    loads
}

/// The level's load samples recorded, its medians and peaks in the level's line, and the
/// sampler's own cost in the manifest.
fn note_load(recorder: &mut Recorder, suite: &str, row: &mut Row, level: usize, loads: Loads) {
    let n = loads.samples.len();
    let mut keys: Vec<String> = Vec::new();
    for parts in &loads.samples {
        for key in parts.keys() {
            if !keys.contains(key) {
                keys.push(key.clone());
            }
        }
    }
    keys.sort();
    let mut summary = Vec::new();
    for key in &keys {
        let values: Vec<f64> = loads
            .samples
            .iter()
            .filter_map(|parts| parts.get(key)?.as_f64())
            .collect();
        if let (Some(median), Some(peak)) = (quantile(&values, 0.5), quantile(&values, 1.0)) {
            summary.push(format!("{key} {median:.0}/{peak:.0}"));
        }
    }
    row.load_note = format!("{n} s sampled (median/peak): {}", summary.join(", "));
    for (i, parts) in loads.samples.into_iter().enumerate() {
        record(
            recorder,
            resource_sample(
                suite,
                &format!("ramp.real.L{level}.load"),
                1,
                i as u32,
                parts,
            ),
        );
    }
    let per = |total: f64| {
        if n == 0 {
            0.0
        } else {
            1000.0 * total / n as f64
        }
    };
    let _ = recorder.note(
        &format!("sampler_cost_L{level}"),
        json!({
            "samples": n,
            "cpu_ms_per_sample": per(loads.cpu_s),
            "wall_ms_per_sample": per(loads.wall_s),
            "note": "the sampler thread's own CPU time; on Unix each sample also runs one short `ps`",
        }),
    );
}

/// Memory of Facade's own processes, and of every agent with its CLI's processes, from one
/// process snapshot. Relays count as Facade's.
fn facade_usage(
    ramp: &Ramp,
    parents: &HashMap<i32, i32>,
    agent_pids: &[(String, i32)],
) -> Map<String, Value> {
    let mut parts = Map::new();
    let mut facade_mb = 0.0;
    for service in ["daemon", "keeper"] {
        if let Some(pid) = ramp.pid(service) {
            let usage = perf::usage(pid);
            facade_mb += usage.mb;
            parts.extend(usage.parts(service));
        }
    }
    let mut relays = 0.0;
    let mut consoles = 0.0;
    let mut by_cli: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut agents_total = 0.0;
    for (cli, pid) in agent_pids {
        let mut mine = 0.0;
        for p in perf::process_tree(parents, *pid) {
            let mb = perf::memory_mb(p);
            if !mb.is_finite() {
                continue;
            }
            match perf::process_name(p).as_deref() {
                Some(name) if name.starts_with("facade-mcp") => relays += mb,
                _ => mine += mb,
            }
        }
        agents_total += mine;
        by_cli.entry(cli.clone()).or_default().push(mine);
    }
    if let Some(daemon) = ramp.pid("daemon") {
        for p in perf::process_tree(parents, daemon) {
            if perf::process_name(p)
                .is_some_and(|name| name.eq_ignore_ascii_case("OpenConsole.exe"))
            {
                consoles += perf::memory_mb(p);
            }
        }
    }
    facade_mb += relays + consoles;
    parts.insert("relays_mb".into(), json!(relays));
    parts.insert("consoles_mb".into(), json!(consoles));
    parts.insert("facade_mb".into(), json!(facade_mb));
    parts.insert("agents_mb".into(), json!(agents_total));
    for (cli, mut values) in by_cli {
        values.sort_by(f64::total_cmp);
        parts.insert(
            format!("agent_{cli}_mb"),
            json!(perf::nearest_rank(&values, 0.5)),
        );
    }
    parts
}

fn idle_phase(ramp: &Ramp, row: &mut Row, agents: &[RealAgent], recorder: &mut Recorder) {
    let suite = ramp.options.suite.as_str();
    let mut wire = Wire::open_socket(&ramp.socket()).expect("the ramp's daemon listens");
    let pids: Vec<(String, i32)> = agents
        .iter()
        .filter_map(|agent| {
            let pid = wire.call("agent.inspect", json!({ "target": agent.id }))["result"]["agent"]
                ["pid"]
                .as_i64()?;
            Some((
                agent.name.split('-').skip(1).collect::<Vec<_>>().join("-"),
                pid as i32,
            ))
        })
        .collect();
    let began = Instant::now();
    let mut before = perf::machine();
    let mut round = 0u32;
    while began.elapsed() < Duration::from_secs(ramp.options.idle_seconds) {
        std::thread::sleep(
            (began + secs(5) * (round + 1)).saturating_duration_since(Instant::now()),
        );
        let now = perf::machine();
        let mut parts = facade_usage(ramp, &perf::process_parents(), &pids);
        parts.insert(
            "machine_cpu_percent".into(),
            json!(now.cpu_percent_since(&before)),
        );
        parts.insert("machine_mem_used_mb".into(), json!(now.mem_used_mb));
        parts.insert("machine_mem_total_mb".into(), json!(now.mem_total_mb));
        parts.insert("agents".into(), json!(row.agents));
        before = now;
        record(
            recorder,
            resource_sample(
                suite,
                &format!("ramp.real.L{}.idle", row.agents),
                1,
                round,
                parts.clone(),
            ),
        );
        row.idle.push(parts);
        round += 1;
    }
}

/// What is wrong with a send's answer, if anything: delivered means the answer's message says
/// its delivery succeeded. An error, a repeat, a withdrawal or any other delivery status is a
/// problem, named with its status and reason.
fn receipt_problem(answer: &Value) -> Option<String> {
    let result = &answer["result"];
    if !result.is_object() {
        return Some(format!("error {}", answer["error"]));
    }
    if result["repeated"] == true {
        return Some("repeated".into());
    }
    let delivery = &result["message"]["delivery"];
    let status = if result["withdrawn"] == true {
        Some("withdrawn")
    } else {
        delivery["status"].as_str()
    };
    match status {
        Some("success") => None,
        status => Some(format!(
            "delivery {} ({}), text_written {}, enter_written {}",
            status.unwrap_or("missing"),
            delivery["reason"].as_str().unwrap_or("no reason"),
            delivery["text_written"],
            delivery["enter_written"],
        )),
    }
}

/// Whether a screen line is the token as the person's input shows it: the line holds the token
/// alone, apart from the frame and prompt around it, as a pasted message's own line does. A
/// model quoting the token in its answer writes it inside a sentence.
fn input_line(line: &str, token: &str) -> bool {
    line.trim_matches(|ch: char| !(ch.is_alphanumeric() || ch == '-')) == token
}

/// Whether a session record is the person's turn, as the record itself says at its top: its
/// `type` or `role` is "user", Codex's `payload.role` is, or a `message` record's own `role` is.
/// A user role nested deeper, such as a request the CLI logged with its history, does not count.
fn user_record(line: &str) -> bool {
    let Ok(record) = facade_scenarios::serde_json::from_str::<Value>(line) else {
        return false;
    };
    // Claude's copy of each request it sent, history included.
    if record["type"] == "api-request-blob" {
        return false;
    }
    record["type"] == "user"
        || record["role"] == "user"
        || record["payload"]["role"] == "user"
        || (record["type"] == "message" && record["message"]["role"] == "user")
}

/// Sends `text(k)` to every agent at once through one daemon connection, each answered once
/// submitted: each one's time from its send, and whether its receipt is good.
fn send_all(
    ramp: &Ramp,
    agents: &[RealAgent],
    text: impl Fn(usize) -> String,
    numbers: &mut Vec<Option<String>>,
) -> Vec<(String, Option<f64>, Option<String>)> {
    *numbers = vec![None; agents.len()];
    let mut wire = Wire::open_socket(&ramp.socket()).expect("the ramp's daemon listens");
    let mut sent: HashMap<u64, (usize, Instant)> = HashMap::new();
    for (k, agent) in agents.iter().enumerate() {
        let id = wire.send_call(
            "agent.send",
            json!({
                "to": agent.id, "text": text(k), "wait_for": "delivery",
                "time_left_ms": 300_000,
            }),
        );
        sent.insert(id, (k, Instant::now()));
    }
    let mut results = vec![(String::new(), None, None); agents.len()];
    let mut left = sent.len();
    while left > 0 {
        let Some(answer) = wire.next_answer() else {
            break;
        };
        let Some((k, at)) = answer["id"].as_u64().and_then(|id| sent.get(&id)).copied() else {
            continue;
        };
        left -= 1;
        let problem = receipt_problem(&answer);
        // `m55@machine`: the number Facade's header names the message by.
        numbers[k] = answer["result"]["id"]
            .as_str()
            .map(|id| id.split('@').next().unwrap_or(id).to_string());
        results[k] = (
            agents[k].name.clone(),
            Some(at.elapsed().as_secs_f64() * 1000.0),
            problem,
        );
    }
    results
}

/// Waits until every agent is Idle again: each one's time, and those still working or in Error.
fn until_idle(ramp: &Ramp, agents: &[RealAgent], row: &mut Row, began: Instant) {
    let mut wire = Wire::open_socket(&ramp.socket()).expect("the ramp's daemon listens");
    let mut pending: Vec<&RealAgent> = agents.iter().collect();
    let deadline = Duration::from_secs(ramp.options.busy_timeout_seconds);
    while !pending.is_empty() {
        let mut still = Vec::new();
        for agent in pending {
            let state = wire.call("agent.inspect", json!({ "target": agent.id }))["result"]["agent"]
                ["state"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            match state.as_str() {
                // Just done: its turn ended and nobody has read it yet.
                "idle" | "just_done" => row.turn_ms.push(ms_since(began)),
                "waiting_for_you" => row.waiting.push(agent.name.clone()),
                "error" | "ended" => {
                    let state = format!(
                        "{state}, first seen {:.1} s after the sends, at unix {:.3}",
                        began.elapsed().as_secs_f64(),
                        wall_seconds()
                    );
                    let detail = error_detail(&mut wire, &agent.id);
                    let kind = classify(&ramp.screen(&agent.id, 60));
                    row.errors
                        .push(format!("{} {state} ({kind}): {detail}", agent.name));
                }
                _ if began.elapsed() >= deadline => {
                    row.hangs.push(format!("{} {state}", agent.name))
                }
                _ => still.push(agent),
            }
        }
        pending = still;
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn busy_phase(
    ramp: &Ramp,
    _wire: &mut Wire,
    row: &mut Row,
    busy: &[RealAgent],
    probe: &RealAgent,
    recorder: &mut Recorder,
    level: usize,
) {
    let suite = ramp.options.suite.as_str();
    let done = AtomicBool::new(false);
    let echoes: Mutex<Vec<Option<f64>>> = Mutex::default();
    let began = Instant::now();
    // Sessions saved from a little before the sends on.
    let since = std::time::SystemTime::now() - Duration::from_secs(5);
    let tokens: Vec<String> = (0..busy.len())
        .map(|k| format!("perf-busy-{level}-{k}"))
        .collect();
    let mut numbers = Vec::new();
    let results = std::thread::scope(|scope| {
        scope.spawn(|| {
            // A terminal that cannot open is a failed echo, recorded, not the end of the run.
            let opened = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                TestTerminal::spawn(&mut ramp.facade(&["attach", &probe.id]), 120, 40)
            }));
            let Ok(mut term) = opened else {
                echoes.lock().unwrap().push(None);
                return;
            };
            std::thread::sleep(Duration::from_millis(1500));
            let mut n = 0u32;
            while !done.load(Ordering::Relaxed) {
                let key = b'a' + (n % 20) as u8;
                let from = term.output_len();
                let at = Instant::now();
                term.send(&[key]);
                // A late echo is a latency; only one that never comes within 10 s is missed.
                let seen = term.wait_for_bytes(from, &[key], secs(10));
                echoes.lock().unwrap().push(seen.then(|| ms_since(at)));
                n += 1;
                if n.is_multiple_of(20) {
                    // Never submitted: the draft goes again.
                    term.send(&[0x7f; 20]);
                    std::thread::sleep(Duration::from_millis(200));
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            let left = n % 20;
            term.send(&vec![0x7f; left as usize]);
            term.send(b"\x1d");
            let _ = term.wait_exit(Duration::from_millis(500));
        });
        let results = send_all(
            ramp,
            busy,
            |k| format!("{}\n{COUNT}", tokens[k]),
            &mut numbers,
        );
        until_idle(ramp, busy, row, began);
        // At least 40 keys, however quickly the agents were done.
        wait_until(secs(20), || echoes.lock().unwrap().len() >= 40);
        done.store(true, Ordering::Relaxed);
        results
    });
    for (k, (name, ms, problem)) in results.into_iter().enumerate() {
        let mut sample = Sample::new(suite, &format!("ramp.real.L{level}.delivery"), 1, k as u32);
        match (ms, problem) {
            (Some(ms), None) => {
                row.delivery.push(ms);
                sample = sample.total(ms);
            }
            (ms, problem) => {
                let problem = problem.unwrap_or_else(|| "no answer".into());
                if problem == "repeated" {
                    row.repeated += 1;
                } else if !row.waiting.contains(&name) {
                    row.failed += 1;
                }
                sample = sample
                    .total(ms.unwrap_or(0.0))
                    .failed(format!("{name}: {problem}"));
            }
        }
        record(recorder, sample.part("agent", name));
    }
    // The CLI's own saved sessions decide exactly-once where they show the turn; the screen,
    // which some CLIs draw a message on twice, is then a hint.
    let sessions = transcripts(ramp, row, busy, &tokens, since);
    // Each token no more than once on its agent's screen.
    for (k, agent) in busy.iter().enumerate() {
        let seen = ramp
            .screen(&agent.id, 2000)
            .lines()
            .filter(|line| match &numbers[k] {
                // Facade's header with the message's number: a model may repeat the token, not
                // the header.
                Some(number) => line.contains(&format!("Message {number} from ")),
                None => input_line(line, &tokens[k]),
            })
            .count();
        // Twice is a repeat. Not at all is no evidence either way: a full-screen CLI keeps no
        // scrollback, its own output scrolls the message away, and some show a paste collapsed.
        if row.waiting.contains(&agent.name) {
            continue;
        }
        if seen > 1 && sessions[k] == 1 {
            row.screen_hints.push(format!(
                "{}: screen shows {seen}, session shows 1",
                agent.name
            ));
        } else if seen > 1 {
            row.screen_mismatch.push(format!(
                "{}: screen shows {seen}, session shows {}",
                agent.name, sessions[k]
            ));
        } else if seen == 0 {
            row.screen_unseen.push(agent.name.clone());
        }
    }

    for (i, t) in echoes.into_inner().unwrap().into_iter().enumerate() {
        let sample = Sample::new(suite, &format!("ramp.real.L{level}.echo"), 1, i as u32);
        match t {
            Some(ms) => {
                row.echo.push(ms);
                record(recorder, sample.total(ms));
            }
            None => {
                row.echo_failed += 1;
                record(recorder, sample.failed("no echo"));
            }
        }
    }
}

/// Each agent's token counted in the sessions its CLI saved during the level: once confirms
/// the delivery from the CLI's own record. Not found or more than once is listed for a look,
/// not counted as a failure: the stores differ by CLI and version.
fn transcripts(
    ramp: &Ramp,
    row: &mut Row,
    busy: &[RealAgent],
    tokens: &[String],
    since: std::time::SystemTime,
) -> Vec<usize> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_default();
    let mut folders: Vec<PathBuf> = Vec::new();
    for agent in busy {
        for folder in &ramp.clis[agent.cli].transcripts {
            let folder = home.join(folder);
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
    }
    let files = changed_files(&folders, since);
    let mut counts = vec![0usize; tokens.len()];
    for file in files {
        let Ok(bytes) = std::fs::read(&file) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        for (k, token) in tokens.iter().enumerate() {
            // The person's turns only, one per record: the model may quote the token too.
            counts[k] += text
                .lines()
                .filter(|line| line.contains(token.as_str()) && user_record(line))
                .count();
        }
    }
    for (k, agent) in busy.iter().enumerate() {
        if row.waiting.contains(&agent.name) {
            continue;
        }
        match counts[k] {
            1 => row.transcript_once += 1,
            n => row.transcript_other.push(format!(
                "{} ({}): {n}",
                agent.name, ramp.clis[agent.cli].cli
            )),
        }
    }
    counts
}

fn throughput(
    ramp: &Ramp,
    _wire: &mut Wire,
    row: &mut Row,
    busy: &[RealAgent],
    recorder: &mut Recorder,
    level: usize,
) {
    if busy.is_empty() {
        return;
    }
    let suite = ramp.options.suite.as_str();
    // One sender to every agent at once.
    let began = Instant::now();
    let results = send_all(
        ramp,
        busy,
        |k| format!("perf-fan-{level}-{k}: reply with the single word ok"),
        &mut Vec::new(),
    );
    let took = began.elapsed().as_secs_f64();
    let times = note_sends(
        recorder,
        suite,
        &format!("ramp.real.L{level}.fanout"),
        &results,
        row,
    );
    row.fanout = Some((
        busy.len() as f64 / took,
        quantile(&times, 0.95).unwrap_or(f64::NAN),
    ));
    until_idle(ramp, busy, row, Instant::now());

    // One sender per agent, all at the same moment. Agents that began waiting for the person
    // meanwhile are left out. Every connection opens first: only those that did wait at the
    // barrier, so that one that failed holds up none.
    let busy: Vec<RealAgent> = busy
        .iter()
        .filter(|agent| !row.waiting.contains(&agent.name))
        .cloned()
        .collect();
    let wires: Vec<Option<Wire>> = busy
        .iter()
        .map(|_| Wire::open_socket(&ramp.socket()).ok())
        .collect();
    let go = std::sync::Barrier::new(wires.iter().filter(|wire| wire.is_some()).count());
    let began = Instant::now();
    let results: Vec<(String, Option<f64>, Option<String>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = busy
            .iter()
            .zip(wires)
            .enumerate()
            .map(|(k, (agent, wire))| {
                let go = &go;
                scope.spawn(move || {
                    let Some(mut wire) = wire else {
                        return (agent.name.clone(), None, Some("no connection".into()));
                    };
                    go.wait();
                    let at = Instant::now();
                    let answer = wire.call(
                        "agent.send",
                        json!({
                            "to": agent.id,
                            "text": format!("perf-many-{level}-{k}: reply with the single word ok"),
                            "wait_for": "delivery", "time_left_ms": 300_000,
                        }),
                    );
                    let problem = receipt_problem(&answer);
                    (agent.name.clone(), Some(ms_since(at)), problem)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or((String::new(), None, Some("sender panicked".into())))
            })
            .collect()
    });
    let took = began.elapsed().as_secs_f64();
    let times = note_sends(
        recorder,
        suite,
        &format!("ramp.real.L{level}.senders"),
        &results,
        row,
    );
    row.senders = Some((
        busy.len() as f64 / took,
        quantile(&times, 0.95).unwrap_or(f64::NAN),
    ));
    until_idle(ramp, &busy, row, Instant::now());
}

fn note_sends(
    recorder: &mut Recorder,
    suite: &str,
    cell: &str,
    results: &[(String, Option<f64>, Option<String>)],
    row: &mut Row,
) -> Vec<f64> {
    let mut times = Vec::new();
    for (k, (name, ms, problem)) in results.iter().enumerate() {
        let mut sample = Sample::new(suite, cell, 1, k as u32).total(ms.unwrap_or(0.0));
        match problem {
            None => times.push(ms.unwrap_or(0.0)),
            Some(problem) => {
                if problem == "repeated" {
                    row.repeated += 1;
                } else if !row.waiting.contains(name) {
                    row.failed += 1;
                }
                sample = sample.failed(format!("{name}: {problem}"));
            }
        }
        record(recorder, sample.part("agent", name.clone()));
    }
    times
}

/// `ramp.md`: one row per level, and what stopped the ramp.
fn write_rows(out: &Path, rows: &[Row], stop: Option<&str>, clis: &[Cli]) {
    let models: Vec<String> = clis
        .iter()
        .map(|cli| format!("{} ({})", cli.cli, cli.model))
        .collect();
    let mut text = format!(
        "Real CLIs: {}\n\n| Agents | By CLI | CLI waiting | Start p50 / max ms | Machine CPU % / mem MB | \
         Facade MB | Agent MB p50 | Delivery p95 / max ms | Failed | Repeated | Screen mismatches | Echo p95 / max ms | \
         Hangs | Errors | Turn p50 / max s | One to all msg/s (p95 ms) | One per agent msg/s (p95 ms) | Findings |\n\
         | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |\n",
        models.join(", ")
    );
    for row in rows {
        let by_cli: Vec<String> = row
            .by_cli
            .iter()
            .map(|(cli, n)| format!("{cli} {n}"))
            .collect();
        let idle = |key: &str| {
            let values: Vec<f64> = row
                .idle
                .iter()
                .filter_map(|p| p.get(key)?.as_f64())
                .collect();
            quantile(&values, 0.5)
        };
        let agents_mb: Vec<f64> = row
            .idle
            .iter()
            .filter_map(|p| Some(p.get("agents_mb")?.as_f64()? / row.agents.max(1) as f64))
            .collect();
        text.push_str(&format!(
            "| {} | {} | {} | {} / {} | {} / {} | {} | {} | {} / {} | {} | {} | {} | {} / {} | {} | {} | {} / {} | {} ({}) | {} ({}) | {} |\n",
            row.agents,
            by_cli.join(", "),
            row.waiting.len(),
            shown(quantile(&row.start_ms, 0.5)),
            shown(quantile(&row.start_ms, 1.0)),
            shown(idle("machine_cpu_percent")),
            shown(idle("machine_mem_used_mb")),
            shown(idle("facade_mb")),
            shown(quantile(&agents_mb, 0.5)),
            shown(quantile(&row.delivery, 0.95)),
            shown(quantile(&row.delivery, 1.0)),
            row.failed,
            row.repeated,
            row.screen_mismatch.len(),
            shown(quantile(&row.echo, 0.95)),
            shown(quantile(&row.echo, 1.0)),
            row.hangs.len(),
            row.errors.len(),
            quantile(&row.turn_ms, 0.5).map_or_else(|| "–".into(), |ms| format!("{:.1}", ms / 1000.0)),
            quantile(&row.turn_ms, 1.0).map_or_else(|| "–".into(), |ms| format!("{:.1}", ms / 1000.0)),
            shown(row.fanout.map(|f| f.0)),
            shown(row.fanout.map(|f| f.1)),
            shown(row.senders.map(|f| f.0)),
            shown(row.senders.map(|f| f.1)),
            row.findings.join("; "),
        ));
    }
    if let Some(stop) = stop {
        text.push_str(&format!("\nStopped: {stop}\n"));
    }
    let details: Vec<String> = rows
        .iter()
        .map(|row| {
            format!(
                "- {} agents: start {}; load {}; waiting {:?}; screens showing a token twice or more {:?}; token no longer \
                 on screen {:?}; screen hints {:?}; sessions confirm the token once for {} agents, other counts {:?}; hangs \
                 {:?}; errors {:?}",
                row.agents,
                row.start_note,
                row.load_note,
                row.waiting,
                row.screen_mismatch,
                row.screen_unseen,
                row.screen_hints,
                row.transcript_once,
                row.transcript_other,
                row.hangs,
                row.errors
            )
        })
        .collect();
    text.push_str(&format!("\n{}\n", details.join("\n")));
    let _ = std::fs::write(out.join("ramp.md"), text);
}

#[cfg(test)]
mod tests {
    use super::{classify, json, receipt_problem};

    /// MSG-19 and MSG-23. A stress sample retains the reason and write facts of a withdrawn send.
    #[test]
    fn a_withdrawn_send_sample_keeps_the_reason_and_write_facts() {
        let answer = json!({
            "result": {
                "withdrawn": true,
                "message": {
                    "delivery": {
                        "status": "failure",
                        "reason": "input_unknown",
                        "text_written": "none",
                        "enter_written": false,
                    },
                },
            },
        });
        assert_eq!(
            receipt_problem(&answer).as_deref(),
            Some("delivery withdrawn (input_unknown), text_written \"none\", enter_written false")
        );
    }

    #[test]
    fn a_limit_tip_is_not_a_limit() {
        // Codex after a reply, as a157's eu L50 saw it on a8-codex.
        let tip = "• 1\n• 2\n\n  └ Tip: When signed in with ChatGPT, use /usage to check your account usage \
                   and access available usage limit resets.\n› ";
        assert_eq!(classify(tip), "other");
        assert_eq!(classify("📨 Message m429 from Valve"), "other");
    }

    #[test]
    fn a_limit_hit_is_one() {
        for screen in [
            "■ You've hit your usage limit. Upgrade to Pro or try again at 18:00.",
            "API Error: 429 Too Many Requests",
            "Error: rate limit exceeded, retry in 20s",
            "insufficient_quota: You exceeded your current quota",
        ] {
            assert_eq!(classify(screen), "rate limit", "{screen}");
        }
    }
}
