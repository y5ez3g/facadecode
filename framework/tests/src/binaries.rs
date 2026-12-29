//! Locates the workspace programs used by scenario tests.

use std::env::consts::EXE_SUFFIX;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// Paths to the programs under test.
pub struct TestBinaries {
    pub facade: PathBuf,
    pub mcp: PathBuf,
    pub fakecli: PathBuf,
}

static TEST_BINARIES: OnceLock<TestBinaries> = OnceLock::new();

/// The profile folder of this program: target/<profile> from target/<profile>/deps/<test> or
/// target/<profile>/<program>.
fn profile_folder() -> PathBuf {
    let exe = std::env::current_exe().expect("test executable path");
    let mut dir = exe
        .parent()
        .expect("test executable must have a parent folder")
        .to_path_buf();
    if dir.file_name().is_some_and(|name| name == "deps") {
        dir.pop();
    }
    dir
}

/// Has the programs under test be the installed build in `folder`, its `facade` and `facade-mcp`,
/// with the workspace's fake CLI, built here when run through Cargo. A test home's `PATH` gets
/// `programs`, a folder of links to the three. Call it before anything uses [`test_binaries`].
pub fn use_installed_build(folder: &Path, programs: &Path) -> &'static TestBinaries {
    facade_base::test_support::reject_live_home();
    let dir = profile_folder();
    if let Some(cargo) = std::env::var_os("CARGO") {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("the workspace folder");
        let mut build = Command::new(cargo);
        build.current_dir(workspace).args([
            "build",
            "--quiet",
            "-p",
            "facade-scenarios",
            "--bin",
            "facade-fakecli",
        ]);
        if dir.file_name().is_some_and(|name| name == "release") {
            build.arg("--release");
        }
        let status = build.status().expect("could not run cargo");
        assert!(status.success(), "building facade-fakecli failed");
    }
    let folder = &build_folder(folder);
    let installed = |name: &str| {
        let program = folder.join(format!("{name}{EXE_SUFFIX}"));
        assert!(program.exists(), "{} is missing", program.display());
        std::path::absolute(&program).expect("the installed program's path")
    };
    let fakecli = dir.join(format!("facade-fakecli{EXE_SUFFIX}"));
    assert!(
        fakecli.exists(),
        "build it first: cargo build -p facade-scenarios --bin facade-fakecli"
    );
    let bins = TestBinaries {
        facade: installed("facade"),
        mcp: installed("facade-mcp"),
        fakecli: programs.join(format!("facade-fakecli{EXE_SUFFIX}")),
    };
    std::fs::create_dir_all(programs).expect("the programs folder");
    for (source, name) in [
        (&bins.facade, "facade"),
        (&bins.mcp, "facade-mcp"),
        (&fakecli, "facade-fakecli"),
    ] {
        let link = programs.join(format!("{name}{EXE_SUFFIX}"));
        let _ = std::fs::remove_file(&link);
        link_program(source, &link)
            .unwrap_or_else(|err| panic!("{} could not be linked: {err}", link.display()));
    }
    assert!(
        TEST_BINARIES.set(bins).is_ok(),
        "the programs under test were already chosen"
    );
    test_binaries()
}

/// The folder of the build itself. On Windows a home's `framework/bin` holds the launchers, and
/// the build, with the `conpty` package the test terminals load, in a folder of its own below it:
/// given the launchers' folder, that one.
fn build_folder(folder: &Path) -> PathBuf {
    let has_conpty = |dir: &Path| dir.join("conpty").join("conpty.dll").exists();
    if !cfg!(windows) || has_conpty(folder) {
        return folder.to_path_buf();
    }
    let mut builds: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|dir| has_conpty(dir) && dir.join(format!("facade{EXE_SUFFIX}")).exists())
        .collect();
    builds.sort();
    match builds.as_slice() {
        [build] => build.clone(),
        [] => panic!(
            "{} has no conpty\\conpty.dll beside facade.exe, nor a build folder that has: give \
             the build's own folder",
            folder.display()
        ),
        _ => panic!(
            "{} holds several builds; give one of them: {builds:?}",
            folder.display()
        ),
    }
}

#[cfg(unix)]
fn link_program(source: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(source, link)
}

/// A hard link where the folders share a volume, or else a copy.
#[cfg(windows)]
fn link_program(source: &Path, link: &Path) -> std::io::Result<()> {
    std::fs::hard_link(source, link).or_else(|_| std::fs::copy(source, link).map(|_| ()))
}

/// Builds facade, facade-mcp, and the fake CLI once per test process, using the test profile.
pub fn test_binaries() -> &'static TestBinaries {
    facade_base::test_support::reject_live_home();
    TEST_BINARIES.get_or_init(|| {
        let dir = profile_folder();
        let bins = TestBinaries {
            facade: dir.join(format!("facade{EXE_SUFFIX}")),
            mcp: dir.join(format!("facade-mcp{EXE_SUFFIX}")),
            fakecli: dir.join(format!("facade-fakecli{EXE_SUFFIX}")),
        };
        // When run through Cargo, build from this source unless test-all already built the programs.
        // When run directly, use adjacent binaries.
        if let Some(cargo) = std::env::var_os("CARGO")
            .filter(|_| std::env::var_os("FACADE_TEST_BINARIES_BUILT").is_none())
        {
            let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .expect("the workspace folder")
                .to_path_buf();
            let mut build = Command::new(cargo);
            build.current_dir(&workspace).args([
                "build",
                "--quiet",
                "-p",
                "facade",
                "-p",
                "facade-relay",
                "-p",
                "facade-scenarios",
                "--bin",
                "facade",
                "--bin",
                "facade-mcp",
                "--bin",
                "facade-fakecli",
            ]);
            if dir.file_name().is_some_and(|name| name == "release") {
                build.arg("--release");
            }
            let status = build.status().expect("could not run cargo");
            assert!(
                status.success(),
                "building facade, facade-mcp, and facade-fakecli failed"
            );
        }
        assert!(
            bins.facade.exists() && bins.mcp.exists() && bins.fakecli.exists(),
            "build them first: cargo build -p facade -p facade-relay -p facade-scenarios --bin facade \
             --bin facade-mcp --bin facade-fakecli (with --release for {})",
            dir.display()
        );
        bins
    })
}
