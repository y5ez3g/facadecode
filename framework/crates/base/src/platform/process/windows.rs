//! Processes on Windows. A process's birth is its creation time from `GetProcessTimes`, a decimal
//! count of 100-nanosecond intervals since 1601-01-01. Ask the process for its parent directly,
//! falling back to a fresh Toolhelp snapshot. Read its environment from its process environment block.

use std::ffi::{OsString, c_void};
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
use windows_sys::Win32::Foundation::{
    ERROR_INVALID_PARAMETER, FILETIME, HANDLE, INVALID_HANDLE_VALUE, NTSTATUS,
    RtlNtStatusToDosError, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    GetThreadErrorMode, ReadProcessMemory, SEM_FAILCRITICALERRORS, SetThreadErrorMode,
    THREAD_ERROR_MODE,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_BASIC_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_VM_READ, QueryFullProcessImageNameW, WaitForSingleObject,
};

use super::{Observed, Presence, ProcessObservation};
use crate::model::process::ProcessIdentity;

/// The birth value of process `pid`; None where no process has that ID.
pub fn birth(pid: u32) -> io::Result<Option<String>> {
    let Some(process) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)? else {
        return Ok(None);
    };
    birth_of(process.as_handle()).map(Some)
}

pub(super) fn cpu_time(identity: &ProcessIdentity) -> io::Result<Option<Duration>> {
    let Some(process) = open(identity.pid, PROCESS_QUERY_LIMITED_INFORMATION)? else {
        return Ok(None);
    };
    let (created, ticks) = process_times(process.as_handle())?;
    Ok((created.to_string() == identity.birth)
        .then(|| Duration::from_nanos(ticks.saturating_mul(100))))
}

pub(super) fn started_at(birth: &str) -> Option<SystemTime> {
    const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;
    const TICKS_PER_SECOND: u64 = 10_000_000;

    let ticks = birth.parse::<u64>().ok()?.checked_sub(UNIX_EPOCH_TICKS)?;
    let elapsed = Duration::from_secs(ticks / TICKS_PER_SECOND)
        + Duration::from_nanos(ticks % TICKS_PER_SECOND * 100);
    SystemTime::UNIX_EPOCH.checked_add(elapsed)
}

/// Whether the process `identity` still runs. One the system no longer has, one born at another
/// moment, and one that exited have ended.
pub fn presence(identity: &ProcessIdentity) -> io::Result<Presence> {
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    let Some(process) = open(identity.pid, access)? else {
        return Ok(Presence::Ended);
    };
    if birth_of(process.as_handle())? != identity.birth || has_ended(process.as_handle())? {
        return Ok(Presence::Ended);
    }
    Ok(Presence::Running)
}

/// Nanoseconds on this machine's clock that does not jump, the clock of stop deadlines, the same
/// in every process.
pub fn monotonic_now() -> u64 {
    let (mut count, mut frequency) = (0i64, 0i64);
    // SAFETY: each call writes one i64; both succeed on every supported Windows.
    unsafe {
        QueryPerformanceCounter(&mut count);
        QueryPerformanceFrequency(&mut frequency);
    }
    let nanoseconds = count as u128 * 1_000_000_000 / frequency.max(1) as u128;
    u64::try_from(nanoseconds).unwrap_or(u64::MAX)
}

impl ProcessObservation {
    /// Starts watching the process `identity`, opened with the access a wait and its exit code
    /// need. One the system no longer has, or one born at another moment, has ended.
    pub fn open(identity: &ProcessIdentity) -> io::Result<Observed> {
        let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        let Some(process) = open(identity.pid, access)? else {
            return Ok(Observed::Ended);
        };
        if birth_of(process.as_handle())? != identity.birth {
            return Ok(Observed::Ended);
        }
        Ok(Observed::Watching(ProcessObservation {
            identity: identity.clone(),
            process,
        }))
    }

    /// Whether the process has ended, without waiting.
    pub fn ended(&self) -> io::Result<Option<bool>> {
        has_ended(self.process.as_handle()).map(Some)
    }

    /// Waits up to `timeout` for the process to end, and returns whether it did.
    pub fn wait(&self, timeout: Duration) -> io::Result<bool> {
        let milliseconds = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX - 1);
        wait_for(self.process.as_handle(), milliseconds.min(u32::MAX - 1))
    }
}

impl AsHandle for ProcessObservation {
    fn as_handle(&self) -> BorrowedHandle<'_> {
        self.process.as_handle()
    }
}

pub(super) fn parent(pid: u32) -> io::Result<Option<u32>> {
    resolve_parent(own_parent(pid), || listed(pid))
}

fn resolve_parent(
    asked: io::Result<Asked>,
    snapshot: impl FnOnce() -> io::Result<Option<PROCESSENTRY32W>>,
) -> io::Result<Option<u32>> {
    match asked {
        Ok(Asked::Parent(parent)) => Ok(Some(parent)),
        Ok(Asked::Gone) => Ok(None),
        // SEC-25: each check needs a fresh list, even when both fail to open the child.
        Ok(Asked::Ended) | Err(_) => Ok(snapshot()?.map(|entry| entry.th32ParentProcessID)),
    }
}

/// The result of a direct parent lookup.
enum Asked {
    Parent(u32),
    /// The process has exited, but a handle to it is still open.
    Ended,
    /// No process has the ID.
    Gone,
}

/// Asks process `pid` itself for its parent.
fn own_parent(pid: u32) -> io::Result<Asked> {
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    let Some(process) = open(pid, access)? else {
        return Ok(Asked::Gone);
    };
    if has_ended(process.as_handle())? {
        return Ok(Asked::Ended);
    }
    let basic = basic_information(process.as_handle())?;
    Ok(Asked::Parent(basic.InheritedFromUniqueProcessId as u32))
}

fn basic_information(process: BorrowedHandle<'_>) -> io::Result<PROCESS_BASIC_INFORMATION> {
    // SAFETY: an all-zero PROCESS_BASIC_INFORMATION is valid.
    let mut basic: PROCESS_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the handle is open with PROCESS_QUERY_LIMITED_INFORMATION, and basic is writable
    // storage of the size given.
    nt_result(unsafe {
        NtQueryInformationProcess(
            process.as_raw_handle(),
            ProcessBasicInformation,
            (&raw mut basic).cast(),
            size_of::<PROCESS_BASIC_INFORMATION>() as u32,
            std::ptr::null_mut(),
        )
    })?;
    Ok(basic)
}

pub(super) fn executable(pid: u32) -> io::Result<Option<PathBuf>> {
    let Some(process) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)? else {
        return Ok(None);
    };
    let mut path = vec![0; 32768];
    let mut length = path.len() as u32;
    // SAFETY: path holds length UTF-16 units and the handle allows querying the image.
    if unsafe {
        QueryFullProcessImageNameW(
            process.as_raw_handle(),
            0,
            path.as_mut_ptr(),
            &raw mut length,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(Some(PathBuf::from(OsString::from_wide(
        &path[..length as usize],
    ))))
}

/// The entries of the process environment block of process `pid`, each in UTF-8, leaving out
/// those that are not valid UTF-16.
pub(super) fn environment(pid: u32) -> io::Result<Vec<Vec<u8>>> {
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ;
    let Some(process) = open(pid, access)? else {
        return Err(io::Error::from(io::ErrorKind::NotFound));
    };
    let basic = basic_information(process.as_handle())?;
    let process = process.as_raw_handle();
    // The 64-bit layouts: the PEB's ProcessParameters, then RTL_USER_PROCESS_PARAMETERS'
    // Environment and EnvironmentSize.
    let peb = basic.PebBaseAddress as usize;
    let parameters = read_word(process, peb + 0x20)?;
    let block = read_word(process, parameters + 0x80)?;
    let size = read_word(process, parameters + 0x3F0)?;
    let mut bytes = vec![0u8; size];
    read_memory(process, block, &mut bytes)?;
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&unit| u16::from_le_bytes(unit))
        .collect();
    Ok(units
        .split(|&unit| unit == 0)
        .take_while(|entry| !entry.is_empty())
        .filter_map(|entry| String::from_utf16(entry).ok())
        .map(String::into_bytes)
        .collect())
}

/// When this machine last started: now less the milliseconds since it started.
pub(super) fn boot_time() -> Option<SystemTime> {
    // SAFETY: GetTickCount64 has no preconditions.
    let since = Duration::from_millis(unsafe { GetTickCount64() });
    SystemTime::now().checked_sub(since)
}

/// While this guard is in scope, a critical error on this thread makes the call fail without
/// opening a dialog. The guard leaves the error modes of other threads and child processes
/// unchanged.
pub(super) struct NoErrorDialog {
    /// This thread's error mode before.
    before: THREAD_ERROR_MODE,
}

impl NoErrorDialog {
    pub(super) fn on_this_thread() -> Self {
        // SAFETY: GetThreadErrorMode has no preconditions.
        let before = unsafe { GetThreadErrorMode() };
        // SAFETY: The flag is valid. The output pointer for the previous mode may be null.
        unsafe { SetThreadErrorMode(before | SEM_FAILCRITICALERRORS, std::ptr::null_mut()) };
        Self { before }
    }
}

impl Drop for NoErrorDialog {
    fn drop(&mut self) {
        // SAFETY: This thread's original mode is valid. The output pointer may be null.
        unsafe { SetThreadErrorMode(self.before, std::ptr::null_mut()) };
    }
}

/// Process `pid` opened with `access`; None where no process has that ID.
fn open(pid: u32, access: u32) -> io::Result<Option<OwnedHandle>> {
    // SAFETY: OpenProcess returns a new handle or null.
    let raw = unsafe { OpenProcess(access, 0, pid) };
    if raw.is_null() {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            return Ok(None);
        }
        return Err(error);
    }
    // SAFETY: raw is a handle OpenProcess just returned and nothing else owns.
    Ok(Some(unsafe { OwnedHandle::from_raw_handle(raw) }))
}

/// The birth value of `process`: its creation time in 100-nanosecond intervals since 1601.
fn birth_of(process: BorrowedHandle<'_>) -> io::Result<String> {
    Ok(process_times(process)?.0.to_string())
}

/// The creation time and accumulated CPU time, both in 100-nanosecond intervals.
fn process_times(process: BorrowedHandle<'_>) -> io::Result<(u64, u64)> {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the handle is open with PROCESS_QUERY_LIMITED_INFORMATION; each FILETIME is writable.
    let read = unsafe {
        GetProcessTimes(
            process.as_raw_handle(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    if read == 0 {
        return Err(io::Error::last_os_error());
    }
    let ticks =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    Ok((ticks(created), ticks(kernel).saturating_add(ticks(user))))
}

fn has_ended(process: BorrowedHandle<'_>) -> io::Result<bool> {
    wait_for(process, 0)
}

/// Waits up to `milliseconds` for `process`, open with SYNCHRONIZE, to end.
fn wait_for(process: BorrowedHandle<'_>, milliseconds: u32) -> io::Result<bool> {
    // SAFETY: the handle is open with SYNCHRONIZE.
    match unsafe { WaitForSingleObject(process.as_raw_handle(), milliseconds) } {
        WAIT_OBJECT_0 => Ok(true),
        WAIT_TIMEOUT => Ok(false),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Process `pid`'s entry in a Toolhelp snapshot; None where it has none.
fn listed(pid: u32) -> io::Result<Option<PROCESSENTRY32W>> {
    // SAFETY: CreateToolhelp32Snapshot returns a new handle or INVALID_HANDLE_VALUE.
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: raw is a handle the call just returned and nothing else owns.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(raw) };
    // SAFETY: an all-zero PROCESSENTRY32W is valid.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: the snapshot is open and entry is writable with its size set.
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) } != 0;
    while more {
        if entry.th32ProcessID == pid {
            return Ok(Some(entry));
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) } != 0;
    }
    Ok(None)
}

/// The pointer-sized word at `address` in `process`.
fn read_word(process: HANDLE, address: usize) -> io::Result<usize> {
    let mut word = [0u8; size_of::<usize>()];
    read_memory(process, address, &mut word)?;
    Ok(usize::from_ne_bytes(word))
}

/// Fills `buf` from `address` in `process`.
fn read_memory(process: HANDLE, address: usize, buf: &mut [u8]) -> io::Result<()> {
    let mut read = 0usize;
    // SAFETY: the handle is open with PROCESS_VM_READ; buf is writable for its length.
    let done = unsafe {
        ReadProcessMemory(
            process,
            address as *const c_void,
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut read,
        )
    };
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    if read != buf.len() {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
    }
    Ok(())
}

/// An NTSTATUS as a result, with the Windows error it maps to.
fn nt_result(status: NTSTATUS) -> io::Result<()> {
    if status >= 0 {
        return Ok(());
    }
    // SAFETY: RtlNtStatusToDosError has no preconditions.
    let code = unsafe { RtlNtStatusToDosError(status) };
    Err(io::Error::from_raw_os_error(code as i32))
}

#[cfg(test)]
mod tests {
    use std::os::windows::process::CommandExt;
    use std::process::Child;

    use tokio::process::Command;
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_EXE_MACHINE_TYPE_MISMATCH};
    use windows_sys::Win32::Security::{
        ACL, ACL_REVISION, AdjustTokenPrivileges, DACL_SECURITY_INFORMATION, LUID_AND_ATTRIBUTES,
        LookupPrivilegeValueW, SE_DACL_PRESENT, SE_DEBUG_NAME, SECURITY_DESCRIPTOR,
        SetKernelObjectSecurity, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
    };
    use windows_sys::Win32::System::Diagnostics::Debug::{
        GetThreadErrorMode, SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX, SetErrorMode,
        SetThreadErrorMode,
    };
    use windows_sys::Win32::System::SystemServices::SECURITY_DESCRIPTOR_REVISION;
    use windows_sys::Win32::System::Threading::{
        CREATE_NO_WINDOW, CREATE_SUSPENDED, GetCurrentProcess, OpenProcessToken,
    };

    use super::*;
    use crate::platform::process::{output_within, parent_identity, without_error_dialog};
    use crate::test_support::TestFolder;

    /// During the call, `without_error_dialog` disables critical error dialogs on the calling
    /// thread and preserves its other error mode flags. It restores the original mode on return.
    #[test]
    fn a_start_disables_error_dialogs_until_it_returns() {
        let thread = std::thread::spawn(|| {
            // SAFETY: The flag is valid. The output pointer for the previous mode may be null.
            unsafe { SetThreadErrorMode(SEM_NOOPENFILEERRORBOX, std::ptr::null_mut()) };
            // SAFETY: GetThreadErrorMode has no preconditions.
            let mode = || unsafe { GetThreadErrorMode() };
            (without_error_dialog(mode), mode())
        });
        let (during, after) = thread.join().unwrap();
        assert_eq!(during, SEM_NOOPENFILEERRORBOX | SEM_FAILCRITICALERRORS);
        assert_eq!(after, SEM_NOOPENFILEERRORBOX);
    }

    /// Even when the process allows error dialogs, an invalid executable must fail to start
    /// immediately without blocking another start. The test changes the process-wide error mode, so
    /// it runs both starts in a separate process. If that process is still running after 30
    /// seconds, the parent terminates it, closing any open dialog.
    #[test]
    fn a_broken_program_fails_at_once_and_holds_up_no_other_start() {
        const OWN_PROCESS: &str = "FACADE_TEST_OWN_PROCESS";
        let run = |command| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(output_within(command, Duration::from_secs(30), 64 * 1024))
        };
        if std::env::var_os(OWN_PROCESS).is_none() {
            let mut own = Command::new(std::env::current_exe().unwrap());
            own.args([
                "platform::process::windows::tests::\
                 a_broken_program_fails_at_once_and_holds_up_no_other_start",
                "--exact",
            ])
            .env(OWN_PROCESS, "1");
            let (status, said) = run(own).unwrap().expect("a dialog holds up the starts");
            let said = String::from_utf8_lossy(&said);
            assert!(status.success() && said.contains(" 1 passed"), "{said}");
            return;
        }
        // SAFETY: Zero is a valid error mode that allows Windows to display error dialogs.
        unsafe { SetErrorMode(0) };
        let folder = TestFolder::new("broken-program");
        let [broken, sound] = [
            // Windows treats these bytes as a 16-bit program and may open an error dialog.
            ("broken.exe", "program"),
            ("sound.cmd", "@echo started\r\n"),
        ]
        .map(|(name, content)| {
            let program = folder.join(name);
            std::fs::write(&program, content).unwrap();
            std::thread::spawn(move || run(Command::new(program)))
        })
        .map(|start| start.join().unwrap());
        assert_eq!(
            broken.unwrap_err().raw_os_error(),
            Some(ERROR_EXE_MACHINE_TYPE_MISMATCH as i32)
        );
        let (status, output) = sound.unwrap().expect("it ended in time");
        assert!(status.success() && output == b"started\r\n", "{output:?}");
    }

    /// Keep the original handle even after denying new opens. It can still terminate the child
    /// on assertion failure or if the separate test process fails.
    struct Suspended(Child);

    impl Suspended {
        fn start() -> Self {
            Self(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW)
                    .spawn()
                    .unwrap(),
            )
        }

        fn deny_access(&self) {
            let mut nobody = ACL {
                AclRevision: ACL_REVISION as u8,
                AclSize: size_of::<ACL>() as u16,
                ..Default::default()
            };
            let mut descriptor = SECURITY_DESCRIPTOR {
                Revision: SECURITY_DESCRIPTOR_REVISION as u8,
                Control: SE_DACL_PRESENT,
                Dacl: &mut nobody,
                ..Default::default()
            };
            // SAFETY: the child's own handle has full access; the descriptor and list are live.
            let set = unsafe {
                SetKernelObjectSecurity(
                    self.0.as_raw_handle(),
                    DACL_SECURITY_INFORMATION,
                    (&raw mut descriptor).cast(),
                )
            };
            assert_ne!(set, 0, "{}", io::Error::last_os_error());
        }
    }

    impl Drop for Suspended {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Turns off the privilege that opens every process whatever its access list says. An elevated
    /// shell can pass it on to the tests. For an account without it, nothing changes.
    fn give_up_debug_privilege() {
        let mut token = std::ptr::null_mut();
        // SAFETY: the pseudo handle of this process needs no closing; token is writable.
        let opened =
            unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token) };
        assert_ne!(opened, 0, "{}", io::Error::last_os_error());
        // SAFETY: OpenProcessToken returned a handle we own.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        // An entry without attributes turns its privilege off.
        let mut debug = LUID_AND_ATTRIBUTES::default();
        // SAFETY: the name is NUL-terminated and the LUID is writable.
        let found =
            unsafe { LookupPrivilegeValueW(std::ptr::null(), SE_DEBUG_NAME, &mut debug.Luid) };
        assert_ne!(found, 0, "{}", io::Error::last_os_error());
        let off = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [debug],
        };
        // SAFETY: the token and its one-entry privileges are live; no previous state is asked for.
        let adjusted = unsafe {
            AdjustTokenPrivileges(
                token.as_raw_handle(),
                0,
                &off,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        assert_ne!(adjusted, 0, "{}", io::Error::last_os_error());
    }

    fn listed_parent(pid: u32) -> Option<u32> {
        listed(pid).unwrap().map(|entry| entry.th32ParentProcessID)
    }

    #[test]
    fn sec_25_a_live_child_reports_its_parent_and_an_ended_child_proves_no_link() {
        let mut child = Suspended::start();
        let pid = child.0.id();
        let own = std::process::id();
        assert_eq!(listed_parent(pid), Some(own));
        assert!(matches!(own_parent(pid), Ok(Asked::Parent(id)) if id == own));
        assert_eq!(parent(pid).unwrap(), Some(own));
        let identity = ProcessIdentity {
            pid,
            birth: birth(pid).unwrap().unwrap(),
        };
        let stale = ProcessIdentity {
            pid,
            birth: "0".into(),
        };
        assert_eq!(parent_identity(&stale).unwrap(), None);

        child.0.kill().unwrap();
        child.0.wait().unwrap();
        // The original handle keeps the process object alive after exit.
        assert!(matches!(own_parent(pid), Ok(Asked::Ended)));
        // Windows can take the ended child off its list at any moment.
        assert!(parent(pid).unwrap().is_none_or(|id| id == own));
        assert_eq!(parent_identity(&identity).unwrap(), None);
    }

    #[test]
    fn sec_25_only_a_fallback_can_report_a_snapshot_error() {
        let fail = || Err(io::Error::from(io::ErrorKind::PermissionDenied));
        assert_eq!(
            resolve_parent(Ok(Asked::Parent(42)), fail).unwrap(),
            Some(42)
        );
        assert_eq!(resolve_parent(Ok(Asked::Gone), fail).unwrap(), None);
        for asked in [Ok(Asked::Ended), Err(io::Error::other("query failed"))] {
            assert_eq!(
                resolve_parent(asked, fail).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }
    }

    #[test]
    fn sec_25_access_denied_uses_the_listed_parent() {
        const TARGET: &str = "FACADE_TEST_DENIED_PID";
        let Ok(target) = std::env::var(TARGET) else {
            let child = Suspended::start();
            child.deny_access();
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "platform::process::windows::tests::sec_25_access_denied_uses_the_listed_parent",
                ])
                .env(TARGET, child.0.id().to_string())
                .output()
                .unwrap();
            assert!(
                result.status.success()
                    && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
                "{result:?}"
            );
            return;
        };
        // AdjustTokenPrivileges affects every thread in this process.
        give_up_debug_privilege();
        let pid = target.parse().unwrap();
        let Err(refused) = own_parent(pid) else {
            panic!("access must be denied");
        };
        assert_eq!(refused.raw_os_error(), Some(ERROR_ACCESS_DENIED as i32));
        let expected = listed_parent(pid);
        assert!(expected.is_some());
        assert_eq!(parent(pid).unwrap(), expected);
    }
}
