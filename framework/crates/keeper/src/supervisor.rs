//! Supervises one daemon at a time. The supervisor starts the selected build, expects a ping every
//! second and asks [`DaemonWatch`] to kill the daemon if it stops sending pings for
//! [`PING_TIMEOUT`]. When the daemon exits, the supervisor normally schedules a restart with
//! exponential backoff. Each platform implements its own [`DaemonWatch`] to detect exits and handle
//! kill requests.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use facade_base::process::{self, ProcessIdentity};
use facade_base::service::{self, Service, ServiceProcess};
use facade_base::startup::Attempt;

use crate::daemon_watch::DaemonWatch;
use crate::log::log;

/// How long the keeper waits for a ping before it ends the daemon.
const PING_TIMEOUT: Duration = Duration::from_secs(15);
/// The first delay before the keeper starts a daemon again.
const MIN_RESTART_DELAY: Duration = Duration::from_millis(500);
/// The longest delay before the keeper starts a daemon again.
const MAX_RESTART_DELAY: Duration = Duration::from_secs(30);
/// Once a daemon runs this long, the restart delay starts over.
const RESTART_DELAY_RESET: Duration = Duration::from_secs(60);

pub(crate) struct Supervisor {
    phase: Phase,
    framework: PathBuf,
    startup: Option<Attempt>,
    /// Wait before the next start; doubles after each end, up to [`MAX_RESTART_DELAY`].
    backoff: Duration,
}

enum Phase {
    /// A daemon is up (or believed up) and being watched.
    Up(Box<Watched>),
    /// No daemon; the next one starts at this instant.
    Down(Instant),
}

struct Watched {
    process: ProcessIdentity,
    startup: Option<Attempt>,
    report: Option<service::StartupReport>,
    watch: DaemonWatch,
    /// Start of watching; the watchdog counts from here until the first ping.
    from: Instant,
    last_ping: Option<Instant>,
    /// Whether the keeper has requested termination and is still waiting for the daemon to exit.
    killed: bool,
}

/// What the supervisor wants done at a given instant.
pub(crate) enum Due {
    Nothing,
    /// The running daemon missed its pings.
    Watchdog,
    /// No daemon is running and it is time to start one.
    Start,
}

impl Supervisor {
    /// Starts watching the daemon that holds `framework/daemon.lock` or schedules an immediate
    /// start if there is no live holder. `observe` watches a daemon the keeper did not start and
    /// returns `None` if it has already exited.
    pub(crate) fn new(
        framework: &Path,
        now: Instant,
        startup: Option<Attempt>,
        observe: impl FnOnce(&ProcessIdentity) -> Option<DaemonWatch>,
    ) -> Supervisor {
        let mut phase = match service::live_holder(framework, Service::Daemon) {
            Ok(Some(process)) => Phase::observed(process, now, observe),
            _ => Phase::Down(now),
        };
        let startup = startup.or_else(|| Attempt::current(framework));
        phase.resume_startup(startup.clone(), now);
        Supervisor {
            phase,
            framework: framework.to_path_buf(),
            startup,
            backoff: MIN_RESTART_DELAY,
        }
    }

    fn watched(&self) -> Option<&Watched> {
        match &self.phase {
            Phase::Up(watched) => Some(watched),
            Phase::Down(_) => None,
        }
    }

    pub(crate) fn is_up(&self) -> bool {
        self.watched().is_some()
    }

    /// The pid of the watched daemon, for log lines. 0 when there is none.
    pub(crate) fn pid(&self) -> u32 {
        self.watched().map_or(0, |watched| watched.process.pid)
    }

    /// Returns the `DaemonWatch` for the current daemon, or `None` while waiting to start one.
    pub(crate) fn watch(&self) -> Option<&DaemonWatch> {
        self.watched().map(|watched| &watched.watch)
    }

    /// Watches the newly authenticated daemon and returns any `DaemonWatch` it replaces. If this is
    /// already the watched daemon, returns `None`. `observe` works as in [`Supervisor::new`].
    pub(crate) fn connected(
        &mut self,
        process: &ProcessIdentity,
        now: Instant,
        observe: impl FnOnce(&ProcessIdentity) -> Option<DaemonWatch>,
    ) -> Option<DaemonWatch> {
        if self
            .watched()
            .is_some_and(|watched| &watched.process == process)
        {
            return None;
        }
        let phase = Phase::observed(process.clone(), now, observe);
        let replaced = std::mem::replace(&mut self.phase, phase);
        self.phase
            .resume_startup(Attempt::current(&self.framework), now);
        match replaced {
            Phase::Up(watched) => Some(watched.watch),
            Phase::Down(_) => None,
        }
    }

    /// Starts the daemon from the selected program set and calls `watch` to detect when it exits.
    pub(crate) fn launch(
        &mut self,
        now: Instant,
        watch: impl FnOnce(&ServiceProcess) -> io::Result<DaemonWatch>,
    ) -> anyhow::Result<()> {
        let startup = match self.startup.take().filter(Attempt::can_continue) {
            Some(attempt) => attempt,
            None => Attempt::begin(&self.framework)?,
        };
        let (launcher, candidate) = service::start_daemon(&self.framework, &startup)?;
        let (started, report) = candidate.into_parts();
        let pid = started.pid();
        let _ = startup.record("keeper", "daemon process created");
        self.startup = Some(startup.clone());
        // If the daemon exits immediately, its start time may be unavailable. The keeper still
        // holds the process, so the PID cannot be reused and an empty `birth` is safe here.
        let birth = process::birth(pid)?.unwrap_or_default();
        let process = ProcessIdentity { pid, birth };
        let _ = startup.daemon_created(&process);
        let watch = watch(&started)?;
        log(
            "info",
            &format!("started daemon {pid} from {}", launcher.display()),
        );
        self.phase = Phase::Up(Box::new(Watched {
            process,
            startup: Some(startup),
            report: Some(report),
            watch,
            from: now,
            last_ping: None,
            killed: false,
        }));
        Ok(())
    }

    pub(crate) fn ping(&mut self, now: Instant) {
        if let Phase::Up(watched) = &mut self.phase {
            if watched.last_ping.is_none() {
                if !admit_first_ping(watched.startup.as_ref(), &watched.process) {
                    return;
                }
                log(
                    "info",
                    &format!(
                        "first authenticated ping from daemon {}",
                        watched.process.pid
                    ),
                );
            }
            watched.last_ping = Some(now);
        }
    }

    /// When [`Supervisor::due`] next has something to do.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        match &self.phase {
            Phase::Up(watched) if watched.killed => None,
            Phase::Up(watched) => Some(match (watched.last_ping, &watched.startup) {
                (Some(ping), _) => ping + PING_TIMEOUT,
                (None, Some(attempt)) => attempt.status().0.deadline(),
                (None, None) => watched.from + PING_TIMEOUT,
            }),
            Phase::Down(at) => Some(*at),
        }
    }

    pub(crate) fn due(&self, now: Instant) -> Due {
        if self.watched().is_some_and(|watched| {
            !watched.killed
                && watched.last_ping.is_none()
                && watched
                    .startup
                    .as_ref()
                    .is_some_and(|attempt| attempt.status().0.exhausted())
        }) {
            return Due::Watchdog;
        }
        match self.deadline() {
            Some(at) if at <= now && self.is_up() => Due::Watchdog,
            Some(at) if at <= now => Due::Start,
            _ => Due::Nothing,
        }
    }

    /// Asks the platform to kill a silent daemon. Returns `true` if the keeper must treat the
    /// daemon as having exited immediately, without waiting for an exit notification.
    pub(crate) fn kill(&mut self) -> bool {
        let Phase::Up(watched) = &mut self.phase else {
            return false;
        };
        watched.killed = true;
        watched.watch.kill(&watched.process)
    }

    pub(crate) fn waited_for_startup(&self) -> bool {
        self.watched()
            .is_some_and(|watched| watched.startup.is_some() && watched.last_ping.is_none())
    }

    pub(crate) fn report_end(&mut self, how: &str, restarting: bool) {
        let Phase::Up(watched) = &mut self.phase else {
            return;
        };
        let Some(attempt) = &watched.startup else {
            return;
        };
        let report = watched
            .report
            .as_mut()
            .and_then(|report| report.read(Duration::ZERO));
        let reason = match &report {
            Some(service::Report::Failed(error)) => error.as_str(),
            Some(service::Report::Contention) => return,
            _ => how,
        };
        if restarting {
            let _ = attempt.fail_daemon(
                &watched.process,
                self.framework.join("logs/daemon.log"),
                reason,
            );
        } else {
            let _ = attempt.finish(&self.framework, &watched.process, reason);
        }
    }

    /// Schedules the next start after the daemon exits. If `at_once` is set for a clean takeover
    /// and the daemon sent a ping, the restart is immediate. Otherwise the supervisor resets the
    /// delay if the watch lasted at least [`RESTART_DELAY_RESET`], schedules the restart using the
    /// current delay and doubles the delay for the next restart, up to [`MAX_RESTART_DELAY`].
    pub(crate) fn ended(&mut self, now: Instant, at_once: bool) {
        let watched = self.watched();
        if at_once && watched.is_some_and(|watched| watched.last_ping.is_some()) {
            self.phase = Phase::Down(now);
            self.backoff = MIN_RESTART_DELAY;
            log(
                "info",
                "scheduled an immediate restart for the clean takeover",
            );
            return;
        }
        if watched.is_some_and(|watched| now.duration_since(watched.from) >= RESTART_DELAY_RESET) {
            self.backoff = MIN_RESTART_DELAY;
        }
        self.phase = Phase::Down(now + self.backoff);
        self.backoff = MAX_RESTART_DELAY.min(self.backoff * 2);
    }
}

impl Phase {
    /// Watches a daemon the keeper did not start. If that daemon has already exited, schedules an
    /// immediate start.
    fn observed(
        process: ProcessIdentity,
        now: Instant,
        observe: impl FnOnce(&ProcessIdentity) -> Option<DaemonWatch>,
    ) -> Phase {
        let Some(watch) = observe(&process) else {
            return Phase::Down(now);
        };
        Phase::Up(Box::new(Watched {
            process,
            startup: None,
            report: None,
            watch,
            from: now,
            last_ping: None,
            killed: false,
        }))
    }

    /// Resumes the startup attempt for the watched daemon. The attempt belongs to the daemon and
    /// continues even if a different keeper takes over.
    fn resume_startup(&mut self, startup: Option<Attempt>, now: Instant) {
        let Phase::Up(watched) = self else {
            return;
        };
        watched.startup = startup.filter(|attempt| attempt.supervises(&watched.process));
        watched.last_ping = watched
            .startup
            .as_ref()
            .is_some_and(|attempt| attempt.keeper_has_first_ping(&watched.process))
            .then_some(now);
    }
}

fn admit_first_ping(startup: Option<&Attempt>, daemon: &ProcessIdentity) -> bool {
    let Some(startup) = startup else { return true };
    match startup.accept_keeper_ping(daemon) {
        Ok(accepted) => accepted,
        Err(error) => {
            log(
                "warn",
                &format!(
                    "could not record the first ping from daemon {}: {error}",
                    daemon.pid
                ),
            );
            false
        }
    }
}
