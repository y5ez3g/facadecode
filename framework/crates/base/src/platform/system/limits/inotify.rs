//! Reports the account's inotify instance limit when Linux refuses another instance. Counts the
//! account's visible inotify file descriptors.

use std::fs;
use std::io;
use std::os::fd::{FromRawFd, OwnedFd};

/// Returns the account's inotify limit when the kernel refuses another instance (START-44, START-46).
pub fn exhausted_inotify_limit() -> Option<u32> {
    if !inotify_emfile() {
        return None;
    }
    // EMFILE also means this process ran out of file descriptors. Test an ordinary descriptor,
    // then repeat the probe with that descriptor closed in case an inotify slot was just freed.
    drop(fs::File::open("/dev/null").ok()?);
    if !inotify_emfile() {
        return None;
    }
    fs::read_to_string("/proc/sys/fs/inotify/max_user_instances")
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn inotify_emfile() -> bool {
    // SAFETY: inotify_init1 accepts these flags and gives the caller ownership of a successful fd.
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    if fd < 0 {
        return io::Error::last_os_error().raw_os_error() == Some(libc::EMFILE);
    }
    // SAFETY: this file descriptor was just opened successfully and has no other owner.
    drop(unsafe { OwnedFd::from_raw_fd(fd) });
    false
}

/// Counts visible inotify descriptors for this account. Duplicated descriptors and processes whose
/// descriptors cannot be read can make this count differ from the kernel's instance count.
pub fn visible_inotify_descriptors() -> Option<usize> {
    // SAFETY: geteuid takes no arguments and does not access memory through the caller.
    let uid = unsafe { libc::geteuid() };
    let mut count = 0;
    for process in fs::read_dir("/proc").ok()?.flatten() {
        if !process
            .file_name()
            .as_encoded_bytes()
            .iter()
            .all(u8::is_ascii_digit)
        {
            continue;
        }
        let path = process.path();
        let Ok(status) = fs::read(path.join("status")) else {
            continue;
        };
        if effective_uid(&status) != Some(uid) {
            continue;
        }
        let Ok(descriptors) = fs::read_dir(path.join("fd")) else {
            continue;
        };
        count += descriptors
            .flatten()
            .filter_map(|fd| fs::read_link(fd.path()).ok())
            .filter(|target| {
                matches!(
                    target.as_os_str().as_encoded_bytes(),
                    b"anon_inode:inotify" | b"anon_inode:[inotify]"
                )
            })
            .count();
    }
    Some(count)
}

fn effective_uid(status: &[u8]) -> Option<libc::uid_t> {
    let uids = status
        .split(|&byte| byte == b'\n')
        .find_map(|line| line.strip_prefix(b"Uid:"))?;
    std::str::from_utf8(uids)
        .ok()?
        .split_ascii_whitespace()
        .nth(1)?
        .parse()
        .ok()
}
