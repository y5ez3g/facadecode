//! Helpers for testing the runtime with terminals supplied by the test and no keeper process.

use std::path::Path;
use std::sync::Arc;

use facade_base::api_v1::Size;
use facade_base::install::HeldPrograms;
use facade_base::model::error::ErrorBody;
use facade_base::process::ProcessExit;
use facade_base::sockets::ServerSocket;
use facade_base::terminal::PtyMaster;
use tokio::io::BufReader;
use tokio::sync::{mpsc, oneshot};

use super::agent::{self, AgentCommand, FIRST_RUN};
use super::events::Reporter;
use super::runs::{self, PreparedRun};
use super::{
    Agent, Connected, NewRun, RunId, RunOf, Runtime, StartSlot, Started, StartedFacts, run_links,
};

/// The size of the terminals.
const SIZE: Size = Size { cols: 80, rows: 24 };

/// Creates a `Connected` value for `home` without looking for a keeper.
pub fn unconnected(home: &Path, programs: Arc<HeldPrograms>) -> Connected {
    Connected::new(home, programs)
}

/// Connects the runtime to a simulated keeper and returns the keeper's end of the connection.
pub async fn connect_keeper(runtime: &Runtime) -> BufReader<ServerSocket> {
    runtime.0.runs.connect_test_keeper().await
}

/// Sets up the first run of agent `id` on terminal `master` using the CLI rule named by `rule`.
/// `tools` indicates whether the CLI received Facade Framework's tools.
pub fn start_on(
    runtime: &Runtime,
    id: &str,
    rule: &str,
    tools: bool,
    master: PtyMaster,
) -> Started {
    let (commands, mailbox) = mpsc::channel(agent::MAX_QUEUED_COMMANDS);
    let of = RunOf::New { commands, mailbox };
    started_on(
        runtime,
        id,
        FIRST_RUN,
        Some(rule.to_owned()),
        tools,
        master,
        of,
    )
}

/// Waits for the previous run to drain, then sets up the resumed run on `master`.
pub async fn resume_on(
    agent: &Agent,
    tools: bool,
    master: PtyMaster,
) -> Result<Started, ErrorBody> {
    let _drained = agent.wait_drained().await?;
    let number = agent.next_run(SIZE).await?;
    let of = RunOf::Resumed(agent.clone());
    Ok(started_on(
        &agent.runtime,
        agent.id(),
        number,
        None,
        tools,
        master,
        of,
    ))
}

/// Simulates the keeper reporting that agent `id` exited with `exit`.
pub fn report_exit(runtime: &Runtime, id: &str, exit: ProcessExit) {
    runtime.0.runs.record_exit(id, exit);
}

/// Simulates the loss of the agent's actor while its CLI keeps running.
pub async fn lose_actor(agent: &Agent) {
    let (reply, gone) = oneshot::channel();
    agent.handle.send(AgentCommand::Remove { reply }).await;
    let _ = gone.await;
}

/// START-46. Returns whether the agent retains the last relay's tool status until the run ends.
pub fn holds_tools_to_the_end(agent: &Agent) -> bool {
    agent.handle.holds_tools_to_the_end()
}

fn started_on(
    runtime: &Runtime,
    id: &str,
    number: u64,
    rule: Option<String>,
    tools: bool,
    master: PtyMaster,
    of: RunOf,
) -> Started {
    let (reporter, events) = Reporter::new(RunId(number));
    let commands = match &of {
        RunOf::New { commands, .. } => commands.clone(),
        RunOf::Resumed(agent) => agent.handle.mailbox(),
    };
    let (links, exit) = run_links(&reporter, commands);
    let started = runtime.0.runs.start_on(id, number, master, links);
    let tools = if tools {
        runs::ToolsGiven::Injected
    } else {
        runs::ToolsGiven::NotInjected
    };
    Started {
        runtime: runtime.clone(),
        id: id.to_owned(),
        facts: StartedFacts {
            process: started.process,
            credential_digest: None,
            launch_command: None,
        },
        run: Some(NewRun {
            number,
            of,
            rule,
            session: None,
            size: SIZE,
            colors: None,
            slot: StartSlot::new(()),
            allow_auto_trust: false,
            master: started.master,
            prepared: PreparedRun::of_test(tools),
            reporter,
            events,
            exit,
        }),
    }
}
