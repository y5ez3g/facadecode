//! The MCP server entry that Kimi Code runs share in a project. The driver adds the entry alongside
//! the person's own entries in `.kimi-code/mcp.json`. The entry does not identify a run. Kimi Code
//! passes its environment, including the run credential, to each server it starts.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use facade_base::files::{SharedFiles, real_path};
use facade_base::mcp_config;
use facade_base::system::home_folder_in;
use facade_kernel::interface::Env;
use facade_kernel::interface::launch::Project;
use facade_kernel::interface::mcp::launcher;
use serde_json::{Value, json};

const PROJECT_FILE: &str = ".kimi-code/mcp.json";

/// The entry's name. It is not `facade`, which the person may have given to a server of their own.
const SERVER: &str = "facade_managed";

fn shared_server(project: &Project<'_>) -> Value {
    let (command, args) = launcher(project.facade_mcp);
    json!({ "command": command, "args": args, "env": { "FACADE_HOME": project.home } })
}

/// The folders whose file Kimi Code may read for a run in `cwd` (SEC-42). It reads the one at the
/// root of the checkout around `cwd`. It reads the one in `cwd` if there is no checkout, if the
/// checkout contains the person's `home` or if `cwd` has sessions from before Kimi Code 2.9.0.
fn folders<'a>(cwd: &'a Path, home: Option<&Path>) -> Result<Vec<&'a Path>, String> {
    let mut folders = vec![cwd];
    for folder in cwd.ancestors() {
        let marker = folder.join(".git");
        match marker.symlink_metadata() {
            Ok(_) => {
                if folder != cwd && !home.is_some_and(|home| home.starts_with(folder)) {
                    folders.push(folder);
                }
                break;
            }
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("Could not read {}: {error}", marker.display())),
        }
    }
    Ok(folders)
}

/// Resolve the checkout and the CLI's home once, before writing either file.
pub(super) fn for_launch(cwd: &Path, env: &Env) -> Result<SharedFiles, String> {
    let cwd = real_path(cwd).unwrap_or_else(|_| cwd.to_owned());
    let home = home_folder_in(env).map(|path| {
        let path = cwd.join(path);
        real_path(&path).unwrap_or(path)
    });
    let mut files = SharedFiles::default();
    for folder in folders(&cwd, home.as_deref())? {
        files.add(folder.join(PROJECT_FILE));
    }
    Ok(files)
}

/// A replacement daemon has no record of the old checkout. Protect all possible roots while
/// the recovered run lives, but clean up only identified locations (START-39, STORE-16).
pub(super) fn recover(cwd: &Path, files: &mut SharedFiles) -> Result<(), String> {
    files.add(cwd.join(PROJECT_FILE));
    for ancestor in cwd.ancestors().skip(1) {
        files.protect(ancestor.join(PROJECT_FILE));
    }
    if let Some(root) = folders(cwd, None)?.get(1) {
        files.add(root.join(PROJECT_FILE));
    }
    Ok(())
}

/// Inspect parents from the outside in. Do not open a file through a replaced directory.
fn link_to(file: &Path) -> Result<Option<&Path>, String> {
    let parts: Vec<_> = file.ancestors().collect();
    for path in parts.into_iter().rev() {
        match path.symlink_metadata() {
            Ok(found) if found.is_symlink() => return Ok(Some(path)),
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => break,
            Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
        }
    }
    Ok(None)
}

/// An error can leave the first file updated. The run still holds its paths until cleanup.
pub(super) fn add(project: &Project<'_>, files: &[PathBuf]) -> Result<(), String> {
    let server = [shared_server(project)];
    for file in files {
        if let Some(link) = link_to(file)? {
            return Err(format!(
                "{} is a symbolic link. The link was left unchanged. Facade Framework tools are unavailable for this run",
                link.display()
            ));
        }
        mcp_config::add(file, SERVER, &server)?;
    }
    Ok(())
}

/// Try each unused file even when the first removal fails. Never rediscover the checkout here.
pub(super) fn take_out(project: &Project<'_>, unused: &[PathBuf]) -> Result<(), String> {
    let server = [shared_server(project)];
    unused
        .iter()
        .map(|file| {
            if link_to(file)?.is_some() {
                return Ok(());
            }
            mcp_config::take_out(file, SERVER, &server)
        })
        .fold(Ok(()), Result::and)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::test_support::{link_folder, project, scratch, write};

    #[test]
    fn sec_42_the_entry_goes_to_the_starting_folder_and_the_root_of_its_checkout() {
        let scratch = scratch("kimi-folders");
        let main = scratch.join("main");
        let topic = main.join("worktrees/topic");
        for folder in ["main/.git", "main/src/deep", "main/worktrees/topic/src"] {
            fs::create_dir_all(scratch.join(folder)).unwrap();
        }
        fs::write(topic.join(".git"), "gitdir: ../../.git/worktrees/topic\n").unwrap();
        let (deep, other) = (main.join("src/deep"), scratch.join("other"));
        for (cwd, home, expected) in [
            (&other, None, vec![&other]),
            (&main, None, vec![&main]),
            (&deep, None, vec![&deep, &main]),
            (&deep, Some(&other), vec![&deep, &main]),
            // A linked worktree is a checkout of its own.
            (&topic, None, vec![&topic]),
            (&topic.join("src"), None, vec![&topic.join("src"), &topic]),
            // Kimi Code passes over a checkout that contains the home folder.
            (&deep, Some(&main), vec![&deep]),
            (&deep, Some(&main.join("src")), vec![&deep]),
        ] {
            let found = folders(cwd, home.map(|home| home.as_path())).unwrap();
            assert_eq!(found, expected);
        }
    }

    /// START-39, START-69. One file that cannot be cleaned up does not keep the entry in the other.
    #[test]
    fn start_39_each_file_gets_the_entry_and_loses_only_that() {
        let scratch = scratch("kimi-project");
        let root = real_path(&scratch).unwrap();
        let cwd = root.join("src");
        fs::create_dir_all(root.join(".git")).unwrap();
        let theirs = r#"{"mcpServers":{"facade":{"command":"theirs"}},"n":1.0}"#;
        write(root.join(PROJECT_FILE), theirs);
        fs::create_dir(&cwd).unwrap();
        let project = project(&cwd);
        let files = for_launch(&cwd, &Env::new()).unwrap();
        let read = |folder: &Path| fs::read_to_string(folder.join(PROJECT_FILE)).unwrap();

        add(&project, files.paths()).unwrap();
        let shared = [read(&root), read(&cwd)];
        for text in &shared {
            let config: Value = serde_json::from_str(text).unwrap();
            assert_eq!(config["mcpServers"][SERVER], shared_server(&project));
        }
        add(&project, files.paths()).unwrap();
        assert_eq!([read(&root), read(&cwd)], shared);

        fs::remove_file(cwd.join(PROJECT_FILE)).unwrap();
        fs::create_dir(cwd.join(PROJECT_FILE)).unwrap();
        take_out(&project, files.paths()).unwrap_err();
        assert_eq!(read(&root), theirs);
    }

    /// START-39. Runs in two folders of a checkout share the entry at its root. It stays until the
    /// last of them ends, whichever that is.
    #[test]
    fn start_39_the_entry_at_the_root_stays_while_a_run_in_the_checkout_needs_it() {
        for first in [0, 1] {
            let scratch = scratch("kimi-two-runs");
            let root = real_path(&scratch).unwrap();
            let runs = [root.clone(), root.join("src")];
            for folder in [".git", "src"] {
                fs::create_dir(root.join(folder)).unwrap();
            }
            let entries = || runs.each_ref().map(|cwd| cwd.join(PROJECT_FILE).exists());
            let paths = runs
                .each_ref()
                .map(|cwd| for_launch(cwd, &Env::new()).unwrap());
            for (cwd, files) in runs.iter().zip(&paths) {
                add(&project(cwd), files.paths()).unwrap();
            }
            let last = 1 - first;
            let [mut ending, mut remaining] = paths;
            if first == 1 {
                std::mem::swap(&mut ending, &mut remaining);
            }
            let unused = ending.release(std::iter::once(&mut remaining));
            take_out(&project(&runs[first]), &unused).unwrap();
            assert_eq!(entries(), [true, first == 0]);
            take_out(&project(&runs[last]), remaining.paths()).unwrap();
            assert_eq!(entries(), [false, false]);
        }
    }

    /// START-39. Failure at the checkout root leaves the first file for cleanup at exit.
    #[test]
    fn a_conflict_at_the_root_still_allows_cleanup_in_the_subfolder() {
        let scratch = scratch("kimi-partial");
        let root = real_path(&scratch).unwrap();
        let cwd = root.join("src");
        fs::create_dir(&cwd).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        let theirs = r#"{"mcpServers":{"facade_managed":{"command":"mine"}}}"#;
        write(root.join(PROJECT_FILE), theirs);
        let files = for_launch(&cwd, &Env::new()).unwrap();
        let project = project(&cwd);
        assert!(add(&project, files.paths()).is_err());
        assert!(cwd.join(PROJECT_FILE).exists());
        take_out(&project, files.paths()).unwrap();
        assert!(!cwd.join(PROJECT_FILE).exists());
        assert_eq!(fs::read_to_string(root.join(PROJECT_FILE)).unwrap(), theirs);
    }

    /// START-39, SEC-42. The launch uses the CLI's home. Removing the marker cannot
    /// change the files already held by that run or expose a recovered run's server.
    #[test]
    fn the_original_files_survive_a_change_to_the_checkout_marker() {
        let scratch = scratch("kimi-root");
        let root = real_path(&scratch).unwrap();
        let cwd = root.join("src");
        fs::create_dir(&cwd).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        let env = ["HOME", "USERPROFILE"]
            .map(|k| (k.to_owned(), cwd.to_str().unwrap().to_owned()))
            .into();
        assert_eq!(
            for_launch(&cwd, &env).unwrap().paths(),
            [cwd.join(PROJECT_FILE)]
        );
        let files = for_launch(&cwd, &Env::new()).unwrap();
        let project = project(&cwd);
        add(&project, files.paths()).unwrap();
        fs::remove_dir(root.join(".git")).unwrap();
        let mut recovered = SharedFiles::default();
        recover(&cwd, &mut recovered).unwrap();
        assert_eq!(recovered.paths(), [cwd.join(PROJECT_FILE)]);
        assert!(
            files
                .clone()
                .release(std::iter::once(&mut recovered))
                .is_empty()
        );
        assert_eq!(recovered.paths(), files.paths());
        take_out(&project, files.paths()).unwrap();
        assert!(!cwd.join(PROJECT_FILE).exists());
        assert!(!root.join(PROJECT_FILE).exists());
    }

    /// START-39. A recovered nested worktree protects the outer checkout while it runs.
    /// When the outer run ends first, its confirmed file is still due for cleanup.
    #[test]
    fn the_last_recovered_worktree_cleans_the_confirmed_outer_entry() {
        let scratch = scratch("kimi-recovered-worktree");
        let outer = real_path(&scratch).unwrap();
        let inner = outer.join("worktrees/topic");
        fs::create_dir(outer.join(".git")).unwrap();
        fs::create_dir_all(&inner).unwrap();
        fs::write(inner.join(".git"), "gitdir: ../../.git/worktrees/topic\n").unwrap();
        let mut first = SharedFiles::default();
        let mut last = SharedFiles::default();
        for (cwd, files) in [(&outer, &mut first), (&inner, &mut last)] {
            add(&project(cwd), for_launch(cwd, &Env::new()).unwrap().paths()).unwrap();
            recover(cwd, files).unwrap();
        }
        assert_eq!(last.paths(), [inner.join(PROJECT_FILE)]);
        let unused = first.release(std::iter::once(&mut last));
        take_out(&project(&outer), &unused).unwrap();
        assert!(outer.join(PROJECT_FILE).exists());
        take_out(&project(&inner), last.paths()).unwrap();
        assert!(!outer.join(PROJECT_FILE).exists());
        assert!(!inner.join(PROJECT_FILE).exists());
    }

    /// START-69. Even an identical entry behind a new directory link belongs to the target.
    #[test]
    fn a_replacement_directory_link_keeps_every_file_at_its_target() {
        let scratch = scratch("kimi-link");
        let cwd = real_path(&scratch).unwrap();
        let project = project(&cwd);
        let file = cwd.join(PROJECT_FILE);
        let link = file.parent().unwrap();
        let target = cwd.join("other");
        add(&project, std::slice::from_ref(&file)).unwrap();
        let original = fs::read(&file).unwrap();
        fs::rename(link, &target).unwrap();
        fs::write(target.join("mine"), "unchanged").unwrap();
        link_folder(&target, link);
        take_out(&project, std::slice::from_ref(&file)).unwrap();
        assert!(add(&project, std::slice::from_ref(&file)).is_err());
        assert!(link.is_symlink());
        assert_eq!(fs::read(target.join("mcp.json")).unwrap(), original);
        assert_eq!(fs::read(target.join("mine")).unwrap(), b"unchanged");
    }

    #[cfg(unix)]
    #[test]
    fn sec_43_the_server_starts_only_with_a_run_s_credential() {
        crate::test_support::starts_only_a_run_s_relay(
            "kimi",
            PROJECT_FILE,
            "/mcpServers/facade_managed",
        );
    }
}
