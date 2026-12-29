//! ENG-25: a failed cleanup operation must not abandon other owned identities or prove exit.
//! The operation replacements are local to these tests; successful operations use real watches.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, Stdio};

use anyhow::ensure;
use facade_scenarios::{TestHome, process_identity};

use super::super::flower::after_stop;
use super::*;

const WORKER: &str = "FACADE_FLOWER_CLEANUP_WORKER";
const READY: &str = "fw264-cleanup-worker-ready";

/// A fixture worker, also harmless when the enclosing unit suite runs this test normally.
#[test]
fn fw264_owned_cleanup_worker() -> Result<()> {
    if std::env::var_os(WORKER).is_some() {
        println!("{READY}");
        std::io::stdout().flush()?;
        std::io::stdin().read_to_end(&mut Vec::new())?;
    }
    Ok(())
}

struct Worker {
    child: Child,
    identity: ProcessIdentity,
}

impl Worker {
    fn start(home: &TestHome) -> Result<Self> {
        let name = concat!(module_path!(), "::fw264_owned_cleanup_worker")
            .split_once("::")
            .context("test crate prefix")?
            .1;
        let mut child = home
            .command(std::env::current_exe()?)
            .args(["--exact", name, "--nocapture"])
            .env(WORKER, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let ready = BufReader::new(child.stdout.as_mut().context("worker output")?)
            .lines()
            .any(|line| line.is_ok_and(|line| line.contains(READY)));
        let worker = Self {
            identity: process_identity(child.id() as i32),
            child,
        };
        ensure!(ready, "the owned fixture did not enter its input wait");
        Ok(worker)
    }

    fn key(&self) -> (u32, String) {
        (self.identity.pid, self.identity.birth.clone())
    }

    fn running(&mut self) -> Result<bool> {
        Ok(self.child.try_wait()?.is_none())
    }

    fn exit(&mut self) -> Result<()> {
        drop(self.child.stdin.take());
        ensure!(
            self.child.wait()?.success(),
            "the fixture did not exit normally"
        );
        Ok(())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn observe(workers: &[Worker]) -> Result<Processes> {
    let mut processes = Processes::default();
    for worker in workers {
        processes.remember(worker.identity.clone(), "fixture", None)?;
    }
    Ok(processes)
}

fn report(home: &TestHome, processes: &Processes, errors: Vec<String>) -> Result<Value> {
    let events = Events::create(&home.folder().join("events.jsonl"))?;
    let mut report = processes.report(&home.path, &events, 1)?;
    report["errors"] = json!(errors);
    Ok(report)
}

#[test]
fn fw264_force_errors_still_attempt_every_owned_identity() -> Result<()> {
    let home = TestHome::new("flower-force-error");
    let mut workers = (0..4)
        .map(|_| Worker::start(&home))
        .collect::<Result<Vec<_>>>()?;
    let mut control = Worker::start(&home)?;
    workers.sort_by_key(Worker::key);
    let mut processes = observe(&workers)?;
    let order: Vec<_> = processes.rows.keys().cloned().collect();
    let mut attempts = Vec::new();
    let error = processes
        .force_remaining_with(Instant::now(), |watch| {
            let identity = watch.identity();
            let key = (identity.pid, identity.birth.clone());
            attempts.push(key.clone());
            if key == order[0] {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "first-force-error",
                ));
            }
            if key == order[1] {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "second-identity-error",
                ));
            }
            force(watch)
        })
        .unwrap_err();
    let detail = format!("{error:#}");
    // This assertion distinguishes the original short-circuit loop from cleanup of every row.
    assert_eq!(attempts, order, "{detail}");
    assert!(
        detail.find("first-force-error") < detail.find("second-identity-error"),
        "{detail}"
    );
    for marker in ["first-force-error", "second-identity-error"] {
        assert_eq!(detail.matches(marker).count(), 1, "{detail}");
    }
    for worker in &workers[..2] {
        assert!(
            detail.contains(&worker.identity.pid.to_string()),
            "{detail}"
        );
        assert!(detail.contains(&worker.identity.birth), "{detail}");
    }
    for (index, worker) in workers.iter_mut().enumerate() {
        let row = &processes.rows[&worker.key()];
        if index < 2 {
            assert!(worker.running()?);
            assert!(row.watch.is_some() && row.exit_observed_at.is_none());
            assert!(!row.forced);
        } else {
            assert!(!worker.running()?);
            assert!(row.watch.is_none() && row.exit_observed_at.is_some());
            assert!(row.forced);
        }
    }
    assert!(control.running()?);
    let stop = report(&home, &processes, vec![detail])?;
    assert_eq!(stop["processes"], 4);
    assert_eq!(stop["forced"], 2);
    assert_eq!(stop["still_running"], 2);
    let unresolved = stop["unresolved"].as_array().unwrap();
    assert_eq!(unresolved.len(), 2);
    for (row, key) in unresolved.iter().zip(&order[..2]) {
        assert_eq!(row["pid"], key.0);
        assert_eq!(row["birth"], key.1);
    }
    assert!(after_stop(Ok(None), &stop).is_err());
    let events = fs::read_to_string(home.folder().join("events.jsonl"))?;
    let rows = events
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    assert_eq!(rows.len(), 4);
    for (row, key) in rows.iter().zip(&order) {
        assert_eq!(row["pid"], key.0);
        assert_eq!(row["birth"], key.1);
        assert_eq!(row["event"], "process");
    }
    Ok(())
}

#[test]
fn fw264_successful_force_request_with_a_survivor_is_failure() -> Result<()> {
    let home = TestHome::new("flower-force-survivor");
    let mut worker = Worker::start(&home)?;
    let mut control = Worker::start(&home)?;
    let mut processes = observe(std::slice::from_ref(&worker))?;
    let mut attempts = 0;
    let began = Instant::now();
    // A boundary fake: a successful request is not evidence that the process exited.
    let result = processes.force_remaining_with(began, |_| {
        attempts += 1;
        Ok(true)
    });
    assert_eq!(attempts, 1, "cleanup must not retry termination");
    assert!(
        began.elapsed() >= Duration::from_secs(5),
        "the existing final wait was shortened"
    );
    assert!(worker.running()? && control.running()?);
    let error = result.expect_err("an unconfirmed exit at the final deadline must fail");
    let detail = format!("{error:#}");
    assert!(
        detail.contains(&worker.identity.pid.to_string()),
        "{detail}"
    );
    assert!(detail.contains(&worker.identity.birth), "{detail}");
    let stop = report(&home, &processes, vec![detail])?;
    assert_eq!(stop["forced"], 1);
    assert_eq!(stop["still_running"], 1);
    assert_eq!(stop["unresolved"][0]["pid"], worker.identity.pid);
    assert_eq!(stop["unresolved"][0]["birth"], worker.identity.birth);
    assert!(after_stop(Ok(None), &stop).is_err());
    Ok(())
}

#[test]
fn fw264_query_error_keeps_its_watch_and_records_a_later_exit() -> Result<()> {
    let home = TestHome::new("flower-exit-query-error");
    let mut workers = (0..2)
        .map(|_| Worker::start(&home))
        .collect::<Result<Vec<_>>>()?;
    let mut control = Worker::start(&home)?;
    workers.sort_by_key(Worker::key);
    let mut processes = observe(&workers)?;
    let order: Vec<_> = processes.rows.keys().cloned().collect();
    workers[1].exit()?;
    let mut attempts = Vec::new();
    let error = processes
        .poll_exits_with(Some(Instant::now()), |watch| {
            let identity = watch.identity();
            let key = (identity.pid, identity.birth.clone());
            attempts.push(key.clone());
            if key == order[0] {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "first-query-error",
                ))
            } else {
                watch.ended()
            }
        })
        .unwrap_err();
    let detail = format!("{error:#}");
    assert_eq!(
        attempts, order,
        "a query error must not skip the later observation"
    );
    assert!(detail.contains("first-query-error"));
    assert!(
        detail.contains(&order[0].0.to_string()) && detail.contains(&order[0].1),
        "{detail}"
    );
    assert!(processes.rows[&order[0]].watch.is_some());
    assert!(processes.rows[&order[0]].exit_observed_at.is_none());
    assert!(processes.rows[&order[1]].watch.is_none());
    assert!(processes.rows[&order[1]].exit_observed_at.is_some());
    assert!(workers[0].running()? && control.running()?);
    let stop = report(&home, &processes, vec![detail])?;
    assert_eq!(stop["still_running"], 1);
    assert_eq!(stop["forced"], 0);
    assert_eq!(stop["unresolved"][0]["pid"], order[0].0);
    assert_eq!(stop["unresolved"][0]["birth"], order[0].1);
    assert!(after_stop(Ok(None), &stop).is_err());
    Ok(())
}

#[test]
fn fw264_stop_verdict_preserves_load_error_and_rejects_unresolved_exit() -> Result<()> {
    let home = TestHome::new("flower-stop-verdict");
    let mut worker = Worker::start(&home)?;
    let processes = observe(std::slice::from_ref(&worker))?;
    let mut stop = report(
        &home,
        &processes,
        vec!["first cleanup error".into(), "second cleanup error".into()],
    )?;
    let before = stop.clone();
    let error = after_stop(Err(anyhow::anyhow!("original load error")), &stop).unwrap_err();
    assert_eq!(error.to_string(), "original load error");
    assert_eq!(
        stop, before,
        "checking outcome must not discard cleanup evidence"
    );
    let error = after_stop(Ok(None), &stop).unwrap_err();
    assert!(error.to_string().contains("first cleanup error"));
    stop["errors"] = json!([]);
    assert_eq!(stop["still_running"], 1);
    assert!(worker.running()?);
    assert!(
        after_stop(Ok(None), &stop).is_err(),
        "a normal load with a survivor cannot complete"
    );
    let error = after_stop(Err(anyhow::anyhow!("original load error")), &stop).unwrap_err();
    assert_eq!(error.to_string(), "original load error");
    Ok(())
}
