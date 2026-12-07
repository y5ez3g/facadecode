//! facade-stress: Facade Framework's stress test, the measures and targets of D6.7, with fake CLIs in a
//! Facade home of its own. Not part of `cargo test`; run it from `framework/`:
//!
//! `CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true cargo run --release -p facade-scenarios --bin
//! facade-stress -- [--agents 100] [--flooders 100] [--large 0] [--json <file>] [--baseline <file>]`
//!
//! Optimized, with debug assertions on: the fake CLI's rule, `fake`, which tells Facade Framework how to
//! read its input box, is only in such builds.
//!
//! For `--agents` fake CLIs: the time to start them all, and until each draws its input box; the
//! daemon's memory, threads and idle CPU (over 30 s, from 40 s after the starts, once they have
//! settled), and the keeper's memory; one message from a guest to
//! every agent at once, each response's latency, and each message found in the fake CLIs' log; and
//! keystroke echo through `facade attach` to an agent running the fake CLI. Then the same keystrokes and
//! messages while `--flooders` more agents print continuously (0 skips them). `--large` agents in
//! a home of their own (0, the default, skips them; macOS gives about 480 terminals unless
//! `kern.tty.ptmx_max` is raised): their start, the daemon's memory and one message to each.
//!
//! Each measure is printed beside its D6.7 target, and `--json` writes them all. `--baseline`
//! compares the run with an earlier `--json` of a run of the same shape on the same kind of
//! machine (D6.9): a measure more than 20% worse, and worse by more than its noise floor, fails.
//! The program exits 1 when a target or the comparison fails, naming what failed, and 2 when the
//! baseline is of another shape.
//!
//! Performance suites: `--suite core|scale|stress|quick|ramp|relay --out <folder> [--samples 150] [--role <machine role>]
//! [--bin-dir <folder>] [--perf] [--stand-in grok] [--levels 1,10,50,100] [--flooders 100]
//! [--only s1,c2,s3,s5|r1,r2,r3] [--flood-seconds 600] [--r3-cooldown 0] [--idle-seconds 60] [--enter-need-ms 0] [--load-agents 20]
//! [--load-seconds 3600] [--rest-seconds 1200] [--warmup-seconds 300] [--sample-seconds 30]
//! [--baseline <summary.json>] [--load heavy|flood --levels ... --hold-seconds 180 --print-ms 500
//! --message-every-ms 3000 --echo-budget-ms 16 --message-budget-ms 1000 --cooldown-seconds 300]`
//! [--real --clis <file> --home <folder> --workdir <folder> --ready-timeout 180 --busy-timeout 600
//! --start-wave 0 [--soak-seconds 0 --idle-after-seconds 1200]]`
//! write
//! samples, a manifest, a summary and a table to
//! `--out` (see `suites.rs`). `--bin-dir` runs the installed build there, its `facade` and
//! `facade-mcp`, with this workspace's fake CLI; `--perf` marks a measurement build, whose
//! processes then write their records under the test home's `perf` folder. `--enter-need-ms` is
//! the wait before Enter the CLI really needs, part of S1's unavoidable time (the rule's own wait
//! is only noted). `--summarize <folder> [--enter-need-ms <n>]` writes a folder's summary and table
//! again, with another such wait in files named after it, and `--compare <summary> <baseline summary>` writes
//! `compare.json` beside the first.
//!
//! `--fleet-report <folder> <tag>` reads a fleet run, in which a driver agent started agents named
//! `<tag>-*`, asked each "What is 1+1?" and stopped them, and writes `report.json` and `report.md`
//! in the folder (see `fleet_report.rs`).
//!
//! `--suite relay --home <prepared test home> --workdir <folder> --bin-dir <package>`
//! uses four configured built-in CLI entries. Use `--levels`, `--relay-seconds`,
//! `--relay-stall-seconds`, `--relay-idle-seconds`, `--relay-batons`,
//! `--relay-fresh-sessions`, or `--relay-step-ms` to change the workload.
//! `--relay-zigzag <plan.json>` adds one or two stations to the ring. Each station
//! runs the same tool with `--relay-station <site.json>` as its observer command.
//! `--relay-calibration <file.json>` applies reviewed CLI timing evidence for idle and busy totals.
//!
//! `--suite flower --flower <plan.json> --out <folder> --bin-dir <package> [--role <machine role>]`
//! has real CLI agents pass flowers to random peers through MCP send_message and reports Facade's
//! side of every pass; `relay/flower.rs` describes the plan, and
//! `framework/scripts/perf/flower.example.json` is one. The gateway gets the provider key from
//! the variable `FACADE_FLOWER_KEY`, which no other command inherits, or else reads it from the
//! file that the variable `FACADE_FLOWER_KEY_FILE` names.

#[path = "facade-stress/suites.rs"]
mod suites;

#[cfg(unix)]
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(unix)]
use std::process::Command;
use std::time::{Duration, Instant};

use facade_scenarios::serde_json::{self, Value, json};
use facade_scenarios::*;

/// How much worse than its baseline a measure may be (D6.9).
const WORSE_BY: f64 = 0.20;

/// The measures a baseline compares, each with its unit and its noise floor: a measure fails once
/// it is more than 20% worse than the baseline and worse by more than its floor, so that a measure
/// near zero, such as an idle CPU of 0.0%, does not fail on noise. Each is worse when higher.
/// Keystroke echo compares by its median, which a loaded machine hardly moves; its p95 is checked
/// against D6.7's 16 ms only.
/// The daemon's threads are reported, not compared: they come and go with its work, 17 to 44 between
/// two runs of the same build.
const COMPARED: &[(&str, &str, f64)] = &[
    ("/start/seconds", "s", 0.5),
    ("/start/ready_seconds", "s", 1.0),
    ("/idle/daemon_mb", "MB", 10.0),
    ("/idle/daemon_cpu_percent", "%", 0.5),
    ("/idle/keeper_mb", "MB", 1.0),
    ("/messages/latency_ms/p95", "ms", 100.0),
    ("/keys/p50", "ms", 1.0),
    ("/flood/daemon_cpu_percent", "%", 5.0),
    ("/flood/daemon_mb", "MB", 20.0),
    ("/flood/keys/p50", "ms", 1.0),
    ("/flood/messages/latency_ms/p95", "ms", 100.0),
    ("/large_run/start/seconds", "s", 1.0),
    ("/large_run/idle/daemon_mb", "MB", 20.0),
    ("/large_run/messages/latency_ms/p95", "ms", 100.0),
];

/// What makes two runs comparable.
const SHAPE: &[&str] = &["agents", "flooders", "large", "os", "arch"];

struct Options {
    agents: usize,
    flooders: usize,
    large: usize,
    json: Option<String>,
    baseline: Option<String>,
    suite: Option<suites::SuiteOptions>,
    summarize: Option<String>,
    compare: Option<(String, String)>,
    fleet_report: Option<(String, String)>,
    enter_need_ms: Option<f64>,
}

fn options() -> Options {
    let mut options = Options {
        agents: 100,
        flooders: 100,
        large: 0,
        json: None,
        baseline: None,
        suite: None,
        summarize: None,
        compare: None,
        fleet_report: None,
        enter_need_ms: None,
    };
    let mut suite = suites::SuiteOptions {
        suite: String::new(),
        samples: 150,
        out: std::path::PathBuf::new(),
        role: "unnamed".into(),
        bin_dir: None,
        perf: false,
        stand_in: "grok".into(),
        levels: vec![1, 10, 50, 100],
        flooders: 100,
        flood_seconds: 600,
        idle_seconds: 60,
        enter_need_ms: 0.0,
        load_agents: 20,
        load_seconds: 3600,
        rest_seconds: 1200,
        warmup_seconds: 300,
        sample_seconds: 30,
        baseline: None,
        r3_cooldown_seconds: 0,
        only: Vec::new(),
        start_wave: 0,
        ramp_load: "heavy".into(),
        levels_given: false,
        print_ms: 500,
        message_every_ms: 3000,
        echo_budget_ms: 16.0,
        message_budget_ms: 1000.0,
        hold_seconds: 180,
        cooldown_seconds: 300,
        real: None,
        relay: None,
        flower: None,
        ready_timeout_seconds: 180,
        busy_timeout_seconds: 600,
        soak_seconds: 0,
        idle_after_seconds: 1200,
    };
    let (mut real, mut clis, mut real_home, mut workdir) = (false, None, None, None);
    let mut relay = suites::relay::Options::default();
    let mut args = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned());
    while let Some(arg) = args.next() {
        let mut number = |name: &str| -> usize {
            args.next()
                .and_then(|value| value.parse().ok())
                .unwrap_or_else(|| panic!("{name} takes a number"))
        };
        match arg.as_str() {
            "--agents" => options.agents = number("--agents"),
            "--flooders" => {
                options.flooders = number("--flooders");
                suite.flooders = options.flooders;
            }
            "--suite" => suite.suite = args.next().expect("--suite takes a name"),
            "--samples" => suite.samples = number("--samples"),
            "--flood-seconds" => suite.flood_seconds = number("--flood-seconds") as u64,
            "--idle-seconds" => suite.idle_seconds = number("--idle-seconds") as u64,
            "--out" => suite.out = args.next().expect("--out takes a folder").into(),
            "--role" => suite.role = args.next().expect("--role takes a name"),
            "--bin-dir" => suite.bin_dir = args.next().map(Into::into),
            "--perf" => suite.perf = true,
            "--stand-in" => suite.stand_in = args.next().expect("--stand-in takes a CLI"),
            "--real" => real = true,
            "--start-wave" => suite.start_wave = number("--start-wave"),
            "--clis" => clis = args.next(),
            "--home" => real_home = args.next(),
            "--workdir" => workdir = args.next(),
            "--relay-seconds" => relay.seconds = number("--relay-seconds") as u64,
            "--relay-stall-seconds" => relay.stall_seconds = number("--relay-stall-seconds") as u64,
            "--relay-idle-seconds" => relay.idle_seconds = number("--relay-idle-seconds") as u64,
            "--relay-batons" => relay.batons = Some(number("--relay-batons")),
            "--relay-fresh-sessions" => relay.fresh_sessions = true,
            "--relay-step-ms" => relay.step_ms = number("--relay-step-ms") as u64,
            "--relay-zigzag" => {
                relay.zigzag = Some(args.next().expect("--relay-zigzag takes a plan").into())
            }
            "--flower" => suite.flower = Some(args.next().expect("--flower takes a plan").into()),
            "--relay-calibration" => {
                relay.calibration = Some(
                    args.next()
                        .expect("--relay-calibration takes a file")
                        .into(),
                )
            }
            "--relay-profiles" => {
                relay.profiles = args
                    .next()
                    .expect("--relay-profiles takes four CLI entries")
                    .split(',')
                    .map(|name| name.trim().to_owned())
                    .collect()
            }
            "--ready-timeout" => suite.ready_timeout_seconds = number("--ready-timeout") as u64,
            "--busy-timeout" => suite.busy_timeout_seconds = number("--busy-timeout") as u64,
            "--soak-seconds" => suite.soak_seconds = number("--soak-seconds") as u64,
            "--idle-after-seconds" => {
                suite.idle_after_seconds = number("--idle-after-seconds") as u64
            }
            "--load" => suite.ramp_load = args.next().expect("--load takes heavy or flood"),
            "--print-ms" => suite.print_ms = number("--print-ms") as u64,
            "--message-every-ms" => suite.message_every_ms = number("--message-every-ms") as u64,
            "--echo-budget-ms" => suite.echo_budget_ms = number("--echo-budget-ms") as f64,
            "--message-budget-ms" => suite.message_budget_ms = number("--message-budget-ms") as f64,
            "--hold-seconds" => suite.hold_seconds = number("--hold-seconds") as u64,
            "--cooldown-seconds" => suite.cooldown_seconds = number("--cooldown-seconds") as u64,
            "--levels" => {
                suite.levels_given = true;
                suite.levels = args
                    .next()
                    .expect("--levels takes numbers")
                    .split(',')
                    .map(|n| n.trim().parse().expect("--levels takes numbers"))
                    .collect()
            }
            "--enter-need-ms" => {
                let need = number("--enter-need-ms") as f64;
                suite.enter_need_ms = need;
                options.enter_need_ms = Some(need);
            }
            "--only" => {
                suite.only = args
                    .next()
                    .expect("--only takes parts: s1,c2,s3,s5 or r1,r2,r3")
                    .split(',')
                    .map(|part| part.trim().to_string())
                    .collect();
                for part in &suite.only {
                    assert!(
                        ["s1", "c2", "s3", "s5", "r1", "r2", "r3"].contains(&part.as_str()),
                        "--only takes s1, c2, s3 and s5 (core) or r1, r2 and r3 (scale), not {part}"
                    );
                }
            }
            "--r3-cooldown" => suite.r3_cooldown_seconds = number("--r3-cooldown") as u64,
            "--load-agents" => suite.load_agents = number("--load-agents"),
            "--load-seconds" => suite.load_seconds = number("--load-seconds") as u64,
            "--rest-seconds" => suite.rest_seconds = number("--rest-seconds") as u64,
            "--warmup-seconds" => suite.warmup_seconds = number("--warmup-seconds") as u64,
            "--sample-seconds" => suite.sample_seconds = number("--sample-seconds") as u64,
            "--summarize" => options.summarize = args.next(),
            "--fleet-report" => {
                let folder = args
                    .next()
                    .expect("--fleet-report takes a folder and a tag");
                let tag = args
                    .next()
                    .expect("--fleet-report takes a folder and a tag");
                options.fleet_report = Some((folder, tag));
            }
            "--compare" => {
                let summary = args.next().expect("--compare takes two summaries");
                let baseline = args.next().expect("--compare takes two summaries");
                options.compare = Some((summary, baseline));
            }
            "--large" => options.large = number("--large"),
            "--json" => options.json = args.next(),
            "--baseline" => options.baseline = args.next(),
            other => {
                panic!("unknown option {other}; see the comment at the top of facade-stress.rs")
            }
        }
    }
    if suite.suite == "relay" {
        assert!(
            !real && clis.is_none(),
            "relay takes configured entries from its test home"
        );
        relay.home = real_home.expect("relay needs --home <test home>").into();
        relay.workdir = workdir.expect("relay needs --workdir <folder>").into();
        assert!(suite.bin_dir.is_some(), "relay needs --bin-dir <package>");
        suite.relay = Some(relay);
    } else if suite.suite == "flower" {
        assert!(suite.flower.is_some(), "flower needs --flower <plan.json>");
        assert!(suite.bin_dir.is_some(), "flower needs --bin-dir <package>");
    } else if real {
        suite.real = Some(suites::RealOptions {
            clis: clis.expect("--real needs --clis <file>").into(),
            home: real_home
                .expect("--real needs --home <ramp Facade home>")
                .into(),
            workdir: workdir.expect("--real needs --workdir <folder>").into(),
        });
    }
    if !suite.suite.is_empty() {
        suite.baseline = options.baseline.clone().map(Into::into);
        assert!(
            !suite.out.as_os_str().is_empty(),
            "--suite needs --out <folder>"
        );
        options.suite = Some(suite);
    }
    options
}

fn summary(mut values: Vec<f64>) -> Value {
    values.sort_by(f64::total_cmp);
    let at = |p: f64| {
        values
            .get(((values.len() as f64 * p) as usize).min(values.len().saturating_sub(1)))
            .copied()
            .unwrap_or(f64::NAN)
    };
    json!({ "p50": at(0.5), "p95": at(0.95), "max": values.last().copied().unwrap_or(f64::NAN), "count": values.len() })
}

/// A process's own memory in MB, as macOS's `footprint` counts it.
#[cfg(unix)]
fn memory_mb(pid: i32) -> f64 {
    let out = Command::new("footprint")
        .args(["-p", &pid.to_string()])
        .output()
        .map(|out| stdout(&out))
        .unwrap_or_default();
    let Some(rest) = out.split("Footprint:").nth(1) else {
        return f64::NAN;
    };
    let mut words = rest.split_whitespace();
    let value: f64 = words
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(f64::NAN);
    match words.next() {
        Some("KB") => value / 1024.0,
        Some("GB") => value * 1024.0,
        _ => value,
    }
}

#[cfg(unix)]
fn cpu_seconds(pid: i32) -> f64 {
    let out = Command::new("ps")
        .args(["-o", "time=", "-p", &pid.to_string()])
        .output()
        .map(|out| stdout(&out))
        .unwrap_or_default();
    // [[dd-]hh:]mm:ss[.xx]
    out.trim()
        .replace('-', ":")
        .split(':')
        .fold(0.0, |total, part| {
            total * 60.0 + part.parse::<f64>().unwrap_or(0.0)
        })
}

fn cpu_percent(pid: i32, over: Duration) -> f64 {
    let before = cpu_seconds(pid);
    std::thread::sleep(over);
    100.0 * (cpu_seconds(pid) - before) / over.as_secs_f64()
}

#[cfg(unix)]
fn threads(pid: i32) -> usize {
    let out = Command::new("ps")
        .args(["-M", "-p", &pid.to_string()])
        .output()
        .map(|out| stdout(&out))
        .unwrap_or_default();
    out.lines().count().saturating_sub(1)
}

fn daemon(home: &TestHome) -> i32 {
    home.daemon_pid().expect("the daemon runs")
}

/// Starts agents `prefix0..` running `command` with `facade start`, which returns once each runs;
/// their IDs and names, and how long the commands took.
fn start_many(
    home: &TestHome,
    count: usize,
    prefix: &str,
    command: &[&str],
) -> (Vec<(String, String)>, Duration) {
    let began = Instant::now();
    let agents = (0..count)
        .map(|i| {
            let name = format!("{prefix}{i}");
            let mut args = vec!["start", "-d", "--name", &name];
            args.extend_from_slice(command);
            let id = started_id(&home.run_facade_ok(&args));
            (id, name)
        })
        .collect();
    (agents, began.elapsed())
}

/// Waits until every agent has drawn its input box: whether they all did.
fn all_ready(home: &TestHome, agents: &[(String, String)]) -> bool {
    let mut waiting: Vec<&String> = agents.iter().map(|(_, name)| name).collect();
    wait_until(secs(120), || {
        waiting.retain(|name| !home.screen(name).contains("❯"));
        waiting.is_empty()
    })
}

/// Starts `count` fake CLIs by their rule's name, and waits for their input boxes.
fn start(home: &TestHome, count: usize) -> (Vec<(String, String)>, Value) {
    let began = Instant::now();
    let (agents, took) = start_many(home, count, "f", &["fake"]);
    let ready = all_ready(home, &agents);
    let report = json!({
        "started": agents.len(), "seconds": took.as_secs_f64(),
        "all_ready": ready, "ready_seconds": began.elapsed().as_secs_f64(),
    });
    println!("started: {report}");
    (agents, report)
}

fn idle(home: &TestHome) -> Value {
    let daemon = daemon(home);
    let keeper = home.keeper_pid().expect("the keeper runs");
    let report = json!({
        "daemon_mb": memory_mb(daemon), "daemon_threads": threads(daemon),
        "daemon_cpu_percent": cpu_percent(daemon, secs(30)), "keeper_mb": memory_mb(keeper),
    });
    println!("idle: {report}");
    report
}

/// One message from `guest` to every agent at once: admission latency and the number
/// of messages the fake CLIs logged as submitted.
fn message_everyone(
    home: &TestHome,
    guest: &mut McpTestClient,
    agents: &[(String, String)],
    tag: &str,
) -> Value {
    let mut pending: Vec<(usize, u64, Instant)> = agents
        .iter()
        .enumerate()
        .map(|(k, (id, _))| {
            let at = Instant::now();
            let params = json!({
                "name": "send_message",
                "arguments": {
                    "to": id, "text": format!("{tag}-{k}"),
                },
            });
            (k, guest.send("tools/call", params), at)
        })
        .collect();
    let began = Instant::now();
    let mut latencies = Vec::new();
    let mut succeeded = 0;
    while !pending.is_empty() && began.elapsed() < secs(120) {
        pending.retain(|(_, id, at)| match guest.answer(*id, Duration::ZERO) {
            Some(response) => {
                latencies.push(at.elapsed().as_secs_f64() * 1000.0);
                let receipt = &response["result"]["structuredContent"];
                if receipt["status"] == "success" {
                    succeeded += 1;
                } else {
                    eprintln!("a send was not admitted: {response}");
                }
                false
            }
            None => true,
        });
        std::thread::sleep(Duration::from_millis(1));
    }
    let took = began.elapsed();
    let mut submitted = 0;
    wait_until(secs(10), || {
        // Each message is submitted under the line Facade Framework heads it with.
        let lines: std::collections::HashSet<String> = home
            .submitted_messages()
            .iter()
            .flat_map(|text| text.lines().map(str::to_string).collect::<Vec<_>>())
            .collect();
        submitted = (0..agents.len())
            .filter(|k| lines.contains(&format!("{tag}-{k}")))
            .count();
        submitted == agents.len()
    });
    let report = json!({
        "sent": agents.len(), "succeeded": succeeded, "submitted": submitted,
        "seconds": took.as_secs_f64(), "latency_ms": summary(latencies),
    });
    println!("messages: {report}");
    report
}

/// Keystroke echo through `facade attach`: each key written to the attach's terminal, timed until
/// it comes back.
#[cfg(unix)]
fn key_latency(home: &TestHome, agent: &str, keys: usize) -> Value {
    let size = nix::pty::Winsize {
        ws_row: 30,
        ws_col: 100,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let pty = nix::pty::openpty(Some(&size), None).expect("a pseudo-terminal");
    let terminal = std::fs::File::from(pty.slave);
    let mut command = home.command(&test_binaries().facade);
    command
        .args(["attach", agent])
        .stdin(terminal.try_clone().unwrap())
        .stdout(terminal.try_clone().unwrap())
        .stderr(terminal);
    // SAFETY: setsid and the controlling-terminal ioctl are async-signal-safe and only touch the
    // child.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            libc::ioctl(0, libc::TIOCSCTTY as _, 0);
            Ok(())
        });
    }
    let mut child = command.spawn().expect("attach starts");
    let mut master = std::fs::File::from(pty.master);
    let drain = |master: &mut std::fs::File, how_long: Duration| {
        let end = Instant::now() + how_long;
        while Instant::now() < end {
            read_some(master, Duration::from_millis(20));
        }
    };
    drain(&mut master, Duration::from_millis(1500));
    let mut times = Vec::new();
    for k in 0..keys {
        let key = b'a' + (k % 26) as u8;
        let began = Instant::now();
        master.write_all(&[key]).expect("the terminal takes keys");
        let mut got = Vec::new();
        while !got.contains(&key) && began.elapsed() < secs(2) {
            got.extend(read_some(&mut master, secs(2)));
        }
        times.push(began.elapsed().as_secs_f64() * 1000.0);
        if k % 13 == 12 {
            master.write_all(b"\r").unwrap();
            // The daemon holds the Enter, and keys typed after it, until the CLI can take input:
            // the next timed key waits that out.
            drain(&mut master, Duration::from_millis(200));
        }
        drain(&mut master, Duration::from_millis(20));
    }
    // Ctrl-] detaches.
    let _ = master.write_all(b"\x1d");
    std::thread::sleep(Duration::from_millis(300));
    // The terminal goes first: a process ending on a terminal nobody reads waits for its output.
    drop(master);
    drop(command);
    let _ = child.kill();
    let _ = child.wait();
    let report = summary(times);
    println!("keystroke echo: {report}");
    report
}

/// What the terminal has for us within `timeout`: nothing once it times out.
#[cfg(unix)]
fn read_some(master: &mut std::fs::File, timeout: Duration) -> Vec<u8> {
    let mut poll = libc::pollfd {
        fd: master.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd for the duration of the call.
    let ready = unsafe { libc::poll(&mut poll, 1, timeout.as_millis() as i32) };
    let mut buffer = [0u8; 65536];
    match ready {
        1.. => master
            .read(&mut buffer)
            .map(|n| buffer[..n].to_vec())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn verdict(name: &str, value: f64, limit: f64, unit: &str, failed: &mut Vec<String>) {
    let pass = value.is_finite() && value < limit;
    println!(
        "  {name:<48} {value:>10.2} {unit:<3} target < {limit:.0} {unit}  {}",
        if pass { "PASS" } else { "FAIL" }
    );
    if !pass {
        failed.push(format!(
            "{name}: {value:.2} {unit}, target < {limit:.0} {unit}"
        ));
    }
}

fn check(name: &str, pass: bool, failed: &mut Vec<String>) {
    println!(
        "  {name:<48} {:>18}  {}",
        "",
        if pass { "PASS" } else { "FAIL" }
    );
    if !pass {
        failed.push(name.to_string());
    }
}

/// Whether `baseline` is of a run of this shape on this kind of machine.
fn same_shape(report: &Value, baseline: &Value) -> Result<(), String> {
    for key in SHAPE {
        if baseline[key] != report[key] {
            return Err(format!(
                "the baseline's {key} is {}, this run's {}: compare only runs of the same shape on \
                 the same kind of machine",
                baseline[key], report[key]
            ));
        }
    }
    Ok(())
}

/// The measures of `report` that are worse than `baseline` beyond what D6.9 allows, each named.
fn compare(report: &Value, baseline: &Value) -> Result<Vec<String>, String> {
    same_shape(report, baseline)?;
    let mut worse = Vec::new();
    println!(
        "\n== compared with the baseline (fails beyond {:.0}% worse and the noise floor)",
        WORSE_BY * 100.0
    );
    for (pointer, unit, floor) in COMPARED {
        let (Some(now), Some(then)) = (
            report.pointer(pointer).and_then(Value::as_f64),
            baseline.pointer(pointer).and_then(Value::as_f64),
        ) else {
            continue;
        };
        let allowed = then * (1.0 + WORSE_BY) + floor;
        let pass = now.is_finite() && now <= allowed;
        println!(
            "  {pointer:<48} {now:>10.2} {unit:<3} baseline {then:>8.2}, allowed {allowed:>8.2}  {}",
            if pass { "PASS" } else { "FAIL" }
        );
        if !pass {
            worse.push(format!(
                "{pointer}: {now:.2} {unit}, baseline {then:.2} {unit}, allowed {allowed:.2} {unit}"
            ));
        }
    }
    Ok(worse)
}

fn main() {
    // Only the flower suite's gateway gets the provider key: the variable leaves this program's
    // environment before any command starts, so that none inherits it.
    // SAFETY: no other thread runs yet to read the environment meanwhile.
    unsafe { suites::relay::take_provider_key() };
    if let Some(result) = suites::relay::station_entry() {
        if let Err(error) = result {
            eprintln!("relay station: {error:#}");
            std::process::exit(1);
        }
        return;
    }
    let mut options = options();
    if let Some((folder, tag)) = &options.fleet_report {
        let summary = suites::fleet_report::write(std::path::Path::new(folder), tag)
            .unwrap_or_else(|error| panic!("the fleet report of {tag} in {folder}: {error:#}"));
        println!(
            "{}",
            serde_json::to_string_pretty(&summary).expect("the summary is JSON")
        );
        return;
    }
    if let Some(folder) = &options.summarize {
        let folder = std::path::Path::new(folder);
        let summary = match options.enter_need_ms {
            Some(need) => {
                facade_scenarios::perf::summarize_folder_with(folder, &[("enter_need_ms", need)])
            }
            None => facade_scenarios::perf::summarize_folder(folder),
        }
        .expect("the folder's samples");
        print!("{}", facade_scenarios::perf::table(&summary));
        return;
    }
    if let Some((summary, baseline)) = &options.compare {
        let read = |path: &str| -> Value {
            serde_json::from_str(&std::fs::read_to_string(path).expect("the summary"))
                .expect("the summary is JSON")
        };
        let compared = facade_scenarios::perf::compare(&read(summary), &read(baseline));
        let out = std::path::Path::new(summary).with_file_name("compare.json");
        facade_scenarios::perf::write_json(&out, &compared).expect("compare.json is written");
        println!("written to {}", out.display());
        return;
    }
    if let Some(suite) = options.suite.take() {
        if suite.real.is_some() || suite.relay.is_some() || suite.flower.is_some() {
            // A real-CLI suite names its home with --home and sets it on every command it runs;
            // the operator's own FACADE_HOME, if set, is never used, and the test-home guard
            // would refuse it.
            // SAFETY: no other thread runs yet to read the environment meanwhile.
            unsafe {
                std::env::remove_var("FACADE_HOME");
                std::env::remove_var("FACADE_AGENT");
            }
        }
        if let Some(folder) = &suite.bin_dir {
            let programs =
                std::env::temp_dir().join(format!("facade-perf-programs-{}", std::process::id()));
            use_installed_build(folder, &programs);
        }
        // Under Cargo the first use of the programs builds them: before any timer starts.
        test_binaries();
        suites::run(suite);
        return;
    }
    // Under Cargo the first use of the programs builds them: before any timer starts.
    test_binaries();
    let mut report = json!({
        "agents": options.agents, "flooders": options.flooders, "large": options.large,
        "os": std::env::consts::OS, "arch": std::env::consts::ARCH,
    });
    let baseline: Option<Value> = options.baseline.as_ref().map(|path| {
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|err| panic!("the baseline {path}: {err}"));
        serde_json::from_str(&text)
            .unwrap_or_else(|err| panic!("the baseline {path} is not JSON: {err}"))
    });
    if let Some(baseline) = &baseline
        && let Err(mismatch) = same_shape(&report, baseline)
    {
        eprintln!("{mismatch}");
        std::process::exit(2);
    }

    println!("== {} fake agents", options.agents);
    let home = TestHome::new("stress");
    home.add_custom_cli_with("flood", &test_binaries().fakecli, &["--flood"]);
    let (agents, started) = start(&home, options.agents);
    report["start"] = started;
    // Idle once the starts have settled: their actors' timers still fire for a while after them.
    std::thread::sleep(secs(40));
    report["idle"] = idle(&home);
    let mut guest =
        McpTestClient::open_guest(&home, "claude", &[("CLAUDE_CODE_SESSION_ID", "stress")]);
    report["messages"] = message_everyone(&home, &mut guest, &agents, "load");
    let (quiet, _) = start_many(&home, 1, "quiet", &["fake"]);
    let quiet = &quiet[0].0;
    std::thread::sleep(secs(1));
    report["keys"] = key_latency(&home, quiet, 50);
    if options.flooders > 0 {
        println!("== while {} more agents print", options.flooders);
        start_many(&home, options.flooders, "flood", &["flood"]);
        std::thread::sleep(secs(3));
        let daemon = daemon(&home);
        report["flood"] = json!({ "daemon_cpu_percent": cpu_percent(daemon, secs(8)) });
        report["flood"]["keys"] = key_latency(&home, quiet, 50);
        report["flood"]["messages"] = message_everyone(&home, &mut guest, &agents, "busy");
        report["flood"]["daemon_mb"] = json!(memory_mb(daemon));
        println!("flood: {}", report["flood"]);
    }
    drop(guest);
    drop(home);

    if options.large > 0 {
        println!("== {} fake agents", options.large);
        let home = TestHome::new("stresslarge");
        let (agents, started) = start(&home, options.large);
        std::thread::sleep(secs(5));
        let mut large = json!({ "start": started, "idle": idle(&home) });
        let mut guest =
            McpTestClient::open_guest(&home, "claude", &[("CLAUDE_CODE_SESSION_ID", "stress")]);
        large["messages"] = message_everyone(&home, &mut guest, &agents, "large");
        report["large_run"] = large;
    }

    println!("\n== D6.7 targets");
    let mut failed: Vec<String> = Vec::new();
    let at = |pointer: &str| {
        report
            .pointer(pointer)
            .and_then(Value::as_f64)
            .unwrap_or(f64::NAN)
    };
    let every = |pointer: &str, count: usize| {
        let part = &report.pointer(pointer).cloned().unwrap_or_default();
        part["succeeded"] == count && part["submitted"] == count
    };
    check(
        &format!("{} agents started and drew their input", options.agents),
        report["start"]["all_ready"] == true,
        &mut failed,
    );
    check(
        "every message sent and submitted",
        every("/messages", options.agents),
        &mut failed,
    );
    verdict(
        "message p95",
        at("/messages/latency_ms/p95"),
        1000.0,
        "ms",
        &mut failed,
    );
    verdict(
        "keystroke echo p95",
        at("/keys/p95"),
        16.0,
        "ms",
        &mut failed,
    );
    verdict(
        "idle daemon CPU",
        at("/idle/daemon_cpu_percent"),
        1.0,
        "%",
        &mut failed,
    );
    verdict(
        "idle daemon memory",
        at("/idle/daemon_mb"),
        300.0,
        "MB",
        &mut failed,
    );
    if options.flooders > 0 {
        let flooders = options.flooders;
        check(
            &format!("every message sent and submitted while {flooders} print"),
            every("/flood/messages", options.agents),
            &mut failed,
        );
        verdict(
            &format!("message p95 while {flooders} print"),
            at("/flood/messages/latency_ms/p95"),
            1000.0,
            "ms",
            &mut failed,
        );
        verdict(
            &format!("keystroke echo p95 while {flooders} print"),
            at("/flood/keys/p95"),
            16.0,
            "ms",
            &mut failed,
        );
    }
    if options.large > 0 {
        let large = options.large;
        check(
            &format!("{large} agents started and drew their input"),
            report["large_run"]["start"]["all_ready"] == true,
            &mut failed,
        );
        check(
            &format!("every message sent and submitted at {large}"),
            every("/large_run/messages", large),
            &mut failed,
        );
        verdict(
            &format!("daemon memory at {large} agents"),
            at("/large_run/idle/daemon_mb"),
            1536.0,
            "MB",
            &mut failed,
        );
    }
    if let Some(baseline) = &baseline {
        match compare(&report, baseline) {
            Ok(worse) => failed.extend(worse),
            Err(mismatch) => {
                eprintln!("\n{mismatch}");
                std::process::exit(2);
            }
        }
    }
    report["failed"] = json!(failed);
    if let Some(path) = &options.json {
        std::fs::write(path, serde_json::to_string_pretty(&report).unwrap())
            .expect("the report is written");
        println!("\nreport written to {path}");
    }
    if !failed.is_empty() {
        eprintln!("\nFAILED:");
        for failure in &failed {
            eprintln!("  {failure}");
        }
        std::process::exit(1);
    }
}

/// A process's own memory in MB: its private bytes, which Windows counts as its commit charge.
#[cfg(windows)]
fn memory_mb(pid: i32) -> f64 {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION;
    windows::with_process(pid, PROCESS_QUERY_LIMITED_INFORMATION, |process| {
        // SAFETY: the counters are plain data, written by the call within their size.
        let mut counters: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        counters.cb = size;
        // SAFETY: the handle is open, and the counters have the size given.
        let ok = unsafe {
            GetProcessMemoryInfo(
                process,
                (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
                size,
            )
        };
        (ok != 0).then(|| counters.PrivateUsage as f64 / (1024.0 * 1024.0))
    })
    .flatten()
    .unwrap_or(f64::NAN)
}

/// The CPU time a process has used, user and kernel, in seconds.
#[cfg(windows)]
fn cpu_seconds(pid: i32) -> f64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let ticks =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    windows::with_process(pid, PROCESS_QUERY_LIMITED_INFORMATION, |process| {
        // SAFETY: FILETIMEs are plain data, written by the call.
        let mut times: [FILETIME; 4] = unsafe { std::mem::zeroed() };
        let [created, exited, kernel, user] = &mut times;
        // SAFETY: the handle is open, and each time is a valid FILETIME.
        let ok = unsafe { GetProcessTimes(process, created, exited, kernel, user) };
        (ok != 0).then(|| (ticks(times[2]) + ticks(times[3])) as f64 / 10_000_000.0)
    })
    .flatten()
    .unwrap_or(f64::NAN)
}

/// How many threads a process runs, from a Toolhelp snapshot.
#[cfg(windows)]
fn threads(pid: i32) -> usize {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    // SAFETY: the snapshot is checked and closed; each entry has its size set, as the calls require.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return 0;
        }
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut count = 0;
        let mut more = Thread32First(snapshot, &mut entry) != 0;
        while more {
            if entry.th32OwnerProcessID == pid as u32 {
                count += 1;
            }
            more = Thread32Next(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
        count
    }
}

/// Keystroke echo through `facade attach`, in a pseudo console as the person's terminal gives
/// one: each key written to the attach's terminal, timed until it comes back.
#[cfg(windows)]
fn key_latency(home: &TestHome, agent: &str, keys: usize) -> Value {
    let mut term = TestTerminal::spawn(
        home.command(&test_binaries().facade)
            .args(["attach", agent]),
        100,
        30,
    );
    std::thread::sleep(Duration::from_millis(1500));
    let mut times = Vec::new();
    for k in 0..keys {
        let key = b'a' + (k % 26) as u8;
        let from = term.output_len();
        let began = Instant::now();
        term.send(&[key]);
        // Woken as the echo arrives: a wait by sleeps would add Windows' 15.6 ms timer tick.
        term.wait_for_bytes(from, &[key], secs(2));
        times.push(began.elapsed().as_secs_f64() * 1000.0);
        if k % 13 == 12 {
            term.send(b"\r");
            // The daemon holds the Enter, and keys typed after it, until the CLI can take input:
            // the next timed key waits that out.
            std::thread::sleep(Duration::from_millis(200));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // Ctrl-] detaches.
    term.send(b"\x1d");
    let _ = term.wait_exit(Duration::from_millis(300));
    drop(term);
    let report = summary(times);
    println!("keystroke echo: {report}");
    report
}

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Threading::OpenProcess;

    /// What `read` gives of process `pid` opened for `access`; None where it cannot be opened.
    pub fn with_process<T>(pid: i32, access: u32, read: impl FnOnce(HANDLE) -> T) -> Option<T> {
        // SAFETY: OpenProcess has no memory-safety preconditions; the handle is closed after use.
        let process = unsafe { OpenProcess(access, 0, pid as u32) };
        if process.is_null() {
            return None;
        }
        let read = read(process);
        // SAFETY: the handle was opened above and is closed once.
        unsafe { CloseHandle(process) };
        Some(read)
    }
}
