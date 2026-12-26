//! The daemon protocol server: the socket, its connections and what travels on them. A connection
//! says `hello`, then calls operations and watches topics; a relay's connection carries MCP after
//! its hello. The server reads lines, decodes them, hands each to the [`Service`] and writes the
//! answers and watch changes back. What an operation or a topic does is the service's business.

mod connection;
mod lanes;
mod outbox;
mod relay;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use facade_base::api_v1::daemon::{
    AttachArgs, ClientKind, DaemonCall, DaemonWatch, HelloParams, HelloResult, MachineConnectArgs,
    MachineConnectResult, TerminalColors,
};
use facade_base::api_v1::{ApiVersion, ErrorBody, ErrorData, Size};
use facade_base::sockets::{DaemonListener, ServerReader, ServerSocket, ServerWriter};
use serde_json::Value;
use tokio::io::BufReader;
use tokio::sync::{mpsc, oneshot, watch};

use crate::Cancel;
use crate::lifecycle::RelayLink;

pub(crate) use outbox::{MAX_OUTBOX_BYTES, Outbox, OutboxRoom};

/// Who a connection is, as its hello settled it.
pub(crate) struct Client {
    pub(crate) kind: ClientKind,
    pub(crate) api_version: ApiVersion,
}

/// An ID shared by local and forwarded watches on this daemon.
pub(crate) fn next_viewer() -> u64 {
    static NEXT_VIEWER: AtomicU64 = AtomicU64::new(1);
    NEXT_VIEWER.fetch_add(1, Ordering::Relaxed)
}

/// A watch the service started: its snapshot, then its changes. The watch ends when the sender of
/// `changes` is dropped.
pub(crate) struct Watch {
    pub(crate) snapshot: Value,
    pub(crate) changes: mpsc::Receiver<WatchChange>,
}

/// A Shell Attach watch and the exit time supplied independently of its screen feed.
pub(crate) struct ShellWatch {
    pub(crate) watch: Watch,
    pub(crate) exit: oneshot::Receiver<tokio::time::Instant>,
}

/// What a watch sends after its snapshot.
pub(crate) enum WatchChange {
    /// A change, sent to the client as it is.
    Change(Value),
    /// A remote watch ended with a reported reason.
    Ended(ErrorBody),
    /// The client fell too far behind to catch up: the server disconnects it, and it can watch a
    /// fresh snapshot.
    Disconnect,
}

/// What a call's input does when its agent has no room for it.
pub(crate) enum WhenFull {
    /// It fails at once with `capacity_exceeded`: a call with a request ID.
    Refuse,
    /// It waits for room until its [`Cancel`], which the server triggers once the client closes: a
    /// call without a request ID, such as an attached terminal's keys.
    Wait,
}

#[derive(Default)]
pub(crate) struct CallStatus {
    pub(crate) send_arrived: Option<std::time::Instant>,
    pub(crate) progress: Option<crate::service::CallProgress>,
}

/// What the server asks of the daemon. The daemon's own layer implements it.
pub(crate) trait Service: Send + Sync + 'static {
    /// Held for as long as a connection that said hello is open, such as an editor window's
    /// presence.
    type Hold: Send;
    /// Counts local client work until dropped.
    type Work: Send;
    /// An authorized machine session, held until its last RPC response is written.
    type Machine: Send;

    /// Answers an admitted hello. The server attaches any verified actor after this returns.
    fn hello(
        self: &Arc<Self>,
        hello: HelloParams,
        api_version: ApiVersion,
        peer_pid: Option<u32>,
    ) -> impl Future<Output = Result<(HelloResult, Client, Self::Hold), ErrorBody>> + Send;

    /// Authorizes a machine hello after the server has checked its protocol version.
    fn machine_hello(
        self: &Arc<Self>,
        hello: HelloParams,
        api_version: ApiVersion,
        peer_pid: Option<u32>,
    ) -> impl Future<Output = Result<(HelloResult, Self::Machine), ErrorBody>> + Send;

    /// Authorizes changing this client's RPC connection to a machine session.
    fn machine_connect(
        self: &Arc<Self>,
        client: &Client,
        args: MachineConnectArgs,
    ) -> impl Future<Output = Result<(MachineConnectResult, Self::Machine), ErrorBody>> + Send;

    /// Runs the authorized machine session over the stream after its RPC response was written.
    fn serve_machine(
        self: &Arc<Self>,
        machine: Self::Machine,
        read: BufReader<ServerReader>,
        write: ServerWriter,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// Runs a decoded call for `client`, with the arrival time of a send.
    fn call(
        self: &Arc<Self>,
        client: &Client,
        call: DaemonCall,
        when_full: WhenFull,
        cancel: Cancel,
        status: CallStatus,
    ) -> impl Future<Output = Result<Value, ErrorBody>> + Send;

    /// Starts watching `topic` for `client`. `viewer` is unique to this watch in this daemon.
    fn watch(
        self: &Arc<Self>,
        client: &Client,
        watch: DaemonWatch,
        viewer: u64,
    ) -> impl Future<Output = Result<Watch, ErrorBody>> + Send;

    /// Starts the sole watch of a dedicated Terminal connection.
    fn watch_shell(
        self: &Arc<Self>,
        _client: &Client,
        _args: AttachArgs,
        _viewer: u64,
    ) -> impl Future<Output = Result<ShellWatch, ErrorBody>> + Send {
        async {
            Err(operation_error(
                "unsupported",
                "This daemon does not support dedicated Shell Attach",
            ))
        }
    }

    /// Applies the capacity reported by an active Attach watch on this connection.
    fn resize_viewer(
        self: &Arc<Self>,
        client: &Client,
        viewer: u64,
        size: Size,
        colors: Option<TerminalColors>,
    ) -> impl Future<Output = Result<(), ErrorBody>> + Send;

    /// Ends a watch when its client unwatches it or closes.
    fn unwatch(
        self: &Arc<Self>,
        client: &Client,
        topic: &str,
        viewer: u64,
    ) -> impl Future<Output = ()> + Send;

    /// Accepts a relay whose hello `params` came from process `peer_pid`: the answer to its hello,
    /// and what answers its MCP lines.
    fn relay(
        self: &Arc<Self>,
        params: Value,
        peer_pid: Option<u32>,
    ) -> impl Future<Output = Result<RelayHandshake, ErrorBody>> + Send;

    /// The build of the newer Facade Framework taking over, once there is one: every connection is told
    /// `closing`.
    fn closing(&self) -> watch::Receiver<Option<String>>;

    /// While a newer Facade Framework takes over: the error that a new hello, call or watch gets.
    fn draining(&self) -> Option<ErrorBody>;

    /// Counts a new connection, or None while the daemon decides to exit.
    fn work(&self) -> Option<Self::Work>;

    /// Updates connection work when its verified credential's only run has ended.
    fn relay_run_ended(&self, _work: &mut Self::Work) {}
}

pub(crate) type RelayResponse = Pin<Box<dyn Future<Output = Option<Vec<u8>>> + Send>>;

pub(crate) struct RelayHandshake {
    pub(crate) answer: Value,
    pub(crate) lines: Arc<dyn RelayLines>,
    pub(crate) link: Arc<RelayLink>,
    pub(crate) run_ended: Pin<Box<dyn Future<Output = ()> + Send>>,
}

/// What answers one relay's MCP lines.
pub(crate) trait RelayLines: Send + Sync {
    /// Reads a line, applying a cancellation immediately or giving work for its response.
    fn take(&self, line: &[u8], arrived: Instant, outbox: &Outbox) -> Option<RelayResponse>;
    /// Waits for the cancellation effects of all requests read before closing was confirmed.
    fn settle_cancelled(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
    /// The relay's connection ended. `closing_answered`: it answered `closing`, so it carries on
    /// with the newer daemon.
    fn ended(&self, closing_answered: bool);
}

/// Whether hello `params` are a relay's: they carry its relay contract.
pub(crate) fn is_relay_hello(params: &Value) -> bool {
    params.get("relay").is_some()
}

fn operation_error(reason: &str, message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code: -32000,
        message: message.into(),
        data: ErrorData {
            reason: reason.into(),
            details: None,
        },
    }
}

/// Binds the client socket. This daemon holds the daemon lock, so a socket already there belongs
/// to a daemon that ended.
pub(crate) fn bind() -> anyhow::Result<DaemonListener> {
    let path = facade_base::paths::daemon_socket()?;
    let listener = DaemonListener::bind(&path)?;
    let build = facade_base::build_id();
    log(
        "info",
        &format!("daemon {build} listening on {}", path.display()),
    );
    Ok(listener)
}

/// Accepts clients, one task each. While `closing` is true the daemon decides to exit: arriving
/// connections are closed before their hello, and `paused` says so. Once `closing` turns false
/// again, accepting goes on with the same listener.
pub(crate) async fn serve<S: Service>(
    mut listener: DaemonListener,
    service: Arc<S>,
    mut closing: watch::Receiver<bool>,
    paused: watch::Sender<bool>,
    ready: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    tokio::spawn(exit_on_signal());
    crate::gate_for_test("before-accept-loop");
    ready()?;
    let mut was_paused = false;
    loop {
        let pause = *closing.borrow_and_update();
        if was_paused && !pause {
            crate::gate_for_test("before-resume-accepting");
        }
        was_paused = pause;
        paused.send_replace(pause);
        let socket = tokio::select! {
            accepted = listener.accept() => accepted?,
            _ = closing.changed() => continue,
        };
        if *closing.borrow() {
            continue;
        }
        tokio::spawn(serve_connection(service.clone(), socket));
    }
}

/// Serves one connected socket until it closes.
pub(crate) async fn serve_connection<S: Service>(service: Arc<S>, socket: ServerSocket) {
    if let Err(err) = connection::serve(service, socket).await {
        log("warn", &format!("a connection ended: {err}"));
    }
}

/// Once the daemon is asked to end, removes the daemon socket and exits.
async fn exit_on_signal() {
    facade_base::service::termination_requested().await;
    log("info", "shutdown requested; removing the daemon socket");
    if let Ok(path) = facade_base::paths::daemon_socket() {
        let _ = std::fs::remove_file(path);
    }
    std::process::exit(0)
}

fn log(level: &str, message: &str) {
    facade_base::log::write("daemon", level, message);
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;
    use std::sync::Mutex;
    use std::time::Duration;

    use facade_base::api_v1::daemon::SUPPORTED_API_VERSIONS;
    use facade_base::paths::ClientSocket;
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};

    use super::*;

    /// A service that only says hello, and takes over when told.
    struct Hellos {
        closing: watch::Sender<Option<String>>,
        draining: Mutex<bool>,
    }

    impl Service for Hellos {
        type Hold = ();
        type Work = ();
        type Machine = Infallible;

        async fn hello(
            self: &Arc<Self>,
            hello: HelloParams,
            api_version: ApiVersion,
            _: Option<u32>,
        ) -> Result<(HelloResult, Client, ()), ErrorBody> {
            let result = HelloResult {
                machine: None,
                api_version,
                build: "test".into(),
                machine_id: String::new(),
                pid: std::process::id(),
                agent_count: 0,
                keeper: None,
                topics: Vec::new(),
                ops: Vec::new(),
                project_restore_warnings: Vec::new(),
            };
            let client = Client {
                kind: hello.kind,
                api_version,
            };
            Ok((result, client, ()))
        }

        async fn machine_hello(
            self: &Arc<Self>,
            _: HelloParams,
            _: ApiVersion,
            _: Option<u32>,
        ) -> Result<(HelloResult, Self::Machine), ErrorBody> {
            Err(ErrorBody::invalid_argument("no machine sessions"))
        }

        async fn machine_connect(
            self: &Arc<Self>,
            _: &Client,
            _: MachineConnectArgs,
        ) -> Result<(MachineConnectResult, Self::Machine), ErrorBody> {
            Err(ErrorBody::invalid_argument("no machine sessions"))
        }

        async fn serve_machine(
            self: &Arc<Self>,
            machine: Self::Machine,
            _: tokio::io::BufReader<ServerReader>,
            _: ServerWriter,
        ) -> anyhow::Result<()> {
            match machine {}
        }

        async fn call(
            self: &Arc<Self>,
            _: &Client,
            _: DaemonCall,
            _: WhenFull,
            _: Cancel,
            _: super::CallStatus,
        ) -> Result<Value, ErrorBody> {
            Ok(json!({}))
        }

        async fn watch(
            self: &Arc<Self>,
            _: &Client,
            _: DaemonWatch,
            _: u64,
        ) -> Result<Watch, ErrorBody> {
            Err(ErrorBody::invalid_argument("no topics"))
        }

        async fn resize_viewer(
            self: &Arc<Self>,
            _: &Client,
            _: u64,
            _: Size,
            _: Option<TerminalColors>,
        ) -> Result<(), ErrorBody> {
            Err(ErrorBody::invalid_argument("no topics"))
        }

        async fn unwatch(self: &Arc<Self>, _: &Client, _: &str, _: u64) {}

        async fn relay(
            self: &Arc<Self>,
            _: Value,
            _: Option<u32>,
        ) -> Result<RelayHandshake, ErrorBody> {
            Err(ErrorBody::invalid_argument("no relays"))
        }

        fn closing(&self) -> watch::Receiver<Option<String>> {
            self.closing.subscribe()
        }

        fn draining(&self) -> Option<ErrorBody> {
            let refused = operation_error("upgrading", "a newer Facade is taking over");
            self.draining.lock().unwrap().then_some(refused)
        }

        fn work(&self) -> Option<()> {
            Some(())
        }
    }

    fn send(writer: &mut ClientSocket, message: Value) {
        let line = format!("{message}\n");
        writer.write_all(line.as_bytes()).unwrap();
    }

    fn receive(reader: &mut BufReader<ClientSocket>) -> Value {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn open(service: &Arc<Hellos>) -> (BufReader<ClientSocket>, ClientSocket) {
        let (client, server) = facade_base::sockets::pair().unwrap();
        tokio::spawn(serve_connection(service.clone(), server));
        let writer = client.try_clone().unwrap();
        (BufReader::new(client), writer)
    }

    fn hello() -> Value {
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "hello",
            "params": {
                "api_versions": SUPPORTED_API_VERSIONS,
                "build": "test", "kind": "terminal"
            },
        })
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_connection_made_while_a_newer_facade_takes_over_is_sent_only_its_hello_s_answer() {
        let service = Arc::new(Hellos {
            closing: watch::channel(None).0,
            draining: Mutex::new(false),
        });
        let (mut before, mut writer) = open(&service);
        send(&mut writer, hello());
        assert_eq!(receive(&mut before)["result"]["api_version"], 1);
        *service.draining.lock().unwrap() = true;
        service.closing.send_replace(Some("0.2.1".into()));
        assert_eq!(
            receive(&mut before)["method"],
            "closing",
            "a connection past hello is told"
        );
        let (mut reader, mut writer) = open(&service);
        let mut early = String::new();
        let socket = reader.get_ref();
        socket
            .set_read_timeout(Some(Duration::from_millis(300)))
            .unwrap();
        let sent = reader.read_line(&mut early);
        assert!(sent.is_err(), "sent before hello: {early}");
        reader.get_ref().set_read_timeout(None).unwrap();
        send(&mut writer, hello());
        let answer = receive(&mut reader);
        assert_eq!(answer["error"]["data"]["reason"], "upgrading", "{answer}");
    }

    #[tokio::test(start_paused = true)]
    async fn an_idless_closing_ends_the_stream_before_the_fallback() {
        let service = Arc::new(Hellos {
            closing: watch::channel(None).0,
            draining: Mutex::new(false),
        });
        let (mut acknowledged, mut ack_writer) = open(&service);
        let (mut unacknowledged, mut control_writer) = open(&service);
        let mut unacknowledged = tokio::task::spawn_blocking(move || {
            // Blocking I/O prevents the paused Tokio clock from auto-advancing.
            for (reader, writer) in [
                (&mut acknowledged, &mut ack_writer),
                (&mut unacknowledged, &mut control_writer),
            ] {
                reader
                    .get_ref()
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                send(writer, hello());
                assert_eq!(receive(reader)["result"]["api_version"], 1);
            }
            let before_fallback = tokio::time::Instant::now();
            *service.draining.lock().unwrap() = true;
            service.closing.send_replace(Some("0.2.1".into()));
            let announcement = json!({
                "jsonrpc": "2.0", "method": "closing", "params": { "build": "0.2.1" }
            });
            assert_eq!(receive(&mut acknowledged), announcement);
            assert_eq!(receive(&mut unacknowledged), announcement);

            send(
                &mut ack_writer,
                json!({ "jsonrpc": "2.0", "method": "closing", "params": {} }),
            );
            assert_eq!(
                acknowledged
                    .read_line(&mut String::new())
                    .expect("the id-less acknowledgment closes the stream with the clock paused"),
                0
            );

            send(
                &mut control_writer,
                json!({ "jsonrpc": "2.0", "id": 2, "method": "closing", "params": {} }),
            );
            let rejected = receive(&mut unacknowledged);
            assert_eq!(rejected["id"], 2, "{rejected}");
            assert_eq!(
                rejected["error"]["message"], "closing must be sent as a notification",
                "{rejected}"
            );
            assert_eq!(tokio::time::Instant::now(), before_fallback);
            unacknowledged
        })
        .await
        .unwrap();

        // Without an accepted acknowledgment the same server eventually closes its control stream.
        tokio::time::advance(Duration::from_secs(1)).await;
        tokio::task::spawn_blocking(move || {
            assert_eq!(unacknowledged.read_line(&mut String::new()).unwrap(), 0);
        })
        .await
        .unwrap();
    }
}
