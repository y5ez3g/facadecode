//! What a failed command prints. For a failure of Facade Framework's services: what the command
//! could not do, where the service's words need it, then those words unchanged, then what to run
//! next. A command words only what it alone knows. Also the words of `machine serve`'s failures,
//! and the line a command prints on taking over an older running Facade Framework.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use facade_base::address::{
    AgentAddress, AgentKey, default_machine_name, format_message_address, parse_agent_address,
};
use facade_base::api_v1::ErrorBody;
use facade_base::api_v1::daemon::{
    AgentLabel, MachineQuery, MachineState, MessageRef, QueryStatus, SendResult, SendWait,
};
use facade_base::api_v1::daemon_client::CutOffError;
use facade_base::model::machine::{ExecutionOutcome, Unreached};
use facade_base::model::message::{Delivery, DeliveryFailure, DeliverySeen, DeliveryStatus};
use facade_base::model::terminal::display_line;
use facade_base::model::{
    agent::{AgentKind, AgentState, SessionMatch},
    machine::MachineIdentity,
};
use facade_base::programs::shell_word;
use facade_base::ssh::SshArgumentError;
use facade_base::texts::{
    START_WITHOUT_RESULT, UNEXPECTED_HANDSHAKE, no_machine, save_unconfirmed,
};
use serde::de::DeserializeOwned;

use crate::output::single_line;

/// A failure whose cause the command knows, worded for the reader.
#[derive(Debug)]
pub(crate) enum Problem {
    /// A Shell operation failure with its complete diagnostic and any guidance.
    Operation(String),
    /// A Shell diagnostic with guidance that a batch can print once.
    OperationWithFollowUp {
        message: String,
        follow_up: &'static str,
    },
    /// The start command omitted the CLI name.
    MissingCli { available: Vec<String> },
    /// Facade Framework could not be reached or started; `log` is the log that says why, where known.
    Unreachable { why: String, log: Option<PathBuf> },
    /// Facade Framework's settings file cannot be used.
    Settings { diagnostic: String },
    /// The daemon authorized a connection without naming its SSH destination.
    NoSshDestination,
}

impl Problem {
    /// The exit code of a command that ends with this problem.
    pub(crate) fn exit_code(&self) -> i32 {
        match self {
            Problem::MissingCli { .. } => 2,
            _ => 1,
        }
    }

    /// What happened, and the next step where there is one.
    fn lines(&self) -> (String, Option<String>) {
        match self {
            Problem::Operation(message) => (message.clone(), None),
            Problem::OperationWithFollowUp { message, follow_up } => {
                (message.clone(), Some((*follow_up).to_owned()))
            }
            Problem::MissingCli { available } => {
                let choices = if available.is_empty() {
                    "  Tip: Please install a coding CLI or check its configuration in facade.json."
                        .into()
                } else {
                    available_clis(available)
                };
                (
                    format!(
                        "No coding CLI was specified.\n{choices}\n\
                     Usage: facade start [OPTIONS] <CLI> [CLI_ARGS]...\n\
                     Example: facade start codex\n\
                     Run 'facade start --help' for examples and options."
                    ),
                    None,
                )
            }
            Problem::Unreachable { why, log } => (
                format!("Could not connect to Facade Framework: {why}"),
                log.as_ref()
                    .map(|log| format!("Check '{}' for details.", log.display())),
            ),
            Problem::Settings { diagnostic } => (
                format!("Could not use the settings file: {diagnostic}"),
                Some("Please fix the settings file, then try again.".into()),
            ),
            Problem::NoSshDestination => (
                "The service did not provide the authorized SSH destination.".into(),
                None,
            ),
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (what, tip) = self.lines();
        write!(f, "Error: {what}")?;
        match tip {
            Some(tip) => write!(f, "\n  Tip: {tip}"),
            None => Ok(()),
        }
    }
}

impl std::error::Error for Problem {}

/// The service's refusal in `error`, if that is what it is.
fn service_error(error: &anyhow::Error) -> Option<&ErrorBody> {
    error
        .chain()
        .find_map(|cause| cause.downcast_ref::<ErrorBody>())
}

fn detail<T: DeserializeOwned>(error: &ErrorBody, key: &str) -> Option<T> {
    T::deserialize(error.data.details.as_ref()?.get(key)?).ok()
}

fn has(error: &ErrorBody, key: &str) -> bool {
    (error.data.details.as_ref()).is_some_and(|details| details.contains_key(key))
}

pub(crate) const CHECK_MACHINES: &str = "Run 'facade machine list' to check the connection status.";
const FIND_AGENT: &str = "Run 'facade list' to find an agent.";
const FIND_MACHINE: &str = "Run 'facade machine list' to find a machine.";
const STOP_GUEST: &str = "Stop the guest from the application running it.";

pub(crate) fn quoted(text: &str) -> String {
    format!("\"{}\"", single_line(text).replace('"', "\\\""))
}

pub(crate) fn agent_label(name: Option<&str>, address: &str) -> String {
    let address = single_line(address);
    name.map_or_else(
        || address.clone(),
        |name| format!("{} ({address})", single_line(name)),
    )
}

pub(crate) fn state_name(state: AgentState) -> &'static str {
    match state {
        AgentState::Starting => "Starting",
        AgentState::Working => "Working",
        AgentState::WaitingForYou => "Waiting for you",
        AgentState::JustDone => "Just finished",
        AgentState::Idle => "Idle",
        AgentState::Error => "Error",
        AgentState::Ended => "Ended",
        AgentState::Unknown | AgentState::Unrecognized => "Unknown",
        AgentState::Online => "Online",
    }
}

fn label(agent: &AgentLabel) -> String {
    agent_label(Some(&agent.name), &agent.address)
}

fn available_clis(clis: &[String]) -> String {
    let clis: Vec<_> = clis.iter().map(|cli| single_line(cli)).collect();
    format!("Available CLIs: {}", clis.join(", "))
}

pub(crate) fn machine_query_detail(machine: &MachineQuery) -> String {
    let fallback = match machine.state {
        MachineState::Connecting => "The connection is still being established.",
        MachineState::Sleeping => "The remote service is sleeping.",
        MachineState::SshInteractionRequired => "SSH requires a response in the terminal.",
        _ => match machine.status {
            QueryStatus::TimedOut => "The query timed out.",
            QueryStatus::Error => "The query failed.",
            _ => "The machine did not respond to the query.",
        },
    };
    single_line(
        machine
            .error
            .as_deref()
            .or(machine.ssh_error.as_deref())
            .unwrap_or(fallback),
    )
}

pub(crate) fn machine_query_unanswered(machine: &MachineQuery) -> bool {
    match machine.status {
        QueryStatus::Answered => false,
        QueryStatus::Unavailable => machine.state != MachineState::Sleeping,
        QueryStatus::TimedOut | QueryStatus::Error | QueryStatus::Unknown => true,
    }
}

/// `list` or `resume` for one machine, which was reached but gave no results.
pub(crate) fn machine_query_failed(machine: &MachineQuery) -> Problem {
    Problem::OperationWithFollowUp {
        message: format!(
            "Could not get results from machine {}: {}",
            quoted(&machine.name),
            machine_query_detail(machine)
        ),
        follow_up: CHECK_MACHINES,
    }
}

/// `stop --all` or `stop --machine`, for a machine whose agents could not be listed.
pub(crate) fn machine_stop_failed(machine: &MachineQuery) -> Problem {
    Problem::OperationWithFollowUp {
        message: format!(
            "Could not stop agents on {}. {}",
            single_line(&machine.name),
            ended(machine_query_detail(machine))
        ),
        follow_up: CHECK_MACHINES,
    }
}

/// Whether the service could not reach a machine the call needed, or lost it before its answer.
fn machine_lost(error: &ErrorBody) -> bool {
    error.data.reason == "unavailable" && (has(error, "execution") || has(error, "machines"))
}

/// `message`, about a machine that was not reached or was lost, with what to run next.
fn check_machine(message: String, given: &str, error: &ErrorBody) -> Problem {
    if detail(error, "unreached") != Some(Unreached::NoSavedConnection) {
        return Problem::OperationWithFollowUp {
            message,
            follow_up: CHECK_MACHINES,
        };
    }
    let machine = detail::<MachineIdentity>(error, "machine")
        .map_or_else(|| single_line(given), |machine| single_line(&machine.name));
    Problem::Operation(format!(
        "{message}\n  Tip: On {machine}, run 'facade machine connect' to connect to this machine, or run 'facade machine add' here to save a connection to {machine}."
    ))
}

fn candidate_rows(rows: &[Vec<String>]) -> String {
    let table = crate::output::table(&["", "", ""], rows);
    table
        .lines()
        .skip(1)
        .map(|row| format!("  {row}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The refusal of `selector`, which names no machine or several, with how to find the right one.
fn machine_unresolved(command: &str, selector: &str, error: &ErrorBody) -> Option<Problem> {
    let message = service_words(&error.message);
    if error.message == no_machine(selector) {
        return Some(Problem::OperationWithFollowUp {
            message,
            follow_up: FIND_MACHINE,
        });
    }
    if error.data.reason != "ambiguous_reference" {
        return None;
    }
    let machines = detail::<Vec<MachineQuery>>(error, "machines")?;
    let example = &machines.first()?.selector;
    let rows: Vec<_> = machines
        .iter()
        .map(|machine| {
            let state = match machine.state {
                MachineState::Online => "Online",
                MachineState::Connecting => "Connecting",
                MachineState::Disconnected => "Disconnected",
                MachineState::Sleeping => "Sleeping",
                MachineState::Unreachable => "Unreachable",
                MachineState::SshInteractionRequired => "Needs SSH login",
                MachineState::Unknown => "Unknown",
            };
            vec![machine.selector.clone(), state.into(), String::new()]
        })
        .collect();
    let cli = if command == "start" { " codex" } else { "" };
    let example = if matches!(command, "start" | "list" | "resume") {
        format!("Example: facade {command} --machine {example}{cli}")
    } else if command == "stop --machine" {
        format!("Example: facade stop --machine {example}")
    } else {
        "Use the machine ID in the agent address.".into()
    };
    Some(Problem::Operation(format!(
        "{message}\n{}\n  \
         Tip: Run 'facade machine list' and use the full machine ID.\n{example}",
        candidate_rows(&rows)
    )))
}

pub(crate) fn query_failed(
    command: &str,
    machine: Option<&str>,
    error: anyhow::Error,
) -> anyhow::Error {
    if let Some(machine) = machine
        && let Some(body) = service_error(&error)
    {
        if let Some(problem) = machine_unresolved(command, machine, body) {
            return problem.into();
        }
        if machine_lost(body) || body.data.reason == "ssh_interaction_required" {
            return check_machine(service_words(&body.message), machine, body).into();
        }
    }
    error
}

/// Why `facade start --machine <MACHINE>` without a CLI could not list that machine's CLIs, and
/// how to go on: a start that names its CLI can install Facade Framework there.
pub(crate) fn cli_list_failed(machine: &str, error: anyhow::Error) -> anyhow::Error {
    let Some(body) = service_error(&error) else {
        return error;
    };
    if let Some(problem) = machine_unresolved("start", machine, body) {
        return problem.into();
    }
    let words = service_words(&body.message);
    if machine_lost(body) {
        return check_machine(words, machine, body).into();
    }
    Problem::Operation(format!(
        "Could not list the CLIs on {}: {words}\n  Tip: Specify a CLI to start, for example 'facade start --machine {} codex'.",
        quoted(machine),
        single_line(machine)
    ))
    .into()
}

/// A start's failure: `Could not start "codex" on laptop.` and why, except where the service names
/// what the reader gave wrong, or where the agent may be running.
pub(crate) fn start_failed(
    cli: &str,
    machine: Option<&str>,
    error: anyhow::Error,
) -> anyhow::Error {
    if error.is::<CutOffError>() {
        return error;
    }
    let local = || default_machine_name(&facade_base::system::hostname().unwrap_or_default());
    let name = machine.map_or_else(local, single_line);
    let not_started = |why: String| format!("Could not start {} on {name}. {why}", quoted(cli));
    let words = service_words(&cause(&error));
    let Some(body) = service_error(&error) else {
        return Problem::Operation(not_started(words)).into();
    };
    if body.data.reason == "configuration_invalid" {
        return settings(error);
    }
    let unknown = detail(body, "execution") == Some(ExecutionOutcome::OutcomeUnknown)
        || body.message == START_WITHOUT_RESULT;
    let failed = |why: String| if unknown { why } else { not_started(why) };
    if let Some(machine) = machine {
        if let Some(problem) = machine_unresolved("start", machine, body) {
            return problem.into();
        }
        if machine_lost(body) {
            return check_machine(failed(words), machine, body).into();
        }
    }
    if has(body, "available_clis") {
        let tip = if machine.is_some() {
            format!(
                "Please add the custom CLI to facade.json on {name} (default: ~/.facade/facade.json)."
            )
        } else {
            "Please add the custom CLI to facade.json. Run 'facade status' to find the file.".into()
        };
        return Problem::Operation(with_tip(words, Some(tip))).into();
    }
    Problem::Operation(failed(words)).into()
}

fn with_tip(message: String, tip: Option<String>) -> String {
    match tip {
        Some(tip) => format!("{message}\n  Tip: {tip}"),
        None => message,
    }
}

#[derive(Clone, Copy)]
pub(crate) enum AgentCommand {
    Attach,
    Resume,
    Rename,
    Screen,
    Send,
    Status,
    Stop,
    Type,
}

impl AgentCommand {
    fn name(self) -> &'static str {
        match self {
            Self::Attach => "attach",
            Self::Resume => "resume",
            Self::Rename => "rename",
            Self::Screen => "screen",
            Self::Send => "send",
            Self::Status => "status",
            Self::Stop => "stop",
            Self::Type => "type",
        }
    }

    fn example(self, address: &str) -> String {
        let args = match self {
            Self::Rename => " review",
            Self::Send => " \"Check the build\"",
            Self::Type => " -k Enter",
            _ => "",
        };
        format!("Example: facade {} {address}{args}", self.name())
    }
}

pub(crate) fn agent_failed(
    command: AgentCommand,
    input: &str,
    error: anyhow::Error,
) -> anyhow::Error {
    agent_failure(command, input, error, None)
}

fn agent_failure(
    command: AgentCommand,
    input: &str,
    error: anyhow::Error,
    resolved: Option<&AgentLabel>,
) -> anyhow::Error {
    let Some(body) = service_error(&error) else {
        return error;
    };
    let reason = body.data.reason.as_str();
    let message = service_words(&body.message);
    let agents = detail::<Vec<AgentLabel>>(body, "agents").unwrap_or_default();
    if reason == "ambiguous_reference"
        && let Some(choice) = targets_to_choose(command, &agents, body)
    {
        return Problem::Operation(format!("{message}\n{choice}")).into();
    }
    let agent = match agents.as_slice() {
        [agent] => Some(agent),
        [] => resolved,
        _ => None,
    };
    if matches!(command, AgentCommand::Resume) && has(body, "program_not_on_path") {
        let target = agent.map_or_else(|| quoted(input), label);
        return Problem::Operation(format!("Could not resume {target}. {message}")).into();
    }
    if let Some(agent) = agent
        && let Some(problem) = agent_refusal(command, input, agent, &message, body)
    {
        return problem.into();
    }
    if let Some(problem) = machine_unresolved(command.name(), machine_of(input), body) {
        return problem.into();
    }
    if machine_lost(body) {
        return check_machine(message, machine_of(input), body).into();
    }
    match reason {
        "configuration_invalid" => settings(error),
        // Where a machine was not searched or has no Facade Framework, the service says what to do.
        "not_found" if agent.is_none() && !has(body, "machines") && !has(body, "unreached") => {
            Problem::OperationWithFollowUp {
                message,
                follow_up: FIND_AGENT,
            }
            .into()
        }
        _ => error,
    }
}

/// The agents and saved sessions that an ambiguous reference matches, and how to name one of them.
fn targets_to_choose(
    command: AgentCommand,
    agents: &[AgentLabel],
    error: &ErrorBody,
) -> Option<String> {
    let sessions = detail::<Vec<SessionMatch>>(error, "sessions").unwrap_or_default();
    let mut rows: Vec<_> = agents
        .iter()
        .map(|agent| {
            vec![
                agent.address.clone(),
                agent.cli.clone(),
                state_name(agent.state).into(),
            ]
        })
        .collect();
    rows.extend(sessions.iter().map(|session| {
        let title = session
            .title
            .as_deref()
            .map(|title| display_line(title, 40));
        vec![
            session.id.clone(),
            session.cli.clone(),
            title
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| "-".into()),
        ]
    }));
    let example = command.example(rows.first()?.first()?);
    let full = match (agents.is_empty(), sessions.is_empty()) {
        (false, true) => "agent address",
        (true, _) => "session ID",
        (false, false) => "agent address or the full session ID",
    };
    Some(format!(
        "{}\n  Tip: Use the full {full}.\n{example}",
        candidate_rows(&rows)
    ))
}

/// The service's refusal of `command` for `agent`, which its words name, with what to run next.
fn agent_refusal(
    command: AgentCommand,
    input: &str,
    agent: &AgentLabel,
    message: &str,
    error: &ErrorBody,
) -> Option<Problem> {
    let reason = error.data.reason.as_str();
    if matches!(command, AgentCommand::Resume)
        && reason == "unavailable"
        && agent.kind == AgentKind::Managed
        && agent.state != AgentState::Ended
        && detail::<bool>(error, "stop_pending") == Some(true)
        && let Ok(
            AgentAddress::Local(AgentKey::Number(number))
            | AgentAddress::Qualified {
                agent: AgentKey::Number(number),
                ..
            },
        ) = parse_agent_address(input)
        && number == agent.reference.agent_id
    {
        return Some(Problem::Operation(format!(
            "{} is stopping.\n  Tip: Wait until the CLI exits, then try again.",
            label(agent)
        )));
    }
    if matches!(command, AgentCommand::Stop)
        && detail(error, "execution") == Some(ExecutionOutcome::OutcomeUnknown)
    {
        return Some(Problem::Operation(format!(
            "Could not confirm that {} stopped. {message}\n  Tip: Run 'facade status {}' to check its state.",
            label(agent),
            agent.address,
        )));
    }
    if matches!(command, AgentCommand::Stop)
        && reason == "unsupported"
        && agent.kind == AgentKind::Guest
    {
        return Some(Problem::OperationWithFollowUp {
            message: message.to_owned(),
            follow_up: STOP_GUEST,
        });
    }
    let tip = next_step(command, agent, reason)?;
    Some(Problem::Operation(with_tip(message.to_owned(), Some(tip))))
}

/// What to run after the service refused `command` for `agent` with `reason`.
fn next_step(command: AgentCommand, agent: &AgentLabel, reason: &str) -> Option<String> {
    let address = &agent.address;
    let guest = agent.kind == AgentKind::Guest;
    let step = match (command, reason) {
        (AgentCommand::Attach, "ended") => {
            // The resume step, where there is one, continues the same tip.
            let resume = if agent.resumable {
                format!(" {}", resume_step(address))
            } else {
                String::new()
            };
            format!("Run 'facade screen {address}' to read its final terminal output.{resume}")
        }
        (AgentCommand::Stop | AgentCommand::Send, "ended") if agent.resumable => {
            resume_step(address)
        }
        (AgentCommand::Attach | AgentCommand::Type, "unsupported") if guest => {
            format!("Use 'facade send {address} ...' to send it a message.")
        }
        // It is running, or another agent has its session open.
        (AgentCommand::Resume, "refused" | "unavailable") if agent.state != AgentState::Ended => {
            format!("Run 'facade attach {address}' to open its terminal.")
        }
        _ => return None,
    };
    Some(step)
}

/// A stop item can identify its resolved agent separately from the error.
pub(crate) fn stop_failed(
    input: &str,
    agent: Option<&AgentLabel>,
    error: ErrorBody,
) -> anyhow::Error {
    agent_failure(AgentCommand::Stop, input, error.into(), agent)
}

/// The batch prints shared guidance after reporting the failed targets and machines.
pub(crate) fn stop_diagnostic(
    error: &anyhow::Error,
    grouped: bool,
) -> (String, Option<&'static str>) {
    if grouped
        && let Some(Problem::OperationWithFollowUp { message, follow_up }) =
            error.downcast_ref::<Problem>()
    {
        let follow_up = match *follow_up {
            FIND_AGENT => Some("Run 'facade list' to check running agents and connected guests."),
            FIND_MACHINE => Some(CHECK_MACHINES),
            STOP_GUEST => None,
            other => Some(other),
        };
        return (format!("Error: {message}"), follow_up);
    }
    (words(error), None)
}

fn stopped_send(agent: &str, address: &str, resumable: bool) -> Problem {
    let message = format!("{agent} has stopped and cannot receive messages.");
    Problem::Operation(with_tip(message, resumable.then(|| resume_step(address))))
}

fn resume_step(address: &str) -> String {
    format!("Run 'facade resume {address}' to resume it.")
}

pub(crate) fn send_failed(
    wait_for: SendWait,
    input: &str,
    timeout: u16,
    error: anyhow::Error,
) -> anyhow::Error {
    let Some(body) = service_error(&error) else {
        return send_unanswered(wait_for, input, error);
    };
    if body.data.reason == "reply_timeout"
        && let Some(original) = detail::<MessageRef>(body, "message_ref")
    {
        // The service gives the address its receipt would have; without it, the machine the
        // person wrote names the message.
        let id = detail::<String>(body, "message_address").unwrap_or_else(|| {
            let machine = if input.contains('@') {
                single_line(machine_of(input))
            } else {
                original.machine_id.clone()
            };
            format_message_address(&original.message_id, &machine)
        });
        // Only the command knows how long the person asked it to wait.
        return Problem::Operation(format!(
            "No reply to {id} was received within {timeout} seconds. The message was delivered."
        ))
        .into();
    }
    // The service says what became of the message and whether to send it again.
    if has(body, "message_ref")
        || detail(body, "execution") == Some(ExecutionOutcome::OutcomeUnknown)
    {
        return Problem::Operation(service_words(&body.message)).into();
    }
    agent_failed(AgentCommand::Send, input, error)
}

/// SHELL-17. A send that ended without the service's answer, so there is no receipt for it.
fn send_unanswered(wait_for: SendWait, input: &str, error: anyhow::Error) -> anyhow::Error {
    let timed_out = error
        .downcast_ref::<io::Error>()
        .is_some_and(|error| error.kind() == io::ErrorKind::TimedOut);
    let target = single_line(input);
    let awaited = match wait_for {
        SendWait::Inbox if timed_out || error.is::<CutOffError>() => {
            return Problem::Operation(save_unconfirmed(&target)).into();
        }
        SendWait::Delivery if timed_out => "delivery confirmation",
        SendWait::Result if timed_out => "a reply",
        _ => return error,
    };
    let words = ["facade", "screen", "--", input].map(str::to_owned);
    let check = match repair_command(&words) {
        Ok(command) => format!("For a managed agent, run '{command}' to check its terminal."),
        Err(_) => "For a managed agent, run 'facade screen' with the same recipient to check its terminal.".into(),
    };
    Problem::Operation(format!(
        "The send to {target} timed out while waiting for {awaited}.\n\
         The message may not have been saved in the inbox, may still be queued, or may already have been delivered.\n  \
         Tip: {check} Confirm with the recipient before sending it again."
    ))
    .into()
}

pub(crate) fn type_failed(input: &str, sequence: bool, error: anyhow::Error) -> anyhow::Error {
    if sequence
        && let Some(body) = service_error(&error)
        && body.data.reason == "partial_input"
    {
        let agents = detail::<Vec<AgentLabel>>(body, "agents").unwrap_or_default();
        let address = single_line(agents.first().map_or(input, |agent| &agent.address));
        return Problem::Operation(format!(
            "{}\n  Tip: Run 'facade screen {address}' to check its terminal before typing it again.",
            service_words(&body.message)
        ))
        .into();
    }
    agent_failed(AgentCommand::Type, input, error)
}

pub(crate) fn delivery_receipt(
    result: &SendResult,
    given: &str,
    timeout: u16,
) -> Result<String, Problem> {
    let recipient = result.recipient.as_ref();
    let target = recipient.map_or_else(|| single_line(given), label);
    let address = single_line(recipient.map_or(given, |agent| agent.address.as_str()));
    let id = &result.id;
    let delivery = &result.message.delivery;
    if delivery.status == DeliveryStatus::Success {
        return Ok(format!("Delivered {id} to {target}."));
    }
    let open = format!("Open its terminal with 'facade attach {address}'");
    let check = format!(
        "Check the recipient's terminal with 'facade attach {address}' or 'facade screen {address}'"
    );
    let detail = match delivery.reason {
        Some(DeliveryFailure::Ended) => {
            return Err(stopped_send(
                &target,
                &address,
                recipient.is_some_and(|agent| agent.resumable),
            ));
        }
        Some(DeliveryFailure::SubmissionUnconfirmed) => {
            let seen = after_enter(delivery).map_or_else(String::new, |seen| format!("\n{seen}"));
            return Err(Problem::Operation(format!(
                "Could not confirm delivery of {id} to {target}.{seen}\n  Tip: {check} before sending it again."
            )));
        }
        Some(DeliveryFailure::InputDraft) => {
            format!(
                "Its terminal has an unfinished draft.\n  Tip: {open}. Submit or clear the draft, then try again."
            )
        }
        Some(DeliveryFailure::InputInteraction) => {
            format!(
                "Its CLI is waiting for a menu selection, sign-in, or a response to a prompt.\n  Tip: {open} to respond, then try again."
            )
        }
        Some(DeliveryFailure::Unsupported) if recipient.is_some() => format!(
            "Facade Framework has no input rule configured for {}.\n  Tip: {open} to type directly.",
            quoted(recipient.expect("resolved recipient").cli.as_str()),
        ),
        Some(DeliveryFailure::Timeout)
            if recipient.is_some_and(|agent| agent.kind == AgentKind::Guest) =>
        {
            if timeout == 30 {
                "The guest did not read its inbox within 30 seconds.".into()
            } else {
                "The guest did not read its inbox before the delivery deadline.".into()
            }
        }
        // MSG-54: what Facade Framework saw completes the sentence.
        Some(DeliveryFailure::InputUnknown) => match delivery.seen.and_then(DeliverySeen::words) {
            Some(seen) => format!(
                "Facade Framework could not recognize the recipient's message input: {seen}.\n  \
                 Tip: {check}, then try again."
            ),
            None => format!(
                "Facade Framework could not recognize the recipient's message input.\n  \
                 Tip: {check}, then try again."
            ),
        },
        Some(DeliveryFailure::Timeout) => {
            format!(
                "The delivery deadline passed before its terminal was ready.\n  \
                 Tip: Check its terminal with 'facade attach {address}' or 'facade screen {address}', then try again."
            )
        }
        _ => sentence(&delivery.failure_words(&address)),
    };
    Err(Problem::Operation(format!(
        "Could not deliver {id} to {target}. {detail}"
    )))
}

/// What the input of an unconfirmed submission showed after Enter, where an earlier daemon stored
/// it (MSG-54).
fn after_enter(delivery: &Delivery) -> Option<&'static str> {
    if !facade_base::model::message::is_unconfirmed_submission(delivery) {
        return None;
    }
    match delivery.seen? {
        DeliverySeen::LineBreak => {
            Some("The recipient's input showed a line break after Enter was pressed.")
        }
        DeliverySeen::DraftKept => {
            Some("The recipient's input still showed the message after Enter was pressed.")
        }
        _ => None,
    }
}

/// The failure of a call about `machine`: the service's words, and what to run next.
pub(crate) fn machine_failed(machine: &str, error: anyhow::Error) -> anyhow::Error {
    let Some(body) = service_error(&error) else {
        return error;
    };
    let message = service_words(&body.message);
    let follow_up = match body.data.reason.as_str() {
        "not_found" if body.message == no_machine(machine) => FIND_MACHINE,
        "unavailable" if machine_lost(body) => CHECK_MACHINES,
        // These `invalid_argument` errors concern the remote machine's response. Report them as
        // operation failures.
        "invalid_argument"
            if body.message == SshArgumentError::Probe.to_string()
                || body.message == UNEXPECTED_HANDSHAKE =>
        {
            return Problem::Operation(message).into();
        }
        _ => return error,
    };
    Problem::OperationWithFollowUp { message, follow_up }.into()
}

/// The machine `given` names after its last `@`, as `gpu` in `a17@gpu`; else `given`.
fn machine_of(given: &str) -> &str {
    given.rsplit_once('@').map_or(given, |(_, machine)| machine)
}

/// The repair command as one line for this system's shell, or each word, control characters
/// escaped, where one needs escaping that quoting cannot give.
pub(crate) fn repair_command(words: &[String]) -> Result<String, Vec<String>> {
    let windows = cfg!(windows);
    let unsafe_word = |word: &String| {
        word.chars().any(char::is_control)
            || (windows
                && (word.contains(['"', '%', '!', '$', '`', '“', '”'])
                    || (word.ends_with('\\') && !bare_word(word, windows))))
    };
    if words.iter().any(unsafe_word) {
        return Err(words
            .iter()
            .map(|word| match word.chars().any(char::is_control) {
                true => format!("{word:?}"),
                false => word.clone(),
            })
            .collect());
    }
    Ok(words
        .iter()
        .map(|word| {
            if bare_word(word, windows) {
                word.clone()
            } else if windows {
                format!("\"{word}\"")
            } else {
                shell_word(word)
            }
        })
        .collect::<Vec<_>>()
        .join(" "))
}

/// Whether `word` needs no quoting.
fn bare_word(word: &str, windows: bool) -> bool {
    !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./@:".contains(&b) || (windows && b == b'\\'))
}

/// The settings file's failure, with the service's diagnostic, which names its path.
fn settings(error: anyhow::Error) -> anyhow::Error {
    match service_error(&error) {
        Some(body) => Problem::Settings {
            diagnostic: body.message.clone(),
        }
        .into(),
        None => error,
    }
}

/// The service's message as it is, without control characters; a single line ends with a period.
fn service_words(message: &str) -> String {
    let lines: Vec<_> = message.trim_end().lines().map(single_line).collect();
    match lines.as_slice() {
        [line] => ended(line.clone()),
        lines => lines.join("\n"),
    }
}

/// `text` ending with a period, where it does not end a sentence yet.
fn ended(mut text: String) -> String {
    if !text.is_empty() && !text.ends_with(['.', '?', '!']) {
        text.push('.');
    }
    text
}

fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => ended(format!("{}{}", first.to_uppercase(), chars.as_str())),
        None => String::new(),
    }
}

/// What `error` prints: a catalog row, the service's own words, or the error's chain.
fn words(error: &anyhow::Error) -> String {
    if let Some(problem) = error.downcast_ref::<Problem>() {
        return problem.to_string();
    }
    match service_error(error) {
        Some(body) if body.data.reason == "configuration_invalid" => Problem::Settings {
            diagnostic: body.message.clone(),
        }
        .to_string(),
        Some(body) => {
            let message = &body.message;
            if body.data.reason == "ambiguous_reference"
                && let Some(candidates) = detail::<Vec<String>>(body, "candidates")
                && candidates
                    .iter()
                    .any(|candidate| !message.contains(candidate))
            {
                format!("Error: {message}\n  Tip: Choose {}.", candidates.join(", "))
            } else {
                format!("Error: {message}")
            }
        }
        None => format!("Error: {error:#}"),
    }
}

/// Prints a command's error to stderr and returns the exit code it ends with.
pub(crate) fn report(error: &anyhow::Error) -> i32 {
    eprintln!("{}", words(error));
    exit_code(error)
}

pub(crate) fn exit_code(error: &anyhow::Error) -> i32 {
    if let Some(problem) = error.downcast_ref::<Problem>() {
        return problem.exit_code();
    }
    match service_error(error).map(|body| body.data.reason.as_str()) {
        Some("invalid_argument") => 2,
        _ => 1,
    }
}

/// Why `error` happened, without a prefix: the service's own words, or the error's chain.
pub(crate) fn cause(error: &anyhow::Error) -> String {
    match service_error(error) {
        Some(body) => body.message.clone(),
        None => format!("{error:#}"),
    }
}

/// The context of a failure to start OpenSSH for `machine add` or `connect`.
pub(crate) const NO_OPENSSH: &str = "Could not start OpenSSH";

/// Why SSH failed where it said nothing: its exit code, where it has one.
pub(crate) fn ssh_exit(code: Option<i32>) -> String {
    code.map_or_else(
        || "SSH ended without an exit code".to_string(),
        |code| format!("SSH exited with code {code}"),
    )
}

/// Why `machine serve`, which SSH runs for another machine, stopped. Like the other hidden
/// commands it prints after `facade: `; the connecting command passes it on to its reader.
#[derive(Debug)]
pub(crate) enum ServeFailure {
    /// `--home` names no absolute path.
    RelativeHome,
    /// The first frame was not a machine hello.
    NotMachineHello,
    /// The daemon closed, or sent something other than a response, after the hello.
    NoHelloAnswer,
    /// The daemon's response does not answer the hello.
    InvalidHelloAnswer,
    /// The daemon accepted the hello without a machine session.
    NoSession,
    /// The daemon's socket refused the connection.
    Socket { path: PathBuf, why: io::Error },
}

impl fmt::Display for ServeFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RelativeHome => {
                f.write_str("The Facade Framework data folder path must be absolute.")
            }
            Self::NotMachineHello => f.write_str(
                "'facade machine serve' requires a machine hello message as its first frame.",
            ),
            Self::NoHelloAnswer => {
                f.write_str("The daemon did not respond to the machine hello message.")
            }
            Self::InvalidHelloAnswer => {
                f.write_str("The daemon returned an invalid response to the machine hello message.")
            }
            Self::NoSession => f.write_str("The daemon did not open a machine session."),
            Self::Socket { path, why } => {
                write!(f, "Could not connect to {}: {why}", path.display())
            }
        }
    }
}

impl std::error::Error for ServeFailure {}

/// The line `machine serve` prints where copying one way between SSH and the daemon failed.
pub(crate) fn serve_copy_ended(to_daemon: bool, error: &io::Error) -> String {
    let direction = if to_daemon {
        "SSH input to daemon"
    } else {
        "daemon output to SSH"
    };
    format!(
        "Error: 'facade machine serve' stopped forwarding {direction}: {:?} ({error})",
        error.kind()
    )
}

/// Why Facade Framework could not be reached where the keeper exited before it reported: the last line of
/// its log, where it logged one.
pub(crate) fn keeper_exited(line: Option<&str>) -> String {
    match line {
        Some(line) => {
            format!(
                "The Facade Framework keeper exited before it was ready; its last log entry was: {line}"
            )
        }
        None => "The Facade Framework keeper exited before it was ready and wrote no log entries"
            .to_string(),
    }
}

/// The warning where the account's desktop session could not start Facade Framework and this login
/// started it instead (NET-56), with `why` in the sentence.
pub(crate) fn desktop_start_failed(why: &str) -> String {
    format!(
        "Warning: Facade Framework started in this SSH session, not in the Windows desktop \
         session, because {}.\n  Tip: After Facade Framework's agents on this machine end, open a \
         terminal on the Windows desktop using the same account as this SSH session, then run \
         'facade status'.",
        why.trim_end_matches('.')
    )
}

/// Why Facade Framework could not be reached in `seconds`: a daemon that runs but is not ready, or none.
pub(crate) fn daemon_slow(daemon_runs: bool, seconds: u64) -> String {
    if daemon_runs {
        "Facade Framework is still starting".to_string()
    } else {
        format!("The Facade Framework service did not start within {seconds} seconds")
    }
}

/// `why`, with the log that says more, as `facade daemon --detach` prints it.
pub(crate) fn see_log(why: &str, log: &Path) -> String {
    format!("{why}\n  Tip: Check {} for details.", log.display())
}

/// The context of a takeover after which this build's daemon did not respond in `seconds`.
pub(crate) fn takeover_silent(ours: &str, seconds: u64) -> String {
    format!("Facade Framework {ours} did not respond within {seconds} seconds after taking over")
}

/// Why this build could not take over from the running Facade Framework.
pub(crate) fn takeover_refused(ours: &str, theirs: &str, error: &anyhow::Error) -> String {
    format!(
        "Could not update Facade Framework from {theirs} to {ours}: {}",
        cause(error)
    )
}

/// The line a command prints where this build took over from `from`; `agents` says how many
/// agents kept running.
pub(crate) fn took_over(
    ours: &str,
    from: &str,
    agents: &str,
    took: Duration,
    hidden: bool,
) -> String {
    if hidden {
        return format!(
            "Note: Facade Framework {ours} took over from {from}. {agents} kept running ({:.1} s).",
            took.as_secs_f64()
        );
    }
    format!("Note: Updated Facade Framework from {from} to {ours}. {agents} kept running.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::before;
    use facade_base::api_v1::daemon::SendResult;
    use facade_base::api_v1::daemon::{AgentLabel, SendWait};
    use facade_base::api_v1::{ErrorBody, ErrorData};
    use serde_json::{Value, json};
    use std::io;
    use std::path::PathBuf;

    fn given(text: &str) -> String {
        text.to_string()
    }

    /// Every row of the catalog the command line words without a service, and its exit code.
    #[test]
    fn each_catalog_row_prints_its_error_and_tip() {
        let rows: Vec<(Problem, &str, i32)> = vec![
            (
                Problem::MissingCli {
                    available: vec![given("example")],
                },
                concat!(
                    "Error: No coding CLI was specified.\n",
                    "Available CLIs: example\n",
                    "Usage: facade start [OPTIONS] <CLI> [CLI_ARGS]...\n",
                    "Example: facade start codex\n",
                    "Run 'facade start --help' for examples and options."
                ),
                2,
            ),
            (
                Problem::Settings {
                    diagnostic: given("/home/you/.facade/facade.json:3:7: expected a string"),
                },
                "Error: Could not use the settings file: /home/you/.facade/facade.json:3:7: expected a \
             string\n  Tip: Please fix the settings file, then try again.",
                1,
            ),
        ];
        for (problem, lines, code) in rows {
            assert_eq!(problem.to_string(), lines, "{problem:?}");
            assert_eq!(problem.exit_code(), code, "{problem:?}");
        }
    }

    #[test]
    fn an_unreachable_framework_names_the_log_to_check() {
        let log = PathBuf::from("/home/you/.facade/framework/logs/keeper.log");
        let problem = Problem::Unreachable {
            why: given(
                "The Facade Framework keeper exited before it was ready and wrote no log entries",
            ),
            log: Some(log.clone()),
        };
        assert_eq!(
            problem.to_string(),
            format!(
                "Error: Could not connect to Facade Framework: The Facade Framework keeper exited \
             before it was ready and wrote no log entries\n  Tip: Check '{}' for details.",
                log.display()
            )
        );
        let problem = Problem::Unreachable {
            why: given("permission denied"),
            log: None,
        };
        assert_eq!(
            problem.to_string(),
            "Error: Could not connect to Facade Framework: permission denied"
        );
    }

    /// START-66: the nested keeper refusal keeps both outer Shell clauses and one inner Tip.
    #[test]
    fn start_66_the_keeper_refusal_keeps_the_existing_shell_wrappers() {
        let inner = anyhow::anyhow!(
            "Facade Framework could not verify that the keeper can request folder access for itself \
         on macOS. Startup was stopped.\n  Tip: Please update Facade Framework. If you already \
         have the latest version, report this error to the Facade Framework maintainers and \
         include your macOS version."
        );
        let failed = inner.context("Could not start keeper from /example/.keeper/facade");
        let problem = Problem::Unreachable {
            why: format!("{failed:#}"),
            log: None,
        };
        assert_eq!(
            problem.to_string(),
            "Error: Could not connect to Facade Framework: Could not start keeper from \
         /example/.keeper/facade: Facade Framework could not verify that the keeper can request \
         folder access for itself on macOS. Startup was stopped.\n  Tip: Please update Facade \
         Framework. If you already have the latest version, report this error to the Facade \
         Framework maintainers and include your macOS version."
        );
    }

    /// A service failure, as the command's call returns it.
    fn refused(reason: &str, message: &str) -> anyhow::Error {
        refusal(reason, message, Value::Null).into()
    }

    fn refusal(reason: &str, message: &str, details: Value) -> ErrorBody {
        ErrorBody {
            code: -32000,
            message: given(message),
            data: ErrorData {
                reason: given(reason),
                details: details.as_object().cloned(),
            },
        }
    }

    fn agent_label(
        agent_id: &str,
        machine: &str,
        name: &str,
        state: &str,
        resumable: bool,
    ) -> AgentLabel {
        serde_json::from_value(json!({
            "reference": { "agent_id": agent_id, "machine_id": machine },
            "address": format!("{agent_id}@{machine}"), "name": name, "cli": "fake",
            "type": if state == "online" { "guest" } else { "managed" },
            "state": state, "resumable": resumable,
        }))
        .expect("a public agent label")
    }

    #[test]
    fn shell_14_pending_stop_requires_a_resolved_number() {
        let agent = agent_label("a3", "laptop", "Painter", "idle", true);
        let busy = "Painter (a3@laptop) is already running.";
        let render = |input: &str, pending: Option<bool>| {
            let mut details = json!({ "agents": [agent] });
            if let Some(pending) = pending {
                details["stop_pending"] = json!(pending);
            }
            words(&agent_failed(
                AgentCommand::Resume,
                input,
                refusal("unavailable", busy, details).into(),
            ))
        };
        let stopping = "Error: Painter (a3@laptop) is stopping.\n  Tip: Wait until the CLI exits, then try again.";
        for number in ["a3@laptop", "a3", "#a3"] {
            assert_eq!(render(number, Some(true)), stopping);
        }
        let running = "Error: Painter (a3@laptop) is already running.\n  \
                   Tip: Run 'facade attach a3@laptop' to open its terminal.";
        assert_eq!(render("a3", None), running);
        assert_eq!(render("a3", Some(false)), running);
        assert_eq!(render("Painter", Some(true)), running);
        assert_eq!(render("a7", Some(true)), running);
    }

    #[test]
    fn a_start_without_a_cli_says_why_a_machine_s_clis_could_not_be_listed() {
        let missing = refused(
            "not_found",
            "Facade Framework is not installed on tester@devbox. Starting an agent there installs it.",
        );
        assert_eq!(
            words(&cli_list_failed("devbox", missing)),
            "Error: Could not list the CLIs on \"devbox\": Facade Framework is not installed on \
         tester@devbox. Starting an agent there installs it.\n  \
         Tip: Specify a CLI to start, for example 'facade start --machine devbox codex'."
        );
    }

    /// The daemon's words stay as they are. After them comes a command that can help.
    #[test]
    fn a_service_refusal_keeps_its_words_and_adds_the_next_step() {
        let says = |command, given: &str, reason: &str, message: &str, details: Value| {
            words(&agent_failed(
                command,
                given,
                refusal(reason, message, details).into(),
            ))
        };
        let none = "No agent or guest matches \"a9\".";
        assert_eq!(
            says(AgentCommand::Screen, "a9", "not_found", none, Value::Null),
            format!("Error: {none}\n  Tip: Run 'facade list' to find an agent.")
        );
        // Where a machine was not searched, the words say what to do about it.
        let unsearched = "No agent or guest matches \"Later\". ssh-us is sleeping and was not \
                          searched; use Later@ssh-us to target it, or run 'facade resume' to list \
                          resumable agents and sessions there.";
        let machines = json!({ "machines": [{
            "machine_id": "us-id", "short_id": "us", "name": "ssh-us", "selector": "ssh-us",
            "state": "sleeping", "status": "unavailable",
        }] });
        assert_eq!(
            says(
                AgentCommand::Attach,
                "Later",
                "not_found",
                unsearched,
                machines
            ),
            format!("Error: {unsearched}")
        );
        let missing = "Facade Framework is not installed on tester@staging; nothing was installed.";
        let details = json!({ "unreached": "not_installed" });
        assert_eq!(
            says(
                AgentCommand::Send,
                "a3@staging",
                "not_found",
                missing,
                details
            ),
            format!("Error: {missing}")
        );

        let agent = |state, resumable| json!({ "agents": [agent_label("a5", "laptop", "Nova", state, resumable)] });
        let resume = "Run 'facade resume a5@laptop' to resume it.";
        let send = "Use 'facade send a5@laptop ...' to send it a message.";
        let guest = "Nova (a5@laptop) is a guest and has no terminal.";
        for (command, reason, message, details, tip) in [
            (
                AgentCommand::Attach,
                "ended",
                "Nova (a5@laptop) has stopped.",
                agent("ended", true),
                Some(format!(
                    "Run 'facade screen a5@laptop' to read its final terminal output. {resume}"
                )),
            ),
            (
                AgentCommand::Stop,
                "ended",
                "Nova (a5@laptop) is already stopped.",
                agent("ended", true),
                Some(given(resume)),
            ),
            (
                AgentCommand::Send,
                "ended",
                "Nova (a5@laptop) has stopped and cannot receive messages.",
                agent("ended", true),
                Some(given(resume)),
            ),
            (
                AgentCommand::Send,
                "ended",
                "Nova (a5@laptop) is offline and cannot receive messages.",
                agent("ended", false),
                None,
            ),
            (
                AgentCommand::Type,
                "ended",
                "Nova (a5@laptop) has stopped and cannot accept input.",
                agent("ended", true),
                None,
            ),
            (
                AgentCommand::Attach,
                "unsupported",
                guest,
                agent("online", false),
                Some(given(send)),
            ),
            (
                AgentCommand::Type,
                "unsupported",
                guest,
                agent("online", false),
                Some(given(send)),
            ),
            (
                AgentCommand::Screen,
                "unsupported",
                guest,
                agent("online", false),
                None,
            ),
            (
                AgentCommand::Resume,
                "refused",
                "This session is already open in Nova (a5@laptop).",
                agent("idle", true),
                Some(given("Run 'facade attach a5@laptop' to open its terminal.")),
            ),
            (
                AgentCommand::Resume,
                "unavailable",
                "Nova (a5@laptop) has no saved session to resume.",
                agent("ended", false),
                None,
            ),
        ] {
            let tip = tip.map_or_else(String::new, |tip| format!("\n  Tip: {tip}"));
            assert_eq!(
                says(command, "Nova", reason, message, details),
                format!("Error: {message}{tip}")
            );
        }
    }

    #[test]
    fn an_ambiguous_reference_lists_what_it_matches() {
        let candidates = json!({ "candidates": ["a1@laptop", "a2@gpu"] });
        let multiple = "More than one agent or guest matches \"Ada\".";
        let failed = |message: &str, details: Value| {
            let error = refusal("ambiguous_reference", message, details);
            agent_failed(AgentCommand::Resume, "Ada", error.into())
        };
        assert_eq!(
            words(&failed(multiple, candidates.clone())),
            format!("Error: {multiple}\n  Tip: Choose a1@laptop, a2@gpu.")
        );
        let agents = json!([
            agent_label("a1", "laptop", "Ada", "idle", false),
            agent_label("a2", "gpu", "Ada", "working", false),
        ]);
        let sessions = json!([{ "id": "0199a1b2-c3", "cli": "codex", "title": "Fix the build" }]);
        let mut details = candidates;
        details["agents"] = agents.clone();
        let error = failed(multiple, details);
        assert_eq!(
            words(&error),
            format!(
                "Error: {multiple}\n  a1@laptop   fake   Idle\n  a2@gpu      fake   Working\n  \
                 Tip: Use the full agent address.\nExample: facade resume a1@laptop"
            )
        );
        assert_eq!(exit_code(&error), 1);
        let several = "More than one saved session matches \"Ada\".";
        assert_eq!(
            words(&failed(several, json!({ "sessions": sessions }))),
            format!(
                "Error: {several}\n  0199a1b2-c3   codex   Fix the build\n  \
                 Tip: Use the full session ID.\nExample: facade resume 0199a1b2-c3"
            )
        );
        let both = "An agent and a saved session both match \"Ada\".";
        let details = json!({ "agents": [agents[0]], "sessions": sessions });
        assert_eq!(
            words(&failed(both, details)),
            format!(
                "Error: {both}\n  a1@laptop     fake    Idle\n  0199a1b2-c3   codex   Fix the build\n  \
                 Tip: Use the full agent address or the full session ID.\nExample: facade resume a1@laptop"
            )
        );
    }

    /// A stop of several targets prints each failure and shared guidance once.
    #[test]
    fn a_batch_stop_keeps_its_guidance_apart() {
        let none = "No agent or guest matches \"nobody\".";
        let missing = agent_failed(AgentCommand::Stop, "nobody", refused("not_found", none));
        assert_eq!(
            stop_diagnostic(&missing, true),
            (
                format!("Error: {none}"),
                Some("Run 'facade list' to check running agents and connected guests."),
            )
        );
        let message = "Cursor (a5@laptop) is a guest and cannot be stopped by Facade Framework.";
        let guest = stop_failed(
            "a5@laptop",
            Some(&agent_label("a5", "laptop", "Cursor", "online", false)),
            refusal("unsupported", message, Value::Null),
        );
        assert_eq!(
            stop_diagnostic(&guest, false),
            (
                format!("Error: {message}\n  Tip: Stop the guest from the application running it."),
                None,
            )
        );
        assert_eq!(
            stop_diagnostic(&guest, true),
            (format!("Error: {message}"), None)
        );
        let machine = serde_json::from_value(json!({
            "machine_id": "gpu-id", "short_id": "gpu", "name": "gpu", "selector": "gpu",
            "state": "unreachable", "status": "unavailable",
            "error": "Could not connect to gpu at me@gpu: the connection was refused.",
        }))
        .unwrap();
        assert_eq!(
            stop_diagnostic(&machine_stop_failed(&machine).into(), true),
            (
                given(
                    "Error: Could not stop agents on gpu. Could not connect to gpu at me@gpu: the \
                     connection was refused."
                ),
                Some(CHECK_MACHINES),
            )
        );
    }

    /// SHELL-17. A timed-out local wait has no receipt, even when the transport carries errno text.
    #[test]
    fn a_local_send_timeout_reports_an_unknown_outcome() {
        let timeout = || {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "Resource temporarily unavailable (os error 11)",
            )
            .into()
        };
        let inbox = send_failed(SendWait::Inbox, "ada", 4, timeout());
        assert_eq!(
            words(&inbox),
            "Error: Could not confirm that the message was saved in ada's inbox. Confirm with the \
             recipient before sending it again."
        );
        assert_eq!(exit_code(&inbox), 1);
        for (mode, awaited) in [
            (SendWait::Delivery, "delivery confirmation"),
            (SendWait::Result, "a reply"),
        ] {
            let error = send_failed(mode, "ada", 4, timeout());
            assert_eq!(
                words(&error),
                format!(
                    "Error: The send to ada timed out while waiting for {awaited}.\n\
                 The message may not have been saved in the inbox, may still be queued, or may already have been delivered.\n  \
                 Tip: For a managed agent, run 'facade screen -- ada' to check its terminal. \
                 Confirm with the recipient before sending it again."
                )
            );
            assert_eq!(exit_code(&error), 1);
        }
    }

    /// What the daemon says about a message needs nothing after it, however the command waits.
    #[test]
    fn the_service_says_what_became_of_a_message() {
        let unconfirmed = save_unconfirmed("a3@gpu");
        let lost = json!({ "execution": "outcome_unknown", "machines": [] });
        for mode in [SendWait::Inbox, SendWait::Delivery, SendWait::Result] {
            let error = refusal("unavailable", &unconfirmed, lost.clone());
            let error = send_failed(mode, "nova", 30, error.into());
            assert_eq!(words(&error), format!("Error: {unconfirmed}"));
            assert_eq!(exit_code(&error), 1);
        }
        for (reason, message) in [
            (
                "unavailable",
                "Could not check for a reply to m12@laptop. The message was delivered.",
            ),
            (
                "cancelled",
                "Stopped waiting for a reply to m12@laptop. The message was delivered.",
            ),
        ] {
            let saved = json!({ "message_ref": { "machine_id": "laptop", "message_id": "m12" } });
            let error = refusal(reason, message, saved);
            let error = send_failed(SendWait::Result, "nova", 30, error.into());
            assert_eq!(words(&error), format!("Error: {message}"));
        }
        let unsent = "gpu: The machine session closed. The request did not run.";
        let lost = json!({ "execution": "not_executed" });
        let error = send_failed(
            SendWait::Inbox,
            "a3@gpu",
            30,
            refusal("unavailable", unsent, lost).into(),
        );
        assert_eq!(
            words(&error),
            format!("Error: {unsent}\n  Tip: {CHECK_MACHINES}")
        );
    }

    #[test]
    fn a_reply_timeout_names_the_message_by_its_machine() {
        let machine = "2fd90b5c-4dde-4f33-bb78-3a42d5bf679e";
        let message_ref = json!({ "machine_id": machine, "message_id": "m51" });
        let timeout = || -> anyhow::Error {
            refusal(
                "reply_timeout",
                "No reply before the deadline. The message was delivered.",
                json!({ "message_ref": message_ref }),
            )
            .into()
        };
        let addressed = refusal(
            "reply_timeout",
            "No reply to m51@ssh-eu was received before the deadline. The message was delivered.",
            json!({ "message_ref": message_ref, "message_address": "m51@ssh-eu" }),
        );
        let named = send_failed(SendWait::Result, "worker", 8, addressed.into());
        assert_eq!(
            words(&named),
            "Error: No reply to m51@ssh-eu was received within 8 seconds. The message was delivered."
        );
        let written = send_failed(SendWait::Result, "a1@ssh-eu", 8, timeout());
        assert_eq!(
            words(&written),
            "Error: No reply to m51@ssh-eu was received within 8 seconds. The message was delivered."
        );
        let unknown = send_failed(SendWait::Result, "worker", 8, timeout());
        assert_eq!(
            words(&unknown),
            format!(
                "Error: No reply to m51@{machine} was received within 8 seconds. The message was \
             delivered."
            )
        );
    }

    #[test]
    fn a_settings_file_that_cannot_be_used_gets_the_fix_tip() {
        let said = words(&refused(
            "configuration_invalid",
            "/home/you/.facade/facade.json:3:7: expected a string",
        ));
        assert_eq!(
            said,
            "Error: Could not use the settings file: /home/you/.facade/facade.json:3:7: expected a \
         string\n  Tip: Please fix the settings file, then try again."
        );
    }

    #[test]
    fn a_machine_command_keeps_the_service_s_words() {
        let failed = |reason: &str, message: &str, details: Value| {
            let error = machine_failed("lab", refusal(reason, message, details).into());
            (words(&error), exit_code(&error))
        };
        let none = no_machine("lab");
        assert_eq!(
            failed("not_found", &none, Value::Null),
            (
                format!("Error: {none}\n  Tip: Run 'facade machine list' to find a machine."),
                1
            )
        );
        let lost = "lab: The machine session closed. The result is unknown.";
        assert_eq!(
            failed(
                "unavailable",
                lost,
                json!({ "execution": "outcome_unknown" })
            ),
            (format!("Error: {lost}\n  Tip: {CHECK_MACHINES}"), 1)
        );
        for sent in [&*SshArgumentError::Probe.to_string(), UNEXPECTED_HANDSHAKE] {
            assert_eq!(
                failed("invalid_argument", sent, Value::Null),
                (format!("Error: {sent}"), 1)
            );
        }
        let message = "No offered API version is supported.";
        let incompatible = refusal(
            "protocol_incompatible",
            message,
            json!({ "supported_api_versions": [1] }),
        );
        let error = machine_failed("lab", incompatible.into());
        assert_eq!(words(&error), format!("Error: {message}"));
        assert_eq!(exit_code(&error), 1);
    }

    /// If the remote machine does not confirm a stop, the error names the resolved agent and says
    /// its exit could not be confirmed.
    #[test]
    fn an_unconfirmed_remote_stop_names_the_resolved_agent() {
        let body = refusal(
            "unavailable",
            "gpu: The machine session closed. The result is unknown.",
            json!({
                "execution": "outcome_unknown",
                "machine": { "machine_id": "3f9a2c1d-0000-4000-8000-000000000000", "name": "gpu" },
            }),
        );
        let agent = agent_label("a17", "gpu", "Pixel", "idle", false);
        let error = stop_failed("a17@gpu", Some(&agent), body);
        assert_eq!(
            words(&error),
            "Error: Could not confirm that Pixel (a17@gpu) stopped. gpu: The machine session closed. The \
             result is unknown.\n  Tip: Run 'facade status a17@gpu' to check its state."
        );
    }

    /// `stop` of a name that some machines did not answer says which, as any command does.
    #[test]
    fn a_name_search_some_machines_did_not_answer_names_them_for_stop() {
        let message = "Could not complete the lookup on gpu. gpu: The request timed out. The result is \
                       unknown.";
        let body = refusal(
            "unavailable",
            message,
            json!({
                "execution": "not_executed",
                "unanswered": [{ "machine_id": "3f9a2c1d-0000-4000-8000-000000000000", "name": "gpu" }],
            }),
        );
        let error = agent_failed(AgentCommand::Stop, "Pixel", body.into());
        assert_eq!(
            words(&error),
            format!("Error: {message}\n  Tip: {CHECK_MACHINES}")
        );
    }

    /// A start says what it could not do, then the service's words with their own tip and list. It
    /// adds a tip where the reader can go on from here.
    #[test]
    fn a_start_names_its_cli_before_the_service_s_words() {
        let start = |reason: &str, message: &str, details: Value| {
            let error = start_failed(
                "codex",
                Some("gpu"),
                refusal(reason, message, details).into(),
            );
            assert_eq!(exit_code(&error), 1);
            words(&error)
        };
        let prefix = "Error: Could not start \"codex\" on gpu.";
        let missing = "codex was not found on the terminal's PATH.\n  Tip: If codex is installed, \
                       add its folder to PATH or set clis.codex.program in facade.json to the \
                       full path of the executable.\nAvailable CLIs: claude.";
        let details = json!({ "program_not_on_path": { "program": "codex" } });
        assert_eq!(
            start("not_found", missing, details),
            format!("{prefix} {missing}")
        );
        let worktree = "The worktree path /work.worktrees/x is already in use";
        assert_eq!(
            start("worktree_failed", worktree, Value::Null),
            format!("{prefix} {worktree}.")
        );
        let unreachable = "Could not connect to gpu at me@gpu: the connection was refused.";
        assert_eq!(
            start(
                "unavailable",
                unreachable,
                json!({ "execution": "not_executed" })
            ),
            format!("{prefix} {unreachable}\n  Tip: {CHECK_MACHINES}")
        );
    }

    /// The reader's mistake, and a start that may have run, are not called a failed start.
    #[test]
    fn a_start_that_may_have_run_is_not_called_failed() {
        let unknown = "gpu: The machine session closed. The result is unknown.";
        let details = json!({ "execution": "outcome_unknown" });
        let error = refusal("unavailable", unknown, details);
        assert_eq!(
            words(&start_failed("codex", Some("gpu"), error.into())),
            format!("Error: {unknown}\n  Tip: {CHECK_MACHINES}")
        );
        let cut = start_failed("codex", None, CutOffError.into());
        assert_eq!(words(&cut), format!("Error: {CutOffError}"));
        for machine in [None, Some("gpu")] {
            let lost = refused("internal", START_WITHOUT_RESULT);
            assert_eq!(
                words(&start_failed("codex", machine, lost)),
                format!("Error: {START_WITHOUT_RESULT}.")
            );
        }

        let unlisted = "CLI \"codx\" is not configured.\nAvailable CLIs: claude, codex.";
        let error = |machine| {
            let details = json!({ "available_clis": ["claude", "codex"] });
            let error = refusal("invalid_argument", unlisted, details);
            words(&start_failed("codx", machine, error.into()))
        };
        assert_eq!(
            error(None),
            format!(
                "Error: {unlisted}\n  Tip: Please add the custom CLI to facade.json. Run 'facade \
                 status' to find the file."
            )
        );
        assert_eq!(
            error(Some("gpu")),
            format!(
                "Error: {unlisted}\n  Tip: Please add the custom CLI to facade.json on gpu (default: \
                 ~/.facade/facade.json)."
            )
        );
        let none = no_machine("lab");
        let error = refused("not_found", &none);
        assert_eq!(
            words(&start_failed("codex", Some("lab"), error)),
            format!("Error: {none}\n  Tip: Run 'facade machine list' to find a machine.")
        );
    }

    #[test]
    fn a_resume_without_its_program_names_the_agent() {
        let missing = "opencode was not found on PATH. Facade Framework reads PATH from zsh as a \
                       login shell without a terminal. This reads ~/.zprofile but not ~/.zshrc.";
        let details = json!({
            "program_not_on_path": { "program": "opencode" },
            "agents": [agent_label("a1", "devbox", "Ada", "ended", true)],
        });
        let error = refusal("not_found", missing, details);
        assert_eq!(
            words(&agent_failed(AgentCommand::Resume, "Ada", error.into())),
            format!("Error: Could not resume Ada (a1@devbox). {missing}")
        );
    }

    /// Input that arrived in part gets the command that shows what arrived.
    #[test]
    fn partial_input_says_to_check_the_terminal() {
        let partial = "Agent a3 stopped. The terminal received 2 of 5 input steps.";
        let details = json!({ "agents": [agent_label("a3", "laptop", "Nova", "ended", true)] });
        let error = |sequence| {
            let error = refusal("partial_input", partial, details.clone());
            words(&type_failed("Nova", sequence, error.into()))
        };
        assert_eq!(
            error(true),
            format!(
                "Error: {partial}\n  Tip: Run 'facade screen a3@laptop' to check its terminal before \
                 typing it again."
            )
        );
        assert_eq!(error(false), format!("Error: {partial}"));
    }

    #[test]
    fn the_service_s_words_keep_their_lines_and_end_as_a_sentence() {
        for (message, printed) in [
            (
                "The folder /x does not exist",
                "The folder /x does not exist.",
            ),
            ("Is it running?", "Is it running?"),
            ("one\u{1b}[31m\r\n  Tip: two", "one [31m\n  Tip: two"),
        ] {
            assert_eq!(service_words(message), printed);
        }
    }

    /// NET-56: the cold-start warning keeps the recorded reason and ends it with one period.
    #[test]
    fn net_56_desktop_start_warning_keeps_the_reason_and_two_lines() {
        for (why, reason) in [
            ("OpenConsole.exe is missing", "OpenConsole.exe is missing"),
            (
                "schtasks.exe /create reported: ERROR: Access is denied.",
                "schtasks.exe /create reported: ERROR: Access is denied",
            ),
            (
                "schtasks.exe /run failed with exit code 1",
                "schtasks.exe /run failed with exit code 1",
            ),
            ("schtasks.exe /run failed", "schtasks.exe /run failed"),
        ] {
            assert_eq!(
                desktop_start_failed(why),
                format!(
                    "Warning: Facade Framework started in this SSH session, not in the Windows \
                 desktop session, because {reason}.\n  Tip: After Facade Framework's agents on this \
                 machine end, open a terminal on the Windows desktop using the same account as \
                 this SSH session, then run 'facade status'."
                )
            );
        }
    }

    /// The advice for a machine that could not be reached follows `unreached`, not the words of the
    /// message: where no connection is saved, what to run on either machine; otherwise the usual
    /// check.
    #[test]
    fn an_unreached_machine_gets_the_advice_its_reason_calls_for() {
        let failed = |message: &str, unreached: Value| {
            let mut details = json!({
                "execution": "not_executed",
                "machine": { "machine_id": "laptop-id", "name": "laptop" },
            });
            if !unreached.is_null() {
                details["unreached"] = unreached;
            }
            words(&query_failed(
                "list",
                Some("laptop"),
                refusal("unavailable", message, details).into(),
            ))
        };
        let unsaved = "Could not reach laptop: it is not connected, and this machine has no saved \
                   connection to it. The request did not run.";
        assert_eq!(
            failed(unsaved, json!("no_saved_connection")),
            format!(
                "Error: {unsaved}\n  Tip: On laptop, run 'facade machine connect' to connect to this \
             machine, or run 'facade machine add' here to save a connection to laptop."
            )
        );
        let through = "Could not reach laptop through middle: the connection was refused.";
        assert_eq!(
            failed(through, json!("saved_hop")),
            format!(
                "Error: {through}\n  Tip: Run 'facade machine list' to check the connection status."
            )
        );
        assert_eq!(
            failed(unsaved, Value::Null),
            format!("Error: {unsaved}\n  Tip: {CHECK_MACHINES}")
        );
    }

    /// A query that found no Facade Framework on the machine it names shows the service's words
    /// alone: they say that nothing was installed and what installs it.
    #[test]
    fn a_query_without_an_installation_says_what_installs_it() {
        let missing = "Facade Framework is not installed on tester@staging; nothing was installed. \
                   Start an agent there over a direct connection, or use the CLI command \
                   'facade machine add' to install it.";
        for command in ["list", "resume"] {
            let refused = refusal(
                "not_found",
                missing,
                json!({ "unreached": "not_installed" }),
            );
            assert_eq!(
                words(&query_failed(command, Some("staging"), refused.into())),
                format!("Error: {missing}")
            );
        }
    }

    fn receipt(delivery: Value) -> SendResult {
        serde_json::from_value(json!({
            "id": "m42@peer",
            "recipient": {
                "reference": { "agent_id": "a3", "machine_id": "peer-id" },
                "address": "a3@peer", "type": "managed", "name": "Pixel", "cli": "claude",
                "state": "idle", "resumable": false,
            },
            "message": {
                "message_id": "m42", "from": "command_line", "to": "a3", "text": "hi",
                "at": before(1), "delivery": delivery,
            },
        }))
        .expect("a valid send result")
    }

    #[test]
    fn waiting_for_delivery_prints_a_success_receipt_after_delivery() {
        for via in ["terminal", "read"] {
            let result = receipt(json!({
                "status": "success", "text_written": "full", "delivered_via": via
            }));
            assert_eq!(
                delivery_receipt(&result, "a3@peer", 30).unwrap(),
                "Delivered m42@peer to Pixel (a3@peer)."
            );
        }
        let waiting = delivery_receipt(
            &receipt(json!({ "status": "pending", "text_written": "none" })),
            "a3@peer",
            30,
        )
        .expect_err("a pending delivery has no successful receipt");
        assert!(
            waiting
                .to_string()
                .starts_with("Error: Could not deliver m42@peer to Pixel (a3@peer).")
        );
        let unconfirmed = delivery_receipt(
            &receipt(json!({
                "status": "failure", "reason": "submission_unconfirmed", "text_written": "full",
                "enter_written": true,
            })),
            "a3@peer",
            30,
        )
        .expect_err("an unconfirmed delivery fails");
        assert_eq!(
            unconfirmed.to_string(),
            "Error: Could not confirm delivery of m42@peer to Pixel (a3@peer).\n  \
         Tip: Check the recipient's terminal with 'facade attach a3@peer' or 'facade screen a3@peer' \
         before sending it again."
        );
        let failed = delivery_receipt(
            &receipt(json!({
                "status": "failure", "reason": "input_draft", "text_written": "none"
            })),
            "a3@peer",
            30,
        )
        .expect_err("a held message fails");
        assert_eq!(
            failed.to_string(),
            "Error: Could not deliver m42@peer to Pixel (a3@peer). Its terminal has an unfinished draft.\n  \
         Tip: Open its terminal with 'facade attach a3@peer'. Submit or clear the draft, then try again."
        );
    }

    /// MSG-54: the complete receipt says what Facade Framework saw and how to check before
    /// resending.
    #[test]
    fn a_failed_receipt_says_what_facade_saw_of_the_input() {
        for (seen, line) in [
            (
                "line_break",
                "The recipient's input showed a line break after Enter was pressed.",
            ),
            (
                "draft_kept",
                "The recipient's input still showed the message after Enter was pressed.",
            ),
        ] {
            let unconfirmed = delivery_receipt(
                &receipt(json!({
                    "status": "failure", "reason": "submission_unconfirmed", "seen": seen,
                    "text_written": "full", "enter_written": true,
                })),
                "a3@peer",
                30,
            )
            .expect_err("an unconfirmed delivery fails")
            .to_string();
            assert_eq!(
                unconfirmed,
                format!(
                    "Error: Could not confirm delivery of m42@peer to Pixel (a3@peer).\n{line}\n  \
                 Tip: Check the recipient's terminal with 'facade attach a3@peer' or \
                 'facade screen a3@peer' before sending it again."
                )
            );
        }
        let unknown = |seen: Option<&str>| {
            let mut delivery = json!({
                "status": "failure", "reason": "input_unknown", "text_written": "none",
                "enter_written": false,
            });
            if let Some(seen) = seen {
                delivery["seen"] = json!(seen);
            }
            delivery_receipt(&receipt(delivery), "a3@peer", 30)
                .expect_err("an unrecognized input fails")
                .to_string()
        };
        let seen = unknown(Some("no_cursor"));
        assert_eq!(
            seen,
            "Error: Could not deliver m42@peer to Pixel (a3@peer). Facade Framework could not \
         recognize the recipient's message input: the CLI showed no cursor.\n  \
         Tip: Check the recipient's terminal with 'facade attach a3@peer' or 'facade screen a3@peer', \
         then try again."
        );
        let unseen = unknown(None);
        assert_eq!(
            unseen,
            "Error: Could not deliver m42@peer to Pixel (a3@peer). Facade Framework could not \
         recognize the recipient's message input.\n  \
         Tip: Check the recipient's terminal with 'facade attach a3@peer' or 'facade screen a3@peer', \
         then try again."
        );
    }
}
