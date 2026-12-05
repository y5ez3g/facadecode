use base64::prelude::*;
use facade_base::ssh::{
    RemoteLoginShell, RemoteSystem, SshAdminMode, cold_unix_bootstrap_command,
    remote_bootstrap_command, remote_login_admin_command,
};

const COLD_BUILD: &str = concat!(env!("CARGO_PKG_VERSION"), "+framework.1700000000.cafe");

#[test]
fn ssh_install_routes_by_version_and_pins_the_complete_build() {
    let version = "0.1.6";
    let build = format!("{version}+1700000000.{}", "d".repeat(40));
    let unix = remote_bootstrap_command(
        RemoteSystem::Unix,
        Some("/qa/selected home"),
        &build,
        true,
        true,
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

    let windows = remote_bootstrap_command(
        RemoteSystem::Windows,
        Some("C:\\qa\\selected home"),
        &build,
        true,
        true,
    )
    .unwrap();
    let encoded = windows
        .split_once("FromBase64String('")
        .unwrap()
        .1
        .split_once("')")
        .unwrap()
        .0;
    let script = String::from_utf8(BASE64_STANDARD.decode(encoded).unwrap()).unwrap();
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

#[test]
fn windows_login_keeps_a_long_bootstrap_inside_cmds_line_limit() {
    let home = format!("C:\\{}\\{}", "界".repeat(132), "界".repeat(134));
    let build = format!("0.1.6+1700000000.{}", "d".repeat(40));
    let login = |shell| {
        remote_login_admin_command(shell, Some(&home), &build, SshAdminMode::Enroll).unwrap()
    };
    let command = login(RemoteLoginShell::Cmd);
    assert!(command.lines().all(|line| line.len() <= 8_191));
    let (parts, powershell_command) = command.trim_end().rsplit_once('\n').unwrap();
    assert!(powershell_command.starts_with("powershell.exe "));
    assert!(powershell_command.contains("Remove-Item Env:FACADE_SSH_BOOTSTRAP_PART_0"));
    assert!(powershell_command.ends_with(" & exit"));
    let mut encoded = String::new();
    for (index, line) in parts.lines().enumerate() {
        let prefix = format!("set FACADE_SSH_BOOTSTRAP_PART_{index}=");
        encoded.push_str(line.strip_prefix(&prefix).expect("a CMD set command"));
    }
    let powershell = login(RemoteLoginShell::PowerShell);
    let direct = powershell
        .split_once("FromBase64String('")
        .unwrap()
        .1
        .split_once("')")
        .unwrap()
        .0;
    assert_eq!(encoded, direct);
}

#[test]
fn ssh_opens_a_native_windows_shell_and_only_unix_gets_an_exec_reader() {
    use facade_base::ssh::{
        REMOTE_UNIX_LOGIN_COMMAND, SshMode, ssh_cold_unix_login_args, ssh_login_args,
        system_for_home,
    };

    let input = ["-p".to_owned(), "22043".to_owned(), "qa@host".to_owned()];
    let windows = ssh_login_args(&input, SshMode::Saved, None, RemoteSystem::Windows).unwrap();
    assert_eq!(windows.last().unwrap(), "qa@host");
    let unix = ssh_login_args(&input, SshMode::Saved, None, RemoteSystem::Unix).unwrap();
    assert_eq!(
        unix.strip_suffix(&[REMOTE_UNIX_LOGIN_COMMAND.into()]),
        Some(windows.as_slice())
    );
    let command = cold_unix_bootstrap_command(None, COLD_BUILD, true, true)
        .unwrap()
        .unwrap();
    let cold = ssh_cold_unix_login_args(&input, None, &command).unwrap();
    assert_eq!(
        cold.strip_suffix(&[command.into()]),
        Some(windows.as_slice())
    );
    assert_eq!(system_for_home("C:\\Facades\\one"), RemoteSystem::Windows);
    assert_eq!(
        system_for_home("\\\\host\\share\\one"),
        RemoteSystem::Windows
    );
    assert_eq!(system_for_home("/home/qa/.facade"), RemoteSystem::Unix);
}

#[test]
fn an_oversize_unix_bootstrap_uses_the_sequential_login() {
    let path = format!("/{}", "å".repeat(1_000));
    assert!(
        cold_unix_bootstrap_command(Some(&path), COLD_BUILD, true, false)
            .unwrap()
            .is_none()
    );
}

#[cfg(windows)]
#[test]
fn windows_login_keeps_its_native_shell_on_the_open_stream() {
    use std::process::Command;

    let mut cmd = Command::new("cmd.exe");
    cmd.arg("/d");
    let mut powershell = Command::new("powershell.exe");
    powershell
        .args(["-NoLogo", "-NoProfile"])
        .env_remove("ComSpec");

    // Windows PowerShell can cache startup data even when profiles are skipped.
    let home = LoginHome::new();
    let roaming = home.0.join("AppData/Roaming");
    let local = home.0.join("AppData/Local");
    std::fs::create_dir_all(&roaming).unwrap();
    std::fs::create_dir_all(&local).unwrap();
    for command in [&mut cmd, &mut powershell] {
        command
            .env("USERPROFILE", &home.0)
            .env("HOME", &home.0)
            .env("APPDATA", &roaming)
            .env("LOCALAPPDATA", &local)
            .current_dir(&home.0);
    }

    let command = b"echo facade-ssh-open-stream\n";
    check_open_login_stream(&mut cmd, RemoteLoginShell::Cmd, command, false);
    check_open_login_stream(
        &mut powershell,
        RemoteLoginShell::PowerShell,
        command,
        false,
    );
}

#[cfg(target_os = "macos")]
#[test]
fn c_shell_login_keeps_its_profile_on_the_open_stream() {
    use facade_base::ssh::REMOTE_UNIX_LOGIN_COMMAND;
    use std::process::Command;

    let home = LoginHome::new();
    std::fs::write(
        home.0.join(".login"),
        "setenv FACADE_QA_SSH_PROFILE facade-ssh-open-stream\n",
    )
    .unwrap();
    let cold = cold_unix_bootstrap_command(None, COLD_BUILD, false, false)
        .unwrap()
        .unwrap();
    for shell in ["/bin/csh", "/bin/tcsh"] {
        for (remote, cold) in [(REMOTE_UNIX_LOGIN_COMMAND, false), (cold.as_str(), true)] {
            let mut command = Command::new(shell);
            command
                .args(["-c", remote])
                .env_clear()
                .env("HOME", &home.0)
                .env("SHELL", shell)
                .env("PATH", "/usr/bin:/bin")
                .current_dir(&home.0);
            let multiline = b"sh -c 'echo \"$FACADE_QA_SSH_PROFILE\"\n:'\n";
            check_open_login_stream(&mut command, RemoteLoginShell::Unix, multiline, cold);
        }
    }
}

#[cfg(any(unix, windows))]
struct LoginHome(std::path::PathBuf);

#[cfg(any(unix, windows))]
impl LoginHome {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("facade-ssh-login-{}", facade_base::random_u64()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

#[cfg(any(unix, windows))]
impl Drop for LoginHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn check_open_login_stream(
    command: &mut std::process::Command,
    expected: RemoteLoginShell,
    late_command: &[u8],
    cold: bool,
) {
    use facade_base::ssh::{REMOTE_CSH_LOGIN, parse_remote_platform, remote_platform_probe};
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;
    use std::sync::mpsc;
    use std::time::Duration;

    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let (send, receive) = mpsc::channel();
    let (send_late, receive_late) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut lines = BufReader::new(output).split(b'\n').map_while(Result::ok);
        if cold && !lines.by_ref().any(|line| line == REMOTE_CSH_LOGIN) {
            let _ = send.send(None);
            return;
        }
        let report = lines.find_map(|line| parse_remote_platform(&line));
        let _ = send.send(report);
        let seen = lines
            .any(|line| line.strip_suffix(b"\r").unwrap_or(&line) == b"facade-ssh-open-stream");
        let _ = send_late.send(seen);
    });

    let early: &[u8] = if cold {
        b"expected-id\nhello\ntable\n"
    } else {
        b""
    };
    let written = input
        .write_all(early)
        .and_then(|()| input.write_all(remote_platform_probe(expected.system())));
    let report = receive.recv_timeout(Duration::from_secs(10)).ok().flatten();
    let late_arrived = report == Some(expected)
        && input.write_all(late_command).is_ok()
        && receive_late.recv_timeout(Duration::from_secs(10)) == Ok(true);
    let exit = input.write_all(b"exit 3\n");
    drop(input);
    if !late_arrived {
        let _ = child.kill();
    }
    let status = child.wait().unwrap();
    reader.join().unwrap();
    written.unwrap();
    assert_eq!(report, Some(expected), "{command:?}");
    assert!(
        late_arrived,
        "the second command must run before EOF: {command:?}"
    );
    exit.unwrap();
    assert_eq!(status.code(), Some(3), "{command:?}");
}

/// The local ssh runs under `LC_ALL=C`, which SendEnv/AcceptEnv can carry to the remote end. The
/// remote login drops that value only: one the server set and one the profile sets still apply.
#[cfg(unix)]
#[test]
fn the_remote_login_drops_the_local_lc_all_but_keeps_the_profiles() {
    use facade_base::ssh::{REMOTE_COLD_UNIX_LOGIN_COMMAND, REMOTE_UNIX_LOGIN_COMMAND};
    use std::io::Write;
    use std::process::{Command, Stdio};

    let home =
        std::env::temp_dir().join(format!("facade-ssh-locale-{}", facade_base::random_u64()));
    std::fs::create_dir(&home).unwrap();
    let after_login = |reader, input: &[u8], arriving: &str, profile: &str| {
        std::fs::write(home.join(".profile"), profile).unwrap();
        let mut child = Command::new("/bin/sh")
            .args(["-c", reader])
            .env_clear()
            .env("HOME", &home)
            .env("SHELL", "/bin/sh")
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", "C.UTF-8")
            .env("LC_ALL", arriving)
            .current_dir(&home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let output = child.wait_with_output().unwrap();
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let locale = b"echo \"${LC_ALL-unset} $LANG\"\n";
    let dropped = after_login(REMOTE_UNIX_LOGIN_COMMAND, locale, "C", "");
    let from_server = after_login(REMOTE_UNIX_LOGIN_COMMAND, locale, "en_US.UTF-8", "");
    let profile = "LC_ALL=de_DE.UTF-8; export LC_ALL\n";
    let from_profile = after_login(REMOTE_UNIX_LOGIN_COMMAND, locale, "C", profile);
    // NET-53: the login shell runs the bootstrap with the prefetched stdin untouched.
    let cold = format!(
        "{REMOTE_COLD_UNIX_LOGIN_COMMAND}'echo \"${{LC_ALL-unset}} $LANG\"; exec /bin/cat'"
    );
    let initial = b"expected-id\nhello\nadvertise\n";
    let preloaded = after_login(&cold, initial, "C", profile);
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(dropped, "unset C.UTF-8");
    assert_eq!(from_server, "en_US.UTF-8 C.UTF-8");
    assert_eq!(from_profile, "de_DE.UTF-8 C.UTF-8");
    assert_eq!(
        preloaded,
        "de_DE.UTF-8 C.UTF-8\nexpected-id\nhello\nadvertise"
    );
}

/// NET-53: the remote probes the selected home without waiting for the prefetched input.
#[cfg(unix)]
#[test]
fn a_cold_unix_bootstrap_reports_before_receiving_stdin() {
    use facade_base::ssh::{REMOTE_BOOTSTRAP_BEGIN, parse_remote_home};
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::Duration;

    let login = LoginHome::new();
    let remote = login
        .0
        .join("a quote' ! a backslash\\ and snow 雪\nnew line");
    let home = remote.to_str().unwrap();
    let command = cold_unix_bootstrap_command(Some(home), COLD_BUILD, false, false)
        .unwrap()
        .unwrap();
    assert!(!command.contains('\n'));

    let mut child = Command::new("/bin/sh")
        .args(["-c", &command])
        .env_clear()
        .env("HOME", &login.0)
        .env("SHELL", "/bin/sh")
        .env("PATH", "/usr/bin:/bin")
        .current_dir(&login.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let (send, receive) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut lines = BufReader::new(output).split(b'\n').map_while(Result::ok);
        let report = lines
            .by_ref()
            .find(|line| line == REMOTE_BOOTSTRAP_BEGIN)
            .map(|_| lines.take(2).collect::<Vec<_>>());
        let _ = send.send(report);
    });
    let report = receive.recv_timeout(Duration::from_secs(10)).ok().flatten();
    let written = input.write_all(b"expected-id\nhello\ntable\ninstall\n");
    drop(input);
    if report.is_none() {
        let _ = child.kill();
    }
    let output = child.wait_with_output().unwrap();
    reader.join().unwrap();

    let report = report.expect("the bootstrap must report before the client writes stdin");
    assert_eq!(
        parse_remote_home(RemoteSystem::Unix, &report[0]).unwrap(),
        home
    );
    assert_eq!(report[1], b"missing");
    written.unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("This connection does not permit Facade Framework installation."),
        "{stderr}"
    );
}
