use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use windows_sys::Win32::Foundation::{ERROR_NO_MORE_FILES, FILETIME, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;

use super::super::platform::{memory_counters, process_times, with_process};
use super::{Process, Processes, Role};

const MIB: f64 = 1024.0 * 1024.0;

pub(in crate::perf) fn walk(mut visit: impl FnMut(&PROCESSENTRY32W)) -> io::Result<()> {
    // SAFETY: this asks for a process snapshot for the whole machine.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the successful call allocated this handle, which is closed by its owner.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    // SAFETY: plain data, with the required size defined before the first read.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of_val(&entry) as u32;
    // SAFETY: a valid snapshot and a correctly sized entry.
    if unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) } == 0 {
        return Err(io::Error::last_os_error());
    }
    loop {
        visit(&entry);
        // SAFETY: the same valid snapshot and entry.
        if unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) } == 0 {
            let error = io::Error::last_os_error();
            return match error.raw_os_error() {
                Some(code) if code == ERROR_NO_MORE_FILES as i32 => Ok(()),
                _ => Err(error),
            };
        }
    }
}

pub(in crate::perf) fn filetime_ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

pub(super) fn snapshot() -> io::Result<Processes> {
    let mut table = Processes::new();
    // SAFETY: FILETIME admits the zero representation.
    let mut captured: FILETIME = unsafe { std::mem::zeroed() };
    // SAFETY: the function fills one FILETIME.
    unsafe { GetSystemTimePreciseAsFileTime(&mut captured) };
    let captured = filetime_ticks(captured);
    walk(|entry| {
        let pid = entry.th32ProcessID as i32;
        if pid == 0 {
            return;
        }
        let end = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
        let process = Process {
            parent: entry.th32ParentProcessID as i32,
            role: Role::from_name(name.as_bytes()),
            threads: Some(entry.cntThreads as usize),
            ..Process::default()
        };
        // CPU and memory come from the same handle. If PID reuse changed the process since the
        // Toolhelp snapshot, its newer creation time cannot describe this row.
        let process = with_process(pid, |handle| {
            let (started, cpu_seconds) = process_times(handle)?;
            if started > captured {
                return None;
            }
            let memory = memory_counters(handle);
            Some(Process {
                started: Some(started),
                cpu_seconds: Some(cpu_seconds),
                memory_mb: memory
                    .as_ref()
                    .map(|c| c.PrivateWorkingSetSize as f64 / MIB),
                commit_mb: memory.as_ref().map(|c| c.PrivateUsage as f64 / MIB),
                ..process
            })
        })
        .unwrap_or(process);
        table.insert(pid, process);
    })?;
    Ok(table)
}
