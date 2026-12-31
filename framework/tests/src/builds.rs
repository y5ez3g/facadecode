//! Helpers for simulating older and newer builds in installation and takeover scenarios.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::*;

/// This Facade Framework's version, the workspace's: the builds the tests make are named from it, so a
/// release that changes the version changes none of them.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

pub const CURRENT_BUILD: &str = concat!(env!("CARGO_PKG_VERSION"), "+framework.dev");

/// The numbers of this Facade Framework's version: major, minor and patch.
pub fn version() -> [u64; 3] {
    let numbers: Vec<u64> = CURRENT
        .split(['.', '-', '+'])
        .take(3)
        .map(|number| number.parse().expect("a version number"))
        .collect();
    [numbers[0], numbers[1], numbers[2]]
}

/// A version newer than this Facade Framework's: its next patch.
pub fn newer_version() -> String {
    let [major, minor, patch] = version();
    format!("{major}.{minor}.{}", patch + 1)
}

/// A newer development build of the same version line.
pub fn newer() -> String {
    format!("{}+framework.dev", newer_version())
}

/// A version older than this Facade Framework's.
pub fn older() -> String {
    match version() {
        [major, minor, patch] if patch > 0 => format!("{major}.{minor}.{}", patch - 1),
        [major, minor, _] if minor > 0 => format!("{major}.{}.0", minor - 1),
        [major, _, _] => format!("{}.0.0", major - 1),
    }
}

/// The released `facade` that environment variable `name` names, with its `facade-mcp` beside it.
pub fn released_program(name: &str) -> PathBuf {
    let program = PathBuf::from(std::env::var_os(name).expect(name));
    assert!(program.is_absolute() && program.is_file(), "{program:?}");
    program
}

/// Lets `home`'s agents reach every machine and starts the test CLI, with `env` added, as its Claude
/// Code: a CLI that every release knows.
pub fn configure_claude(home: &TestHome, env: Value) {
    let mut cli = json!({ "FAKECLI_LOOK": "claude", "FAKECLI_LOG": home.fake_log });
    cli.as_object_mut()
        .unwrap()
        .extend(env.as_object().unwrap().clone());
    let claude = json!({ "program": test_binaries().fakecli, "env": cli });
    std::fs::write(
        home.path.join("facade.json"),
        json!({ "yolo": true, "clis": { "claude": claude } }).to_string(),
    )
    .unwrap();
}

/// A Guest of `home` through the `facade-mcp` beside `program`.
pub fn guest_of_release(home: &TestHome, program: &Path) -> McpTestClient {
    let mut relay = home.command(program.with_file_name("facade-mcp"));
    relay.env("PATH", home.path_with_test_programs());
    McpTestClient::spawn(home, relay)
}

/// The keeper as its lock records it: its process ID and birth value.
pub fn keeper(home: &TestHome) -> facade_base::process::ProcessIdentity {
    let (pid, birth) = home
        .lock_record("keeper")
        .expect("the keeper holds its lock");
    facade_base::process::ProcessIdentity {
        pid: pid as u32,
        birth,
    }
}

/// The program of another build in the test's folder, as a person installs one: a script that plays
/// build `build` and runs the test binary, with the test's `facade-mcp` beside it.
pub fn program_of_build(home: &TestHome, build: &str) -> PathBuf {
    build_failing_as(home, build, "")
}

/// Another build, as [`program_of_build`] is, that ends with code 3 when it runs as `role`, such as
/// `daemon`.
pub fn build_failing_as(home: &TestHome, build: &str, role: &str) -> PathBuf {
    build_doing_as(home, build, role, "echo 'broken on purpose' >&2; exit 3")
}

/// Another build, as [`program_of_build`] is, that runs the shell commands `what` instead when it
/// runs as `role`.
pub fn build_doing_as(home: &TestHome, build: &str, role: &str, what: &str) -> PathBuf {
    let folder = home.folder().join(format!("build-{build}"));
    std::fs::create_dir_all(&folder).unwrap();
    // Windows has no exec for a script to become the program: a copy of the program plays the
    // build the file beside it names, and notes each line it runs in the log that file names.
    #[cfg(windows)]
    {
        assert!(
            role.is_empty(),
            "a build fails as {role} on Unix only: {what}"
        );
        let program = folder.join("facade.exe");
        std::fs::copy(&test_binaries().facade, &program).unwrap();
        std::fs::copy(&test_binaries().mcp, folder.join("facade-mcp.exe")).unwrap();
        let conpty = folder.join("conpty");
        let source = test_binaries().facade.parent().unwrap().join("conpty");
        std::fs::create_dir_all(&conpty).unwrap();
        for name in ["conpty.dll", "OpenConsole.exe"] {
            std::fs::copy(source.join(name), conpty.join(name)).unwrap();
        }
        std::fs::write(
            folder.join("facade.exe.test-build"),
            format!("{build}\n{}\n", folder.join("ran.log").display()),
        )
        .unwrap();
        program
    }
    #[cfg(unix)]
    {
        let fails = if role.is_empty() {
            String::new()
        } else {
            format!("[ \"$1\" = '{role}' ] && {{ {what}; }}\n")
        };
        // It notes each line it runs, as `ran.log` beside it.
        let ran = folder.join("ran.log");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n{fails}FACADE_TEST_BUILD='{build}' \
         FACADE_TEST_PROGRAM=\"$0\" exec '{}' \"$@\"\n",
            ran.display(),
            test_binaries().facade.display()
        );
        let program = install_script(&folder, "facade", &script);
        install_program(&folder, "facade-mcp", &test_binaries().mcp);
        program
    }
}
