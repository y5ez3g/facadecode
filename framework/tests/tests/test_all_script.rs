//! `scripts/test-all.sh` keeps the variables that tie Git to one repository out of the tests it
//! runs, as it keeps the inherited Facade Framework variables out (ENG-23), so that a test's Git
//! acts only on the repositories it makes, whatever process started the run.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use facade_scenarios::{TestHome, install_script, shell, write_executable};

/// Stands in for `cargo test`: runs `git init` in a new folder of the run's `TMPDIR`, as the
/// daemon's window-location tests do, then prints the result line that test-all.sh counts.
const CARGO: &str = "#!/bin/sh\n\
                     mkdir \"$TMPDIR/made\" && cd \"$TMPDIR/made\" && git init -q || exit 1\n\
                     echo 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured'\n";

/// Git's own list of the variables that tie a command to one repository.
fn repository_variables() -> Vec<String> {
    let listed = Command::new("git")
        .args(["rev-parse", "--local-env-vars"])
        .output()
        .unwrap();
    assert!(listed.status.success(), "git rev-parse --local-env-vars");
    String::from_utf8(listed.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// A command with none of the repository variables this test inherited.
fn without_repository_variables(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    for name in repository_variables() {
        command.env_remove(name);
    }
    command
}

fn git(folder: &Path, args: &[&str]) {
    let status = without_repository_variables("git")
        .current_dir(folder)
        .args(["-c", "user.name=Facade Framework QA"])
        .args(["-c", "user.email=qa@example.invalid"])
        .args(["-c", "init.defaultBranch=main"])
        .args(["-c", "commit.gpgsign=false"])
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?} in {}", folder.display());
}

/// `git rebase -x` in a linked worktree passes on that worktree's `GIT_DIR`, which does not end in
/// `/.git`, and a `git init` that inherits it initializes that repository again as a bare one.
#[test]
fn a_test_s_git_init_leaves_the_repository_an_inherited_git_dir_names_unchanged() {
    let home = TestHome::new("test-all-git");
    let folder = home.folder();
    let main = folder.join("main");
    let worktree = folder.join("worktree");
    git(folder, &["init", "-q", "main"]);
    git(&main, &["commit", "-q", "--allow-empty", "-m", "base"]);
    let path = worktree.to_str().unwrap();
    git(&main, &["worktree", "add", "-q", "-b", "worktree", path]);
    let git_dir = main.join(".git/worktrees/worktree");
    assert!(git_dir.join("commondir").is_file(), "{}", git_dir.display());

    // test-all.sh and the leftover check it runs sit in the worktree's framework/scripts, so that
    // the script's own Git calls find the temporary repository too.
    let scripts = worktree.join("framework/scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts");
    for name in ["test-all.sh", "leftovers.sh"] {
        let script = std::fs::File::open(source.join(name)).unwrap();
        write_executable(
            &scripts.join(name),
            script,
            std::fs::Permissions::from_mode(0o755),
        );
    }
    let cargo = folder.join("cargo");
    install_script(&cargo.join("bin"), "cargo", CARGO);

    let config = main.join(".git/config");
    let before = std::fs::read_to_string(&config).unwrap();
    let run = without_repository_variables(shell())
        .arg(scripts.join("test-all.sh"))
        .arg(folder.join("run.log"))
        .args(["--", "--lib"])
        .env("GIT_DIR", &git_dir)
        .env("CARGO_HOME", &cargo)
        .env("TMPDIR", folder)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "test-all.sh: {}\n{}{}",
        run.status,
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&config).unwrap(),
        before,
        "the repository that GIT_DIR names"
    );
}
