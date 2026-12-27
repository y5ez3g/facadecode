//! Where the services run on Windows when a command in a login without a desktop, such as an SSH
//! login, finds them stopped (NET-56). Such a login follows no folder link that a user made, cannot
//! open the Credential Manager and holds the full administrator token, so CLIs started from it do
//! not run as they do on the desktop. Where the same account is signed in to a desktop session, a
//! one-shot scheduled task (SEC-46) runs `facade daemon --detach` there through the build's console
//! host, without a window, and the command follows that start through the startup records.

use std::collections::BTreeMap;
use std::path::Path;

use crate::model::machine::OutsideDesktop;
use crate::platform::system::{SYSTEM, System, env_var};

/// Why this daemon runs outside a desktop session, read once as it starts (START-65): from the
/// failure its launcher recorded in the startup attempt, else from the sessions Windows lists then.
/// None on other systems, inside a desktop session, and where neither says why.
pub fn outside_desktop(framework: &Path) -> Option<OutsideDesktop> {
    // A scenario test gives the reason on any system, in debug builds only.
    #[cfg(debug_assertions)]
    if let Some(test) = std::env::var_os("FACADE_TEST_OUTSIDE_DESKTOP") {
        return match test.to_str() {
            Some("signed_out") => Some(OutsideDesktop::SignedOut),
            Some("task_failed") => Some(OutsideDesktop::TaskFailed),
            _ => None,
        };
    }
    #[cfg(windows)]
    {
        imp::outside_desktop(framework)
    }
    #[cfg(unix)]
    {
        let _ = framework;
        None
    }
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

/// How a session that Windows lists stands.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SessionState {
    Active,
    Disconnected,
    Other,
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Session {
    id: u32,
    state: SessionState,
    /// Whether its user's SID is this process's account SID.
    same_account: bool,
}

/// The signed-in desktop session of this account to start in, an active one before a disconnected
/// one (SEC-46). Session 0 holds only services; another account's session is never chosen.
#[cfg(any(windows, test))]
fn chosen(sessions: &[Session]) -> Option<u32> {
    let signed_in = |state| {
        sessions
            .iter()
            .find(|session| session.id != 0 && session.same_account && session.state == state)
            .map(|session| session.id)
    };
    signed_in(SessionState::Active).or_else(|| signed_in(SessionState::Disconnected))
}

/// A task name that says whose it is and is new for each start (SEC-46).
#[cfg(any(windows, test))]
fn task_name(nonce: u64) -> String {
    format!("Facade Framework start {nonce:016x}")
}

/// The task (SEC-46): it runs as `account`, a SID, only while that account is signed in, with the
/// session's limited token, at normal priority (a task's default is below normal, which its
/// processes would pass on to every CLI), on battery too, and stores no password. Its one action
/// runs `program`'s `daemon --detach` for the home `home_hex` names, through `console_host`
/// without a window.
#[cfg(any(windows, test))]
fn task_definition(account: &str, console_host: &Path, program: &Path, home_hex: &str) -> String {
    let command = escaped(&console_host.to_string_lossy());
    let arguments = escaped(&format!(
        "--headless \"{}\" daemon --detach --home-hex {home_hex}",
        program.to_string_lossy()
    ));
    let account = escaped(account);
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Principals>
    <Principal id="Author">
      <UserId>{account}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <ExecutionTimeLimit>PT10M</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{command}</Command>
      <Arguments>{arguments}</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

#[cfg(any(windows, test))]
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(windows)]
pub(super) use imp::start_in_desktop;

#[cfg(windows)]
mod imp {
    use std::ffi::OsStr;
    use std::io;
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::ptr::null_mut;
    use std::time::{Duration, Instant};

    use anyhow::{Context, bail, ensure};
    use windows_sys::Win32::Security::{EqualSid, LookupAccountNameW, PSID};
    use windows_sys::Win32::System::RemoteDesktop::{
        ProcessIdToSessionId, WTS_CURRENT_SERVER_HANDLE, WTS_INFO_CLASS, WTS_SESSION_INFOW,
        WTSActive, WTSDisconnected, WTSDomainName, WTSEnumerateSessionsW, WTSFreeMemory,
        WTSQuerySessionInformationW, WTSUserName,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;

    use super::{OutsideDesktop, Session, SessionState, chosen, task_definition, task_name};
    use crate::platform::programs::{Bin, CONPTY_FOLDER, PROGRAMS};
    use crate::platform::startup::{Attempt, Reservation};
    use crate::platform::windows_token::TokenUserSid;

    /// How long the desktop session has to take a start before the command starts the services
    /// itself (NET-56). A task's process starts in well under a second.
    const TAKE_OVER_LIMIT: Duration = Duration::from_secs(10);

    pub(super) fn outside_desktop(framework: &Path) -> Option<OutsideDesktop> {
        if !without_desktop() {
            return None;
        }
        if Attempt::inherited(framework).is_some_and(|attempt| attempt.desktop_failure().is_some())
        {
            return Some(OutsideDesktop::TaskFailed);
        }
        own_desktop_session()
            .is_none()
            .then_some(OutsideDesktop::SignedOut)
    }

    /// Starts the services in this account's desktop session when this process runs in a login
    /// without one (NET-56). None when the desktop took the start, or someone else did meanwhile.
    /// Otherwise the reservation back, to start the keeper here, with why the desktop could not
    /// start it, also recorded in the attempt for the daemon (START-65).
    pub(in crate::platform) fn start_in_desktop(
        bin: &Bin,
        framework: &Path,
        reservation: Reservation,
    ) -> anyhow::Result<Option<(Reservation, Option<String>)>> {
        if !without_desktop() || own_desktop_session().is_none() {
            return Ok(Some((reservation, None)));
        }
        let task = match Task::create(bin, framework) {
            Ok(task) => task,
            Err(error) => return failed(reservation, format!("{error:#}")),
        };
        let generation = reservation.attempt.generation().to_owned();
        // The desktop's own command continues this attempt once this command lets it go.
        drop(reservation);
        let ran = task.run();
        let taken = match &ran {
            Ok(()) => taken_over(framework, &generation),
            Err(_) => Ok(false),
        };
        // Deleting the task leaves its running process alone.
        task.delete();
        if taken? {
            crate::platform::service::mark_for_test("desktop-start-taken");
            return Ok(None);
        }
        let why = match ran {
            Err(error) => format!("{error:#}"),
            Ok(()) => {
                "the scheduled task did not start Facade Framework within 10 seconds".to_owned()
            }
        };
        match Attempt::reserve(framework)? {
            Some(reservation) => failed(reservation, why),
            None => Ok(None),
        }
    }

    fn failed(
        reservation: Reservation,
        why: String,
    ) -> anyhow::Result<Option<(Reservation, Option<String>)>> {
        reservation.attempt.note_desktop_failure(&why)?;
        Ok(Some((reservation, Some(why))))
    }

    /// Whether the desktop's command has taken the attempt: it holds its launch or has a keeper
    /// candidate, the attempt ended or was replaced, or a daemon serves.
    fn taken_over(framework: &Path, generation: &str) -> io::Result<bool> {
        let until = Instant::now() + TAKE_OVER_LIMIT;
        loop {
            if crate::startup::live(framework)? {
                return Ok(true);
            }
            if let Some(current) = Attempt::current(framework)
                && (current.generation() != generation
                    || !current.in_progress()
                    || current.launching()?)
            {
                return Ok(true);
            }
            if Instant::now() >= until {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// Whether this process runs in session 0, which has no desktop: an SSH login or a service.
    fn without_desktop() -> bool {
        // A scenario test takes the desktop start from a desktop session, in debug builds only.
        #[cfg(debug_assertions)]
        if std::env::var_os("FACADE_TEST_WITHOUT_DESKTOP").is_some() {
            return true;
        }
        let mut session = u32::MAX;
        // SAFETY: the output slot is writable.
        let found = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) } != 0;
        found && session == 0
    }

    /// The signed-in desktop session of this process's own account, if Windows lists one.
    fn own_desktop_session() -> Option<u32> {
        let account = TokenUserSid::current().ok()?;
        chosen(&sessions(account.as_raw()).ok()?)
    }

    fn sessions(account: PSID) -> io::Result<Vec<Session>> {
        let mut first: *mut WTS_SESSION_INFOW = null_mut();
        let mut count = 0;
        // SAFETY: the output slots are writable; the list is freed below.
        if unsafe { WTSEnumerateSessionsW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut first, &mut count) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: Windows returned `count` entries at `first`.
        let listed = unsafe { std::slice::from_raw_parts(first, count as usize) }
            .iter()
            .map(|info| Session {
                id: info.SessionId,
                state: if info.State == WTSActive {
                    SessionState::Active
                } else if info.State == WTSDisconnected {
                    SessionState::Disconnected
                } else {
                    SessionState::Other
                },
                // SAFETY: the caller keeps the account SID live.
                same_account: unsafe { session_account_is(info.SessionId, account) },
            })
            .collect();
        // SAFETY: the list came from WTSEnumerateSessionsW and is freed once.
        unsafe { WTSFreeMemory(first.cast()) };
        Ok(listed)
    }

    /// Whether the user of `session` has the SID `account`.
    ///
    /// # Safety
    /// `account` must point to a valid SID for the duration of the call.
    unsafe fn session_account_is(session: u32, account: PSID) -> bool {
        let (Some(user), Some(domain)) = (
            session_text(session, WTSUserName),
            session_text(session, WTSDomainName),
        ) else {
            return false;
        };
        if user.is_empty() {
            return false;
        }
        let name = wide(&format!("{domain}\\{user}"));
        let mut sid = vec![0usize; 16];
        let mut sid_bytes = (sid.len() * size_of::<usize>()) as u32;
        let mut domain_buffer = [0u16; 256];
        let mut domain_length = domain_buffer.len() as u32;
        let mut kind = 0;
        // SAFETY: every buffer holds the length given; 128 bytes hold any SID.
        let found = unsafe {
            LookupAccountNameW(
                null_mut(),
                name.as_ptr(),
                sid.as_mut_ptr().cast(),
                &mut sid_bytes,
                domain_buffer.as_mut_ptr(),
                &mut domain_length,
                &mut kind,
            )
        } != 0;
        // SAFETY: both SIDs are valid; the caller keeps `account` live.
        found && unsafe { EqualSid(sid.as_mut_ptr().cast(), account) } != 0
    }

    fn session_text(session: u32, class: WTS_INFO_CLASS) -> Option<String> {
        let mut text = null_mut();
        let mut bytes = 0;
        // SAFETY: the output slots are writable; the text is freed below.
        if unsafe {
            WTSQuerySessionInformationW(
                WTS_CURRENT_SERVER_HANDLE,
                session,
                class,
                &mut text,
                &mut bytes,
            )
        } == 0
        {
            return None;
        }
        // SAFETY: Windows returned a NUL-terminated string of `bytes` bytes at most.
        let units = unsafe { std::slice::from_raw_parts(text, bytes as usize / 2) };
        let length = units
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(units.len());
        let value = String::from_utf16_lossy(&units[..length]);
        // SAFETY: the text came from WTSQuerySessionInformationW and is freed once.
        unsafe { WTSFreeMemory(text.cast()) };
        Some(value)
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    /// One registered task, deleted by [`Task::delete`].
    struct Task {
        name: String,
    }

    impl Task {
        /// Registers the task for the selected build and this home (SEC-46).
        fn create(bin: &Bin, framework: &Path) -> anyhow::Result<Task> {
            let build = bin
                .current()
                .context("no Facade Framework build is selected")?;
            let folder = bin.build(&build)?;
            let program = folder.join(PROGRAMS[0]);
            let console_host = folder.join(CONPTY_FOLDER).join("OpenConsole.exe");
            ensure!(
                console_host.is_file(),
                "{} is missing",
                console_host.display()
            );
            let home = crate::paths::facade_home()?;
            let home = home
                .to_str()
                .context("the Facade Framework home's path is not valid Unicode")?;
            let home_hex = crate::platform::ssh::home_hex(home)?;
            let account = TokenUserSid::current()
                .and_then(|sid| sid.to_sid_string())
                .context("this account's SID could not be read")?;
            let nonce = crate::system::random_u64();
            let name = task_name(nonce);
            let definition = task_definition(&account, &console_host, &program, &home_hex);
            let file = framework.join(format!("desktop-task-{nonce:016x}.xml"));
            let mut bytes = vec![0xff, 0xfe];
            bytes.extend(definition.encode_utf16().flat_map(u16::to_le_bytes));
            std::fs::write(&file, bytes)
                .with_context(|| format!("{} could not be written", file.display()))?;
            let created = schtasks(&[
                "/create".as_ref(),
                "/tn".as_ref(),
                name.as_ref(),
                "/xml".as_ref(),
                file.as_os_str(),
            ]);
            let _ = std::fs::remove_file(&file);
            created?;
            Ok(Task { name })
        }

        fn run(&self) -> anyhow::Result<()> {
            schtasks(&["/run".as_ref(), "/tn".as_ref(), self.name.as_ref()])
        }

        fn delete(&self) {
            let _ = schtasks(&[
                "/delete".as_ref(),
                "/tn".as_ref(),
                self.name.as_ref(),
                "/f".as_ref(),
            ]);
        }
    }

    /// Runs Windows' `schtasks.exe` without a console of its own, saying what it reported on failure.
    fn schtasks(words: &[&OsStr]) -> anyhow::Result<()> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let program = super::super::windows::system_folder()
            .map_err(anyhow::Error::msg)?
            .join("schtasks.exe");
        let output = Command::new(&program)
            .args(words)
            .stdin(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .with_context(|| format!("{} could not be run", program.display()))?;
        if output.status.success() {
            return Ok(());
        }
        let action = words[0].to_string_lossy();
        // Its words are in the console's code page; only text that reads as UTF-8 is kept.
        let said = [&output.stderr, &output.stdout]
            .into_iter()
            .filter_map(|bytes| std::str::from_utf8(bytes).ok())
            .map(str::trim)
            .find(|text| !text.is_empty());
        match (said, output.status.code()) {
            (Some(said), _) => bail!("schtasks.exe {action} reported: {said}"),
            (None, Some(code)) => bail!("schtasks.exe {action} failed with exit code {code}"),
            // Windows gives every process an exit code.
            (None, None) => bail!("schtasks.exe {action} failed"),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// NET-56 on a real Task Scheduler: the definition is accepted, its process runs in this
        /// account's session, and nothing named for Facade Framework is left.
        #[test]
        fn net_56_task_scheduler_takes_the_task_and_deletes_it() {
            let folder = crate::test_support::TestFolder::new("desktop-task");
            let marker = folder.join("ran");
            let system = super::super::super::windows::system_folder().unwrap();
            let account = TokenUserSid::current().unwrap().to_sid_string().unwrap();
            let name = task_name(crate::system::random_u64());
            // cmd.exe stands in for the console host: `/d /c` and an echo in place of the program.
            let definition = super::super::task_definition(
                &account,
                &system.join("cmd.exe"),
                Path::new("unused"),
                "00",
            )
            .replace(
                "<Arguments>",
                &format!(
                    "<Arguments>/d /c echo ran&gt;\"{}\" &amp; rem ",
                    marker.display()
                ),
            );
            let file = folder.join("task.xml");
            let mut bytes = vec![0xff, 0xfe];
            bytes.extend(definition.encode_utf16().flat_map(u16::to_le_bytes));
            std::fs::write(&file, bytes).unwrap();
            schtasks(&[
                "/create".as_ref(),
                "/tn".as_ref(),
                name.as_ref(),
                "/xml".as_ref(),
                file.as_os_str(),
            ])
            .unwrap();
            let task = Task { name: name.clone() };
            let ran = task.run();
            let until = Instant::now() + Duration::from_secs(30);
            while ran.is_ok() && !marker.exists() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
            task.delete();
            ran.unwrap();
            assert!(
                marker.exists(),
                "the task's process did not run within 30 seconds"
            );
            assert!(
                schtasks(&["/query".as_ref(), "/tn".as_ref(), name.as_ref()]).is_err(),
                "{name} is still registered"
            );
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

    fn session(id: u32, state: SessionState, same_account: bool) -> Session {
        Session {
            id,
            state,
            same_account,
        }
    }

    #[test]
    fn net_56_only_a_signed_in_session_of_the_same_account_is_chosen() {
        use SessionState::{Active, Disconnected, Other};
        // Another account's desktop is never used, even where it is the only one signed in.
        assert_eq!(
            chosen(&[session(0, Disconnected, false), session(1, Active, false)]),
            None
        );
        // Session 0 holds services, whoever's they are.
        assert_eq!(chosen(&[session(0, Active, true)]), None);
        // A listener or a session being set up is not signed in.
        assert_eq!(chosen(&[session(65536, Other, true)]), None);
        // The active session of the account comes before its disconnected one.
        assert_eq!(
            chosen(&[
                session(1, Active, false),
                session(2, Disconnected, true),
                session(3, Active, true)
            ]),
            Some(3)
        );
        assert_eq!(chosen(&[session(2, Disconnected, true)]), Some(2));
    }

    #[test]
    fn sec_46_the_task_runs_as_the_account_while_signed_in_without_a_password() {
        let definition = task_definition(
            "S-1-5-21-1-2-3-1001",
            Path::new(r"C:\Users\a&b\.facade\framework\bin\B\conpty\OpenConsole.exe"),
            Path::new(r"C:\Users\a&b\.facade\framework\bin\B\facade.exe"),
            "433a5c",
        );
        assert!(definition.starts_with("<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n<Task "));
        for part in [
            "<UserId>S-1-5-21-1-2-3-1001</UserId>",
            "<LogonType>InteractiveToken</LogonType>",
            "<RunLevel>LeastPrivilege</RunLevel>",
            "<Priority>4</Priority>",
            "<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>",
            r"<Command>C:\Users\a&amp;b\.facade\framework\bin\B\conpty\OpenConsole.exe</Command>",
            r"<Arguments>--headless &quot;C:\Users\a&amp;b\.facade\framework\bin\B\facade.exe&quot; daemon --detach --home-hex 433a5c</Arguments>",
        ] {
            assert!(
                definition.contains(part),
                "{part} is missing from\n{definition}"
            );
        }
        for absent in ["Password", "HighestAvailable", "S4U", "<Triggers>"] {
            assert!(!definition.contains(absent), "{absent} in\n{definition}");
        }
        assert_eq!(task_name(0xab), "Facade Framework start 00000000000000ab");
    }
}
