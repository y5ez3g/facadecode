//! Shared arguments for a foreground or saved machine connection.

mod authorization;
mod files;
mod keys;
mod login_probe;
#[cfg(unix)]
#[path = "unix.rs"]
mod os;
#[cfg(windows)]
#[path = "windows.rs"]
mod os;

use std::cmp::Ordering;
use std::ffi::OsString;
use std::fmt::{self, Write as _};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use tokio::process as async_process;

use super::install::installer;

pub use authorization::{
    AuthorizationChange, AuthorizationFile, AuthorizationRequiresAdministrator, KEY_EDIT_UNCHANGED,
    KeyEdit, authorization_file,
};
pub use keys::{
    DedicatedIdentity, HostTrust, HostTrustCleanupUnconfirmed, SshKeyProof, dedicated_identity,
    host_public_keys, trust_host_keys,
};
pub use login_probe::probe_login_system;
pub use os::ssh_account_name;

/// The source IP reported by the authenticated OpenSSH server for this login.
pub fn ssh_connection_source() -> Option<std::net::IpAddr> {
    use std::net::IpAddr;

    let value = std::env::var("SSH_CONNECTION").ok()?;
    let mut words = value.split(' ');
    let source = words.next()?.parse::<IpAddr>().ok()?;
    connection_port(words.next()?)?;
    words.next()?.parse::<IpAddr>().ok()?;
    connection_port(words.next()?)?;
    words.next().is_none().then_some(source)
}

fn connection_port(port: &str) -> Option<u16> {
    if !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    port.parse().ok().filter(|&port| port != 0)
}

/// The purpose of an SSH connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SshMode {
    /// Authorize a saved connection in the person's terminal.
    Add,
    /// Run a saved connection with no interaction.
    Saved,
    /// Keep this connection only while the person's foreground command runs.
    Connect,
}

/// An error in the SSH arguments or the remote machine's reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SshArgumentError {
    /// The destination is missing or invalid.
    Destination,
    /// An option is not allowed or lacks a required value.
    Option,
    /// The arguments include a remote command.
    RemoteCommand,
    /// The path of the remote Facade home is invalid.
    Home,
    /// The local or remote build ID is invalid.
    Version,
    /// The remote machine did not report its Facade home or build in the expected format.
    Probe,
}

impl fmt::Display for SshArgumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Destination => {
                "exactly one SSH destination is required, such as a host name or user@host"
            }
            Self::Option => {
                "SSH options must include their required values and keep standard input open without requesting a terminal"
            }
            Self::RemoteCommand => "a remote command cannot be included in the SSH arguments",
            Self::Home => "the remote data folder path must be absolute and use UTF-8 encoding",
            Self::Version => "expected a stable Facade Framework build ID",
            Self::Probe => "expected a home and build report from the remote Facade Framework probe",
        })
    }
}

impl std::error::Error for SshArgumentError {}

/// Native Windows OpenSSH does not support ControlMaster.
const fn ssh_supports_control_master() -> bool {
    cfg!(not(windows))
}

/// Returns the path to this Facade home's SSH control folder.
#[cfg(unix)]
fn control_path(home: &Path) -> anyhow::Result<PathBuf> {
    Ok(super::paths::socket_dir()?.join(format!("ssh-{}", super::paths::home_key(home))))
}

/// Creates the private SSH control folder if necessary and checks its ownership and permissions
/// (NET-58). The system may clear `/tmp`, and OpenSSH needs the folder for its control socket.
/// Returns `None` on platforms without connection sharing.
pub fn ssh_control_dir(home: &Path) -> anyhow::Result<Option<PathBuf>> {
    #[cfg(unix)]
    {
        use std::fs::{DirBuilder, symlink_metadata};
        use std::io::ErrorKind;
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};

        let directory = control_path(home)?;
        if let Err(error) = DirBuilder::new().mode(0o700).create(&directory)
            && error.kind() != ErrorKind::AlreadyExists
        {
            return Err(error.into());
        }
        let metadata = symlink_metadata(&directory)?;
        // SAFETY: getuid has no preconditions.
        let uid = unsafe { libc::getuid() };
        anyhow::ensure!(
            metadata.is_dir() && metadata.uid() == uid && metadata.mode() & 0o077 == 0,
            "the SSH control directory {} must be private to this user",
            directory.display()
        );
        Ok(Some(directory))
    }
    #[cfg(windows)]
    {
        let _ = home;
        Ok(None)
    }
}

/// Removes the control folder only if it is empty (NET-58). The user's `ControlPersist` setting can
/// keep a connection open after the daemon exits. OpenSSH needs the socket to reuse or close that
/// connection.
pub fn remove_ssh_control_dir(home: &Path) {
    #[cfg(unix)]
    if let Ok(directory) = control_path(home) {
        let _ = std::fs::remove_dir(directory);
    }
    #[cfg(windows)]
    let _ = home;
}

fn valid_destination(destination: &str) -> bool {
    !destination.is_empty()
        && !destination.starts_with('-')
        && !destination
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
}

fn connection_args(mode: SshMode, control_dir: Option<&Path>) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "-T",
        "-o",
        "ServerAliveInterval=10",
        "-o",
        "ServerAliveCountMax=3",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    if mode == SshMode::Saved {
        args.extend(["-o", "BatchMode=yes"].map(OsString::from));
    }
    if ssh_supports_control_master() {
        if mode == SshMode::Connect {
            args.extend(["-o", "ControlMaster=no", "-o", "ControlPath=none"].map(OsString::from));
        } else if let Some(control_dir) = control_dir {
            let mut path = OsString::from("ControlPath=");
            path.push(control_dir.join("%C"));
            args.extend([
                OsString::from("-o"),
                OsString::from("ControlMaster=auto"),
                OsString::from("-o"),
                path,
            ]);
        }
    }
    args
}

const SSH_OPTIONS_WITH_VALUE: &[u8] = b"BDEFIJLPRSbceilmopw";

/// Finds the destination in one OpenSSH login invocation. OpenSSH accepts options on either
/// side of the destination until it sees a remote command or an explicit end of options.
pub fn parse_ssh_destination(args: &[String]) -> Result<&str, SshArgumentError> {
    let mut args = args.iter().map(String::as_str);
    let mut destination = None;
    let mut options = true;
    while let Some(word) = args.next() {
        if options && word == "--" {
            options = false;
        } else if let Some(flags) = word.strip_prefix('-').filter(|s| options && !s.is_empty()) {
            for (at, flag) in flags.bytes().enumerate() {
                // OpenSSH's options that take a value. The rest of a cluster can be the value.
                if SSH_OPTIONS_WITH_VALUE.contains(&flag) {
                    let attached = &flags[at + 1..];
                    let value = if attached.is_empty() {
                        args.next().ok_or(SshArgumentError::Option)?
                    } else {
                        attached
                    };
                    if flag == b'o' {
                        check_login_option(value)?;
                    }
                    break;
                }
                // Leave terminal input and output available for the machine protocol.
                if !b"246AaCKkMgqTvXxYy".contains(&flag) {
                    return Err(SshArgumentError::Option);
                }
            }
        } else if destination.is_some() {
            return Err(SshArgumentError::RemoteCommand);
        } else if valid_destination(word) {
            destination = Some(word);
        } else {
            return Err(SshArgumentError::Destination);
        }
    }
    destination.ok_or(SshArgumentError::Destination)
}

fn check_login_option(option: &str) -> Result<(), SshArgumentError> {
    let option = option.trim_start();
    let boundary = option
        .find(|c: char| c.is_ascii_whitespace() || c == '=')
        .ok_or(SshArgumentError::Option)?;
    let (key, rest) = option.split_at(boundary);
    let rest = rest.trim_start();
    let value = rest.strip_prefix('=').unwrap_or(rest).trim();
    // Shell quoting is gone by now. Leave quotes inside an option's value for OpenSSH.
    if key.is_empty() || key.contains('"') || value.is_empty() {
        return Err(SshArgumentError::Option);
    }
    let allowed = match key.to_ascii_lowercase().as_str() {
        "remotecommand" => {
            return if value.eq_ignore_ascii_case("none") {
                Ok(())
            } else {
                Err(SshArgumentError::RemoteCommand)
            };
        }
        "localcommand" => {
            return value
                .eq_ignore_ascii_case("none")
                .then_some(())
                .ok_or(SshArgumentError::Option);
        }
        "sessiontype" => "default",
        "stdinnull" | "forkafterauthentication" | "requesttty" | "permitlocalcommand" => "no",
        _ => return Ok(()),
    };
    if !value
        .trim_matches(['"', '\''])
        .eq_ignore_ascii_case(allowed)
    {
        return Err(SshArgumentError::Option);
    }
    Ok(())
}

// Fish buffers a shell request through EOF. An exec request on Unix can load the
// login profile and select a reader before the client sends the platform probe.
// C shells require -l by itself and already read the login stream incrementally.
// The local ssh runs under LC_ALL=C so its diagnostics stay readable, and a client and server that
// send and accept LC_* carry that to the remote end. The login drops that one value, so the remote
// daemon and its agents get the account's own locale. An LC_ALL the server's environment set
// replaces the sent one and stays, as does one the login profile sets.
#[doc(hidden)]
pub const REMOTE_UNIX_LOGIN_COMMAND: &str = concat!(
    "exec /bin/sh -c '",
    r#"if [ "${LC_ALL-}" = C ]; then unset LC_ALL; fi; "#,
    r#"shell=${SHELL##*/}; if [ "$shell" = csh ]; then exec "$SHELL" -l; "#,
    r#"elif [ "$shell" = tcsh ]; then exec "$SHELL" -l; fi; exec "$SHELL" -l -c "exec /bin/sh"'"#,
);

/// The line printed before `csh` or `tcsh` starts as the login shell. The client must then send the
/// bootstrap through standard input.
pub const REMOTE_CSH_LOGIN: &[u8] = b"facade-csh-login";

// NET-53: run the bootstrap as part of the exec request so login startup can overlap OpenSSH's
// delivery of stdin. C shells need -l on its own, so drain the ID and both frames before login.
#[doc(hidden)]
pub const REMOTE_COLD_UNIX_LOGIN_COMMAND: &str = concat!(
    "exec /bin/sh -c '",
    r#"if [ "${LC_ALL-}" = C ]; then unset LC_ALL; fi; "#,
    r#"case "${SHELL##*/}" in csh|tcsh) "#,
    r#"IFS= read -r ignored && IFS= read -r ignored && IFS= read -r ignored || exit 1; "#,
    r#"printf "\n%s\n" facade-csh-login; exec "$SHELL" -l ;; esac; "#,
    r#"command=$(printf "%b" "$1") || exit 1; exec "$SHELL" -l -c "$command"' facade-bootstrap "#,
);

const MAX_COLD_UNIX_COMMAND_BYTES: usize = 8 * 1024;

/// Opens the native Windows shell or the Unix command reader for the authenticated probe.
pub fn ssh_login_args(
    args: &[String],
    mode: SshMode,
    control_dir: Option<&Path>,
    system: RemoteSystem,
) -> Result<Vec<OsString>, SshArgumentError> {
    let mut words = ssh_args(args, mode, control_dir, None)?;
    if system == RemoteSystem::Unix {
        words.push(OsString::from(REMOTE_UNIX_LOGIN_COMMAND));
    }
    Ok(words)
}

/// Builds the SSH arguments for running `command` on a remote Unix machine over a saved connection.
pub fn ssh_cold_unix_login_args(
    args: &[String],
    control_dir: Option<&Path>,
    command: &str,
) -> Result<Vec<OsString>, SshArgumentError> {
    let mut words = ssh_args(args, SshMode::Saved, control_dir, None)?;
    words.push(OsString::from(command));
    Ok(words)
}

fn ssh_args(
    args: &[String],
    mode: SshMode,
    control_dir: Option<&Path>,
    remote_command: Option<&str>,
) -> Result<Vec<OsString>, SshArgumentError> {
    parse_ssh_destination(args)?;
    let control_dir = control_dir.filter(|_| !args.iter().any(|arg| arg == "ControlPath=none"));
    let mut words = connection_args(mode, control_dir);
    if remote_command.is_none() {
        words.extend(["-o", "RemoteCommand=none"].map(OsString::from));
    }
    words.extend(args.iter().map(OsString::from));
    words.extend(remote_command.map(OsString::from));
    Ok(words)
}

/// Opens a fresh administration login. Interactive enrollment uses native host checking.
pub fn admin_login_args(
    args: &[String],
    mode: SshMode,
    system: RemoteSystem,
) -> Result<Vec<OsString>, SshArgumentError> {
    let mut verified = private_login_options(mode != SshMode::Add);
    verified.extend(protected_login_options(args, "AMS")?);
    ssh_login_args(&verified, mode, None, system)
}

/// Builds a strict return login using the account's existing credentials and trust policy.
pub fn trusted_login_args(
    args: &[String],
    known_hosts: Option<&Path>,
) -> anyhow::Result<Vec<String>> {
    let mut words = BATCH_MODE.map(String::from).to_vec();
    words.extend(strict_login_args(args, known_hosts)?);
    Ok(words)
}

fn strict_login_args(args: &[String], known_hosts: Option<&Path>) -> anyhow::Result<Vec<String>> {
    let mut verified = private_login_options(true);
    if let Some(path) = known_hosts {
        keys::check_native_known_hosts(path)?;
    }
    verified.extend(protected_login_options(args, "AMS")?);
    Ok(verified)
}

fn private_login_options(strict: bool) -> Vec<String> {
    let mut args = Vec::new();
    if strict {
        args.extend(["-o", "StrictHostKeyChecking=yes"].map(String::from));
    }
    args.extend(
        [
            "-o",
            "UpdateHostKeys=no",
            "-o",
            "ForwardAgent=no",
            "-o",
            "ControlMaster=no",
            "-o",
            "ControlPath=none",
        ]
        .map(String::from),
    );
    args
}

/// The option a saved return login puts before the strict login options.
const BATCH_MODE: [&str; 2] = ["-o", "BatchMode=yes"];

/// The options saved logins put before the dedicated key's path.
const DEDICATED_KEY_OPTIONS: [&str; 15] = [
    "-o",
    "BatchMode=yes",
    "-o",
    "IdentitiesOnly=yes",
    "-o",
    "IdentityAgent=none",
    "-o",
    "PubkeyAuthentication=yes",
    "-o",
    "PreferredAuthentications=publickey",
    "-o",
    "PasswordAuthentication=no",
    "-o",
    "KbdInteractiveAuthentication=no",
    "-i",
];

/// Prepares the persisted login arguments used after dedicated-key enrollment.
pub fn dedicated_login_args(
    args: &[String],
    key_path: &Path,
    known_hosts: Option<&Path>,
) -> anyhow::Result<Vec<String>> {
    let args = protected_login_options(args, "iIEy")?;
    let mut words = DEDICATED_KEY_OPTIONS.map(String::from).to_vec();
    words.push(ssh_literal_path(key_path)?);
    words.extend(strict_login_args(&args, known_hosts)?);
    Ok(words)
}

/// Whether saved login arguments log in with Facade Framework's own key alone, as
/// [`dedicated_login_args`] saves them: a refused login then means the other machine no longer
/// accepts that key, or that the key file is gone here.
pub fn uses_dedicated_key(saved: &[String]) -> bool {
    saved.len() > DEDICATED_KEY_OPTIONS.len()
        && saved
            .iter()
            .zip(DEDICATED_KEY_OPTIONS)
            .all(|(word, option)| word == option)
}

/// The person's own arguments in login arguments that [`dedicated_login_args`] or
/// [`trusted_login_args`] saved, without the options and key Facade put before them, for a command
/// that can ask for a password again. Arguments saved any other way come back unchanged.
pub fn own_login_args(saved: &[String]) -> &[String] {
    let private = private_login_options(true);
    let after = |prefix: &[&str], key: usize| {
        let start = prefix.len() + key;
        let end = start + private.len();
        (saved.len() > end
            && saved[..prefix.len()].iter().eq(prefix.iter())
            && saved[start..end] == private[..])
            .then(|| &saved[end..])
    };
    after(&DEDICATED_KEY_OPTIONS, 1)
        .or_else(|| after(&BATCH_MODE, 0))
        .unwrap_or(saved)
}

fn ssh_literal_path(path: &Path) -> anyhow::Result<String> {
    path.to_str()
        .filter(|text| {
            path.is_absolute() && !text.chars().any(char::is_control) && !text.contains("$\x7b")
        })
        .map(|text| text.replace('%', "%%"))
        .ok_or_else(|| anyhow::anyhow!("cannot pass SSH path {} as a literal", path.display()))
}

fn protected_login_options(
    args: &[String],
    omit_flags: &str,
) -> Result<Vec<String>, SshArgumentError> {
    parse_ssh_destination(args)?;
    let mut words = Vec::new();
    let mut remaining = args.iter();
    while let Some(word) = remaining.next() {
        if word == "--" {
            words.push(word.clone());
            words.extend(remaining.cloned());
            break;
        }
        let Some(flags) = word.strip_prefix('-').filter(|flags| !flags.is_empty()) else {
            words.push(word.clone());
            continue;
        };
        let mut kept = String::from("-");
        let mut value = None;
        for (at, flag) in flags.bytes().enumerate() {
            let keep = !omit_flags.contains(char::from(flag));
            if keep {
                kept.push(char::from(flag));
            }
            if SSH_OPTIONS_WITH_VALUE.contains(&flag) {
                let attached = &flags[at + 1..];
                if attached.is_empty() {
                    value = remaining.next().filter(|_| keep);
                } else if keep {
                    kept.push_str(attached);
                }
                break;
            }
        }
        if kept.len() > 1 {
            words.push(kept);
        }
        words.extend(value.cloned());
    }
    Ok(words)
}

/// The remote machine's operating system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteSystem {
    /// macOS or Linux.
    Unix,
    /// Windows.
    Windows,
}

/// The remote home is written in the syntax of the server's platform.
pub fn system_for_home(home: &str) -> RemoteSystem {
    if is_windows_absolute_path(home.as_bytes()) {
        RemoteSystem::Windows
    } else {
        RemoteSystem::Unix
    }
}

/// The account's login shell on the remote machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteLoginShell {
    /// A shell on macOS or Linux.
    Unix,
    /// Command Prompt on Windows.
    Cmd,
    /// PowerShell on Windows.
    PowerShell,
}

impl RemoteLoginShell {
    /// Returns the operating system on which the shell runs.
    pub fn system(self) -> RemoteSystem {
        match self {
            Self::Unix => RemoteSystem::Unix,
            Self::Cmd | Self::PowerShell => RemoteSystem::Windows,
        }
    }
}

const REMOTE_PLATFORM_PROBE: &[u8] = b"echo \"facade-platform-%OS%-$PSHOME\"\n";

/// Probes the authenticated stream. On Unix, switch from the login shell to a
/// POSIX reader before sending the multiline bootstrap.
pub const fn remote_platform_probe(system: RemoteSystem) -> &'static [u8] {
    match system {
        RemoteSystem::Unix => b"exec /bin/sh -c 'echo facade-platform-%OS%-; exec /bin/sh'\n",
        RemoteSystem::Windows => REMOTE_PLATFORM_PROBE,
    }
}

const LOGIN_BEGIN: &str = "facade-bootstrap-begin";
/// The line that marks the start of bootstrap output. Any earlier output comes from the login.
pub const REMOTE_BOOTSTRAP_BEGIN: &[u8] = LOGIN_BEGIN.as_bytes();

/// Recognizes one complete probe response. Login banners can contain arbitrary bytes.
pub fn parse_remote_platform(line: &[u8]) -> Option<RemoteLoginShell> {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if let Some(prefix) = line.strip_suffix(b"\"facade-platform-Windows_NT-$PSHOME\"") {
        // CMD may put its directory prompt on the same line. An echoed command has
        // its command text between the prompt and the quoted argument.
        let prompt = prefix.trim_ascii_end().strip_suffix(b">");
        if prefix.is_empty() || prompt.is_some_and(is_windows_absolute_path) {
            return Some(RemoteLoginShell::Cmd);
        }
    }
    let pshome = line.strip_prefix(b"facade-platform-%OS%-")?;
    if pshome.is_empty() {
        return Some(RemoteLoginShell::Unix);
    }
    is_windows_absolute_path(pshome).then_some(RemoteLoginShell::PowerShell)
}

/// Whether `home` is an absolute path on a Unix or a Windows machine. The other machine's shell
/// expands nothing in it, such as `~`.
pub fn is_absolute_remote_home(home: &str) -> bool {
    home.starts_with('/') || is_windows_absolute_path(home.as_bytes())
}

fn is_windows_absolute_path(path: &[u8]) -> bool {
    if path.contains(&b'>') || path.iter().any(u8::is_ascii_control) {
        return false;
    }
    match path {
        [drive, b':', b'\\' | b'/', ..] => drive.is_ascii_alphabetic(),
        [b'\\', b'\\', unc @ ..] => {
            let mut components = unc.splitn(3, |&byte| byte == b'\\');
            components.next().is_some_and(|host| !host.is_empty())
                && components.next().is_some_and(|share| !share.is_empty())
        }
        _ => false,
    }
}

const UNIX_HOME: &str = r#"if [ -n "$1" ]; then
    FACADE_HOME=$1
elif [ -z "${FACADE_HOME:-}" ]; then
    user_home=${HOME:-${USERPROFILE:-}}
    FACADE_HOME=${user_home:+$user_home/.facade}
fi
case "$FACADE_HOME" in
    /*) export FACADE_HOME ;;
    *) printf '%s\n' 'The remote Facade home must be an absolute path.' >&2; exit 1 ;;
esac
"#;

fn windows_home_script(remote_home: Option<&str>) -> String {
    let select = match remote_home {
        Some(home) => {
            let bytes = STANDARD.encode(home);
            format!("$env:FACADE_HOME = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{bytes}')); ")
        }
        None => "if (!$env:FACADE_HOME) { \
                     $userHome = $env:HOME; if (!$userHome) { $userHome = $env:USERPROFILE }; \
                     if ($userHome) { $env:FACADE_HOME = [IO.Path]::Combine($userHome, '.facade') } \
                 }; "
            .to_owned(),
    };
    format!(
        r"$ErrorActionPreference = 'Stop'; {select}if ($env:FACADE_HOME -notmatch '\A(?:[a-z]:[\/\\]|\\\\[^\\]+\\[^\\]+)') {{ throw 'The remote Facade home must be an absolute path.' }}; "
    )
}

const UNIX_PROGRAM: &str = r#"program="$FACADE_HOME/framework/bin/facade""#;
const WINDOWS_PROGRAM: &str = r"$program = Join-Path $env:FACADE_HOME 'framework\bin\facade.exe'";

fn unix_probe_script(installed: &str, missing: &str) -> String {
    format!(
        r#"for dir in "$FACADE_HOME" "$FACADE_HOME/framework" "$FACADE_HOME/framework/bin"; do
            if [ -d "$dir" ] && [ -x "$dir" ]; then continue; fi
            if [ ! -e "$dir" ] && [ ! -L "$dir" ]; then break; fi
            printf 'Cannot access Facade Framework installation directory: %s\n' "$dir" >&2
            exit 1
        done
        if [ -e "$program" ] || [ -L "$program" ]; then
            {installed}
        else
            {missing}
        fi"#
    )
}

fn windows_probe_script(installed: &str, missing: &str) -> String {
    format!(
        "try {{ $item = Get-Item -LiteralPath $program -Force }} \
         catch [System.Management.Automation.ItemNotFoundException] {{ $item = $null }}; \
         if ($null -ne $item) {{ {installed} }} else {{ {missing} }}"
    )
}

fn serve_arguments(wake: bool) -> &'static str {
    if wake {
        "machine serve"
    } else {
        "machine serve --no-start"
    }
}

/// Runs the installer pinned to this exact build in the resolved remote home.
pub fn remote_install_command(
    system: RemoteSystem,
    build: &str,
    home: &str,
) -> Result<String, SshArgumentError> {
    let version = release_version(build)?;
    check_absolute_home(system, home)?;
    Ok(match system {
        RemoteSystem::Unix => unix_pinned_command(
            &format!("{UNIX_HOME}{}", unix_install_script()),
            Some(home),
            version,
            build,
        ),
        RemoteSystem::Windows => powershell_command(&windows_install_script(
            version,
            build,
            &windows_home_script(Some(home)),
        )),
    })
}

fn release_version(build: &str) -> Result<&str, SshArgumentError> {
    if crate::build::compare(build, build).is_none() {
        return Err(SshArgumentError::Version);
    }
    Ok(crate::build::version_text(build))
}

fn unix_pinned_command(
    script: &str,
    remote_home: Option<&str>,
    version: &str,
    build: &str,
) -> String {
    let [github, website] = installer::script_urls(Some((version, build)), "sh");
    sh_command(
        script,
        &[
            remote_home.unwrap_or_default(),
            &github,
            &website,
            version,
            build,
        ],
    )
}

/// The error message the bootstrap prints if it cannot download the installer.
pub const INSTALLER_DOWNLOAD_FAILED: &str = "Could not download Facade Framework installer.";

fn unix_install_script() -> String {
    let download = installer::UNIX_DOWNLOAD;
    format!(
        r#"{download}fetch_installer "$2" "$3" || {{
    printf '%s\n' '{INSTALLER_DOWNLOAD_FAILED}' >&2
    exit "$status"
}}
sh -c "$script" -- --version "$4" --expected-build "$5" --install-root "$FACADE_HOME" --no-path >&2"#
    )
}

fn windows_install_script(version: &str, build: &str, prefix: &str) -> String {
    installer::powershell_install_with_options(
        installer::InstallerOptions {
            version: Some(version),
            expected_build: Some(build),
            no_path: true,
            use_facade_home: true,
        },
        prefix,
        &format!("throw '{INSTALLER_DOWNLOAD_FAILED}'"),
        " | ForEach-Object { [Console]::Error.WriteLine($_) }",
    )
}

/// The remote machine's report of which Facade Framework build is installed, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteProbe {
    /// Facade Framework is not installed.
    Missing,
    /// The installed build's ID.
    Installed(String),
}

/// The action to take after the remote machine reports its installation status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootstrapAction {
    /// Use the installed build.
    Serve,
    /// Install the local build, then use it.
    Install,
    /// Stop because Facade Framework is missing and this connection does not allow installation.
    NeedsInstall,
    /// Stop because the remote build is newer than the local build.
    UpgradeLocal,
}

/// The line that tells the bootstrap to use the installed build.
pub const BOOTSTRAP_SERVE: &[u8] = b"serve\n";
/// The line that tells the bootstrap to install the local build before using it.
pub const BOOTSTRAP_INSTALL: &[u8] = b"install\n";
/// The line that the bootstrap prints before it starts Facade Framework.
pub const BOOTSTRAP_READY: &str = "ready";
/// The line that the bootstrap prints if the installed build does not support administration
/// logins.
pub const BOOTSTRAP_UNSUPPORTED: &str = "unsupported";

/// The installation policy for an SSH administration login.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SshAdminMode {
    /// A login that may install Facade Framework to set up a connection.
    Enroll,
    /// A login that uses only the installed build, either to remove a connection or to set up a
    /// return connection.
    Remove,
}

#[derive(Clone, Copy)]
enum BootstrapTarget {
    Serve { wake: bool, may_install: bool },
    ColdUnix { wake: bool, may_install: bool },
    Admin(SshAdminMode),
}

/// Reads the absolute home chosen by the remote bootstrap.
pub fn parse_remote_home(system: RemoteSystem, line: &[u8]) -> Result<String, SshArgumentError> {
    let hex = line.strip_prefix(b"home ").ok_or(SshArgumentError::Probe)?;
    let hex = std::str::from_utf8(hex).map_err(|_| SshArgumentError::Home)?;
    let home = decode_home_hex(hex)?;
    check_absolute_home(system, &home)?;
    Ok(home)
}

fn check_absolute_home(system: RemoteSystem, home: &str) -> Result<(), SshArgumentError> {
    check_home(home)?;
    let absolute = match system {
        RemoteSystem::Unix => home.starts_with('/'),
        RemoteSystem::Windows => is_windows_absolute_path(home.as_bytes()),
    };
    if !absolute {
        return Err(SshArgumentError::Home);
    }
    Ok(())
}

/// Reads the build report, before the caller sends its decision.
pub fn parse_remote_probe(line: &str) -> Result<RemoteProbe, SshArgumentError> {
    match line.trim_end_matches(['\r', '\n']) {
        "missing" => Ok(RemoteProbe::Missing),
        line => {
            let version = line
                .strip_prefix("version ")
                .ok_or(SshArgumentError::Probe)?;
            if version.is_empty() || version.chars().any(char::is_whitespace) {
                return Err(SshArgumentError::Version);
            }
            Ok(RemoteProbe::Installed(version.to_owned()))
        }
    }
}

/// Chooses how to reach an installed peer. Its API hello selects compatibility.
pub fn bootstrap_action(
    probe: &RemoteProbe,
    local: &str,
    may_install: bool,
) -> Result<BootstrapAction, SshArgumentError> {
    match probe {
        RemoteProbe::Installed(remote) => match crate::build::compare(remote, local) {
            Some(Ordering::Greater) => Ok(BootstrapAction::UpgradeLocal),
            Some(Ordering::Less) if may_install => Ok(BootstrapAction::Install),
            Some(_) => Ok(BootstrapAction::Serve),
            None => Err(SshArgumentError::Version),
        },
        RemoteProbe::Missing => {
            release_version(local)?;
            Ok(if may_install {
                BootstrapAction::Install
            } else {
                BootstrapAction::NeedsInstall
            })
        }
    }
}

/// Sends the bootstrap to the selected login shell and returns serve's exit status through it.
pub fn remote_login_bootstrap_command(
    shell: RemoteLoginShell,
    remote_home: Option<&str>,
    build: &str,
    wake: bool,
    may_install: bool,
) -> Result<String, SshArgumentError> {
    let command = bootstrap_command(
        shell.system(),
        remote_home,
        build,
        BootstrapTarget::Serve { wake, may_install },
        Some(shell),
    )?;
    Ok(login_command(shell, &command))
}

/// NET-53: the exec command carries the bootstrap while stdin carries the expected ID and v1 frames.
/// Use the ordinary bootstrap if the generated command exceeds the inline byte limit.
pub fn cold_unix_bootstrap_command(
    remote_home: Option<&str>,
    build: &str,
    wake: bool,
    may_install: bool,
) -> Result<Option<String>, SshArgumentError> {
    let bootstrap = bootstrap_command(
        RemoteSystem::Unix,
        remote_home,
        build,
        BootstrapTarget::ColdUnix { wake, may_install },
        Some(RemoteLoginShell::Unix),
    )?;
    if REMOTE_COLD_UNIX_LOGIN_COMMAND.len() + bootstrap.len() + "'exec '".len()
        > MAX_COLD_UNIX_COMMAND_BYTES
    {
        return Ok(None);
    }
    // sshd hands this word to the account's shell before /bin/sh can decode it. Octal escape
    // quotes, backslashes, history expansion and non-ASCII bytes inside the single-quoted word.
    let mut command = format!("{REMOTE_COLD_UNIX_LOGIN_COMMAND}'exec ");
    for byte in bootstrap.bytes() {
        match byte {
            b'\'' | b'\\' | b'!' | b'`' | 0..=31 | 127..=255 => {
                write!(command, "\\0{byte:03o}").expect("write to String");
            }
            _ => command.push(char::from(byte)),
        }
    }
    command.push('\'');
    Ok((command.len() <= MAX_COLD_UNIX_COMMAND_BYTES).then_some(command))
}

/// Probes the selected home's administration helper on the authenticated login.
pub fn remote_login_admin_command(
    shell: RemoteLoginShell,
    remote_home: Option<&str>,
    build: &str,
    mode: SshAdminMode,
) -> Result<String, SshArgumentError> {
    let command = bootstrap_command(
        shell.system(),
        remote_home,
        build,
        BootstrapTarget::Admin(mode),
        Some(shell),
    )?;
    Ok(login_command(shell, &command))
}

fn login_command(shell: RemoteLoginShell, command: &str) -> String {
    match shell {
        RemoteLoginShell::Unix => format!("exec {command}\n"),
        RemoteLoginShell::Cmd => format!("{command} & exit\n"),
        RemoteLoginShell::PowerShell => format!("{command}; exit $LASTEXITCODE\n"),
    }
}

fn bootstrap_command(
    system: RemoteSystem,
    remote_home: Option<&str>,
    build: &str,
    target: BootstrapTarget,
    login_shell: Option<RemoteLoginShell>,
) -> Result<String, SshArgumentError> {
    let version = release_version(build)?;
    if let Some(home) = remote_home {
        check_home(home)?;
    }
    let (arguments, allow_install) = match target {
        BootstrapTarget::Serve { wake, may_install }
        | BootstrapTarget::ColdUnix {
            wake, may_install, ..
        } => (serve_arguments(wake), may_install),
        BootstrapTarget::Admin(mode) => ("machine ssh-admin", mode == SshAdminMode::Enroll),
    };
    let admin = matches!(target, BootstrapTarget::Admin(_));
    Ok(match system {
        RemoteSystem::Unix => {
            let begin = if login_shell.is_some() {
                format!("printf '\\n%s\\n' {LOGIN_BEGIN} || exit 1\n")
            } else {
                String::new()
            };
            let probe = unix_probe_script(
                r#"report=$("$program" --version </dev/null) || exit 1
                case "$report" in
                    *'
'*) printf 'Unexpected version from %s\n' "$program" >&2; exit 1 ;;
                    'facade '*) printf 'version %s\n' "${report#facade }" ;;
                    *) printf 'Unexpected version from %s\n' "$program" >&2; exit 1 ;;
                esac"#,
                "printf '%s\\n' missing",
            );
            let install = if allow_install {
                format!(
                    r#"{} || exit $?
                    report=$("$program" --version) || exit 1
                    if [ "$report" != "facade $5" ]; then
                        printf 'Expected Facade Framework %s in %s, got %s\n' "$5" "$FACADE_HOME" "$report" >&2
                        exit 1
                    fi"#,
                    unix_install_script()
                )
            } else {
                "printf '%s\\n' 'This connection does not permit Facade Framework installation.' >&2; exit 1"
                    .to_owned()
            };
            let admin_probe = if admin {
                format!(
                    r#"if ! marker=$("$program" machine ssh-admin --probe </dev/null 2>/dev/null && printf .) ||
                    [ "$marker" != 'facade-ssh-admin
.' ]; then
                    printf '%s\n' {BOOTSTRAP_UNSUPPORTED}
                    exit 1
                fi
                "#
                )
            } else {
                String::new()
            };
            let fast_serve = match target {
                BootstrapTarget::ColdUnix { .. } => format!(
                    r#"if [ "$report" = {} ]; then
                    IFS= read -r expected_machine_id || exit 1
                    printf '%s\n' {BOOTSTRAP_READY} || exit 1
                    exec "$program" {arguments} --expected-machine-id "$expected_machine_id"
                fi
                IFS= read -r ignored && IFS= read -r ignored && IFS= read -r ignored || exit 1
                "#,
                    sh_word(&format!("facade {build}")),
                ),
                _ => String::new(),
            };
            let script = format!(
                r#"{UNIX_HOME}{UNIX_PROGRAM}
                {begin}encoded_home=$(printf '%s' "$FACADE_HOME" | od -An -v -tx1 | tr -d ' \n') || exit 1
                printf 'home %s\n' "$encoded_home" || exit 1
                report=
                {probe}
                {fast_serve}IFS= read -r action || exit 1
                case "$action" in
                    serve) ;;
                    install) {install} ;;
                    *) printf '%s\n' 'Expected a Facade bootstrap decision' >&2; exit 1 ;;
                esac
                {admin_probe}printf '%s\n' {BOOTSTRAP_READY} || exit 1
                exec "$program" {arguments}"#
            );
            if allow_install {
                unix_pinned_command(&script, remote_home, version, build)
            } else {
                sh_command(&script, &[remote_home.unwrap_or_default()])
            }
        }
        RemoteSystem::Windows => {
            let read_decision = include_str!("windows-bootstrap-input.ps1");
            let begin = if login_shell.is_some() {
                format!("[Console]::WriteLine(); [Console]::WriteLine('{LOGIN_BEGIN}'); ")
            } else {
                String::new()
            };
            let probe = windows_probe_script(
                "$report = & $program --version; if ($LASTEXITCODE -ne 0) { exit 1 }; \
                 if ($report -isnot [string] -or -not $report.StartsWith('facade ')) { \
                     throw \"Unexpected version from $program\" \
                 }; [Console]::WriteLine('version ' + $report.Substring(7))",
                "[Console]::WriteLine('missing')",
            );
            let install = if allow_install {
                format!(
                    "{}\n$report = & $program --version; \
                     if ($LASTEXITCODE -ne 0 -or $report -isnot [string] -or $report -cne 'facade {build}') {{ \
                         throw \"Expected Facade Framework {build} in $env:FACADE_HOME, got $report\" \
                     }}",
                    windows_install_script(version, build, "")
                )
            } else {
                "throw 'This connection does not permit Facade Framework installation.'".to_owned()
            };
            let admin_probe = if admin {
                format!(
                    "$previous = $ErrorActionPreference; $ErrorActionPreference = 'SilentlyContinue'; \
                     $marker = & $program machine ssh-admin --probe 2>$null; \
                     $ErrorActionPreference = $previous; \
                     if ($LASTEXITCODE -ne 0 -or $marker -isnot [string] -or \
                         $marker -cne 'facade-ssh-admin') {{ \
                         [Console]::WriteLine('{BOOTSTRAP_UNSUPPORTED}'); exit 1 \
                     }}; "
                )
            } else {
                String::new()
            };
            let script = format!(
                "{}{WINDOWS_PROGRAM}; {begin}\
                 $hex = [BitConverter]::ToString([Text.Encoding]::UTF8.GetBytes($env:FACADE_HOME)); \
                 [Console]::WriteLine('home ' + $hex.Replace('-', '').ToLowerInvariant()); \
                 {probe};\n{read_decision}\n\
                 $action = [FacadeBootstrapInput]::ReadDecision(); if ($null -eq $action) {{ exit 1 }}; \
                 switch -CaseSensitive ($action) {{ \
                     'serve' {{ }} \
                     'install' {{ {install} }} \
                     default {{ throw 'Expected a Facade bootstrap decision' }} \
                 }}; \
                 {admin_probe}[Console]::WriteLine('{BOOTSTRAP_READY}'); \
                 & $program {arguments}; exit $LASTEXITCODE",
                windows_home_script(remote_home),
            );
            if login_shell == Some(RemoteLoginShell::Cmd) {
                cmd_powershell_command(&script)
            } else {
                powershell_command(&script)
            }
        }
    })
}

fn sh_command(script: &str, arguments: &[&str]) -> String {
    let mut command = format!("sh -c {}", sh_word(script));
    if !arguments.is_empty() {
        command.push_str(" facade-install");
        for argument in arguments {
            command.push(' ');
            command.push_str(&sh_word(argument));
        }
    }
    command
}

fn sh_word(value: &str) -> String {
    format!(
        "'{}'",
        value.replace('\'', "'\"'\"'").replace('\\', "'\"\\\\\"'")
    )
}

fn powershell_command(script: &str) -> String {
    // Run the UTF-8 payload in the current scope so its exit status is the process's status.
    let payload = STANDARD.encode(script);
    powershell_payload(&format!("'{payload}'"), "")
}

fn powershell_payload(payload: &str, setup: &str) -> String {
    format!(
        "powershell.exe {} -Command \
         \"{setup}. ([ScriptBlock]::Create([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String({payload}))))\"",
        installer::POWERSHELL_OPTIONS.join(" "),
    )
}

/// CMD accepts at most 8,191 characters in one line, including the login's ` & exit`.
/// Stage a bigger bootstrap in separate lines of the same login and clear its parts before use.
fn cmd_powershell_command(script: &str) -> String {
    const MAX_LINE: usize = 8_191;
    const PART_BYTES: usize = 4_000;
    let payload = STANDARD.encode(script);
    let inline = powershell_payload(&format!("'{payload}'"), "");
    if inline.len() + " & exit".len() <= MAX_LINE {
        return inline;
    }
    let mut command = String::new();
    let mut parts = Vec::new();
    let mut names = Vec::new();
    for (index, start) in (0..payload.len()).step_by(PART_BYTES).enumerate() {
        let name = format!("FACADE_SSH_BOOTSTRAP_PART_{index}");
        let part = &payload[start..(start + PART_BYTES).min(payload.len())];
        // The Base64 alphabet permits CMD's plain set with extensions off.
        command.push_str(&format!("set {name}={part}\n"));
        parts.push(format!("$env:{name}"));
        names.push(format!("Env:{name}"));
    }
    let setup = format!(
        "$facadeBootstrapPayload = {}; Remove-Item {}; ",
        parts.join(" + "),
        names.join(", "),
    );
    command.push_str(&powershell_payload("$facadeBootstrapPayload", &setup));
    command
}

fn check_home(home: &str) -> Result<(), SshArgumentError> {
    if home.is_empty() || home.contains('\0') {
        return Err(SshArgumentError::Home);
    }
    Ok(())
}

#[cfg(windows)]
pub(super) fn home_hex(home: &str) -> Result<String, SshArgumentError> {
    check_home(home)?;
    Ok(home.bytes().map(|byte| format!("{byte:02x}")).collect())
}

/// Decodes a Facade home path from a hexadecimal string representing its UTF-8 bytes.
pub fn decode_home_hex(hex: &str) -> Result<String, SshArgumentError> {
    if hex.is_empty()
        || !hex.len().is_multiple_of(2)
        || !hex.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(SshArgumentError::Home);
    }
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).map_err(|_| SshArgumentError::Home))
        .collect::<Result<Vec<_>, _>>()?;
    let home = String::from_utf8(bytes).map_err(|_| SshArgumentError::Home)?;
    if home.contains('\0') {
        return Err(SshArgumentError::Home);
    }
    Ok(home)
}

/// Keeps a long-lived SSH link from inheriting the caller's output capture pipes.
/// Call this before starting the link. Its explicitly configured streams still work normally.
pub fn keep_redirected_output_private() -> io::Result<()> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{
            HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation,
        };
        use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
        use windows_sys::Win32::System::Console::{
            GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
        };

        for slot in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            // SAFETY: slot identifies a standard handle. The process still owns the result.
            let handle = unsafe { GetStdHandle(slot) };
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                continue;
            }
            // SAFETY: these calls inspect the open standard handle and change only inheritance.
            if unsafe {
                GetFileType(handle) == FILE_TYPE_PIPE
                    && SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) == 0
            } {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(())
}

/// Starts OpenSSH with pipes for its input and output and the caller's choice of standard error.
pub fn spawn_ssh(mut command: Command) -> io::Result<(Child, ChildStdin, ChildStdout)> {
    crate::perf_count!("spawn.ssh", 1);
    #[cfg(windows)]
    {
        let stdio = ssh_stdio()?;
        let child = command.stdin(stdio.stdin).stdout(stdio.stdout).spawn()?;
        Ok((child, stdio.to_ssh, stdio.from_ssh))
    }
    #[cfg(unix)]
    {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let to_ssh = child.stdin.take().expect("stdin was piped");
        let from_ssh = child.stdout.take().expect("stdout was piped");
        Ok((child, to_ssh, from_ssh))
    }
}

/// Starts OpenSSH for a background machine session, capturing stderr and killing it on drop.
pub fn spawn_ssh_async(
    mut command: async_process::Command,
) -> io::Result<(
    async_process::Child,
    async_process::ChildStdin,
    async_process::ChildStdout,
)> {
    crate::perf_count!("spawn.ssh", 1);
    command.stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    {
        let stdio = ssh_stdio()?;
        command.stdin(stdio.stdin).stdout(stdio.stdout);
        // Convert both parent ends before starting a child that would need cleanup on error.
        let from_ssh = async_process::ChildStdout::from_std(stdio.from_ssh)?;
        let to_ssh = async_process::ChildStdin::from_std(stdio.to_ssh)?;
        Ok((command.spawn()?, to_ssh, from_ssh))
    }
    #[cfg(unix)]
    {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let from_ssh = child.stdout.take().expect("piped SSH stdout");
        let to_ssh = child.stdin.take().expect("piped SSH stdin");
        Ok((child, to_ssh, from_ssh))
    }
}

/// Standard input and output for OpenSSH on Windows.
///
/// The ssh.exe that ships with Windows passes on data through a synchronous pipe only when more
/// arrives behind it, in both directions, so a session stalls one frame behind. Rust gives a
/// child synchronous pipe ends, so these pipes are overlapped at both ends; Git for Windows'
/// ssh.exe accepts either.
#[cfg(windows)]
struct SshStdio {
    /// OpenSSH's standard input.
    stdin: Stdio,
    /// OpenSSH's standard output.
    stdout: Stdio,
    to_ssh: ChildStdin,
    from_ssh: ChildStdout,
}

#[cfg(windows)]
fn ssh_stdio() -> io::Result<SshStdio> {
    use windows_sys::Win32::Storage::FileSystem::{PIPE_ACCESS_INBOUND, PIPE_ACCESS_OUTBOUND};

    let (to_ssh, stdin) = ssh_pipe(PIPE_ACCESS_OUTBOUND)?;
    let (from_ssh, stdout) = ssh_pipe(PIPE_ACCESS_INBOUND)?;
    Ok(SshStdio {
        stdin: stdin.into(),
        stdout: stdout.into(),
        to_ssh: to_ssh.into(),
        from_ssh: from_ssh.into(),
    })
}

/// A one-instance local pipe that only this user can open: this process's end with `access`, and
/// OpenSSH's end for the other direction, both overlapped.
#[cfg(windows)]
fn ssh_pipe(access: u32) -> std::io::Result<(std::os::windows::io::OwnedHandle, std::fs::File)> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_OUTBOUND,
    };
    use windows_sys::Win32::System::Pipes::{
        PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };

    let name = format!(
        r"\\.\pipe\facade-ssh-{}-{:016x}",
        std::process::id(),
        super::system::random_u64()
    );
    let ours = super::sockets::owner_only_pipe(
        std::ffi::OsStr::new(&name),
        access | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
        1,
    )?;
    let outbound = access == PIPE_ACCESS_OUTBOUND;
    let theirs = std::fs::OpenOptions::new()
        .read(outbound)
        .write(!outbound)
        .custom_flags(FILE_FLAG_OVERLAPPED)
        .open(&name)?;
    Ok((ours, theirs))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn net_58_the_control_folder_is_made_again_and_removed_only_when_empty() {
        let home = std::env::temp_dir().join(format!(
            "facade-ssh-test-{}",
            crate::platform::system::random_u64()
        ));
        let folder = ssh_control_dir(&home).unwrap().unwrap();
        std::fs::remove_dir(&folder).unwrap();
        assert_eq!(ssh_control_dir(&home).unwrap().unwrap(), folder);
        assert!(folder.is_dir(), "made again after the system cleaned it");

        let socket = folder.join("socket");
        std::fs::write(&socket, []).unwrap();
        remove_ssh_control_dir(&home);
        assert!(socket.exists(), "a connection is still shared");

        std::fs::remove_file(&socket).unwrap();
        remove_ssh_control_dir(&home);
        assert!(!folder.exists());
    }

    #[test]
    fn ssh_install_routes_by_version_and_pins_the_complete_build() {
        let version = "0.1.6";
        let build = format!("{version}+1700000000.{}", "d".repeat(40));
        let unix = bootstrap_command(
            RemoteSystem::Unix,
            Some("/qa/selected home"),
            &build,
            BootstrapTarget::Serve {
                wake: true,
                may_install: true,
            },
            None,
        )
        .unwrap();
        assert!(
            unix.contains(
                "--version \"$4\" --expected-build \"$5\" --install-root \"$FACADE_HOME\" --no-path"
            ),
            "{unix}"
        );
        assert!(
            unix.contains("'/qa/selected home'") && unix.contains("/releases/0.1.6/"),
            "{unix}"
        );
        assert!(unix.ends_with(&format!("'{version}' '{build}'")), "{unix}");
        assert!(unix.contains("\"$report\" != \"facade $5\""), "{unix}");

        let windows = bootstrap_command(
            RemoteSystem::Windows,
            Some("C:\\qa\\selected home"),
            &build,
            BootstrapTarget::Serve {
                wake: true,
                may_install: true,
            },
            None,
        )
        .unwrap();
        let encoded = windows
            .split_once("FromBase64String('")
            .unwrap()
            .1
            .split_once("')")
            .unwrap()
            .0;
        let script = String::from_utf8(crate::protocol::base64::decode(encoded).unwrap()).unwrap();
        for expected in [
            "/releases/0.1.6/",
            "ExpectedBuild",
            "InstallRoot",
            "NoPath",
            &build,
        ] {
            assert!(script.contains(expected), "missing {expected}: {script}");
        }
        assert!(
            script.contains(&format!("$report -cne 'facade {build}'")),
            "{script}"
        );
    }
}
