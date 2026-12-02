//! Opens one saved SSH session and negotiates the remote Facade Framework entry point.

use std::io;
use std::path::Path;
use std::process::ExitStatus;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use facade_base::api_v1::daemon::SshInteraction;
use facade_base::api_v1::{ErrorBody, MAX_LINE_BYTES};
use facade_base::model::machine::Unreached;
use facade_base::ssh::{
    BOOTSTRAP_INSTALL, BOOTSTRAP_READY, BOOTSTRAP_SERVE, BootstrapAction, REMOTE_BOOTSTRAP_BEGIN,
    REMOTE_CSH_LOGIN, RemoteLoginShell, RemoteProbe, RemoteSystem, SshMode, bootstrap_action,
    cold_unix_bootstrap_line, parse_remote_home, parse_remote_platform, parse_remote_probe,
    probe_login_system, remote_install_command, remote_login_bootstrap_command,
    remote_platform_probe, spawn_ssh_async, ssh_cold_unix_login_args, ssh_login_args,
    system_for_home,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::task::JoinHandle;

use super::wire;
use crate::{SavedReader, SavedSsh};

const STDERR_BYTES: usize = 32 * 1024;
const EXIT_GRACE: Duration = Duration::from_millis(250);

pub(super) struct FailedAttempt {
    pub(super) error: ErrorBody,
    pub(super) sleeping: bool,
    pub(super) ssh_error: Option<String>,
    pub(super) interaction: Option<SshInteraction>,
}

impl From<ErrorBody> for FailedAttempt {
    fn from(error: ErrorBody) -> Self {
        Self {
            error,
            sleeping: false,
            ssh_error: None,
            interaction: None,
        }
    }
}

impl FailedAttempt {
    pub(super) fn sleeping() -> Self {
        Self {
            error: wire::error("unavailable", "The machine is sleeping."),
            sleeping: true,
            ssh_error: None,
            interaction: None,
        }
    }

    pub(super) fn from_ssh(
        ssh: &SavedSsh,
        diagnostics: Diagnostics,
        error: ErrorBody,
        sleeping: bool,
    ) -> Self {
        let ssh_error = (!diagnostics.stderr.trim().is_empty()).then(|| diagnostics.stderr.clone());
        if sleeping {
            return Self {
                ssh_error,
                ..Self::sleeping()
            };
        }
        let (error, interaction) = ssh_failure(ssh, diagnostics, error);
        Self {
            error,
            interaction,
            sleeping: false,
            ssh_error,
        }
    }

    fn describe_saved_login(&mut self, destination: &str, recognized: bool) {
        let destination = destination.strip_prefix("ssh://").unwrap_or(destination);
        let address = destination
            .rsplit_once('@')
            .map_or(destination, |(_, host)| host);
        let waiting_for = if recognized {
            "the remote Facade bootstrap to report its home and build"
        } else {
            "the remote login to respond"
        };
        let cause = self.error.message.trim_end();
        let mut message = format!(
            "SSH to saved destination {address:?} failed while waiting for {waiting_for}. {cause}"
        );
        if !recognized {
            // NET-33. Adding the same verified machine again updates its saved connection.
            if !cause.ends_with(['.', '!', '?']) {
                message.push('.');
            }
            message.push_str(
                " If the SSH address changed, run 'facade machine add' again with the new destination and the same remote Facade home.",
            );
        }
        self.ssh_error = Some(message.clone());
        self.error.message = message;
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
            && facade_base::build_time(build).is_some()
        {
            let command = cold_unix_bootstrap_line(
                ssh.config.remote_home.as_deref(),
                build,
                wake,
                may_install,
                &ssh.config.machine_id,
            )
            .map_err(|error| ErrorBody::invalid_argument(error.to_string()))?;
            let mut bytes = command.into_bytes();
            bytes.extend(initial_frames()?);
            Some(bytes)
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
            early.as_deref(),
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
                ssh.config.ssh_destination,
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
                let mut error = wire::error(
                    "not_found",
                    format!(
                        "Facade Framework is not installed on {}, and nothing was installed. \
                         Starting an agent there over a direct connection installs it, as does \
                         adding the machine directly with 'facade machine add'.",
                        ssh.config.ssh_destination,
                    ),
                );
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
                        "Facade Framework on {} is newer than local build {build}. Upgrade local Facade Framework and retry.",
                        ssh.config.ssh_destination,
                    ),
                ).into());
            }
        };
        match ready {
            Ok(()) => {
                facade_base::perf_mark!("c6.serve.ready", machine);
                Ok((pipes, report.reader, initial_sent))
            }
            Err(error) => {
                let diagnostics = pipes.finish().await;
                let sleeping = !wake
                    && error.data.reason == "unavailable"
                    && diagnostics.exit_code() == Some(3);
                let mut failure = FailedAttempt::from_ssh(ssh, diagnostics, error, sleeping);
                if action == BootstrapAction::Install
                    && let Ok(command) =
                        remote_install_command(report.reader.system(), build, &report.home)
                {
                    failure.error.message.push_str(&format!(
                        "\nTo install Facade Framework {build} manually on {}, run:\n{command}\n\
                         For offline installation, use the matching release archive and SHA256SUMS with the installer's package option.",
                        ssh.config.ssh_destination,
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
        early: Option<&[u8]>,
    ) -> Result<(Self, BootstrapReport), FailedLogin> {
        let mut reader = identified.unwrap_or(SavedReader::UnixCommand);
        let system = reader.system();
        let args = if early.is_some() {
            ssh_cold_unix_login_args(&ssh.argv, control_dir)
        } else {
            ssh_login_args(&ssh.argv, SshMode::Saved, control_dir, system)
        }
        .map_err(|error| ErrorBody::invalid_argument(error.to_string()))?;
        let mut command = Command::from(facade_base::programs::command("ssh"));
        // Keep OpenSSH's diagnostics recognizable while retaining their original text.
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
        let mut recognized = false;
        // NET-15. The SSH setup and the machine protocol use the same deadline, with separate causes.
        let setup = tokio::time::timeout(wire::INTRODUCTION_TIMEOUT, async {
            if let Some(bytes) = early {
                let using_command = pipes.begin_unix(machine, bytes).await?;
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
        .await
        .unwrap_or_else(|_| {
            Err(wire::error(
                "unavailable",
                format!(
                    "The SSH attempt timed out after {} seconds.",
                    wire::INTRODUCTION_TIMEOUT.as_secs()
                ),
            ))
        });
        match setup {
            Ok(report) => Ok((pipes, report)),
            Err(error) => {
                let diagnostics = pipes.finish().await;
                let discover_again = !recognized
                    && !diagnostics.login_failed()
                    && error.data.reason == "unavailable";
                let mut attempt = FailedAttempt::from_ssh(ssh, diagnostics, error, false);
                if attempt.error.data.reason == "unavailable" {
                    attempt.describe_saved_login(&ssh.config.ssh_destination, recognized);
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
            facade_base::perf_mark!("c6.bootstrap.sent", machine);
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
                "SSH closed before the remote Facade bootstrap began.",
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
        config: &crate::SavedConnection,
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
            "SSH closed before the remote Facade bootstrap began.",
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
                "SSH closed before reporting the remote Facade home.",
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
                "Expected the remote Facade bootstrap to report ready.",
            )),
            None => Err(wire::error(
                "unavailable",
                "SSH closed before the remote Facade bootstrap was ready.",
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
            "Incomplete remote Facade bootstrap line.",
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
        let stderr = String::from_utf8_lossy(&self.diagnostics.lock().unwrap()).into_owned();
        Diagnostics { status, stderr }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.drain.abort();
    }
}

pub(super) struct Diagnostics {
    pub(super) status: Option<ExitStatus>,
    pub(super) stderr: String,
}

impl Diagnostics {
    pub(super) fn exit_code(&self) -> Option<i32> {
        self.status.and_then(|status| status.code())
    }

    fn login_failed(&self) -> bool {
        // NET-54. SSH can carry exit 255 from the remote command. Use its diagnostic
        // to recognize an authentication or transport failure.
        self.needs_interaction()
            || self.stderr.lines().any(|line| {
                line.starts_with("ssh: connect to host ")
                    || line.starts_with("ssh: Could not resolve hostname ")
            })
    }

    pub(super) fn needs_interaction(&self) -> bool {
        if self.exit_code() != Some(255) {
            return false;
        }
        let stderr = self.stderr.to_ascii_lowercase();
        [
            "permission denied (",
            "too many authentication failures",
            "no supported authentication methods",
            "host key verification failed",
            "remote host identification has changed",
            "no matching host key is known for",
        ]
        .iter()
        .any(|reason| stderr.contains(reason))
    }
}

fn ssh_failure(
    ssh: &SavedSsh,
    diagnostics: Diagnostics,
    mut error: ErrorBody,
) -> (ErrorBody, Option<SshInteraction>) {
    let config = &ssh.config;
    if !matches!(
        error.data.reason.as_str(),
        "unavailable" | "invalid_argument"
    ) {
        return (error, None);
    }
    if diagnostics.needs_interaction() {
        let mut command = vec!["facade".to_owned(), "machine".to_owned(), "add".to_owned()];
        if let Some(home) = &config.remote_home {
            command.extend(["--home".to_owned(), home.clone()]);
        }
        command.extend(facade_base::ssh::own_login_args(&ssh.argv).iter().cloned());
        let interaction = SshInteraction {
            message: diagnostics.stderr,
            command,
        };
        let mut error = wire::error("ssh_interaction_required", "SSH needs interaction.");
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
        return (error, Some(interaction));
    }
    if !diagnostics.stderr.trim().is_empty() {
        if error.data.reason == "unavailable"
            && diagnostics.status.is_some_and(|status| !status.success())
        {
            error.message = diagnostics.stderr;
        } else {
            error.message.push('\n');
            error.message.push_str(&diagnostics.stderr);
        }
    }
    (error, None)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::ExitStatus;

    use super::{Diagnostics, ssh_failure, wire};
    use crate::{SavedConnection, SavedSsh};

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

    /// A key that stopped working asks for a login. The command it gives repeats the person's own
    /// SSH arguments, which can ask for a password, not the key-only ones Facade saved.
    #[test]
    fn a_login_request_gives_the_person_s_own_ssh_arguments() {
        let own: Vec<String> = ["-J", "sshlab@203.0.113.7", "-p", "2222", "qatest1@10.0.0.2"]
            .map(String::from)
            .to_vec();
        // Facade passes its key as an absolute path, which on Windows starts with a drive.
        let key = Path::new(if cfg!(windows) {
            r"C:\facade\ssh\id_ed25519"
        } else {
            "/srv/facade/ssh/id_ed25519"
        });
        for saved in [
            facade_base::ssh::dedicated_login_args(&own, key, None).unwrap(),
            facade_base::ssh::trusted_login_args(&own, None).unwrap(),
        ] {
            let ssh = SavedSsh {
                config: SavedConnection {
                    machine_id: "35b98e3a".into(),
                    ssh_destination: "qatest1@10.0.0.2".into(),
                    remote_home: Some("/home/qatest1/.facade".into()),
                },
                argv: saved,
                reader: None,
            };
            let diagnostics = Diagnostics {
                status: Some(exit_255()),
                stderr: "qatest1@10.0.0.2: Permission denied (publickey,password).".into(),
            };
            let (error, interaction) =
                ssh_failure(&ssh, diagnostics, wire::error("unavailable", "SSH failed."));
            assert_eq!(error.data.reason, "ssh_interaction_required");
            let mut command = [
                "facade",
                "machine",
                "add",
                "--home",
                "/home/qatest1/.facade",
            ]
            .map(String::from)
            .to_vec();
            command.extend(own.iter().cloned());
            assert_eq!(interaction.unwrap().command, command);
        }
    }
}
