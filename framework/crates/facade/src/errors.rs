//! What a failed command prints: the catalog of failures whose cause the command knows, and, for
//! every other failure of Facade Framework's services, the service's own words without its reason code.
//! Also the words of the failures that make them up, of `machine serve`'s failures, and the line
//! a command prints on taking over an older running Facade Framework.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use facade_base::address::selector::{
    AgentAddress, AgentKey, format_message_address, parse_agent_address,
};
use facade_base::address::{default_machine_name, short_machine_id};
use facade_base::api_v1::ErrorBody;
use facade_base::api_v1::daemon::{
    AgentKind, AgentLabel, AgentState, MachineIdentity, MachineQuery, MachineState, MessageRef,
    QueryStatus, SendResult, SendWait, SessionMatch,
};
use facade_base::api_v1::daemon_client::Cut;
use facade_base::model::error::ProgramNotOnPath;
use facade_base::model::machine::{ExecutionOutcome, Unreached};
use facade_base::model::message::{
    DeliveredVia, Delivery, DeliveryFailure, DeliverySeen, DeliveryStatus,
};
use facade_base::model::terminal::display_line;
use serde::de::DeserializeOwned;

use crate::single_line;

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
    let table = crate::table(&["", "", ""], rows);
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
            .map(|(machine, error)| facade_daemon::Unsearched {
                name: &machine.name,
                sleeping: machine.state == MachineState::Sleeping,
                error: error.as_deref(),
            })
            .collect();
        if let Some(sentence) = facade_daemon::unsearched_machines(input, &unsearched) {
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
        Some(DeliveryFailure::SubmissionUnconfirmed)
            if facade_base::model::message::is_unconfirmed_submission(delivery) =>
        {
            return Err(Problem::Operation(format!(
                "Could not confirm delivery of {id} to {target}.\n{}\n  Tip: {check} before sending it again.",
                after_enter(delivery)
            )));
        }
        Some(DeliveryFailure::SubmissionUnconfirmed) => {
            return Err(Problem::Operation(format!(
                "Could not confirm delivery of {id} to {target}.\n  Tip: {check} before sending it again."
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

/// What the input of an unconfirmed submission showed after Enter, where Facade Framework saw it
/// (MSG-54).
fn after_enter(delivery: &Delivery) -> &'static str {
    match delivery.seen {
        Some(DeliverySeen::LineBreak) => {
            "The recipient's input showed a line break after Enter was pressed."
        }
        Some(DeliverySeen::DraftKept) => {
            "The recipient's input still showed the message after Enter was pressed."
        }
        _ => facade_base::model::message::UNCONFIRMED_SUBMISSION,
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
