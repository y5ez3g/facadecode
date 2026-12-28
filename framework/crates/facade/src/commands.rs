//! The terminal commands: each uses the connection it is given and prints the result.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::{Instant, SystemTime};

use facade_base::address::{default_machine_name, full_machine_id, parse_machine_selector};
use facade_base::api_v1::daemon::{
    AgentInfo, AgentInspect, AgentList, AgentListArgs, AgentListEntry, AgentRename, AgentResume,
    AgentResumeList, AgentScreen, AgentSend, AgentStart, AgentTarget, AgentTargetArgs, AgentType,
    AgentTypeArgs, BatchStopAccepted, CliList, CliListArgs, DaemonStatus, FolderScope, InputStep,
    InspectResult, MachineList, MachineQuery, MachineState, ProcessState, QueryStatus, RenameArgs,
    ResumeArgs, ResumeCandidate, ResumeListArgs, ResumeTarget, Scope, ScreenArgs, SendArgs,
    SendWait, SingleMachineScope, StartArgs, StatusArgs, StatusResult, StopAcceptance,
    StopAcceptedItem, StopArgs, StopSelection, TerminalInput,
};
use facade_base::api_v1::daemon_client::{Cut, DaemonClient, upgrading};
use facade_base::api_v1::{NoArgs, Size};
use facade_base::model::agent::{HowEnded, StateReason, ToolsReason, WaitKind};
use facade_base::model::terminal::{InputState, display_line, plain};
use facade_base::model::{
    agent::{AgentCreator, AgentKind, AgentState, AgentStopper, AttachmentKind},
    machine::{MachineIdentity, OutsideDesktop},
};
use facade_base::time::parse_iso_time;
use unicode_width::UnicodeWidthStr;

use crate::attach::{LaunchConsole, Opening, Shown, write_console_warning};
use crate::cli::StartOptions;
use crate::errors::{self, AgentCommand, Problem};
use crate::output::{
    ExitText, agent_address, print_or_end, println_or_end, roster_table, single_line,
};

const ROSTER_COLUMNS: [&str; 8] = [
    "Name",
    "Reference",
    "State",
    "CLI",
    "Type",
    "Working directory",
    "Started",
    "Session",
];

pub(crate) fn start(
    client: &mut DaemonClient,
    options: StartOptions,
    terminal: &LaunchConsole,
) -> anyhow::Result<Option<Shown>> {
    let StartOptions {
        name,
        machine,
        workdir,
        worktree,
        cli_and_args,
    } = options;
    let Some((cli, args)) = cli_and_args.split_first() else {
        let available = match available_clis(client, machine.clone(), workdir) {
            Ok(available) => available,
            Err(error) => match machine {
                Some(machine) => return Err(errors::cli_list_failed(&machine, error)),
                None => Vec::new(),
            },
        };
        return Err(Problem::MissingCli { available }.into());
    };

    let (cols, rows) = terminal.size;
    let folder_is_default = workdir.is_none();
    let selected = machine.clone();
    let (machine, folder) = start_folder(client, machine, workdir).map_err(|error| {
        errors::start_failed(cli, selected.as_deref(), worktree.as_deref(), error)
    })?;
    let args = StartArgs {
        cli: cli.clone(),
        args: args.to_vec(),
        name,
        folder: Some(folder),
        folder_is_default,
        scope: Some(single_machine_scope(machine)),
        env: Some(terminal_environment(terminal)),
        size: Size { cols, rows },
        prompt: None,
        call_id: None,
        request_id: Some(made_request_id()),
        worktree: worktree.clone(),
        model: None,
        effort: None,
    };
    let requested = facade_base::perf_now!();
    let started = client
        .call_reporting_start::<AgentStart>(args, waiting_to_start)
        .map_err(|error| {
            errors::start_failed(cli, selected.as_deref(), worktree.as_deref(), error)
        })?;
    facade_base::perf_mark_at!(
        requested,
        "c4.shell.request",
        started.agent.reference.agent_id
    );
    facade_base::perf_mark!("c4.shell.answer", started.agent.reference.agent_id);
    warn_outside_desktop(&started.agent, started.outside_desktop);
    if terminal.foreground() {
        return Ok(Some(shown(&started.agent, Opening::Started)));
    }
    println_or_end!("Started {} in the background.", label(&started.agent));
    if worktree.is_some() {
        println_or_end!("Worktree: {}", single_line(&started.agent.cwd));
    }
    Ok(None)
}

/// START-65: warns where Facade Framework on the agent's machine runs on Windows in a login
/// without a desktop.
fn warn_outside_desktop(agent: &AgentInfo, reason: Option<OutsideDesktop>) {
    let warning = reason
        .and_then(|reason| facade_base::texts::outside_desktop_warning(reason, &agent.address));
    if let Some([fact, tip]) = warning {
        eprintln!("Warning: {fact}\n  Tip: {tip}");
    }
}

/// START-63: Shell reports the destination's wait while the original call stays open.
fn waiting_to_start(limit: u32) {
    eprintln!("Waiting to start. This machine is already starting {limit} agents.");
}

fn available_clis(
    client: &mut DaemonClient,
    machine: Option<String>,
    workdir: Option<String>,
) -> anyhow::Result<Vec<String>> {
    let (machine, folder) = match (machine, workdir) {
        (Some(machine), None) if !selects_local_machine(client, &machine)? => (Some(machine), None),
        (machine, workdir) => {
            let (machine, folder) = start_folder(client, machine, workdir)?;
            (machine, Some(folder))
        }
    };
    let listed = client.call::<CliList>(CliListArgs {
        folder,
        scope: Some(single_machine_scope(machine)),
        env: Some(environment()),
    })?;
    if let Some(problem) = listed.settings_problem {
        anyhow::bail!("{problem}");
    }
    Ok(listed
        .clis
        .into_iter()
        .filter(|entry| entry.available)
        .map(|entry| entry.cli)
        .collect())
}

fn single_machine_scope(machine: Option<String>) -> SingleMachineScope {
    match machine {
        Some(machine) => SingleMachineScope::Machine { machine },
        None => SingleMachineScope::Local,
    }
}

fn start_folder(
    client: &mut DaemonClient,
    mut machine: Option<String>,
    workdir: Option<String>,
) -> anyhow::Result<(Option<String>, String)> {
    let folder = match workdir {
        Some(folder) if Path::new(&folder).is_relative() => {
            let local = match machine.as_deref() {
                None => true,
                Some(selector) => selects_local_machine(client, selector)?,
            };
            if local {
                // Keep the resolved folder on this machine if its name changes.
                if machine.is_some() {
                    machine = Some(full_machine_id(&client.hello_result.machine_id));
                }
                std::path::absolute(folder)?.to_string_lossy().into_owned()
            } else {
                folder
            }
        }
        Some(folder) => folder,
        None => current_dir()?,
    };
    Ok((machine, folder))
}

fn selects_local_machine(client: &mut DaemonClient, selector: &str) -> anyhow::Result<bool> {
    let Ok(selector) = parse_machine_selector(selector) else {
        return Ok(false);
    };
    let listed = client.call::<MachineList>(NoArgs {})?;
    let mut matches = listed.machines.into_iter().filter(|machine| {
        selector.matches(&MachineIdentity {
            machine_id: machine.machine_id.clone(),
            name: machine.name.clone(),
        })
    });
    Ok(matches
        .next()
        .is_some_and(|machine| machine.machine_id == client.hello_result.machine_id)
        && matches.next().is_none())
}

pub(crate) fn resume(
    client: &mut DaemonClient,
    reference: String,
    terminal: &LaunchConsole,
) -> anyhow::Result<Option<Shown>> {
    let (cols, rows) = terminal.size;
    let mut env = terminal_environment(terminal);
    env.insert("PWD".into(), current_dir()?);
    let resumed = client
        .call_reporting_start::<AgentResume>(
            ResumeArgs {
                target: ResumeTarget::Selector {
                    selector: reference.clone(),
                    scope: None,
                    folder: None,
                },
                env: Some(env),
                size: Size { cols, rows },
            },
            waiting_to_start,
        )
        .map_err(|error| errors::agent_failed(AgentCommand::Resume, &reference, error))?;
    warn_outside_desktop(&resumed.agent, resumed.outside_desktop);
    let cli = &resumed.agent.cli;
    if terminal.foreground() {
        let opening = if resumed.from_saved_session == Some(true) {
            Opening::SavedSession { cli: cli.clone() }
        } else {
            Opening::Resumed
        };
        return Ok(Some(shown(&resumed.agent, opening)));
    }
    let agent = label(&resumed.agent);
    if resumed.from_saved_session == Some(true) {
        println_or_end!(
            "Started {agent} in the background from a saved {} session.",
            single_line(cli)
        );
    } else {
        println_or_end!("Resumed {agent} in the background.");
    }
    Ok(None)
}

fn shown(agent: &AgentInfo, opening: Opening) -> Shown {
    Shown {
        target: AgentTarget::Reference(agent.reference.clone()),
        opening,
    }
}

pub(crate) fn resume_list(client: &mut DaemonClient, scope: Scope) -> anyhow::Result<()> {
    let local = matches!(scope, Scope::Local);
    let machine = named_machine(&scope);
    let folder = if machine.is_none() {
        Some(current_dir()?)
    } else {
        None
    };
    let args = ResumeListArgs {
        scope: Some(scope.clone()),
        folder,
        folder_scope: Some(FolderScope::All),
    };
    let listed = if local {
        // Keep local resume on the negotiated connection.
        let id = client.begin_call::<AgentResumeList>(args)?;
        client.result::<AgentResumeList>(id)
    } else {
        client.call::<AgentResumeList>(args)
    }
    .map_err(|error| errors::query_failed("resume", machine, error))?;
    check_named_query(&scope, &listed.machines)?;
    if listed.items.is_empty() {
        let (on, option) = query_scope(&scope, &listed.machines);
        eprintln!("No resumable agents or saved sessions found{on}.");
        eprintln!("  Tip: Run 'facade start{option} codex' to start an agent.");
    } else {
        println_or_end!(
            "{}",
            resume_list_text(&listed.items, &listed.machines, SystemTime::now())
        );
        eprintln!("  Tip: Run 'facade resume <REFERENCE>' to resume an agent or saved session.");
    }
    if matches!(scope, Scope::Reachable) {
        report_machines(&listed.machines);
    }
    Ok(())
}

pub(crate) fn list(client: &mut DaemonClient, scope: Scope) -> anyhow::Result<()> {
    let machine = named_machine(&scope);
    let listed = client
        .call::<AgentList>(AgentListArgs {
            scope: Some(scope.clone()),
        })
        .map_err(|error| errors::query_failed("list", machine, error))?;
    check_named_query(&scope, &listed.machines)?;
    if listed.agents.is_empty() {
        let (on, option) = query_scope(&scope, &listed.machines);
        eprintln!("No running agents or connected guests{on}.");
        eprintln!(
            "  Tip: Run 'facade start{option} codex' to start an agent, or 'facade resume{option}' to find resumable agents and saved sessions."
        );
    } else {
        println_or_end!("{}", list_text(&listed.agents, SystemTime::now()));
    }
    if matches!(scope, Scope::Reachable) {
        report_machines(&listed.machines);
    }
    Ok(())
}

fn named_machine(scope: &Scope) -> Option<&str> {
    match scope {
        Scope::Machine { machine } => Some(machine),
        _ => None,
    }
}

fn check_named_query(scope: &Scope, machines: &[MachineQuery]) -> anyhow::Result<()> {
    if matches!(scope, Scope::Machine { .. })
        && let Some(machine) = machines.first()
        && machine.status != QueryStatus::Answered
    {
        return Err(errors::machine_query_failed(machine).into());
    }
    Ok(())
}

/// Use the selected machine's name for empty results and its copyable selector for commands.
fn query_scope(scope: &Scope, machines: &[MachineQuery]) -> (String, String) {
    match scope {
        Scope::Reachable => (String::new(), String::new()),
        Scope::Local => {
            let on = machines
                .first()
                .map(|local| format!(" on {}", single_line(&local.name)))
                .unwrap_or_default();
            (on, String::new())
        }
        Scope::Machine { machine } => {
            let (name, selector) = machines
                .first()
                .map_or((machine.as_str(), machine.as_str()), |result| {
                    (result.name.as_str(), result.selector.as_str())
                });
            (
                format!(" on {}", single_line(name)),
                format!(" --machine {}", single_line(selector)),
            )
        }
    }
}

fn report_machines(machines: &[MachineQuery]) {
    let mut failed = false;
    for machine in machines
        .iter()
        .filter(|machine| errors::machine_query_unanswered(machine))
    {
        eprintln!(
            "Warning: Could not get results from machine {}: {}",
            errors::quoted(&machine.name),
            errors::machine_query_detail(machine)
        );
        failed = true;
    }
    if failed {
        eprintln!("  Tip: {}", errors::CHECK_MACHINES);
    }
}

pub(crate) fn inspect(client: &mut DaemonClient, agent: String) -> anyhow::Result<()> {
    let inspected = client
        .call::<AgentInspect>(agent_selector(&agent))
        .map_err(|error| errors::agent_failed(AgentCommand::Status, &agent, error))?;
    let machine_names = if inspected
        .attachments
        .iter()
        .any(|attachment| attachment.kind == AttachmentKind::Shell)
    {
        client
            .call::<MachineList>(NoArgs {})
            .map(|listed| {
                listed
                    .machines
                    .into_iter()
                    .map(|machine| (machine.machine_id, machine.name))
                    .collect()
            })
            .unwrap_or_default()
    } else {
        HashMap::new()
    };
    println_or_end!("{}", inspect_text(&inspected, &machine_names));
    Ok(())
}

pub(crate) fn screen(client: &mut DaemonClient, agent: String, lines: u16) -> anyhow::Result<()> {
    let screen = client
        .call::<AgentScreen>(ScreenArgs {
            target: AgentTarget::Selector(agent.clone()),
            lines: Some(lines),
        })
        .map_err(|error| errors::agent_failed(AgentCommand::Screen, &agent, error))?;
    let text = plain(&screen.text);
    if screen.line_count == 0 {
        let agent = errors::agent_label(screen.name.as_deref(), &screen.address);
        eprintln!("{agent} has no terminal output yet.");
    } else {
        print_or_end!("{}", ending_line(&text));
    }
    Ok(())
}

/// `text` ending with a line break, so that the shell's prompt starts on a line of its own.
fn ending_line(text: &str) -> Cow<'_, str> {
    if text.ends_with('\n') {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(format!("{text}\n"))
    }
}

pub(crate) fn type_input(
    client: &mut DaemonClient,
    agent: String,
    input: TerminalInput,
) -> anyhow::Result<()> {
    let sequence = matches!(&input, TerminalInput::Sequence { .. });
    let action = match &input {
        TerminalInput::Text { enter, .. } => TypeAction::Text { enter: *enter },
        TerminalInput::Keys { keys } => match keys.as_slice() {
            [key] => TypeAction::Key(single_line(key)),
            keys => TypeAction::Keys(keys.len()),
        },
        TerminalInput::Sequence { steps } => {
            if steps
                .iter()
                .any(|step| matches!(step, InputStep::Key { .. }))
            {
                TypeAction::Mixed
            } else {
                TypeAction::Text { enter: false }
            }
        }
        TerminalInput::Raw { .. } => unreachable!("the CLI does not submit raw terminal input"),
    };
    let args = AgentTypeArgs {
        target: AgentTarget::Selector(agent.clone()),
        input,
    };
    let typed = if sequence {
        client
            .begin_call::<AgentType>(args)
            .and_then(|id| client.result::<AgentType>(id))
    } else {
        // Keep reconnect on a pre-admission takeover refusal for existing input forms.
        client.call::<AgentType>(args)
    }
    .map_err(|error| errors::type_failed(&agent, sequence, error))?;
    let recipient = typed.agent.as_ref().map_or_else(
        || single_line(&agent),
        |agent| errors::agent_label(Some(&agent.name), &agent.address),
    );
    println_or_end!("{}", action.receipt(&recipient));
    Ok(())
}

enum TypeAction {
    Text { enter: bool },
    Key(String),
    Keys(usize),
    Mixed,
}

impl TypeAction {
    fn receipt(&self, agent: &str) -> String {
        match self {
            Self::Text { enter: true } => {
                format!("Typed into {agent}'s terminal and pressed Enter.")
            }
            Self::Text { enter: false } => format!("Typed into {agent}'s terminal."),
            Self::Key(key) => format!("Pressed {key} in {agent}'s terminal."),
            Self::Keys(count) => format!("Sent {count} key presses to {agent}'s terminal."),
            Self::Mixed => format!("Typed text and pressed keys in {agent}'s terminal."),
        }
    }
}

pub(crate) fn send(
    client: &mut DaemonClient,
    to: String,
    text: String,
    wait_for: SendWait,
    timeout: u16,
    until: Instant,
    // When the command began and when it was connected, for a measurement build's records.
    [started, connected]: [u64; 2],
) -> anyhow::Result<()> {
    let args = SendArgs {
        to: AgentTarget::Selector(to.clone()),
        text,
        reply_to: None,
        request_id: Some(made_request_id()),
        time_left_ms: None,
        wait_for: Some(wait_for),
        allow_unsupported_receipt: true,
    };
    let requested = facade_base::perf_now!();
    let mut replaying = false;
    let result = loop {
        let time_left_ms = until.saturating_duration_since(Instant::now()).as_millis() as u64;
        if time_left_ms == 0 {
            if replaying {
                break Err(Cut.into());
            }
            anyhow::bail!("The delivery deadline passed before the message was sent.");
        }
        let attempt = client.call_until::<AgentSend>(
            SendArgs {
                time_left_ms: Some(time_left_ms),
                ..args.clone()
            },
            until,
        );
        match &attempt {
            // This refusal comes before the call is admitted, even for a reply wait.
            Err(error) if upgrading(error) => {}
            Err(error)
                if !replaying
                    && matches!(wait_for, SendWait::Inbox | SendWait::Delivery)
                    && error.is::<Cut>()
                    && client.closing.is_some() =>
            {
                replaying = true;
            }
            _ => break attempt,
        }
        if let Err(error) = client.reconnect_until(until) {
            if replaying {
                break Err(Cut.into());
            }
            return Err(error.context(
                "Could not reconnect after Facade Framework refused the send request during an \
                 upgrade.",
            ));
        }
    }
    .map_err(|error| errors::send_failed(wait_for, &to, timeout, error))?;
    let key = &result.message.message_id;
    facade_base::perf_mark_at!(started, "c1.shell.start", key);
    facade_base::perf_mark_at!(connected, "c1.shell.connected", key);
    facade_base::perf_mark_at!(requested, "c1.shell.request", key);
    facade_base::perf_mark!("c1.shell.answer", key);
    match wait_for {
        SendWait::Inbox => {
            let recipient = result.recipient.as_ref().map_or_else(
                || single_line(&to),
                |agent| errors::agent_label(Some(&agent.name), &agent.address),
            );
            println_or_end!("Saved {} in {recipient}'s inbox.", result.id);
        }
        SendWait::Delivery => {
            println_or_end!("{}", errors::delivery_receipt(&result, &to, timeout)?)
        }
        SendWait::Result => {
            if let Some(reply) = result.reply.as_ref() {
                facade_base::perf_mark!("c2.shell.reply", result.message.message_id);
                print_or_end!("{}", ending_line(&reply.text));
            } else {
                errors::delivery_receipt(&result, &to, timeout)?;
                anyhow::bail!("The service confirmed delivery but did not return a reply.");
            }
        }
    }
    facade_base::perf_mark!("c1.shell.exit", result.message.message_id);
    Ok(())
}

pub(crate) fn rename(client: &mut DaemonClient, agent: String, name: String) -> anyhow::Result<()> {
    let renamed = client
        .call::<AgentRename>(RenameArgs {
            target: AgentTarget::Selector(agent.clone()),
            name,
        })
        .map_err(|error| errors::agent_failed(AgentCommand::Rename, &agent, error))?;
    let name = errors::quoted(&renamed.agent.name);
    let address = single_line(&renamed.agent.address);
    if let Some(previous) = renamed.previous_name {
        println_or_end!(
            "Renamed {} to {name} ({address}).",
            errors::quoted(&previous)
        );
    } else {
        println_or_end!("Renamed {address} to {name}.");
    }
    Ok(())
}

pub(crate) fn stop(client: &mut DaemonClient, selection: StopSelection) -> anyhow::Result<i32> {
    let (scope, grouped) = match &selection {
        StopSelection::All { scope } => (Some(scope.clone()), true),
        StopSelection::Targets { targets } => (None, targets.len() != 1),
    };
    let result = client.call_stop(StopArgs { selection }).map_err(|error| {
        errors::query_failed(
            "stop --machine",
            scope.as_ref().and_then(named_machine),
            error,
        )
    })?;
    Ok(report_stop(scope.as_ref(), grouped, result))
}

fn report_stop(scope: Option<&Scope>, grouped: bool, result: BatchStopAccepted) -> i32 {
    let mut succeeded = false;
    let mut guests = Vec::new();
    for item in &result.items {
        match item.outcome {
            StopAcceptance::Accepted | StopAcceptance::Ended { .. } => {
                let name = item.agent.as_ref().map(|agent| agent.name.as_str());
                let action = if matches!(item.outcome, StopAcceptance::Accepted) {
                    "Stopping"
                } else {
                    "Stopped"
                };
                println_or_end!(
                    "{action} {}.",
                    errors::agent_label(name, &stop_address(item))
                );
                succeeded = true;
            }
            StopAcceptance::Skipped if scope.is_some() => {
                let address = single_line(&stop_address(item));
                guests.push(item.agent.as_ref().map_or_else(
                    || address.clone(),
                    |agent| format!("{} {address}", single_line(&agent.name)),
                ));
            }
            _ => {}
        }
    }
    if !guests.is_empty() {
        let noun = if guests.len() == 1 { "guest" } else { "guests" };
        eprintln!(
            "Note: Skipped {} connected {noun} ({}).\n  Tip: Stop guests from the applications running them.",
            guests.len(),
            guests.join(", ")
        );
    }

    let target_failures = result.items.into_iter().filter_map(|item| {
        let StopAcceptance::Failed { error } = item.outcome else {
            return None;
        };
        Some(errors::stop_failed(
            &target_address(&item.target),
            item.agent.as_ref(),
            error,
        ))
    });
    let machines = result.machines.as_deref().unwrap_or_default();
    let machine_failures = machines
        .iter()
        .filter(|machine| errors::machine_query_unanswered(machine))
        .map(|machine| errors::machine_query_failed(machine).into());
    let mut failed = false;
    let mut follow_ups = Vec::new();
    for error in target_failures.chain(machine_failures) {
        failed = true;
        let (diagnostic, follow_up) = errors::stop_diagnostic(&error, grouped);
        eprintln!("{diagnostic}");
        if let Some(follow_up) = follow_up
            && !follow_ups.contains(&follow_up)
        {
            follow_ups.push(follow_up);
        }
    }
    for follow_up in follow_ups {
        eprintln!("  Tip: {follow_up}");
    }
    if !failed
        && !succeeded
        && let Some(scope) = scope
    {
        let (on, _) = query_scope(scope, machines);
        eprintln!("No running managed agents to stop{on}.");
    }
    i32::from(failed)
}

fn target_address(target: &AgentTarget) -> Cow<'_, str> {
    match target {
        AgentTarget::Selector(agent) => Cow::Borrowed(agent),
        AgentTarget::Reference(reference) => Cow::Owned(agent_address(reference, None)),
    }
}

fn stop_address(item: &StopAcceptedItem) -> Cow<'_, str> {
    item.agent.as_ref().map_or_else(
        || target_address(&item.target),
        |agent| Cow::Borrowed(&agent.address),
    )
}

fn agent_selector(agent: &str) -> AgentTargetArgs {
    AgentTargetArgs {
        target: AgentTarget::Selector(agent.to_owned()),
    }
}

pub(crate) fn status(client: &mut DaemonClient) -> anyhow::Result<()> {
    let launcher = facade_base::install::launcher("facade-mcp")
        .ok()
        .filter(|path| path.is_file())
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| "facade-mcp".into());
    let cli_version = facade_base::build::id();
    let result = client.call::<DaemonStatus>(StatusArgs {
        scope: Some(SingleMachineScope::Local),
    })?;
    let local_id = client.hello_result.machine_id.clone();
    let mut clis = vec![machine_clis(available_clis(client, None, None))];
    for machine in other_machines(&result, &local_id) {
        clis.push(if machine.state == MachineState::Online {
            machine_clis(available_clis(client, Some(machine.selector.clone()), None))
        } else {
            format!(
                "Could not list CLIs: {}",
                errors::machine_query_detail(machine)
            )
        });
    }
    let text = status_text(&result, &clis, &local_id, &cli_version, &launcher);
    println_or_end!("{text}");
    Ok(())
}

fn current_dir() -> std::io::Result<String> {
    Ok(std::env::current_dir()?.to_string_lossy().into_owned())
}

/// A request ID of this process's own, for a send or a start a command makes:
/// `facade-<pid>-<ms since 1970>-1`.
fn made_request_id() -> String {
    let since_1970 = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
    format!("facade-{}-{}-1", std::process::id(), since_1970.as_millis())
}

fn terminal_environment(terminal: &LaunchConsole) -> BTreeMap<String, String> {
    let mut env = environment();
    facade_base::launch::carry_terminal_colors(&mut env, &terminal.colors);
    facade_base::launch::carry_unattended(&mut env, terminal.unattended);
    env
}

/// Collects the shell environment for a local launch. Skips variables whose names or values are invalid UTF-8 and
/// lists them in a warning (SHELL-10).
fn environment() -> BTreeMap<String, String> {
    let mut variables = BTreeMap::new();
    let mut left_out = Vec::new();
    for (name, value) in std::env::vars_os() {
        match (name.to_str(), value.to_str()) {
            (Some(name), Some(value)) => {
                variables.insert(name.to_owned(), value.to_owned());
            }
            _ => left_out.push(name.to_string_lossy().into_owned()),
        }
    }
    facade_kernel::interface::environment::leave_runs(
        facade_kernel::interface::catalog::Catalog::installed(),
        &mut variables,
    );
    if !left_out.is_empty() {
        write_console_warning(format_args!(
            "Warning: Skipped environment variables that are not valid UTF-8: {}",
            left_out.join(", ")
        ));
    }
    variables
}

fn age(at: &str, now: SystemTime) -> String {
    let Some(at) = parse_iso_time(at) else {
        return single_line(at);
    };
    let minutes = now.duration_since(at).unwrap_or_default().as_secs() / 60;
    match minutes {
        0..=59 => format!("{minutes}m ago"),
        60..=1439 => format!("{}h ago", minutes / 60),
        _ => format!("{}d ago", minutes / 1440),
    }
}

fn kind_words(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Managed => "Managed",
        AgentKind::Guest => "Guest",
    }
}

/// The State row. A stopped agent names who asked for the stop where `stopped_by` does, as
/// "Started by" names who started it (LIFE-15).
fn state_words(agent: &AgentInfo, stopped_by: Option<&AgentStopper>) -> String {
    let detail = agent.state_detail.as_ref();
    if agent.process == ProcessState::Ended {
        if detail.and_then(|detail| detail.how) == Some(HowEnded::Stopped) {
            return match stopped_by {
                Some(AgentStopper::Agent { address }) => format!("Ended (stopped by {address})"),
                Some(AgentStopper::CommandLine) => "Ended (stopped by Shell)".into(),
                Some(AgentStopper::VsCode) => "Ended (stopped by VS Code)".into(),
                None => "Ended (stopped)".into(),
            };
        }
        return match &agent.exit {
            Some(exit) if exit.code.is_some() => format!("Ended ({})", ExitText(exit)),
            Some(exit) if exit.signal.is_some() => format!("Ended (signal {})", ExitText(exit)),
            _ => "Ended".into(),
        };
    }
    let state = errors::state_name(agent.state);
    let Some(detail) =
        detail.filter(|_| matches!(agent.state, AgentState::WaitingForYou | AgentState::Error))
    else {
        return state.into();
    };
    let explanation = detail
        .text
        .as_deref()
        .map(single_line)
        .filter(|text| !text.trim().is_empty())
        .or_else(|| {
            detail
                .reason
                .map(|reason| match (reason, agent.tools_reason) {
                    // START-46: unavailable tools say why, such as a server that never connected,
                    // or a run Facade gave no tools on purpose.
                    (StateReason::ToolsUnavailable, Some(tools))
                        if tools != ToolsReason::Unknown =>
                    {
                        tools.words().to_owned()
                    }
                    _ => reason.words().to_owned(),
                })
        });
    let kind = match detail.kind {
        Some(WaitKind::Permission) => Some("permission"),
        Some(WaitKind::Question) => Some("question"),
        Some(WaitKind::Auth) => Some("sign-in"),
        _ => None,
    };
    match (kind, explanation) {
        (Some(kind), Some(explanation)) => format!("{state} ({kind}: {explanation})"),
        (None, Some(explanation)) => format!("{state} ({explanation})"),
        (Some(kind), None) => format!("{state} ({kind})"),
        (None, None) => state.into(),
    }
}

fn label(agent: &AgentInfo) -> String {
    errors::agent_label(Some(&agent.name), &agent.address)
}

fn value_or_dash(value: &str) -> &str {
    if value.trim().is_empty() { "-" } else { value }
}

fn session_cell(name: Option<&str>) -> String {
    let name = name.map_or(String::new(), |name| display_line(name, 40));
    value_or_dash(&name).into()
}

fn list_text(agents: &[AgentListEntry], now: SystemTime) -> String {
    let rows: Vec<_> = agents
        .iter()
        .map(|agent| {
            vec![
                agent.name.clone(),
                agent.address.clone(),
                errors::state_name(agent.state).into(),
                agent.cli.clone(),
                kind_words(agent.kind).into(),
                if agent.kind == AgentKind::Managed {
                    value_or_dash(&agent.folder).into()
                } else {
                    "-".into()
                },
                age(&agent.started_at, now),
                session_cell(agent.session_name.as_deref()),
            ]
        })
        .collect();
    roster_table(&ROSTER_COLUMNS, &rows)
}

fn resume_list_text(
    items: &[ResumeCandidate],
    machines: &[MachineQuery],
    now: SystemTime,
) -> String {
    let rows: Vec<_> = items
        .iter()
        .map(|item| {
            let (reference, state, kind) = if let ResumeTarget::Agent { reference } = &item.target {
                let machine = machines
                    .iter()
                    .find(|machine| machine.machine_id == reference.machine_id)
                    .map(|machine| machine.selector.as_str());
                (agent_address(reference, machine), "Ended", "Managed")
            } else {
                let selector = item.session_selector.as_deref().unwrap_or(&item.session);
                (selector.to_owned(), "Saved", "Session")
            };
            vec![
                item.name.as_deref().unwrap_or("-").into(),
                reference,
                state.into(),
                item.cli.clone(),
                kind.into(),
                value_or_dash(&item.folder).into(),
                item.at
                    .as_deref()
                    .map_or_else(|| "-".into(), |at| age(at, now)),
                session_cell(item.session_name.as_deref()),
            ]
        })
        .collect();
    let mut columns = ROSTER_COLUMNS;
    columns[6] = "Updated";
    roster_table(&columns, &rows)
}

fn inspect_text(inspected: &InspectResult, machine_names: &HashMap<String, String>) -> String {
    let agent = &inspected.agent;
    let managed = agent.kind == AgentKind::Managed;
    let running = managed && agent.process == ProcessState::Running;
    let pid = if running {
        number(agent.pid)
    } else {
        "-".into()
    };
    let machine = agent
        .address
        .rsplit_once('@')
        .map_or(agent.reference.machine_id.as_str(), |(_, machine)| machine);
    let (folder, launch_command, session_id) = if managed {
        (
            agent.cwd.as_str(),
            inspected.launch_command.as_deref().unwrap_or("-"),
            agent.session.as_deref().unwrap_or("-"),
        )
    } else {
        ("-", "-", "-")
    };
    let started_by = match inspected.started_by.as_ref().filter(|_| managed) {
        Some(AgentCreator::Agent { address }) => address,
        Some(AgentCreator::CommandLine) => "Shell",
        Some(AgentCreator::VsCode) => "VS Code",
        None => "-",
    };
    let viewers = if !running {
        String::new()
    } else if inspected.attachments.is_empty() {
        inspected.viewers.join(", ")
    } else {
        inspected
            .attachments
            .iter()
            .map(|attachment| match attachment.kind {
                AttachmentKind::VsCode => "VS Code".into(),
                AttachmentKind::Shell => machine_names.get(&attachment.machine_id).map_or_else(
                    || "Shell".into(),
                    |name| format!("Shell ({})", single_line(name)),
                ),
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut status = format!(
        "{}\n{}\n\n{}",
        label(agent),
        fields(
            19,
            &[
                ("State", &state_words(agent, inspected.stopped_by.as_ref())),
                ("CLI", &agent.cli),
                ("PID", &pid),
                ("Working directory", folder),
                ("Launch command", launch_command),
            ]
        ),
        fields(
            19,
            &[
                ("Type", kind_words(agent.kind)),
                ("Machine", machine),
                ("Session", inspected.session_name.as_deref().unwrap_or("-")),
                ("Session ID", session_id),
                ("Started by", started_by),
                ("Attached in", &viewers),
                ("YOLO", if agent.yolo { "On" } else { "Off" }),
            ]
        ),
    );
    // SHELL-18. A running CLI can still have a composer that holds delivery.
    if running && inspected.input.state == InputState::Unknown {
        status.push_str("\n\n");
        status.push_str(&fields(19, &[("Message input", &inspected.input.evidence)]));
    }
    if !inspected.launch_notes.is_empty() {
        status.push_str("\n\nAdded by Facade Framework");
        for note in &inspected.launch_notes {
            status.push_str("\n  ");
            status.push_str(&single_line(note));
        }
    }
    status
}

fn fields(width: usize, fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(name, value)| {
            let value = single_line(value);
            format!("{name:<width$}{}", value_or_dash(&value))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn number(value: Option<impl ToString>) -> String {
    value.map_or_else(|| "-".into(), |value| value.to_string())
}

fn default_local_name() -> String {
    default_machine_name(&facade_base::system::hostname().unwrap_or_default())
}

/// The machines other than this one, as `status` lists them.
fn other_machines<'a>(
    status: &'a StatusResult,
    local_id: &'a str,
) -> impl Iterator<Item = &'a MachineQuery> {
    status
        .machines
        .iter()
        .filter(move |machine| machine.machine_id != local_id)
}

/// The CLIs a machine can start, or why they could not be listed.
fn machine_clis(listed: anyhow::Result<Vec<String>>) -> String {
    match listed {
        Ok(clis) => clis.join(", "),
        Err(error) => format!("Could not list CLIs: {error}"),
    }
}

/// `clis` holds what [`machine_clis`] says for this machine, then for each other one.
fn status_text(
    status: &StatusResult,
    clis: &[String],
    local_id: &str,
    cli_version: &str,
    launcher: &str,
) -> String {
    let version = status.build.as_str();
    let local = status
        .machines
        .iter()
        .find(|machine| machine.machine_id == local_id);
    let fallback;
    let name = if let Some(local) = local {
        &local.name
    } else {
        fallback = default_local_name();
        &fallback
    };
    let headline = format!(
        "Facade Framework {version} is running on {}.",
        single_line(name)
    );
    let names = std::iter::once(name.as_str())
        .chain(other_machines(status, local_id).map(|machine| machine.name.as_str()));
    let machines: Vec<(String, String)> = names
        .zip(clis)
        .map(|(name, clis)| (single_line(name), clis.clone()))
        .collect();
    service_text(
        &headline,
        launcher,
        ServiceFields {
            cli_version: (version != cli_version).then_some(cli_version),
            clis: &machines,
            agents: Some(status.agent_count),
            home: &status.home,
            settings: &status.settings_file,
            daemon_pid: Some(status.daemon_pid),
            keeper_pid: status.keeper_pid,
        },
    )
}

#[derive(Default)]
struct ServiceFields<'a> {
    cli_version: Option<&'a str>,
    /// Each machine's name and the CLIs it can start, this machine's first.
    clis: &'a [(String, String)],
    agents: Option<u64>,
    home: &'a str,
    settings: &'a str,
    daemon_pid: Option<u32>,
    keeper_pid: Option<u32>,
}

fn service_text(headline: &str, launcher: &str, status: ServiceFields<'_>) -> String {
    let mut summary = Vec::new();
    if let Some(version) = status.cli_version {
        summary.push(("CLI version", version));
    }
    let agents = number(status.agents);
    summary.push(("Active agents", agents.as_str()));
    let machines: Vec<(&str, &str)> = status
        .clis
        .iter()
        .map(|(machine, clis)| (machine.as_str(), clis.as_str()))
        .collect();
    // A machine name as long as the labels still leaves two spaces before its CLIs.
    let width = machines
        .iter()
        .map(|(machine, _)| machine.width() + 2)
        .fold(20, usize::max);
    format!(
        "{headline}\n{}\n\n{}\n\n{}\n\nAvailable CLIs\n{}",
        fields(20, &summary),
        fields(
            20,
            &[
                ("Home", status.home),
                ("Settings", status.settings),
                ("Daemon PID", &number(status.daemon_pid)),
                ("Keeper PID", &number(status.keeper_pid)),
            ]
        ),
        fields(
            20,
            &[(
                "Guest MCP",
                &format!("Add {} as a stdio server.", errors::quoted(launcher))
            )]
        ),
        fields(width, &machines),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::errors::machine_query_unanswered;
    use crate::test_support::{before, now, trimmed};
    use facade_base::api_v1::daemon::{
        AgentInfo, AgentListEntry, AgentListResult, InspectResult, StatusResult,
    };
    use facade_base::model::agent::{AttachmentInfo, AttachmentKind};
    use serde_json::{Value, json};
    use std::collections::HashMap;

    /// A running agent the command line started, with field overrides.
    fn agent(changes: Value) -> AgentInfo {
        let reference = json!({
            "machine_id": "11111111-1111-4111-8111-111111111111",
            "agent_id": "a3",
        });
        let mut record = json!({
            "reference": reference,
            "address": "a3@laptop",
            "name": "Pixel",
            "type": "managed",
            "cli": "claude",
            "args": [],
            "cwd": "/work/site",
            "pid": 1234,
            "process": "running",
            "size": { "cols": 120, "rows": 30 },
            "created_at": before(120),
            "started_at": before(60),
            "root": reference,
            "yolo": false,
            "state": "working",
            "tools_state": "available",
        });
        for (field, value) in changes.as_object().expect("changes are an object") {
            if value.is_null() {
                record.as_object_mut().unwrap().remove(field);
            } else {
                record[field] = value.clone();
            }
        }
        serde_json::from_value(record).expect("a valid agent record")
    }

    /// An inspection with a rule and the people watching the terminal.
    fn inspection(
        agent: &AgentInfo,
        rule: Option<&str>,
        viewers: &[&str],
        started_by: Option<Value>,
    ) -> InspectResult {
        serde_json::from_value(json!({
            "agent": agent,
            "rule": rule,
            "input": { "state": "usable", "evidence": "the input frame" },
            "session_tracking": rule.is_some(),
            "viewers": viewers,
            "started_by": started_by,
        }))
        .expect("a valid inspection")
    }

    #[test]
    fn the_v1_roster_keeps_public_rows_stable_references_and_machine_query_states() {
        let wire_rows = json!([{
            "reference": { "agent_id": "a3", "machine_id": "401b070c-c174-4c94-abb1-cd1efda7a62b" },
            "address": "a3@peer", "name": "Pixel", "type": "managed",
            "state": "working", "cli": "claude", "title": "Review",
            "folder": "/work/site", "started_at": before(60),
        }]);

        for (state, status) in [
            ("online", "answered"),
            ("online", "timed_out"),
            ("online", "error"),
            ("connecting", "unavailable"),
            ("disconnected", "unavailable"),
            ("sleeping", "unavailable"),
            ("unreachable", "unavailable"),
            ("ssh_interaction_required", "unavailable"),
        ] {
            let mut machine = json!({
                "machine_id": "401b070c-c174-4c94-abb1-cd1efda7a62b",
                "short_id": "401b070c",
                "name": "peer",
                "selector": "peer",
                "state": state,
                "status": status,
            });
            if state == "online" {
                machine["build"] = json!("0.1.6+test");
            } else {
                machine["last_seen"] = json!(before(60));
            }
            if state == "unreachable" || state == "ssh_interaction_required" {
                machine["ssh_error"] = json!("Could not connect");
            }
            let wire = json!({ "agents": wire_rows, "machines": [machine] });
            let list: AgentListResult = serde_json::from_value(wire.clone()).unwrap();
            assert_eq!(serde_json::to_value(&list).unwrap(), wire);
            assert_eq!(
                machine_query_unanswered(&list.machines[0]),
                status != "answered" && state != "sleeping",
            );
        }
    }

    #[test]
    fn age_uses_whole_minutes_hours_or_days() {
        for (seconds, words) in [
            (12, "0m ago"),
            (61, "1m ago"),
            (5 * 60 + 10, "5m ago"),
            (60 * 60 + 5, "1h ago"),
            (3 * 3600 + 300, "3h ago"),
            (2 * 86400 + 3600, "2d ago"),
            (21 * 86400 + 3600, "21d ago"),
        ] {
            assert_eq!(age(&before(seconds), now()), words, "{seconds} seconds");
        }
    }

    #[test]
    fn every_state_has_its_words() {
        let ended = |exit: Value, how: &str| json!({ "process": "ended", "state": "ended", "exit": exit, "state_detail": { "how": how } });
        let at = before(60);
        for (changes, words) in [
            (json!({ "state": "starting" }), "Starting"),
            (json!({ "state": "working" }), "Working"),
            (
                json!({ "state": "waiting_for_you", "state_detail": { "kind": "permission", "text": "Run it?" } }),
                "Waiting for you (permission: Run it?)",
            ),
            (
                json!({ "state": "waiting_for_you", "state_detail": { "kind": "question" } }),
                "Waiting for you (question)",
            ),
            (
                json!({ "state": "waiting_for_you", "state_detail": { "kind": "auth" } }),
                "Waiting for you (sign-in)",
            ),
            (
                json!({ "state": "waiting_for_you", "state_detail": { "kind": "unknown" } }),
                "Waiting for you",
            ),
            (json!({ "state": "just_done" }), "Just finished"),
            (json!({ "state": "idle" }), "Idle"),
            (
                json!({ "state": "error", "state_detail": { "text": "Out of credits" } }),
                "Error (Out of credits)",
            ),
            (
                json!({ "state": "error", "state_detail": { "reason": "tools_unavailable" }, "tools_state": "unavailable", "tools_reason": "not_given" }),
                "Error (Facade Framework tools were not provided to its CLI; its launch notes explain why)",
            ),
            (
                json!({ "state": "error", "state_detail": { "reason": "tools_unavailable" }, "tools_state": "unavailable", "tools_reason": "disconnected" }),
                "Error (its connection to the Facade Framework server closed)",
            ),
            // START-46: an OpenCode run on a busy host showed its input and reported Idle, and its
            // Facade tools had not connected 30 seconds after its start.
            (
                json!({ "state": "error", "state_detail": { "reason": "tools_unavailable" }, "tools_state": "unavailable", "tools_reason": "not_connected" }),
                "Error (its Facade Framework tools did not connect within 30 seconds of startup)",
            ),
            (
                json!({ "state": "error", "state_detail": { "reason": "tools_unavailable" }, "tools_state": "unavailable" }),
                "Error (its CLI cannot use the Facade Framework tools it was given)",
            ),
            (
                ended(json!({ "code": 0, "at": at }), "stopped"),
                "Ended (stopped)",
            ),
            (
                ended(json!({ "code": 0, "at": at }), "normal"),
                "Ended (code 0)",
            ),
            (
                ended(json!({ "code": 3, "at": at }), "crashed"),
                "Ended (code 3)",
            ),
            (
                ended(json!({ "signal": "SIGKILL", "at": at }), "crashed"),
                "Ended (signal SIGKILL)",
            ),
            (
                ended(json!({ "reason": "terminal_closed", "at": at }), "unknown"),
                "Ended",
            ),
            (json!({ "state": "unknown" }), "Unknown"),
            (json!({ "type": "guest", "state": "online" }), "Online"),
        ] {
            assert_eq!(
                state_words(&agent(changes.clone()), None),
                words,
                "{changes}"
            );
        }
    }

    #[test]
    fn the_list_is_one_row_per_agent_with_a_copyable_ref() {
        let session_name = "A session with forty visible characters and some more";
        let rows: Vec<AgentListEntry> = serde_json::from_value(json!([
        {
            "reference": { "agent_id": "a5", "machine_id": "11111111-1111-4111-8111-111111111111" },
            "address": "a5@laptop", "name": "Visor", "type": "guest", "state": "online",
            "cli": "agent", "folder": "/work/site", "started_at": before(60),
        },
        {
            "reference": { "agent_id": "a3", "machine_id": "22222222-2222-4222-8222-222222222222" },
            "address": "a3@devbox", "name": "Pixel", "type": "managed", "state": "working",
            "cli": "claude", "title": "Terminal title", "session_name": session_name,
            "folder": "/work/site", "started_at": before(120),
        },
        {
            "reference": { "agent_id": "a4", "machine_id": "22222222-2222-4222-8222-222222222222" },
            "address": "a4@devbox", "name": "Ada", "type": "managed", "state": "waiting_for_you",
            "cli": "codex", "session_name": "  ", "folder": "/work/site", "started_at": before(300),
        },
    ]))
    .unwrap();
        assert_eq!(
            trimmed(&list_text(&rows, now())),
            "Name    Reference   State             CLI      Type      Working directory   Started   Session\n\
         Visor   a5@laptop   Online            agent    Guest     -                   1m ago    -\n\
         Pixel   a3@devbox   Working           claude   Managed   /work/site          2m ago    A session with forty visible characters…\n\
         Ada     a4@devbox   Waiting for you   codex    Managed   /work/site          5m ago    -"
        );
    }

    /// The value after a field's label.
    fn field(text: &str, label: &str) -> Option<String> {
        text.lines()
            .find_map(|line| {
                line.strip_prefix(label)
                    .filter(|value| value.starts_with("  "))
            })
            .map(|value| value.trim().to_string())
    }

    #[test]
    fn inspect_shows_the_agents_process_and_launch_facts() {
        let pixel = agent(json!({
            "cwd": "D:\\apps\\facadecode",
            "state": "waiting_for_you",
            "state_detail": { "kind": "permission", "text": "Allow the build?" },
            "args": ["--flag", "two words"],
            "title": "Review Shell output",
            "model": "sonnet",
            "effort": "high",
            "session": "86da4482-2bae-4a45-b193-a5664c19826a",
            "yolo": true,
        }));
        let mut inspected = inspection(
            &pixel,
            Some("claude"),
            &["temporary workspace", "Terminal on original hostname"],
            Some(json!({ "kind": "command_line" })),
        );
        inspected.attachments = vec![
            AttachmentInfo {
                kind: AttachmentKind::VsCode,
                machine_id: "devbox-id".into(),
            },
            AttachmentInfo {
                kind: AttachmentKind::Shell,
                machine_id: "laptop-id".into(),
            },
        ];
        let machine_names = HashMap::from([("laptop-id".into(), "laptop".into())]);
        inspected.launch_command = Some(r#""C:\Tools\claude.exe" --flag "two words""#.into());
        inspected.session_name = Some("Greeting".into());
        let text = inspect_text(&inspected, &machine_names);
        assert_eq!(text.lines().next(), Some("Pixel (a3@laptop)"));
        let fields = [
            ("State", "Waiting for you (permission: Allow the build?)"),
            ("CLI", "claude"),
            ("PID", "1234"),
            ("Working directory", "D:\\apps\\facadecode"),
            (
                "Launch command",
                r#""C:\Tools\claude.exe" --flag "two words""#,
            ),
            ("Type", "Managed"),
            ("Machine", "laptop"),
            ("Session", "Greeting"),
            ("Session ID", "86da4482-2bae-4a45-b193-a5664c19826a"),
            ("Started by", "Shell"),
            ("Attached in", "VS Code, Shell (laptop)"),
            ("YOLO", "On"),
        ];
        assert_eq!(
            text.lines().filter(|line| !line.is_empty()).count(),
            fields.len() + 1
        );
        for (label, expected) in fields {
            assert_eq!(field(&text, label).as_deref(), Some(expected), "{text}");
        }
        // SHELL-18. Missing layout metadata must not hide a diagnostic from a running agent.
        let original = inspected.input.clone();
        inspected.input.mechanism = None;
        inspected.input.state = facade_base::model::terminal::InputState::Unknown;
        inspected.input.evidence = "waiting for a complete screen".into();
        let status = inspect_text(&inspected, &machine_names);
        assert_eq!(
            field(&status, "Message input").as_deref(),
            Some("waiting for a complete screen")
        );
        inspected.input = original;
        inspected.attachments.clear();
        inspected.session_name = None;
        let legacy = inspect_text(&inspected, &machine_names);
        assert_eq!(
            field(&legacy, "Attached in").as_deref(),
            Some("temporary workspace, Terminal on original hostname")
        );
        assert_eq!(field(&legacy, "Session").as_deref(), Some("-"));
        assert_eq!(
            field(&legacy, "Session ID").as_deref(),
            pixel.session.as_deref()
        );
    }

    #[test]
    fn inspect_lists_launch_notes_separately_from_the_agent_state() {
        let mut view = inspection(&agent(json!({"state":"idle"})), Some("devin"), &[], None);
        view.launch_notes = vec![
            "Set one launch option.".into(),
            "Skipped an imported configuration.".into(),
        ];
        let text = inspect_text(&view, &HashMap::new());
        assert_eq!(field(&text, "State").as_deref(), Some("Idle"));
        assert!(text.ends_with(
        "\n\nAdded by Facade Framework\n  Set one launch option.\n  Skipped an imported configuration."
    ));
    }

    #[test]
    fn inspect_describes_custom_programs_guests_and_ended_agents() {
        let shown = |changes: Value, rule: Option<&str>, started_by: Option<Value>| {
            inspect_text(
                &inspection(&agent(changes), rule, &[], started_by),
                &HashMap::new(),
            )
        };
        let added = shown(
            json!({
                "cli": "fake work", "yolo": true,
                "creator": { "agent_id": "a2", "machine_id": "22222222-2222-4222-8222-222222222222" },
            }),
            Some("claude"),
            Some(json!({ "kind": "agent", "address": "a2@devbox" })),
        );
        assert_eq!(field(&added, "CLI").as_deref(), Some("fake work"));
        assert_eq!(field(&added, "Started by").as_deref(), Some("a2@devbox"));
        assert_eq!(field(&added, "YOLO").as_deref(), Some("On"));
        assert_eq!(field(&added, "Session").as_deref(), Some("-"));
        assert_eq!(field(&added, "Session ID").as_deref(), Some("-"));

        let custom = shown(
            json!({ "cli": "build tool" }),
            None,
            Some(json!({ "kind": "vs_code" })),
        );
        assert_eq!(field(&custom, "CLI").as_deref(), Some("build tool"));
        assert_eq!(field(&custom, "Started by").as_deref(), Some("VS Code"));
        assert_eq!(field(&custom, "Launch command").as_deref(), Some("-"));
        assert_eq!(field(&custom, "Session").as_deref(), Some("-"));

        let guest = shown(
            json!({
                "type": "guest", "cli": "agent", "state": "online",
                "pid": null, "size": null,
            }),
            None,
            None,
        );
        assert_eq!(field(&guest, "Type").as_deref(), Some("Guest"));
        assert_eq!(field(&guest, "CLI").as_deref(), Some("agent"));
        for label in [
            "Started by",
            "PID",
            "Working directory",
            "Launch command",
            "Attached in",
        ] {
            assert_eq!(field(&guest, label).as_deref(), Some("-"), "{guest}");
        }

        let ended = shown(
            json!({
                "process": "ended", "state": "ended", "state_detail": { "how": "normal" },
                "exit": { "code": 0, "at": before(60) },
            }),
            Some("claude"),
            None,
        );
        assert_eq!(field(&ended, "State").as_deref(), Some("Ended (code 0)"));
        assert_eq!(field(&ended, "PID").as_deref(), Some("-"));

        // LIFE-15: a stopped agent names who asked for the stop, where the daemon knows it.
        let stopped_agent = agent(json!({
            "process": "ended", "state": "ended", "state_detail": { "how": "stopped" },
            "exit": { "signal": "SIGHUP", "at": before(60) },
        }));
        for (stopped_by, words) in [
            (
                json!({ "kind": "agent", "address": "a2@devbox" }),
                "Ended (stopped by a2@devbox)",
            ),
            (
                json!({ "kind": "command_line" }),
                "Ended (stopped by Shell)",
            ),
            (json!({ "kind": "vs_code" }), "Ended (stopped by VS Code)"),
            (Value::Null, "Ended (stopped)"),
        ] {
            let mut inspected =
                serde_json::to_value(inspection(&stopped_agent, Some("claude"), &[], None))
                    .unwrap();
            inspected["stopped_by"] = stopped_by.clone();
            let text = inspect_text(&serde_json::from_value(inspected).unwrap(), &HashMap::new());
            assert_eq!(
                field(&text, "State").as_deref(),
                Some(words),
                "{stopped_by}"
            );
        }
    }

    #[test]
    fn status_shows_settings_services_and_each_machine_s_clis() {
        let (home, settings, build) = (
            "/home/you/.facade",
            "/home/you/.facade/facade.json",
            "0.1.6+abc",
        );
        let mut status: StatusResult = serde_json::from_value(json!({
            "home": home,
            "settings_file": settings,
            "build": build,
            "daemon_pid": 16968,
            "keeper_pid": 16752,
            "agent_count": 12,
            "machines": [
                { "machine_id": "peer-id", "short_id": "peer", "name": "peer",
                  "selector": "peer", "state": "online", "status": "answered" },
                { "machine_id": "dim-id", "short_id": "dim", "name": "dim",
                  "selector": "dim", "state": "unreachable", "status": "unavailable",
                  "error": "ssh: Could not resolve hostname dim" },
                { "machine_id": "link-id", "short_id": "link", "name": "devbox",
                  "selector": "devbox", "state": "online", "status": "answered" },
            ],
        }))
        .unwrap();
        let launcher = "/home/you/.facade/framework/bin/facade-mcp";
        let clis = [
            "claude, codex".to_owned(),
            "Could not list CLIs: ssh: Could not resolve hostname dim".to_owned(),
            "claude".to_owned(),
        ];
        let text = status_text(&status, &clis, "peer-id", "0.1.6", launcher);
        assert_eq!(
            text,
            "Facade Framework 0.1.6+abc is running on peer.\nCLI version         0.1.6\nActive agents       12\n\n\
         Home                /home/you/.facade\nSettings            /home/you/.facade/facade.json\n\
         Daemon PID          16968\nKeeper PID          16752\n\n\
         Guest MCP           Add \"/home/you/.facade/framework/bin/facade-mcp\" as a stdio server.\n\n\
         Available CLIs\npeer                claude, codex\n\
         dim                 Could not list CLIs: ssh: Could not resolve hostname dim\n\
         devbox              claude"
        );
        status.build = "0.1.5".into();
        status.keeper_pid = None;
        let text = status_text(&status, &clis, "peer-id", "0.1.6", launcher);
        assert_eq!(
            text.lines().next(),
            Some("Facade Framework 0.1.5 is running on peer.")
        );
        assert_eq!(field(&text, "CLI version").as_deref(), Some("0.1.6"));
        assert_eq!(field(&text, "Keeper PID").as_deref(), Some("-"));
    }
}
