//! Installs Facade Framework's programs and selects the build the launchers run.
//!
//! Each build has its own folder under `framework/bin/` containing `facade` and `facade-mcp`. The
//! services run from that folder. The two launchers in `framework/bin/` are symbolic links to the
//! selected build's programs on macOS and Linux and copies of those programs on Windows. A run is
//! only ever given a launcher's path, so whatever build started it, its next hook or MCP server is
//! the current build's. The person may replace or uninstall the program they started; a service's
//! own program stays.
//!
//! A build's folder is removed when the launchers move to another build, unless it is the build
//! they moved from, a service still runs from it, or it changed in the last ten minutes.

pub(crate) mod installer;
mod legacy;
#[cfg(windows)]
mod windows;

use std::cmp::Ordering;
use std::fs::File;
use std::io;
#[cfg(unix)]
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, bail, ensure};

#[cfg(unix)]
use std::fs::{OpenOptions, Permissions};
#[cfg(unix)]
use std::os::unix::fs::{FileExt, OpenOptionsExt, PermissionsExt, symlink};

use super::files::same_path;
use super::sockets::ClientSocket;

#[cfg(windows)]
use windows::{copy_from_start, place};

/// Facade Framework's programs by file name: `facade`, then its MCP server, which lies beside it.
#[cfg(unix)]
pub(crate) const PROGRAMS: [&str; 2] = ["facade", "facade-mcp"];

/// Facade Framework's programs by file name: `facade.exe`, then its MCP server, which lies beside it.
#[cfg(windows)]
pub(crate) const PROGRAMS: [&str; 2] = ["facade.exe", "facade-mcp.exe"];

/// The folder in `bin` that holds the keeper's fixed file on macOS (START-66). Its name starts with
/// a dot, so no build is named so and cleaning up builds leaves it.
#[cfg(target_os = "macos")]
const KEEPER_FOLDER: &str = ".keeper";

/// The folder beside a build's programs that holds the ConPTY package, which Windows terminals
/// need.
#[cfg(windows)]
const CONPTY_FOLDER: &str = "conpty";

/// How long a build's folder is kept after it last changed, whatever else holds: a build installed
/// to become the next one is not removed before it does.
const NEW_BUILD_GRACE: Duration = Duration::from_secs(600);

/// How much of a program is compared at a time.
#[cfg(unix)]
const CHUNK_BYTES: usize = 1 << 20;

/// Returns the path to this build's ConPTY package folder on Windows.
#[cfg(windows)]
pub fn conpty_folder() -> anyhow::Result<PathBuf> {
    Ok(Bin::here()?.0.join(crate::build::id()).join(CONPTY_FOLDER))
}

/// The launcher of `program`, `facade` or `facade-mcp`: the path a run is given, with the system's
/// suffix for programs (`facade.exe` on Windows). A name that has the suffix already, as
/// `PROGRAMS`' do, is taken as it is.
pub fn launcher(program: &str) -> anyhow::Result<PathBuf> {
    let suffix = std::env::consts::EXE_SUFFIX;
    let file = match program.strip_suffix(suffix) {
        Some(_) => program.to_string(),
        None => format!("{program}{suffix}"),
    };
    Ok(Bin::here()?.0.join(file))
}

/// Whether `file` is the `facade-mcp` launcher in one of `folders` of the Facade home `home`, where
/// launchers are copies: on Windows. On Unix they are links, which [`same_path`] follows.
pub fn is_copied_relay(file: &Path, home: &Path, folders: &[&str]) -> bool {
    cfg!(windows)
        && (folders.iter()).any(|folder| same_path(file, &home.join(folder).join(PROGRAMS[1])))
}

/// Installs this build's programs and holds them open. The daemon calls this function while holding
/// its service lock. It updates the launchers only after connecting to the keeper or confirming
/// that none is running.
pub fn install_this_build() -> anyhow::Result<HeldPrograms> {
    let program = install_running()?;
    Ok(HeldPrograms::open(&program, &crate::build::id())?)
}

/// Installs the running `facade` and the `facade-mcp` beside it. Returns the path to the installed
/// `facade`.
fn install_running() -> anyhow::Result<PathBuf> {
    let program = crate::build::this_program()?;
    let build = crate::build::id();
    let bin = Bin::here()?;
    let installed = bin.facade(&build)?;
    if bin.current().as_deref() == Some(&build) && installed.is_file() {
        return Ok(installed);
    }
    let _lock = bin.lock()?;
    if bin.current().as_deref() == Some(&build) && installed.is_file() {
        return Ok(installed);
    }
    ensure!(
        bin.should_select(&build)?,
        "Facade Framework {build} is no longer the selected version.\n  Tip: Run {}.",
        bin.launcher().display()
    );
    bin.install_set(&program, &build)
}

/// Installs `program`, a `facade` of build `build`, with the `facade-mcp` beside it, and returns
/// the installed `facade`.
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn install(program: &Path, build: &str) -> anyhow::Result<PathBuf> {
    Bin::here()?.install(program, build)
}

/// The build the launchers point at, if any.
pub fn selected_build() -> Option<String> {
    Bin::here().ok()?.current()
}

/// Fails where `build` is a development build that would have to replace the release `installed` in
/// this home (LIFE-43), and says to use another home.
pub fn refuse_over_release(build: &str, installed: &str) -> anyhow::Result<()> {
    if crate::build::needs_own_home(build, installed) {
        bail!(
            "Development build {build} cannot replace release {installed} in {}.\n  Tip: Set FACADE_HOME to the absolute path of a temporary folder, then try again.",
            super::paths::facade_home()?.display()
        );
    }
    Ok(())
}

/// Checks the invoked build before a daemon command can take service locks.
pub fn check_this_build() -> anyhow::Result<()> {
    Bin::here()?.validate_build(&crate::build::id())
}

/// The location and repair status of the old launchers in `core/bin`. These predate the change of
/// name from Core to Framework.
pub struct LegacyUpgrade {
    /// The folder containing the old launchers.
    pub bin: PathBuf,
    /// The outcome of the repair attempt.
    pub status: LegacyStatus,
}

/// The outcome of an attempt to repair the launchers in `core/bin`.
pub enum LegacyStatus {
    /// The launchers now start the selected build.
    Migrated,
    /// The launchers still start the earlier version because its daemon has running agents. Each
    /// string gives one agent's name and ID as shown to the person.
    Active(Vec<String>),
    /// The launchers still start the earlier version for another reason. The string explains to the
    /// person why the repair was deferred.
    Deferred(String),
}

/// Keeps the pre-rename launcher paths working after a successful install or upgrade.
/// `active_agents` queries the old daemon over the supplied socket for a list of running agents. It
/// checks the daemon's process ID and uses the caller's deadline.
pub(crate) fn repair_legacy_launchers(
    active_agents: impl FnOnce(ClientSocket, u32, Instant) -> anyhow::Result<Vec<String>>,
) -> anyhow::Result<Option<LegacyUpgrade>> {
    legacy::repair(&Bin::here()?, active_agents)
}

/// Switches the home's launchers to this build only if neither service is running or starting.
/// Returns `true` if the switch succeeds or the launchers already point to this build or a newer
/// one. Returns `false` if a service is running or starting and prevents a required switch.
pub fn select_if_idle() -> anyhow::Result<bool> {
    use super::service::{self, Service, startup::Attempt};

    let bin = Bin::here()?;
    let build = crate::build::id();
    if !bin.should_select(&build)? {
        return Ok(true);
    }
    let framework = super::paths::framework_folder()?;
    let live = || -> io::Result<bool> {
        Ok(service::live_holder(&framework, Service::Daemon)?.is_some()
            || service::live_holder(&framework, Service::Keeper)?.is_some()
            || Attempt::current(&framework)
                .is_some_and(|attempt| attempt.launching().unwrap_or(true)))
    };
    if live()? {
        return Ok(false);
    }
    let _lock = bin.lock()?;
    if bin.should_select(&build)? {
        if live()? {
            return Ok(false);
        }
        bin.install_set(&crate::build::this_program()?, &build)?;
        bin.point_at(&build, &[])?;
    }
    Ok(true)
}

/// Checks and installs a candidate before asking the running relay connections to close.
pub fn stage_for_takeover(program: &Path, build: &str) -> anyhow::Result<PathBuf> {
    let bin = Bin::here()?;
    let _lock = bin.lock()?;
    takeover_eligible(&bin, build)?;
    bin.install_set(program, build)
}

/// Publishes an installed candidate after the running daemon cleared its relay connections.
pub fn select_for_takeover(program: &Path, build: &str, running: &[String]) -> anyhow::Result<()> {
    let bin = Bin::here()?;
    if takeover_eligible(&bin, build)? {
        let _lock = bin.lock()?;
        if takeover_eligible(&bin, build)? {
            bin.install_set(program, build)?;
            bin.point_at(build, running)?;
        }
    }
    Ok(())
}

fn takeover_eligible(bin: &Bin, build: &str) -> anyhow::Result<bool> {
    if bin.should_select(build)? {
        return Ok(true);
    }
    ensure!(
        bin.current().as_deref() == Some(build),
        "Facade Framework {build} has been replaced by another version.\n  Tip: Run {}.",
        bin.launcher().display()
    );
    Ok(false)
}

/// Points the launchers at build `build`. Where they pointed at another build, the build folders
/// no longer needed are removed: those of neither build, nor of one in `running`, which services
/// run from, nor changed in the last ten minutes. A process that runs a removed program runs on.
pub fn point_launchers_at(build: &str, running: &[String]) -> anyhow::Result<()> {
    let bin = Bin::here()?;
    if bin.current().as_deref() == Some(build) {
        return Ok(());
    }
    let _lock = bin.lock()?;
    if bin.should_select(build)? {
        bin.point_at(build, running)?;
    }
    ensure!(
        bin.current().as_deref() == Some(build),
        "Facade Framework {build} is no longer the selected version.\n  Tip: Run {}.",
        bin.launcher().display()
    );
    Ok(())
}

/// Runs an ordinary Shell command through the target launcher if the invoked program belongs to
/// another home that supplied this shell's PATH.
pub fn run_in_selected_home() -> anyhow::Result<Option<i32>> {
    let program = crate::build::this_program()?;
    let Some(installed_bin) = super::paths::installed_bin(&program) else {
        return Ok(None);
    };
    let bin = Bin::here()?;
    let launcher = bin.launcher();
    if !launcher.is_file()
        || super::files::real_path(installed_bin)? == super::files::real_path(&bin.0)?
    {
        return Ok(None);
    }
    #[cfg(unix)]
    check_owned_directory(&bin.0)?;
    let mut command = std::process::Command::new(&launcher);
    command.args(std::env::args_os().skip(1));
    #[cfg(unix)]
    let outcome = {
        use std::os::unix::process::CommandExt;
        Err(command.exec())
    };
    #[cfg(windows)]
    let outcome = command
        .status()
        .map(|status| Some(status.code().unwrap_or(1)));
    outcome.with_context(|| format!("could not run {}", launcher.display()))
}

/// A programs' folder: `framework/bin/` of a home, or a test's.
pub(super) struct Bin(PathBuf);

impl Bin {
    /// The programs' folder of the home that this process's `FACADE_HOME` names.
    pub(super) fn here() -> anyhow::Result<Bin> {
        Ok(Bin::of(&super::paths::facade_home()?))
    }

    /// The programs' folder of the Facade home `home`.
    pub(super) fn of(home: &Path) -> Bin {
        Bin::in_framework(&home.join("framework"))
    }

    /// Returns the `Bin` for `framework/bin/` in a Facade home. Pass the path to the home's
    /// `framework/` folder as `framework`.
    pub(super) fn in_framework(framework: &Path) -> Bin {
        Bin(framework.join("bin"))
    }

    fn lock(&self) -> anyhow::Result<File> {
        let file = self.open_lock()?;
        file.lock()
            .context("could not lock the installed programs")?;
        Ok(file)
    }

    pub(super) fn try_lock(&self) -> anyhow::Result<Option<File>> {
        let file = self.open_lock()?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
        }
    }

    fn open_lock(&self) -> anyhow::Result<File> {
        let framework = self
            .0
            .parent()
            .expect("bin is inside the Facade Framework directory");
        #[cfg(unix)]
        if !framework.is_dir() {
            let home = framework.parent().expect("framework is inside the home");
            super::files::create_private_folder_all(home)?;
            check_owned_directory(&home.canonicalize()?)?;
        }
        super::files::create_private_folder_all(framework)?;
        #[cfg(unix)]
        check_owned_directory(framework)?;
        #[cfg(windows)]
        windows::check_managed_directory(framework)?;
        let path = framework.join("programs.lock");
        let file = super::files::private_options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .with_context(|| format!("could not open {}", path.display()))?;
        Ok(file)
    }

    pub(super) fn should_select(&self, candidate: &str) -> anyhow::Result<bool> {
        self.validate_build(candidate)?;
        let Some(current) = self.current() else {
            return Ok(true);
        };
        refuse_over_release(candidate, &current)?;
        match crate::build::compare(candidate, &current) {
            Some(order) => Ok(order == Ordering::Greater),
            None => bail!(
                "Could not compare Facade Framework {candidate} with selected version {current} at {}.\n  Tip: Please use stable versions for both.",
                self.launcher().display()
            ),
        }
    }

    fn validate_build(&self, build: &str) -> anyhow::Result<()> {
        ensure!(
            crate::build::compare(build, build).is_some(),
            "Facade Framework version {build} at {} is invalid or a prerelease.\n  Tip: Please use a stable version.",
            self.launcher().display()
        );
        Ok(())
    }

    /// Build `build`'s folder. A build's name must be one path component.
    fn build(&self, build: &str) -> anyhow::Result<PathBuf> {
        if build.starts_with('.') || !super::files::valid_folder_name(build) {
            anyhow::bail!("{build:?} is not a build's name");
        }
        Ok(self.0.join(build))
    }

    /// Returns the path to the `facade` executable in the folder for `build`.
    pub(super) fn facade(&self, build: &str) -> anyhow::Result<PathBuf> {
        Ok(self.build(build)?.join(PROGRAMS[0]))
    }

    /// Opens the `facade` executable for `build` and returns its path and the open file. On
    /// Windows, the file cannot be deleted or renamed while this handle is open.
    pub(super) fn open_facade(&self, build: &str) -> anyhow::Result<(PathBuf, File)> {
        let facade = self.facade(build)?;
        let held =
            open_held(&facade).with_context(|| format!("could not open {}", facade.display()))?;
        Ok((facade, held))
    }

    /// Returns the path to the `facade` launcher in `framework/bin/`.
    pub(super) fn launcher(&self) -> PathBuf {
        self.0.join(PROGRAMS[0])
    }

    pub(super) fn install_set(&self, program: &Path, build: &str) -> anyhow::Result<PathBuf> {
        let source = program
            .parent()
            .with_context(|| format!("{} has no folder", program.display()))?;
        let server = source.join(PROGRAMS[1]);
        ensure!(
            server.is_file(),
            "missing companion program {}",
            server.display()
        );
        #[cfg(windows)]
        windows::check_conpty(source)?;
        self.install(program, build)
    }

    /// Makes this folder and `build`'s, each private to this user.
    #[cfg(unix)]
    fn make_private(&self, build: &Path) -> anyhow::Result<()> {
        for folder in [&self.0, build] {
            super::files::create_private_folder_all(folder)?;
            check_owned_directory(folder)?;
            std::fs::set_permissions(folder, Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    /// See [`install`]. A `facade` in its build's folder is installed already. Without a
    /// `facade-mcp` beside `program`, only `facade` is installed.
    fn install(&self, program: &Path, build: &str) -> anyhow::Result<PathBuf> {
        let folder = self.build(build)?;
        let installed = folder.join(PROGRAMS[0]);
        if program.parent() == Some(folder.as_path()) {
            return Ok(installed);
        }
        self.make_private(&folder)?;
        let Some(source_folder) = program.parent() else {
            anyhow::bail!("{} has no folder", program.display());
        };
        let link = test_links();
        let server = source_folder.join(PROGRAMS[1]);
        let mut sources = vec![(program.to_path_buf(), PROGRAMS[0])];
        if server.exists() {
            sources.push((server, PROGRAMS[1]));
        }
        for (source, name) in sources {
            if let Err(err) = place(&source, &folder.join(name), link) {
                let (source, folder) = (source.display(), folder.display());
                anyhow::bail!("{source} could not be installed in {folder}: {err}");
            }
        }
        if cfg!(debug_assertions) {
            carry_test_build(program, &installed)?;
        }
        // Marked as changed now, so that another build's start leaves it while it waits to become
        // current.
        let _ = mark_changed(&folder);
        Ok(installed)
    }

    /// The build the `facade` launcher points into.
    #[cfg(unix)]
    pub(super) fn current(&self) -> Option<String> {
        let target = PROGRAMS
            .iter()
            .find_map(|name| std::fs::read_link(self.0.join(name)).ok())?;
        let first = target.iter().next()?;
        Some(first.to_string_lossy().into_owned())
    }

    /// See [`point_launchers_at`]. Where the launchers pointed at `build` already, nothing is
    /// removed.
    pub(super) fn point_at(&self, build: &str, running: &[String]) -> anyhow::Result<()> {
        self.build(build)?;
        let before = self.current();
        self.link_launchers(build)?;
        if cfg!(debug_assertions) {
            let program = self.facade(build)?;
            carry_test_build(&program, &self.launcher())?;
        }
        match before {
            Some(before) if before != build => self.remove_builds_but(&[build, &before], running),
            _ => Ok(()),
        }
    }

    /// Points each launcher at `build`'s program, by a link relative to this folder, where it does
    /// not already.
    #[cfg(unix)]
    fn link_launchers(&self, build: &str) -> anyhow::Result<()> {
        check_owned_directory(&self.0)?;
        check_owned_directory(&self.build(build)?)?;
        for name in PROGRAMS.into_iter().rev() {
            let target = Path::new(build).join(name);
            let launcher = self.0.join(name);
            if std::fs::read_link(&launcher).ok().as_ref() != Some(&target) {
                make_in_place(&launcher, |fresh| symlink(&target, fresh))?;
            }
        }
        Ok(())
    }

    /// The home's fixed keeper file, `.keeper/facade`, given `image`'s bytes as an install gives
    /// a build's programs: the same bytes again change nothing, and other bytes come as a new file
    /// renamed into place, so a keeper already running from it runs on (START-66).
    #[cfg(target_os = "macos")]
    pub(super) fn keeper_image(&self, image: &Path) -> anyhow::Result<PathBuf> {
        let folder = self.0.join(KEEPER_FOLDER);
        let keeper = folder.join(PROGRAMS[0]);
        let _lock = self.lock()?;
        self.make_private(&folder)?;
        if let Err(err) = place(image, &keeper, test_links()) {
            let (image, keeper) = (image.display(), keeper.display());
            anyhow::bail!("Could not copy {image} to {keeper}: {err}");
        }
        if cfg!(debug_assertions) {
            carry_test_build(image, &keeper)?;
        }
        Ok(keeper)
    }

    /// Removes every build folder but those of `kept`, of `running`, and those changed lately.
    /// Nothing else here is a build's folder: the launchers, and files and folders whose name
    /// starts with a dot, which an install is making.
    fn remove_builds_but(&self, kept: &[&str], running: &[String]) -> anyhow::Result<()> {
        let changed_lately = |entry: &std::fs::DirEntry| {
            let changed = entry.metadata().and_then(|meta| meta.modified());
            changed.is_ok_and(|at| at.elapsed().unwrap_or_default() < NEW_BUILD_GRACE)
        };
        for entry in std::fs::read_dir(&self.0)?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let needed = kept.contains(&name.as_str())
                || running.contains(&name)
                || PROGRAMS.contains(&name.as_str())
                || name.starts_with('.')
                || changed_lately(&entry);
            if !needed && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        Ok(())
    }
}

/// A build's programs, held open by the daemon since it installed them, so that what the person
/// deletes while it runs can be put back: macOS cannot open a deleted file again by its path.
pub struct HeldPrograms {
    /// The programs' folder the build was installed in, where it is put back.
    bin: Bin,
    build: String,
    programs: Vec<(&'static str, File)>,
    /// Held while putting back, whose new files are named after this process: two at once would
    /// collide.
    restoring: Mutex<()>,
}

/// Opens a program to hold it. On Windows nobody may delete or rename it meanwhile: it is opened
/// without `FILE_SHARE_DELETE`.
fn open_held(program: &Path) -> io::Result<File> {
    #[cfg(unix)]
    return File::open(program);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(program)
    }
}

impl HeldPrograms {
    /// Opens `program`, the installed `facade` of build `build`, and the `facade-mcp` beside it
    /// where there is one. `program` is in its build's folder, `<bin>/<build>/facade`: what is
    /// missing is put back in that `<bin>`, never in another home's.
    pub(crate) fn open(program: &Path, build: &str) -> io::Result<HeldPrograms> {
        let Some(bin) = program.parent().and_then(Path::parent) else {
            let message = format!("{} is not in a build's folder", program.display());
            return Err(io::Error::new(io::ErrorKind::InvalidInput, message));
        };
        let facade = open_held(program)?;
        let server = program.parent().map(|folder| folder.join(PROGRAMS[1]));
        let server = server.and_then(|server| open_held(&server).ok());
        let mut programs = vec![(PROGRAMS[0], facade)];
        programs.extend(server.map(|server| (PROGRAMS[1], server)));
        Ok(HeldPrograms {
            bin: Bin(bin.to_path_buf()),
            build: build.to_string(),
            programs,
            restoring: Mutex::default(),
        })
    }

    /// Puts back what is missing of this build's programs, their folders, and the launchers. The
    /// launchers keep naming another build's programs, as while a newer build is on trial; they
    /// are pointed here only where one of them is missing.
    pub(super) fn restore(&self) -> anyhow::Result<()> {
        let _alone = self
            .restoring
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let bin = &self.bin;
        let folder = bin.build(&self.build)?;
        let gone_from = |place: &Path| {
            let gone = self
                .programs
                .iter()
                .filter(|(name, _)| !place.join(name).is_file());
            gone.collect::<Vec<_>>()
        };
        if gone_from(&folder).is_empty() && gone_from(&bin.0).is_empty() {
            return Ok(());
        }
        let _lock = bin.lock()?;
        bin.make_private(&folder)?;
        for (name, file) in gone_from(&folder) {
            make_in_place(&folder.join(name), |fresh| copy_from_start(file, fresh))?;
        }
        if !gone_from(&bin.0).is_empty() {
            let selected = bin.current().unwrap_or_else(|| self.build.clone());
            bin.link_launchers(&selected)?;
            if cfg!(debug_assertions) {
                let program = bin.facade(&selected)?;
                carry_test_build(&program, &bin.launcher())?;
            }
        }
        Ok(())
    }

    /// The `facade-mcp` launcher, a run's MCP server, once what is missing is put back.
    pub fn facade_mcp(&self) -> PathBuf {
        self.launcher(PROGRAMS[1])
    }

    /// The `facade` launcher, which a run's hooks call, once what is missing is put back.
    pub fn facade_launcher(&self) -> PathBuf {
        self.launcher(PROGRAMS[0])
    }

    /// `program`'s launcher, after putting back what is missing, so that a run is never given a
    /// path to nothing. A failure to put back is logged.
    fn launcher(&self, program: &str) -> PathBuf {
        if let Err(err) = self.restore() {
            let message = format!("Could not restore the Facade Framework programs: {err:#}");
            super::log::write("daemon", "warn", &message);
        }
        self.bin.0.join(program)
    }
}

// Files.

#[cfg(unix)]
fn check_owned_directory(path: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::MetadataExt;

    let metadata = std::fs::symlink_metadata(path)
        .with_context(|| format!("could not inspect {}", path.display()))?;
    // SAFETY: getuid reads this process's user ID.
    ensure!(
        metadata.is_dir() && metadata.uid() == unsafe { libc::getuid() },
        "Could not use {}. The path must point to a folder that belongs to your current user account.\n  \
         Tip: Please check that this is a folder, not a file or symbolic link. If it belongs to another \
         account, change its owner to the account running Facade Framework.",
        path.display()
    );
    Ok(())
}

/// Whether a test of a debug build asks for links in place of copies: copies of each test's
/// programs would fill the Linux test volume, and macOS checks every new copy the first time it
/// runs.
fn test_links() -> bool {
    cfg!(debug_assertions) && std::env::var_os("FACADE_TEST_LINK_PROGRAMS").is_some()
}

/// Puts `source` at `target`. With `link`, a link to the file `source` is, never to a link on the
/// way, which could lead back to `target`. Else a private copy, made only where `target` holds
/// other bytes. Either way the new file is made beside `target` and renamed onto it, so a process
/// already running the file there runs on.
#[cfg(unix)]
fn place(source: &Path, target: &Path, link: bool) -> io::Result<()> {
    if !link {
        if same_contents(source, target) {
            return Ok(());
        }
        return make_in_place(target, |fresh| {
            std::fs::copy(source, fresh)?;
            std::fs::set_permissions(fresh, Permissions::from_mode(0o700))
        });
    }
    let file = source.canonicalize()?;
    if std::fs::read_link(target).ok().as_ref() == Some(&file) {
        return Ok(());
    }
    make_in_place(target, |fresh| symlink(&file, fresh))
}

/// Sets the folder `folder`'s modification time to now. Windows opens a folder only with backup
/// semantics, and needs the right to write its attributes to set its times.
fn mark_changed(folder: &Path) -> io::Result<()> {
    #[cfg(unix)]
    let opened = File::open(folder);
    #[cfg(windows)]
    let opened = {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES,
        };
        std::fs::OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(folder)
    };
    opened?.set_modified(SystemTime::now())
}

/// In a test of a debug build: puts the file that names the build `source` plays
/// ([`crate::build::TEST_BUILD_SUFFIX`]) beside `target` as well, or removes one there where
/// `source` has none, so that `target` plays the same build.
fn carry_test_build(source: &Path, target: &Path) -> io::Result<()> {
    let beside = |program: &Path| {
        let mut name = program.file_name().unwrap_or_default().to_os_string();
        name.push(crate::build::TEST_BUILD_SUFFIX);
        program.with_file_name(name)
    };
    let (from, to) = (beside(source), beside(target));
    if from == to {
        return Ok(());
    }
    match std::fs::copy(&from, &to) {
        Ok(_) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound && !from.exists() => {
            match std::fs::remove_file(&to) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
                _ => Ok(()),
            }
        }
        Err(err) => Err(err),
    }
}

/// Makes `target` anew: `make` writes it under a name of this process's own beside it, which is
/// then renamed onto `target`. Where either fails, nothing `make` wrote is left.
fn make_in_place(target: &Path, make: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let fresh = target.with_file_name(format!(".{name}.{}", std::process::id()));
    let _ = std::fs::remove_file(&fresh);
    match make(&fresh).and_then(|()| std::fs::rename(&fresh, target)) {
        Ok(()) => Ok(()),
        Err(err) => {
            let _ = std::fs::remove_file(&fresh);
            Err(err)
        }
    }
}

/// Whether `a` and `b` hold the same bytes; false where either cannot be read. Compares a chunk at
/// a time and stops at the first difference, so a program is never read whole.
#[cfg(unix)]
fn same_contents(a: &Path, b: &Path) -> bool {
    let (Ok(a), Ok(b)) = (File::open(a), File::open(b)) else {
        return false;
    };
    let size = |file: &File| file.metadata().map(|meta| meta.len()).ok();
    match (size(&a), size(&b)) {
        (Some(a), Some(b)) if a == b => {}
        _ => return false,
    }
    let (mut ours, mut theirs) = (vec![0; CHUNK_BYTES], vec![0; CHUNK_BYTES]);
    let mut offset = 0;
    loop {
        let read = match a.read_at(&mut ours, offset) {
            Ok(0) => return true,
            Ok(read) => read,
            Err(_) => return false,
        };
        let theirs = &mut theirs[..read];
        if b.read_exact_at(theirs, offset).is_err() || ours[..read] != *theirs {
            return false;
        }
        offset += read as u64;
    }
}

/// Copies all of the open `file`, from its start whatever its position, into `to`, a new file that
/// only this user can read or run.
#[cfg(unix)]
fn copy_from_start(file: &File, to: &Path) -> io::Result<()> {
    let mut copy = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o700)
        .open(to)?;
    io::copy(&mut FromStart { file, offset: 0 }, &mut copy).map(drop)
}

/// Reads a file from an offset of its own, leaving the file's position alone.
#[cfg(unix)]
struct FromStart<'a> {
    file: &'a File,
    offset: u64,
}

#[cfg(unix)]
impl Read for FromStart<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.file.read_at(buffer, self.offset)?;
        self.offset += read as u64;
        Ok(read)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::MetadataExt;

    use super::*;
    use crate::test_support::TestFolder;

    /// A source folder with both programs, `facade` holding `facade`.
    fn sources(folder: &Path, facade: &str) -> PathBuf {
        let source = folder.join("source");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("facade"), facade).unwrap();
        std::fs::write(source.join("facade-mcp"), "server").unwrap();
        source.join("facade")
    }

    /// The names in `bin`, sorted.
    fn names(bin: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(bin)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Makes every folder in `bin` an hour old, so that only the rules keep it.
    fn age(bin: &Path) {
        let old = SystemTime::now() - Duration::from_secs(3600);
        for entry in std::fs::read_dir(bin).unwrap().flatten() {
            if entry.file_type().unwrap().is_dir() {
                File::open(entry.path()).unwrap().set_modified(old).unwrap();
            }
        }
    }

    /// START-66: the keeper's fixed file takes a build's bytes as an install does, the same bytes
    /// once and other bytes as a new file, and cleaning up builds leaves it.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_keeper_s_file_follows_the_selected_build_and_outlives_cleanup() {
        let folder = TestFolder::new("programs-keeper");
        let bin = Bin(folder.join("bin"));
        let one = sources(&folder.join("one"), "facade one");
        let one = bin.install(&one, "0.2.0").unwrap();
        let keeper = bin.keeper_image(&one).unwrap();
        assert_eq!(keeper, folder.join("bin/.keeper/facade"));
        assert_eq!(std::fs::read_to_string(&keeper).unwrap(), "facade one");
        let first = std::fs::metadata(&keeper).unwrap().ino();
        bin.keeper_image(&one).unwrap();
        assert_eq!(std::fs::metadata(&keeper).unwrap().ino(), first);
        let two = sources(&folder.join("two"), "facade two");
        let two = bin.install(&two, "0.2.1").unwrap();
        bin.keeper_image(&two).unwrap();
        assert_eq!(std::fs::read_to_string(&keeper).unwrap(), "facade two");
        assert_ne!(std::fs::metadata(&keeper).unwrap().ino(), first);
        age(&bin.0);
        bin.remove_builds_but(&["0.2.1"], &[]).unwrap();
        assert_eq!(names(&bin.0), [".keeper", "0.2.1"]);
    }

    /// START-66: a copy failure names both files and keeps the system's reason without a prefix.
    #[cfg(target_os = "macos")]
    #[test]
    fn start_66_a_keeper_copy_failure_has_the_nested_reason() {
        let folder = TestFolder::new("keeper-copy-error");
        let bin = Bin(folder.join("bin"));
        let image = folder.join("missing-image");
        let keeper = bin.0.join(KEEPER_FOLDER).join(PROGRAMS[0]);
        let cause = File::open(&image).unwrap_err();
        let error = bin.keeper_image(&image).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "Could not copy {} to {}: {cause}",
                image.display(),
                keeper.display()
            )
        );
    }

    /// A build's programs are copied into its folder once: the same bytes again change nothing, and
    /// other bytes come as a new file renamed into place, so a process that has the file before it
    /// open reads it whole.
    #[test]
    fn a_build_s_programs_are_copied_once_and_replaced_by_a_new_file() {
        let folder = TestFolder::new("programs-install");
        let bin = folder.join("bin");
        let program = sources(&folder, "facade one");
        let installed = Bin(bin.clone()).install(&program, "0.2.0").unwrap();
        assert_eq!(installed, bin.join("0.2.0/facade"));
        assert_eq!(
            std::fs::read_to_string(bin.join("0.2.0/facade-mcp")).unwrap(),
            "server"
        );
        for path in [
            bin.clone(),
            bin.join("0.2.0"),
            installed.clone(),
            bin.join("0.2.0/facade-mcp"),
        ] {
            assert_eq!(
                std::fs::metadata(&path).unwrap().mode() & 0o777,
                0o700,
                "{}",
                path.display()
            );
        }
        let first = std::fs::metadata(&installed).unwrap().ino();
        Bin(bin.clone()).install(&program, "0.2.0").unwrap();
        assert_eq!(
            std::fs::metadata(&installed).unwrap().ino(),
            first,
            "the same bytes are left as they are"
        );
        let open = File::open(&installed).unwrap();
        std::fs::write(&program, "facade two").unwrap();
        Bin(bin.clone()).install(&program, "0.2.0").unwrap();
        assert_eq!(std::fs::read_to_string(&installed).unwrap(), "facade two");
        assert_ne!(
            std::fs::metadata(&installed).unwrap().ino(),
            first,
            "other bytes come as a new file"
        );
        assert_eq!(
            std::io::read_to_string(&open).unwrap(),
            "facade one",
            "the file before it stays whole for whoever has it open"
        );
        assert_eq!(
            Bin(bin.clone()).install(&installed, "0.2.0").unwrap(),
            installed,
            "a program in its build's folder is installed"
        );
        std::fs::remove_file(folder.join("source/facade-mcp")).unwrap();
        Bin(bin.clone()).install(&program, "0.2.1").unwrap();
        assert!(
            bin.join("0.2.1/facade").exists() && !bin.join("0.2.1/facade-mcp").exists(),
            "a missing server is left out"
        );
        assert!(
            Bin(bin.clone()).install(&program, "../x").is_err(),
            "a build's name is one path component"
        );
    }

    /// A linked install names the file its source is: a source run through a link, as a command run
    /// through a launcher is, would otherwise make a link that leads back to itself.
    #[test]
    fn a_linked_install_names_the_file_its_source_is() {
        let folder = TestFolder::new("programs-linked");
        let program = sources(&folder, "facade");
        let through = folder.join("through");
        std::os::unix::fs::symlink(&program, &through).unwrap();
        let target = folder.join("installed");
        place(&through, &target, true).unwrap();
        assert_eq!(
            std::fs::read_link(&target).unwrap(),
            program.canonicalize().unwrap()
        );
        place(&through, &target, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "facade",
            "the same link again changes nothing"
        );
    }

    /// An install that fails leaves no file of its own behind.
    #[test]
    fn a_failed_install_leaves_nothing_of_its_own() {
        let folder = TestFolder::new("programs-failed");
        let bin = folder.join("bin");
        let program = sources(&folder, "facade");
        // A folder where the program goes: the copy is made, and its rename fails.
        std::fs::create_dir_all(bin.join("0.2.0/facade/in-the-way")).unwrap();
        assert!(Bin(bin.clone()).install(&program, "0.2.0").is_err());
        assert_eq!(names(&bin.join("0.2.0")), ["facade"], "the copy is gone");
    }

    /// The launchers point at the current build. At a switch, the build before stays, as does one a
    /// service runs from and one changed in the last ten minutes, and every other goes. A start of
    /// the build the launchers point at already lets nothing go.
    #[test]
    fn the_launchers_point_at_the_current_build_and_a_switch_keeps_what_may_run() {
        let folder = TestFolder::new("programs-launchers");
        let bin = folder.join("bin");
        let program = sources(&folder, "facade");
        for build in ["0.1.0", "0.2.0", "0.2.1", "0.3.0"] {
            Bin(bin.clone()).install(&program, build).unwrap();
        }
        Bin(bin.clone()).point_at("0.2.0", &[]).unwrap();
        assert_eq!(
            std::fs::read_link(bin.join("facade")).unwrap(),
            Path::new("0.2.0/facade")
        );
        assert_eq!(
            std::fs::read_to_string(bin.join("facade-mcp")).unwrap(),
            "server",
            "the links are relative to the folder"
        );
        assert_eq!(Bin(bin.clone()).current().as_deref(), Some("0.2.0"));
        assert_eq!(
            names(&bin),
            ["0.1.0", "0.2.0", "0.2.1", "0.3.0", "facade", "facade-mcp"],
            "builds installed just now all stay"
        );
        age(&bin);
        Bin(bin.clone())
            .point_at("0.2.1", &["0.1.0".to_string()])
            .unwrap();
        assert_eq!(Bin(bin.clone()).current().as_deref(), Some("0.2.1"));
        assert_eq!(
            names(&bin),
            ["0.1.0", "0.2.0", "0.2.1", "facade", "facade-mcp"],
            "0.3.0 goes; 0.2.0 was the build before, and a service runs 0.1.0"
        );
        age(&bin);
        Bin(bin.clone()).point_at("0.2.1", &[]).unwrap();
        assert_eq!(
            names(&bin),
            ["0.1.0", "0.2.0", "0.2.1", "facade", "facade-mcp"],
            "the current build starting again lets nothing go"
        );
        age(&bin);
        Bin(bin.clone()).install(&program, "0.1.0").unwrap();
        Bin(bin.clone()).point_at("0.2.0", &[]).unwrap();
        assert_eq!(
            names(&bin),
            ["0.1.0", "0.2.0", "0.2.1", "facade", "facade-mcp"],
            "0.1.0, installed again just now, stays"
        );
    }

    /// What the person deletes of the current build's programs and launchers is put back from the
    /// programs held open, and nothing changes where nothing is missing.
    #[test]
    fn what_is_deleted_is_put_back_from_the_programs_held_open() {
        let folder = TestFolder::new("programs-held");
        let bin = folder.join("bin");
        let installed = Bin(bin.clone())
            .install(&sources(&folder, "facade"), "0.2.0")
            .unwrap();
        Bin(bin.clone()).point_at("0.2.0", &[]).unwrap();
        let held = HeldPrograms::open(&installed, "0.2.0").unwrap();
        let first = std::fs::metadata(&installed).unwrap().ino();
        held.restore().unwrap();
        assert_eq!(
            std::fs::metadata(&installed).unwrap().ino(),
            first,
            "nothing missing, nothing changes"
        );
        std::fs::remove_dir_all(&bin).unwrap();
        held.restore().unwrap();
        assert_eq!(
            (
                std::fs::read_to_string(bin.join("facade")).unwrap(),
                std::fs::read_to_string(bin.join("facade-mcp")).unwrap()
            ),
            ("facade".into(), "server".into())
        );
        assert_eq!(
            std::fs::read_link(bin.join("facade-mcp")).unwrap(),
            Path::new("0.2.0/facade-mcp")
        );
        for path in [
            bin.clone(),
            bin.join("0.2.0"),
            installed.clone(),
            bin.join("0.2.0/facade-mcp"),
        ] {
            assert_eq!(
                std::fs::metadata(&path).unwrap().mode() & 0o777,
                0o700,
                "{}",
                path.display()
            );
        }
        std::fs::remove_file(bin.join("facade")).unwrap();
        held.restore().unwrap();
        assert_eq!(
            std::fs::read_link(bin.join("facade")).unwrap(),
            Path::new("0.2.0/facade"),
            "a launcher alone is put back"
        );
        // Launchers that name another build's programs stay, as while a newer build is on trial;
        // this build's are put back.
        Bin(bin.clone())
            .install(&sources(&folder, "facade"), "0.1.9")
            .unwrap();
        Bin(bin.clone())
            .point_at("0.1.9", &["0.2.0".into()])
            .unwrap();
        std::fs::remove_dir_all(bin.join("0.2.0")).unwrap();
        held.restore().unwrap();
        assert_eq!(
            std::fs::read_link(bin.join("facade")).unwrap(),
            Path::new("0.1.9/facade"),
            "the launchers stay"
        );
        assert!(
            installed.is_file() && bin.join("0.2.0/facade-mcp").is_file(),
            "this build's programs are back"
        );
    }
}
