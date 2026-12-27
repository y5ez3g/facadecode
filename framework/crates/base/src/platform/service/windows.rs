//! The services on Windows: their home, locks, start and the checks on each side of their link.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, PipeReader, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{
    AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, IntoRawHandle, OwnedHandle,
};
use std::os::windows::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_LOCK_VIOLATION, GetHandleInformation, HANDLE,
    HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{
    LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx,
};
use windows_sys::Win32::System::Console::{
    GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
};
use windows_sys::Win32::System::IO::OVERLAPPED;
use windows_sys::Win32::System::Pipes::{
    GetNamedPipeClientProcessId, GetNamedPipeServerProcessId, PeekNamedPipe,
};
use windows_sys::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DETACHED_PROCESS,
    DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
    GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute, WaitForSingleObject,
};

use super::{Candidate, Locked, STARTUP_CHANNEL, Service, StartupChannel, StartupReport};
use crate::platform::socket_paths::ClientSocket;
use crate::platform::startup::{self, Attempt};
use crate::platform::unix_process::{birth, fork_lock, own_identity};
use crate::process::ProcessIdentity;

/// How often a start's channel is checked for its report.
const REPORT_CHECK_INTERVAL: Duration = Duration::from_millis(10);

/// Makes the home and its `framework/` and `framework/logs/` where they are missing, and returns `framework/`.
/// They inherit their folders' access lists.
pub fn create_private_home() -> anyhow::Result<PathBuf> {
    make_private_home(&crate::paths::facade_home()?)
}

/// See [`create_private_home`]; for `home`, whatever this process's `FACADE_HOME` is.
fn make_private_home(home: &Path) -> anyhow::Result<PathBuf> {
    let framework = home.join("framework");
    std::fs::create_dir_all(framework.join("logs"))?;
    Ok(framework)
}

/// Takes `service`'s lock without waiting (`LockFileEx`). Where this process gets it, writes this
/// process's identity into the lock file as one JSON line, and holds the lock until this process
/// exits.
///
/// The lock is on one byte far past the record, so that others can read the record meanwhile: a
/// Windows lock keeps every other handle from reading what it covers.
pub fn lock_home(framework: &Path, service: Service) -> anyhow::Result<Locked> {
    let path = framework.join(service.lock_name());
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)?;
    if !try_service_lock(&file)
        .map_err(|error| anyhow::anyhow!("could not lock {}: {error}", path.display()))?
    {
        return Ok(Locked::Contended);
    }
    let mut record = serde_json::to_vec(&own_identity()?)?;
    record.push(b'\n');
    file.set_len(0)?;
    file.write_all(&record)?;
    file.sync_data()?;
    // Never let go here: the system lets go of the lock when this process ends, after every task
    // that writes the home's files.
    std::mem::forget(file);
    Ok(Locked::Held)
}

fn try_service_lock(file: &File) -> io::Result<bool> {
    // SAFETY: an all-zero OVERLAPPED is valid; it gives the lock's offset.
    let mut at: OVERLAPPED = unsafe { std::mem::zeroed() };
    at.Anonymous.Anonymous.OffsetHigh = u32::MAX;
    let flags = LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY;
    // SAFETY: the file is open and `at` outlives the call, which does not wait.
    if unsafe { LockFileEx(file.as_raw_handle(), flags, 0, 1, 0, &mut at) } == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_LOCK_VIOLATION as i32) {
            return Ok(false);
        }
        return Err(error);
    }
    Ok(true)
}

pub(super) fn try_lock_unowned(folder: &Path, service: Service) -> anyhow::Result<Option<File>> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    };

    let path = folder.join(service.lock_name());
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)?;
    let meta = file.metadata()?;
    anyhow::ensure!(
        meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "cannot use {} as a service lock",
        path.display()
    );
    Ok(try_service_lock(&file)?.then_some(file))
}

/// The identity in `service`'s lock file; None where the file is missing, empty or incomplete.
pub fn lock_record(framework: &Path, service: Service) -> io::Result<Option<ProcessIdentity>> {
    let mut file = match File::open(framework.join(service.lock_name())) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        opened => opened?,
    };
    let mut text = Vec::new();
    file.read_to_end(&mut text)?;
    Ok(serde_json::from_slice(&text).ok())
}

/// Points this process's standard error at `file`, appended to and made where it is missing.
pub fn redirect_stderr(file: &Path) -> io::Result<()> {
    static REBOUND_STDERR: Mutex<Option<OwnedHandle>> = Mutex::new(None);

    let log = OpenOptions::new().append(true).create(true).open(file)?;
    let _stderr = io::stderr().lock();
    let mut installed = REBOUND_STDERR.lock().unwrap();
    // SAFETY: these queries only read the process's standard handle slots.
    let (stderr, stdout) = unsafe {
        (
            GetStdHandle(STD_ERROR_HANDLE),
            GetStdHandle(STD_OUTPUT_HANDLE),
        )
    };
    // SAFETY: log remains open through the call and is retained on success.
    if unsafe { SetStdHandle(STD_ERROR_HANDLE, log.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if let Some(previous) = installed.replace(log.into())
        && (previous.as_raw_handle() != stderr || previous.as_raw_handle() == stdout)
    {
        // The previous handle can still be in use. Close only our displaced stderr-only handle.
        let _ = previous.into_raw_handle();
    }
    Ok(())
}

/// Starts `program`, a `facade.exe`, as `program <service> <words>` for the Facade home `home`:
/// detached, without a window, out of its starter's job where that job lets it leave, its output
/// appended to its log in that home, with a startup channel, inheriting those two handles alone. Its
/// `FACADE_HOME` is `home` as written, which its sockets are named after.
pub fn launch(
    service: Service,
    home: &Path,
    program: &Path,
    words: &[&str],
) -> anyhow::Result<Candidate> {
    launch_with_startup(service, home, program, words, None, None)
}

pub fn launch_with_startup(
    service: Service,
    home: &Path,
    program: &Path,
    words: &[&str],
    attempt: Option<&Attempt>,
    lease: Option<&File>,
) -> anyhow::Result<Candidate> {
    crate::perf_count!(
        match service {
            Service::Keeper => "spawn.keeper",
            Service::Daemon => "spawn.daemon",
        },
        1
    );
    let framework = make_private_home(home)?;
    let log_path = framework.join("logs").join(service.log_name());
    let log = OpenOptions::new()
        .append(true)
        .create(true)
        .open(log_path)?;
    let _forks = fork_lock();
    let (channel, their_end) = std::io::pipe()?;
    let lease = lease.map(File::try_clone).transpose()?;
    let inherited = [log.as_raw_handle(), their_end.as_raw_handle()]
        .into_iter()
        .chain(lease.as_ref().map(AsRawHandle::as_raw_handle))
        .collect::<Vec<_>>();
    for &handle in &inherited {
        // SAFETY: the handle is open; only its inheritance changes.
        if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
    }
    let mut line = quoted(&program.to_string_lossy());
    for word in [service.command()].iter().chain(words) {
        line.push(' ');
        line.push_str(&quoted(word));
    }
    let channel_value = (their_end.as_raw_handle() as usize).to_string();
    let lease_value = lease
        .as_ref()
        .map(|lease| (lease.as_raw_handle() as usize).to_string());
    let environment = environment_block(home, &channel_value, attempt, lease_value.as_deref());
    let child = spawn(program, &line, &environment, &inherited, &framework)?;
    drop(their_end);
    drop(log);
    Ok(Candidate {
        child,
        report: StartupReport {
            channel: Some(channel),
            received: Vec::new(),
        },
    })
}

/// Starts `program` with the command line `line` and the environment block `environment`:
/// detached, out of this process's job where that job lets it leave, its output on
/// `inherited[0]`, inheriting `inherited` alone.
///
/// It runs in the folder `folder`, which Windows then holds open for as long as the service runs:
/// the home's `framework/`, never the caller's folder.
fn spawn(
    program: &Path,
    line: &str,
    environment: &[u16],
    inherited: &[HANDLE],
    folder: &Path,
) -> io::Result<Child> {
    let mut size = 0usize;
    // SAFETY: a size query with no list.
    unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size) };
    let mut list_buffer = vec![0u64; size.div_ceil(8)];
    let list: LPPROC_THREAD_ATTRIBUTE_LIST = list_buffer.as_mut_ptr().cast();
    // SAFETY: the buffer holds `size` bytes, aligned.
    if unsafe { InitializeProcThreadAttributeList(list, 1, 0, &mut size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let list = AttributeList(list);
    // SAFETY: `inherited` outlives the list's use in CreateProcessW below.
    let updated = unsafe {
        UpdateProcThreadAttribute(
            list.0,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            inherited.as_ptr().cast(),
            size_of_val(inherited),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if updated == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: an all-zero STARTUPINFOEXW is valid; its size and fields are set below.
    let mut startup: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdOutput = inherited[0];
    startup.StartupInfo.hStdError = inherited[0];
    startup.lpAttributeList = list.0;
    let application: Vec<u16> = program.as_os_str().encode_wide().chain(Some(0)).collect();
    let folder: Vec<u16> = folder.as_os_str().encode_wide().chain(Some(0)).collect();
    let started = out_of_job(|breakaway| {
        let mut command: Vec<u16> = line.encode_utf16().chain(Some(0)).collect();
        // SAFETY: an all-zero PROCESS_INFORMATION is valid; CreateProcessW fills it.
        let mut started: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        let flags = DETACHED_PROCESS
            | CREATE_UNICODE_ENVIRONMENT
            | EXTENDED_STARTUPINFO_PRESENT
            | breakaway;
        // SAFETY: every string is NUL-terminated, the environment block ends with two NULs, and
        // every pointer outlives the call.
        let created = unsafe {
            CreateProcessW(
                application.as_ptr(),
                command.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
                flags,
                environment.as_ptr().cast(),
                folder.as_ptr(),
                &startup.StartupInfo,
                &mut started,
            )
        };
        if created == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(started)
    })?;
    // SAFETY: CreateProcessW made both handles, which nothing else owns.
    let (process, _thread) = unsafe {
        (
            OwnedHandle::from_raw_handle(started.hProcess),
            OwnedHandle::from_raw_handle(started.hThread),
        )
    };
    Ok(Child {
        pid: started.dwProcessId,
        process,
    })
}

/// Starts a service with `create` out of the job its starter is in, or in it where that job does
/// not let processes leave. Windows OpenSSH runs each session in a job that ends every process
/// still in it when the session closes, and a service woken over SSH must outlive that session.
/// Outside every job, CREATE_BREAKAWAY_FROM_JOB does nothing. In a job that does not let
/// processes leave, CreateProcessW refuses it with ERROR_ACCESS_DENIED, and the start is made
/// again without it. Any other failure, or a second refusal, is the start's.
fn out_of_job<T>(mut create: impl FnMut(PROCESS_CREATION_FLAGS) -> io::Result<T>) -> io::Result<T> {
    match create(CREATE_BREAKAWAY_FROM_JOB) {
        Err(error) if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => create(0),
        started => started,
    }
}

/// A process-thread attribute list, deleted when dropped.
struct AttributeList(LPPROC_THREAD_ATTRIBUTE_LIST);

impl Drop for AttributeList {
    fn drop(&mut self) {
        // SAFETY: the list was initialized, and is deleted once.
        unsafe { DeleteProcThreadAttributeList(self.0) };
    }
}

/// This process's environment for a service of `home` with the startup channel `channel`, as the
/// block `CreateProcessW` takes: sorted by name without regard to case, each `name=value` ending
/// with a NUL, and one NUL more at the end.
fn environment_block(
    home: &Path,
    channel: &str,
    attempt: Option<&Attempt>,
    lease: Option<&str>,
) -> Vec<u16> {
    let replaced = [
        "FACADE_HOME",
        STARTUP_CHANNEL,
        startup::GENERATION_ENV,
        startup::LEASE_ENV,
    ];
    let mut variables: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(name, _)| !replaced.iter().any(|key| name.eq_ignore_ascii_case(key)))
        .collect();
    variables.push(("FACADE_HOME".into(), home.into()));
    variables.push((STARTUP_CHANNEL.into(), channel.into()));
    if let Some(attempt) = attempt {
        variables.push((startup::GENERATION_ENV.into(), attempt.generation().into()));
    }
    if let Some(lease) = lease {
        variables.push((startup::LEASE_ENV.into(), lease.into()));
    }
    variables.sort_by_key(|(name, _)| name.to_string_lossy().to_uppercase());
    let mut block = Vec::new();
    for (name, value) in variables {
        block.extend(name.encode_wide());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

/// `arg` in double quotes, as programs read their command line: backslashes before a quote are
/// doubled, and a quote inside is escaped.
fn quoted(arg: &str) -> String {
    let mut quoted = String::from('"');
    let mut backslashes = 0;
    for c in arg.chars() {
        if c == '\\' {
            backslashes += 1;
        } else {
            if c == '"' {
                quoted.extend(std::iter::repeat_n('\\', backslashes + 1));
            }
            backslashes = 0;
        }
        quoted.push(c);
    }
    quoted.extend(std::iter::repeat_n('\\', backslashes));
    quoted.push('"');
    quoted
}

/// A started service's process, by its handle.
pub(super) struct Child {
    pid: u32,
    process: OwnedHandle,
}

impl Child {
    pub(super) fn id(&self) -> u32 {
        self.pid
    }

    /// Its exit status, where it has ended, without waiting.
    pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.wait_for(0)
    }

    /// Waits for it to end, and returns its exit status.
    pub(super) fn wait(&mut self) -> io::Result<ExitStatus> {
        self.wait_for(INFINITE)
            .map(|status| status.unwrap_or(ExitStatus::from_raw(0)))
    }

    pub(super) fn as_handle(&self) -> BorrowedHandle<'_> {
        self.process.as_handle()
    }

    fn wait_for(&self, millis: u32) -> io::Result<Option<ExitStatus>> {
        let handle = self.process.as_raw_handle();
        // SAFETY: the process handle is open.
        match unsafe { WaitForSingleObject(handle, millis) } {
            WAIT_OBJECT_0 => {}
            WAIT_TIMEOUT => return Ok(None),
            _ => return Err(io::Error::last_os_error()),
        }
        let mut code = 0u32;
        // SAFETY: as above; `code` is written.
        if unsafe { GetExitCodeProcess(handle, &mut code) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Some(ExitStatus::from_raw(code)))
    }
}

/// Checks that the process at the client end of `pipe` is this user's and holds `service`'s lock,
/// by its process ID and birth value. For the keeper. The pipe lets in this user's processes alone.
pub fn authenticate_client(
    pipe: BorrowedHandle<'_>,
    framework: &Path,
    service: Service,
) -> Result<ProcessIdentity, String> {
    let mut pid = 0u32;
    // SAFETY: the pipe is open; `pid` is written.
    if unsafe { GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut pid) } == 0 {
        let error = io::Error::last_os_error();
        return Err(format!("could not identify the peer: {error}"));
    }
    holder(pid, framework, service)
}

/// Takes the launcher's reservation reference before starting any thread.
pub fn take_startup_lease() -> Option<File> {
    let value = std::env::var(startup::LEASE_ENV).ok()?;
    if std::env::var(STARTUP_CHANNEL).is_ok_and(|channel| channel == value) {
        return None;
    }
    let handle = value.parse::<usize>().ok().filter(|&value| value != 0)? as HANDLE;
    // SAFETY: this checks the inherited handle and clears only its inheritance flag.
    if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) } == 0 {
        return None;
    }
    // SAFETY: the inherited startup reference is owned by this process alone.
    Some(unsafe { File::from_raw_handle(handle) })
}

impl StartupChannel {
    /// The startup channel the environment names, where this process was started with one. Call it
    /// before any thread starts. The handle is no longer inherited by this process's children.
    pub fn take() -> Option<StartupChannel> {
        let named = std::env::var(STARTUP_CHANNEL).ok()?;
        let handle = named.parse::<usize>().ok().filter(|&value| value != 0)? as HANDLE;
        let mut flags = 0u32;
        // SAFETY: GetHandleInformation only reads the handle's flags; it fails for one not open.
        if unsafe { GetHandleInformation(handle, &mut flags) } == 0 {
            return None;
        }
        // SAFETY: as above; only its inheritance changes.
        unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
        // SAFETY: the starting process passed this open handle for this process alone; nothing
        // else in it owns the handle.
        Some(StartupChannel(unsafe { File::from_raw_handle(handle) }))
    }
}

/// [`super::authenticate_server`] on Windows. `connect` checked the server's user already.
pub(super) fn server_identity(
    socket: &ClientSocket,
    framework: &Path,
    service: Service,
) -> Result<ProcessIdentity, String> {
    let mut pid = 0u32;
    // SAFETY: the pipe is open; `pid` is written.
    if unsafe { GetNamedPipeServerProcessId(socket.handle().as_raw_handle(), &mut pid) } == 0 {
        let error = io::Error::last_os_error();
        return Err(format!("could not identify the server: {error}"));
    }
    holder(pid, framework, service)
}

/// The identity in `service`'s lock file, where it names process `pid` by its ID and birth.
fn holder(pid: u32, framework: &Path, service: Service) -> Result<ProcessIdentity, String> {
    let holder = super::lock_record(framework, service).map_err(|err| err.to_string())?;
    let holds = |holder: &ProcessIdentity| {
        holder.pid == pid && birth(pid).ok().flatten().as_ref() == Some(&holder.birth)
    };
    match holder {
        Some(holder) if holds(&holder) => Ok(holder),
        _ => Err(format!(
            "process {pid} does not hold {}",
            service.lock_name()
        )),
    }
}

/// Whether `channel` has something to read, or has ended, before `deadline`. An anonymous pipe
/// has no wait of its own, so it is checked every [`REPORT_CHECK_INTERVAL`].
pub(super) fn readable_by(channel: &PipeReader, deadline: Instant) -> io::Result<bool> {
    loop {
        let mut available = 0u32;
        // SAFETY: the pipe is open; only `available` is written.
        let peeked = unsafe {
            PeekNamedPipe(
                channel.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut available,
                std::ptr::null_mut(),
            )
        };
        if peeked == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) {
                return Ok(true);
            }
            return Err(error);
        }
        if available > 0 {
            return Ok(true);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(false);
        }
        std::thread::sleep(left.min(REPORT_CHECK_INTERVAL));
    }
}

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtSuspendProcess(process: HANDLE) -> i32;
}

/// Suspends this process, as SIGSTOP does on Unix, until a test lets it go on.
pub(super) fn stop_self() {
    // SAFETY: suspends every thread of this process, this one too, until it is resumed.
    unsafe { NtSuspendProcess(GetCurrentProcess()) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows_sys::Win32::System::Threading::CreateEventW;

    /// Starts through `out_of_job` with a start that answers `answers` in turn, and returns the
    /// result with the flags each start was given.
    fn start(answers: Vec<io::Result<u32>>) -> (io::Result<u32>, Vec<PROCESS_CREATION_FLAGS>) {
        let mut answers = answers.into_iter();
        let mut given = Vec::new();
        let started = out_of_job(|flags| {
            given.push(flags);
            answers.next().expect("one answer for each start")
        });
        (started, given)
    }

    fn refused() -> io::Result<u32> {
        Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED as i32))
    }

    #[test]
    fn a_service_leaves_its_starter_s_job() {
        // An OpenSSH session's job lets processes leave and accepts the flag. So does a job whose
        // only limit is SILENT_BREAKAWAY_OK, and outside every job the flag does nothing.
        let (started, given) = start(vec![Ok(7)]);
        assert_eq!(started.unwrap(), 7);
        assert_eq!(given, [CREATE_BREAKAWAY_FROM_JOB]);
    }

    #[test]
    fn a_service_stays_in_a_job_that_does_not_let_it_leave() {
        let (started, given) = start(vec![refused(), Ok(7)]);
        assert_eq!(started.unwrap(), 7);
        assert_eq!(given, [CREATE_BREAKAWAY_FROM_JOB, 0]);
    }

    #[test]
    fn a_start_refused_for_another_reason_still_fails() {
        // Refused again without the flag: the program itself cannot be started.
        let (started, given) = start(vec![refused(), refused()]);
        let code = started.unwrap_err().raw_os_error();
        assert_eq!(code, Some(ERROR_ACCESS_DENIED as i32));
        assert_eq!(given, [CREATE_BREAKAWAY_FROM_JOB, 0]);
        // Any other failure is the start's at once.
        let missing = io::Error::from_raw_os_error(ERROR_FILE_NOT_FOUND as i32);
        let (started, given) = start(vec![Err(missing)]);
        let code = started.unwrap_err().raw_os_error();
        assert_eq!(code, Some(ERROR_FILE_NOT_FOUND as i32));
        assert_eq!(given, [CREATE_BREAKAWAY_FROM_JOB]);
    }

    #[test]
    fn releasing_a_service_closes_its_handle() {
        // SAFETY: creates an unnamed, signalled event with default security.
        let handle = unsafe { CreateEventW(std::ptr::null(), 1, 1, std::ptr::null()) };
        assert!(!handle.is_null());
        // SAFETY: this takes ownership of the event's only handle.
        let owned = unsafe { OwnedHandle::from_raw_handle(handle) };
        super::super::ServiceProcess(Child {
            pid: 0,
            process: owned,
        })
        .reap_in_background();
        let mut flags = 0;
        // SAFETY: the query permits invalid handle values and only writes to flags.
        assert_eq!(unsafe { GetHandleInformation(handle, &mut flags) }, 0);
        assert_eq!(
            io::Error::last_os_error().raw_os_error(),
            Some(windows_sys::Win32::Foundation::ERROR_INVALID_HANDLE as i32)
        );
    }
}
