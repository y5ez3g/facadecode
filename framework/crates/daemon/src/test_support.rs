//! Builds agents, records, messages and a `Control` instance for tests in several modules.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use facade_base::api_v1::daemon::{ConnectedMachine, StartArgs};
use facade_base::model::agent::{ManagedAgent, ManagedAgentState, ToolsState};
use facade_base::model::message::{Delivery, DeliveryStatus, Message, TextWritten};
use facade_base::process::{ProcessExit, ProcessState};
use facade_base::terminal::{TestCli, test_terminal};
use facade_kernel::runtime::test_support::{start_on, unconnected};
use facade_kernel::runtime::{DaemonEnd, DrainedRun, Recovery};
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::access::Access;
use crate::bus::Bus;
use crate::control::{Control, RecoveryProgress};
use crate::network::Network;
use crate::records::{AgentHandle, AgentRecord, Records, Store};

pub(crate) const MACHINE: &str = "e0dc2812-46d1-4cf2-82d2-e4940b1ef844";
pub(crate) const FIVE_SECONDS: Duration = Duration::from_secs(5);

/// Creates a `Control` for the Facade home `folder` and completes recovery with an empty store.
/// Starts no keeper or CLI.
pub(crate) async fn control(folder: &Path) -> Arc<Control> {
    // The kernel finds an agent's CLI among those a test installs here.
    crate::records::catalog();
    let (records, network) = home_of("keeper-fixture");
    let (control, recovery) = control_of(folder, records, network);
    let progress = RecoveryProgress::start();
    let unreadable = HashSet::new();
    let recovering = control.recover(
        recovery,
        Vec::new(),
        &unreadable,
        DaemonEnd::Unclean,
        &progress,
    );
    let (recovered, _reports) = recovering.await.unwrap();
    assert!(recovered.is_empty());
    control
}

/// Creates a `Control` for `records` in the Facade home `folder` and returns it with the `Recovery`
/// handle.
pub(crate) fn control_of(
    folder: &Path,
    records: Arc<Records>,
    network: Arc<Network>,
) -> (Arc<Control>, Recovery) {
    let program = folder.join("facade-fixture");
    std::fs::write(&program, []).unwrap();
    let held = Arc::new(facade_base::test_support::hold_programs(&program, "fixture").unwrap());
    std::fs::create_dir_all(folder.join("framework")).unwrap();
    let bus = Arc::new(Bus::new(records.clone(), network.clone()));
    let (runtime, recovery) = unconnected(folder, held).open(Arc::new(bus.delivery_handle()));
    let control = Control::new(records, network, bus, runtime, None);
    (Arc::new(control), recovery)
}

/// Creates the request handlers for an empty Facade home in `folder`.
pub(crate) fn access(folder: &Path) -> Arc<Access> {
    let (records, network) = home_of("access-fixture");
    let (control, _recovery) = control_of(folder, records.clone(), network.clone());
    let bus = Arc::new(Bus::new(records.clone(), network.clone()));
    Arc::new(Access::new(records, network, bus, control))
}

/// Adds agent #a1, which request `r1` from the command line started earlier. It has no run.
pub(crate) fn add_earlier_start(records: &Records) {
    let saved = AgentRecord {
        request_id: Some("r1".into()),
        start_machine_id: MACHINE.into(),
        created_at: facade_base::time::iso_now(),
        ..record("a1")
    };
    records.agent_table().insert(&saved).unwrap();
    let info = agent("a1", "Pixel", None, "a1", true);
    let started = records.for_record(info, "claude".into());
    records.list([started], None, || ());
}

/// The arguments of request `r1`, sent again from the command line in `folder`.
pub(crate) fn repeated_start(folder: &Path) -> StartArgs {
    let args = serde_json::json!({
        "cli": "claude", "size": { "cols": 80, "rows": 24 }, "request_id": "r1",
        "folder": folder, "env": { "PATH": "" },
    });
    serde_json::from_value(args).unwrap()
}

/// Creates an empty in-memory store and a network with no connections for the machine named `name`.
fn home_of(name: &str) -> (Arc<Records>, Arc<Network>) {
    let machine = ConnectedMachine {
        machine_id: MACHINE.into(),
        boot_id: facade_base::system::random_uuid(),
        name: name.into(),
        build: facade_base::build::id(),
        ssh_cleans_processes: None,
    };
    let records = Arc::new(Records::new(MACHINE.into(), Store::in_memory()));
    let network = Network::new(
        records.clone(),
        machine,
        None,
        mpsc::unbounded_channel().0,
        |_, _, _, _| unreachable!("no test removes a machine"),
    );
    (records, Arc::new(network))
}

/// Agent #a1 Pixel, a Claude Code at its empty input, saved, listed and followed, with the
/// CLI's end of its terminal. `creator`, a listed Guest, started it. `tools` says whether the CLI was
/// given Facade Framework's tools.
pub(crate) async fn pixel(
    control: &Arc<Control>,
    creator: Option<&str>,
    tools: bool,
) -> (AgentHandle, TestCli) {
    let (records, runtime) = control.parts();
    if let Some(creator) = creator {
        let creator = ManagedAgent {
            guest: true,
            ..agent(creator, "Ada", None, creator, true)
        };
        records.list([records.guest(creator)], None, || ());
    }
    let mut record = record("a1");
    record.creator = creator.map(str::to_owned);
    records.agent_table().insert(&record).unwrap();

    let (master, mut cli) = test_terminal(80, 24).unwrap();
    let border = "─".repeat(80);
    let input = format!("\x1b[?2004h\x1b[2J\x1b[H{border}\r\n❯\u{a0}\r\n{border}\x1b[2;3H");
    cli.write_output(input.as_bytes()).unwrap();
    let started = start_on(runtime, "a1", "claude", tools, master);
    let installed = started.install().await.unwrap();
    let info = agent("a1", "Pixel", creator, "a1", true);
    let runs = installed.agent().clone();
    let agent = records.managed(runs, info, Some("claude".into()));
    let events = records.list([agent.clone()], None, || installed.mark_listed());
    control.follow_run(agent.clone(), events, false);
    (agent, cli)
}

pub(crate) fn exit_with(code: i32) -> ProcessExit {
    ProcessExit {
        code: Some(code),
        signal: None,
        reason: None,
        at: "2026-11-10T00:00:00.000Z".into(),
    }
}

/// Waits until nothing is left of `agent`'s ended run.
pub(crate) async fn run_over(agent: &AgentHandle) -> DrainedRun<'_> {
    timeout(FIVE_SECONDS, agent.runs().unwrap().wait_drained())
        .await
        .expect("the ended run is let go of")
        .unwrap()
}

/// Creates records and a network for a machine with `count` listed agents. Each agent has a
/// session. Only odd-numbered agents have a saved session name.
pub(crate) fn holder_with_records(count: usize) -> (Arc<Records>, Arc<Network>) {
    let (records, network) = home_of("holder");
    for number in 1..=count {
        let id = format!("a{number}");
        let name = format!("Worker {number}");
        let session = format!("test-session-{number}");
        let mut saved = record(&id);
        saved.name.clone_from(&name);
        saved.session = Some(session.clone());
        if number == count {
            saved.created_at = "2026-11-13T00:00:00.000Z".into();
        }
        records.agent_table().insert(&saved).unwrap();
        if number % 2 == 1 {
            records
                .agent_table()
                .record_session_name(
                    &id,
                    &session,
                    Some(&format!("Conversation {number}")),
                    false,
                )
                .unwrap();
        }
        let mut info = agent(&id, &name, None, &id, false);
        info.cli = "claude".into();
        info.session = Some(session);
        info.created_at = saved.created_at;
        let agent = records.for_record(info, "claude".into());
        records.list([agent], None, || ());
    }
    (records, network)
}

/// Agent `id`, named `name`, started by `creator` in the tree of `root`, its run's YOLO `yolo`.
pub(crate) fn agent(
    id: &str,
    name: &str,
    creator: Option<&str>,
    root: &str,
    yolo: bool,
) -> ManagedAgent {
    ManagedAgent {
        address: None,
        label: None,
        unreachable: false,
        agent_id: id.into(),
        name: name.into(),
        cli: "fake".into(),
        cwd: "/w".into(),
        machine_id: MACHINE.into(),
        location_id: "loc-1".into(),
        pid: Some(1),
        process: ProcessState::Running,
        cols: Some(80),
        rows: Some(24),
        created_at: "2026-11-12T00:00:00.000Z".into(),
        creator: creator.map(str::to_string),
        creator_machine_id: None,
        root: root.into(),
        root_machine_id: None,
        yolo,
        exit: None,
        session: None,
        state: ManagedAgentState::Idle,
        state_detail: None,
        said: None,
        tools_state: ToolsState::NotInjected,
        tools_reason: None,
        guest: false,
    }
}

/// Runs `call` on a runtime with one worker and checks that another task can run while `call`
/// waits for the lock held by this thread.
pub(crate) fn assert_lets_other_tasks_run<T>(lock: T, call: impl FnOnce() + Send + 'static) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .unwrap();
    let (calling, called) = std::sync::mpsc::channel();
    let waiting = runtime.spawn(async move {
        calling.send(()).unwrap();
        call();
    });
    called.recv_timeout(FIVE_SECONDS).expect("the call starts");
    // The first task has started on the only worker. This thread still holds `lock`.
    let (running, ran) = std::sync::mpsc::channel();
    runtime.spawn(async move { running.send(()) });
    // Use `recv_timeout` here. The runtime's timers cannot fire if its only worker blocks.
    let other = ran.recv_timeout(FIVE_SECONDS);
    drop(lock);
    runtime.block_on(waiting).unwrap();
    other.expect("another task runs while the call waits");
}

pub(crate) fn framework(test: &str) -> facade_base::test_support::TestFolder {
    facade_base::test_support::TestFolder::new(&format!("store-{test}"))
}

pub(crate) fn record(id: &str) -> AgentRecord {
    AgentRecord {
        agent_id: id.into(),
        name: "Pixel".into(),
        cli: "claude".into(),
        cwd: "/work".into(),
        pid: 42,
        run_birth: None,
        created_at: "2026-11-09T17:22:05.123Z".into(),
        exit: None,
        rule: Some("claude".into()),
        session: None,
        creator: None,
        creator_machine_id: None,
        start_machine_id: "test-machine".into(),
        root: id.into(),
        root_machine_id: "test-machine".into(),
        yolo: true,
        request_id: None,
        prompt: None,
        location_id: facade_base::model::machine::location_id("/work"),
    }
}

/// A pending message from #a1 Ada to `to`, which the store numbers as it keeps it.
pub(crate) fn message(number: u64, to: &str) -> Message {
    Message {
        message_ref: None,
        from_machine_id: None,
        reply_to_machine_id: None,
        message_id: format!("m{number}"),
        from: "a1".into(),
        from_name: Some("Ada".into()),
        to: to.into(),
        text: format!("message {number}"),
        reply_to: None,
        command_line_reply: false,
        at: "2026-11-10T00:00:00.000Z".into(),
        delivery: Delivery {
            status: DeliveryStatus::Pending,
            reason: None,
            seen: None,
            text_written: TextWritten::None,
            enter_written: Some(false),
            deadline: Some("2026-11-10T00:00:29.500Z".into()),
            delivered_via: None,
            delivered_at: None,
        },
    }
}
