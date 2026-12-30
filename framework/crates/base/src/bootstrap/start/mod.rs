//! Starts the keeper and the daemon using the installed programs. Can switch the launchers to this
//! build before startup if neither service is running. Records the daemon's build ID once the
//! daemon has read all pending terminal output before a takeover.

mod desktop;

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::Context;

use super::install::Bin;
use super::service::startup::{self, Attempt, Claim, Failure};
use super::service::{self, Candidate, Service};
use crate::platform::{paths, test_points};

pub use desktop::outside_desktop;

/// Switches the home's launchers to this build only if neither service is running or starting.
/// Returns `true` if the switch succeeds or the launchers already point to this build or a newer
/// one. Returns `false` if a service is running or starting and prevents a required switch.
pub fn select_if_idle() -> anyhow::Result<bool> {
    let bin = Bin::here()?;
    if !bin.should_select(&crate::platform::build::id())? {
        return Ok(true);
    }
    let framework = paths::framework_folder()?;
    let busy = || -> io::Result<bool> {
        Ok(service::live_holder(&framework, Service::Daemon)?.is_some()
            || service::live_holder(&framework, Service::Keeper)?.is_some()
            || Attempt::current(&framework)
                .is_some_and(|attempt| attempt.launching().unwrap_or(true)))
    };
    if busy()? {
        return Ok(false);
    }
    let _lock = bin.lock()?;
    select_this_build(&bin, busy)
}

/// Returns `true` without installing anything if the launchers already point to this build or a
/// newer one. Otherwise, installs this build and calls `busy`. If `busy` returns `true`, leaves the
/// launchers unchanged and returns `false`. Otherwise, switches the launchers to this build and
/// returns `true`. The caller must hold the installation lock.
fn select_this_build(bin: &Bin, busy: impl Fn() -> io::Result<bool>) -> anyhow::Result<bool> {
    let build = crate::platform::build::id();
    if bin.should_select(&build)? {
        bin.install_set(&crate::platform::build::this_program()?, &build)?;
        if busy()? {
            return Ok(false);
        }
        bin.point_at(&build, &[])?;
    }
    Ok(true)
}

/// What a request to start the keeper of a sleeping home did.
pub enum KeeperStart {
    /// This command started it.
    Started {
        /// The keeper.
        candidate: Candidate,
        /// Why the account's desktop session could not start the services, which this command then
        /// started in its own login (NET-56).
        desktop_failure: Option<String>,
    },
    /// The services are running, or another command is starting them.
    Underway,
    /// The last start failed, and the caller asked to be told of that failure instead.
    Failed(Failure),
}

/// Selects the installed programs and commits one keeper candidate for a sleeping home. Starts
/// nothing if the last start failed at or after `failed_since`, a time on the clock of
/// [`startup::now`]. On Windows, a command in a login without a desktop has the account's desktop
/// session start it (NET-56).
pub fn start_keeper(failed_since: u64) -> anyhow::Result<KeeperStart> {
    let bin = Bin::here()?;
    let framework = paths::framework_folder()?;
    let reservation = match Attempt::reserve(&framework, failed_since)? {
        Claim::Start(reservation) => reservation,
        Claim::Underway => return Ok(KeeperStart::Underway),
        Claim::Failed(failure) => return Ok(KeeperStart::Failed(failure)),
    };
    let attempt = &reservation.attempt;
    let Some(lock) = bin.try_lock()? else {
        return Ok(KeeperStart::Underway);
    };

    test_points::gate_for_test("startup-selecting-programs");
    let selected = select_this_build(&bin, || startup::live(&framework));
    drop(lock);
    if let Err(error) = selected {
        let _ = attempt.launch_failed(&framework, "selecting programs", &format!("{error:#}"));
        return Err(error);
    }

    if startup::live(&framework)? {
        return Ok(KeeperStart::Underway);
    }
    attempt.record("launcher", "programs selected")?;
    #[cfg(windows)]
    let (reservation, desktop_failure) =
        match desktop::start_in_desktop(&bin, &framework, reservation, failed_since)? {
            Some(kept) => kept,
            None => return Ok(KeeperStart::Underway),
        };
    #[cfg(unix)]
    let desktop_failure = None;
    let attempt = &reservation.attempt;
    test_points::gate_for_test("startup-before-keeper-create");
    let candidate = launch_selected(&bin, Service::Keeper, attempt, Some(&reservation.lease));
    let (_, candidate) = match candidate {
        Ok(candidate) => candidate,
        Err(error) => {
            let _ = attempt.launch_failed(&framework, "starting the keeper", &format!("{error:#}"));
            return Err(error);
        }
    };
    test_points::mark_for_test(&format!("keeper-created-{}", candidate.pid()));
    test_points::gate_for_test("startup-after-keeper-create");
    attempt.candidate(candidate.pid())?;
    Ok(KeeperStart::Started {
        candidate,
        desktop_failure,
    })
}

/// Starts the daemon image from the installed selection in the already active attempt.
pub fn start_daemon(framework: &Path, attempt: &Attempt) -> anyhow::Result<(PathBuf, Candidate)> {
    launch_selected(&Bin::here()?, Service::Daemon, attempt, None).inspect_err(|error| {
        let _ = attempt.launch_failed(framework, "starting the daemon", &format!("{error:#}"));
    })
}

/// The reason a service cannot start when the home has no selected build: the daemon or keeper
/// start, and the program a keeper that the daemon starts runs from.
const NO_PUBLISHED_VERSION: &str = "No Facade Framework version has been published";

fn launch_selected(
    bin: &Bin,
    service: Service,
    attempt: &Attempt,
    lease: Option<&File>,
) -> anyhow::Result<(PathBuf, Candidate)> {
    let home = paths::facade_home()?;
    let launch = |build: &str| {
        let start = |image: &Path| {
            service::launch(service, &home, image, Some(attempt), lease).with_context(|| {
                format!(
                    "Could not start {} from {}",
                    service.command(),
                    image.display()
                )
            })
        };
        let (image, held) = bin.open_facade(build)?;
        #[cfg(windows)]
        if service == Service::Daemon
            && let Some((launcher, _pinned)) = bin.matching_daemon_launcher(build, &held)
            && let Ok(candidate) = start(&launcher)
        {
            return Ok((launcher, candidate));
        }
        // On macOS the keeper starts from the home's fixed file (START-66).
        #[cfg(target_os = "macos")]
        let image = match service {
            Service::Keeper => bin.keeper_image(&image)?,
            Service::Daemon => image,
        };
        let candidate = start(&image);
        drop(held);
        Ok((image, candidate?))
    };
    let build = bin.current().context(NO_PUBLISHED_VERSION)?;
    launch(&build).or_else(|error| {
        if let Some(newer) = bin.current().filter(|newer| newer != &build) {
            launch(&newer)
        } else {
            Err(error)
        }
    })
}

/// Finds the keeper executable for `home` and starts a keeper for the daemon already running there.
/// If neither service is running, use [`start_keeper`].
pub fn start_keeper_for_daemon(home: &Path) -> anyhow::Result<Candidate> {
    let program = keeper_program(home)?;
    service::launch(Service::Keeper, home, &program, None, None)
}

/// The program a keeper that the daemon of the Facade home `home` starts runs from: on macOS the
/// home's one fixed file, given the selected build's `facade` first, as macOS remembers folder
/// access by the path of the keeper's program (START-66); elsewhere the home's `facade` launcher.
fn keeper_program(home: &Path) -> anyhow::Result<PathBuf> {
    let bin = Bin::of(home);
    #[cfg(target_os = "macos")]
    {
        let build = bin.current().context(NO_PUBLISHED_VERSION)?;
        let image = bin.facade(&build)?;
        bin.keeper_image(&image)
    }
    #[cfg(not(target_os = "macos"))]
    Ok(bin.launcher())
}

const CLEAN_END: &str = "clean-end";

/// Records that this build drained its terminal output before the takeover.
pub fn mark_clean_end(framework: &Path) -> io::Result<()> {
    std::fs::write(framework.join(CLEAN_END), crate::platform::build::id())
}

/// Takes the previous daemon's note before recovering its terminals.
pub fn take_clean_end(framework: &Path) -> bool {
    std::fs::remove_file(framework.join(CLEAN_END)).is_ok()
}

/// Checks that a cleanly ended daemon left a newer published build to start.
#[cfg(windows)]
pub fn clean_end_left_newer_build(framework: &Path) -> bool {
    let Ok(previous) = std::fs::read_to_string(framework.join(CLEAN_END)) else {
        return false;
    };
    Bin::in_framework(framework)
        .current()
        .is_some_and(|current| crate::platform::build::takes_over(&current, &previous))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestFolder;

    /// The keeper's program is the one of the home it is asked for, whatever this process's own is.
    #[cfg(unix)]
    #[test]
    fn the_keeper_s_program_is_of_the_home_it_is_started_for() {
        let home = TestFolder::new("programs-keeper-home");
        assert_ne!(paths::facade_home().unwrap(), *home);
        let bin = Bin::of(&home);
        let source = home.join("source");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("facade"), "its facade").unwrap();
        std::fs::write(source.join("facade-mcp"), "server").unwrap();
        bin.install_set(&source.join("facade"), "0.2.0").unwrap();
        bin.point_at("0.2.0", &[]).unwrap();
        let keeper = keeper_program(&home).unwrap();
        assert!(
            keeper.starts_with(home.join("framework/bin")),
            "{}",
            keeper.display()
        );
        assert_eq!(std::fs::read_to_string(&keeper).unwrap(), "its facade");
    }

    #[cfg(windows)]
    #[test]
    fn a_clean_takeover_needs_both_the_note_and_a_newer_selection() {
        let home = TestFolder::new("published-takeover");
        let bin = home.join("bin");
        std::fs::create_dir(&bin).unwrap();
        let selection = bin.join("current-build");
        let note = home.join(CLEAN_END);
        let published = || clean_end_left_newer_build(&home);

        std::fs::write(&selection, "0.1.7").unwrap();
        assert!(!published());
        std::fs::write(&note, "0.1.8").unwrap();
        assert!(!published());
        std::fs::write(&note, "0.1.7").unwrap();
        assert!(!published());
        std::fs::write(&note, "0.1.6").unwrap();
        assert!(published());
        assert!(take_clean_end(&home));
        assert!(!published());
    }
}
