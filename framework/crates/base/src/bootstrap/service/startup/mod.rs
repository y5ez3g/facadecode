//! The current attempt to wake a home, and the facts each process can report about that attempt.
//! Claims and outcomes share a startup lock. A separate open file reference survives launch.

mod wait;

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::model::process::ProcessIdentity;

use super::Service;
use crate::bootstrap::service;
use crate::platform::files;
use crate::platform::process::{Presence, own_identity, presence};

pub use wait::StartupWait;

const NO_PROGRESS: Duration = Duration::from_secs(75);
/// The maximum duration of a startup attempt.
pub const TOTAL: Duration = Duration::from_secs(180);
/// How long a command may still be following a startup attempt. This exceeds [`TOTAL`].
const FOLLOWED_FOR: Duration = Duration::from_secs(10 * 60);
const MAX_RECORD: u64 = 16 * 1024;

pub(super) const GENERATION_ENV: &str = "FACADE_STARTUP_GENERATION";
pub(super) const LEASE_ENV: &str = "FACADE_STARTUP_LEASE";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Origin {
    started: u64,
    owner: ProcessIdentity,
}

/// An attempt to start the services in a Facade home. The attempt's folder in `framework/startup/`
/// records its progress and outcome (LIFE-49).
#[derive(Clone, Debug)]
pub struct Attempt {
    directory: PathBuf,
    generation: String,
    origin: Origin,
}

pub(in crate::bootstrap) struct Reservation {
    pub(in crate::bootstrap) attempt: Attempt,
    pub(in crate::bootstrap) lease: File,
}

/// The answer to a caller that wants to start the services.
pub(in crate::bootstrap) enum Claim {
    /// The caller starts them.
    Start(Reservation),
    /// They are running, or another caller is starting them.
    Underway,
    /// The last attempt failed, and the caller counts that failure as its answer.
    Failed(Failure),
}

/// The daemon's identity and startup deadlines. On request, the Shell prints the ticket as JSON for
/// the relay and Facade Extension.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Ticket {
    /// The ID of the startup attempt.
    pub generation: String,
    /// The daemon's process ID.
    pub pid: u32,
    /// The daemon's birth value, as defined by [`ProcessIdentity`].
    pub birth: String,
    /// The deadline for further progress, in nanoseconds on the monotonic clock used by [`now`].
    pub idle: u64,
    /// The overall startup deadline, in nanoseconds on the monotonic clock used by [`now`].
    /// Progress cannot extend it.
    pub hard: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Progress {
    at: u64,
    writer: ProcessIdentity,
    stage: String,
    #[serde(default)]
    ready: bool,
}

#[derive(Serialize, Deserialize)]
struct Window {
    generation: String,
    progress: Progress,
    idle: u64,
    hard: u64,
}

#[derive(Serialize, Deserialize)]
struct DaemonRecord {
    process: ProcessIdentity,
    at: u64,
}

#[derive(Serialize, Deserialize)]
struct LaunchImage {
    build: String,
    path: String,
    may_drop_lease: bool,
}

/// A record of a failed attempt to start a service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// The ID of the startup attempt.
    pub generation: String,
    /// The identity of the daemon that failed or the process that could not start a service.
    pub process: ProcessIdentity,
    /// The startup stage at which the failure occurred, such as `selecting programs`.
    pub stage: String,
    /// The error message, limited to 1,024 characters.
    pub reason: String,
    /// The log file to check for details.
    pub log: PathBuf,
    /// When it failed, in nanoseconds on the monotonic clock used by [`now`]. 0 in a record written
    /// by version 0.1.1 or earlier.
    #[serde(default)]
    at: u64,
}

/// The start time and latest progress time of a startup attempt. Both are in nanoseconds on the
/// monotonic clock used by [`now`].
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    /// The start time of the attempt.
    pub started: u64,
    /// The time of the last progress update, initially the start time.
    pub advanced: u64,
}

impl Budget {
    /// Returns a budget for a startup attempt beginning now.
    pub fn fresh() -> Self {
        let now = now();
        Self {
            started: now,
            advanced: now,
        }
    }

    /// Returns the start time plus [`TOTAL`], in nanoseconds.
    pub fn hard(self) -> u64 {
        self.started.saturating_add(nanos(TOTAL))
    }

    fn idle(self) -> u64 {
        self.advanced.saturating_add(nanos(NO_PROGRESS))
    }

    /// Returns the deadline from [`Budget::end`] as an [`Instant`].
    pub fn deadline(self) -> Instant {
        let sampled = Instant::now();
        let clock = now();
        if let Some(remaining) = self.end().checked_sub(clock) {
            sampled + Duration::from_nanos(remaining)
        } else {
            sampled
                .checked_sub(Duration::from_nanos(clock - self.end()))
                .unwrap_or(sampled)
        }
    }

    /// Whether the attempt has run out of time.
    pub fn exhausted(self) -> bool {
        self.exhausted_at(now())
    }

    fn exhausted_at(self, at: u64) -> bool {
        at >= self.end()
    }

    /// Returns the earlier of the overall deadline and the deadline 75 seconds after the last
    /// progress update.
    pub fn end(self) -> u64 {
        self.hard().min(self.idle())
    }

    /// Returns the reason to report when the startup deadline expires.
    pub fn limit_reason(self) -> &'static str {
        if self.hard() <= self.idle() {
            "the 180-second startup limit elapsed"
        } else {
            "startup made no progress for 75 seconds"
        }
    }
}

/// Darwin's raw monotonic clock uses the editor's `mach_continuous_time` time base.
#[cfg(target_os = "macos")]
pub fn now() -> u64 {
    use nix::time::{ClockId, clock_gettime};
    let Ok(time) = clock_gettime(ClockId::from_raw(nix::libc::CLOCK_MONOTONIC_RAW)) else {
        return 0;
    };
    let seconds = u64::try_from(time.tv_sec()).unwrap_or(0);
    let nanos = u64::try_from(time.tv_nsec()).unwrap_or(0);
    seconds.saturating_mul(1_000_000_000).saturating_add(nanos)
}

#[cfg(not(target_os = "macos"))]
pub use crate::platform::process::monotonic_now as now;

fn nanos(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

fn directory(framework: &Path) -> PathBuf {
    framework.join("startup")
}

fn valid_generation(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn valid_birth(birth: &str) -> bool {
    !birth.is_empty()
        && birth.len() <= 128
        && birth
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
}

fn process_file(process: &ProcessIdentity) -> String {
    format!("{}-{}", process.pid, process.birth.replace(':', "_"))
}

fn read(path: &Path) -> io::Result<String> {
    let mut text = String::new();
    File::open(path)?
        .take(MAX_RECORD + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > MAX_RECORD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "startup record is too large",
        ));
    }
    Ok(text)
}

fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_str(&read(path).ok()?).ok()
}

fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    files::replace_private_file(path, |file| file.write_all(data))
}

fn save(path: &Path, data: &impl Serialize) -> io::Result<()> {
    replace(path, &serde_json::to_vec(data)?)
}

fn secure_directory(path: &Path) -> io::Result<()> {
    files::create_private_folder_all(path)?;
    let metadata = path.symlink_metadata()?;
    let ordinary = metadata.is_dir() && !metadata.file_type().is_symlink();
    #[cfg(unix)]
    let ordinary = {
        use std::os::unix::fs::MetadataExt;
        ordinary
            && metadata.uid() == nix::unistd::Uid::current().as_raw()
            && files::is_private(path)?
    };
    #[cfg(windows)]
    let ordinary = {
        use std::os::windows::fs::MetadataExt;
        ordinary && metadata.file_attributes() & 0x400 == 0
    };
    if !ordinary {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "cannot use {} as the private startup folder",
                path.display()
            ),
        ));
    }
    Ok(())
}

fn order_file(root: &Path) -> io::Result<File> {
    secure_directory(root)?;
    files::private_options()
        .read(true)
        .write(true)
        .create(true)
        .open(root.join("order.lock"))
}

struct StartupOrder(File);

impl Drop for StartupOrder {
    fn drop(&mut self) {
        // A concurrently forked child can hold a copy until it execs. End our lock at this scope.
        let _ = self.0.unlock();
    }
}

fn startup_order(root: &Path) -> io::Result<StartupOrder> {
    let file = order_file(root)?;
    file.lock()?;
    Ok(StartupOrder(file))
}

impl Attempt {
    /// Reads the announced attempt. The record is an observation, not a service admission.
    pub fn current(framework: &Path) -> Option<Self> {
        let generation = read(&directory(framework).join("current")).ok()?;
        Self::of(framework, generation.trim())
    }

    /// Reads the startup attempt with ID `generation`. Returns `None` if the ID or record is
    /// invalid or the record cannot be read.
    pub fn of(framework: &Path, generation: &str) -> Option<Self> {
        if !valid_generation(generation) {
            return None;
        }
        let directory = directory(framework).join(generation);
        let origin: Origin = load(&directory.join("origin"))?;
        let now = now();
        (origin.started != 0 && origin.started <= now).then(|| Attempt {
            directory,
            generation: generation.to_owned(),
            origin,
        })
    }

    /// Reads the startup attempt identified by the inherited generation ID, if any.
    pub fn inherited(framework: &Path) -> Option<Self> {
        Self::of(framework, &std::env::var(GENERATION_ENV).ok()?)
    }

    /// A launch interrupted before a terminal result can resume under its original budget.
    pub fn can_continue(&self) -> bool {
        self.in_progress() && !self.status().0.exhausted()
    }

    /// Whether the attempt has no recorded outcome yet.
    pub fn in_progress(&self) -> bool {
        !self.directory.join("succeeded").is_file()
            && !self.directory.join("ended").is_file()
            && !self.directory.join("launch-failed").is_file()
    }

    /// Whether `keeper` was the last keeper to record progress on this attempt.
    pub fn belongs_to_keeper(&self, keeper: &ProcessIdentity) -> bool {
        self.progress("keeper")
            .is_some_and(|progress| progress.writer == *keeper)
    }

    /// Returns the attempt's ID.
    pub fn generation(&self) -> &str {
        &self.generation
    }

    /// Claims the next start, or says why the caller gets none. A failure of the last attempt at or
    /// after `failed_since`, a time on the clock of [`now`], is the caller's answer. After an earlier
    /// failure the caller starts again.
    pub(in crate::bootstrap) fn reserve(
        framework: &Path,
        failed_since: u64,
    ) -> anyhow::Result<Claim> {
        let root = directory(framework);
        let _ordering = startup_order(&root)?;
        if live(framework)? {
            return Ok(Claim::Underway);
        }
        let current = Self::current(framework);
        if let Some(previous) = &current {
            if previous.launching()? {
                return Ok(Claim::Underway);
            }
            previous.seal(framework)?;
            // The clock restarts with the system. A time after now is from before that.
            if let Some(failure) = previous.failure()
                && (failed_since..=now()).contains(&failure.at)
            {
                return Ok(Claim::Failed(failure));
            }
        }
        let attempt = match current.filter(Self::can_continue) {
            Some(attempt) => attempt,
            None => Self::begin_locked(framework)?,
        };
        let lease = open_lease(&attempt.directory.join("launch"), true)?
            .context("a launcher still holds this startup attempt")?;
        Ok(Claim::Start(Reservation { attempt, lease }))
    }

    /// Starts a generation in a keeper that is replacing a previously ready daemon.
    pub fn begin(framework: &Path) -> io::Result<Self> {
        let root = directory(framework);
        let _ordering = startup_order(&root)?;
        if let Some(previous) = Self::current(framework) {
            previous.seal(framework)?;
        }
        Self::begin_locked(framework)
    }

    fn begin_locked(framework: &Path) -> io::Result<Self> {
        let root = directory(framework);
        let generation = format!("{:016x}", crate::platform::system::random_u64());
        let directory = root.join(&generation);
        files::create_private_folder(&directory)?;
        let origin = Origin {
            started: now(),
            owner: own_identity()?,
        };
        save(&directory.join("origin"), &origin)?;
        replace(&root.join("current"), generation.as_bytes())?;
        Ok(Self {
            directory,
            generation,
            origin,
        })
    }

    /// Whether a committed creation or one of its candidates still belongs to this attempt.
    pub fn launching(&self) -> io::Result<bool> {
        let candidate = self.progress("candidate");
        if candidate
            .as_ref()
            .is_some_and(|progress| !matches!(presence(&progress.writer), Ok(Presence::Ended)))
        {
            return Ok(true);
        }
        let lease_held = match open_lease(&self.directory.join("launch"), false) {
            Ok(None) => true,
            Ok(Some(_)) => false,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(error),
        };
        // A legacy Unix keeper can close a descriptor it does not recognize before it locks.
        // In that window only observation is safe until the original budget is exhausted.
        Ok(lease_held
            || (candidate.is_none()
                && load::<LaunchImage>(&self.directory.join("image-keeper"))
                    .is_some_and(|image| image.may_drop_lease)
                && self.can_continue()))
    }

    /// Records the actual published image before asking the system to create it.
    pub(in crate::bootstrap) fn image(
        &self,
        service: Service,
        build: &str,
        image: &Path,
    ) -> io::Result<()> {
        let image = LaunchImage {
            build: build.to_owned(),
            path: image.to_string_lossy().into_owned(),
            may_drop_lease: cfg!(unix)
                && service == Service::Keeper
                && build != crate::platform::build::id(),
        };
        save(
            &self.directory.join(format!("image-{}", service.command())),
            &image,
        )
    }

    /// Records this process as the candidate keeper for this startup attempt.
    pub fn accept_keeper_candidate(&self) -> io::Result<()> {
        let identity = own_identity()?;
        self.record_candidate(identity)
    }

    fn record_candidate(&self, identity: ProcessIdentity) -> io::Result<()> {
        if self
            .progress("candidate")
            .is_some_and(|previous| previous.writer == identity)
        {
            return Ok(());
        }
        self.write_progress("candidate", identity, "keeper process created", false)
            .map(drop)
    }

    fn progress(&self, file: &str) -> Option<Progress> {
        let progress: Progress = load(&self.directory.join(file))?;
        (self.origin.started <= progress.at && progress.at <= now()).then_some(progress)
    }

    fn root(&self) -> &Path {
        self.directory
            .parent()
            .expect("a generation is in the startup folder")
    }

    fn write_progress(
        &self,
        file: &str,
        writer: ProcessIdentity,
        stage: &str,
        ready: bool,
    ) -> io::Result<Progress> {
        let _ordering = startup_order(self.root())?;
        self.write_ordered_progress(file, writer, stage, ready)
    }

    fn write_ordered_progress(
        &self,
        file: &str,
        writer: ProcessIdentity,
        stage: &str,
        ready: bool,
    ) -> io::Result<Progress> {
        if let Some(previous) = self.progress(file)
            && (file == "launcher" || previous.writer == writer)
            && previous.stage == stage
            && previous.ready == ready
        {
            return Ok(previous);
        }
        let progress = Progress {
            at: now(),
            writer,
            stage: stage.to_owned(),
            ready,
        };
        if ready {
            let budget = self.status().0;
            if budget.exhausted_at(progress.at) {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    budget.limit_reason(),
                ));
            }
        }
        save(&self.directory.join(file), &progress)?;
        self.publish_window(&progress)?;
        Ok(progress)
    }

    fn publish_window(&self, progress: &Progress) -> io::Result<()> {
        let previous = self.status().0;
        if progress.at < previous.advanced || previous.exhausted_at(progress.at) {
            return Ok(());
        }
        let budget = Budget {
            started: self.origin.started,
            advanced: progress.at,
        };
        save(
            &self.directory.join("window"),
            &Window {
                generation: self.generation.clone(),
                progress: progress.clone(),
                idle: budget.idle(),
                hard: budget.hard(),
            },
        )
    }

    /// Records that this process has reached `stage`. `role` is `launcher` or `keeper`.
    pub fn record(&self, role: &str, stage: &str) -> io::Result<()> {
        self.write_progress(role, own_identity()?, stage, false)
            .map(drop)
    }

    /// Records why the desktop session could not start the services (NET-56), which the daemon
    /// this attempt starts reports with each start and resume (START-65).
    #[cfg(windows)]
    pub(in crate::bootstrap) fn note_desktop_failure(&self, why: &str) -> io::Result<()> {
        save(&self.directory.join("desktop-failure"), &why)
    }

    /// Why the desktop session could not start the services, where this attempt's launcher said.
    pub fn desktop_failure(&self) -> Option<String> {
        load(&self.directory.join("desktop-failure"))
    }

    pub(in crate::bootstrap) fn candidate(&self, pid: u32) -> io::Result<()> {
        if let Some(birth) = crate::platform::process::birth(pid)? {
            self.record_candidate(ProcessIdentity { pid, birth })?;
        }
        Ok(())
    }

    fn daemon_progress(
        &self,
        identity: &ProcessIdentity,
        stage: &str,
        ready: bool,
    ) -> io::Result<()> {
        if !valid_birth(&identity.birth) {
            return Ok(());
        }
        let name = format!("daemon-{}", process_file(identity));
        if self
            .progress(&name)
            .is_some_and(|previous| previous.stage == stage && previous.ready == ready)
        {
            return Ok(());
        }
        let progress = self.write_progress(&name, identity.clone(), stage, ready)?;
        if ready {
            save(&self.directory.join("succeeded"), identity)?;
        }
        self.write_view(
            identity,
            progress.at,
            if ready { "ready" } else { "starting" },
            stage,
        )
    }

    /// The keeper has created this exact process, which might die before it takes its lock.
    pub fn daemon_created(&self, daemon: &ProcessIdentity) -> io::Result<()> {
        let _ordering = startup_order(self.root())?;
        self.remember_daemon("created-daemon", daemon)
    }

    /// A replacement keeper inherits the first ping, independently of the public accept loop.
    pub fn keeper_has_first_ping(&self, daemon: &ProcessIdentity) -> bool {
        valid_birth(&daemon.birth)
            && self
                .daemon_record(&format!("pinged-{}", process_file(daemon)), "pinged-")
                .is_some_and(|record| record.process == *daemon)
    }

    /// Records the first authenticated ping before entering runtime supervision.
    pub fn accept_keeper_ping(&self, daemon: &ProcessIdentity) -> io::Result<bool> {
        let _ordering = startup_order(self.root())?;
        if self.keeper_has_first_ping(daemon) {
            return Ok(true);
        }
        let at = now();
        if self.status().0.exhausted_at(at) || !valid_birth(&daemon.birth) {
            return Ok(false);
        }
        save(
            &self
                .directory
                .join(format!("pinged-{}", process_file(daemon))),
            &DaemonRecord {
                process: daemon.clone(),
                at,
            },
        )?;
        self.publish_window(&Progress {
            at,
            writer: own_identity()?,
            stage: "keeper received the first daemon ping".into(),
            ready: false,
        })?;
        Ok(true)
    }

    fn daemon_progress_read(&self, identity: &ProcessIdentity) -> Option<Progress> {
        if !valid_birth(&identity.birth) {
            return None;
        }
        self.progress(&format!("daemon-{}", process_file(identity)))
            .filter(|item| &item.writer == identity)
    }

    /// Whether the daemon identified by `identity` has reported that it is ready.
    pub fn daemon_ready(&self, identity: &ProcessIdentity) -> bool {
        self.daemon_progress_read(identity)
            .is_some_and(|progress| progress.ready)
    }

    /// Whether the daemon identified by `identity` has recorded progress in this attempt.
    pub fn follows(&self, identity: &ProcessIdentity) -> bool {
        self.daemon_progress_read(identity).is_some()
    }

    /// Whether the daemon identified by `identity` was started for this attempt or has recorded
    /// progress in it.
    pub fn supervises(&self, identity: &ProcessIdentity) -> bool {
        self.follows(identity)
            || (valid_birth(&identity.birth)
                && self
                    .daemon_record(
                        &format!("created-daemon-{}", process_file(identity)),
                        "created-daemon-",
                    )
                    .is_some_and(|record| record.process == *identity))
    }

    /// The latest admitted progress remains valid over a handoff of either service.
    pub fn status(&self) -> (Budget, String) {
        let mut budget = Budget {
            started: self.origin.started,
            advanced: self.origin.started,
        };
        if let Some(window) = load::<Window>(&self.directory.join("window"))
            && window.generation == self.generation
            && budget.started <= window.progress.at
            && window.progress.at <= now()
        {
            budget.advanced = window.progress.at;
            if window.idle == budget.idle() && window.hard == budget.hard() {
                return (budget, window.progress.stage);
            }
            budget.advanced = budget.started;
        }
        // The claim records the first selection phase. Its next observation is the selected set.
        (budget, "selecting programs".to_owned())
    }

    fn ticket(&self, identity: &ProcessIdentity) -> Ticket {
        let budget = self.status().0;
        Ticket {
            generation: self.generation.clone(),
            pid: identity.pid,
            birth: identity.birth.clone(),
            idle: budget.idle(),
            hard: budget.hard(),
        }
    }

    fn remember_daemon(&self, role: &str, identity: &ProcessIdentity) -> io::Result<()> {
        if valid_birth(&identity.birth) {
            let path = self
                .directory
                .join(format!("{role}-{}", process_file(identity)));
            if !path.is_file() {
                save(
                    &path,
                    &DaemonRecord {
                        process: identity.clone(),
                        at: now(),
                    },
                )?;
            }
        }
        Ok(())
    }

    fn daemon_record(&self, name: &str, prefix: &str) -> Option<DaemonRecord> {
        let encoded = name.strip_prefix(prefix)?;
        let record: DaemonRecord = load(&self.directory.join(name))?;
        (valid_birth(&record.process.birth)
            && encoded == process_file(&record.process)
            && self.origin.started <= record.at
            && record.at <= now())
        .then_some(record)
    }

    fn known_daemons(&self) -> io::Result<Vec<(ProcessIdentity, u64)>> {
        let mut known = HashMap::<ProcessIdentity, u64>::new();
        for entry in fs::read_dir(&self.directory)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let record = self.daemon_record(name, "created-daemon-").or_else(|| {
                let encoded = name.strip_prefix("daemon-")?;
                let stage = self.progress(name)?;
                (valid_birth(&stage.writer.birth) && encoded == process_file(&stage.writer))
                    .then_some(DaemonRecord {
                        process: stage.writer,
                        at: stage.at,
                    })
            });
            if let Some(record) = record {
                known
                    .entry(record.process)
                    .and_modify(|at| *at = (*at).min(record.at))
                    .or_insert(record.at);
            }
        }
        let mut known: Vec<_> = known.into_iter().collect();
        known.sort_unstable_by_key(|(process, at)| (*at, process.pid));
        Ok(known)
    }

    fn failure_path(&self, identity: &ProcessIdentity) -> PathBuf {
        self.directory
            .join(format!("failure-{}", process_file(identity)))
    }

    /// Returns the startup failure recorded for the daemon identified by `identity`, if any.
    pub fn candidate_failure(&self, identity: &ProcessIdentity) -> Option<Failure> {
        if !valid_birth(&identity.birth) {
            return None;
        }
        let failure: Failure = load(&self.failure_path(identity))?;
        (failure.process == *identity && failure.generation == self.generation).then_some(failure)
    }

    /// Preserves a child's failure for the clients already following it.
    pub fn fail_daemon(
        &self,
        identity: &ProcessIdentity,
        log: PathBuf,
        reason: &str,
    ) -> io::Result<()> {
        let _ordering = startup_order(self.root())?;
        self.fail_daemon_locked(identity, log, reason, now())
    }

    fn fail_daemon_locked(
        &self,
        identity: &ProcessIdentity,
        log: PathBuf,
        reason: &str,
        at: u64,
    ) -> io::Result<()> {
        if !valid_birth(&identity.birth) || self.daemon_ready(identity) {
            return Ok(());
        }
        let progress = self.daemon_progress_read(identity);
        let advanced = progress
            .as_ref()
            .map_or(self.origin.started, |stage| stage.at);
        let outcome = match self.candidate_failure(identity) {
            Some(outcome) => outcome,
            None => {
                let outcome = Failure {
                    generation: self.generation.clone(),
                    process: identity.clone(),
                    stage: progress.map_or_else(|| "starting the daemon".to_owned(), |p| p.stage),
                    reason: reason.chars().take(1024).collect(),
                    log,
                    at,
                };
                save(&self.failure_path(identity), &outcome)?;
                outcome
            }
        };
        self.write_view(
            identity,
            advanced,
            "failed",
            &format!(
                "{}: {}\n{}",
                outcome.stage,
                outcome.reason,
                outcome.log.display()
            ),
        )
    }

    /// Ends the startup attempt if the daemon identified by `identity` exited before reporting that
    /// it was ready. Uses `fallback` if the daemon recorded no reason for the failure.
    pub fn finish(
        &self,
        framework: &Path,
        identity: &ProcessIdentity,
        fallback: &str,
    ) -> io::Result<()> {
        let _ordering = startup_order(self.root())?;
        if self.daemon_ready(identity) {
            return Ok(());
        }
        save(&self.directory.join("ended"), identity)?;
        self.fail_daemon_locked(identity, framework.join("logs/daemon.log"), fallback, now())
    }

    /// Ends the attempt if both services ended without reporting its outcome, so that nobody waits
    /// for it. The caller holds the startup lock.
    fn seal(&self, framework: &Path) -> io::Result<()> {
        if !self.in_progress() || self.launching()? {
            return Ok(());
        }
        let ended = |process: &ProcessIdentity| matches!(presence(process), Ok(Presence::Ended));
        let keeper = self
            .progress("keeper")
            .or_else(|| self.progress("candidate"));
        let keeper_ended = match keeper {
            Some(progress) => ended(&progress.writer),
            None => service::live_holder(framework, Service::Keeper)?.is_none(),
        };
        let daemons = self.known_daemons()?;
        if !keeper_ended || !daemons.iter().all(|(daemon, _)| ended(daemon)) {
            return Ok(());
        }
        for (daemon, known_at) in &daemons {
            // Nobody saw it end. Its last progress is the last time it is known to have run.
            let at = self
                .daemon_progress_read(daemon)
                .map_or(*known_at, |progress| progress.at);
            self.fail_daemon_locked(
                daemon,
                framework.join("logs/daemon.log"),
                &format!("daemon {} exited before reporting startup", daemon.pid),
                at,
            )?;
        }
        match daemons.last() {
            Some((last, _)) => save(&self.directory.join("ended"), last),
            None => Ok(()),
        }
    }

    /// Ends the attempt and records why this process could not start a service.
    pub fn launch_failed(&self, framework: &Path, stage: &str, why: &str) -> io::Result<()> {
        let _ordering = startup_order(self.root())?;
        let failed = Failure {
            generation: self.generation.clone(),
            process: own_identity()?,
            stage: stage.to_owned(),
            reason: why.chars().take(1024).collect(),
            log: framework.join("logs/keeper.log"),
            at: now(),
        };
        save(&self.directory.join("launch-failed"), &failed)
    }

    /// Returns why the attempt ended without a ready daemon, if it did.
    pub fn failure(&self) -> Option<Failure> {
        load(&self.directory.join("launch-failed")).or_else(|| {
            let last = load(&self.directory.join("ended"))?;
            self.candidate_failure(&last)
        })
    }

    fn write_view(
        &self,
        identity: &ProcessIdentity,
        at: u64,
        status: &str,
        text: &str,
    ) -> io::Result<()> {
        let name = format!("view-{}", process_file(identity));
        let data = format!(
            "2\t{}\t{}\t{}\t{}\t{}\n{}",
            self.generation, identity.pid, identity.birth, at, status, text
        );
        replace(&self.directory.join(name), data.as_bytes())
    }
}

/// A record of the daemon's progress during startup.
#[derive(Clone)]
pub struct DaemonProgress {
    attempt: Attempt,
    identity: ProcessIdentity,
}

impl DaemonProgress {
    /// Called only after taking the daemon lock.
    pub fn start(framework: &Path) -> io::Result<Self> {
        let identity = own_identity()?;
        let attempt = match Attempt::inherited(framework) {
            Some(attempt) => attempt,
            None => Attempt::begin(framework)?,
        };
        let progress = Self { attempt, identity };
        progress.advance("daemon lock acquired")?;
        Ok(progress)
    }

    /// Records that the daemon has reached `stage`.
    pub fn advance(&self, stage: &str) -> io::Result<()> {
        self.attempt.daemon_progress(&self.identity, stage, false)
    }

    /// Records that the daemon is accepting connections and marks the attempt as successful.
    pub fn ready(&self) -> io::Result<()> {
        self.attempt
            .daemon_progress(&self.identity, "daemon is accepting connections", true)
    }

    /// Records why the daemon could not start.
    pub fn failed(&self, framework: &Path, reason: &str) -> io::Result<()> {
        self.attempt
            .fail_daemon(&self.identity, framework.join("logs/daemon.log"), reason)
    }

    /// Returns the current time budget for this startup attempt.
    pub fn budget(&self) -> Budget {
        self.attempt.status().0
    }
}

/// The running daemon that [`accept_detach`] found.
pub struct AcceptedDaemon {
    /// A ticket for following the daemon's startup, or `None` if the daemon is ready or has no
    /// matching startup record.
    pub ticket: Option<Ticket>,
}

/// Finds the running daemon that holds its lock, which is all `facade daemon --detach` waits for.
pub fn accept_detach(framework: &Path) -> io::Result<Option<AcceptedDaemon>> {
    let Some(daemon) = service::lock_record(framework, Service::Daemon)?
        .filter(|daemon| matches!(presence(daemon), Ok(Presence::Running)))
    else {
        return Ok(None);
    };
    let keeper = service::live_holder(framework, Service::Keeper)?;
    let ticket = Attempt::current(framework)
        .filter(|attempt| {
            attempt.follows(&daemon)
                || keeper.as_ref().is_some_and(|keeper| {
                    attempt.in_progress() && attempt.belongs_to_keeper(keeper)
                })
        })
        .filter(|attempt| !attempt.daemon_ready(&daemon))
        .map(|attempt| attempt.ticket(&daemon));
    Ok(Some(AcceptedDaemon { ticket }))
}

/// Deletes obsolete startup folders (LIFE-49). Keeps the folders for the attempt that started this
/// process, the current attempt and attempts that began within the last 10 minutes. Invalid
/// timestamps, including ones in the future after a reboot, do not count as recent. Continues after
/// a deletion fails and returns the first error.
pub fn delete_old_attempts(framework: &Path) -> io::Result<()> {
    delete_old_attempts_at(framework, now())
}

fn delete_old_attempts_at(framework: &Path, at: u64) -> io::Result<()> {
    let root = directory(framework);
    // Hold the startup lock while listing attempts so we never see a partial claim. IDs are never
    // reused, so we can release the lock before deleting folders.
    let (attempts, needed) = {
        let _ordering = startup_order(&root)?;
        let attempts = fs::read_dir(&root)?
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            // Version 0.1.1 and earlier kept failures in `pending` for the next command to report.
            .filter(|name| valid_generation(name) || name == "pending")
            .collect::<Vec<_>>();
        let needed = read(&root.join("current"))
            .map(|current| current.trim().to_owned())
            .into_iter()
            .chain(std::env::var(GENERATION_ENV))
            .collect::<HashSet<_>>();
        (attempts, needed)
    };
    let followed_since = at.saturating_sub(nanos(FOLLOWED_FOR));
    let mut first_error = Ok(());
    for generation in attempts {
        if needed.contains(&generation)
            || Attempt::of(framework, &generation)
                .is_some_and(|attempt| attempt.origin.started >= followed_since)
        {
            continue;
        }
        let folder = root.join(generation);
        if let Err(error) = fs::remove_dir_all(&folder)
            && first_error.is_ok()
        {
            first_error = Err(io::Error::new(
                error.kind(),
                format!("{}: {error}", folder.display()),
            ));
        }
    }
    first_error
}

pub(in crate::bootstrap) fn live(framework: &Path) -> io::Result<bool> {
    Ok(service::live_holder(framework, Service::Keeper)?.is_some()
        || service::live_holder(framework, Service::Daemon)?.is_some())
}

fn open_lease(path: &Path, create: bool) -> io::Result<Option<File>> {
    let mut options: OpenOptions = files::private_options();
    options.read(true).write(true).create(create);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
        match options.open(path) {
            Ok(file) => Ok(Some(file)),
            Err(error) if error.raw_os_error() == Some(32) => Ok(None),
            Err(error) => Err(error),
        }
    }
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let file = options.open(path)?;
        // SAFETY: flock operates on this open descriptor. Closing each inherited descriptor
        // releases its reference to the lock; an explicit unlock would release them all.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(Some(file));
        }
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::WouldBlock {
            Ok(None)
        } else {
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Home(PathBuf);

    impl Home {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!(
                "facade-startup-test-{:016x}",
                crate::platform::system::random_u64()
            )))
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn startup_order_releases_its_lock_with_an_inherited_descriptor() {
        let home = Home::new();
        let order = startup_order(&home.0).unwrap();
        let inherited = order.0.try_clone().unwrap();
        let free = || order_file(&home.0).unwrap().try_lock().is_ok();
        assert!(!free());
        drop(order);
        assert!(free());
        drop(inherited);
    }

    #[test]
    fn life_49_only_the_attempts_still_needed_are_kept() {
        let home = Home::new();
        let framework = &home.0;
        let begin = || Attempt::begin(framework).unwrap();
        let old = begin();
        let from_an_earlier_boot = begin();
        let origin = Origin {
            started: u64::MAX,
            ..from_an_earlier_boot.origin.clone()
        };
        save(&from_an_earlier_boot.directory.join("origin"), &origin).unwrap();
        let failed = begin();
        failed
            .launch_failed(framework, "starting the keeper", "failed creation")
            .unwrap();
        let queue = directory(framework).join("pending");
        fs::create_dir(&queue).unwrap();
        let current = begin();
        // The clock counts from the system's start, which can be less than 10 minutes ago. The
        // cleanups therefore run at later times instead of the attempts beginning earlier.
        let begun = now();
        let delete_after = |age: Duration| delete_old_attempts_at(framework, begun + nanos(age));
        let assert_kept = |attempts: &[&Attempt]| {
            for kept in attempts {
                assert!(kept.directory.join("origin").is_file(), "{kept:?}");
            }
        };

        delete_after(FOLLOWED_FOR / 2).unwrap();
        assert_kept(&[&old, &failed, &current]);
        assert!(!from_an_earlier_boot.directory.exists() && !queue.exists());

        delete_after(FOLLOWED_FOR + Duration::from_secs(1)).unwrap();
        assert_kept(&[&current]);
        assert!(!old.directory.exists() && !failed.directory.exists());
        assert_eq!(
            Attempt::current(framework).unwrap().generation,
            current.generation
        );
    }

    #[test]
    fn a_failure_answers_the_callers_that_count_it_and_the_others_start_again() {
        let home = Home::new();
        let attempt = Attempt::begin(&home.0).unwrap();
        assert_eq!(attempt.failure(), None);
        attempt
            .launch_failed(&home.0, "starting the keeper", "failed creation")
            .unwrap();
        let failure = attempt.failure().unwrap();
        assert_eq!(failure.reason, "failed creation");
        let claim = |failed_since| Attempt::reserve(&home.0, failed_since).unwrap();
        assert!(matches!(claim(failure.at), Claim::Failed(answer) if answer == failure));
        let Claim::Start(next) = claim(failure.at + 1) else {
            panic!("an earlier failure stopped the next start")
        };
        assert_ne!(next.attempt.generation(), attempt.generation());
    }

    #[test]
    fn a_failure_without_a_time_does_not_stop_the_next_start() {
        let home = Home::new();
        let attempt = Attempt::begin(&home.0).unwrap();
        attempt
            .launch_failed(&home.0, "starting the keeper", "failed creation")
            .unwrap();
        let path = attempt.directory.join("launch-failed");
        let mut record: serde_json::Value = load(&path).unwrap();
        // As version 0.1.1 wrote it, and as a time from before the system last started reads.
        for at in [None, Some(u64::MAX)] {
            match at {
                None => drop(record.as_object_mut().unwrap().remove("at")),
                Some(at) => record["at"] = at.into(),
            }
            save(&path, &record).unwrap();
            replace(
                &directory(&home.0).join("current"),
                attempt.generation().as_bytes(),
            )
            .unwrap();
            assert!(attempt.failure().is_some());
            assert!(matches!(
                Attempt::reserve(&home.0, attempt.origin.started).unwrap(),
                Claim::Start(_)
            ));
        }
    }

    #[test]
    fn a_daemon_that_ended_without_a_word_fails_the_attempt_of_its_followers() {
        let home = Home::new();
        let attempt = Attempt::begin(&home.0).unwrap();
        let daemon = ProcessIdentity {
            pid: 10_000_001,
            birth: "created".into(),
        };
        attempt.daemon_created(&daemon).unwrap();
        let Claim::Failed(failure) = Attempt::reserve(&home.0, attempt.origin.started).unwrap()
        else {
            panic!("a follower of the attempt did not get its failure")
        };
        assert_eq!(failure.process, daemon);
        assert_eq!(attempt.failure(), Some(failure));
        assert!(!attempt.in_progress());
        let Claim::Start(next) = Attempt::reserve(&home.0, now()).unwrap() else {
            panic!("a later caller did not start again")
        };
        assert_ne!(next.attempt.generation(), attempt.generation());
    }

    #[test]
    fn replacing_a_candidate_keeps_older_authenticated_progress_and_original_origin() {
        let home = Home::new();
        let mut attempt = Attempt::begin(&home.0).unwrap();
        attempt.origin.started = now().saturating_sub(nanos(Duration::from_secs(86)));
        save(&attempt.directory.join("origin"), &attempt.origin).unwrap();
        let at = |seconds| attempt.origin.started + nanos(Duration::from_secs(seconds));
        let phase = |seconds, name: &str| Progress {
            at: at(seconds),
            writer: own_identity().unwrap(),
            stage: name.into(),
            ready: false,
        };
        attempt.publish_window(&phase(5, "keeper created")).unwrap();
        attempt
            .publish_window(&phase(60, "recovering existing records"))
            .unwrap();
        let handoff = Attempt::current(&home.0).unwrap();
        let original = handoff.status().0;
        assert!(handoff.can_continue());
        assert_eq!(original.end(), at(135));
        assert_eq!(original.hard(), at(180));
        handoff
            .publish_window(&phase(5, "duplicated early snapshot"))
            .unwrap();
        assert_eq!(handoff.status().0.end(), original.end());
        assert!(original.exhausted_at(at(135)));
    }

    #[test]
    fn later_progress_moves_only_the_idle_deadline() {
        let t0 = 1_000_000_000;
        let elapsed = |seconds| t0 + nanos(Duration::from_secs(seconds));
        let budget = |advanced| Budget {
            started: t0,
            advanced: elapsed(advanced),
        };

        assert_eq!(budget(0).end(), elapsed(75));
        assert_eq!(budget(70).end(), elapsed(145));
        assert_eq!(budget(110).end(), elapsed(180));
        assert_eq!(
            budget(175).end() - elapsed(175),
            nanos(Duration::from_secs(5))
        );
        assert_eq!(
            budget(70).limit_reason(),
            "startup made no progress for 75 seconds"
        );
        assert_eq!(
            budget(110).limit_reason(),
            "the 180-second startup limit elapsed"
        );
    }

    #[test]
    fn converting_an_expired_startup_never_moves_its_deadline_into_the_future() {
        let budget = Budget {
            started: 1,
            advanced: 1,
        };
        let before = Instant::now();
        assert!(budget.exhausted() && budget.deadline() <= before);
    }
}
