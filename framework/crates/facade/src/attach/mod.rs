//! Shows an agent's terminal in the host's alternate screen and forwards keys and size changes.
//! When the connection closes, it reconnects by the agent's stored reference and redraws before
//! resuming input. Keys still waiting or typed while disconnected are discarded and counted.
//!
//! Every end of an attachment restores the person's terminal exactly once and reports the result to
//! stderr. Ctrl-] waits up to one second for the keys typed before it. Termination signals do not wait.

mod display;
mod input;
mod keys;
mod launch;
mod mouse;
mod palette;

pub(crate) use launch::{LaunchConsole, Opening, Shown};

use std::io::{IsTerminal, Write};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use facade_base::api_v1::daemon::{
    AgentInfo, AgentInspect, AgentTarget, AgentTargetArgs, AttachArgs, AttachShellTopic,
    MachineQuery, ScreenChange, ScreenSnapshot,
};
use facade_base::api_v1::daemon_client::{
    CutOffError, DaemonClient, takeover_timeout, transient_transport,
};
use facade_base::api_v1::{ErrorBody, Size};
use facade_base::console::{ConsoleSignal, ConsoleSignals, VtModes};
use facade_base::process::{ProcessExit, ProcessState, signal_number};
use facade_base::sockets::{allow_timeout_on_hangup, clear_client_timeouts};
use facade_base::{system, test_points};

use crate::daemon_client::{ConnectFailure, reconnect};
use crate::errors::{AgentCommand, agent_failed, agent_label, cause, machine_query_detail};
use crate::output::{ExitText, agent_address, console_size, single_line};

use display::{
    Display, MouseOwner, SAVE_HOST_TITLE, csi, escapes, finish_attachment, private_modes,
    show_status, write_frame,
};
use input::{AgentInput, Outgoing};
use keys::read_keys;
use palette::{HostColors, Probe, asks_colors};

/// One read's bytes: as many as standard input buffers, so that it keeps none back from a timed read.
const READ_BYTES: usize = 8 * 1024;

const RECONNECT_TIMED_OUT: &str = "the terminal did not reconnect in time";

/// Owns terminal modes and serializes display writes with terminal handback.
static TERMINAL: Mutex<Display> = Mutex::new(Display::new());

/// Prints a shell line with the newline needed by the current console mode.
pub(crate) fn write_console_warning(args: std::fmt::Arguments<'_>) {
    let leased = lock_terminal().console.is_some();
    if !leased {
        eprintln!("{args}");
        return;
    }
    let mut stderr = std::io::stderr().lock();
    let newline = if stderr.is_terminal() { "\r\n" } else { "\n" };
    let _ = write!(stderr, "{args}{newline}");
}

/// Shows the agent's terminal until the person detaches or the agent exits or is removed. Whenever
/// the connection closes, it reaches the daemon again and the watch resumes at the agent's stored
/// reference. `console` holds the terminal settings read during a foreground start or resume. It is
/// `None` for `facade attach`.
/// Returns the command's exit code.
pub(crate) fn run(
    mut client: DaemonClient,
    Shown { target, opening }: Shown,
    console: Option<LaunchConsole>,
) -> anyhow::Result<i32> {
    let mut probe = console.and_then(|console| console.view).unwrap_or_default();
    let mut lease = probe.take_lease();
    // A foreground start or resume already used its connection for a call.
    if !matches!(opening, Opening::Attached) {
        drop(client);
        client = connect_before_input()?;
    }
    let hostname = system::hostname().unwrap_or_else(|_| client.hello_result.machine_id.clone());
    let viewer = format!("Terminal on {hostname}");
    let address = match &target {
        AgentTarget::Selector(agent) => agent.clone(),
        AgentTarget::Reference(reference) => agent_address(reference, None),
    };
    let allow_ended =
        !matches!(opening, Opening::Attached) && matches!(target, AgentTarget::Reference(_));
    let watched = match watch_first(&mut client, &target, &viewer, allow_ended) {
        Ok(watched) => watched,
        Err(error) if allow_ended && watch_reason(&error) == Some("ended") => {
            drop(lease);
            let agent = inspect_agent(&mut client, target);
            let shown = agent.as_ref().map_or_else(
                || single_line(&address),
                |agent| agent_label(Some(&agent.name), &agent.address),
            );
            let end = AttachEnd::AgentExited {
                exit: agent.and_then(|agent| agent.exit),
                status: None,
            };
            let code = end.code();
            let mut stderr = std::io::stderr().lock();
            let _ = writeln!(
                stderr,
                "{}\n{}",
                opening_line(&opening, &shown),
                result_line(&end, &shown, &address)
            );
            return Ok(code);
        }
        Err(error) => return Err(opening_error(&address, error)),
    };
    let snapshot = &watched.snapshot;
    let shown = agent_label(snapshot.name.as_deref(), &snapshot.address);
    let input = Arc::new(AgentInput::new(
        snapshot.reference.clone(),
        snapshot.address.clone(),
    ));
    input.lock().agent_name.clone_from(&snapshot.name);
    let screen = ScreenWatch { client, watched };
    if lease.is_none() && matches!(opening, Opening::Attached) && asks_colors() {
        probe = Probe::read_named()?;
        lease = probe.take_lease();
    }
    let lease = match lease {
        Some(lease) => lease,
        None => ConsoleLease::acquire()?,
    };
    write_console_warning(format_args!("{}", opening_line(&opening, &shown)));
    let end = if lease.promote(&input, probe.take_host_colors(), probe.host_grapheme_mode()) {
        follow_agent(screen, &input, &viewer, probe)
    } else {
        Ok(AttachEnd::Detached)
    };
    let code = finish_attachment(&mut lock_terminal(), end);
    input.detach();
    Ok(code)
}

/// Runs `work` on its own thread with the shared input.
fn spawn_with(input: &Arc<AgentInput>, work: fn(&AgentInput)) {
    let input = input.clone();
    std::thread::spawn(move || work(&input));
}

/// Keeps console modes through sampling, launch and Attach on the synchronous command path.
struct ConsoleLease;

impl ConsoleLease {
    fn acquire() -> std::io::Result<Self> {
        let mut terminal = lock_terminal();
        debug_assert!(terminal.console.is_none());
        if !terminal.signal_worker_started {
            let signals = ConsoleSignals::new()?;
            std::thread::Builder::new().spawn(move || follow_signals(signals))?;
            terminal.signal_worker_started = true;
        }
        // On Windows, VtModes must save the original console bits before crossterm sees them.
        let vt = VtModes::enter()?;
        let enabled_raw = !crossterm::terminal::is_raw_mode_enabled()?;
        if enabled_raw {
            crossterm::terminal::enable_raw_mode()?;
        }
        terminal.console = Some(ConsoleModes {
            vt,
            enabled_raw,
            input: None,
            colors: HostColors::default(),
            color_scheme_reporting: false,
            original_grapheme_mode: None,
            grapheme_mode_changed: false,
        });
        Ok(Self)
    }

    /// Owns the display before writing the title save, so a partial write still gets handback.
    fn promote(
        &self,
        input: &Arc<AgentInput>,
        colors: HostColors,
        grapheme_mode: Option<bool>,
    ) -> bool {
        let mut terminal = lock_terminal();
        let console = terminal.console.as_mut().expect("active console lease");
        console.colors = colors;
        console.original_grapheme_mode = grapheme_mode;
        console.input = Some(input.clone());
        terminal.present(input, |_| write_terminal(SAVE_HOST_TITLE))
    }
}

impl Drop for ConsoleLease {
    fn drop(&mut self) {
        let mut terminal = lock_terminal();
        drop(terminal.console.take());
    }
}

struct ConsoleModes {
    vt: VtModes,
    enabled_raw: bool,
    /// Present once Attach takes over the display.
    input: Option<Arc<AgentInput>>,
    colors: HostColors,
    /// The CLI left color scheme notifications enabled in the host terminal.
    color_scheme_reporting: bool,
    original_grapheme_mode: Option<bool>,
    grapheme_mode_changed: bool,
}

impl ConsoleModes {
    fn forward_output(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.colors.observe_output(bytes);
        let mut reporting = self.color_scheme_reporting;
        for (params, end) in escapes(bytes).filter_map(csi) {
            let Some(modes) = private_modes(params, end) else {
                continue;
            };
            for mode in modes {
                match mode {
                    b"2031" => {
                        reporting = end == b'h';
                        // A partial write can enable reporting before its reset reaches the host.
                        self.color_scheme_reporting |= reporting;
                    }
                    b"2027" => {
                        self.grapheme_mode_changed |= self
                            .original_grapheme_mode
                            .is_some_and(|initial| initial != (end == b'h'));
                    }
                    _ => {}
                }
            }
        }
        write_frame(bytes)?;
        self.color_scheme_reporting = reporting;
        Ok(())
    }
}

impl Drop for ConsoleModes {
    fn drop(&mut self) {
        if self.enabled_raw {
            let _ = crossterm::terminal::disable_raw_mode();
        }
        // VtModes restores the saved console flags after crossterm's mode is released.
    }
}

/// Why an attachment ended.
enum AttachEnd {
    Detached,
    AgentExited {
        exit: Option<ProcessExit>,
        status: Option<i32>,
    },
    Removed,
    Unreachable(String),
    Signal(String),
}

impl AttachEnd {
    fn code(&self) -> i32 {
        match self {
            AttachEnd::Detached => 0,
            AttachEnd::AgentExited { exit, status, .. } => {
                status.unwrap_or_else(|| exit.as_ref().map_or(1, exit_code))
            }
            AttachEnd::Removed | AttachEnd::Unreachable(_) => 1,
            AttachEnd::Signal(name) => signal_number(name).map_or(1, |number| 128 + number),
        }
    }
}

/// The line shown before the first redraw.
fn opening_line(opening: &Opening, shown: &str) -> String {
    let began = match opening {
        Opening::Started => format!("Started {shown}."),
        Opening::Resumed => format!("Resumed {shown}."),
        Opening::SavedSession { cli } => {
            format!("Started {shown} from a saved {} session.", single_line(cli))
        }
        Opening::Attached => format!("Attached to {shown}."),
    };
    format!("{began} Press Ctrl+] to detach.")
}

/// The result shown after restoring the person's terminal.
fn result_line(end: &AttachEnd, shown: &str, address: &str) -> String {
    match end {
        AttachEnd::Detached => format!("Detached from {shown}. The agent is still running."),
        AttachEnd::AgentExited {
            exit: Some(exit), ..
        } if exit.code.is_some() => {
            format!("{shown} exited with {}.", ExitText(exit))
        }
        AttachEnd::AgentExited {
            exit: Some(exit), ..
        } if exit.signal.is_some() => {
            format!("{shown} was terminated by signal {}.", ExitText(exit))
        }
        AttachEnd::AgentExited {
            status: Some(status),
            ..
        } => {
            format!("{shown} exited with status {status}.")
        }
        AttachEnd::AgentExited { .. } => {
            format!("{shown} exited. Facade Framework could not confirm its exit status.")
        }
        AttachEnd::Removed => format!("Error: {shown} was removed."),
        AttachEnd::Unreachable(why) => format!("Error: {}", lost_connection(shown, address, why)),
        AttachEnd::Signal(name) => format!("Detached after receiving {name}."),
    }
}

fn lost_connection(shown: &str, address: &str, why: &str) -> String {
    format!(
        "Lost connection to {shown}: {}\n  Tip: Run 'facade attach {address}' to reconnect, or 'facade machine list' to check the connection status.",
        single_line(why)
    )
}

/// Presents a refusal of the first watch using only records visible to this caller.
fn opening_error(address: &str, error: anyhow::Error) -> anyhow::Error {
    let unavailable_address = address.contains('@')
        && matches!(
            watch_reason(&error),
            Some("unavailable" | "ssh_interaction_required")
        )
        && error
            .downcast_ref::<ErrorBody>()
            .and_then(|body| body.data.details.as_ref())
            .and_then(|details| details.get("unanswered"))
            .and_then(serde_json::Value::as_array)
            .is_none_or(Vec::is_empty);
    if unavailable_address || error.is::<CutOffError>() {
        let address = single_line(address);
        return anyhow::anyhow!(lost_connection(
            &address,
            &address,
            &connection_reason(&error)
        ));
    }
    agent_failed(AgentCommand::Attach, address, error)
}

/// Prefers the current query's SSH diagnostic when the daemon has one.
fn connection_reason(error: &anyhow::Error) -> String {
    machine_connection_reason(error).unwrap_or_else(|| cause(error))
}

fn machine_connection_reason(error: &anyhow::Error) -> Option<String> {
    let body = error.downcast_ref::<ErrorBody>()?;
    let details = body.data.details.as_ref()?;
    if body.data.reason == "ssh_interaction_required" {
        return details.get("message")?.as_str().map(str::to_owned);
    }
    if let Some(machines) = details
        .get("machines")
        .and_then(serde_json::Value::as_array)
        && let [machine] = machines.as_slice()
        && let Ok(machine) = serde_json::from_value::<MachineQuery>(machine.clone())
        && machine.error.is_some()
    {
        return Some(machine_query_detail(&machine));
    }
    details
        .get("machine")?
        .is_object()
        .then(|| body.message.clone())
}

/// The final warning when typed input was left waiting or dropped.
fn unsent_line(unsent: usize) -> Option<String> {
    (unsent > 0).then(|| format!("Warning: {unsent} bytes of typed input were not sent."))
}

/// The notice after the first redraw on the restored connection.
fn reconnected_line(shown: &str, unsent: usize) -> Option<String> {
    (unsent > 0).then(|| format!(
        "Reconnected to {shown}.\nWarning: {unsent} bytes typed while disconnected were not sent.\n  Tip: Check the terminal and type the missing input again if needed."
    ))
}

/// Derives the Shell exit code from the recorded process exit when the daemon supplies no exit
/// status. The Shell can read the agent's record itself if the daemon refuses the watch while a
/// stop is pending.
fn exit_code(exit: &ProcessExit) -> i32 {
    match (exit.code, exit.signal.as_deref()) {
        (Some(code), _) => code,
        (None, Some(name)) => signal_number(name).map_or(1, |number| 128 + number),
        (None, None) => 1,
    }
}

/// A watch on the agent's screen and the connection that owns it.
struct ScreenWatch {
    client: DaemonClient,
    watched: WatchedScreen,
}

struct WatchedScreen {
    watch: u64,
    snapshot: ScreenSnapshot,
    capacity: Option<(u16, u16)>,
}

/// An initial watch refused during takeover starts again with the replacement's hello.
fn watch_first(
    client: &mut DaemonClient,
    target: &AgentTarget,
    viewer: &str,
    allow_ended: bool,
) -> anyhow::Result<WatchedScreen> {
    let watched = watch_screen(client, target.clone(), viewer, allow_ended);
    if watched
        .as_ref()
        .is_err_and(|error| watch_reason(error) == Some("upgrading"))
    {
        *client = connect_before_input()?;
        return watch_screen(client, target.clone(), viewer, allow_ended);
    }
    watched
}

fn connect_before_input() -> Result<DaemonClient, ConnectFailure> {
    let deadline = Instant::now() + takeover_timeout();
    reconnect(deadline, &|| false, &mut |_| true)
}

/// Watches the agent's visible screen.
fn watch_screen(
    client: &mut DaemonClient,
    target: AgentTarget,
    viewer: &str,
    allow_ended: bool,
) -> anyhow::Result<WatchedScreen> {
    // Attach manages reconnection so input stays bound to the socket and watch that drew the view.
    client.disable_auto_reconnect();
    let capacity = console_size();
    let args = AttachArgs {
        target,
        keep_scrollback: true,
        include_scrollback: true,
        viewer: Some(viewer.into()),
        allow_ended,
        report_activity: false,
        size: capacity
            .filter(|&(cols, _)| cols >= 2)
            .map(|(cols, rows)| Size { cols, rows }),
    };
    let (watch, snapshot) = client.watch::<AttachShellTopic>(args)?;
    Ok(WatchedScreen {
        watch,
        snapshot,
        capacity,
    })
}

/// Shows the agent through one connection after another until the attachment ends.
fn follow_agent(
    mut screen: ScreenWatch,
    input: &Arc<AgentInput>,
    viewer: &str,
    probe: Probe,
) -> anyhow::Result<AttachEnd> {
    if let Some(end) = show_snapshot(&mut screen, input)? {
        return Ok(end);
    }
    spawn_with(input, AgentInput::send_queued);
    {
        let input = input.clone();
        let (reader, keys, replies) = probe.into_input();
        std::thread::spawn(move || read_keys(&input, reader, keys, replies));
    }
    loop {
        let failure = match show_until_closed(&mut screen, input) {
            Ok(Some(end)) => return Ok(end),
            Ok(None) => None,
            Err(error) => Some(error),
        };
        let closing = screen.client.closing.is_some();
        input.disconnected(closing);
        if let Some(mut terminal) = attached_terminal() {
            terminal.present(input, |terminal| {
                terminal.shared = None;
                terminal.held = None;
                terminal.set_mouse(MouseOwner::Host)
            });
        }
        test_points::mark_for_test("attach-disconnected");
        if input.is_detached() {
            return Ok(AttachEnd::Detached);
        }
        if closing {
            // The old daemon gets only the write already in progress before the reply.
            input.wait_for_write();
            screen.client.respond_to_closing();
        }
        screen = match reconnect_screen(input, viewer, failure) {
            Ok(again) => again,
            Err(end) => return Ok(end),
        };
        if let Some(end) = show_snapshot(&mut screen, input)? {
            return Ok(end);
        }
        test_points::mark_for_test("attach-reconnected");
    }
}

/// Draws the current screen before enabling its connection for keys and size changes.
fn show_snapshot(
    screen: &mut ScreenWatch,
    input: &AgentInput,
) -> anyhow::Result<Option<AttachEnd>> {
    // Keep the redraw, displayed identity and notice together so restoration sees one snapshot.
    let Some(mut terminal) = attached_terminal() else {
        return Ok(Some(AttachEnd::Detached));
    };
    let watched = &mut screen.watched;
    let snapshot = &mut watched.snapshot;
    let grid = (snapshot.size.cols, snapshot.size.rows);
    let capacity = console_size();
    if !terminal.present(input, |terminal| {
        terminal.watch_screen(grid, capacity, snapshot.narrow_selector);
        terminal.draw_frame(&snapshot.redraw, grid, capacity)
    }) {
        return Ok(Some(AttachEnd::Detached));
    }
    {
        let mut queue = input.lock();
        queue.agent_name.clone_from(&snapshot.name);
        queue.address.clone_from(&snapshot.address);
        queue.reported_size = watched.capacity;
        queue
            .waiting
            .retain(|item| !matches!(item, Outgoing::Resize));
    }
    let status = snapshot.exit_status;
    if snapshot.process == Some(ProcessState::Ended) || snapshot.exit.is_some() || status.is_some()
    {
        return Ok(Some(AttachEnd::AgentExited {
            exit: snapshot.exit.take(),
            status,
        }));
    }
    input.push_resize(capacity);
    let overlay = terminal.host_alternate;
    let report_loss = overlay || !std::io::stderr().is_terminal();
    let Some(loss) = input.connected(
        screen.client.writer.try_clone()?,
        watched.watch,
        report_loss,
    ) else {
        return Ok(Some(AttachEnd::Detached));
    };
    if loss.queued > 0 || loss.disconnected > 0 {
        let shown = agent_label(snapshot.name.as_deref(), &snapshot.address);
        let queued = (loss.queued > 0).then(|| {
            format!(
                "Warning: {} bytes of input queued before disconnection were not sent.",
                loss.queued
            )
        });
        let notice: Vec<String> = reconnected_line(&shown, loss.disconnected)
            .into_iter()
            .chain(queued)
            .collect();
        if !terminal.present(input, |_| show_status(&notice.join("\n"), overlay)) {
            return Ok(Some(AttachEnd::Detached));
        }
    }
    Ok(None)
}

/// Draws changes. Returns how the attachment ended, or None when the connection closed.
fn show_until_closed(
    screen: &mut ScreenWatch,
    input: &AgentInput,
) -> anyhow::Result<Option<AttachEnd>> {
    let watch = screen.watched.watch;
    while let Some(change) = screen.client.next_change::<AttachShellTopic>(watch)? {
        // Detaching shuts the connection down, whatever the read returned.
        if input.is_detached() {
            return Ok(Some(AttachEnd::Detached));
        }
        return Ok(Some(match change {
            ScreenChange::Output { data } => {
                if let Some(mut terminal) = attached_terminal()
                    && !terminal.present(input, |terminal| terminal.write_output(&data))
                {
                    return Ok(Some(AttachEnd::Detached));
                }
                #[cfg(feature = "perf")]
                key_echo::shown();
                continue;
            }
            ScreenChange::Redraw { data, size } => {
                if let Some(mut terminal) = attached_terminal()
                    && !terminal.present(input, |terminal| {
                        terminal.draw_frame(&data, (size.cols, size.rows), console_size())
                    })
                {
                    return Ok(Some(AttachEnd::Detached));
                }
                continue;
            }
            ScreenChange::Activity { .. } | ScreenChange::Unknown => continue,
            ScreenChange::Exit {
                exit, exit_status, ..
            } => AttachEnd::AgentExited {
                exit: Some(exit),
                status: exit_status,
            },
            ScreenChange::Removed => AttachEnd::Removed,
        }));
    }
    Ok(None)
}

/// Reaches the daemon again and watches the same agent. The existing retry delay also applies to
/// an unavailable remote route. All attempts share the time allowed for a daemon handover.
fn reconnect_screen(
    input: &AgentInput,
    viewer: &str,
    mut last_failure: Option<anyhow::Error>,
) -> Result<ScreenWatch, AttachEnd> {
    let deadline = Instant::now() + takeover_timeout();
    while !input.is_detached() && Instant::now() < deadline {
        let connection = reconnect(deadline, &|| input.is_detached(), &mut |stream| {
            input.opening(stream)
        });
        if input.is_detached() {
            break;
        }
        let mut client = match connection {
            Ok(client) => client,
            Err(ConnectFailure::Cancelled) => break,
            Err(ConnectFailure::Permanent(error)) => {
                return Err(AttachEnd::Unreachable(connection_reason(&error)));
            }
            Err(ConnectFailure::Timeout(error)) => {
                keep_reconnect_failure(&mut last_failure, error);
                input.wait_before_reconnect(deadline);
                continue;
            }
        };
        let watched = watch_before(&mut client, input.target(), viewer, deadline);
        if input.is_detached() {
            break;
        }
        let error = match watched {
            Ok(watched) => return Ok(ScreenWatch { client, watched }),
            Err(error) => error,
        };
        match watch_reason(&error) {
            Some("not_found") => return Err(AttachEnd::Removed),
            Some("ended") => {
                let exit = set_watch_timeout(&client, deadline)
                    .ok()
                    .and_then(|()| inspect_agent(&mut client, input.target()))
                    .and_then(|agent| agent.exit);
                if input.is_detached() {
                    break;
                }
                return Err(AttachEnd::AgentExited { exit, status: None });
            }
            _ if retryable_watch(&error) => {
                keep_reconnect_failure(&mut last_failure, error);
                input.wait_before_reconnect(deadline);
            }
            _ => return Err(AttachEnd::Unreachable(connection_reason(&error))),
        }
    }
    if input.is_detached() {
        return Err(AttachEnd::Detached);
    }
    let why = last_failure
        .as_ref()
        .filter(|error| !error.is::<CutOffError>())
        .map_or_else(|| RECONNECT_TIMED_OUT.into(), connection_reason);
    Err(AttachEnd::Unreachable(why))
}

/// A local transport failure must not replace the current diagnostic from the remote machine.
fn keep_reconnect_failure(last: &mut Option<anyhow::Error>, failure: anyhow::Error) {
    if !failure.is::<CutOffError>()
        && (last.as_ref().and_then(machine_connection_reason).is_none()
            || machine_connection_reason(&failure).is_some())
    {
        *last = Some(failure);
    }
}

/// The remaining reconnect time also applies to the screen request on the new connection.
fn watch_before(
    client: &mut DaemonClient,
    target: AgentTarget,
    viewer: &str,
    deadline: Instant,
) -> anyhow::Result<WatchedScreen> {
    set_watch_timeout(client, deadline)?;
    let watched = watch_screen(client, target, viewer, true)?;
    clear_client_timeouts(&client.writer)?;
    Ok(watched)
}

fn set_watch_timeout(client: &DaemonClient, deadline: Instant) -> std::io::Result<()> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            RECONNECT_TIMED_OUT,
        ));
    }
    let writer = &client.writer;
    allow_timeout_on_hangup(writer, writer.set_read_timeout(Some(remaining)))?;
    allow_timeout_on_hangup(writer, writer.set_write_timeout(Some(remaining)))
}

/// Reads the run's exit record if the watch returned an ended refusal.
fn inspect_agent(client: &mut DaemonClient, target: AgentTarget) -> Option<AgentInfo> {
    client
        .call::<AgentInspect>(AgentTargetArgs { target })
        .ok()
        .map(|inspected| inspected.agent)
}

fn retryable_watch(error: &anyhow::Error) -> bool {
    matches!(
        watch_reason(error),
        Some("unavailable" | "upgrading" | "ssh_interaction_required")
    ) || error.is::<CutOffError>()
        || error
            .downcast_ref::<std::io::Error>()
            .is_some_and(transient_transport)
}

/// The daemon's reason for refusing the watch.
fn watch_reason(error: &anyhow::Error) -> Option<&str> {
    error
        .downcast_ref::<ErrorBody>()
        .map(|body| body.data.reason.as_str())
}

/// Queues a resize on each size change; on a termination signal, restores the terminal and exits
/// with 128 plus the signal's number.
fn follow_signals(signals: ConsoleSignals) {
    for signal in signals {
        let (name, number) = match signal {
            ConsoleSignal::Resized => {
                let input = lock_terminal().active_input().cloned();
                if let Some(input) = input {
                    input.resized();
                }
                continue;
            }
            ConsoleSignal::Ended { name, number } => (name, number),
        };
        let mut terminal = lock_terminal();
        if terminal.active_input().is_some() {
            finish_attachment(&mut terminal, Ok(AttachEnd::Signal(name.into())));
            drop(terminal);
            // A test holds the exit here, as a loaded machine can, while the agent's output
            // keeps coming.
            test_points::gate_for_test("attach-restored");
        } else {
            drop(terminal.console.take());
        }
        std::process::exit(128 + number);
    }
}

/// A measurement build's count of the keys read, and the first output written after each.
#[cfg(feature = "perf")]
mod key_echo {
    use std::sync::atomic::{AtomicU64, Ordering};

    static READ: AtomicU64 = AtomicU64::new(0);
    static SHOWN: AtomicU64 = AtomicU64::new(0);

    pub(super) fn read() {
        let key = READ.fetch_add(1, Ordering::Relaxed) + 1;
        facade_base::perf_mark!("c3.attach.key", "", key);
    }

    pub(super) fn shown() {
        let key = READ.load(Ordering::Relaxed);
        if SHOWN.swap(key, Ordering::Relaxed) != key {
            facade_base::perf_mark!("c3.attach.wrote", "", key);
        }
    }
}

/// Takes the person's terminal for writing, even if an earlier writer panicked.
fn lock_terminal() -> MutexGuard<'static, Display> {
    TERMINAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Takes the person's terminal while it is the attachment's; none once it is restored.
fn attached_terminal() -> Option<MutexGuard<'static, Display>> {
    let terminal = lock_terminal();
    (terminal.active_input().is_some() && terminal.write_error.is_none()).then_some(terminal)
}

/// Writes to the person's terminal. The caller holds [`TERMINAL`].
fn write_terminal(bytes: &[u8]) -> std::io::Result<()> {
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(bytes)?;
    stdout.flush()
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::time::Duration;

    use facade_base::process::ProcessExit;
    use serde_json::json;

    use super::*;

    /// macOS refuses to set a timeout once the daemon has closed; the watch's call then says so.
    #[cfg(unix)]
    #[test]
    fn a_watch_on_a_closed_connection_leaves_the_call_to_say_so() {
        let client = crate::test_support::client_of_a_closed_daemon("watch");
        set_watch_timeout(&client, Instant::now() + Duration::from_secs(10)).unwrap();
    }

    fn exit(fields: serde_json::Value) -> Option<ProcessExit> {
        let mut exit = json!({ "at": "2026-11-17T23:21:01.000Z" });
        exit.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        Some(serde_json::from_value(exit).expect("a valid exit"))
    }

    #[test]
    fn the_line_before_the_screen_says_how_to_detach() {
        let pixel = "Pixel (a3@devbox)";
        assert_eq!(
            opening_line(&Opening::Started, pixel),
            "Started Pixel (a3@devbox). Press Ctrl+] to detach."
        );
        assert_eq!(
            opening_line(&Opening::Resumed, pixel),
            "Resumed Pixel (a3@devbox). Press Ctrl+] to detach."
        );
        assert_eq!(
            opening_line(&Opening::Attached, pixel),
            "Attached to Pixel (a3@devbox). Press Ctrl+] to detach."
        );
    }

    #[test]
    fn reconnect_rows_say_when_keys_are_discarded_and_how_many_bytes_were_lost() {
        let agent = "Pixel (a3@devbox)";
        assert_eq!(
            reconnected_line(agent, 12).as_deref(),
            Some(
                "Reconnected to Pixel (a3@devbox).\n\
             Warning: 12 bytes typed while disconnected were not sent.\n  \
             Tip: Check the terminal and type the missing input again if needed."
            )
        );
        assert_eq!(reconnected_line(agent, 0), None);
    }

    #[test]
    fn the_line_after_the_screen_says_how_the_attachment_ended() {
        let ended = |end: AttachEnd| result_line(&end, "Pixel (a3@devbox)", "a3@devbox");
        let agent_exited = |exit| ended(AttachEnd::AgentExited { exit, status: None });
        assert_eq!(
            ended(AttachEnd::Detached),
            "Detached from Pixel (a3@devbox). The agent is still running."
        );
        assert_eq!(
            agent_exited(exit(json!({ "code": 0 }))),
            "Pixel (a3@devbox) exited with code 0."
        );
        assert_eq!(
            agent_exited(exit(json!({ "code": 3 }))),
            "Pixel (a3@devbox) exited with code 3."
        );
        assert_eq!(
            agent_exited(exit(json!({ "signal": "SIGKILL" }))),
            "Pixel (a3@devbox) was terminated by signal SIGKILL."
        );
        assert_eq!(
            ended(AttachEnd::AgentExited {
                exit: None,
                status: Some(7),
            }),
            "Pixel (a3@devbox) exited with status 7."
        );
        assert_eq!(
            agent_exited(exit(json!({ "reason": "terminal_closed" }))),
            "Pixel (a3@devbox) exited. Facade Framework could not confirm its exit status."
        );
        assert_eq!(
            agent_exited(exit(json!({}))),
            "Pixel (a3@devbox) exited. Facade Framework could not confirm its exit status."
        );
        assert_eq!(
            agent_exited(None),
            "Pixel (a3@devbox) exited. Facade Framework could not confirm its exit status."
        );
        assert_eq!(
            ended(AttachEnd::Removed),
            "Error: Pixel (a3@devbox) was removed."
        );
        assert_eq!(
            ended(AttachEnd::Unreachable("ssh: Connection timed out".into())),
            "Error: Lost connection to Pixel (a3@devbox): ssh: Connection timed out\n  \
         Tip: Run 'facade attach a3@devbox' to reconnect, or 'facade machine list' to check the \
         connection status."
        );
        assert_eq!(
            ended(AttachEnd::Signal("SIGTERM".to_string())),
            "Detached after receiving SIGTERM."
        );
    }

    #[test]
    fn bytes_typed_but_not_sent_are_counted_last() {
        assert_eq!(
            unsent_line(12).as_deref(),
            Some("Warning: 12 bytes of typed input were not sent.")
        );
        assert_eq!(unsent_line(0), None);
    }
}
