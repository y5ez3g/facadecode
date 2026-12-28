//! Processes on macOS. A process's birth is its start time in the kernel's record of it, in seconds
//! and microseconds since 1970. Its end comes from a kqueue.

use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use nix::sys::signal::Signal;

use super::{Presence, ProcessSnapshot, Watch, identities_in, presence};
use crate::model::process::ProcessIdentity;

/// A kqueue without the exit event leaves the process's record to tell.
pub(super) const NO_EVENT_MEANS_RUNNING: bool = false;

/// The size of `struct kinfo_proc` from `<sys/sysctl.h>` for 64-bit processes, and where its
/// fields read here lie: `kp_proc.p_un.__p_starttime` (seconds, then microseconds),
/// `kp_proc.p_flag`, `kp_proc.p_stat`, `kp_proc.p_pid`, `kp_eproc.e_ppid` and
/// `kp_eproc.e_pgid`. They are the macOS 11+ arm64 and x86_64 layout, which a test checks on
/// the machine it runs on.
const KINFO_PROC_BYTES: usize = 648;
const START_SECONDS_AT: usize = 0;
const START_MICROS_AT: usize = 8;
const FLAGS_AT: usize = 32;
const STATE_AT: usize = 36;
const PID_AT: usize = 40;
const PARENT_AT: usize = 560;
const GROUP_AT: usize = 564;
/// `p_stat` of a process that exited and waits to be reaped.
const ZOMBIE: u8 = 5;
/// `P_WEXIT` from `<sys/proc.h>`: the kernel has begun the process's exit.
const WORKING_ON_EXIT: u32 = 0x00002000;

/// Asks `sysctl` for `name`, which writes at most `size` bytes at `into`; returns how many it
/// wrote.
///
/// # Safety
///
/// `into` must point at `size` writable bytes.
unsafe fn sysctl(
    name: &mut [libc::c_int],
    into: *mut libc::c_void,
    size: usize,
) -> io::Result<usize> {
    let mut written = size;
    let length = name.len() as libc::c_uint;
    let null = std::ptr::null_mut();
    // SAFETY: the caller's promise; sysctl writes at most `written` bytes and stores how many.
    let result = unsafe { libc::sysctl(name.as_mut_ptr(), length, into, &mut written, null, 0) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(written)
}

/// The kernel's record of a process, from `sysctl(KERN_PROC_PID)`. Unlike `proc_pidinfo`, it
/// still finds a process that exited and waits to be reaped.
struct Record([u64; KINFO_PROC_BYTES / 8]);

impl Record {
    /// The record for ID `pid`; None where no process has it. [`Record::of`] checks it is
    /// that process's.
    fn read(pid: u32) -> io::Result<Option<Record>> {
        // u64 elements keep the record aligned for its fields.
        let mut words = [0u64; KINFO_PROC_BYTES / 8];
        let mut name = [
            libc::CTL_KERN,
            libc::KERN_PROC,
            libc::KERN_PROC_PID,
            pid as libc::c_int,
        ];
        // SAFETY: `words` holds KINFO_PROC_BYTES bytes.
        let size = unsafe { sysctl(&mut name, words.as_mut_ptr().cast(), KINFO_PROC_BYTES) }?;
        match size {
            0 => Ok(None),
            KINFO_PROC_BYTES => Ok(Some(Record(words))),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("sysctl returned {size} bytes for process {pid}"),
            )),
        }
    }

    /// The record, where it is process `pid`'s.
    fn of(self, pid: u32) -> io::Result<Record> {
        if self.i32_at(PID_AT) == pid as i32 {
            return Ok(self);
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("sysctl returned a different process for {pid}"),
        ))
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: the record is KINFO_PROC_BYTES initialized bytes.
        unsafe { std::slice::from_raw_parts(self.0.as_ptr().cast::<u8>(), KINFO_PROC_BYTES) }
    }

    fn i32_at(&self, at: usize) -> i32 {
        let bytes = self.bytes()[at..at + 4].try_into().expect("four bytes");
        i32::from_ne_bytes(bytes)
    }

    fn snapshot(&self) -> ProcessSnapshot {
        let seconds = self.bytes()[START_SECONDS_AT..START_SECONDS_AT + 8].try_into();
        let seconds = i64::from_ne_bytes(seconds.expect("eight bytes"));
        let micros = self.i32_at(START_MICROS_AT);
        ProcessSnapshot {
            birth: format!("{seconds}.{micros:06}"),
            group: self.i32_at(GROUP_AT),
            exited: Some(self.bytes()[STATE_AT] == ZOMBIE),
        }
    }
}

/// Process `pid`'s record, checked to be its own.
fn checked(pid: u32) -> io::Result<Option<Record>> {
    Record::read(pid)?.map(|record| record.of(pid)).transpose()
}

pub(super) fn snapshot(pid: u32) -> io::Result<Option<ProcessSnapshot>> {
    Ok(checked(pid)?.map(|record| record.snapshot()))
}

#[allow(
    deprecated,
    reason = "One Mach timebase query needs no additional dependency"
)]
pub(super) fn cpu_time(identity: &ProcessIdentity) -> io::Result<Option<Duration>> {
    super::while_same(identity, || {
        let mut task = std::mem::MaybeUninit::<libc::proc_taskinfo>::uninit();
        let bytes = std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
        // SAFETY: the buffer is writable and holds one proc_taskinfo.
        let read = unsafe {
            libc::proc_pidinfo(
                identity.pid as libc::c_int,
                libc::PROC_PIDTASKINFO,
                0,
                task.as_mut_ptr().cast(),
                bytes,
            )
        };
        if read != bytes {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: proc_pidinfo reported writing the whole structure.
        let task = unsafe { task.assume_init() };
        let mut timebase = libc::mach_timebase_info { numer: 0, denom: 0 };
        // SAFETY: timebase is writable for one mach_timebase_info.
        let read = unsafe { libc::mach_timebase_info(&mut timebase) };
        if read != libc::KERN_SUCCESS || timebase.denom == 0 {
            return Err(io::Error::other("could not read the Mach timebase"));
        }
        let ticks = u128::from(task.pti_total_user) + u128::from(task.pti_total_system);
        let nanos = ticks * u128::from(timebase.numer) / u128::from(timebase.denom);
        Ok(Duration::from_nanos(
            u64::try_from(nanos).unwrap_or(u64::MAX),
        ))
    })
}

pub(super) fn started_at(birth: &str) -> Option<SystemTime> {
    let (seconds, micros) = birth.split_once('.')?;
    let micros = micros.parse::<u32>().ok()?;
    if micros >= 1_000_000 {
        return None;
    }
    SystemTime::UNIX_EPOCH.checked_add(Duration::new(seconds.parse().ok()?, micros * 1_000))
}

pub(super) fn parent(pid: u32) -> io::Result<Option<u32>> {
    Ok(checked(pid)?.map(|record| record.i32_at(PARENT_AT) as u32))
}

pub(super) fn executable(pid: u32) -> io::Result<Option<PathBuf>> {
    use std::os::unix::ffi::OsStrExt;

    let mut buffer = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: proc_pidpath writes at most the supplied size to the buffer.
    let written = unsafe {
        libc::proc_pidpath(
            pid as libc::c_int,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
        )
    };
    if written <= 0 {
        let error = io::Error::last_os_error();
        return match Record::read(pid)? {
            None => Ok(None),
            Some(_) => Err(error),
        };
    }
    let path = buffer[..written as usize]
        .split(|&byte| byte == 0)
        .next()
        .unwrap_or_default();
    Ok(Some(PathBuf::from(std::ffi::OsStr::from_bytes(path))))
}

/// The environment's entries the process started with, from `sysctl(KERN_PROCARGS2)`.
pub(super) fn environment(pid: u32) -> io::Result<Vec<Vec<u8>>> {
    let mut most: libc::c_int = 0;
    let mut argmax = [libc::CTL_KERN, libc::KERN_ARGMAX];
    // SAFETY: `most` is one c_int.
    unsafe {
        sysctl(
            &mut argmax,
            (&raw mut most).cast(),
            size_of::<libc::c_int>(),
        )
    }?;
    let mut buffer = vec![0u8; usize::try_from(most).unwrap_or(0)];
    let mut procargs = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
    // SAFETY: the buffer holds its length in bytes.
    let size = unsafe { sysctl(&mut procargs, buffer.as_mut_ptr().cast(), buffer.len()) }?;
    buffer.truncate(size);
    let unreadable = || {
        let why = format!("unreadable arguments of process {pid}");
        io::Error::new(io::ErrorKind::InvalidData, why)
    };
    super::procargs_environment(&buffer).ok_or_else(unreadable)
}

/// `kern.boottime`: when the machine started.
pub(super) fn boot_time() -> Option<SystemTime> {
    // SAFETY: an all-zero timeval is valid.
    let mut boot: libc::timeval = unsafe { std::mem::zeroed() };
    let mut name = [libc::CTL_KERN, libc::KERN_BOOTTIME];
    let size = size_of::<libc::timeval>();
    // SAFETY: `boot` is one timeval.
    unsafe { sysctl(&mut name, (&raw mut boot).cast(), size) }.ok()?;
    let since_epoch =
        || Duration::from_secs(boot.tv_sec as u64) + Duration::from_micros(boot.tv_usec as u64);
    (boot.tv_sec > 0).then(|| SystemTime::UNIX_EPOCH + since_epoch())
}

pub(super) fn group_members(group: i32) -> io::Result<Vec<ProcessIdentity>> {
    Ok(identities_in(group, group_pids(group)?.into_iter()))
}

fn group_pids(group: i32) -> io::Result<Vec<u32>> {
    let mut pids: Vec<libc::pid_t> = vec![0; 256];
    let listed = loop {
        let size = (pids.len() * size_of::<libc::pid_t>()) as libc::c_int;
        // SAFETY: proc_listpgrppids writes at most `size` bytes of process IDs and returns how
        // many it wrote.
        let count = unsafe { libc::proc_listpgrppids(group, pids.as_mut_ptr().cast(), size) };
        let Ok(count) = usize::try_from(count) else {
            return Err(io::Error::last_os_error());
        };
        if count < pids.len() {
            break count;
        }
        pids.resize(pids.len() * 2, 0);
    };
    pids.truncate(listed);
    Ok(pids
        .into_iter()
        .filter(|&pid| pid > 0)
        .map(|pid| pid as u32)
        .collect())
}

/// Confirms the kernel listed the original leader and the other members have exited.
pub(super) fn group_has_no_signal_recipient(
    group: i32,
    leader: &ProcessIdentity,
) -> io::Result<bool> {
    if !leader_exiting(group, leader)? {
        return Ok(false);
    }
    let pids = group_pids(group)?;
    // An empty list can also mean macOS refused the query.
    if !pids.contains(&leader.pid) {
        return Ok(false);
    }
    for pid in pids.into_iter().filter(|&pid| pid != leader.pid) {
        if let Some(member) = snapshot(pid)?
            && (member.group != group || member.exited != Some(true))
        {
            return Ok(false);
        }
    }
    leader_exiting(group, leader)
}

/// Whether `leader` still leads `group` and is exiting, when it takes no signal any more. Its
/// exit may wait for PTY output nobody read, which closing a removed run's master lets go. XNU
/// sets `P_WEXIT` before every thread has ended, so presence and exits require their own
/// evidence.
pub(super) fn leader_exiting(group: i32, leader: &ProcessIdentity) -> io::Result<bool> {
    let Some(record) = checked(leader.pid)? else {
        return Ok(false);
    };
    let found = record.snapshot();
    let exiting = record.i32_at(FLAGS_AT) as u32 & WORKING_ON_EXIT != 0;
    let same = found.birth == leader.birth && found.group == group;
    Ok(same && (exiting || found.exited == Some(true)))
}

#[cfg(test)]
pub(super) fn check_record_ids(pid: u32) {
    let record = Record::read(pid).unwrap().unwrap();
    // SAFETY: these process-ID queries have no preconditions.
    assert_eq!(record.i32_at(PID_AT), unsafe { libc::getpid() });
    // SAFETY: getppid has no preconditions.
    assert_eq!(record.i32_at(PARENT_AT), unsafe { libc::getppid() });
    // SAFETY: getpgrp has no preconditions.
    assert_eq!(record.i32_at(GROUP_AT), unsafe { libc::getpgrp() });
    assert_eq!(
        record.of(pid.wrapping_add(1)).err().map(|err| err.kind()),
        Some(io::ErrorKind::InvalidData)
    );
}

/// A kqueue that reports the exit of the process `identity`, after checking its birth value
/// before and after the registration, which may have found a later process with the same ID.
pub(super) fn watch(identity: &ProcessIdentity) -> io::Result<Watch> {
    if presence(identity)? == Presence::Ended {
        return Ok(Watch::Ended);
    }
    // SAFETY: kqueue takes no arguments and returns a new descriptor, which a forked child does
    // not inherit.
    let queue = unsafe { libc::kqueue() };
    if queue < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the kernel just made the descriptor; nothing else owns it.
    let queue = unsafe { OwnedFd::from_raw_fd(queue) };
    if let Err(failure) = register_exit(&queue, identity.pid) {
        if failure.raw_os_error() == Some(libc::ESRCH) {
            return Ok(Watch::Ended);
        }
        return Err(failure);
    }
    if presence(identity)? == Presence::Ended {
        return Ok(Watch::Ended);
    }
    Ok(Watch::Event(queue))
}

/// Asks `queue` to report process `pid`'s exit, once.
fn register_exit(queue: &OwnedFd, pid: u32) -> io::Result<()> {
    let exit = libc::kevent {
        ident: pid as libc::uintptr_t,
        filter: libc::EVFILT_PROC,
        flags: libc::EV_ADD | libc::EV_ONESHOT,
        fflags: libc::NOTE_EXIT,
        data: 0,
        udata: std::ptr::null_mut(),
    };
    let (no_events, no_timeout) = (std::ptr::null_mut(), std::ptr::null());
    // SAFETY: kevent reads one change and writes no events.
    let added = unsafe { libc::kevent(queue.as_raw_fd(), &exit, 1, no_events, 0, no_timeout) };
    if added < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// A kqueue cannot signal: the signal goes to the ID after a birth check.
pub(super) fn signal(
    _event: Option<BorrowedFd<'_>>,
    identity: &ProcessIdentity,
    signal: Signal,
) -> io::Result<bool> {
    super::signal_checked(identity, signal)
}
