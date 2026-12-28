//! Builds daemons, agents, records and messages for tests in several modules.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use facade_base::api_v1::daemon::ConnectedMachine;
use facade_base::model::agent::{ManagedAgent, ManagedAgentState, ToolsState};
use facade_base::model::machine::WindowRef;
use facade_base::model::message::{Delivery, DeliveryStatus, Message, TextWritten};
use facade_base::process::{ProcessExit, ProcessState};
use facade_base::terminal::{TestCli, test_terminal};
use facade_kernel::runtime::DrainedRun;
use facade_kernel::runtime::test_support::{start_on, unconnected};
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::Daemon;
use crate::control::runs::RecoveryProgress;
use crate::network::Network;
use crate::records::{AgentHandle, AgentRecord, Records, Store};

pub(crate) const MACHINE: &str = "e0dc2812-46d1-4cf2-82d2-e4940b1ef844";
pub(crate) const FIVE_SECONDS: Duration = Duration::from_secs(5);

/// A daemon of the Facade home `folder` over an empty store that has recovered, with no keeper
/// and no process started.
pub(crate) async fn daemon(folder: &Path) -> Arc<Daemon> {
    // The kernel finds an agent's CLI among those a test installs here.
    crate::records::catalog();
    let machine = ConnectedMachine {
        machine_id: MACHINE.into(),
        boot_id: facade_base::system::random_uuid(),
        name: "keeper-fixture".into(),
        build: facade_base::build::id(),
        ssh_cleans_processes: None,
    };
    let program = folder.join("facade-fixture");
    std::fs::write(&program, []).unwrap();
    let held = Arc::new(facade_base::test_support::hold_programs(&program, "fixture").unwrap());
    let framework = folder.join("framework");
    std::fs::create_dir_all(&framework).unwrap();
    let (records, network) = home_of(machine);
    let (daemon, recovery) = Daemon::new(&framework, records, network, unconnected(folder, held));
    let progress = RecoveryProgress::start();
    let unreadable = HashSet::new();
    let recovering = daemon.recover(recovery, Vec::new(), &unreadable, &progress);
    let (recovered, _reports) = recovering.await.unwrap();
    assert!(recovered.is_empty());
    Arc::new(daemon)
}

/// Creates an empty in-memory store and a network with no connections for `machine`.
fn home_of(machine: ConnectedMachine) -> (Arc<Records>, Network) {
    let records = Arc::new(Records::new(machine.machine_id.clone(), Store::in_memory()));
    let network = Network::new(
        records.clone(),
        machine,
        None,
        mpsc::unbounded_channel().0,
        |_, _, _, _| unreachable!("no test removes a machine"),
    );
    (records, network)
}

/// Agent #a1 Pixel, a Claude Code at its empty input, saved, listed and followed, with the
/// CLI's end of its terminal. `creator` started it, and has a record of its own. `tools` says
/// whether the CLI was given Facade Framework's tools.
pub(crate) async fn pixel(
    daemon: &Arc<Daemon>,
    creator: Option<&str>,
    tools: bool,
) -> (AgentHandle, TestCli) {
    if let Some(creator) = creator {
        let record = record(creator);
        daemon.records.store().insert(&record).unwrap();
    }
    let mut record = record("a1");
    record.creator = creator.map(str::to_owned);
    daemon.records.store().insert(&record).unwrap();

    let (master, mut cli) = test_terminal(80, 24).unwrap();
    let border = "─".repeat(80);
    let input = format!("\x1b[?2004h\x1b[2J\x1b[H{border}\r\n❯\u{a0}\r\n{border}\x1b[2;3H");
    cli.write_output(input.as_bytes()).unwrap();
    let started = start_on(&daemon.runtime, "a1", "claude", tools, master);
    let installed = started.install().await.unwrap();
    let info = agent("a1", "Pixel", creator, "a1", true);
    let runs = installed.agent().clone();
    let agent = (daemon.records).managed(runs, info, Some("claude".into()), None);
    let events = (daemon.records).list([agent.clone()], None, || installed.mark_listed());
    daemon.follow_run(agent.clone(), events, false);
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

pub(crate) fn holder_with_records(folder: &Path, count: usize) -> Arc<Daemon> {
    let (records, network) = home_of(ConnectedMachine {
        machine_id: MACHINE.into(),
        boot_id: facade_base::system::random_uuid(),
        name: "holder".into(),
        build: facade_base::build::id(),
        ssh_cleans_processes: None,
    });
    // Hold a fixture file for the run registry. No processes or background tasks are started.
    let program = folder.join("bin").join("test-build").join("facade");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    std::fs::write(&program, []).unwrap();
    let held = Arc::new(facade_base::test_support::hold_programs(&program, "test-build").unwrap());
    let framework = folder.join("framework");
    std::fs::create_dir_all(&framework).unwrap();
    let connected = unconnected(folder, held);
    let (daemon, _recovery) = Daemon::new(&framework, records, network, connected);
    let daemon = Arc::new(daemon);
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
        daemon.records.store().insert(&saved).unwrap();
        if number % 2 == 1 {
            daemon
                .records
                .store()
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
        let agent = daemon.records.for_record(info, "claude".into());
        daemon.records.list([agent], None, || ());
    }
    daemon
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
        windows: Vec::new(),
        location_source_window: None,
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
        creator_stop: false,
        rule: Some("claude".into()),
        session: None,
        windows: vec![WindowRef {
            machine_id: "test-machine".into(),
            window_id: "terminal".into(),
        }],
        location_source_window: None,
        creator: None,
        creator_machine_id: None,
        start_machine_id: "test-machine".into(),
        start_window_id: None,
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
        from_window: None,
        call_id: None,
        result: None,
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
