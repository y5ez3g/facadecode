//! The flower suite (FW-253) on this machine alone: its gateway against a fake upstream, and a
//! whole run with test CLIs. No real CLI runs and no provider is called.

#![cfg(debug_assertions)]

use std::io::{BufRead, BufReader, Lines, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use facade_scenarios::serde_json::{self, Value, json};
use facade_scenarios::{TestHome, stderr, stdout, test_binaries};

const GATEWAY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../scripts/perf/flower_gateway.py"
);
const KEY: &str = "sk-flower-test-5f0c2a91d7";
/// In a scripted reply, a pause of 100 ms before the rest is written.
const PAUSE: &str = "\u{0}";
const MODEL: &str = "flower-test-model";

/// Resolve before TestHome narrows PATH; Windows runners use their installed python.exe.
fn python() -> PathBuf {
    let name = if cfg!(windows) { "python" } else { "python3" };
    let path = std::env::var("PATH").ok();
    facade_base::programs::on_path(name, path.as_deref(), &std::env::current_dir().unwrap())
        .expect("the flower tests need an installed Python interpreter")
}

/// A provider on this machine: each connection gets the next scripted reply, and each request's
/// head is kept. It serves one connection at a time.
struct Upstream {
    port: u16,
    heads: Arc<Mutex<Vec<String>>>,
}

fn upstream(replies: Vec<String>) -> Upstream {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let heads = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&heads);
    std::thread::spawn(move || {
        for reply in replies {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
                head.push_str(&line);
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            seen.lock().unwrap().push(head);
            for (index, part) in reply.split(PAUSE).enumerate() {
                if index > 0 {
                    std::thread::sleep(Duration::from_millis(100));
                }
                if stream.write_all(part.as_bytes()).is_err() {
                    break;
                }
            }
        }
    });
    Upstream { port, heads }
}

fn stream(events: &[&str]) -> String {
    let body: String = events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect();
    format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{body}")
}

/// A Responses stream that pauses after its first event, then sends ten deltas 100 ms apart
/// before it completes.
fn slow_stream() -> String {
    let mut reply = stream(&[r#"{"type":"response.created"}"#]);
    reply.push_str(&PAUSE.repeat(3));
    for _ in 0..10 {
        reply.push_str("data: {\"type\":\"response.output_text.delta\",\"delta\":\"a\"}\n\n");
        reply.push_str(PAUSE);
    }
    reply.push_str("data: {\"type\":\"response.completed\"}\n\n");
    reply
}

fn answer(status: u16, body: &str) -> String {
    format!(
        "HTTP/1.1 {status} Answer\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )
}

struct Gateway {
    child: Child,
    input: Option<ChildStdin>,
    lines: Lines<BufReader<ChildStdout>>,
    port: u16,
}

impl Gateway {
    fn start(home: &TestHome, upstream: u16, cap: u64) -> Self {
        Self::start_with(home, upstream, cap, &[])
    }

    /// Starts the gateway with the key in its file, and these variables besides.
    fn start_with(home: &TestHome, upstream: u16, cap: u64, variables: &[(&str, &str)]) -> Self {
        let folder = home.folder();
        let key = folder.join("provider.key");
        std::fs::write(&key, format!("{KEY}\n")).unwrap();
        let mut child = home
            .command(python())
            .args(["-I", "-B", GATEWAY])
            .env("FACADE_FLOWER_KEY_FILE", &key)
            .env_remove("FACADE_FLOWER_KEY")
            .envs(variables.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        let base = format!("http://127.0.0.1:{upstream}");
        let config = json!({
            "anthropic": format!("{base}/apps/anthropic"),
            "openai": format!("{base}/compatible-mode/v1"),
            "model": MODEL, "request_cap": cap,
        });
        writeln!(input, "{config}").unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let ready: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        assert_eq!(ready["event"], "ready", "{ready}");
        Self {
            child,
            input: Some(input),
            port: ready["port"].as_u64().unwrap() as u16,
            lines,
        }
    }

    /// Posts to a seat's route and returns the status and the whole reply.
    fn post(&self, path: &str, model: &str) -> (u16, String) {
        self.post_body(path, json!({"model": model, "stream": true}))
    }

    /// Posts this body to a seat's route and returns the status and the whole reply.
    fn post_body(&self, path: &str, body: Value) -> (u16, String) {
        let body = body.to_string();
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        write!(
            stream,
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n\
             Authorization: Bearer flower-gateway\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        let status = reply
            .split(' ')
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or(0);
        (status, reply)
    }

    /// Posts to a seat's route and closes the connection once the reply's first event arrives.
    fn hang_up_after_first_event(&self, path: &str) {
        let body = json!({"model": MODEL, "stream": true}).to_string();
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        write!(
            stream,
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n\
             Authorization: Bearer flower-gateway\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut reply = Vec::new();
        let mut buffer = [0; 4096];
        while !String::from_utf8_lossy(&reply).contains("data: ") {
            let read = stream.read(&mut buffer).unwrap();
            assert!(read > 0, "the reply ended before its first event");
            reply.extend_from_slice(&buffer[..read]);
        }
    }

    /// Ends the gateway by ending its input, and returns everything else it wrote.
    fn finish(mut self) -> Vec<String> {
        drop(self.input.take());
        let lines: Vec<String> = self.lines.by_ref().map_while(Result::ok).collect();
        assert!(self.child.wait().unwrap().success());
        lines
    }
}

fn rows(lines: &[String], event: &str) -> Vec<Value> {
    lines
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["event"] == event)
        .collect()
}

#[test]
fn flower_gateway_meters_each_stream_and_forwards_only_the_plan_model() {
    let home = TestHome::new("flower-gateway");
    let provider = upstream(vec![
        slow_stream(),
        stream(&[r#"{"type":"message_start"}"#, r#"{"type":"message_stop"}"#]),
        stream(&[r#"{"choices":[{"delta":{"content":"a"}}]}"#]),
        stream(&[
            r#"{"type":"response.created"}"#,
            r#"{"type":"response.completed","error":null}"#,
        ]),
        stream(&[
            r#"{"type":"response.created"}"#,
            r#"{"type":"response.incomplete","response":{"incomplete_details":{"reason":"max_output_tokens"},"usage":{"output_tokens":57,"output_tokens_details":{"reasoning_tokens":55}}}}"#,
        ]),
    ]);
    let gateway = Gateway::start(&home, provider.port, 10);
    // The CLI hangs up while the provider is still sending. The provider serves one connection at
    // a time, so the next request is answered only after the gateway has given this one up.
    gateway.hang_up_after_first_event("/seat-007/codex/v1/responses");
    let claude_tools = json!([
        {"name": "Bash", "input_schema": {"type": "object"}},
        {"name": "mcp__facade__send_message", "input_schema": {"type": "object"}},
    ]);
    let codex_tools = json!([
        {"type": "function", "name": "shell", "parameters": {"type": "object"}},
        {"type": "web_search"},
    ]);
    let (status, reply) = gateway.post_body(
        "/seat-001/claude/v1/messages",
        json!({"model": MODEL, "stream": true, "tools": claude_tools}),
    );
    assert_eq!(status, 200, "{reply}");
    assert!(reply.contains("message_stop"), "{reply}");
    let (status, _) = gateway.post("/seat-002/opencode/v1/chat/completions", MODEL);
    assert_eq!(status, 200);
    let (status, _) = gateway.post_body(
        "/seat-003/codex/v1/responses",
        json!({"model": MODEL, "stream": true, "tools": codex_tools}),
    );
    assert_eq!(status, 200);
    let (status, reply) = gateway.post("/seat-004/pi/v1/chat/completions", "another-model");
    assert_eq!(status, 400, "{reply}");
    let (status, _) = gateway.post("/seat-005/claude/v1/responses", MODEL);
    assert_eq!(status, 404);
    // The same list from another Codex seat is not written again.
    let (status, _) = gateway.post_body(
        "/seat-006/codex/v1/responses",
        json!({"model": MODEL, "stream": true, "tools": codex_tools}),
    );
    assert_eq!(status, 200);
    let lines = gateway.finish();
    // Each CLI's list of tools, as it sent it, once.
    let tools = rows(&lines, "tools");
    assert_eq!(tools.len(), 2, "{tools:?}");
    assert_eq!(
        (&tools[0]["seat"], &tools[0]["names"], &tools[0]["tools"]),
        (
            &json!("seat-001"),
            &json!(["Bash", "mcp__facade__send_message"]),
            &claude_tools
        )
    );
    assert_eq!(
        (&tools[1]["profile"], &tools[1]["names"]),
        (&json!("codex"), &json!(["shell", "web_search"]))
    );
    // Each CLI's first list comes with its whole request.
    assert_eq!(
        tools[0]["request"],
        json!({"model": MODEL, "stream": true, "tools": claude_tools})
    );
    assert_eq!(tools[1]["request"]["tools"], codex_tools);
    assert!(lines.iter().all(|line| !line.contains(KEY)));
    let calls = rows(&lines, "request");
    let outcome = |seat: &str| {
        let row = calls.iter().find(|row| row["seat"] == seat).unwrap();
        (
            row["outcome"].clone(),
            row["sse_complete"].clone(),
            row["forwarded"].clone(),
        )
    };
    assert_eq!(
        outcome("seat-001"),
        (json!("complete"), json!(true), json!(true))
    );
    assert_eq!(
        outcome("seat-002"),
        (json!("stream_interrupted"), json!(false), json!(true))
    );
    assert_eq!(
        outcome("seat-003"),
        (json!("complete"), json!(true), json!(true))
    );
    assert_eq!(
        outcome("seat-004"),
        (json!("unexpected_model"), json!(null), json!(false))
    );
    // The provider's incomplete reply ends the stream; its reason and output tokens are kept, and
    // the request's own output limit, here none.
    assert_eq!(
        outcome("seat-006"),
        (json!("incomplete"), json!(false), json!(true))
    );
    let incomplete = calls.iter().find(|row| row["seat"] == "seat-006").unwrap();
    assert_eq!(incomplete["end_reason"], "max_output_tokens");
    assert_eq!(
        (
            &incomplete["output_tokens"],
            &incomplete["reasoning_tokens"]
        ),
        (&json!(57), &json!(55))
    );
    assert_eq!(incomplete["output_limit"], json!(null));
    // A stream the CLI closed first is not the provider's interruption.
    assert_eq!(
        outcome("seat-007"),
        (json!("client_closed"), json!(false), json!(true))
    );
    assert_eq!(calls.len(), 6, "{calls:?}");
    let heads = provider.heads.lock().unwrap().clone();
    let targets: Vec<_> = heads
        .iter()
        .map(|head| head.lines().next().unwrap().to_owned())
        .collect();
    assert_eq!(
        targets,
        [
            "POST /compatible-mode/v1/responses HTTP/1.1",
            "POST /apps/anthropic/v1/messages HTTP/1.1",
            "POST /compatible-mode/v1/chat/completions HTTP/1.1",
            "POST /compatible-mode/v1/responses HTTP/1.1",
            "POST /compatible-mode/v1/responses HTTP/1.1",
        ]
    );
    for head in &heads {
        let head = head.to_ascii_lowercase();
        assert!(head.contains(&format!(
            "authorization: bearer {}",
            KEY.to_ascii_lowercase()
        )));
        assert!(!head.contains("flower-gateway"));
    }
    assert!(
        heads[1]
            .to_ascii_lowercase()
            .contains(&format!("x-api-key: {}", KEY.to_ascii_lowercase()))
    );
}

#[test]
fn flower_gateway_stops_at_its_cap_and_at_the_first_rate_limit() {
    let home = TestHome::new("flower-gateway-stops");
    let provider = upstream(vec![stream(&["[DONE]"])]);
    let gateway = Gateway::start(&home, provider.port, 1);
    assert_eq!(
        gateway.post("/seat-001/pi/v1/chat/completions", MODEL).0,
        200
    );
    let (status, reply) = gateway.post("/seat-002/pi/v1/chat/completions", MODEL);
    assert_eq!(status, 503);
    assert!(reply.contains("request_cap"), "{reply}");
    let lines = gateway.finish();
    assert_eq!(rows(&lines, "halt")[0]["reason"], "request_cap");
    assert_eq!(rows(&lines, "request")[0]["outcome"], "complete");

    let limited = upstream(vec![answer(
        429,
        r#"{"error":{"code":"Throttling.RateQuota"}}"#,
    )]);
    let gateway = Gateway::start(&home, limited.port, 10);
    assert_eq!(gateway.post("/seat-001/codex/v1/responses", MODEL).0, 429);
    let (status, reply) = gateway.post("/seat-002/codex/v1/responses", MODEL);
    assert_eq!(status, 503);
    assert!(reply.contains("provider_rate_limit"), "{reply}");
    let lines = gateway.finish();
    assert_eq!(rows(&lines, "halt")[0]["reason"], "provider_rate_limit");
    assert_eq!(limited.heads.lock().unwrap().len(), 1);
}

#[test]
fn flower_gateway_takes_the_key_from_its_variable_before_the_file() {
    const VARIABLE_KEY: &str = "sk-flower-variable-8e41b07c3a";
    let home = TestHome::new("flower-gateway-variable");
    let provider = upstream(vec![stream(&["[DONE]"])]);
    // The key file holds KEY; the variable's key, with the line end a shell may leave, goes to the
    // provider instead.
    let variable = format!("{VARIABLE_KEY}\n");
    let gateway = Gateway::start_with(
        &home,
        provider.port,
        10,
        &[("FACADE_FLOWER_KEY", variable.as_str())],
    );
    assert_eq!(
        gateway.post("/seat-001/pi/v1/chat/completions", MODEL).0,
        200
    );
    let lines = gateway.finish();
    assert!(lines.iter().all(|line| !line.contains(VARIABLE_KEY)));
    let heads = provider.heads.lock().unwrap().clone();
    assert_eq!(heads.len(), 1);
    let head = heads[0].to_ascii_lowercase();
    assert!(
        head.contains(&format!(
            "authorization: bearer {}",
            VARIABLE_KEY.to_ascii_lowercase()
        )),
        "the provider did not get the variable's key"
    );
    assert!(!head.contains(&KEY.to_ascii_lowercase()));
}

/// One run of the suite with test CLIs, its plan's fields replaced by `changes`; returns the
/// program's output and the results folder.
fn run_suite(home: &TestHome, changes: Value) -> (std::process::Output, std::path::PathBuf) {
    run_suite_from(home, changes, test_binaries().facade.parent().unwrap(), &[])
}

/// One run of the suite with the programs in `package`, and these variables besides.
fn run_suite_from(
    home: &TestHome,
    changes: Value,
    package: &Path,
    variables: &[(&str, &str)],
) -> (std::process::Output, PathBuf) {
    let bins = test_binaries();
    let folder = home.folder();
    let key = folder.join("provider.key");
    std::fs::write(&key, KEY).unwrap();
    let test_cli = json!({
        "type": "fake", "program": bins.fakecli,
        "env": {"FAKECLI_FLOWER": "1", "FAKECLI_STATUS": "1", "FAKECLI_TURN_MS": "150"},
    });
    // The test CLIs make no model calls: the upstreams are never reached. They need little memory,
    // and a small machine can sit under the default memory line, so the guard is off unless a test
    // sets a line.
    let mut plan = json!({
        "agents": [4], "flowers": 3, "seconds": 8, "drain_seconds": 4, "sample_seconds": 1,
        "ready_seconds": 120, "stop_seconds": 60, "model": MODEL, "request_cap": 10, "seed": 7,
        "min_available_mb": 0, "python": python(),
        "upstreams": {"anthropic": "http://127.0.0.1:9/a", "openai": "http://127.0.0.1:9/v1"},
        "clis": {"claude": test_cli, "codex": test_cli, "opencode": test_cli, "pi": test_cli},
    });
    for (field, value) in changes.as_object().unwrap() {
        plan[field] = value.clone();
    }
    let plan_file = folder.join("plan.json");
    std::fs::write(&plan_file, plan.to_string()).unwrap();
    let out = folder.join("out");
    let output = home
        .command(env!("CARGO_BIN_EXE_facade-stress"))
        .args(["--suite", "flower", "--role", "test", "--flower"])
        .arg(&plan_file)
        .arg("--out")
        .arg(&out)
        .arg("--bin-dir")
        .arg(package)
        .env("FACADE_FLOWER_KEY_FILE", &key)
        .env_remove("FACADE_FLOWER_KEY")
        .env_remove("CARGO")
        .env("FLOWER_OWNER_CONFIG", "must-not-reach-a-seat")
        .envs(variables.iter().copied())
        .output()
        .unwrap();
    (output, out)
}

#[test]
fn flower_suite_accounts_for_every_pass_between_test_agents() {
    let home = TestHome::new("flower-suite");
    let (output, out) = run_suite(&home, json!({}));
    assert!(
        output.status.success(),
        "{}\n{}",
        stdout(&output),
        stderr(&output)
    );
    let read = |name: &str| std::fs::read_to_string(out.join(name)).unwrap();
    let summary: Value = serde_json::from_str(&read("summary.json")).unwrap();
    let level = &summary["levels"][0];
    assert_eq!(level["outcome"], "complete", "{level:#}");
    assert_eq!(level["start"]["ready"], 4);
    assert_eq!(level["start"]["ready_within_30_s"], 4);
    assert_eq!(
        level["mix"],
        json!({"claude": 1, "codex": 1, "opencode": 1, "pi": 1})
    );
    let deliveries = &level["deliveries"];
    assert_eq!(deliveries["seeds"], 3, "{deliveries:#}");
    assert_eq!(deliveries["seeds_confirmed"], 3, "{deliveries:#}");
    let facade = &deliveries["facade"];
    assert!(facade["confirmed"].as_u64().unwrap() >= 3, "{deliveries:#}");
    for count in [
        "lost",
        "misdelivered",
        "missing_store_receipt",
        "missing_admission_log",
        "mismatched_admission",
        "duplicate_admissions",
        "invalid_latency",
    ] {
        assert_eq!(facade[count], 0, "{count}: {deliveries:#}");
    }
    assert_eq!(deliveries["model"]["non_flower_sends"], 0, "{deliveries:#}");
    assert_eq!(deliveries["model"]["made_up_sends"], 0, "{deliveries:#}");
    assert_eq!(deliveries["stopped"], json!([]), "{deliveries:#}");
    assert_eq!(deliveries["moving_share"], 1.0, "{deliveries:#}");
    assert_eq!(deliveries["model"]["self_sends"], 0, "{deliveries:#}");
    assert!(deliveries["handoff_ms"]["p50"].as_f64().unwrap() > 0.0);
    let stop = &level["stop"];
    assert_eq!(stop["errors"], json!([]), "{stop:#}");
    assert_eq!(stop["forced"], 0, "{stop:#}");
    assert_eq!(stop["still_running"], 0, "{stop:#}");
    assert_eq!(stop["seats_without_receipt"], 0, "{stop:#}");
    assert!(
        stop["last_seat_process_seconds"].as_f64().is_some(),
        "{stop:#}"
    );
    assert!(level["resources"]["samples"].as_u64().unwrap() > 0);
    assert_eq!(level["gateway"]["requests"], 0);

    let text = read("summary.txt");
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), 4, "{text}");
    for (line, opening) in lines
        .iter()
        .zip(["Ran: ", "Looked for: ", "Finished: ", "Result: "])
    {
        assert!(line.starts_with(opening), "{text}");
    }
    let table = read("table.md");
    assert!(
        table.starts_with("| Environment | Scenario | Metric | Value |\n"),
        "{table}"
    );
    assert!(
        table.lines().all(|row| row.matches(" | ").count() == 3),
        "{table}"
    );
    let events = read("events.jsonl");
    // FW-265: load and drain admissions retain separate, exhaustive totals.
    for (phase, report) in [("load", "facade"), ("drain", "drain_facade")] {
        let admitted = events
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|row| row["event"] == "delivery" && row["phase"] == phase)
            .filter(|row| {
                row["admissions"]
                    .as_array()
                    .is_some_and(|logs| !logs.is_empty())
            })
            .count();
        assert_eq!(
            deliveries[report]["admitted"], admitted,
            "{phase}: {deliveries:#}"
        );
    }
    let kinds: std::collections::HashSet<_> = events
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["event"].clone())
        .collect();
    for kind in ["delivery", "sample", "process"] {
        assert!(kinds.contains(&json!(kind)), "no {kind} event");
    }
    let manifest = read("manifest.json");
    assert!(!manifest.contains(KEY) && !events.contains(KEY) && !text.contains(KEY));
}

#[test]
fn flower_suite_times_the_start_alone_when_the_plan_says_start_only() {
    let home = TestHome::new("flower-start-only");
    let (output, out) = run_suite(&home, json!({"start_only": true}));
    assert!(
        output.status.success(),
        "{}\n{}",
        stdout(&output),
        stderr(&output)
    );
    let read = |name: &str| std::fs::read_to_string(out.join(name)).unwrap();
    let summary: Value = serde_json::from_str(&read("summary.json")).unwrap();
    let level = &summary["levels"][0];
    assert_eq!(level["outcome"], "complete", "{level:#}");
    let start = &level["start"];
    assert_eq!(start["ready"], 4, "{start:#}");
    assert_eq!(start["ready_within_30_s"], 4, "{start:#}");
    assert_eq!(start["ready_within_30_s_of_process_start"], 4, "{start:#}");
    let request = &start["request_to_ready_s"];
    let process = &start["process_to_ready_s"];
    assert_eq!(
        (&request["n"], &process["n"]),
        (&json!(4), &json!(4)),
        "{start:#}"
    );
    // The CLI starts after the request: its clock leaves that time out, to the millisecond.
    let max = |distribution: &Value| distribution["max"].as_f64().unwrap();
    assert!(
        max(process) > 0.0 && max(process) <= max(request) + 0.002,
        "{start:#}"
    );
    let most = start["most_starting_at_once"].as_u64().unwrap();
    assert!((1..=4).contains(&most), "{start:#}");
    assert_eq!(
        start["errors_before_ready"],
        json!({
            "seats": 0, "by_cli": {"claude": 0, "codex": 0, "opencode": 0, "pi": 0},
            "words": {}, "first": [],
        })
    );
    assert_eq!(start["by_cli"]["codex"]["ready"], 1, "{start:#}");
    assert!(level.get("opening").is_none() && level.get("deliveries").is_none());
    assert_eq!(level["gateway"]["requests"], 0);
    let stop = &level["stop"];
    assert_eq!(stop["errors"], json!([]), "{stop:#}");
    assert_eq!(stop["forced"], 0, "{stop:#}");
    assert_eq!(stop["still_running"], 0, "{stop:#}");

    let text = read("summary.txt");
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), 4, "{text}");
    assert!(
        lines[0].starts_with("Ran: the start test of ")
            && lines[0]
                .contains(": 4 agents (1 claude, 1 codex, 1 opencode, 1 pi) started at once.")
            && lines[1].starts_with("Looked for: how long that many CLIs take to be ready"),
        "{text}"
    );
    let table = read("table.md");
    assert!(
        table.contains(
            "| Seats in Error before ready, per CLI | 0 (claude 0, codex 0, opencode 0, pi 0) |"
        ),
        "{table}"
    );
    assert!(!table.contains("Messages to the agents"), "{table}");
    assert!(
        table.lines().all(|row| row.matches(" | ").count() == 3),
        "{table}"
    );
}

#[test]
fn flower_suite_names_a_seat_whose_cli_ended_before_it_was_ready() {
    let home = TestHome::new("flower-ended");
    let bins = test_binaries();
    let test_cli = json!({
        "type": "fake", "program": bins.fakecli,
        "env": {"FAKECLI_FLOWER": "1", "FAKECLI_STATUS": "1", "FAKECLI_TURN_MS": "150"},
    });
    // Its variables' file is in a folder that does not exist, so this test CLI ends at its start.
    // The agent list shows active agents only: the seat leaves it as soon as its CLI ends.
    let ending = json!({
        "type": "fake", "program": bins.fakecli,
        "env": {
            "FAKECLI_STATUS": "1",
            "FAKECLI_ENV": home.folder().join("missing").join("observed.json"),
            "FAKECLI_ENV_KEYS": "HOME",
        },
    });
    let (output, out) = run_suite(
        &home,
        json!({
            "start_only": true,
            "clis": {"claude": ending, "codex": test_cli, "opencode": test_cli, "pi": test_cli},
        }),
    );
    assert!(!output.status.success(), "{}", stdout(&output));
    let summary: Value =
        serde_json::from_slice(&std::fs::read(out.join("summary.json")).unwrap()).unwrap();
    let outcome = summary["levels"][0]["outcome"].as_str().unwrap();
    assert!(
        outcome.starts_with("failed: seat-")
            && outcome.contains(" (claude) was ended")
            && outcome.ends_with(" before it was ready"),
        "{outcome}"
    );
    assert!(
        home.processes().is_empty(),
        "the run left owned processes behind"
    );
}

#[test]
fn flower_suite_is_inconclusive_when_a_seat_sends_during_the_opening() {
    // The Codex seat makes up a flower in the opening, as a model did on a real run; the others
    // would pass it on. The level stops before its load.
    let home = TestHome::new("flower-opening-send");
    let bins = test_binaries();
    let cli = |mode: &str| {
        json!({
            "type": "fake", "program": bins.fakecli,
            "env": {"FAKECLI_FLOWER": mode, "FAKECLI_STATUS": "1", "FAKECLI_TURN_MS": "150"},
        })
    };
    let clis =
        json!({"claude": cli("1"), "codex": cli("start"), "opencode": cli("1"), "pi": cli("1")});
    let (output, out) = run_suite(&home, json!({ "clis": clis }));
    assert_eq!(output.status.code(), Some(1), "{}", stdout(&output));
    let summary = std::fs::read_to_string(out.join("summary.json")).unwrap();
    let summary: Value = serde_json::from_str(&summary).unwrap();
    let level = &summary["levels"][0];
    let outcome = level["outcome"].as_str().unwrap();
    assert!(
        outcome.starts_with("inconclusive: seat-")
            && outcome.contains(" (codex) sent a message during the opening: FLOWER "),
        "{level:#}"
    );
    let stop = &level["stop"];
    assert_eq!(stop["errors"], json!([]), "{stop:#}");
    assert_eq!(stop["forced"], 0, "{stop:#}");
    assert_eq!(stop["still_running"], 0, "{stop:#}");
}

#[test]
fn flower_suite_stops_cleanly_at_its_memory_guard() {
    // A line above any machine's memory: the guard ends the level while the seats start.
    let home = TestHome::new("flower-guard");
    let (output, out) = run_suite(&home, json!({"min_available_mb": 1_u64 << 40}));
    assert_eq!(output.status.code(), Some(1), "{}", stdout(&output));
    let summary = std::fs::read_to_string(out.join("summary.json")).unwrap();
    let summary: Value = serde_json::from_str(&summary).unwrap();
    let level = &summary["levels"][0];
    let outcome = level["outcome"].as_str().unwrap();
    assert!(
        outcome.starts_with("stopped early: the memory guard: ") && outcome.contains("the start"),
        "{level:#}"
    );
    let stop = &level["stop"];
    assert_eq!(stop["errors"], json!([]), "{stop:#}");
    assert_eq!(stop["forced"], 0, "{stop:#}");
    assert_eq!(stop["still_running"], 0, "{stop:#}");
    assert_eq!(level["gateway"]["requests"], 0);
}

/// Two independent inboxes with the normal Facade SSH transport fixture. The workers share only
/// their controller and its gateway; each owns its own starts, process guard and evidence copy.
fn run_two_sites(guarded: Option<usize>) -> (Value, [TestHome; 2]) {
    let homes = [
        TestHome::new("flower-first"),
        TestHome::new("flower-second"),
    ];
    let bins = test_binaries();
    facade_scenarios::install_machine_ssh(
        &[("first", &homes[0]), ("second", &homes[1])],
        &bins.facade,
    );
    let test_cli = json!({"type": "fake", "program": bins.fakecli,
        "env": {"FAKECLI_FLOWER": "1", "FAKECLI_STATUS": "1",
            "FAKECLI_FLOWER_ORDERED": "1", "FAKECLI_TURN_MS": "150"}});
    let mut settings = serde_json::Map::new();
    for name in [
        "claude", "codex", "opencode", "pi", "agy", "muse", "devin", "grok", "kiro-cli", "qoder",
        "omp", "copilot", "kimi",
    ] {
        settings.insert(name.into(), json!({"enabled": false}));
    }
    for cli in ["claude", "codex", "opencode", "pi"] {
        settings.insert(format!("flower-{cli}"), test_cli.clone());
    }
    for (home, role) in homes.iter().zip(["first", "second"]) {
        std::fs::write(
            home.path.join("facade.json"),
            json!({"yolo": true, "clis": settings}).to_string(),
        )
        .unwrap();
        home.run_facade_ok(&["daemon", "--detach"]);
        assert!(facade_scenarios::wait_until(
            facade_scenarios::secs(30),
            || home.hello_result().is_some()
        ));
        let hello = home.hello_result().unwrap();
        let id = hello["machine_id"].as_str().unwrap().replace('-', "");
        home.run_facade_ok(&["machine", "rename", &id, role]);
    }
    let site = |index: usize, role: &str| {
        json!({"role": role,
        "root": homes[index].folder().join("station"), "home": homes[index].path,
        "bin_dir": bins.facade.parent().unwrap(), "seats": 4,
        "min_available_mb": if guarded == Some(index) {1_u64 << 40} else {0}})
    };
    let (output, out) = run_suite(
        &homes[0],
        json!({"agents": [8], "seconds": 12,
        "clis": {"claude": test_cli, "codex": test_cli, "opencode": test_cli, "pi": test_cli},
        "sites": {"local": site(0, "first"), "remote": site(1, "second"),
            "worker": [env!("CARGO_BIN_EXE_facade-stress"), "--flower-worker"], "connect": ["second"]}}),
    );
    // A fake CLI has no native real-CLI session: the two-site verdict must stay inconclusive,
    // even when all transport checks pass. Unit fixtures cover the known-native success case.
    assert_eq!(
        output.status.code(),
        Some(1),
        "{}\n{}",
        stdout(&output),
        stderr(&output)
    );
    let summary: Value = serde_json::from_slice(
        &std::fs::read(out.join("summary.json"))
            .unwrap_or_else(|error| panic!("{error}: {}\n{}", stdout(&output), stderr(&output))),
    )
    .unwrap();
    (summary["levels"][0].clone(), homes)
}

fn assert_two_clean_stops(level: &Value, homes: &[TestHome; 2]) {
    assert_eq!(level["sites"].as_array().unwrap().len(), 2, "{level:#}");
    for site in level["sites"].as_array().unwrap() {
        let stop = &site["stop"];
        assert_eq!(stop["errors"], json!([]), "{site:#}");
        assert_eq!(stop["forced"], 0, "{site:#}");
        assert_eq!(stop["still_running"], 0, "{site:#}");
        assert_eq!(stop["seats_without_receipt"], 0, "{site:#}");
    }
    for home in homes {
        let db = rusqlite::Connection::open_with_flags(
            home.path.join("framework/facade.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let active: i64 = db
            .query_row(
                "SELECT count(*) FROM agents WHERE exit_at IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(active, 0);
    }
}

#[test]
fn flower_two_sites_reconcile_overlapping_ids_and_both_cross_directions() {
    let (level, homes) = run_two_sites(None);
    assert_two_clean_stops(&level, &homes);
    let deliveries = &level["deliveries"];
    assert_eq!(deliveries["bidirectional"], true, "{level:#}");
    assert_eq!(deliveries["transport_clean"], true, "{deliveries:#}");
    assert_eq!(deliveries["route_mismatches"], json!([]), "{deliveries:#}");
    assert_eq!(deliveries["unresolved_routes"], json!([]), "{deliveries:#}");
    assert_eq!(deliveries["model"]["self_sends"], 0, "{deliveries:#}");
    assert_eq!(deliveries["model"]["made_up_sends"], 0, "{deliveries:#}");
    for direction in [
        "first->first",
        "first->second",
        "second->first",
        "second->second",
    ] {
        assert!(
            deliveries["directions"][direction]["confirmed"]
                .as_u64()
                .is_some_and(|n| n > 0),
            "{deliveries:#}"
        );
    }
    assert_eq!(deliveries["exactly_once"], false);
    assert!(
        deliveries["facade"]["native_unknown"]
            .as_u64()
            .is_some_and(|n| n > 0)
    );
    for home in &homes {
        assert!(home.folder().join("station/evidence/files.json").is_file());
    }
}

#[test]
fn flower_two_sites_stop_both_owned_shares_when_either_guard_fires() {
    for guarded in [0, 1] {
        let (level, homes) = run_two_sites(Some(guarded));
        assert!(
            level["outcome"].as_str().unwrap().contains("memory guard"),
            "{level:#}"
        );
        assert_two_clean_stops(&level, &homes);
        assert_eq!(level["gateway"]["requests"], 0);
    }
}

/// ENG-23: duplicate profiles must still give each native process its own writable state, and
/// the provider key reaches the gateway alone.
#[test]
fn flower_suite_isolates_each_seats_profile_and_temporary_paths() {
    let home = TestHome::new("flower-state");
    let fake = json!({
        "type": "fake", "program": test_binaries().fakecli,
        "env": {
            "FAKECLI_STATUS": "1", "FAKECLI_ENV": "${env:HOME}/observed.json",
            "FAKECLI_ENV_KEYS": "HOME,USERPROFILE,APPDATA,LOCALAPPDATA,ProgramData,TEMP,TMP,TMPDIR,FACADE_HOME,CLAUDE_CONFIG_DIR,CODEX_HOME,OPENCODE_CONFIG,XDG_DATA_HOME,PI_CODING_AGENT_DIR,SystemRoot,ComSpec,PATHEXT,FLOWER_OWNER_CONFIG,FACADE_FLOWER_KEY,FACADE_FLOWER_KEY_FILE"
        }
    });
    let root = home.folder().join("flower state");
    // The key comes in its variable alone: the key file does not exist, so the gateway starts
    // only if the suite hands it the variable.
    let missing = home.folder().join("no key file");
    let (output, out) = run_suite_from(
        &home,
        json!({
            "root": root, "agents": [8], "start_only": true,
            "clis": {"claude": fake, "codex": fake, "opencode": fake, "pi": fake},
        }),
        test_binaries().facade.parent().unwrap(),
        &[
            ("FACADE_FLOWER_KEY", KEY),
            ("FACADE_FLOWER_KEY_FILE", missing.to_str().unwrap()),
        ],
    );
    assert!(
        output.status.success(),
        "{}\n{}",
        stdout(&output),
        stderr(&output)
    );
    // The suite spells its paths as facade_base::files::real_path does: on Windows without `\\?\`.
    let root = facade_base::files::real_path(&root).unwrap();
    for index in 1..=8 {
        let stage = root.join("L8/seats").join(format!("seat-{index:03}"));
        let variables: Value =
            serde_json::from_slice(&std::fs::read(stage.join("observed.json")).unwrap()).unwrap();
        for passed in [
            "FACADE_FLOWER_KEY",
            "FACADE_FLOWER_KEY_FILE",
            "FLOWER_OWNER_CONFIG",
        ] {
            assert_eq!(
                variables[passed],
                Value::Null,
                "{passed} reached seat {index}"
            );
        }
        for key in ["HOME", "TEMP", "TMP", "TMPDIR"] {
            let path = Path::new(variables[key].as_str().unwrap());
            assert!(path.starts_with(&stage), "{key}: {variables:#}");
        }
        let expected = root.join("L8/home");
        assert_eq!(
            facade_base::files::real_path(Path::new(variables["FACADE_HOME"].as_str().unwrap()))
                .unwrap(),
            expected
        );
        #[cfg(windows)]
        {
            for key in ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "ProgramData"] {
                assert!(
                    Path::new(variables[key].as_str().unwrap()).starts_with(&stage),
                    "{key}: {variables:#}"
                );
            }
            for key in ["SystemRoot", "ComSpec", "PATHEXT"] {
                assert!(
                    !variables[key].as_str().unwrap().is_empty(),
                    "{key}: {variables:#}"
                );
            }
        }
        let key = [
            "CLAUDE_CONFIG_DIR",
            "CODEX_HOME",
            "OPENCODE_CONFIG",
            "PI_CODING_AGENT_DIR",
        ][(index - 1) % 4];
        assert!(
            Path::new(variables[key].as_str().unwrap()).starts_with(&stage),
            "{key}: {variables:#}"
        );
    }
    let summary: Value =
        serde_json::from_slice(&std::fs::read(out.join("summary.json")).unwrap()).unwrap();
    assert_eq!(summary["levels"][0]["stop"]["still_running"], 0);
    assert!(
        home.processes().is_empty(),
        "the run left owned processes behind"
    );
    // No file of the run holds the key: not its results, not the Facade home, not a seat's.
    for folder in [&out, &root] {
        let holding = files_holding(folder, KEY);
        assert!(holding.is_empty(), "the key is in {holding:?}");
    }
}

/// The files under `folder`, at any depth, that hold `needle`.
fn files_holding(folder: &Path, needle: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                folders.push(entry.path());
            } else if kind.is_file()
                && std::fs::read(entry.path()).is_ok_and(|bytes| {
                    bytes
                        .windows(needle.len())
                        .any(|window| window == needle.as_bytes())
                })
            {
                found.push(entry.path());
            }
        }
    }
    found
}

/// ENG-23: reject the daily home before a version probe or gateway creates writable state.
#[test]
fn flower_suite_rejects_a_daily_root_before_starting_any_program() {
    let home = TestHome::new("flower-root");
    let login = home.folder().join("fake login");
    let root = login.join(".facade/flower");
    std::fs::create_dir_all(&root).unwrap();
    let fake = json!({"type":"fake", "program":test_binaries().fakecli});
    let plan = json!({
        "agents":[4], "model":MODEL, "request_cap":10, "root":root,
        "python":home.folder().join("must-not-be-looked-up"),
        "upstreams":{"anthropic":"http://127.0.0.1:9/a", "openai":"http://127.0.0.1:9/v1"},
        "clis":{"claude":fake, "codex":fake, "opencode":fake, "pi":fake},
    });
    let file = home.folder().join("plan.json");
    std::fs::write(&file, plan.to_string()).unwrap();
    let out = home.folder().join("out");
    let output = home
        .command(env!("CARGO_BIN_EXE_facade-stress"))
        .args(["--suite", "flower", "--flower"])
        .arg(&file)
        .arg("--out")
        .arg(&out)
        .arg("--bin-dir")
        .arg(test_binaries().facade.parent().unwrap())
        .env("HOME", &login)
        .env("USERPROFILE", &login)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("flower needs a separate test root"),
        "{}",
        stderr(&output)
    );
    assert!(std::fs::read_dir(&root).unwrap().next().is_none());
    assert!(!out.join("manifest.json").exists());
    assert!(home.processes().is_empty());
}

/// ENG-25: a failed seat must not prevent the other accepted starts from being stopped.
#[test]
fn flower_suite_cleans_up_when_one_fake_program_is_missing() {
    let home = TestHome::new("flower-partial-start");
    let fake = json!({"type": "fake", "program": test_binaries().fakecli,
        "env": {"FAKECLI_STATUS": "1"}});
    let missing = json!({"type": "fake", "program": home.folder().join("absent-fake")});
    let (output, out) = run_suite(
        &home,
        json!({
            "start_only": true,
            "clis": {"claude": fake, "codex": missing, "opencode": fake, "pi": fake},
        }),
    );
    assert_eq!(output.status.code(), Some(1), "{}", stdout(&output));
    let summary: Value =
        serde_json::from_slice(&std::fs::read(out.join("summary.json")).unwrap()).unwrap();
    let level = &summary["levels"][0];
    assert!(
        level["outcome"].as_str().unwrap().starts_with("failed:"),
        "{level:#}"
    );
    assert!(
        level["stop"]["processes"].as_u64().unwrap() > 0,
        "{level:#}"
    );
    assert_eq!(level["stop"]["still_running"], 0, "{level:#}");
    assert_eq!(level["stop"]["errors"], json!([]), "{level:#}");
    assert!(
        home.processes().is_empty(),
        "the failed run left owned processes behind"
    );
}

/// ENG-25: the fixture rejects the selected-version check after the real isolated daemon starts.
/// It changes only this test's launcher, not a production failure switch.
#[test]
fn flower_suite_reports_and_cleans_services_when_host_validation_fails() {
    let home = TestHome::new("flower-host-error");
    let bins = test_binaries();
    let package = home.folder().join("package");
    facade_scenarios::install_script(
        &package,
        "facade",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then exit 7; fi\nexec {} \"$@\"\n",
            facade_rules::shell_word(&bins.facade.to_string_lossy()),
        ),
    );
    facade_scenarios::install_program(&package, "facade-mcp", &bins.mcp);
    #[cfg(windows)]
    {
        let conpty = package.join("conpty");
        std::fs::create_dir_all(&conpty).unwrap();
        for file in std::fs::read_dir(bins.facade.parent().unwrap().join("conpty")).unwrap() {
            let file = file.unwrap();
            std::fs::copy(file.path(), conpty.join(file.file_name())).unwrap();
        }
    }
    let (output, out) = run_suite_from(&home, json!({"start_only": true}), &package, &[]);
    assert_eq!(output.status.code(), Some(1), "{}", stdout(&output));
    let summary: Value =
        serde_json::from_slice(&std::fs::read(out.join("summary.json")).unwrap()).unwrap();
    let level = &summary["levels"][0];
    assert!(
        level["outcome"]
            .as_str()
            .unwrap()
            .contains("read the selected Facade package version"),
        "{level:#}"
    );
    assert!(
        level["stop"]["processes"]
            .as_u64()
            .is_some_and(|count| count >= 1),
        "{level:#}"
    );
    assert_eq!(level["stop"]["still_running"], 0, "{level:#}");
    assert_eq!(level["stop"]["errors"], json!([]), "{level:#}");
    assert_eq!(level["stop"]["exit_status"], Value::Null, "{level:#}");
    assert_eq!(level["gateway"]["requests"], 0, "{level:#}");
    assert!(level["resources"].is_object(), "{level:#}");
    assert!(
        home.processes().is_empty(),
        "the failed host left owned services behind"
    );
}
