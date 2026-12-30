//! Detects daemon exits on Windows and handles requests to kill a daemon that stops sending pings.
//! When available, a wait completion packet reports the daemon's exit to the completion port.

use std::io;
use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle};

use facade_base::process::{Observed, ProcessIdentity, ProcessObservation, WaitPacket};
use facade_base::service::ServiceProcess;
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, PROCESS_TERMINATE, TerminateProcess,
};

use super::port::Port;
use crate::log::log;

/// The exit code of a daemon ended for its silence.
const KILLED_CODE: u32 = 1;

/// How the keeper will notice the daemon's end.
pub(crate) enum DaemonWatch {
    /// A wait packet that signals the daemon's exit on the completion port under `key`.
    Packet {
        /// The wait, let go of before the process.
        _packet: WaitPacket,
        key: usize,
        /// The process, with the access a wait and its exit code need.
        handle: OwnedHandle,
    },
    /// Pings are the only sign that the daemon is alive when the keeper cannot watch for its exit.
    Pings,
}

impl DaemonWatch {
    /// Watches a daemon the keeper just started.
    pub(super) fn started(daemon: &ServiceProcess, port: &mut Port) -> io::Result<DaemonWatch> {
        DaemonWatch::arm(daemon.as_handle().try_clone_to_owned()?, port)
    }

    /// Watches a daemon the keeper did not start. Returns `None` if the daemon has already exited.
    pub(super) fn observe(daemon: &ProcessIdentity, port: &mut Port) -> Option<DaemonWatch> {
        let watch = match ProcessObservation::open(daemon) {
            Ok(Observed::Ended) => return None,
            Ok(Observed::Watching(watch)) => watch
                .as_handle()
                .try_clone_to_owned()
                .and_then(|handle| DaemonWatch::arm(handle, port)),
            Err(err) => Err(err),
        };
        Some(watch.unwrap_or_else(|err| {
            log(
                "warn",
                &format!(
                    "daemon {}: cannot watch its end ({err}); only its pings show it lives",
                    daemon.pid
                ),
            );
            DaemonWatch::Pings
        }))
    }

    /// Arms the wait for the end of the process `handle` under a new key.
    fn arm(handle: OwnedHandle, port: &mut Port) -> io::Result<DaemonWatch> {
        let key = port.key();
        let packet = WaitPacket::arm(port.handle(), handle.as_handle(), key)?;
        Ok(DaemonWatch::Packet {
            _packet: packet,
            key,
            handle,
        })
    }

    /// Whether `completed` matches the completion key for the daemon's exit.
    pub(super) fn is_end(&self, completed: usize) -> bool {
        matches!(self, DaemonWatch::Packet { key, .. } if *key == completed)
    }

    /// Returns the daemon's exit code after the wait completes, or `None` if unavailable.
    pub(super) fn exit_code(&self) -> Option<u32> {
        let DaemonWatch::Packet { handle, .. } = self else {
            return None;
        };
        let mut code = 0u32;
        // SAFETY: the handle is open and allows reading the exit code.
        (unsafe { GetExitCodeProcess(handle.as_raw_handle(), &mut code) } != 0).then_some(code)
    }

    /// Ends a silent daemon. Returns true when the keeper must treat it as ended right away;
    /// otherwise its end comes to the port, and the next daemon starts only after it, so that no
    /// two daemons take the terminals' ends at once.
    pub(crate) fn kill(&self, daemon: &ProcessIdentity) -> bool {
        let pid = daemon.pid;
        if matches!(self, DaemonWatch::Pings) {
            log(
                "warn",
                &format!("daemon {pid} cannot be watched, so it is not ended"),
            );
            return true;
        }
        if let Err(err) = terminate(pid) {
            log("warn", &format!("ending daemon {pid} failed: {err}"));
        }
        false
    }
}

/// Ends process `pid`, which the keeper holds a handle to, so the ID is still that process's.
fn terminate(pid: u32) -> io::Result<()> {
    // SAFETY: opens a new handle, owned here alone.
    let process = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    if process.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle was just opened for this process alone.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    // SAFETY: the handle is open and allows ending the process.
    if unsafe { TerminateProcess(process.as_raw_handle(), KILLED_CODE) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
