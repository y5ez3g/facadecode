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
    RemoteLoginShell, RemoteProbe, RemoteSystem, SshMode, bootstrap_action, parse_remote_home,
    parse_remote_platform, parse_remote_probe, probe_login_system, remote_install_command,
    remote_login_bootstrap_command, remote_platform_probe, spawn_ssh_async, ssh_login_args,
    system_for_home,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::task::JoinHandle;

use super::wire;
use crate::SavedSsh;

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
}

pub(super) struct Pipes {
    pub(super) read: BufReader<ChildStdout>,
    pub(super) write: ChildStdin,
    pub(super) process: Process,
}

async fn saved_login_system(ssh: &SavedSsh) -> Option<RemoteSystem> {
    if let Some(home) = &ssh.config.remote_home {
        return Some(system_for_home(home));
    }
    let args = ssh.argv.clone();
    tokio::task::spawn_blocking(move || probe_login_system(&args))
        .await
        .unwrap_or_default()
}

impl Pipes {
    pub(super) async fn open(
        ssh: &SavedSsh,
        build: &str,
        wake: bool,
        may_install: bool,
        control_dir: Option<&Path>,
    ) -> Result<Self, FailedAttempt> {
        let home = ssh.config.remote_home.as_deref();
        let machine = ssh.config.machine_id.as_str();
        facade_base::perf_mark!("c6.connect.begin", machine);
        let identified = saved_login_system(ssh).await;
        facade_base::perf_mark!("c6.login_probe.end", machine);
        let system = identified.unwrap_or(RemoteSystem::Unix);
        let args = ssh_login_args(&ssh.argv, SshMode::Saved, control_dir, system)
            .map_err(|error| ErrorBody::invalid_argument(error.to_string()))?;
        let mut command = Command::from(facade_base::programs::command("ssh"));
        // Keep OpenSSH's diagnostics recognizable while retaining their original text.
        command.args(args).env("LC_ALL", "C");
        facade_base::perf_mark!("c6.ssh.spawn", machine);
        let mut pipes = Self::spawn(command).map_err(|error| {
            let reason = if error.kind() == io::ErrorKind::NotFound {
                "not_found"
            } else {
                "unavailable"
            };
            wire::error(reason, format!("Could not start SSH: {error}"))
        })?;
        let (shell, remote_home, probe) = match wire::in_time(pipes.probe(
            machine,
            system,
            home,
            build,
            wake,
            may_install,
        ))
        .await
        {
            Ok(probed) => probed,
            Err(error) => {
                let mut failure = FailedAttempt::from_ssh(ssh, pipes.finish().await, error, false);
                if identified.is_none() {
                    failure.error.message = format!(
                        "OpenSSH could not identify the remote server before starting its login: {}",
                        failure.error.message
                    );
                }
                return Err(failure);
            }
        };
        let action = bootstrap_action(&probe, build, may_install).map_err(|error| {
            ErrorBody::invalid_argument(format!(
                "Invalid Facade Framework build reported by {}. {error}.",
                ssh.config.ssh_destination,
            ))
        })?;
        facade_base::perf_mark!("c6.serve.sent", machine);
        let ready = match action {
            BootstrapAction::Serve => wire::in_time(pipes.serve(BOOTSTRAP_SERVE)).await,
            BootstrapAction::Install => pipes.serve(BOOTSTRAP_INSTALL).await,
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
                Ok(pipes)
            }
            Err(error) => {
                let diagnostics = pipes.finish().await;
                let sleeping = !wake
                    && error.data.reason == "unavailable"
                    && diagnostics.exit_code() == Some(3);
                let mut failure = FailedAttempt::from_ssh(ssh, diagnostics, error, sleeping);
                if action == BootstrapAction::Install
                    && let Ok(command) = remote_install_command(shell.system(), build, &remote_home)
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

    async fn probe(
        &mut self,
        machine: &str,
        system: RemoteSystem,
        home: Option<&str>,
        build: &str,
        wake: bool,
        may_install: bool,
    ) -> Result<(RemoteLoginShell, String, RemoteProbe), ErrorBody> {
        self.send(remote_platform_probe(system)).await?;
        facade_base::perf_mark!("c6.platform.sent", machine);
        let shell = find_login_line(
            &mut self.read,
            parse_remote_platform,
            "SSH closed before identifying the remote login shell.",
        )
        .await?;
        facade_base::perf_mark!("c6.platform.answer", machine);
        let command = remote_login_bootstrap_command(shell, home, build, wake, may_install)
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
        let line = read_control(&mut self.read).await?.ok_or_else(|| {
            wire::error(
                "unavailable",
                "SSH closed before reporting the remote Facade home.",
            )
        })?;
        let home = parse_remote_home(shell.system(), &line)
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
        Ok((shell, home, probe))
    }

    async fn send(&mut self, bytes: &[u8]) -> Result<(), ErrorBody> {
        // Each line sent here waits for its answer.
        facade_base::perf_count!("ssh.wait", 1);
        self.write.write_all(bytes).await.map_err(wire::io_error)?;
        self.write.flush().await.map_err(wire::io_error)
    }

    async fn serve(&mut self, action: &[u8]) -> Result<(), ErrorBody> {
        self.send(action).await?;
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
