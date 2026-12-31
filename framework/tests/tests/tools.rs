//! Tests for the tools and scripts that check Facade Framework, with one module per tool or script.

/// The fleet report of recorded runs (FW-256). In the first, a driver agent started 11 agents of
/// different CLIs, asked each "What is 1+1?" and stopped them all. Its sample holds the store rows,
/// the daemon's log lines about them, the keeper's log lines during the run, the driver's
/// stop_agent calls from its session record and one agent's screen log, with machine names and
/// paths replaced.
/// No guard watched that run: the guard's log, with Windows line endings, comes from a later run on
/// Windows.
mod fleet_report {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use facade_scenarios::serde_json::{self, Value, json};
    use facade_scenarios::*;

    const SAMPLE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fleet-report");

    /// A list of the processes left after a run on macOS, in the form the report reads. a29's
    /// recorded PID still runs a process that started while a29 lived. a26's PID now belongs to a
    /// process that started after a26 ended, so a26 left nothing. One other process still has the
    /// test folder as its folder.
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
        let read = || -> Value {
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
            serde_json::from_str(&fs::read_to_string(run.join("report.json")).unwrap()).unwrap()
        };
        let report = read();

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
        // The driver called stop_agent for it 0.4 seconds before the store recorded its end; the
        // first stop was asked 20.2 seconds before the last agent ended.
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
        // The Kiro agent sent no reply. Its screen, replayed from its log, says its monthly usage
        // limit was reached, so the provider's side failed, not the CLI.
        let kiro = agent("a32");
        assert_eq!(kiro["screen"], "rate limit");
        assert_eq!(kiro["failure"]["side"], "provider");
        // The pi agent answered, but its recorded CLI process outlived its end: Facade's side. The
        // agy agent's PID belongs to a later process, which is not one it left.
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

        // From 0.1.2 on, a failed start prompt is logged as any failed message is.
        let log = copy.join("logs/daemon.log");
        let recorded = fs::read_to_string(&log).unwrap();
        let since = recorded.replace(
            "#a25's start prompt, m74, was not delivered and was withdrawn: ",
            "#a23 m74 to #a25 failed (input_unknown): ",
        );
        assert_ne!(since, recorded);
        fs::write(&log, since).unwrap();
        let agents = read()["agents"].clone();
        let codex = (agents.as_array().unwrap().iter())
            .find(|agent| agent["id"] == "a25")
            .unwrap();
        assert_eq!(codex["start_prompt"]["number"], 74, "{codex}");
        assert_eq!(codex["start_prompt"]["status"], "withdrawn", "{codex}");
        assert_eq!(codex["question"]["number"], 96, "{codex}");
        assert_eq!(codex["failure"]["side"], "Facade", "{codex}");
    }

    /// A run whose driver ran on another machine: the driver on mac-1 started pi agents on win-1
    /// over Facade's network. win-1's store holds the agents and the driver's messages to them, and
    /// mac-1's store, copied to `driver/db/`, holds the driver and the replies it received. IDs
    /// repeat between machines: wnet-pi-032 on win-1 has the driver's own ID, a77, and win-1's
    /// daemon log names the driver by that ID too.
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
}

/// The flower suite (FW-253) on this machine alone: its gateway against a fake upstream, and a
/// whole run with test CLIs. No real CLI runs and no provider is called.
#[cfg(debug_assertions)]
mod flower {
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
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{body}"
        )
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
        fn start_with(
            home: &TestHome,
            upstream: u16,
            cap: u64,
            variables: &[(&str, &str)],
        ) -> Self {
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
        // The CLI hangs up while the provider is still sending. The provider serves one connection
        // at a time, so the next request is answered only after the gateway has given this one up.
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
        // The provider's incomplete reply ends the stream; its reason and output tokens are kept,
        // and the request's own output limit, here none.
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
        // The key file holds KEY; the variable's key, with the line end a shell may leave, goes to
        // the provider instead.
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
        // The test CLIs make no model calls: the upstreams are never reached. They need little
        // memory, and a small machine can sit under the default memory line, so the guard is off
        // unless a test sets a line.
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
        // Its variables' file is in a folder that does not exist, so this test CLI ends at its
        // start. The agent list shows active agents only: the seat leaves it as soon as its CLI
        // ends.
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
        let clis = json!({"claude": cli("1"), "codex": cli("start"), "opencode": cli("1"), "pi": cli("1")});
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
            outcome.starts_with("stopped early: the memory guard: ")
                && outcome.contains("the start"),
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
        for name in facade_drivers::catalog().shipping() {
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
        let summary: Value =
            serde_json::from_slice(&std::fs::read(out.join("summary.json")).unwrap_or_else(
                |error| panic!("{error}: {}\n{}", stdout(&output), stderr(&output)),
            ))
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
        // The suite spells its paths as facade_base::files::real_path does: on Windows without
        // `\\?\`.
        let root = facade_base::files::real_path(&root).unwrap();
        for index in 1..=8 {
            let stage = root.join("L8/seats").join(format!("seat-{index:03}"));
            let variables: Value =
                serde_json::from_slice(&std::fs::read(stage.join("observed.json")).unwrap())
                    .unwrap();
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
                facade_base::files::real_path(Path::new(
                    variables["FACADE_HOME"].as_str().unwrap()
                ))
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

    /// ENG-25: the fixture rejects the selected-version check after the real isolated daemon
    /// starts. It changes only this test's launcher, not a production failure switch.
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
                facade_base::programs::shell_word(&bins.facade.to_string_lossy()),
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
}

/// Native CPU and memory units measured against the test worker's own operating system counters.
mod process_sampler {
    use std::hint::black_box;
    use std::io::{self, BufRead, BufReader, Read, Write};
    use std::process::{Command, Stdio};
    use std::time::Instant;

    use facade_scenarios::{LOADED_TIMEOUT, perf};

    const WORKER: &str = "FACADE_SAMPLER_TEST_WORKER";

    const CASE: &str =
        "process_sampler::native_sampler_matches_the_workers_cpu_clock_and_memory_allocation";

    const CPU_SECONDS: f64 = 1.05;

    const MIB: usize = 1024 * 1024;

    const TOUCHED_MIB: usize = 32;

    #[derive(Clone, Copy)]
    struct Reference {
        cpu_seconds: f64,
        resident_mib: f64,
        commit_mib: Option<f64>,
    }

    #[test]
    fn native_sampler_matches_the_workers_cpu_clock_and_memory_allocation() {
        if std::env::var_os(WORKER).is_some() {
            run_worker();
            return;
        }

        let mut worker = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", CASE, "--nocapture"])
            .env(WORKER, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = worker.stdin.take().unwrap();
        let mut output = BufReader::new(worker.stdout.take().unwrap());
        let pid = worker.id() as i32;
        let mut roots = perf::ProcessRoots::default();
        roots.agent("worker", Ok(pid));
        let mut sampler = perf::ProcessSampler::default();

        let first = read_reference(&mut output, "sampler-ready ");
        let absolute_before = perf::cpu_seconds(pid);
        let (before_ns, before) = sampler.sample_registered(&roots).unwrap();
        input.write_all(b"+").unwrap();
        let second = read_reference(&mut output, "sampler-done ");
        let (after_ns, after) = sampler.sample_registered(&roots).unwrap();
        let absolute_after = perf::cpu_seconds(pid);
        // Closing the input releases the worker and its allocation, including after a test failure.
        drop(input);
        assert!(worker.wait().unwrap().success());

        let reference_cpu = second.cpu_seconds - first.cpu_seconds;
        let elapsed = (after_ns - before_ns) as f64 / 1e9;
        let sampled_cpu = after["cli_worker_cpu_percent"].as_f64().unwrap() / 100.0 * elapsed;
        let absolute_cpu = absolute_after - absolute_before;
        println!(
            "CPU seconds: system {reference_cpu:.6}, sampled {sampled_cpu:.6}, direct {absolute_cpu:.6}"
        );
        assert!(reference_cpu >= CPU_SECONDS);
        for measured in [sampled_cpu, absolute_cpu] {
            let difference = (measured / reference_cpu - 1.0).abs();
            assert!(
                difference < 0.1,
                "sampled {measured:.6} s, system {reference_cpu:.6} s"
            );
        }

        let expected = TOUCHED_MIB as f64;
        let measured = |part: &str| after[part].as_f64().unwrap() - before[part].as_f64().unwrap();
        let sampled_mib = measured("cli_worker_mb");
        let resident_mib = second.resident_mib - first.resident_mib;
        println!(
            "Memory increase: touched {expected:.3} MiB, sampled {sampled_mib:.3} MiB, resident {resident_mib:.3} MiB"
        );
        check_touched_memory(sampled_mib);
        check_touched_memory(resident_mib);
        if let (Some(before), Some(after)) = (first.commit_mib, second.commit_mib) {
            let sampled_commit = measured("cli_worker_commit_mb");
            let system_commit = after - before;
            println!(
                "Commit increase: sampled {sampled_commit:.3} MiB, system {system_commit:.3} MiB"
            );
            check_touched_memory(sampled_commit);
            check_touched_memory(system_commit);
        }
    }

    fn check_touched_memory(mib: f64) {
        // Resident memory can include the worker's page tables and unrelated runtime allocations.
        assert!(
            (mib - TOUCHED_MIB as f64).abs() < 8.0,
            "touched {TOUCHED_MIB} MiB, measured {mib:.3} MiB"
        );
    }

    fn run_worker() {
        let before = reference();
        report("sampler-ready", before);
        let mut signal = [0];
        io::stdin().read_exact(&mut signal).unwrap();
        let mut memory = vec![0u8; TOUCHED_MIB * MIB];
        for page in memory.chunks_mut(4096) {
            page[0] = 1;
        }
        black_box(&memory);

        let until = Instant::now() + LOADED_TIMEOUT;
        let mut state = 1u64;
        while cpu_clock() - before.cpu_seconds < CPU_SECONDS {
            assert!(
                Instant::now() < until,
                "the worker did not accumulate its CPU time"
            );
            for _ in 0..10_000 {
                state = black_box(state.wrapping_mul(33).wrapping_add(1));
            }
        }
        report("sampler-done", reference());
        // The parent takes its second snapshot while the memory remains resident.
        assert_eq!(io::stdin().read(&mut signal).unwrap(), 0);
        black_box(&memory);
    }

    fn report(marker: &str, sample: Reference) {
        println!(
            "{marker} {:.9} {:.9} {:.9}",
            sample.cpu_seconds,
            sample.resident_mib,
            sample.commit_mib.unwrap_or(f64::NAN)
        );
        io::stdout().flush().unwrap();
    }

    fn read_reference(output: &mut impl BufRead, marker: &str) -> Reference {
        for line in output.lines() {
            let line = line.unwrap();
            if let Some((_, counters)) = line.split_once(marker) {
                let mut values = counters
                    .split_whitespace()
                    .map(|value| value.parse::<f64>().unwrap());
                let cpu_seconds = values.next().unwrap();
                let resident_mib = values.next().unwrap();
                let commit = values.next().unwrap();
                return Reference {
                    cpu_seconds,
                    resident_mib,
                    commit_mib: commit.is_finite().then_some(commit),
                };
            }
        }
        panic!("the worker did not report {marker}");
    }

    #[cfg(unix)]
    fn usage() -> libc::rusage {
        // SAFETY: the record is plain data, and getrusage writes a record of this size.
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        // SAFETY: RUSAGE_SELF reads the current process into the given record.
        assert_eq!(unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) }, 0);
        usage
    }

    #[cfg(unix)]
    fn total_cpu(usage: &libc::rusage) -> f64 {
        let seconds = |part: libc::timeval| part.tv_sec as f64 + part.tv_usec as f64 / 1e6;
        seconds(usage.ru_utime) + seconds(usage.ru_stime)
    }

    #[cfg(unix)]
    fn cpu_clock() -> f64 {
        total_cpu(&usage())
    }

    #[cfg(unix)]
    fn reference() -> Reference {
        let usage = usage();
        Reference {
            cpu_seconds: total_cpu(&usage),
            resident_mib: resident_bytes(&usage) / MIB as f64,
            commit_mib: None,
        }
    }

    /// Use peak resident memory on macOS. On Linux, use current resident memory because the
    /// reported peak can reflect memory used by the process that started the worker.
    #[cfg(unix)]
    fn resident_bytes(usage: &libc::rusage) -> f64 {
        if cfg!(target_os = "macos") {
            return usage.ru_maxrss as f64;
        }
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let resident = status.lines().find_map(|line| line.strip_prefix("VmRSS:"));
        let kib = resident.and_then(|value| value.trim().strip_suffix(" kB"));
        kib.unwrap().parse::<f64>().unwrap() * 1024.0
    }

    #[cfg(windows)]
    fn cpu_clock() -> f64 {
        let cpu = perf::thread_cpu_seconds();
        assert!(cpu.is_finite());
        cpu
    }

    #[cfg(windows)]
    fn reference() -> Reference {
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;

        // SAFETY: the record is plain data and receives a current-process memory reading.
        let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of_val(&counters) as u32;
        counters.cb = size;
        // SAFETY: the pseudo handle and the sized record describe this process.
        let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
        assert_ne!(ok, 0);
        Reference {
            cpu_seconds: cpu_clock(),
            resident_mib: counters.WorkingSetSize as f64 / MIB as f64,
            commit_mib: Some(counters.PagefileUsage as f64 / MIB as f64),
        }
    }
}

/// H2 through three independent daemons and the scenario SSH fixture (MCP-11, MSG-44).
#[cfg(all(unix, debug_assertions))]
mod relay {
    use std::fs;
    use std::path::Path;
    use std::process::{Child, Stdio};

    use facade_scenarios::serde_json::{self, Value, json};
    use facade_scenarios::{
        LOADED_TIMEOUT, TestHome, install_machine_ssh, secs, stderr, test_binaries, wait_until,
    };

    #[derive(Default)]
    struct HeldLinks(Vec<Child>);

    impl Drop for HeldLinks {
        fn drop(&mut self) {
            for link in &mut self.0 {
                let _ = link.kill();
                let _ = link.wait();
            }
        }
    }

    #[test]
    fn relay_collects_confirmed_hops_in_all_six_zigzag_directions() {
        let roles = ["first", "second", "third"];
        let homes = roles.map(TestHome::new);
        let bins = test_binaries();
        let cluster: Vec<_> = roles.into_iter().zip(homes.iter()).collect();
        install_machine_ssh(&cluster, &bins.facade);
        let tool = Path::new(env!("CARGO_BIN_EXE_facade-stress"));
        let bin_dir = bins.facade.parent().unwrap();
        let mut site_files = Vec::new();
        let mut rtts = Vec::new();
        for (index, (role, home)) in cluster.iter().copied().enumerate() {
            let clis = ["relay-claude", "relay-codex", "relay-opencode", "relay-pi"]
            .map(|name| (name.into(), json!({
                "type": "fake", "program": bins.fakecli,
                "env": {"FAKECLI_RELAY": "1", "FAKECLI_STATUS": "1", "FAKECLI_TURN_MS": "125"},
            })))
            .into_iter()
            .collect::<serde_json::Map<String, Value>>();
            let settings = json!({"yolo": true, "clis": clis});
            fs::write(home.path.join("facade.json"), settings.to_string()).unwrap();
            home.run_facade_ok(&["daemon", "--detach"]);
            assert!(wait_until(secs(30), || home.hello_result().is_some()));
            let hello = home.hello_result().unwrap();
            let id = hello["machine_id"].as_str().unwrap().replace('-', "");
            home.run_facade_ok(&["machine", "rename", &id, role]);

            let routes = roles
                .into_iter()
                .skip(index + 1)
                .map(|peer| (peer.to_owned(), json!([tool, "--relay-ssh-echo"])))
                .collect::<serde_json::Map<String, Value>>();
            let site = json!({
                "role": role, "home": home.path, "workdir": home.project,
                "bin_dir": bin_dir, "ssh_rtt": routes,
            });
            let path = home.folder().join("station.json");
            fs::write(&path, site.to_string()).unwrap();
            site_files.push(path);
            rtts.push(routes);
        }
        let mut held = HeldLinks::default();
        for (from, to) in [(0, 1), (0, 2), (1, 2)] {
            homes[from].run_facade_ok(&[
                "machine",
                "add",
                "--home",
                homes[to].path.to_str().unwrap(),
                roles[to],
            ]);
            held.0.push(
                homes[from]
                    .command(&bins.facade)
                    .args(["machine", "connect", "--home"])
                    .arg(&homes[to].path)
                    .arg(roles[to])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap(),
            );
        }
        let sites: Vec<_> = (1..3)
            .map(|i| {
                json!({
                    "role": roles[i], "machine": roles[i], "workdir": homes[i].project,
                    "worker": [tool, "--relay-station", site_files[i]],
                })
            })
            .collect();
        let policy = json!({"sites": sites, "ssh_rtt": rtts[0]});
        let plan = homes[0].folder().join("zigzag.json");
        fs::write(&plan, policy.to_string()).unwrap();
        let out = homes[0].folder().join("result");
        let result = homes[0]
            .command(tool)
            .args([
                "--suite",
                "relay",
                "--role",
                roles[0],
                "--levels",
                "2",
                "--relay-seconds",
                "8",
                "--relay-idle-seconds",
                "2",
                "--ready-timeout",
                "30",
                "--home",
            ])
            .arg(&homes[0].path)
            .arg("--workdir")
            .arg(&homes[0].project)
            .arg("--bin-dir")
            .arg(bin_dir)
            .arg("--out")
            .arg(&out)
            .arg("--relay-zigzag")
            .arg(plan)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "zigzag failed: {}",
            stderr(&result)
        );
        let read = |name: &str| -> Value {
            serde_json::from_slice(&fs::read(out.join(name)).unwrap()).unwrap()
        };
        let report = read("relay-L2.json");
        assert_eq!(report["steps"].as_array().unwrap().len(), 6);
        assert_eq!(report["failed_or_withdrawn"], 0);
        assert_eq!(report["unsettled"], 0);
        let network = read("relay-network.json");
        assert_eq!(network.as_object().unwrap().len(), 6);
        assert_eq!(
            network["second-first"]["ssh_links"],
            network["first-second"]["ssh_links"]
        );
        assert_eq!(network["third-second"]["ssh_links"][0]["source"], "second");
        let summary = read("summary.json");
        let cells = summary["cells"].as_array().unwrap();
        for from in roles {
            for to in roles.into_iter().filter(|to| *to != from) {
                let metric = format!("relay.L2.delivery.{from}-{to}");
                assert!(
                    cells.iter().any(|cell| cell["cell"] == metric
                        && cell["t_ms"]["n"].as_u64().is_some_and(|n| n > 0)),
                    "missing {metric}"
                );
            }
        }
        for home in &homes {
            let db = rusqlite::Connection::open_with_flags(
                home.path.join("framework/facade.db"),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap();
            let left = || -> i64 {
                db.query_row(
                    "SELECT count(*) FROM agents WHERE exit_at IS NULL",
                    [],
                    |r| r.get(0),
                )
                .unwrap()
            };
            // `facade stop` returns once the stop is accepted. The daemon saves the exit later.
            assert!(
                wait_until(LOADED_TIMEOUT, || left() == 0),
                "{} agents have no saved exit",
                left()
            );
        }
    }
}

/// `scripts/test-all.sh` keeps the variables that tie Git to one repository out of the tests it
/// runs, as it keeps the inherited Facade Framework variables out (ENG-23), so that a test's Git
/// acts only on the repositories it makes, whatever process started the run.
#[cfg(unix)]
mod test_all_script {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::process::Command;

    use facade_scenarios::{TestHome, install_script, shell, write_executable};

    /// Stands in for `cargo test`: runs `git init` in a new folder of the run's `TMPDIR`, as the
    /// daemon's window-location tests do, then prints the result line that test-all.sh counts.
    const CARGO: &str = "#!/bin/sh\n\
                     mkdir \"$TMPDIR/made\" && cd \"$TMPDIR/made\" && git init -q || exit 1\n\
                     echo 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured'\n";

    /// Git's own list of the variables that tie a command to one repository.
    fn repository_variables() -> Vec<String> {
        let listed = Command::new("git")
            .args(["rev-parse", "--local-env-vars"])
            .output()
            .unwrap();
        assert!(listed.status.success(), "git rev-parse --local-env-vars");
        String::from_utf8(listed.stdout)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// A command with none of the repository variables this test inherited.
    fn without_repository_variables(program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        for name in repository_variables() {
            command.env_remove(name);
        }
        command
    }

    fn git(folder: &Path, args: &[&str]) {
        let status = without_repository_variables("git")
            .current_dir(folder)
            .args(["-c", "user.name=Facade Framework QA"])
            .args(["-c", "user.email=qa@example.invalid"])
            .args(["-c", "init.defaultBranch=main"])
            .args(["-c", "commit.gpgsign=false"])
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} in {}", folder.display());
    }

    /// `git rebase -x` in a linked worktree passes on that worktree's `GIT_DIR`, which does not end
    /// in `/.git`, and a `git init` that inherits it initializes that repository again as a bare
    /// one.
    #[test]
    fn a_test_s_git_init_leaves_the_repository_an_inherited_git_dir_names_unchanged() {
        let home = TestHome::new("test-all-git");
        let folder = home.folder();
        let main = folder.join("main");
        let worktree = folder.join("worktree");
        git(folder, &["init", "-q", "main"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "base"]);
        let path = worktree.to_str().unwrap();
        git(&main, &["worktree", "add", "-q", "-b", "worktree", path]);
        let git_dir = main.join(".git/worktrees/worktree");
        assert!(git_dir.join("commondir").is_file(), "{}", git_dir.display());

        // test-all.sh and the leftover check it runs sit in the worktree's framework/scripts, so
        // that the script's own Git calls find the temporary repository too.
        let scripts = worktree.join("framework/scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts");
        for name in ["test-all.sh", "leftovers.sh"] {
            let script = std::fs::File::open(source.join(name)).unwrap();
            write_executable(
                &scripts.join(name),
                script,
                std::fs::Permissions::from_mode(0o755),
            );
        }
        let cargo = folder.join("cargo");
        install_script(&cargo.join("bin"), "cargo", CARGO);

        let config = main.join(".git/config");
        let before = std::fs::read_to_string(&config).unwrap();
        let run = without_repository_variables(shell())
            .arg(scripts.join("test-all.sh"))
            .arg(folder.join("run.log"))
            .args(["--", "--lib"])
            .env("GIT_DIR", &git_dir)
            .env("CARGO_HOME", &cargo)
            .env("TMPDIR", folder)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "test-all.sh: {}\n{}{}",
            run.status,
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(&config).unwrap(),
            before,
            "the repository that GIT_DIR names"
        );
    }
}
