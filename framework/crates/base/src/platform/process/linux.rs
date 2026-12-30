//! Processes on Linux. A process's birth is its start time in `/proc/<pid>/stat`, in clock ticks
//! since the machine started. Its end comes from a process descriptor or, on a system without them,
//! from the same file.

use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use nix::errno::Errno;
use nix::sys::signal::Signal;

use super::{Presence, ProcessSnapshot, Watch, identities_in, presence};
use crate::model::process::ProcessIdentity;

/// A process descriptor that is not readable yet belongs to a process that still runs.
pub(super) const NO_EVENT_MEANS_RUNNING: bool = true;

/// Whether this process watches others by process descriptor, chosen once, by the first watch.
static PROCESS_DESCRIPTORS: OnceLock<bool> = OnceLock::new();

/// A `/proc/<pid>/stat` line, split after the command name, which may itself hold spaces and
/// parentheses.
pub(super) struct Stat<'a>(Vec<&'a str>);

impl<'a> Stat<'a> {
    pub(super) fn parse(line: &'a str) -> Option<Stat<'a>> {
        let after_name = line.get(line.rfind(')')? + 1..)?;
        Some(Stat(after_name.split_whitespace().collect()))
    }

    /// Field `number`, as proc(5) numbers them from 1, the process ID; the state is field 3.
    fn field(&self, number: usize) -> Option<&'a str> {
        self.0.get(number - 3).copied()
    }

    /// The parent, field 4.
    pub(super) fn parent(&self) -> Option<u32> {
        self.field(4)?.parse().ok()
    }

    /// The state (field 3), the group (5), the thread count (20) and the start time, the birth
    /// (22). A leader in state Z or X has ended all through only as the one thread left; with
    /// other threads, it runs; a count of zero, or none, tells nothing.
    pub(super) fn snapshot(&self) -> Option<ProcessSnapshot> {
        let state = self.field(3)?.chars().next()?;
        let group = self.field(5)?.parse().ok()?;
        let threads = self.field(20).and_then(|count| count.parse::<i64>().ok());
        let birth = self
            .field(22)
            .filter(|start| start.parse::<u64>().is_ok())?;
        let exited = match threads {
            _ if !matches!(state, 'Z' | 'X') => Some(false),
            Some(1) => Some(true),
            Some(count) if count > 1 => Some(false),
            _ => None,
        };
        Some(ProcessSnapshot {
            birth: birth.to_string(),
            group,
            exited,
        })
    }
}

/// `/proc/<pid>/<file>`; None where no process has that ID.
fn read(pid: u32, file: &str) -> io::Result<Option<String>> {
    match std::fs::read_to_string(format!("/proc/{pid}/{file}")) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) if err.raw_os_error() == Some(libc::ESRCH) => Ok(None),
        Err(err) => Err(err),
    }
}

/// What `take` reads from process `pid`'s stat line; None where no process has that ID.
fn from_stat<T>(pid: u32, take: impl FnOnce(&Stat) -> Option<T>) -> io::Result<Option<T>> {
    let Some(line) = read(pid, "stat")? else {
        return Ok(None);
    };
    let taken = Stat::parse(&line).and_then(|stat| take(&stat));
    let unreadable = format!("unreadable /proc/{pid}/stat");
    taken
        .map(Some)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, unreadable))
}

pub(super) fn snapshot(pid: u32) -> io::Result<Option<ProcessSnapshot>> {
    from_stat(pid, |stat| stat.snapshot())
}

pub(super) fn cpu_time(identity: &ProcessIdentity) -> io::Result<Option<Duration>> {
    let read = from_stat(identity.pid, |stat| {
        // The counters for user time and system time in proc(5).
        let user = stat.field(14)?.parse::<u64>().ok()?;
        let system = stat.field(15)?.parse::<u64>().ok()?;
        Some((
            stat.field(22)? == identity.birth,
            user.saturating_add(system),
        ))
    })?;
    Ok(read
        .filter(|(same, _)| *same)
        .and_then(|(_, ticks)| ticks_as_duration(ticks)))
}

pub(super) fn parent(pid: u32) -> io::Result<Option<u32>> {
    from_stat(pid, |stat| stat.parent())
}

pub(super) fn executable(pid: u32) -> io::Result<Option<PathBuf>> {
    match std::fs::read_link(format!("/proc/{pid}/exe")) {
        Ok(path) => Ok(Some(path)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// The entries of `/proc/<pid>/environ`, the environment the process started with.
pub(super) fn environment(pid: u32) -> io::Result<Vec<Vec<u8>>> {
    let environ = std::fs::read(format!("/proc/{pid}/environ"))?;
    let entries = environ.split(|&byte| byte == 0);
    Ok(entries
        .filter(|entry| !entry.is_empty())
        .map(<[u8]>::to_vec)
        .collect())
}

/// `btime` in `/proc/stat`: when the machine started, in seconds since the epoch.
pub(super) fn boot_time() -> Option<SystemTime> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let btime = stat.lines().find_map(|line| line.strip_prefix("btime "))?;
    let seconds = btime.trim().parse().ok()?;
    Some(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
}

fn ticks_as_duration(ticks: u64) -> Option<Duration> {
    // SAFETY: sysconf takes a configuration name and does not use pointers.
    let frequency = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    let frequency = u64::try_from(frequency).ok().filter(|&rate| rate > 0)?;
    Some(
        Duration::from_secs(ticks / frequency)
            + Duration::from_nanos(ticks % frequency * 1_000_000_000 / frequency),
    )
}

pub(super) fn started_at(birth: &str) -> Option<SystemTime> {
    let start = ticks_as_duration(birth.parse().ok()?)?;
    // /proc/stat reports boot time only to the second. The boot clock preserves the
    // resolution of the process's start ticks and includes time spent suspended.
    let mut clock = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let now = SystemTime::now();
    // SAFETY: clock is writable for one timespec and CLOCK_BOOTTIME is a Linux clock.
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut clock) } != 0 {
        return None;
    }
    let uptime = Duration::new(
        clock.tv_sec.try_into().ok()?,
        clock.tv_nsec.try_into().ok()?,
    );
    now.checked_sub(uptime.checked_sub(start)?)
}

pub(super) fn group_members(group: i32) -> io::Result<Vec<ProcessIdentity>> {
    let listing = std::fs::read_dir("/proc")?.flatten();
    let pids = listing.filter_map(|entry| entry.file_name().to_str()?.parse().ok());
    Ok(identities_in(group, pids))
}

/// Whether the exited leader is the only process left in its group.
pub(super) fn group_has_no_signal_recipient(
    group: i32,
    leader: &ProcessIdentity,
) -> io::Result<bool> {
    let found = snapshot(leader.pid)?;
    let exited = found.is_some_and(|found| {
        found.birth == leader.birth && found.group == group && found.exited == Some(true)
    });
    Ok(exited && group_members(group)?.iter().all(|member| member == leader))
}

pub(super) fn watch(identity: &ProcessIdentity) -> io::Result<Watch> {
    let watch = if uses_process_descriptors() {
        watch_from_pidfd_open(pidfd_open(identity.pid))?
    } else {
        Watch::Proc
    };
    // A descriptor opened by ID may be a later process's: its birth value decides.
    if matches!(watch, Watch::Ended) || presence(identity)? == Presence::Ended {
        return Ok(Watch::Ended);
    }
    Ok(watch)
}

/// How a process is watched, by what `pidfd_open` gave for its ID: by its descriptor; through
/// `/proc` where the kernel said `EINVAL`, as for a process just released before its ID is
/// free, which the birth check then finds ended; not at all where `ESRCH` says no process has
/// the ID. Any other failure is the caller's.
pub(super) fn watch_from_pidfd_open(opened: io::Result<OwnedFd>) -> io::Result<Watch> {
    let failure = match opened {
        Ok(descriptor) => return Ok(Watch::Event(descriptor)),
        Err(failure) => failure,
    };
    match failure.raw_os_error() {
        Some(libc::ESRCH) => Ok(Watch::Ended),
        Some(libc::EINVAL) => Ok(Watch::Proc),
        _ => Err(failure),
    }
}

fn uses_process_descriptors() -> bool {
    *PROCESS_DESCRIPTORS
        .get_or_init(|| probe_selects_descriptors(pidfd_open(std::process::id())).unwrap_or(false))
}

/// Whether a probe, opening a process descriptor for this process, chooses process
/// descriptors: success does; `ENOSYS` or `EPERM` chooses reading `/proc`; any other failure is
/// returned.
pub(super) fn probe_selects_descriptors(probe: io::Result<OwnedFd>) -> io::Result<bool> {
    let Err(failure) = probe else {
        return Ok(true);
    };
    match failure.raw_os_error() {
        Some(libc::ENOSYS | libc::EPERM) => Ok(false),
        _ => Err(failure),
    }
}

/// A new process descriptor for `pid`, close-on-exec.
fn pidfd_open(pid: u32) -> io::Result<OwnedFd> {
    // SAFETY: pidfd_open takes a process ID and flags and returns a new descriptor.
    let opened = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
    let fd = Errno::result(opened)?;
    // SAFETY: the kernel just made the descriptor; nothing else owns it.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

/// Sends `signal` through the process descriptor `event` where there is one; else to the ID,
/// after a birth check.
pub(super) fn signal(
    event: Option<BorrowedFd<'_>>,
    identity: &ProcessIdentity,
    signal: Signal,
) -> io::Result<bool> {
    let Some(event) = event else {
        return super::signal_checked(identity, signal);
    };
    // SAFETY: pidfd_send_signal takes a process descriptor the caller holds, a signal, no info
    // and no flags.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            event.as_raw_fd(),
            signal as libc::c_int,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    match Errno::result(sent) {
        Ok(_) => Ok(true),
        Err(Errno::ESRCH) => Ok(false),
        Err(err) => Err(err.into()),
    }
}
