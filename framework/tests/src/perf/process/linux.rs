use std::fs::{self, File};
use std::io::{self, Read};
use std::os::fd::BorrowedFd;

use nix::fcntl::{OFlag, open, openat};
use nix::sys::stat::Mode;

use super::{Process, Processes, Role};

pub(super) fn snapshot() -> io::Result<Processes> {
    let mut processes = Processes::new();
    let mut stat = Vec::with_capacity(512);
    let mut smaps = String::with_capacity(1024);
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok())
        else {
            continue;
        };
        processes.insert(
            pid,
            read_process(&entry.path(), &mut stat, &mut smaps).unwrap_or_default(),
        );
    }
    Ok(processes)
}

fn read_process(
    path: &std::path::Path,
    stat: &mut Vec<u8>,
    smaps: &mut String,
) -> io::Result<Process> {
    use std::os::fd::AsFd;

    // A /proc directory FD stays tied to this process even if its PID is reused between reads.
    let dir = open(
        path,
        OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
        Mode::empty(),
    )?;
    stat.clear();
    relative_file(dir.as_fd(), "stat")?.read_to_end(stat)?;
    let mut process = parse_stat(stat).ok_or_else(|| io::Error::other("invalid process stat"))?;
    smaps.clear();
    if let Ok(mut file) = relative_file(dir.as_fd(), "smaps_rollup")
        && file.read_to_string(smaps).is_ok()
    {
        process.memory_mb = super::super::platform::pss_mb(smaps);
    }
    Ok(process)
}

fn relative_file(dir: BorrowedFd<'_>, name: &str) -> io::Result<File> {
    Ok(openat(dir, name, OFlag::O_RDONLY | OFlag::O_CLOEXEC, Mode::empty())?.into())
}

pub(in crate::perf) fn clock_ticks() -> f64 {
    use std::sync::OnceLock;
    static TICKS: OnceLock<f64> = OnceLock::new();
    // SAFETY: sysconf reads the tick frequency for the running kernel.
    *TICKS.get_or_init(|| unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64)
}

pub(in crate::perf) fn cpu_seconds(pid: i32) -> f64 {
    fs::read(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| parse_stat(&stat)?.cpu_seconds)
        .unwrap_or(f64::NAN)
}

fn parse_stat(stat: &[u8]) -> Option<Process> {
    // The command field can have spaces, parentheses and non-UTF-8 bytes. The closing parenthesis
    // is the last one in the record. The fields after it start at field 3 (state).
    let open = stat.iter().position(|&byte| byte == b'(')?;
    let close = stat.iter().rposition(|&byte| byte == b')')?;
    let name = stat.get(open + 1..close)?;
    let mut fields = std::str::from_utf8(&stat[close + 1..])
        .ok()?
        .split_whitespace();
    let parent = fields.nth(1)?.parse().ok()?;
    let user: u64 = fields.nth(9)?.parse().ok()?;
    let system: u64 = fields.next()?.parse().ok()?;
    let threads = fields.nth(4)?.parse().ok()?;
    let started = fields.nth(1)?.parse().ok()?;
    let ticks = clock_ticks();
    Some(Process {
        parent,
        started: Some(started),
        role: Role::from_name(name),
        cpu_seconds: (ticks > 0.0).then(|| (user as f64 + system as f64) / ticks),
        threads: Some(threads),
        ..Process::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proc_stat_keeps_the_parent_cpu_and_identity_with_an_irregular_name() {
        let row = b"324 (some )\xff name) R 75 0 0 0 0 0 0 0 0 0 13 7 0 0 0 0 4 0 807 0";
        let process = parse_stat(row).unwrap();
        assert_eq!(process.parent, 75);
        assert_eq!(process.started, Some(807));
        assert_eq!(process.cpu_seconds, Some(20.0 / clock_ticks()));
        assert_eq!(process.threads, Some(4));
    }
}
