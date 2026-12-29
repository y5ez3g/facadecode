//! The fleet report of recorded runs (FW-256). In the first, a driver agent started 11 agents of
//! different CLIs, asked each "What is 1+1?" and stopped them all. Its sample holds the store rows,
//! the daemon's log lines about them, the keeper's log lines during the run, the driver's
//! stop_agent calls from its session record and one agent's screen log, with machine names and
//! paths replaced.
//! No guard watched that run: the guard's log, with Windows line endings, comes from a later run on
//! Windows.

use std::fs;
use std::path::Path;
use std::process::Command;

use facade_scenarios::serde_json::{self, Value, json};
use facade_scenarios::*;

const SAMPLE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fleet-report");

/// A list of the processes left after a run on macOS, in the form the report reads. a29's recorded
/// PID still runs a process that started while a29 lived. a26's PID now belongs to a process that
/// started after a26 ended, so a26 left nothing. One other process still has the test folder as its
/// folder.
const LEFTOVERS: &str = "recorded CLI processes of mac-probe-n-*:
  a24 pid 62882 exit 2026-12-05T06:16:25.694Z: gone
  a26 pid 63098 birth - exit 2026-12-05T06:16:29.706Z: a process with this PID runs, started Fri Dec  4 22:20:00 2026 (epoch 1796451600.0) /usr/libexec/mdworker_shared
  a29 pid 63378 birth - exit 2026-12-05T06:16:36.333Z: a process with this PID runs, started Fri Dec  4 22:14:45 2026 (epoch 1796451285.0) node pi
processes with the test working folder as their folder (driver 62705 and its tree left out):
  pid 64321 ppid 1 Fri Dec  4 22:15:02 2026 node pi
done
";

#[test]
fn the_fleet_report_reads_and_classifies_each_agent_of_a_recorded_run() {
    let home = TestHome::new("fleet-report");
    let run = home.path.join("run");
    let copy = run.join("copy");
    for folder in ["db", "logs", "screens/a32"] {
        fs::create_dir_all(copy.join(folder)).unwrap();
    }
    let sample = Path::new(SAMPLE);
    rusqlite::Connection::open(copy.join("db/facade.db"))
        .unwrap()
        .execute_batch(&fs::read_to_string(sample.join("store.sql")).unwrap())
        .unwrap();
    for (from, to) in [
        ("daemon.log", copy.join("logs/daemon.log")),
        ("keeper.log", copy.join("logs/keeper.log")),
        ("driver.jsonl", copy.join("driver.jsonl")),
        ("guard.log", run.join("guard.log")),
    ] {
        fs::copy(sample.join(from), to).unwrap();
    }
    for file in ["current", "1.checkpoint", "1.log"] {
        fs::copy(
            sample.join("screens/a32").join(file),
            copy.join("screens/a32").join(file),
        )
        .unwrap();
    }
    fs::write(run.join("leftovers.txt"), LEFTOVERS).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_facade-stress"))
        .arg("--fleet-report")
        .arg(&run)
        .arg("mac-probe-n")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value =
        serde_json::from_str(&fs::read_to_string(run.join("report.json")).unwrap()).unwrap();

    let summary = &report["summary"];
    assert_eq!(summary["driver"], "a23");
    assert_eq!(summary["agents"], 11);
    assert_eq!(summary["start_prompts_delivered"], 10);
    assert_eq!(summary["asked"], 11);
    assert_eq!(summary["questions_delivered"], 10);
    assert_eq!(summary["replied"], 6);
    assert_eq!(summary["correct"], 6);
    assert_eq!(summary["ended"], 11);
    assert_eq!(summary["stopped_by_driver"], 11);
    assert_eq!(summary["in_error"], 2);
    assert_eq!(summary["notices"]["count"], 4);
    assert_eq!(
        summary["failures"],
        json!({"CLI": 3, "Facade": 2, "provider": 1})
    );

    let agents = report["agents"].as_array().unwrap();
    let agent = |id: &str| agents.iter().find(|agent| agent["id"] == id).unwrap();
    // Answered: its reply came back to the driver, and it was stopped.
    let claude = agent("a24");
    assert_eq!(claude["correct"], true);
    assert_eq!(claude["server_seconds"], 0.3);
    assert!(claude["failure"].is_null());
    // The driver called stop_agent for it 0.4 seconds before the store recorded its end; the first
    // stop was asked 20.2 seconds before the last agent ended.
    assert!((claude["stop_seconds"].as_f64().unwrap() - 0.402).abs() < 0.001);
    assert!((summary["stop_span_seconds"].as_f64().unwrap() - 20.206).abs() < 0.001);
    // Facade withdrew the Codex agent's start prompt and question, so the store keeps neither;
    // the daemon's log and the driver's notices tell of them.
    let codex = agent("a25");
    assert_eq!(codex["start_prompt"]["number"], 74);
    assert_eq!(codex["start_prompt"]["status"], "withdrawn");
    assert_eq!(codex["question"]["number"], 96);
    assert_eq!(codex["question"]["status"], "withdrawn");
    assert_eq!(codex["failure"]["side"], "Facade");
    // The Kiro agent sent no reply. Its screen, replayed from its log, says its monthly usage limit
    // was reached, so the provider's side failed, not the CLI.
    let kiro = agent("a32");
    assert_eq!(kiro["screen"], "rate limit");
    assert_eq!(kiro["failure"]["side"], "provider");
    // The pi agent answered, but its recorded CLI process outlived its end: Facade's side. The agy
    // agent's PID belongs to a later process, which is not one it left.
    let pi = agent("a29");
    assert_eq!(pi["correct"], true);
    assert_eq!(pi["failure"]["side"], "Facade");
    assert!(agent("a26")["left"].is_null());
    assert_eq!(summary["left_processes"], 1);
    assert_eq!(summary["other_processes_left"], 1);

    // The daemon's and keeper's warnings and errors during the run, by kind.
    let logs = &summary["logs"];
    assert_eq!(logs["daemon"]["warn"], 5);
    assert_eq!(logs["daemon"]["error"], 0);
    assert_eq!(logs["keeper"]["warn"], 1);
    assert_eq!(logs["keeper"]["error"], 0);
    assert_eq!(
        logs["keeper"]["kinds"][0][0],
        "warn: run aN: could not send SIGKILL: Operation not permitted (os error N)"
    );
    // The machine's peaks from the guard's samples.
    let machine = &summary["machine"];
    assert_eq!(machine["max"]["cpu"], 16.0);
    assert_eq!(machine["min"]["free_mb"], 32633.0);
    assert_eq!(machine["min"]["free_mb_pct"], 79.9);

    let table = fs::read_to_string(run.join("report.md")).unwrap();
    assert!(table.contains("| a25 | mac-probe-n-codex |"), "{table}");
    assert!(
        table.contains("CPU busy peak 16%, free memory lowest 32633 MB (79.9%)"),
        "{table}"
    );
}

/// A run whose driver ran on another machine: the driver on mac-1 started pi agents on win-1 over
/// Facade's network. win-1's store holds the agents and the driver's messages to them, and mac-1's
/// store, copied to `driver/db/`, holds the driver and the replies it received. IDs repeat between
/// machines: wnet-pi-032 on win-1 has the driver's own ID, a77, and win-1's daemon log names the
/// driver by that ID too.
#[test]
fn the_fleet_report_reads_a_run_whose_driver_ran_on_another_machine() {
    let home = TestHome::new("fleet-report-remote");
    let run = home.path.join("run");
    for folder in ["copy/db", "copy/logs", "driver/db"] {
        fs::create_dir_all(run.join(folder)).unwrap();
    }
    let sample = Path::new(SAMPLE).join("remote");
    for (sql, store) in [
        ("agents.sql", "copy/db/facade.db"),
        ("driver.sql", "driver/db/facade.db"),
    ] {
        rusqlite::Connection::open(run.join(store))
            .unwrap()
            .execute_batch(&fs::read_to_string(sample.join(sql)).unwrap())
            .unwrap();
    }
    for (from, to) in [
        ("daemon.log", "copy/logs/daemon.log"),
        ("driver.jsonl", "copy/driver.jsonl"),
    ] {
        fs::copy(sample.join(from), run.join(to)).unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_facade-stress"))
        .arg("--fleet-report")
        .arg(&run)
        .arg("wnet-pi")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value =
        serde_json::from_str(&fs::read_to_string(run.join("report.json")).unwrap()).unwrap();

    let summary = &report["summary"];
    assert_eq!(summary["driver"], "a77@mac-1");
    assert_eq!(summary["agents"], 4);
    assert_eq!(summary["start_prompts_delivered"], 4);
    assert_eq!(summary["questions_delivered"], 4);
    assert_eq!(summary["replied"], 3);
    assert_eq!(summary["correct"], 3);
    assert_eq!(summary["stopped_by_driver"], 4);
    assert_eq!(summary["failures"], json!({"CLI": 1}));
    // The first stop was asked 10.6 seconds before the last agent ended.
    assert!((summary["stop_span_seconds"].as_f64().unwrap() - 10.613).abs() < 0.001);

    let agents = report["agents"].as_array().unwrap();
    let agent = |name: &str| agents.iter().find(|agent| agent["name"] == name).unwrap();
    // The agent with the driver's ID: its own question, reply and stop, not the driver's.
    let same_id = agent("wnet-pi-032");
    assert_eq!(same_id["id"], "a77");
    assert_eq!(same_id["question"]["number"], 268);
    assert_eq!(same_id["correct"], true);
    assert_eq!(same_id["stopped_by_driver"], true);
    assert!((same_id["stop_seconds"].as_f64().unwrap() - 0.519).abs() < 0.001);
    assert!(same_id["failure"].is_null());
    // This agent answered, then sent the driver another message under the same question; its
    // first answer is its reply.
    let extra = agent("wnet-pi-009");
    assert_eq!(extra["reply"], "1+1 = 2");
    assert_eq!(extra["correct"], true);
    // This one got the question and answered on its own screen, not to the driver.
    let silent = agent("wnet-pi-004");
    assert_eq!(silent["question"]["status"], "success");
    assert!(silent["reply"].is_null());
    assert_eq!(silent["failure"]["side"], "CLI");
}
