//! What a failed command prints: the catalog of failures whose cause the command knows, and, for
//! every other failure of Facade Framework's services, the service's own words without its reason code.
//! Also the words of the failures that make them up, of `machine serve`'s failures, and the line
//! a command prints on taking over an older running Facade Framework.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use facade_base::address::{
    AgentAddress, AgentKey, default_machine_name, format_message_address, parse_agent_address,
    short_machine_id,
};
use facade_base::api_v1::ErrorBody;
use facade_base::api_v1::daemon::{
    AgentLabel, MachineQuery, MachineState, MessageRef, QueryStatus, SendResult, SendWait,
};
use facade_base::api_v1::daemon_client::Cut;
use facade_base::model::error::ProgramNotOnPath;
use facade_base::model::machine::{ExecutionOutcome, Unreached};
use facade_base::model::message::{
    DeliveredVia, Delivery, DeliveryFailure, DeliverySeen, DeliveryStatus,
};
use facade_base::model::terminal::display_line;
use facade_base::model::{
    agent::{AgentKind, AgentState, SessionMatch},
    machine::MachineIdentity,
};
use serde::de::DeserializeOwned;

use crate::output::single_line;

/// The service's refusal of a machine reference that names no machine.
const NO_MACHINE: &str = "No machine matches that address";

/// How the service begins its refusal where SSH found no `facade` on the other machine.
const NO_FACADE: &str = "SSH could not find facade on ";

/// How the service begins its refusal where the other machine's startup files printed text.
const STARTUP_PRINTS: &str = "Unexpected SSH stdout during the machine handshake";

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
    /// An operation wanted a running agent and Facade Framework found an ended one.
    Ended { diagnostic: String, agent: String },
    /// The start command omitted the CLI name.
    MissingCli { available: Vec<String> },
    /// Facade Framework could not be reached or started; `log` is the log that says why, where known.
    Unreachable { why: String, log: Option<PathBuf> },
    /// Facade Framework's settings file cannot be used.
    Settings { diagnostic: String },
    /// No machine has the name or ID the reader gave.
    NoMachine { given: String },
    /// The request's machine could not be reached.
    MachineUnreachable { diagnostic: String },
    /// A machine stopped responding after a call reached it, so its result is unknown.
    MachineStoppedResponding { machine: String },
    /// SSH reached the other machine, but no `facade` there.
    NoFacade { destination: String },
    /// The other machine's shell startup files printed text into the connection.
    StartupPrints { destination: String },
    /// Two running machines share a machine ID: a copied Facade home.
    SameMachineId { short: String, paths: [String; 2] },
    /// A saved connection's SSH needs a person: the command that repairs it.
    SshLogin {
        machine: String,
        repair: Vec<String>,
    },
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
            Problem::Ended { diagnostic, agent } => (
                service_words(diagnostic),
                Some(format!(
                    "Run 'facade screen {agent}' to read its final terminal output or 'facade resume {agent}' to resume it."
                )),
            ),
            Problem::MissingCli { available } => {
                let choices = if available.is_empty() {
                    "  Tip: Please install a coding CLI or check its configuration in facade.json.".into()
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
            Problem::NoMachine { given } => (
                format!("No machine matches '{given}'."),
                Some("Run 'facade machine list' to find a machine.".into()),
            ),
            Problem::MachineUnreachable { diagnostic } => (
                service_words(diagnostic),
                Some("Run 'facade machine list' to check the connection status.".into()),
            ),
            Problem::MachineStoppedResponding { machine } => (
                format!("Could not confirm the result because {machine} stopped responding."),
                Some("Run 'facade machine list' to check the connection status.".into()),
            ),
            Problem::NoFacade { destination } => (
                format!("Could not find Facade Framework on {destination}."),
                Some(format!(
                    "Please run the Facade Framework installer on {destination}, then try again."
                )),
            ),
            Problem::StartupPrints { destination } => (
                format!(
                    "The shell startup files on {destination} print text that prevents the \
                     connection."
                ),
                Some(
                    "Please change the shell startup files so they print no text when SSH runs a \
                     command, then try again."
                        .into(),
                ),
            ),
            Problem::SameMachineId { short, paths } => (
                format!(
                    "Two running machines have the same ID {short}: {} and {}.",
                    paths[0], paths[1]
                ),
                Some(
                    "The Facade Framework data folder was copied. Please use a new, empty data folder \
                     for the copied installation."
                        .into(),
                ),
            ),
            Problem::SshLogin { machine, repair } => (
                format!("SSH login is required for {machine}."),
                Some(repair_tip(repair)),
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

pub(crate) fn machine_query_failed(machine: &MachineQuery) -> Problem {
    connection_failed(&machine.name, &machine_query_detail(machine), None)
}

fn connection_failed(machine: &str, detail: &str, unreached: Option<Unreached>) -> Problem {
    // Where the service says why it could not reach the machine, its words name the machine and
    // the cause. Where no connection is saved, add what can be run; through another machine, the
    // usual check applies.
    match unreached {
        Some(Unreached::SavedHop) => Problem::OperationWithFollowUp {
            message: single_line(detail),
            follow_up: CHECK_MACHINES,
        },
        Some(Unreached::NoSavedConnection) => {
            let machine = single_line(machine);
            Problem::Operation(format!(
                "{}\n  Tip: On {machine}, run 'facade machine connect' to connect to this machine, or run 'facade machine add' here to save a connection to {machine}.",
                single_line(detail)
            ))
        }
        Some(Unreached::NotInstalled) | None => Problem::OperationWithFollowUp {
            message: format!(
                "Could not connect to machine {}: {}",
                quoted(machine),
                single_line(detail)
            ),
            follow_up: CHECK_MACHINES,
        },
    }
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

fn machine_failure(command: &str, selector: &str, error: &ErrorBody) -> Option<Problem> {
    let diagnostic = service_words(&error.message);
    match error.data.reason.as_str() {
        "ambiguous_reference" => {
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
            let selection = if machines.iter().all(|machine| machine.name == selector) {
                "is named"
            } else {
                "matches"
            };
            let cli = if command == "start" { " codex" } else { "" };
            let example = if matches!(command, "start" | "list" | "resume") {
                format!("Example: facade {command} --machine {example}{cli}")
            } else if command == "stop --machine" {
                format!("Example: facade stop --machine {example}")
            } else {
                "Use the machine ID in the agent address.".into()
            };
            Some(Problem::Operation(format!(
                "More than one machine {selection} {}.\n{}\n  \
                 Tip: Run 'facade machine list' and use the full machine ID.\n{example}",
                quoted(selector),
                candidate_rows(&rows)
            )))
        }
        "not_found" if error.message == NO_MACHINE => Some(Problem::OperationWithFollowUp {
            message: format!("No machine matches {}.", quoted(selector)),
            follow_up: FIND_MACHINE,
        }),
        "unavailable" | "ssh_interaction_required" => {
            let unreached = detail::<Unreached>(error, "unreached");
            let machines = detail::<Vec<MachineQuery>>(error, "machines").unwrap_or_default();
            if let Some(machine) = machines.first() {
                let detail = machine
                    .error
                    .as_deref()
                    .or(machine.ssh_error.as_deref())
                    .unwrap_or(&diagnostic);
                return Some(connection_failed(&machine.name, detail, unreached));
            }
            if detail(error, "execution") != Some(ExecutionOutcome::NotExecuted)
                || !detail::<Vec<MachineIdentity>>(error, "unanswered")
                    .unwrap_or_default()
                    .is_empty()
            {
                return None;
            }
            let machine = detail::<MachineIdentity>(error, "machine")?;
            Some(connection_failed(&machine.name, &diagnostic, unreached))
        }
        _ => None,
    }
}

pub(crate) fn query_failed(
    command: &str,
    machine: Option<&str>,
    error: anyhow::Error,
) -> anyhow::Error {
    if let Some(machine) = machine
        && let Some(body) = service_error(&error)
    {
        if let Some(problem) = machine_failure(command, machine, body) {
            return problem.into();
        }
        let unreached = detail(body, "unreached");
        if matches!(
            body.data.reason.as_str(),
            "unavailable" | "ssh_interaction_required"
        ) {
            return connection_failed(machine, &service_words(&body.message), unreached).into();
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
    if let Some(problem) = machine_failure("start", machine, body) {
        return problem.into();
    }
    Problem::Operation(format!(
        "Could not list the CLIs on {}: {}\n  Tip: Specify a CLI to start, for example 'facade start --machine {} codex'.",
        quoted(machine),
        single_line(&service_words(&body.message)),
        single_line(machine)
    ))
    .into()
}

pub(crate) fn start_failed(
    cli: &str,
    machine: Option<&str>,
    branch: Option<&str>,
    error: anyhow::Error,
) -> anyhow::Error {
    let body = service_error(&error);
    if let Some(body) = body {
        if let Some(machine) = machine
            && let Some(problem) = machine_failure("start", machine, body)
        {
            return problem.into();
        }
        if body.data.reason == "configuration_invalid" {
            return settings(error);
        }
        // LIFE-48: the session refusal has a one-line MCP body and separate Shell guidance.
        if body.data.reason == "invalid_argument"
            && body.message.contains(" does not report which session ")
            && let Some((message, tip)) = body.message.split_once(". Use ")
        {
            return Problem::Operation(format!("{message}.\n  Tip: Use {tip}")).into();
        }
        if body.data.reason == "invalid_argument" && body.message.starts_with("No CLI ") {
            let choices = detail::<Vec<String>>(body, "available_clis").unwrap_or_default();
            let on = machine.map_or_else(String::new, |name| format!(" on {}", single_line(name)));
            let help = if machine.is_some() {
                format!(
                    "Please add the custom CLI to facade.json{on} (default: ~/.facade/facade.json)."
                )
            } else {
                "Please add the custom CLI to facade.json. Run 'facade status' to find the file."
                    .into()
            };
            let choices = if choices.is_empty() {
                String::new()
            } else {
                format!("\n{}", available_clis(&choices))
            };
            return Problem::Operation(format!(
                "CLI {} is not configured{on}.{choices}\n  Tip: {help}",
                quoted(cli)
            ))
            .into();
        }
    }

    let local = || default_machine_name(&facade_base::system::hostname().unwrap_or_default());
    let name = machine.map_or_else(local, single_line);
    let diagnostic = if let Some(body) = body.filter(|body| body.data.reason == "not_found") {
        single_line(body.message.lines().next().unwrap_or_default())
    } else {
        single_line(&cause(&error))
    };
    let reason = body.map(|body| body.data.reason.as_str());
    let (operation, detail) = match (branch, reason) {
        (Some(branch), Some(reason)) if is_worktree_failure(branch, reason, &diagnostic) => {
            let detail = if diagnostic
                == format!("Branch {branch} already exists; use a new branch name")
            {
                format!("Branch {} already exists.", quoted(branch))
            } else if let Some(folder) = diagnostic.strip_suffix(" is not in a Git repository") {
                format!("{folder} is not a Git repository.")
            } else {
                sentence(&diagnostic)
            };
            (
                format!("Could not create worktree {}", quoted(branch)),
                detail,
            )
        }
        _ => (
            format!("Could not start {}", quoted(cli)),
            body.and_then(|body| detail::<ProgramNotOnPath>(body, "program_not_on_path"))
                .map_or_else(|| start_detail(&diagnostic), not_on_path),
        ),
    };
    Problem::Operation(format!("{operation} on {name}. {detail}")).into()
}

fn is_worktree_failure(branch: &str, reason: &str, diagnostic: &str) -> bool {
    reason == "worktree_failed"
        || (reason == "invalid_argument"
            && (diagnostic == format!("Branch {branch} already exists; use a new branch name")
                || diagnostic.ends_with(" is not in a Git repository")
                || diagnostic.ends_with(" has no commits yet")
                || diagnostic.starts_with("Invalid branch name ")
                || diagnostic.ends_with(" must be the literal name of the new branch")))
}

/// A start's program missing from the PATH, and where that PATH came from the login shell, which
/// file to change.
fn not_on_path(missing: ProgramNotOnPath) -> String {
    let program = single_line(&missing.program);
    let Some(hint) = missing.login_shell else {
        return format!("{program} was not found on PATH.");
    };
    // The advice ends with a tip line of its own, which stays a line.
    let (fact, tip) = match hint.split_once(TIP_LINE) {
        Some((fact, tip)) => (fact, format!("{TIP_LINE}{}", single_line(tip))),
        None => (hint.as_str(), String::new()),
    };
    format!(
        "{program} was not found on PATH. {}{tip}",
        single_line(fact)
    )
}

fn start_detail(diagnostic: &str) -> String {
    if let Some(folder) = diagnostic
        .strip_prefix("The folder ")
        .and_then(|text| text.strip_suffix(" does not exist"))
    {
        return format!("The working directory {} does not exist.", quoted(folder));
    }
    if let Some(text) = diagnostic.strip_suffix(" is not a program that can be run")
        && let Some((_, program)) = text.split_once(", and ")
    {
        return format!("{program} cannot be run.");
    }
    sentence(diagnostic)
}

fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let end = if text.ends_with(['.', '?', '!']) {
        ""
    } else {
        "."
    };
    format!("{}{}{end}", first.to_uppercase(), chars.as_str())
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
    let agents = detail::<Vec<AgentLabel>>(body, "agents").unwrap_or_default();
    let agents = if agents.is_empty() {
        resolved.map_or(&[][..], std::slice::from_ref)
    } else {
        agents.as_slice()
    };
    let reason = body.data.reason.as_str();
    let diagnostic = service_words(&body.message);
    // A resume whose CLI is not on the PATH says so, and where to add it, as a start does.
    if matches!(command, AgentCommand::Resume)
        && let Some(missing) = detail::<ProgramNotOnPath>(body, "program_not_on_path")
    {
        let target = agents.first().map_or_else(|| quoted(input), label);
        return Problem::Operation(format!(
            "Could not resume {target}. {}",
            not_on_path(missing)
        ))
        .into();
    }
    let sessions = detail::<Vec<SessionMatch>>(body, "sessions").unwrap_or_default();
    if reason == "ambiguous_reference" && !sessions.is_empty() && agents.is_empty() {
        let rows: Vec<_> = sessions
            .iter()
            .map(|session| {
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
            })
            .collect();
        return Problem::Operation(format!(
            "More than one saved session matches {}.\n{}\n  \
             Tip: Use the full session ID.\n{}",
            quoted(input),
            candidate_rows(&rows),
            command.example(&sessions[0].id),
        ))
        .into();
    }
    if reason == "ambiguous_reference" && agents.len() > 1 && sessions.is_empty() {
        let rows: Vec<_> = agents
            .iter()
            .map(|agent| {
                vec![
                    agent.address.clone(),
                    agent.cli.clone(),
                    state_name(agent.state).into(),
                ]
            })
            .collect();
        let active = if agents.iter().all(|agent| agent.state != AgentState::Ended) {
            "active "
        } else {
            ""
        };
        let selection = if agents.iter().all(|agent| agent.name.trim() == input.trim()) {
            "is named"
        } else {
            "matches"
        };
        return Problem::Operation(format!(
            "More than one {active}agent or guest {selection} {}.\n{}\n  \
             Tip: Use the full agent address.\n{}",
            quoted(input),
            candidate_rows(&rows),
            command.example(&agents[0].address),
        ))
        .into();
    }
    if let [agent] = agents {
        if matches!(command, AgentCommand::Resume)
            && reason == "unavailable"
            && agent.kind == AgentKind::Managed
            && agent.state != AgentState::Ended
            && detail::<bool>(body, "stop_pending") == Some(true)
            && let Ok(
                AgentAddress::Local(AgentKey::Number(number))
                | AgentAddress::Qualified {
                    agent: AgentKey::Number(number),
                    ..
                },
            ) = parse_agent_address(input)
            && number == agent.reference.agent_id
        {
            return Problem::Operation(format!(
                "{} is stopping.\n  Tip: Wait until the CLI exits, then try again.",
                label(agent)
            ))
            .into();
        }
        if matches!(command, AgentCommand::Stop)
            && detail(body, "execution") == Some(ExecutionOutcome::OutcomeUnknown)
        {
            return stop_unconfirmed(agent).into();
        }
        if let Some(problem) = agent_refusal(command, agent, reason, &diagnostic) {
            return problem.into();
        }
    }
    if let Some(problem) = machine_failure(command.name(), machine_of(input), body) {
        return problem.into();
    }
    if reason == "not_found" && agents.is_empty() {
        let scope = match command {
            AgentCommand::Attach | AgentCommand::Stop | AgentCommand::Send | AgentCommand::Type => {
                "active "
            }
            _ => "",
        };
        let message = format!("No {scope}agent or guest matches {}.", quoted(input));
        // The daemon's words for the machines it did not search, the same a model reads.
        let machines = detail::<Vec<MachineQuery>>(body, "machines").unwrap_or_default();
        let machines: Vec<_> = machines
            .iter()
            .filter(|machine| machine.state != MachineState::Online)
            .map(|machine| {
                let error = machine.error.as_deref().or(machine.ssh_error.as_deref());
                (machine, error.map(single_line))
            })
            .collect();
        let unsearched: Vec<_> = machines
            .iter()
            .map(|(machine, error)| facade_base::texts::Unsearched {
                name: &machine.name,
                sleeping: machine.state == MachineState::Sleeping,
                error: error.as_deref(),
            })
            .collect();
        if let Some(sentence) = facade_base::texts::unsearched_machines(input, &unsearched) {
            // The sentence starts with a machine name, which keeps its own spelling.
            return Problem::Operation(format!("{message}\n{sentence}.")).into();
        }
        return Problem::OperationWithFollowUp {
            message,
            follow_up: FIND_AGENT,
        }
        .into();
    }
    about_agent(input, error)
}

fn agent_refusal(
    command: AgentCommand,
    agent: &AgentLabel,
    reason: &str,
    diagnostic: &str,
) -> Option<Problem> {
    let target = label(agent);
    let address = &agent.address;
    let message = match (command, reason) {
        (AgentCommand::Attach, "ended") => {
            // The resume step, where there is one, continues the same tip.
            let resume = if agent.resumable {
                format!(" {}", resume_step(address))
            } else {
                String::new()
            };
            format!(
                "{target} has stopped.\n  Tip: Run 'facade screen {address}' to read its final terminal output.{resume}"
            )
        }
        (AgentCommand::Stop, "ended") => {
            return Some(already_stopped(&target, address, agent.resumable));
        }
        (AgentCommand::Send, "ended") if agent.kind == AgentKind::Managed => {
            return Some(stopped_send(&target, address, agent.resumable));
        }
        (AgentCommand::Type, "ended") => {
            format!("{target} has stopped and cannot accept input.")
        }
        (AgentCommand::Stop, "unsupported") if agent.kind == AgentKind::Guest => {
            return Some(Problem::OperationWithFollowUp {
                message: format!("{target} is a guest and cannot be stopped by Facade Framework."),
                follow_up: STOP_GUEST,
            });
        }
        (AgentCommand::Screen, "unsupported") if agent.kind == AgentKind::Guest => {
            format!("{target} is a guest and has no terminal screen.")
        }
        (AgentCommand::Type, "unsupported") if agent.kind == AgentKind::Guest => {
            format!(
                "{target} is a guest and has no terminal.\n  Tip: Use 'facade send {address} ...' to send it a message."
            )
        }
        (AgentCommand::Attach, "unsupported") if agent.kind == AgentKind::Guest => {
            format!(
                "{target} is a guest and has no terminal.\n  Tip: Use 'facade send {address} ...' to send it a message."
            )
        }
        (AgentCommand::Resume, "unsupported") if agent.kind == AgentKind::Guest => {
            format!("{target} is a guest and cannot be resumed by Facade Framework.")
        }
        (AgentCommand::Resume, _)
            if diagnostic.contains("session")
                && (diagnostic.contains("is in use by")
                    || diagnostic.contains("is already open in")) =>
        {
            format!(
                "This session is already open in {target}.\n  Tip: Run 'facade attach {address}' to open its terminal."
            )
        }
        (AgentCommand::Resume, "unavailable" | "refused")
            if diagnostic.contains("is running or already resuming")
                || diagnostic.contains("is already running") =>
        {
            format!(
                "{target} is already running.\n  Tip: Run 'facade attach {address}' to open its terminal."
            )
        }
        (AgentCommand::Resume, "unavailable" | "unsupported")
            if !agent.resumable
                && (diagnostic.contains("no recorded session")
                    || diagnostic.contains("no session to resume")
                    || diagnostic.contains("No saved session")
                    || diagnostic.contains("was not started by a CLI rule")
                    || diagnostic.contains("is a custom program")) =>
        {
            format!("{target} has no saved session to resume.")
        }
        (AgentCommand::Stop, "unavailable")
            if diagnostic.contains("stop wait") || diagnostic.contains("stopped responding") =>
        {
            return Some(stop_unconfirmed(agent));
        }
        _ => return None,
    };
    Some(Problem::Operation(message))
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

fn stop_unconfirmed(agent: &AgentLabel) -> Problem {
    Problem::Operation(format!(
        "Could not confirm that {} stopped.\n  Tip: Run 'facade status {}' to check its state.",
        label(agent),
        agent.address,
    ))
}

fn already_stopped(agent: &str, address: &str, resumable: bool) -> Problem {
    Problem::Operation(format!(
        "{agent} is already stopped.{}",
        resume_tip(address, resumable)
    ))
}

fn stopped_send(agent: &str, address: &str, resumable: bool) -> Problem {
    Problem::Operation(format!(
        "{agent} has stopped and cannot receive messages.{}",
        resume_tip(address, resumable)
    ))
}

/// The tip line that says how to resume a stopped agent, where its session can be resumed.
fn resume_tip(address: &str, resumable: bool) -> String {
    if resumable {
        format!("\n  Tip: {}", resume_step(address))
    } else {
        String::new()
    }
}

fn resume_step(address: &str) -> String {
    format!("Run 'facade resume {address}' to resume it.")
}

/// `machine_part` gives the address form of a machine ID, as the service writes it.
pub(crate) fn send_failed(
    wait_for: SendWait,
    input: &str,
    timeout: u16,
    error: anyhow::Error,
) -> anyhow::Error {
    let body = service_error(&error);
    if let Some(body) = body {
        let reason = body.data.reason.as_str();
        if reason == "invalid_argument" && body.message.contains("unknown field `wait_for`") {
            return Problem::Operation(format!(
                "The version of Facade Framework handling this request does not support the requested send mode. {}",
                service_words(&body.message)
            ))
            .into();
        }
        if matches!(wait_for, SendWait::Result)
            && let Some(original) = detail::<MessageRef>(body, "message_ref")
            && (reason == "reply_timeout"
                || matches!(
                    detail(body, "delivered_via"),
                    Some(DeliveredVia::TypedIntoInput | DeliveredVia::ReadByRecipient)
                ))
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
            let message = if reason == "reply_timeout" {
                format!(
                    "No reply to {id} was received within {timeout} seconds. The message was delivered."
                )
            } else {
                format!("Could not check for a reply to {id}. The message was delivered.")
            };
            return Problem::Operation(message).into();
        }
    }
    // SHELL-17. The Shell's local deadline gives no receipt for the send.
    let local_timeout = body.is_none()
        && error
            .downcast_ref::<io::Error>()
            .is_some_and(|error| error.kind() == io::ErrorKind::TimedOut);
    if matches!(wait_for, SendWait::Inbox) {
        let receipt_unknown = match body {
            Some(body) => {
                body.data.reason == "unavailable"
                    && detail(body, "execution") == Some(ExecutionOutcome::OutcomeUnknown)
                    && detail::<MessageRef>(body, "message_ref").is_none()
            }
            None => error.is::<Cut>() || local_timeout,
        };
        if receipt_unknown {
            let target = single_line(input);
            return Problem::Operation(format!(
                "Could not confirm that the message was saved in {target}'s inbox.\n  \
                 Tip: Confirm with the recipient before sending it again."
            ))
            .into();
        }
    } else if local_timeout {
        let target = single_line(input);
        let awaited = if matches!(wait_for, SendWait::Result) {
            "a reply"
        } else {
            "delivery confirmation"
        };
        let words = ["facade", "screen", "--", input].map(str::to_owned);
        let check = match repair_command(&words) {
            Ok(command) => format!("For a managed agent, run '{command}' to check its terminal."),
            Err(_) => "For a managed agent, run 'facade screen' with the same recipient to check its terminal.".into(),
        };
        return Problem::Operation(format!(
            "The send to {target} timed out while waiting for {awaited}.\n\
             The message may not have been saved in the inbox, may still be queued, or may already have been delivered.\n  \
             Tip: {check} Confirm with the recipient before sending it again."
        ))
        .into();
    }
    agent_failed(AgentCommand::Send, input, error)
}

pub(crate) fn type_failed(input: &str, sequence: bool, error: anyhow::Error) -> anyhow::Error {
    if sequence && let Some(body) = service_error(&error) {
        match body.data.reason.as_str() {
            "invalid_argument" if body.message.contains("unknown variant `sequence`") => {
                return Problem::Operation(format!(
                    "The version of Facade Framework handling this request does not support ordered terminal input. {}",
                    service_words(&body.message)
                ))
                .into();
            }
            "partial_input" => {
                let agent = detail::<Vec<AgentLabel>>(body, "agents")
                    .and_then(|agents| agents.into_iter().next());
                let target = agent.as_ref().map_or_else(|| single_line(input), label);
                let address = single_line(agent.as_ref().map_or(input, |agent| &agent.address));
                return Problem::Operation(format!(
                    "Only part of the input reached {target}'s terminal.\n  \
                     Tip: Run 'facade screen {address}' to check its terminal before typing it again."
                ))
                .into();
            }
            _ => {}
        }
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

/// Preserves Facade Framework's lookup diagnostic and adds a command where it can help.
pub(crate) fn about_agent(given: &str, error: anyhow::Error) -> anyhow::Error {
    let Some(body) = service_error(&error) else {
        return error;
    };
    match body.data.reason.as_str() {
        "ended" => Problem::Ended {
            diagnostic: body.message.clone(),
            agent: detail::<Vec<AgentLabel>>(body, "agents")
                .and_then(|agents| agents.into_iter().next())
                .map_or_else(|| given.to_owned(), |agent| agent.address),
        }
        .into(),
        "configuration_invalid" => settings(error),
        _ => about_machine(machine_of(given), error),
    }
}

/// The failure of a call that names `machine`, or reaches another machine for it, as a catalog row
/// where the service's facts identify one; otherwise `error` unchanged.
pub(crate) fn about_machine(machine: &str, error: anyhow::Error) -> anyhow::Error {
    let Some(body) = service_error(&error) else {
        return error;
    };
    let problem = match body.data.reason.as_str() {
        "not_found" if body.message == NO_MACHINE => Problem::NoMachine {
            given: machine.to_string(),
        },
        "unavailable" => {
            // A search can report which machines did not answer.
            if detail::<Vec<MachineIdentity>>(body, "unanswered")
                .is_some_and(|rows| !rows.is_empty())
            {
                return error;
            }
            match detail(body, "execution") {
                Some(ExecutionOutcome::NotExecuted) => Problem::MachineUnreachable {
                    diagnostic: body.message.clone(),
                },
                Some(ExecutionOutcome::OutcomeUnknown) => Problem::MachineStoppedResponding {
                    machine: detail::<MachineIdentity>(body, "machine")
                        .map_or_else(|| machine.to_owned(), |identity| identity.name),
                },
                None => return error,
            }
        }
        "ssh_interaction_required" => {
            let Some(repair) = detail::<Vec<String>>(body, "command") else {
                return error;
            };
            // NET-14, SEC-13. A saved login can name the repair command without replaying its options.
            if repair == ["facade", "machine", "add"] {
                return Problem::Operation(body.message.clone()).into();
            }
            Problem::SshLogin {
                machine: machine.to_owned(),
                repair,
            }
        }
        "machine_id_conflict" => {
            let (Some(machine_id), Some(paths)) =
                (detail::<String>(body, "machine_id"), detail(body, "paths"))
            else {
                return error;
            };
            Problem::SameMachineId {
                short: short_machine_id(&machine_id),
                paths,
            }
        }
        _ => return error,
    };
    problem.into()
}

/// The failure of a connection to `destination` over SSH, as a catalog row where the service's
/// facts identify one; otherwise as [`about_machine`] does.
pub(crate) fn about_connection(destination: &str, error: anyhow::Error) -> anyhow::Error {
    let Some(body) = service_error(&error) else {
        return error;
    };
    let destination = destination.to_string();
    let problem = match body.data.reason.as_str() {
        "not_found" if body.message.starts_with(NO_FACADE) => Problem::NoFacade { destination },
        "invalid_argument" if body.message.starts_with(STARTUP_PRINTS) => {
            Problem::StartupPrints { destination }
        }
        _ => return about_machine(&destination, error),
    };
    problem.into()
}

/// The machine `given` names after its last `@`, as `gpu` in `a17@gpu`; else `given`.
fn machine_of(given: &str) -> &str {
    given.rsplit_once('@').map_or(given, |(_, machine)| machine)
}

/// The tip with the command that repairs a saved connection: quoted for this system's shell, or,
/// where a word needs escaping no quoting gives safely, its words one per line.
pub(crate) fn repair_tip(words: &[String]) -> String {
    match repair_command(words) {
        Ok(command) => format!("Run '{command}'."),
        Err(words) => {
            let mut tip =
                "Run 'facade machine add' with these arguments, listed one per line:".to_string();
            for word in words {
                tip.push_str("\n        ");
                tip.push_str(&word);
            }
            tip
        }
    }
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
                format!("'{}'", word.replace('\'', "'\\''"))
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
            diagnostic: service_words(&body.message),
        }
        .into(),
        None => error,
    }
}

/// How a tip line begins.
const TIP_LINE: &str = "\n  Tip: ";

/// The clause a service adds for models when it refuses a request, in its words and in an older
/// build's.
const NOT_EXECUTED: [&str; 2] = ["the request was not executed", "nothing was done"];

/// A service's message without the clause meant for models.
pub(crate) fn service_words(message: &str) -> String {
    message
        .replace("; the request was not executed. ", ". ")
        .split("; ")
        .filter(|clause| !NOT_EXECUTED.contains(clause))
        .collect::<Vec<_>>()
        .join("; ")
}

/// What `error` prints: a catalog row, the service's own words, or the error's chain.
pub(crate) fn words(error: &anyhow::Error) -> String {
    if let Some(problem) = error.downcast_ref::<Problem>() {
        return problem.to_string();
    }
    match service_error(error) {
        Some(body) if body.data.reason == "configuration_invalid" => Problem::Settings {
            diagnostic: service_words(&body.message),
        }
        .to_string(),
        Some(body) => {
            let message = service_words(&body.message);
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
        Some(body) => service_words(&body.message),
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
                Problem::Ended {
                    diagnostic: given("a3@laptop has ended"),
                    agent: given("a3@laptop"),
                },
                "Error: a3@laptop has ended\n  Tip: Run 'facade screen a3@laptop' to read its final \
             terminal output or 'facade resume a3@laptop' to resume it.",
                1,
            ),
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
        let busy = "Agent a3 is running or already resuming";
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

    #[test]
    fn a_service_refusal_keeps_its_diagnostic_and_lists_its_candidates() {
        let row = |given: &str, reason: &str, message: &str| {
            words(&agent_failed(
                AgentCommand::Screen,
                given,
                refused(reason, message),
            ))
        };
        assert_eq!(
            row("a9", "not_found", "no agent a9"),
            "Error: No agent or guest matches \"a9\".\n  Tip: Run 'facade list' to find an agent."
        );
        let sleeping = refusal(
            "not_found",
            "no agent \"Later\" was found. ssh-us is sleeping and was not searched",
            json!({ "machines": [{
            "machine_id": "us-id", "short_id": "us", "name": "ssh-us", "selector": "ssh-us",
            "state": "sleeping", "status": "unavailable",
        }] }),
        );
        assert_eq!(
            words(&agent_failed(
                AgentCommand::Screen,
                "Later",
                sleeping.into()
            )),
            "Error: No agent or guest matches \"Later\".\nssh-us is sleeping and was not searched; use \
         Later@ssh-us to target it, or run 'facade resume' to list resumable agents and sessions \
         there."
        );
        let unreachable = refusal(
            "not_found",
            "no agent \"us-pi\" was found. ssh-us could not be searched",
            json!({ "machines": [{
            "machine_id": "us-id", "short_id": "us", "name": "ssh-us", "selector": "ssh-us",
            "state": "unreachable", "status": "unavailable",
            "error": "Could not reach laptop: it is not connected.",
        }] }),
        );
        assert_eq!(
            words(&agent_failed(
                AgentCommand::Send,
                "us-pi",
                unreachable.into()
            )),
            "Error: No active agent or guest matches \"us-pi\".\nssh-us could not be searched: \
         Could not reach laptop: it is not connected."
        );
        // A machine running a newer build is named with why, and to upgrade this one, as in list.
        for command in [AgentCommand::Send, AgentCommand::Attach] {
            let newer = refusal(
                "not_found",
                "no agent \"mix-eu\" was found. ssh-eu could not be searched",
                json!({ "machines": [{
                "machine_id": "eu-id", "short_id": "eu", "name": "ssh-eu", "selector": "ssh-eu",
                "state": "unreachable", "status": "unavailable",
                "error": "Facade Framework on tester@eu is newer than local build 0.0.2. Upgrade \
                          local Facade Framework and retry.",
            }] }),
            );
            assert_eq!(
                words(&agent_failed(command, "mix-eu", newer.into())),
                "Error: No active agent or guest matches \"mix-eu\".\nssh-eu could not be searched: \
             Facade Framework on tester@eu is newer than local build 0.0.2. Upgrade local Facade \
             Framework and retry."
            );
        }
        let missing = agent_failed(
            AgentCommand::Stop,
            "nobody",
            refused("not_found", "no agent nobody"),
        );
        assert_eq!(
            stop_diagnostic(&missing, true),
            (
                given("Error: No active agent or guest matches \"nobody\"."),
                Some("Run 'facade list' to check running agents and connected guests."),
            )
        );
        let guest = stop_failed(
            "a5@laptop",
            Some(&agent_label("a5", "laptop", "Cursor", "online", false)),
            refusal("unsupported", "a5@laptop is a guest", Value::Null),
        );
        let guest_line =
            "Error: Cursor (a5@laptop) is a guest and cannot be stopped by Facade Framework.";
        assert_eq!(
            stop_diagnostic(&guest, false),
            (
                format!("{guest_line}\n  Tip: Stop the guest from the application running it."),
                None,
            )
        );
        assert_eq!(stop_diagnostic(&guest, true), (given(guest_line), None));

        let candidates = json!({ "candidates": ["a1@laptop", "a2@gpu"] });
        let multiple = refusal(
            "ambiguous_reference",
            "more than one agent matches Ada",
            candidates.clone(),
        );
        assert_eq!(
            words(&agent_failed(AgentCommand::Screen, "Ada", multiple.into())),
            "Error: more than one agent matches Ada\n  Tip: Choose a1@laptop, a2@gpu."
        );

        let mut details = candidates;
        details["agents"] = json!([
            agent_label("a1", "laptop", "Ada", "idle", false),
            agent_label("a2", "gpu", "Ada", "working", false),
        ]);
        let multiple = refusal(
            "ambiguous_reference",
            "more than one agent matches Ada",
            details,
        );
        let error = agent_failed(AgentCommand::Screen, "Ada", multiple.into());
        let text = words(&error);
        assert!(text.starts_with("Error: More than one active agent or guest is named \"Ada\"."));
        for candidate in ["a1@laptop", "a2@gpu", "Idle", "Working"] {
            assert!(text.contains(candidate), "{text}");
        }
        assert!(
            text.ends_with("  Tip: Use the full agent address.\nExample: facade screen a1@laptop")
        );
        assert_eq!(exit_code(&error), 1);

        assert_eq!(
            row(
                "a1",
                "partial_input",
                "a1@laptop ended after 3 of 9 characters were typed"
            ),
            "Error: a1@laptop ended after 3 of 9 characters were typed"
        );
        assert_eq!(
            row("a1", "unavailable", "a1@laptop has no recorded session"),
            "Error: a1@laptop has no recorded session"
        );
    }

    #[test]
    fn a_send_to_an_ended_agent_names_the_agent_the_service_gives() {
        let ended = refusal(
            "ended",
            "a2@gpu has ended",
            json!({ "agents": [agent_label("a2", "gpu", "Bob", "ended", true)] }),
        );
        let error = send_failed(SendWait::Delivery, "bob", 30, ended.into());
        assert_eq!(
            words(&error),
            "Error: Bob (a2@gpu) has stopped and cannot receive messages.\n  \
         Tip: Run 'facade resume a2@gpu' to resume it."
        );
        assert_eq!(exit_code(&error), 1);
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
            "Error: Could not confirm that the message was saved in ada's inbox.\n  \
         Tip: Confirm with the recipient before sending it again."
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
            "/home/you/.facade/facade.json:3:7: expected a string; the request was not executed",
        ));
        assert_eq!(
            said,
            "Error: Could not use the settings file: /home/you/.facade/facade.json:3:7: expected a \
         string\n  Tip: Please fix the settings file, then try again."
        );
    }

    /// The rows of failures between machines, from the facts the command and the service give.
    #[test]
    fn machine_rows_print_their_error_and_tip() {
        let rows: Vec<(Problem, &str)> = vec![
            (
                Problem::NoFacade {
                    destination: given("gpu"),
                },
                "Error: Could not find Facade Framework on gpu.\n  Tip: Please run the Facade Framework \
             installer on gpu, then try again.",
            ),
            (
                Problem::SshLogin {
                    machine: given("gpu"),
                    repair: ["facade", "machine", "add", "gpu"].map(given).to_vec(),
                },
                "Error: SSH login is required for gpu.\n  Tip: Run 'facade machine add gpu'.",
            ),
            (
                Problem::NoMachine {
                    given: given("lab"),
                },
                "Error: No machine matches 'lab'.\n  Tip: Run 'facade machine list' to find a machine.",
            ),
        ];
        for (problem, printed) in rows {
            assert_eq!(problem.to_string(), printed);
            assert_eq!(problem.exit_code(), 1);
        }
        let message = "No offered API version is supported.";
        let incompatible = refusal(
            "protocol_incompatible",
            message,
            json!({ "supported_api_versions": [1] }),
        );
        let error = about_connection("gpu", incompatible.into());
        assert_eq!(words(&error), format!("Error: {message}"));
        assert_eq!(exit_code(&error), 1);
    }

    /// A stop of a resolved agent whose machine stopped responding reports an unconfirmed exit.
    #[test]
    fn an_unconfirmed_remote_stop_names_the_resolved_agent() {
        let body = refusal(
            "unavailable",
            "gpu stopped responding",
            json!({
                "execution": "outcome_unknown",
                "machine": { "machine_id": "3f9a2c1d-0000-4000-8000-000000000000", "name": "gpu" },
            }),
        );
        let agent = agent_label("a17", "gpu", "Pixel", "idle", false);
        let error = stop_failed("a17@gpu", Some(&agent), body);
        assert_eq!(
            words(&error),
            "Error: Could not confirm that Pixel (a17@gpu) stopped.\n  \
         Tip: Run 'facade status a17@gpu' to check its state."
        );
    }

    /// `stop` of a name that some machines did not answer says which, as any command does.
    #[test]
    fn a_name_search_some_machines_did_not_answer_names_them_for_stop() {
        let body = refusal(
            "unavailable",
            "not every machine answered the search for Pixel",
            json!({
                "execution": "not_executed",
                "unanswered": [{ "machine_id": "3f9a2c1d-0000-4000-8000-000000000000", "name": "gpu" }],
            }),
        );
        let error = agent_failed(AgentCommand::Stop, "Pixel", body.into());
        assert_eq!(
            words(&error),
            "Error: not every machine answered the search for Pixel"
        );
    }

    /// LIFE-48: the Shell renders the session refusal with one Error prefix and a separate Tip.
    #[test]
    fn a_start_s_unnamed_session_refusal_separates_the_shell_tip() {
        let message = "Grok Build does not report which session --continue opens, so Facade Framework \
                   could not resume this agent. Use '--resume <session ID>' to name the session, \
                   or run 'facade resume' to choose a saved session.";
        for machine in [None, Some("devbox")] {
            let error = start_failed("grok", machine, None, refused("invalid_argument", message));
            assert_eq!(
                words(&error),
                "Error: Grok Build does not report which session --continue opens, so Facade Framework \
             could not resume this agent.\n  Tip: Use '--resume <session ID>' to name the session, \
             or run 'facade resume' to choose a saved session."
            );
            assert_eq!(exit_code(&error), 1);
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

    /// A start's missing program comes from `program_not_on_path`, not from the words around it;
    /// where the machine read PATH from the login shell, the file to change follows it.
    #[test]
    fn a_start_s_missing_program_keeps_the_login_shell_s_advice() {
        let hint = "Facade Framework reads PATH from zsh as a login shell without a terminal. This \
                reads ~/.zprofile but not ~/.zshrc.\n  Tip: Please add the CLI's folder to PATH in \
                ~/.zprofile.";
        let start = |message: &str, missing: Value| {
            words(&start_failed(
                "claude",
                Some("ssh-eu"),
                None,
                refusal(
                    "not_found",
                    message,
                    json!({ "program_not_on_path": missing }),
                )
                .into(),
            ))
        };
        assert_eq!(
            start(
                &format!(
                    "claude was not found on the login shell's PATH in /home/me, and clis.claude does \
                 not specify its location. {hint}\nAvailable CLIs: codex."
                ),
                json!({ "program": "claude", "login_shell": hint }),
            ),
            format!(
                "Error: Could not start \"claude\" on ssh-eu. claude was not found on PATH. {hint}"
            )
        );
        assert_eq!(
            start(
                "~/.facade/facade.json:3:20: clis.claude.program is set to \"my claude\", which was not \
             found on the terminal's PATH in /home/me\nAvailable CLIs: codex.",
                json!({ "program": "my claude" }),
            ),
            "Error: Could not start \"claude\" on ssh-eu. my claude was not found on PATH."
        );
    }

    /// The advice for a machine that could not be reached follows `unreached`, not the words of the
    /// message: where no connection is saved, what to run on either machine; through another
    /// machine, the usual check; otherwise the connection's failure with the machine's name.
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
        let through = "Could not reach laptop through middle: ssh: connect to host middle: Connection \
                   refused";
        assert_eq!(
            failed(through, json!("saved_hop")),
            format!(
                "Error: {through}\n  Tip: Run 'facade machine list' to check the connection status."
            )
        );
        assert_eq!(
            failed(unsaved, Value::Null),
            format!(
                "Error: Could not connect to machine \"laptop\": {unsaved}\n  Tip: Run 'facade machine \
             list' to check the connection status."
            )
        );
    }

    /// A machine that could not be searched reads the same to a person as to a model, including
    /// where its query gave no reason.
    #[test]
    fn an_unsearched_machine_reads_as_the_daemon_says_it() {
        let missing = refusal(
            "not_found",
            "no agent \"Later\" was found. ssh-us could not be searched: it could not be reached",
            json!({ "machines": [{
            "machine_id": "us-id", "short_id": "us", "name": "ssh-us", "selector": "ssh-us",
            "state": "connecting", "status": "error",
        }] }),
        );
        assert_eq!(
            words(&agent_failed(AgentCommand::Screen, "Later", missing.into())),
            "Error: No agent or guest matches \"Later\".\nssh-us could not be searched: it could not \
         be reached."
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
