//! Opens one saved SSH session and negotiates the remote Facade Framework entry point.

use std::io;
use std::path::Path;
use std::process::ExitStatus;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use facade_base::address::{full_machine_id, short_machine_id};
use facade_base::api_v1::daemon::{MachineQuery, MachineState, QueryStatus, SshInteraction};
use facade_base::api_v1::{ErrorBody, MAX_LINE_BYTES};
use facade_base::model::machine::{ExecutionOutcome, MachineIdentity, Unreached};
use facade_base::ssh::{
    BOOTSTRAP_INSTALL, BOOTSTRAP_READY, BOOTSTRAP_SERVE, BootstrapAction,
    INSTALLER_DOWNLOAD_FAILED, REMOTE_BOOTSTRAP_BEGIN, REMOTE_CSH_LOGIN, RemoteLoginShell,
    RemoteProbe, RemoteSystem, SshMode, bootstrap_action, cold_unix_bootstrap_command,
    parse_remote_home, parse_remote_platform, parse_remote_probe, probe_login_system,
    remote_install_command, remote_login_bootstrap_command, remote_platform_probe, spawn_ssh_async,
    ssh_cold_unix_login_args, ssh_login_args, system_for_home,
};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::task::JoinHandle;

use crate::network::connections::routes::is_uuid_v4;
use crate::network::wire;
use crate::records::store::{SavedReader, SavedSsh};

const STDERR_BYTES: usize = 32 * 1024;
const EXIT_GRACE: Duration = Duration::from_millis(250);
const UPGRADE_LOCAL: &str = "Upgrade local Facade Framework and retry.";
const UPGRADE_DIALER: &str = "The machine opening this saved connection runs an older Facade Framework build than its destination. Upgrade the dialing machine and retry.";

fn missing_installation(machine: &str) -> String {
    format!(
        "Facade Framework is not installed on {machine}; nothing was installed. Start an agent \
         there over a direct connection, or use the CLI command 'facade machine add' to install \
         it."
    )
}

pub(super) struct FailedAttempt {
    pub(super) error: ErrorBody,
    pub(super) sleeping: bool,
    cause: Option<SshCause>,
    pub(super) interaction: Option<SshInteraction>,
    login_failure: Option<SavedLoginFailure>,
    person_message: Option<String>,
    install_help: Option<String>,
}

struct SavedLoginFailure {
    recognized: bool,
    timed_out: bool,
}

impl From<ErrorBody> for FailedAttempt {
    fn from(error: ErrorBody) -> Self {
        Self {
            error,
            sleeping: false,
            cause: None,
            interaction: None,
            login_failure: None,
            person_message: None,
            install_help: None,
        }
    }
}

impl FailedAttempt {
    pub(super) fn sleeping() -> Self {
        Self {
            error: wire::error("unavailable", "The machine is sleeping."),
            sleeping: true,
            cause: None,
            interaction: None,
            login_failure: None,
            person_message: None,
            install_help: None,
        }
    }

    pub(super) fn from_ssh(diagnostics: Diagnostics, mut error: ErrorBody, sleeping: bool) -> Self {
        if sleeping {
            return Self::sleeping();
        }
        if !matches!(
            error.data.reason.as_str(),
            "unavailable" | "invalid_argument"
        ) {
            return error.into();
        }
        let cause = diagnostics.cause.filter(|cause| {
            // An unrelated stderr line should not replace a Facade bootstrap format error.
            error.data.reason != "invalid_argument" || !matches!(cause, SshCause::Other)
        });
        let mut interaction = None;
        if let Some(cause) = diagnostics.interaction_cause() {
            let message = cause.message();
            error = wire::error("ssh_interaction_required", message);
            // NET-14, SEC-13. Name the repair command without copying saved option values.
            interaction = Some(SshInteraction {
                message: message.into(),
                command: ["facade", "machine", "add"].map(str::to_owned).into(),
            });
        } else if let Some(cause) = cause {
            error.message = cause.message().into();
        }
        Self {
            error,
            interaction,
            sleeping: false,
            cause,
            login_failure: None,
            person_message: None,
            install_help: None,
        }
    }

    pub(super) fn ssh_error(&self) -> Option<String> {
        self.cause.map(|cause| cause.message().into())
    }

    pub(super) fn person_diagnostic(&self) -> Option<String> {
        if let Some(message) = &self.person_message {
            return Some(message.clone());
        }
        self.interaction.as_ref().map(|_| {
            format!(
                "{} Run 'facade machine add' again with the saved SSH options and remote data folder.",
                self.error.message
            )
        })
    }

    /// SEC-13. The address and repair text are presented only to a person on the dialing machine.
    pub(super) fn for_caller(&self, disclose: bool) -> ErrorBody {
        let mut error = self.error.clone();
        if disclose {
            if let Some(message) = self.person_diagnostic() {
                error.message = message;
            }
            if let Some(interaction) = &self.interaction {
                wire::detail(
                    &mut error,
                    "message",
                    serde_json::json!(interaction.message),
                );
                wire::detail(
                    &mut error,
                    "command",
                    serde_json::json!(interaction.command),
                );
            }
            if let Some(help) = &self.install_help {
                error.message.push_str(help);
            }
        }
        error
    }

    fn record_saved_login_failure(&mut self, recognized: bool, timed_out: bool) {
        if self.interaction.is_none() && (timed_out || self.cause.is_none()) {
            let cause = if timed_out {
                SshCause::Timeout
            } else {
                SshCause::Other
            };
            self.error.message = cause.message().into();
            self.cause = Some(cause);
        }
        self.login_failure = Some(SavedLoginFailure {
            recognized,
            timed_out,
        });
    }

    /// NET-15, SEC-13. Prepare the shared local-person diagnostic once the saved name is known.
    pub(super) fn describe_saved_login(&mut self, machine: &str, destination: &str) {
        let Some(SavedLoginFailure {
            recognized,
            timed_out,
        }) = self.login_failure.take()
        else {
            return;
        };
        let address = destination.strip_prefix("ssh://").unwrap_or(destination);
        let cause = self
            .cause
            .expect("a recorded SSH login failure has a cause");
        let interaction = self.interaction.is_some();
        let seconds = wire::INTRODUCTION_TIMEOUT.as_secs();
        let mut message = format!("Could not connect to {machine} at {address}: ");

        if recognized {
            message.push_str("Facade Framework did not respond");
            if timed_out {
                message.push_str(&format!(" within {seconds} seconds"));
            }
            message.push('.');
            if interaction || (!timed_out && !matches!(cause, SshCause::Other)) {
                let (first, rest) = cause.person_reason().split_at(1);
                message.push(' ');
                message.push_str(&first.to_ascii_uppercase());
                message.push_str(rest);
            }
        } else if timed_out && !interaction {
            message.push_str(&format!(
                "the SSH login did not respond within {seconds} seconds."
            ));
        } else {
            message.push_str(cause.person_reason());
            if timed_out {
                message.push_str(&format!(
                    " The login did not finish within {seconds} seconds."
                ));
            }
        }

        if interaction {
            message.push_str(
                " Run 'facade machine add' again with the same address and SSH options. \
                 If you used '--home' the first time, use it again.",
            );
        } else if !recognized {
            // NET-33. Adding the same verified machine again updates its saved connection.
            message.push_str(
                " If its address changed, run 'facade machine add' again with the new address.",
            );
        }
        self.person_message = Some(message);
    }
}

pub(super) struct Pipes {
    pub(super) read: BufReader<ChildStdout>,
    pub(super) write: ChildStdin,
    pub(super) process: Process,
}

impl SavedReader {
    fn system(self) -> RemoteSystem {
        match self {
            Self::UnixCommand | Self::UnixShell => RemoteSystem::Unix,
            Self::WindowsShell => RemoteSystem::Windows,
        }
    }
}

impl From<RemoteSystem> for SavedReader {
    fn from(system: RemoteSystem) -> Self {
        match system {
            RemoteSystem::Unix => Self::UnixCommand,
            RemoteSystem::Windows => Self::WindowsShell,
        }
    }
}

struct BootstrapReport {
    reader: SavedReader,
    home: String,
    probe: RemoteProbe,
    early: bool,
}

struct EarlyBootstrap {
    command: String,
    input: Vec<u8>,
}

struct FailedLogin {
    attempt: FailedAttempt,
    discover_again: bool,
}

impl From<ErrorBody> for FailedLogin {
    fn from(error: ErrorBody) -> Self {
        Self {
            attempt: error.into(),
            discover_again: false,
        }
    }
}

async fn discover_reader(ssh: &SavedSsh) -> Option<SavedReader> {
    if let Some(home) = &ssh.config.remote_home {
        return Some(system_for_home(home).into());
    }
    let args = ssh.argv.clone();
    tokio::task::spawn_blocking(move || probe_login_system(&args))
        .await
        .unwrap_or_default()
        .map(Into::into)
}

impl Pipes {
    pub(super) async fn open(
        ssh: &SavedSsh,
        build: &str,
        wake: bool,
        may_install: bool,
        control_dir: Option<&Path>,
        initial_frames: impl FnOnce() -> Result<Vec<u8>, ErrorBody>,
    ) -> Result<(Self, SavedReader, bool), FailedAttempt> {
        let machine = ssh.config.machine_id.as_str();
        facade_base::perf_mark!("c6.connect.begin", machine);
        let identified = match ssh.reader {
            Some(reader) => Some(reader),
            None => discover_reader(ssh).await,
        };
        facade_base::perf_mark!("c6.login_probe.end", machine);
        // NET-53. Unstamped builds share an ID with older binaries that lack the serve flag.
        let early = if identified == Some(SavedReader::UnixCommand)
            && facade_base::build::commit_time(build).is_some()
            && is_uuid_v4(machine)
            && let Some(command) = cold_unix_bootstrap_command(
                ssh.config.remote_home.as_deref(),
                build,
                wake,
                may_install,
            )
            .map_err(|error| ErrorBody::invalid_argument(error.to_string()))?
        {
            // Keep the saved identity off the exec command line.
            let mut input = machine.as_bytes().to_vec();
            input.push(b'\n');
            input.extend(initial_frames()?);
            Some(EarlyBootstrap { command, input })
        } else {
            None
        };
        let (mut pipes, report) = match Self::prepare(
            ssh,
            build,
            wake,
            may_install,
            control_dir,
            identified,
            early.as_ref(),
        )
        .await
        {
            Ok(prepared) => prepared,
            Err(failure) if failure.discover_again && (early.is_some() || ssh.reader.is_some()) => {
                // NET-54. Retry sequentially before sending a build decision or request.
                // A first dial already discovered its platform. A saved hint can be stale.
                let discovered = if ssh.reader.is_some() {
                    let reader = discover_reader(ssh).await;
                    facade_base::perf_mark!("c6.login_probe.end", machine);
                    reader
                } else {
                    identified
                };
                let reader = match (identified, discovered) {
                    (Some(SavedReader::UnixCommand), Some(SavedReader::UnixCommand) | None) => {
                        Some(SavedReader::UnixShell)
                    }
                    _ => discovered,
                };
                Self::prepare(ssh, build, wake, may_install, control_dir, reader, None)
                    .await
                    .map_err(|failure| failure.attempt)?
            }
            Err(failure) => return Err(failure.attempt),
        };
        let action = bootstrap_action(&report.probe, build, may_install).map_err(|error| {
            ErrorBody::invalid_argument(format!(
                "Invalid Facade Framework build reported by {}. {error}.",
                machine,
            ))
        })?;
        let initial_sent = report.early
            && matches!(&report.probe, RemoteProbe::Installed(remote) if remote == build);
        let ready = match action {
            BootstrapAction::Serve => {
                wire::in_time(pipes.serve(machine, (!initial_sent).then_some(BOOTSTRAP_SERVE)))
                    .await
            }
            BootstrapAction::Install => pipes.serve(machine, Some(BOOTSTRAP_INSTALL)).await,
            BootstrapAction::NeedsInstall => {
                // Only a start or resume over a direct connection installs, so this holds for a
                // query here, an operation, and any request a machine on the way forwards.
                let mut error = wire::error("not_found", missing_installation(machine));
                wire::detail(
                    &mut error,
                    "unreached",
                    serde_json::json!(Unreached::NotInstalled),
                );
                return Err(error.into());
            }
            BootstrapAction::UpgradeLocal => {
                return Err(wire::error(
                    "unavailable",
                    format!(
                        "Facade Framework on {machine} is newer than local build {build}. {UPGRADE_LOCAL}",
                    ),
                ).into());
            }
        };
        match ready {
            Ok(()) => {
                facade_base::perf_mark!("c6.serve.ready", machine);
                Ok((pipes, report.reader, initial_sent))
            }
            Err(mut error) => {
                let mut diagnostics = pipes.finish().await;
                let sleeping = !wake
                    && error.data.reason == "unavailable"
                    && diagnostics.exit_code() == Some(3);
                if action == BootstrapAction::Install
                    && diagnostics.installer_download_failed
                    && diagnostics.interaction_cause().is_none()
                {
                    // Retain the installer script's fixed reason without returning its output.
                    error.message = INSTALLER_DOWNLOAD_FAILED.into();
                    diagnostics.cause = None;
                }
                let mut failure = FailedAttempt::from_ssh(diagnostics, error, sleeping);
                if action == BootstrapAction::Install
                    && let Ok(command) =
                        remote_install_command(report.reader.system(), build, &report.home)
                {
                    failure.install_help = Some(format!(
                        "\nTo install Facade Framework {build} manually on {machine}, run:\n{command}\n\
                         For offline installation, use the matching release archive and SHA256SUMS with the installer's package option.",
                    ));
                }
                Err(failure)
            }
        }
    }

    async fn prepare(
        ssh: &SavedSsh,
        build: &str,
        wake: bool,
        may_install: bool,
        control_dir: Option<&Path>,
        identified: Option<SavedReader>,
        early: Option<&EarlyBootstrap>,
    ) -> Result<(Self, BootstrapReport), FailedLogin> {
        let mut reader = identified.unwrap_or(SavedReader::UnixCommand);
        let system = reader.system();
        let args = if let Some(early) = early {
            ssh_cold_unix_login_args(&ssh.argv, control_dir, &early.command)
        } else {
            ssh_login_args(&ssh.argv, SshMode::Saved, control_dir, system)
        }
        .map_err(|error| ErrorBody::invalid_argument(error.to_string()))?;
        let mut command = Command::from(facade_base::programs::command("ssh"));
        // Keep OpenSSH's diagnostics recognizable for local failure classification.
        command.args(args).env("LC_ALL", "C");
        let machine = ssh.config.machine_id.as_str();
        facade_base::perf_mark!("c6.ssh.spawn", machine);
        let mut pipes = Self::spawn(command).map_err(|error| {
            let reason = if error.kind() == io::ErrorKind::NotFound {
                "not_found"
            } else {
                "unavailable"
            };
            wire::error(reason, format!("Could not start SSH: {error}"))
        })?;
        if early.is_some() {
            facade_base::perf_mark!("c6.bootstrap.sent", machine);
        }
        let mut recognized = false;
        // NET-15. The SSH setup and the machine protocol use the same deadline, with separate causes.
        let setup = tokio::time::timeout(wire::INTRODUCTION_TIMEOUT, async {
            if let Some(early) = early {
                let using_command = pipes.begin_unix(machine, &early.input).await?;
                recognized = true;
                if using_command {
                    let (home, probe) = pipes.read_report(machine, system).await?;
                    facade_base::perf_mark!("c6.bootstrap.early.report", machine);
                    return Ok(BootstrapReport {
                        reader,
                        home,
                        probe,
                        early: true,
                    });
                }
                reader = SavedReader::UnixShell;
            }
            let (shell, home, probe) = pipes
                .probe(
                    &ssh.config,
                    system,
                    build,
                    wake,
                    may_install,
                    &mut recognized,
                )
                .await?;
            let reader = if reader.system() == shell.system() {
                reader
            } else {
                shell.system().into()
            };
            Ok(BootstrapReport {
                reader,
                home,
                probe,
                early: false,
            })
        })
        .await;
        let timed_out = setup.is_err();
        let setup =
            setup.unwrap_or_else(|_| Err(wire::error("unavailable", SshCause::Timeout.message())));
        match setup {
            Ok(report) => Ok((pipes, report)),
            Err(error) => {
                let diagnostics = pipes.finish().await;
                let discover_again = !recognized
                    && !diagnostics.login_failed()
                    && error.data.reason == "unavailable";
                let mut attempt = FailedAttempt::from_ssh(diagnostics, error, false);
                if matches!(
                    attempt.error.data.reason.as_str(),
                    "unavailable" | "ssh_interaction_required"
                ) {
                    attempt.record_saved_login_failure(recognized, timed_out);
                }
                Err(FailedLogin {
                    attempt,
                    discover_again,
                })
            }
        }
    }

    fn spawn(command: Command) -> io::Result<Self> {
        let (mut child, write, read) = spawn_ssh_async(command)?;
        let read = BufReader::new(read);
        let mut stderr = child.stderr.take().expect("piped SSH stderr");
        let diagnostics = Arc::new(Mutex::new(Vec::new()));
        let output = diagnostics.clone();
        let drain = tokio::spawn(async move {
            let mut chunk = [0; 4096];
            while let Ok(count) = stderr.read(&mut chunk).await {
                if count == 0 {
                    break;
                }
                let mut output = output.lock().unwrap();
                let excess = (output.len() + count).saturating_sub(STDERR_BYTES);
                output.drain(..excess);
                output.extend_from_slice(&chunk[..count]);
            }
        });
        Ok(Self {
            read,
            write,
            process: Process {
                child,
                drain,
                diagnostics,
            },
        })
    }

    /// Waits for the bootstrap marker or the C-shell reader on the same SSH stream.
    async fn begin_unix(&mut self, machine: &str, bytes: &[u8]) -> Result<bool, ErrorBody> {
        let write = &mut self.write;
        let sending = async {
            facade_base::perf_count!("ssh.wait", 1);
            write.write_all(bytes).await.map_err(wire::io_error)?;
            write.flush().await.map_err(wire::io_error)?;
            facade_base::perf_mark!("c6.hello.sent", machine);
            facade_base::perf_mark!("c6.bootstrap.early.sent", machine);
            Ok::<(), ErrorBody>(())
        };
        let marker = async {
            let using_command = find_login_line(
                &mut self.read,
                |line| match line {
                    REMOTE_BOOTSTRAP_BEGIN => Some(true),
                    REMOTE_CSH_LOGIN => Some(false),
                    _ => None,
                },
                "SSH closed before Facade Framework startup began on the remote machine.",
            )
            .await?;
            facade_base::perf_mark!("c6.bootstrap.early.marker", machine);
            if using_command {
                facade_base::perf_mark!("c6.bootstrap.begun", machine);
            }
            Ok(using_command)
        };
        let ((), using_command) = tokio::try_join!(sending, marker)?;
        Ok(using_command)
    }

    async fn probe(
        &mut self,
        config: &crate::records::store::SavedConnection,
        system: RemoteSystem,
        build: &str,
        wake: bool,
        may_install: bool,
        recognized: &mut bool,
    ) -> Result<(RemoteLoginShell, String, RemoteProbe), ErrorBody> {
        let machine = config.machine_id.as_str();
        self.send(remote_platform_probe(system)).await?;
        facade_base::perf_mark!("c6.platform.sent", machine);
        let shell = find_login_line(
            &mut self.read,
            parse_remote_platform,
            "SSH closed before identifying the remote login shell.",
        )
        .await?;
        facade_base::perf_mark!("c6.platform.answer", machine);
        *recognized = true;
        let command = remote_login_bootstrap_command(
            shell,
            config.remote_home.as_deref(),
            build,
            wake,
            may_install,
        )
        .map_err(|error| ErrorBody::invalid_argument(error.to_string()))?;
        self.send(command.as_bytes()).await?;
        facade_base::perf_mark!("c6.bootstrap.sent", machine);
        find_login_line(
            &mut self.read,
            |line| (line == REMOTE_BOOTSTRAP_BEGIN).then_some(()),
            "SSH closed before Facade Framework startup began on the remote machine.",
        )
        .await?;
        facade_base::perf_mark!("c6.bootstrap.begun", machine);
        let (home, probe) = self.read_report(machine, shell.system()).await?;
        Ok((shell, home, probe))
    }

    async fn read_report(
        &mut self,
        machine: &str,
        system: RemoteSystem,
    ) -> Result<(String, RemoteProbe), ErrorBody> {
        let line = read_control(&mut self.read).await?.ok_or_else(|| {
            wire::error(
                "unavailable",
                "SSH closed before reporting the remote Facade Framework data folder.",
            )
        })?;
        let home = parse_remote_home(system, &line)
            .map_err(|error| ErrorBody::invalid_argument(error.to_string()))?;
        let line = read_control(&mut self.read).await?.ok_or_else(|| {
            wire::error(
                "unavailable",
                "SSH closed before reporting the remote Facade Framework version.",
            )
        })?;
        let line = std::str::from_utf8(&line).map_err(|_| {
            ErrorBody::invalid_argument("Expected a UTF-8 Facade Framework version line.")
        })?;
        let probe = parse_remote_probe(line)
            .map_err(|error| ErrorBody::invalid_argument(error.to_string()))?;
        facade_base::perf_mark!("c6.bootstrap.answer", machine);
        Ok((home, probe))
    }

    async fn send(&mut self, bytes: &[u8]) -> Result<(), ErrorBody> {
        facade_base::perf_count!("ssh.wait", 1);
        self.write.write_all(bytes).await.map_err(wire::io_error)?;
        self.write.flush().await.map_err(wire::io_error)
    }

    async fn serve(&mut self, machine: &str, action: Option<&[u8]>) -> Result<(), ErrorBody> {
        if let Some(action) = action {
            facade_base::perf_mark!("c6.serve.sent", machine);
            self.send(action).await?;
        }
        match read_control(&mut self.read).await? {
            Some(line) if line == BOOTSTRAP_READY.as_bytes() => Ok(()),
            Some(_) => Err(ErrorBody::invalid_argument(
                "The remote Facade Framework startup did not report that it was ready.",
            )),
            None => Err(wire::error(
                "unavailable",
                "SSH closed before Facade Framework was ready on the remote machine.",
            )),
        }
    }

    async fn finish(self) -> Diagnostics {
        let Self {
            read,
            write,
            process,
        } = self;
        drop((read, write));
        process.finish().await
    }
}

async fn find_login_line<T>(
    read: &mut BufReader<ChildStdout>,
    parse: impl Fn(&[u8]) -> Option<T>,
    closed: &str,
) -> Result<T, ErrorBody> {
    while let Some(line) = read_control(read).await? {
        if let Some(value) = parse(&line) {
            return Ok(value);
        }
    }
    Err(wire::error("unavailable", closed))
}

async fn read_control(read: &mut BufReader<ChildStdout>) -> Result<Option<Vec<u8>>, ErrorBody> {
    let mut line = Vec::new();
    let bytes = read
        .take(MAX_LINE_BYTES as u64 + 1)
        .read_until(b'\n', &mut line)
        .await
        .map_err(wire::io_error)?;
    if bytes == 0 {
        return Ok(None);
    }
    if bytes > MAX_LINE_BYTES {
        return Err(ErrorBody::line_too_long());
    }
    if line.pop() != Some(b'\n') {
        return Err(ErrorBody::invalid_argument(
            "Incomplete Facade Framework startup response from the remote machine.",
        ));
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(Some(line))
}

pub(super) struct Process {
    child: Child,
    drain: JoinHandle<()>,
    diagnostics: Arc<Mutex<Vec<u8>>>,
}

impl Process {
    /// Lets an exiting client report its last error. The session's pipe ends have already closed.
    pub(super) async fn finish(mut self) -> Diagnostics {
        let status = match tokio::time::timeout(EXIT_GRACE, self.child.wait()).await {
            Ok(status) => status.ok(),
            Err(_) => {
                let _ = self.child.start_kill();
                None
            }
        };
        let _ = tokio::time::timeout(EXIT_GRACE, &mut self.drain).await;
        let stderr = self.diagnostics.lock().unwrap();
        Diagnostics::new(status, &String::from_utf8_lossy(&stderr))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.drain.abort();
    }
}

pub(super) struct Diagnostics {
    status: Option<ExitStatus>,
    cause: Option<SshCause>,
    transport_failed: bool,
    installer_download_failed: bool,
}

impl Diagnostics {
    fn new(status: Option<ExitStatus>, stderr: &str) -> Self {
        Self {
            status,
            cause: SshCause::classify_native(stderr),
            installer_download_failed: stderr.contains(INSTALLER_DOWNLOAD_FAILED),
            // NET-54. Preserve the transport checks that stop discovery from retrying a failed login.
            transport_failed: stderr.lines().any(|line| {
                line.starts_with("ssh: connect to host ")
                    || line.starts_with("ssh: Could not resolve hostname ")
            }),
        }
    }

    pub(super) fn exit_code(&self) -> Option<i32> {
        self.status.and_then(|status| status.code())
    }

    fn login_failed(&self) -> bool {
        // NET-54. SSH can carry exit 255 from the remote command. Use its diagnostic
        // to recognize an authentication or transport failure.
        self.interaction_cause().is_some() || self.transport_failed
    }

    fn interaction_cause(&self) -> Option<SshCause> {
        self.cause.filter(|cause| {
            self.exit_code() == Some(255)
                && matches!(cause, SshCause::Authentication | SshCause::HostKey)
        })
    }
}

/// NET-15, SEC-13. Publish only these reasons, never a line supplied by OpenSSH or a proxy.
#[derive(Clone, Copy)]
enum SshCause {
    Timeout,
    Refused,
    NoIdentification,
    HostKey,
    Authentication,
    HostNotFound,
    Configuration,
    Other,
}

/// NET-15, SEC-13. An older relay can put raw SSH text in an internal route reply.
/// Decode its cause and keep only the structured route outcome before handing it to a caller.
pub(super) fn project_route_failure(error: &mut ErrorBody, target: &MachineIdentity) {
    let mut details = error.data.details.take().unwrap_or_default();
    let execution = details
        .remove("execution")
        .and_then(|value| serde_json::from_value::<ExecutionOutcome>(value).ok());
    let unreached = details
        .remove("unreached")
        .and_then(|value| serde_json::from_value::<Unreached>(value).ok());
    let mut sleeping = details
        .remove("machines")
        .and_then(|value| serde_json::from_value::<Vec<MachineQuery>>(value).ok())
        .unwrap_or_default();
    sleeping.retain(|row| row.state == MachineState::Sleeping && is_uuid_v4(&row.machine_id));
    for row in &mut sleeping {
        row.short_id = short_machine_id(&row.machine_id);
        row.selector = full_machine_id(&row.machine_id);
        row.status = QueryStatus::Unavailable;
        row.build = None;
        row.last_seen = row
            .last_seen
            .take()
            .filter(|time| facade_base::time::parse_iso_time(time).is_some());
        row.error = None;
        row.ssh_error = None;
    }
    error.message = match unreached {
        Some(Unreached::NotInstalled) => missing_installation(&target.name),
        Some(Unreached::NoSavedConnection) => {
            "There is no saved connection to this machine.".into()
        }
        _ if !sleeping.is_empty() => "The machine is sleeping.".into(),
        _ => {
            let reported = if error.data.reason == "ssh_interaction_required" {
                details
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(&error.message)
            } else {
                &error.message
            };
            peer_failure_cause(reported).into()
        }
    };
    if !matches!(
        error.data.reason.as_str(),
        "unavailable"
            | "ssh_interaction_required"
            | "not_found"
            | "invalid_argument"
            | "refused"
            | "cancelled"
            | "machine_id_conflict"
            | "machine_id_mismatch"
            | "protocol_incompatible"
    ) {
        error.data.reason = "unavailable".into();
    }
    if let Some(execution) = execution {
        wire::detail(error, "execution", json!(execution));
        wire::detail(error, "machine", json!(target));
    }
    if let Some(unreached) = unreached {
        wire::detail(error, "unreached", json!(unreached));
    }
    if !sleeping.is_empty() {
        wire::detail(error, "machines", json!(sleeping));
    }
}

/// SEC-13. A peer may have sent an older OpenSSH diagnostic or a fixed cause from this build.
fn peer_failure_cause(message: &str) -> &'static str {
    let message = message.trim_end();
    // NET-12. Legacy peers give this fixed instruction after the address and build.
    if message.ends_with(UPGRADE_DIALER)
        || (message.contains(" is newer than local build ") && message.ends_with(UPGRADE_LOCAL))
    {
        return UPGRADE_DIALER;
    }
    SshCause::NATIVE_PATTERNS
        .iter()
        .map(|(cause, _)| *cause)
        .find(|cause| message.ends_with(cause.message()))
        .or_else(|| SshCause::classify_native(message))
        .unwrap_or(SshCause::Other)
        .message()
}

impl SshCause {
    const NATIVE_PATTERNS: &[(Self, &[&str])] = &[
        (
            SshCause::HostKey,
            &[
                "host key verification failed",
                "remote host identification has changed",
                "no matching host key is known for",
            ],
        ),
        (
            SshCause::Authentication,
            &[
                "permission denied (",
                "too many authentication failures",
                "no supported authentication methods",
            ],
        ),
        (SshCause::HostNotFound, &["could not resolve hostname "]),
        (SshCause::Refused, &["connection refused"]),
        (
            SshCause::Timeout,
            &["connection timed out", "operation timed out"],
        ),
        (
            SshCause::NoIdentification,
            &["kex_exchange_identification:", "banner exchange:"],
        ),
        (
            SshCause::Configuration,
            &[
                "bad configuration option",
                "can't open user config file",
                "cannot open user config file",
            ],
        ),
    ];

    /// NET-54. A remote command may produce text and exit 255. Only native login evidence
    /// identifies an authentication failure and stops retrying with another reader.
    fn classify_native(stderr: &str) -> Option<Self> {
        if stderr.trim().is_empty() {
            return None;
        }
        let lower = stderr.to_ascii_lowercase();
        Some(
            Self::NATIVE_PATTERNS
                .iter()
                .find_map(|(cause, patterns)| {
                    patterns
                        .iter()
                        .any(|pattern| lower.contains(pattern))
                        .then_some(*cause)
                })
                .unwrap_or(Self::Other),
        )
    }

    fn message(self) -> &'static str {
        match self {
            Self::Timeout => "The SSH connection timed out.",
            Self::Refused => "The SSH connection was refused.",
            Self::NoIdentification => "The SSH server did not send valid identification.",
            Self::HostKey => "The SSH host key could not be verified.",
            Self::Authentication => "SSH authentication failed.",
            Self::HostNotFound => "The SSH host name could not be resolved.",
            Self::Configuration => "OpenSSH could not read its configuration.",
            Self::Other => "The SSH connection failed.",
        }
    }

    fn person_reason(self) -> &'static str {
        match self {
            Self::Timeout => "the connection timed out.",
            Self::Refused => "the connection was refused.",
            Self::NoIdentification => "the SSH server did not send valid identification.",
            Self::HostKey => "the SSH host key could not be verified.",
            Self::Authentication => "SSH authentication failed.",
            Self::HostNotFound => "the SSH host name could not be resolved.",
            Self::Configuration => "OpenSSH could not read its configuration.",
            Self::Other => "SSH login failed.",
        }
    }
}

#[cfg(test)]
mod tests {
    use std::process::ExitStatus;

    use super::{Diagnostics, FailedAttempt, project_route_failure, wire};
    use facade_base::model::machine::{MachineIdentity, Unreached};
    use serde_json::json;

    fn exit_255() -> ExitStatus {
        #[cfg(unix)]
        use std::os::unix::process::ExitStatusExt;
        #[cfg(windows)]
        use std::os::windows::process::ExitStatusExt;
        #[cfg(unix)]
        return ExitStatus::from_raw(255 << 8);
        #[cfg(windows)]
        return ExitStatus::from_raw(255);
    }

    /// NET-14, NET-15, SEC-13. OpenSSH's paths and saved login arguments stay out of errors.
    #[test]
    fn a_saved_login_refusal_exposes_only_its_safe_cause() {
        let diagnostics = Diagnostics::new(
            Some(exit_255()),
            "Warning: Identity file /test/private-key-7 not accessible.\n\
             /test/private-config-7: diagnostic text\n\
             user@saved-peer: Permission denied (publickey).",
        );
        assert!(diagnostics.login_failed());
        let mut failure = FailedAttempt::from_ssh(
            diagnostics,
            wire::error("unavailable", "SSH failed."),
            false,
        );
        failure.record_saved_login_failure(false, false);
        failure.describe_saved_login("lab-peer", "user@saved-peer");
        let agent = failure.for_caller(false);
        let person = failure.for_caller(true);
        assert_eq!(agent.data.reason, "ssh_interaction_required");
        assert_eq!(agent.message, "SSH authentication failed.");
        assert!(agent.data.details.is_none());
        assert!(person.message.contains("saved-peer"));
        assert!(person.message.contains("SSH authentication failed."));
        assert!(person.message.contains("facade machine add"));
        for value in [agent, person] {
            let response = serde_json::to_string(&value).unwrap();
            assert!(!response.contains("private-key-7"), "{response}");
            assert!(!response.contains("private-config-7"), "{response}");
        }
    }

    /// NET-15, SEC-13. A login timeout identifies the saved address only to the local person.
    #[test]
    fn a_saved_login_timeout_names_the_machine_and_address_for_the_person() {
        let mut failure = FailedAttempt::from(wire::error("unavailable", "SSH failed."));
        failure.record_saved_login_failure(false, true);
        failure.describe_saved_login("lab-peer", "ssh://user@192.0.2.7");

        let cause = "The SSH connection timed out.";
        assert_eq!(failure.for_caller(false), wire::error("unavailable", cause));
        assert_eq!(failure.ssh_error().as_deref(), Some(cause));
        let diagnostic = "Could not connect to lab-peer at user@192.0.2.7: the SSH login did not respond within 10 seconds. \
                          If its address changed, run 'facade machine add' again with the new address.";
        assert_eq!(failure.person_diagnostic().as_deref(), Some(diagnostic));
        assert_eq!(failure.for_caller(true).message, diagnostic);
    }

    /// NET-14, NET-15, SEC-13. Check each person-facing sentence and its fixed cause.
    #[test]
    fn saved_login_diagnostics_match_the_cause_and_stage() {
        let update =
            " If its address changed, run 'facade machine add' again with the new address.";
        let repair = " Run 'facade machine add' again with the same address and SSH options. \
                      If you used '--home' the first time, use it again.";
        let cases = [
            (
                "Connection timed out",
                false,
                false,
                "The SSH connection timed out.",
                "the connection timed out.",
                update,
            ),
            (
                "Connection refused",
                false,
                false,
                "The SSH connection was refused.",
                "the connection was refused.",
                update,
            ),
            (
                "kex_exchange_identification: Connection closed",
                false,
                false,
                "The SSH server did not send valid identification.",
                "the SSH server did not send valid identification.",
                update,
            ),
            (
                "Host key verification failed.",
                false,
                false,
                "The SSH host key could not be verified.",
                "the SSH host key could not be verified.",
                repair,
            ),
            (
                "Permission denied (publickey).",
                false,
                false,
                "SSH authentication failed.",
                "SSH authentication failed.",
                repair,
            ),
            (
                "Could not resolve hostname /test/private-host",
                false,
                false,
                "The SSH host name could not be resolved.",
                "the SSH host name could not be resolved.",
                update,
            ),
            (
                "Can't open user config file /test/private-config",
                false,
                false,
                "OpenSSH could not read its configuration.",
                "OpenSSH could not read its configuration.",
                update,
            ),
            (
                "Unable to negotiate: no matching key exchange method found.",
                false,
                false,
                "The SSH connection failed.",
                "SSH login failed.",
                update,
            ),
            (
                "",
                true,
                true,
                "The SSH connection timed out.",
                "Facade Framework did not respond within 10 seconds.",
                "",
            ),
            (
                "",
                true,
                false,
                "The SSH connection failed.",
                "Facade Framework did not respond.",
                "",
            ),
            (
                "Connection refused",
                true,
                false,
                "The SSH connection was refused.",
                "Facade Framework did not respond. The connection was refused.",
                "",
            ),
            (
                "Permission denied (publickey).",
                false,
                true,
                "SSH authentication failed.",
                "SSH authentication failed. The login did not finish within 10 seconds.",
                repair,
            ),
            (
                "Host key verification failed.",
                true,
                true,
                "The SSH host key could not be verified.",
                "Facade Framework did not respond within 10 seconds. The SSH host key could not be verified.",
                repair,
            ),
        ];
        for (stderr, recognized, timed_out, fixed, reason, guidance) in cases {
            let diagnostics = Diagnostics::new(Some(exit_255()), stderr);
            let mut failure = FailedAttempt::from_ssh(
                diagnostics,
                wire::error("unavailable", "SSH failed."),
                false,
            );
            failure.record_saved_login_failure(recognized, timed_out);
            failure.describe_saved_login("lab-peer", "user@192.0.2.7");

            let agent = failure.for_caller(false);
            assert_eq!(agent.message, fixed);
            assert!(agent.data.details.is_none());
            assert_eq!(failure.ssh_error().as_deref(), Some(fixed));
            let person =
                format!("Could not connect to lab-peer at user@192.0.2.7: {reason}{guidance}");
            assert_eq!(failure.for_caller(true).message, person);
            assert_eq!(
                failure.person_diagnostic().as_deref(),
                Some(person.as_str())
            );
        }
    }

    #[test]
    fn a_bootstrap_format_failure_keeps_its_facade_reason() {
        let diagnostics = Diagnostics::new(Some(exit_255()), "A note from /test/private-config-7");
        let error = wire::error(
            "invalid_argument",
            "The remote Facade Framework startup did not report that it was ready.",
        );
        let failure = FailedAttempt::from_ssh(diagnostics, error.clone(), false);
        assert_eq!(failure.error, error);
        assert!(failure.ssh_error().is_none());
    }

    /// NET-15, SEC-13. Legacy errors supply evidence for the common causes, never output text.
    #[test]
    fn a_route_reply_keeps_only_the_recognized_cause() {
        let target = MachineIdentity {
            machine_id: "35b98e3a-4f80-4d0b-9bb1-88b501b11842".into(),
            name: "lab-peer".into(),
        };
        for (reason, message, detail, safe) in [
            (
                "unavailable",
                "Unrecognized failure reading /test/private-config-7",
                "/test/private-config-7",
                "The SSH connection failed.",
            ),
            (
                "ssh_interaction_required",
                "SSH needs interaction.",
                "Warning: Identity file /test/private-key-7 is not accessible.\n+                 user@lab-peer: Permission denied (publickey).",
                "SSH authentication failed.",
            ),
            (
                "unavailable",
                "Could not reach lab-peer through relay: The SSH connection was refused.",
                "unpublished",
                "The SSH connection was refused.",
            ),
            (
                "unavailable",
                "Facade Framework on /test/private-config-7 is newer than local build 0.0.3. Upgrade local Facade Framework and retry.",
                "unpublished",
                "The machine opening this saved connection runs an older Facade Framework build than its destination. Upgrade the dialing machine and retry.",
            ),
        ] {
            let mut error = wire::error(reason, message);
            wire::detail(&mut error, "message", json!(detail));
            wire::detail(
                &mut error,
                "command",
                json!(["ssh", "-i", "/test/private-key-7"]),
            );
            project_route_failure(&mut error, &target);
            assert_eq!(error, wire::error(reason, safe));
            project_route_failure(&mut error, &target);
            assert_eq!(error, wire::error(reason, safe));
        }

        let mut missing = wire::error("not_found", "A note from /test/private-config-7");
        wire::detail(&mut missing, "unreached", json!(Unreached::NotInstalled));
        project_route_failure(&mut missing, &target);
        project_route_failure(&mut missing, &target);
        assert_eq!(missing.data.reason, "not_found");
        assert_eq!(
            missing.message,
            "Facade Framework is not installed on lab-peer; nothing was installed. Start an \
             agent there over a direct connection, or use the CLI command 'facade machine add' \
             to install it."
        );
    }
}
