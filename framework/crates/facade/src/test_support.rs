//! Shared helpers for rendering output at a fixed time and trimming padding from the last column.
//! On Unix, a helper returns a client whose daemon closed the connection after the `hello` reply.

use std::time::{Duration, SystemTime};

#[cfg(unix)]
use facade_base::api_v1::daemon_client::DaemonClient;

/// The one current time of a rendering: 2026-11-17 23:22:01 UTC.
pub(crate) fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_794_957_721)
}

/// Seconds before the rendering, in protocol time.
pub(crate) fn before(seconds: u64) -> String {
    facade_base::time::iso_time(now() - Duration::from_secs(seconds))
}

/// Remove the last column's padding from each line.
pub(crate) fn trimmed(text: &str) -> String {
    text.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A client whose daemon answered its hello and has since closed the connection.
#[cfg(unix)]
pub(crate) fn client_of_a_closed_daemon(name: &str) -> DaemonClient {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::os::unix::net::UnixListener;
    use std::time::Instant;

    use facade_base::api_v1::daemon;

    // A short path: a socket's must stay within 103 bytes.
    let folder = std::env::temp_dir().join(format!("facade-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir(&folder).unwrap();
    let socket = folder.join("d");
    let listener = UnixListener::bind(&socket).unwrap();
    let hello = daemon::HelloResult {
        api_version: daemon::SUPPORTED_API_VERSIONS[0],
        build: "0.1.0".into(),
        machine_id: "machine".into(),
        pid: 1,
        agent_count: 0,
        ops: Vec::new(),
        topics: Vec::new(),
        keeper: None,
        machine: None,
        project_restore_warnings: Vec::new(),
    };
    let (connected, close) = std::sync::mpsc::channel::<()>();
    let daemon_end = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        let request: serde_json::Value = serde_json::from_str(&line).unwrap();
        let answer = serde_json::json!({
            "jsonrpc": "2.0", "id": request["id"], "result": hello,
        });
        writeln!(stream, "{answer}").unwrap();
        let _ = close.recv();
    });
    let until = Instant::now() + Duration::from_secs(10);
    let client = DaemonClient::connect(&socket, until, &mut |_| true)
        .unwrap()
        .expect("the hello is answered");
    connected.send(()).unwrap();
    daemon_end.join().unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    client
}
