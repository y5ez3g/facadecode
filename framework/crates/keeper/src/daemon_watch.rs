//! Detects daemon exits on Unix and handles requests to kill a daemon that stops sending pings.

use std::os::fd::BorrowedFd;

use facade_base::process::{self, Observed, ProcessIdentity, ProcessObservation};
use facade_base::service::ServiceProcess;
use nix::sys::signal::Signal;
use nix::unistd::Pid;

use crate::log::log;

/// How the keeper will notice the daemon's end.
pub(crate) enum DaemonWatch {
    /// The keeper forked it: SIGCHLD.
    Child(Pid),
    /// Someone else did: a process descriptor.
    Descriptor(ProcessObservation),
    /// Someone else did and the system offers no descriptor: only the silence of its pings.
    Pings,
}

impl DaemonWatch {
    /// Watches a daemon the keeper just forked.
    pub(super) fn child(daemon: &ServiceProcess) -> DaemonWatch {
        DaemonWatch::Child(Pid::from_raw(daemon.pid() as i32))
    }

    /// Watches a daemon the keeper did not fork. Returns `None` if the daemon has already exited.
    pub(super) fn observe(daemon: &ProcessIdentity) -> Option<DaemonWatch> {
        match ProcessObservation::open(daemon) {
            Ok(Observed::Ended) => return None,
            Ok(Observed::Watching(watch)) if watch.descriptor().is_some() => {
                return Some(DaemonWatch::Descriptor(watch));
            }
            Ok(Observed::Watching(_)) => log(
                "warn",
                &format!(
                    "daemon {}: no process descriptor here; only its pings show it lives",
                    daemon.pid
                ),
            ),
            Err(err) => log(
                "warn",
                &format!(
                    "daemon {}: cannot watch its end ({err}); only its pings show it lives",
                    daemon.pid
                ),
            ),
        }
        Some(DaemonWatch::Pings)
    }

    /// The descriptor that turns readable when a daemon the keeper did not fork ends.
    pub(super) fn end_signal(&self) -> Option<BorrowedFd<'_>> {
        match self {
            DaemonWatch::Descriptor(watch) => watch.descriptor(),
            DaemonWatch::Child(_) | DaemonWatch::Pings => None,
        }
    }

    /// Checks for an exit after `SIGCHLD`. If the keeper forked the daemon and it has exited, reaps
    /// it and reports how it ended.
    pub(super) fn reap(&self) -> Option<String> {
        let DaemonWatch::Child(pid) = self else {
            return None;
        };
        let exit = process::reap_child(pid.as_raw())?;
        Some(match (exit.code, exit.signal) {
            (Some(code), _) => format!("ended with code {code}"),
            (None, Some(signal)) => format!("ended by {signal}"),
            (None, None) => "ended".into(),
        })
    }

    /// SIGKILL for a silent daemon. Returns true when the keeper must treat it as ended right
    /// away; for a forked daemon SIGCHLD will report the end instead.
    pub(crate) fn kill(&self, daemon: &ProcessIdentity) -> bool {
        let outcome = match self {
            DaemonWatch::Child(pid) => {
                // Unreaped, so the pid cannot belong to anyone else yet.
                let _ = nix::sys::signal::kill(*pid, Signal::SIGKILL);
                return false;
            }
            DaemonWatch::Descriptor(watch) => watch.signal(Signal::SIGKILL),
            DaemonWatch::Pings => match ProcessObservation::open(daemon) {
                Ok(Observed::Watching(watch)) => watch.signal(Signal::SIGKILL),
                Ok(Observed::Ended) => Ok(false),
                Err(err) => Err(err),
            },
        };
        if let Err(err) = outcome {
            log(
                "warn",
                &format!("SIGKILL to daemon {} failed: {err}", daemon.pid),
            );
        }
        true
    }
}
