//! A native OpenSSH identification check before the first saved login.

use std::io::Write as _;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::time::{Duration, Instant};

use super::{
    RemoteSystem, SSH_OPTIONS_WITH_VALUE, SshMode, files, os, protected_login_options, ssh_args,
};
use crate::platform::process::without_error_dialog;

const PROBE_LIMIT: Duration = Duration::from_secs(5);
const LOG_LIMIT: usize = 128 * 1024;
const PROXY_POLICY: &str = "Host *\n    BatchMode yes\n    StrictHostKeyChecking yes\n    CheckHostIP no\n    UpdateHostKeys no\n    PermitLocalCommand no\n    ControlPath none\n    ControlMaster no\n    ForkAfterAuthentication no\n";

/// Gets the server software identification without signing into the destination.
/// It selects a reader only. The real connection still checks the server's host key.
pub fn probe_login_system(args: &[String]) -> Option<RemoteSystem> {
    native_probe(args).ok().flatten()
}

fn native_probe(args: &[String]) -> anyhow::Result<Option<RemoteSystem>> {
    let temp = std::env::temp_dir();
    #[cfg(unix)]
    let temp = if safe_jump_path(&temp) {
        temp
    } else {
        "/tmp".into()
    };
    let scratch = files::Scratch::new(&temp)?;
    let log = scratch.path().join("server.log");
    os::create_file(&log, files::Access::Account)?;
    let args = protected_login_options(args, "AMSEqvy")?;
    let mut words = ssh_args(&args, SshMode::Saved, None)?;
    if uses_proxy_jump(&words, scratch.path())? {
        let config = scratch.path().join("probe-config");
        // OpenSSH inserts -F's spelling into the implicit ProxyCommand.
        anyhow::ensure!(
            safe_jump_path(&config),
            "SSH probe config path needs shell quoting"
        );
        create_probe_config(&config, config_override(&args))?;
        let args = protected_login_options(&args, "F")?;
        words = ssh_args(&args, SshMode::Saved, None)?;
        words.splice(..0, ["-F".into(), config.into_os_string()]);
    }
    let mut command = unattended_ssh();
    command
        .args([
            "-N",
            "-oLogLevel=DEBUG1",
            "-oConnectTimeout=5",
            "-oConnectionAttempts=1",
            "-oControlMaster=no",
            "-oControlPath=none",
            "-oClearAllForwardings=yes",
            "-oForwardAgent=no",
            "-oPermitLocalCommand=no",
            "-oStrictHostKeyChecking=yes",
            "-oCheckHostIP=no",
            "-oUserKnownHostsFile=none",
            "-oGlobalKnownHostsFile=none",
            "-oKnownHostsCommand=none",
            "-oUpdateHostKeys=no",
            "-oVerifyHostKeyDNS=no",
            "-oPreferredAuthentications=none",
        ])
        .arg("-E")
        .arg(&log)
        .args(words);
    crate::perf_count!("spawn.ssh_probe", 1);
    wait_for_probe(&mut command)?;
    let data = files::read_limited(&log, LOG_LIMIT)?;
    Ok(parse_identification(&data))
}

fn uses_proxy_jump(args: &[std::ffi::OsString], directory: &Path) -> anyhow::Result<bool> {
    let output = directory.join("effective-config");
    let mut command = unattended_ssh();
    command
        .arg("-G")
        .args(args)
        .stdout(os::create_file(&output, files::Access::Account)?);
    crate::perf_count!("spawn.ssh_config", 1);
    anyhow::ensure!(
        wait_for_probe(&mut command)?.success(),
        "could not read the effective SSH route"
    );
    let data = files::read_limited(&output, LOG_LIMIT)?;
    Ok(data.split(|&byte| byte == b'\n').any(|line| {
        line.strip_prefix(b"proxyjump ").is_some_and(|value| {
            let value = value.trim_ascii();
            !value.is_empty() && !value.eq_ignore_ascii_case(b"none")
        })
    }))
}

fn safe_jump_path(path: &Path) -> bool {
    path.to_str().is_some_and(|text| {
        text.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || b"-_./".contains(&byte)
                || (cfg!(windows) && b":\\".contains(&byte))
        })
    })
}

fn unattended_ssh() -> std::process::Command {
    let mut command = crate::platform::programs::command("ssh");
    command
        .env("LC_ALL", "C")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // A configured proxy also inherits the noninteractive session, without a controlling tty.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        // SAFETY: setsid is async-signal-safe. It changes only the spawned child's session.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    command
}

// Native ProxyJump passes -F to its other ssh processes, but it does not pass
// the destination's -o options. Apply the read-only policy there as well.
fn create_probe_config(path: &Path, config_override: Option<&str>) -> anyhow::Result<()> {
    let mut config = os::create_file(path, files::Access::Account)?;
    config.write_all(PROXY_POLICY.as_bytes())?;
    match config_override {
        Some("none") => {}
        Some(original) => {
            let absolute = std::path::absolute(original)?;
            anyhow::ensure!(
                std::fs::metadata(&absolute)?.is_file(),
                "expected an SSH config file"
            );
            include_config(&mut config, &absolute)?;
        }
        None => {
            config.write_all(b"Include ~/.ssh/config\n")?;
            #[cfg(unix)]
            include_config(&mut config, Path::new("/etc/ssh/ssh_config"))?;
            #[cfg(windows)]
            if let Some(program_data) = std::env::var_os("ProgramData") {
                include_config(
                    &mut config,
                    &Path::new(&program_data).join("ssh/ssh_config"),
                )?;
            }
        }
    }
    Ok(())
}

fn include_config(file: &mut std::fs::File, path: &Path) -> anyhow::Result<()> {
    let path = path
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("non-UTF-8 SSH config path"))?;
    // This is a literal include, not an Include pattern or an environment expansion.
    anyhow::ensure!(
        !path.chars().any(char::is_control)
            && !path.contains(['"', '*', '?', '[', ']'])
            && !path.contains("${"),
        "cannot include the supplied SSH config path literally"
    );
    let path = path.replace('%', "%%");
    #[cfg(windows)]
    let path = path.replace('\\', "/");
    writeln!(file, "Include \"{path}\"")?;
    Ok(())
}

fn config_override(args: &[String]) -> Option<&str> {
    let mut config = None;
    let mut words = args.iter().map(String::as_str);
    while let Some(word) = words.next() {
        if word == "--" {
            break;
        }
        if let Some(flags) = word.strip_prefix('-')
            && let Some((at, flag)) = flags
                .bytes()
                .enumerate()
                .find(|(_, flag)| SSH_OPTIONS_WITH_VALUE.contains(flag))
        {
            let attached = &flags[at + 1..];
            let value = if attached.is_empty() {
                words.next()?
            } else {
                attached
            };
            if flag == b'F' {
                config = Some(value);
            }
        }
    }
    config
}

fn wait_for_probe(command: &mut std::process::Command) -> std::io::Result<ExitStatus> {
    let mut child = without_error_dialog(|| command.spawn())?;
    let deadline = Instant::now() + PROBE_LIMIT;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            #[cfg(unix)]
            if let Ok(group) = i32::try_from(child.id()) {
                // SAFETY: the unreaped probe leads its own session and process group.
                unsafe { libc::kill(-group, libc::SIGKILL) };
            }
            let _ = child.kill();
            return child.wait();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn parse_identification(log: &[u8]) -> Option<RemoteSystem> {
    log.split(|&byte| byte == b'\n').find_map(|line| {
        let software = line
            .strip_prefix(b"debug1: Remote protocol version 2.0, remote software version ")?
            .split(|byte| byte.is_ascii_whitespace())
            .next()?;
        if software.is_empty() {
            return None;
        }
        if software == b"OpenSSH_for_Windows" || software.starts_with(b"OpenSSH_for_Windows_") {
            Some(RemoteSystem::Windows)
        } else {
            Some(RemoteSystem::Unix)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_destination_identification_selects_the_windows_reader() {
        let line = "debug1: Remote protocol version 2.0, remote software version ";
        for (software, system) in [
            (
                "OpenSSH_for_Windows_9.5 Win32-OpenSSH",
                RemoteSystem::Windows,
            ),
            ("OpenSSH_9.6p1 Ubuntu", RemoteSystem::Unix),
            ("OpenSSH_9.6 OpenSSH_for_Windows_9.5", RemoteSystem::Unix),
        ] {
            let evidence = format!("debug1: Proxy command configured\n{line}{software}\r\n");
            assert_eq!(parse_identification(evidence.as_bytes()), Some(system));
        }
        assert_eq!(
            parse_identification(b"Host key verification failed.\n"),
            None
        );
    }
}
