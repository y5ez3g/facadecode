//! Identifies the operating system and provides access to the login environment, environment
//! variables, resource limits and random numbers. Callers use [`SYSTEM`] to distinguish Unix from
//! Windows.

mod limits;
mod random;

use std::collections::BTreeMap;
use std::io;
use std::time::Duration;

pub use limits::raise_open_files;
#[cfg(target_os = "linux")]
pub use limits::{exhausted_inotify_limit, visible_inotify_descriptors};
pub use random::{random_u64, random_uuid};

/// The operating systems Facade Framework builds for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    /// macOS and Linux.
    Unix,
    /// Windows.
    Windows,
}

/// The system this build runs on.
#[cfg(unix)]
pub const SYSTEM: System = System::Unix;

/// The system this build runs on.
#[cfg(windows)]
pub const SYSTEM: System = System::Windows;

/// The system hostname, used to derive a new Facade Framework machine's name.
pub fn hostname() -> io::Result<String> {
    #[cfg(unix)]
    {
        let mut name = [0u8; 256];
        // SAFETY: name points to a writable buffer of the advertised length.
        if unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let name = std::ffi::CStr::from_bytes_until_nul(&name).map_err(io::Error::other)?;
        Ok(name.to_string_lossy().into_owned())
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{
            ComputerNameDnsHostname, GetComputerNameExW,
        };

        let mut name = [0u16; 256];
        let mut length = name.len() as u32;
        // SAFETY: name has space for length UTF-16 units and length is writable.
        if unsafe { GetComputerNameExW(ComputerNameDnsHostname, name.as_mut_ptr(), &mut length) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(String::from_utf16_lossy(&name[..length as usize]))
    }
}

/// The shell the user logs in with, which `login_environment` reads; None on Windows, whose daemon
/// runs in the user's own environment, or where the account cannot be read.
pub fn login_shell() -> Option<std::path::PathBuf> {
    #[cfg(unix)]
    return nix::unistd::User::from_uid(nix::unistd::geteuid())
        .ok()
        .flatten()
        .map(|user| user.shell);
    #[cfg(windows)]
    None
}

/// Where a login shell without a terminal takes its PATH from.
pub struct LoginPath {
    /// The shell and, where known, the file it reads and the one it skips, in whole sentences.
    pub explanation: String,
    /// Where to add a program's folder, such as `~/.zprofile`.
    pub configuration: String,
}

/// Where `shell`, started as a login shell without a terminal as `login_environment` starts it,
/// takes its PATH from. A program set up only in `~/.zshrc` or `~/.bashrc` runs in a terminal but
/// not there.
pub fn login_path(shell: &std::path::Path, env: &BTreeMap<String, String>) -> LoginPath {
    let name = shell.file_name().unwrap_or_default().to_string_lossy();
    let (configuration, reads) = match name.as_ref() {
        "zsh" => {
            let folder = env_var(env, "ZDOTDIR")
                .filter(|folder| !folder.is_empty())
                .map_or_else(
                    || "~".to_string(),
                    |folder| folder.trim_end_matches('/').to_string(),
                );
            let file = format!("{folder}/.zprofile");
            let reads = format!(" This reads {file} but not {folder}/.zshrc.");
            (file, reads)
        }
        "bash" => {
            // bash reads the first of these that exists. Ubuntu's ~/.profile loads ~/.bashrc,
            // which stops at its check for a terminal; another ~/.bashrc may have no such check.
            let home = home_folder_in(env);
            let file = [".bash_profile", ".bash_login"]
                .into_iter()
                .find(|file| home.as_ref().is_some_and(|home| home.join(file).is_file()))
                .unwrap_or(".profile");
            let reads = format!(
                " This reads ~/{file}; changes to PATH in ~/.bashrc after its terminal check do not \
                 apply."
            );
            (format!("~/{file}"), reads)
        }
        _ => (format!("the login configuration for {name}"), String::new()),
    };
    LoginPath {
        explanation: format!(
            "Facade Framework reads PATH from {name} as a login shell without a terminal.{reads}"
        ),
        configuration,
    }
}

/// The user's login environment on the running machine. The caller filters it for the run.
pub async fn login_environment(timeout: Duration) -> anyhow::Result<BTreeMap<String, String>> {
    #[cfg(unix)]
    {
        use anyhow::Context as _;

        let account = nix::unistd::User::from_uid(nix::unistd::geteuid())?
            .context("the current user has no login account")?;
        // The marker separates the environment from anything a login file prints before it.
        const COMMAND: &str = r"/usr/bin/printf '\0FACADE-LOGIN-ENV\0'; exec /usr/bin/env -0";
        const MARKER: &[u8] = b"\0FACADE-LOGIN-ENV\0";
        let mut command = tokio::process::Command::new(&account.shell);
        if let Some(shell @ ("csh" | "tcsh")) = account.shell.file_name().and_then(|s| s.to_str()) {
            // The C shells take -l only as their sole option. A leading dash on argv[0]
            // selects their login files while still allowing -c.
            command.arg0(format!("-{shell}"));
        } else {
            command.arg("-l");
        }
        command.args(["-c", COMMAND]);
        let (status, output) = super::process::output_within(command, timeout, u64::MAX)
            .await?
            .context("the login shell did not return its environment in time")?;
        anyhow::ensure!(status.success(), "the login shell exited with {status}");
        let start = output
            .windows(MARKER.len())
            .position(|bytes| bytes == MARKER)
            .context("the login shell did not return its environment")?
            + MARKER.len();
        Ok(output[start..]
            .split(|byte| *byte == 0)
            .filter_map(|entry| {
                let (key, value) = std::str::from_utf8(entry).ok()?.split_once('=')?;
                Some((key.to_owned(), value.to_owned()))
            })
            .collect())
    }
    #[cfg(windows)]
    {
        let _ = timeout;
        // Native OpenSSH and the daemon already run in the user's Windows environment.
        Ok(std::env::vars_os()
            .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
            .collect())
    }
}

/// Whether Linux logind cleans up this user's SSH processes. Returns none when the platform
/// has no such policy to report or the running policy cannot be read.
pub async fn ssh_cleans_processes(timeout: Duration) -> Option<bool> {
    #[cfg(target_os = "linux")]
    {
        tokio::time::timeout(timeout, logind_cleans_processes())
            .await
            .ok()
            .flatten()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = timeout;
        None
    }
}

#[cfg(target_os = "linux")]
async fn logind_cleans_processes() -> Option<bool> {
    let properties = command_output(
        "busctl",
        &[
            "--system",
            "get-property",
            "org.freedesktop.login1",
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
            "KillUserProcesses",
            "KillOnlyUsers",
            "KillExcludeUsers",
        ],
    )
    .await?;
    let mut lines = properties.lines();
    let kill_all = match lines.next()? {
        "b true" => true,
        "b false" => false,
        _ => return None,
    };
    let only = logind_users(lines.next()?)?;
    let excluded = logind_users(lines.next()?)?;
    // NSS can consult a network service. Resolve the effective user in a child so the same
    // deadline covers the lookup and can stop it.
    let user = command_output("id", &["-un"]).await?;
    let user = user
        .strip_suffix('\n')
        .filter(|name| !name.is_empty() && !name.contains('\n'))?;
    let covered = if only.is_empty() {
        kill_all
    } else {
        only.contains(&user)
    };
    // Linger holds the user manager open. The session scope follows the kill policy.
    Some(covered && !excluded.contains(&user))
}

#[cfg(target_os = "linux")]
fn logind_users(line: &str) -> Option<Vec<&str>> {
    let mut fields = line.strip_prefix("as ")?.split_whitespace();
    let count: usize = fields.next()?.parse().ok()?;
    let users: Vec<&str> = fields
        .map(|name| {
            let name = name.strip_prefix('"')?.strip_suffix('"')?;
            (!name.contains(['\\', '"'])).then_some(name)
        })
        .collect::<Option<_>>()?;
    (users.len() == count).then_some(users)
}

#[cfg(target_os = "linux")]
async fn command_output(program: &'static str, args: &'static [&'static str]) -> Option<String> {
    use std::process::Stdio;

    // Starting the process can also block before the first asynchronous read.
    let child = tokio::task::spawn_blocking(move || {
        tokio::process::Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
    })
    .await
    .ok()?
    .ok()?;
    let output = child.wait_with_output().await.ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

/// Whether two names are the same variable's in an environment: Windows compares them without
/// regard to case, Unix exactly.
pub fn same_variable(one: &str, other: &str) -> bool {
    match SYSTEM {
        System::Windows => one.eq_ignore_ascii_case(other),
        System::Unix => one == other,
    }
}

/// The value of the variable `name` in `env`. Windows compares names without regard to case, as
/// it gives `Path` where Unix gives `PATH`; Unix compares them exactly.
pub fn env_var<'a>(
    env: &'a std::collections::BTreeMap<String, String>,
    name: &str,
) -> Option<&'a str> {
    #[cfg(unix)]
    return env.get(name).map(String::as_str);
    #[cfg(windows)]
    env.iter()
        .find(|(each, _)| each.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// Sets the variable `name` in `env` to `value`, in place of each that [`env_var`] would read for
/// `name`: on Windows also one whose name differs only in case.
pub fn set_env_var(
    env: &mut std::collections::BTreeMap<String, String>,
    name: &str,
    value: String,
) {
    remove_env_var(env, name);
    env.insert(name.to_owned(), value);
}

/// Removes the variable `name` from `env`, and on Windows each whose name differs only in case.
pub fn remove_env_var(env: &mut std::collections::BTreeMap<String, String>, name: &str) {
    #[cfg(unix)]
    env.remove(name);
    #[cfg(windows)]
    env.retain(|each, _| !each.eq_ignore_ascii_case(name));
}

/// The user's home folder as programs on this system find it in the environment `env`, as Node's
/// `os.homedir()` does: `USERPROFILE` on Windows, `HOME` on Unix; None where it is unset or empty.
pub fn home_folder_in(
    env: &std::collections::BTreeMap<String, String>,
) -> Option<std::path::PathBuf> {
    #[cfg(unix)]
    let name = "HOME";
    #[cfg(windows)]
    let name = "USERPROFILE";
    env_var(env, name)
        .filter(|home| !home.is_empty())
        .map(std::path::PathBuf::from)
}

/// The system's own folder, where its cmd.exe is.
#[cfg(windows)]
pub(crate) fn system_folder() -> Result<std::path::PathBuf, String> {
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    let mut buffer = [0u16; 260];
    // SAFETY: the buffer holds the length given.
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
    if length == 0 || length as usize >= buffer.len() {
        let error = io::Error::last_os_error();
        return Err(format!("could not find the system folder: {error}"));
    }
    Ok(std::path::PathBuf::from(String::from_utf16_lossy(
        &buffer[..length as usize],
    )))
}

/// Whether the person reaches this computer over SSH, and so sits at another one.
pub(super) fn over_ssh() -> bool {
    ["SSH_CONNECTION", "SSH_TTY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some())
}

/// The variables that tell a CLI it runs in an SSH login.
const LOGON_VARIABLES: [&str; 3] = ["SSH_CLIENT", "SSH_CONNECTION", "SSH_TTY"];

/// Gives a run the SSH variables of `own`, the daemon's environment, in place of those its starting
/// command sent (NET-57). On Windows what a run can reach depends on the daemon's login: a daemon
/// that the desktop start put in the desktop session opens the Credential Manager though the
/// command came over SSH, and a CLI that sees these variables keeps its sign-ins elsewhere. Other
/// systems keep the command's.
pub fn replace_logon_variables(env: &mut BTreeMap<String, String>, own: &BTreeMap<String, String>) {
    if SYSTEM == System::Windows {
        replaced(env, |name| env_var(own, name).map(str::to_owned));
    }
}

fn replaced(env: &mut BTreeMap<String, String>, own: impl Fn(&str) -> Option<String>) {
    for name in LOGON_VARIABLES {
        env.retain(|key, _| !key.eq_ignore_ascii_case(name));
        if let Some(value) = own(name) {
            env.insert(name.to_owned(), value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn net_57_a_run_has_its_daemon_s_ssh_variables() {
        let env = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect()
        };
        // A daemon in the desktop session has none: the command's go, whatever their case.
        let mut run = env(&[
            ("PATH", "C:\\Windows"),
            ("SSH_CLIENT", "192.0.2.10 50000 22"),
            ("ssh_connection", "192.0.2.10 50000 192.0.2.20 22"),
            ("SSH_TTY", "windows-pty"),
        ]);
        replaced(&mut run, |_| None);
        assert_eq!(run, env(&[("PATH", "C:\\Windows")]));
        // A daemon left in an SSH login gives its own.
        let mut run = env(&[("SSH_CONNECTION", "192.0.2.10 50000 192.0.2.20 22")]);
        replaced(&mut run, |name| {
            (name == "SSH_CONNECTION").then(|| "192.0.2.30 40000 192.0.2.20 22".to_owned())
        });
        assert_eq!(
            run,
            env(&[("SSH_CONNECTION", "192.0.2.30 40000 192.0.2.20 22")])
        );
    }

    /// A variable is set and removed by its name as the system compares names: on Windows in any
    /// case, so that `PATH` takes the place of `Path`; on Unix only as written.
    #[test]
    fn a_variable_is_set_and_removed_by_the_system_s_rule_for_names() {
        let given = BTreeMap::from([("Path".to_owned(), "C:\\bin".to_owned())]);
        let mut set = given.clone();
        set_env_var(&mut set, "PATH", "/bin".into());
        let mut removed = given.clone();
        remove_env_var(&mut removed, "PATH");
        assert_eq!(env_var(&set, "PATH"), Some("/bin"));
        if cfg!(windows) {
            assert_eq!(
                set,
                BTreeMap::from([("PATH".to_owned(), "/bin".to_owned())])
            );
            assert!(removed.is_empty());
        } else {
            assert_eq!(env_var(&set, "Path"), Some("C:\\bin"));
            assert_eq!(removed, given);
        }
    }

    /// A login shell without a terminal skips the files only terminals read. The explanation and
    /// the configuration name the file it reads instead.
    #[cfg(unix)]
    #[test]
    fn a_login_shell_s_path_names_the_file_it_reads() {
        use std::path::Path;

        let home = crate::test_support::TestFolder::new("login-path");
        let env = BTreeMap::from([("HOME".to_string(), home.to_str().unwrap().to_string())]);
        let path = |shell: &str, env: &BTreeMap<String, String>| {
            let path = login_path(Path::new(shell), env);
            [path.explanation, path.configuration]
        };
        assert_eq!(
            path("/usr/bin/zsh", &env),
            [
                "Facade Framework reads PATH from zsh as a login shell without a terminal. This \
                 reads ~/.zprofile but not ~/.zshrc.",
                "~/.zprofile"
            ]
        );
        let mut zdotdir = env.clone();
        zdotdir.insert("ZDOTDIR".into(), "/home/me/.config/zsh/".into());
        assert_eq!(
            path("/bin/zsh", &zdotdir),
            [
                "Facade Framework reads PATH from zsh as a login shell without a terminal. This \
                 reads /home/me/.config/zsh/.zprofile but not /home/me/.config/zsh/.zshrc.",
                "/home/me/.config/zsh/.zprofile"
            ]
        );
        assert_eq!(
            path("/bin/bash", &env),
            [
                "Facade Framework reads PATH from bash as a login shell without a terminal. This \
                 reads ~/.profile; changes to PATH in ~/.bashrc after its terminal check do not \
                 apply.",
                "~/.profile"
            ]
        );
        std::fs::write(home.join(".bash_profile"), "").unwrap();
        assert_eq!(path("/bin/bash", &env)[1], "~/.bash_profile");
        assert_eq!(
            path("/usr/bin/fish", &env),
            [
                "Facade Framework reads PATH from fish as a login shell without a terminal.",
                "the login configuration for fish"
            ]
        );
    }
}
