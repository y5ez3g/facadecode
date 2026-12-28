//! Logs in to another machine over SSH, starts Facade Framework there and explains login failures.

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use facade_base::api_v1::daemon::SshTransport;
use facade_base::api_v1::daemon_client::transient_transport;
use facade_base::api_v1::{ErrorBody, MAX_LINE_BYTES};
use facade_base::model::terminal::display_name;
use facade_base::ssh::{
    self, BootstrapAction, RemoteLoginShell, RemoteStart, RemoteSystem, SshMode,
};

use crate::arguments::SshTarget;
use crate::errors::{self, Problem, repair_command};
use crate::output::single_line;

/// What starts an SSH login.
#[derive(Clone, Copy)]
pub(super) enum Caller {
    /// A command a person runs, which lends OpenSSH its console.
    Shell,
    /// The daemon, which has no console to lend OpenSSH on Windows and nobody to end a login that
    /// stalls: SSH is killed at `until`.
    Daemon { until: Instant },
}

// Leave time for the person's SSH prompts before the daemon's machine handshake starts.
const SSH_LOGIN_PROBE_TIMEOUT: Duration = Duration::from_secs(120);

/// The native console interruption status Windows reports if SSH takes Ctrl+C first.
pub(super) const CONSOLE_INTERRUPTED: i32 = 0xC000_013A_u32 as i32;

#[derive(Debug)]
pub(super) struct ConsoleInterrupted;

impl std::fmt::Display for ConsoleInterrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("console interrupted")
    }
}

impl std::error::Error for ConsoleInterrupted {}

fn ssh_args(transport: &SshTransport) -> &[String] {
    if transport.ssh_args.is_empty() {
        std::slice::from_ref(&transport.ssh_destination)
    } else {
        &transport.ssh_args
    }
}

/// The login of a saved SSH connection, its system not yet looked up.
pub(super) fn saved_login(transport: &SshTransport) -> SshTarget {
    SshTarget {
        home: transport.remote_home.clone(),
        login_system: None,
        ssh_args: ssh_args(transport).to_vec(),
    }
}

pub(super) fn ssh_reason(detail: &str) -> String {
    let first = detail.lines().next().unwrap_or(detail);
    let reason = first
        .split_once(" over SSH: ")
        .map_or(first, |(_, reason)| reason);
    let reason = if reason.starts_with("ssh: connect to host ") {
        reason.rsplit_once(": ").map_or(reason, |(_, cause)| cause)
    } else {
        reason
    };
    single_line(reason)
}

pub(super) struct SshSession {
    pub(super) child: Child,
    pub(super) input: ChildStdin,
    pub(super) output: BufReader<ChildStdout>,
    pub(super) stderr: std::thread::JoinHandle<SshDiagnostics>,
    pub(super) until: Option<Instant>,
}

impl SshSession {
    fn spawn(words: &[OsString], interactive: bool, caller: Caller) -> anyhow::Result<Self> {
        let (mut command, until) = match caller {
            Caller::Shell => (Command::new("ssh"), None),
            Caller::Daemon { until } => (facade_base::programs::command("ssh"), Some(until)),
        };
        command.args(words).stderr(Stdio::piped());
        let (mut child, input, output) = ssh::spawn_ssh(command).context(errors::NO_OPENSSH)?;
        let stderr = read_ssh_stderr(child.stderr.take(), interactive);
        Ok(Self {
            child,
            input,
            output: BufReader::new(output),
            stderr,
            until,
        })
    }

    /// Runs `talk` on SSH's pipes. Where the session has an end and `talk` outlasts it, SSH is
    /// killed, which `talk` reads as SSH closing.
    pub(super) fn talk<T: Send>(
        &mut self,
        talk: impl FnOnce(&mut ChildStdin, &mut BufReader<ChildStdout>) -> T + Send,
    ) -> T {
        let Self {
            child,
            input,
            output,
            until,
            ..
        } = self;
        let Some(until) = *until else {
            return talk(input, output);
        };
        std::thread::scope(|scope| {
            let (running, ended) = mpsc::channel::<()>();
            let talking = scope.spawn(move || {
                let _running = running;
                talk(input, output)
            });
            let left = until.saturating_duration_since(Instant::now());
            if ended.recv_timeout(left) == Err(mpsc::RecvTimeoutError::Timeout) {
                let _ = child.kill();
            }
            talking
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        })
    }

    pub(super) fn finish(self, kill: bool) -> anyhow::Result<(ExitStatus, SshDiagnostics)> {
        let Self {
            mut child,
            input,
            output,
            stderr,
            until,
        } = self;
        drop((input, output));
        if let Some(until) = until
            && !kill
        {
            while child.try_wait()?.is_none() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        // A child that has already ended ignores this.
        if kill || until.is_some() {
            let _ = child.kill();
        }
        let status = child.wait()?;
        check_interrupted(status)?;
        Ok((status, stderr.join().unwrap_or_default()))
    }
}

#[derive(Clone, Copy)]
pub(super) enum Bootstrap {
    /// Serves after installing Facade Framework where it is missing or upgrading it where it is
    /// older: `machine add` over its direct route.
    Serve,
    /// Serves the build installed there, for the verified connection an add has just set up.
    InstalledServe,
    /// Serves the build installed there for a foreground `machine connect`, which only wakes.
    Connect,
    Admin(ssh::SshAdminMode),
}

pub(super) fn bootstrap_ssh(
    target: &SshTarget,
    words: &[OsString],
    bootstrap: Bootstrap,
    interactive: bool,
    caller: Caller,
) -> anyhow::Result<SshSession> {
    let ssh_args = &target.ssh_args;
    let destination = ssh_destination(target)?;
    let home = target.home.as_deref();
    let build = &facade_base::build::id();
    let start = match bootstrap {
        Bootstrap::Serve | Bootstrap::Admin(ssh::SshAdminMode::Enroll) => {
            RemoteStart::WakeOrInstall
        }
        Bootstrap::InstalledServe
        | Bootstrap::Connect
        | Bootstrap::Admin(ssh::SshAdminMode::Remove) => RemoteStart::WakeOnly,
    };
    let command = |shell| {
        let command = match bootstrap {
            Bootstrap::Serve | Bootstrap::InstalledServe | Bootstrap::Connect => {
                ssh::remote_login_bootstrap_command(shell, home, build, start)
            }
            Bootstrap::Admin(mode) => ssh::remote_login_admin_command(shell, home, build, mode),
        };
        command.map_err(|error| {
            if error == ssh::SshArgumentError::Home {
                anyhow::Error::new(ErrorBody::invalid_argument(error.to_string()))
            } else {
                error.into()
            }
        })
    };
    // Validate the home and release before asking SSH to log in.
    let unix_command = command(RemoteLoginShell::Unix)?;
    let mut session = SshSession::spawn(words, interactive, caller)
        .map_err(|error| ssh_failure(destination, ssh_args, &format!("{error:#}")))?;
    let probe_login = |input: &mut ChildStdin,
                       output: &mut BufReader<ChildStdout>|
     -> anyhow::Result<_> {
        if !send_ssh(input, ssh::remote_platform_probe(target.remote_system()))? {
            return Ok(None);
        }
        let Some(shell) = read_login_marker(output, ssh::parse_remote_platform)? else {
            return Ok(None);
        };
        let remote = match shell {
            RemoteLoginShell::Unix => unix_command,
            _ => command(shell)?,
        };
        if !send_ssh(input, remote.as_bytes())?
            || read_login_marker(output, |line| {
                (line == ssh::REMOTE_BOOTSTRAP_BEGIN).then_some(())
            })?
            .is_none()
        {
            return Ok(None);
        }
        let Some(line) = read_bootstrap_line(output)? else {
            return Ok(None);
        };
        let parse_error = |error| {
            if error == ssh::SshArgumentError::Probe {
                Problem::StartupPrints {
                    destination: display_name(destination),
                }
                .into()
            } else {
                anyhow::Error::new(error).context(format!(
                    "Invalid Facade Framework startup response from {}",
                    display_name(destination)
                ))
            }
        };
        let home = ssh::parse_remote_home(shell.system(), &line).map_err(parse_error)?;
        let Some(line) = read_bootstrap_line(output)? else {
            return Ok(None);
        };
        let probe = ssh::parse_remote_probe(std::str::from_utf8(&line)?).map_err(parse_error)?;
        let action = ssh::bootstrap_action(&probe, build, start).map_err(parse_error)?;
        Ok(Some((shell, home, action)))
    };
    let prelude = std::thread::scope(|scope| {
        let (report, result) = mpsc::sync_channel(1);
        let input = &mut session.input;
        let output = &mut session.output;
        scope.spawn(move || {
            let _ = report.send(probe_login(input, output));
        });
        let left = session.until.map_or(SSH_LOGIN_PROBE_TIMEOUT, |until| {
            SSH_LOGIN_PROBE_TIMEOUT.min(until.saturating_duration_since(Instant::now()))
        });
        match result.recv_timeout(left) {
            Ok(result) => result,
            Err(error) => {
                // End this SSH process before joining the blocked probe reader.
                let _ = session.child.kill();
                match error {
                    mpsc::RecvTimeoutError::Timeout => anyhow::bail!(
                        "The SSH login check for {} did not finish within {} seconds",
                        display_name(destination),
                        SSH_LOGIN_PROBE_TIMEOUT.as_secs()
                    ),
                    mpsc::RecvTimeoutError::Disconnected => Err(error.into()),
                }
            }
        }
    });
    let (shell, home, action) = match prelude {
        Ok(Some(setup)) => setup,
        Ok(None) => {
            let (status, stderr) = session.finish(false)?;
            return Err(stderr.login_error(status, target, destination));
        }
        Err(error) => {
            session.finish(true)?;
            return Err(error);
        }
    };
    let directive = match action {
        BootstrapAction::Serve => ssh::BOOTSTRAP_SERVE,
        BootstrapAction::Install => ssh::BOOTSTRAP_INSTALL,
        BootstrapAction::NeedsInstall => {
            session.finish(true)?;
            let destination = display_name(destination);
            return match bootstrap {
                Bootstrap::Admin(_) => Err(HelperUnavailable(destination).into()),
                Bootstrap::Connect => Err(anyhow::anyhow!(
                    "Facade Framework is not installed on {destination}. 'facade machine connect' \
                     can only start an existing installation.\n  Tip: {}",
                    machine_command_tip(target, "add", "Please install it with")
                )),
                _ => Err(anyhow::anyhow!(
                    "The version of Facade Framework installed on {destination} cannot open this verified connection.\n  \
                     Tip: Please update Facade Framework there, then try again."
                )),
            };
        }
        BootstrapAction::UpgradeLocal => {
            session.finish(true)?;
            let destination = display_name(destination);
            anyhow::bail!(
                "Facade Framework on {destination} is newer than local version {build}.\n  \
                 Tip: Please update Facade Framework on this machine, then try again."
            );
        }
    };
    match session.talk(|input, _| send_ssh(input, directive)) {
        Ok(true) => {}
        Ok(false) => {
            let (status, stderr) = session.finish(false)?;
            return Err(ssh_failure(destination, ssh_args, &stderr.reason(status)));
        }
        Err(error) => {
            session.finish(true)?;
            return Err(ssh_failure(destination, ssh_args, &error.to_string()));
        }
    }
    let reason = match session.talk(|_, output| read_bootstrap_line(output)) {
        Ok(Some(line)) if line.as_slice() == ssh::BOOTSTRAP_READY.as_bytes() => return Ok(session),
        Ok(Some(line)) if line.as_slice() == ssh::BOOTSTRAP_UNSUPPORTED.as_bytes() => {
            session.finish(false)?;
            return Err(HelperUnavailable(display_name(destination)).into());
        }
        Ok(Some(_)) => {
            session.finish(true)?;
            "The remote Facade Framework startup did not report that it was ready.".into()
        }
        Ok(None) => {
            let (status, stderr) = session.finish(false)?;
            if status.code() == Some(255) {
                return Err(ssh_failure(destination, ssh_args, &stderr.reason(status)));
            }
            match stderr.installer_http_status {
                Some(code) => format!("The installer download returned HTTP {code}."),
                None => stderr.reason(status),
            }
        }
        Err(error) => {
            session.finish(true)?;
            format!("{error:#}")
        }
    };
    let destination = display_name(destination);
    if action == BootstrapAction::Install {
        let command = ssh::remote_install_command(shell.system(), build, &home)?;
        Err(anyhow::anyhow!(
            "Could not install Facade Framework {build} on {destination}.\n{reason}\n  \
             Tip: To install Facade Framework {build} manually on {destination}, please run:\n{command}\n\
             For offline installation, use the matching release archive and SHA256SUMS with the installer's package option."
        ))
    } else {
        Err(anyhow::anyhow!(
            "Could not start Facade Framework on {destination}: {reason}"
        ))
    }
}

fn send_ssh(input: &mut ChildStdin, bytes: &[u8]) -> io::Result<bool> {
    match input.write_all(bytes).and_then(|()| input.flush()) {
        Ok(()) => Ok(true),
        Err(error) if transient_transport(&error) => Ok(false),
        Err(error) => Err(error),
    }
}

fn read_login_marker<T>(
    source: &mut impl BufRead,
    recognize: impl Fn(&[u8]) -> Option<T>,
) -> anyhow::Result<Option<T>> {
    while let Some(line) = read_bootstrap_line(source)? {
        if let Some(marker) = recognize(&line) {
            return Ok(Some(marker));
        }
    }
    Ok(None)
}

pub(super) fn read_bootstrap_line(source: &mut impl BufRead) -> anyhow::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let bytes = source
        .take(MAX_LINE_BYTES as u64 + 1)
        .read_until(b'\n', &mut line)?;
    if bytes == 0 {
        return Ok(None);
    }
    anyhow::ensure!(
        bytes <= MAX_LINE_BYTES && line.ends_with(b"\n"),
        "expected a complete remote Facade bootstrap line"
    );
    line.pop();
    if line.ends_with(b"\r") {
        line.pop();
    }
    Ok(Some(line))
}

pub(super) fn check_interrupted(status: ExitStatus) -> anyhow::Result<()> {
    // Unix delivers SIGINT to the foreground process group and terminates this process directly.
    // An ordinary SSH exit (including 130 or 255) only describes the connection.
    anyhow::ensure!(
        status.code() != Some(CONSOLE_INTERRUPTED),
        ConsoleInterrupted
    );
    Ok(())
}

pub(super) fn ssh_destination(target: &SshTarget) -> anyhow::Result<&str> {
    ssh::parse_ssh_destination(&target.ssh_args)
        .map_err(|error| ErrorBody::invalid_argument(error.to_string()).into())
}

impl SshTarget {
    pub(super) fn identify_login(&mut self) {
        if self.home.is_none() && self.login_system.is_none() {
            self.login_system = ssh::probe_login_system(&self.ssh_args);
        }
    }

    pub(super) fn remote_system(&self) -> RemoteSystem {
        self.home
            .as_deref()
            .map(ssh::system_for_home)
            .or(self.login_system)
            .unwrap_or(RemoteSystem::Unix)
    }

    pub(super) fn explain_unidentified_login(&self, error: anyhow::Error) -> anyhow::Error {
        if self.home.is_none() && self.login_system.is_none() {
            error.context("OpenSSH could not identify the remote server before starting the login")
        } else {
            error
        }
    }
}

pub(super) fn protected_login(target: &SshTarget, mode: SshMode) -> anyhow::Result<Vec<OsString>> {
    ssh::admin_login_args(&target.ssh_args, mode, target.remote_system())
        .map_err(|error| ErrorBody::invalid_argument(error.to_string()).into())
}

pub(super) fn batch_serve(target: &SshTarget) -> anyhow::Result<SshSession> {
    batch_session(target, Bootstrap::Serve)
}

fn batch_session(target: &SshTarget, bootstrap: Bootstrap) -> anyhow::Result<SshSession> {
    bootstrap_ssh(
        target,
        &protected_login(target, SshMode::Saved)?,
        bootstrap,
        false,
        Caller::Shell,
    )
}

pub(super) fn proved_serve(
    target: &SshTarget,
    home: &std::path::Path,
    identity: &ssh::DedicatedIdentity,
) -> anyhow::Result<SshSession> {
    let proof = ssh::SshKeyProof::new(home, identity)?;
    let session = bootstrap_ssh(
        target,
        &proof.login_args(&target.ssh_args, target.remote_system())?,
        Bootstrap::InstalledServe,
        false,
        Caller::Shell,
    )?;
    if let Err(error) = proof.verify() {
        session.finish(true)?;
        return Err(error);
    }
    Ok(session)
}

pub(super) fn ssh_failure(destination: &str, ssh_args: &[String], why: &str) -> anyhow::Error {
    let why = why
        .strip_prefix(destination)
        .and_then(|rest| rest.strip_prefix(": "))
        .unwrap_or(why);
    let words: Vec<_> = std::iter::once("ssh".to_owned())
        .chain(ssh::own_login_args(ssh_args).iter().cloned())
        .collect();
    let tip = match repair_command(&words) {
        Ok(command) => format!("Run '{command}' to check SSH access, then try again."),
        Err(words) => format!(
            "Check SSH access by running 'ssh' with these arguments, listed one per line:\n  {}",
            words[1..].join("\n  ")
        ),
    };
    anyhow::anyhow!(
        "Could not connect to {} over SSH: {why}\n  Tip: {tip}",
        display_name(destination)
    )
}

pub(super) fn reconnect_tip(target: &SshTarget) -> String {
    machine_command_tip(target, "connect", "Run")
}

/// `lead` and the `facade machine <subcommand>` command for `target`, with its home and the
/// person's own SSH arguments, or those arguments one per line where they cannot be quoted.
pub(super) fn machine_command_tip(target: &SshTarget, subcommand: &str, lead: &str) -> String {
    let prefix = ["facade", "machine", subcommand];
    let mut words = prefix.map(str::to_owned).to_vec();
    if let Some(home) = &target.home {
        words.extend(["--home".into(), home.clone()]);
    }
    words.extend(ssh::own_login_args(&target.ssh_args).iter().cloned());
    match repair_command(&words) {
        Ok(command) => format!("{lead} '{command}'."),
        Err(words) => format!(
            "{lead} 'facade machine {subcommand}' with these arguments, listed one per line:\n  {}",
            words[prefix.len()..].join("\n  ")
        ),
    }
}

#[derive(Default)]
pub(super) struct SshDiagnostics {
    last: String,
    installer_http_status: Option<u16>,
    unknown_host: bool,
    changed_host: bool,
    authentication_denied: bool,
}

impl SshDiagnostics {
    fn note(&mut self, line: &[u8]) {
        let line = String::from_utf8_lossy(line);
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        self.unknown_host |= line.starts_with("No ")
            && line.contains(" host key is known for ")
            && line.contains("you have requested strict checking");
        self.changed_host |= line.contains("HOST IDENTIFICATION HAS CHANGED")
            || line.contains("HOST KEY HAS CHANGED");
        self.authentication_denied |= line.contains("Permission denied (");
        // curl and Windows PowerShell report the downloader's status in these forms. PowerShell
        // follows it with the call site and other details.
        let http_status = line
            .strip_prefix("curl: (22) The requested URL returned error: ")
            .or_else(|| {
                line.strip_prefix("Invoke-WebRequest : The remote server returned an error: (")
            })
            .and_then(|text| text.get(..3))
            .and_then(|code| code.parse().ok());
        if http_status.is_some() {
            self.installer_http_status = http_status;
        }
        self.last = single_line(line);
    }

    pub(super) fn reason(self, status: ExitStatus) -> String {
        if !self.last.is_empty() {
            self.last
        } else if status.success() {
            "SSH closed before Facade Framework connected.".into()
        } else {
            errors::ssh_exit(status.code())
        }
    }

    fn login_error(
        self,
        status: ExitStatus,
        target: &SshTarget,
        destination: &str,
    ) -> anyhow::Error {
        let challenge = if status.code() != Some(255) || self.changed_host {
            None
        } else if self.unknown_host {
            Some(LoginChallenge::UnknownHost)
        } else if self.authentication_denied {
            Some(LoginChallenge::Credentials)
        } else {
            None
        };
        let error = ssh_failure(destination, &target.ssh_args, &self.reason(status));
        if let Some(challenge) = challenge {
            return error.context(challenge);
        }
        error
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LoginChallenge {
    UnknownHost,
    Credentials,
}

impl std::fmt::Display for LoginChallenge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::UnknownHost => "SSH requires confirmation of the host key",
            Self::Credentials => "SSH requires interactive login",
        })
    }
}

#[derive(Debug)]
pub(super) struct HelperUnavailable(String);

impl std::fmt::Display for HelperUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} does not support SSH administration.\n  Tip: Please update Facade Framework on {}, then try again.",
            self.0, self.0
        )
    }
}

impl std::error::Error for HelperUnavailable {}

/// Copies SSH's stderr as it arrives, including prompts without a newline, and keeps the last
/// diagnostic for the stage that failed.
fn read_ssh_stderr(
    stderr: Option<std::process::ChildStderr>,
    interactive: bool,
) -> std::thread::JoinHandle<SshDiagnostics> {
    std::thread::spawn(move || {
        let mut diagnostic = SshDiagnostics::default();
        let Some(mut stderr) = stderr else {
            return diagnostic;
        };
        let mut line = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            let read = match stderr.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            let bytes = &buffer[..read];
            // A saved link may still be running after its foreground command closes the pipe.
            if interactive {
                let _ = io::stderr().write_all(bytes);
            }
            for part in bytes.split_inclusive(|&byte| byte == b'\n') {
                line.extend_from_slice(part);
                if part.ends_with(b"\n") {
                    diagnostic.note(&line);
                    line.clear();
                }
            }
        }
        diagnostic.note(&line);
        diagnostic
    })
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::io::BufReader;

    #[cfg(unix)]
    #[test]
    fn sec_36_a_daemon_s_ssh_that_stalls_is_killed_at_its_end() {
        use std::io::BufRead;
        use std::time::{Duration, Instant};

        let stalled = || {
            let mut command = std::process::Command::new("sleep");
            command.arg("60").stderr(std::process::Stdio::piped());
            let (mut child, input, output) = facade_base::ssh::spawn_ssh(command).unwrap();
            super::SshSession {
                stderr: super::read_ssh_stderr(child.stderr.take(), false),
                child,
                input,
                output: BufReader::new(output),
                until: Some(Instant::now() + Duration::from_millis(200)),
            }
        };
        let started = Instant::now();
        let mut session = stalled();
        let read = session.talk(|_, output| output.read_line(&mut String::new()).unwrap());
        assert_eq!(read, 0, "the reply that never comes ends as SSH closing");
        session.finish(false).unwrap();
        let (status, _) = stalled().finish(false).unwrap();
        assert!(
            !status.success(),
            "SSH that outlives its pipes is killed too"
        );
        assert!(started.elapsed() < Duration::from_secs(30));
    }
}
