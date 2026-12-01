//! Retires the Antigravity project plugin Facade Framework 0.0.1 placed, after the last run that
//! uses it. A run now reads its plugin from its private folder, so nothing places one any more;
//! the ownership record 0.0.1 wrote tells its unchanged files from anyone else's.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use facade_base::files::real_path;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Default)]
struct Usage {
    runs: HashMap<String, PathBuf>,
}

pub(super) struct Plugins {
    usage: Mutex<Usage>,
    claims: PathBuf,
}

impl Plugins {
    pub(super) fn new(claims: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            usage: Mutex::default(),
            claims,
        })
    }

    pub(super) fn used(&self, id: &str, cwd: &Path) {
        if let Ok(project) = real_path(cwd) {
            self.usage.lock().unwrap().runs.insert(id.into(), project);
        }
    }

    pub(super) fn released(&self, id: &str) {
        if !self.usage.lock().unwrap().runs.contains_key(id) {
            return;
        }
        crate::gate_for_test("before-plugin-let-go");
        let mut usage = self.usage.lock().unwrap();
        if let Some(project) = usage.runs.remove(id) {
            self.clean(&usage, &project);
        }
    }

    pub(super) fn unused(&self) {
        let usage = self.usage.lock().unwrap();
        if let Ok(entries) = fs::read_dir(&self.claims) {
            for entry in entries.flatten() {
                if let Some(claim) = read_claim(&entry.path())
                    && self.claim_path(&claim.project) == entry.path()
                {
                    self.clean_claim(&usage, claim);
                }
            }
        }
    }

    fn claim_path(&self, project: &Path) -> PathBuf {
        let key = Sha256::digest(project.as_os_str().as_encoded_bytes());
        self.claims.join(format!("{key:x}.json"))
    }

    fn clean(&self, usage: &Usage, project: &Path) {
        if let Some(claim) = read_claim(&self.claim_path(project))
            && claim.project == project
        {
            self.clean_claim(usage, claim);
        }
    }

    fn clean_claim(&self, usage: &Usage, claim: Claim) {
        let project = &claim.project;
        if usage.runs.values().any(|at| at == project) {
            return;
        }
        let folder = project.join(facade_rules::PLUGIN_FOLDER);
        if claim.matches(&folder) {
            for member in &claim.members {
                if let Err(error) = fs::remove_file(folder.join(&member.name)) {
                    facade_base::log::write(
                        "daemon",
                        "warn",
                        &format!(
                            "could not remove Facade's plugin file {}: {error}",
                            folder.join(&member.name).display()
                        ),
                    );
                    return;
                }
            }
            prune(&folder, claim.parents);
        } else if folder.exists() {
            facade_base::log::write(
                "daemon",
                "info",
                &format!(
                    "{} was changed since Facade wrote it. Facade kept the existing files.",
                    folder.display()
                ),
            );
        }
        let _ = fs::remove_file(self.claim_path(project));
    }
}

#[derive(Deserialize, Serialize)]
struct Claim {
    project: PathBuf,
    parents: usize,
    folder: Stamp,
    members: Vec<Member>,
}

#[derive(Deserialize, Serialize)]
struct Member {
    name: String,
    stamp: Stamp,
    digest: [u8; 32],
}

#[derive(Deserialize, Eq, PartialEq, Serialize)]
struct Stamp {
    modified: SystemTime,
    created: Option<SystemTime>,
    size: u64,
}

impl Stamp {
    fn of(metadata: &fs::Metadata) -> io::Result<Self> {
        Ok(Self {
            modified: metadata.modified()?,
            created: metadata.created().ok(),
            size: metadata.len(),
        })
    }
}

impl Claim {
    fn matches(&self, folder: &Path) -> bool {
        let check = || -> io::Result<bool> {
            if self.parents > 2
                || self.members.len() != facade_rules::PLUGIN_MEMBERS.len()
                || !is_plain_folder(folder)
                || Stamp::of(&fs::symlink_metadata(folder)?)? != self.folder
                || fs::read_dir(folder)?.count() != self.members.len()
            {
                return Ok(false);
            }
            for member in &self.members {
                if !facade_rules::PLUGIN_MEMBERS.contains(&member.name.as_str()) {
                    return Ok(false);
                }
                let path = folder.join(&member.name);
                let metadata = fs::symlink_metadata(&path)?;
                if !metadata.is_file() || Stamp::of(&metadata)? != member.stamp {
                    return Ok(false);
                }
                let digest: [u8; 32] = Sha256::digest(fs::read(path)?).into();
                if digest != member.digest {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        check().unwrap_or(false)
    }
}

fn read_claim(path: &Path) -> Option<Claim> {
    let claim: Claim = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    claim.project.is_absolute().then_some(claim)
}

fn is_plain_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
        && real_path(path).is_ok_and(|resolved| resolved == path)
}

fn prune(folder: &Path, parents: usize) {
    for path in folder.ancestors().take(parents + 1) {
        if fs::remove_dir(path).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_folder::TestFolder;

    fn project(test: &str) -> (TestFolder, PathBuf, Arc<Plugins>) {
        let home = TestFolder::new(test);
        let cwd = home.join("project");
        fs::create_dir(&cwd).unwrap();
        let plugins = Plugins::new(home.join("claims"));
        (home, cwd, plugins)
    }

    /// The plugin and the ownership record Facade Framework 0.0.1 wrote for a run in `cwd`.
    fn placed_by_0_0_1(plugins: &Plugins, cwd: &Path) -> PathBuf {
        let project = real_path(cwd).unwrap();
        let mut parents = 0;
        for folder in [".agents", ".agents/plugins"] {
            if fs::create_dir(project.join(folder)).is_ok() {
                parents += 1;
            }
        }
        let folder = project.join(facade_rules::PLUGIN_FOLDER);
        fs::create_dir(&folder).unwrap();
        let mut members = Vec::new();
        for (name, text) in facade_rules::plugin_files("old/bin/facade-mcp", "old/bin/facade") {
            fs::write(folder.join(&name), &text).unwrap();
            members.push(Member {
                stamp: Stamp::of(&fs::symlink_metadata(folder.join(&name)).unwrap()).unwrap(),
                digest: Sha256::digest(&text).into(),
                name,
            });
        }
        let claim = Claim {
            folder: Stamp::of(&fs::symlink_metadata(&folder).unwrap()).unwrap(),
            project: project.clone(),
            parents,
            members,
        };
        fs::create_dir_all(&plugins.claims).unwrap();
        let record = plugins.claim_path(&project);
        fs::write(&record, serde_json::to_vec(&claim).unwrap()).unwrap();
        record
    }

    #[test]
    fn a_0_0_1_plugin_goes_with_the_last_run_that_uses_it() {
        let (_home, cwd, plugins) = project("plugin-last-run");
        let record = placed_by_0_0_1(&plugins, &cwd);
        plugins.used("a1", &cwd);
        plugins.used("a2", &cwd);
        plugins.unused();
        plugins.released("a1");
        assert!(cwd.join(facade_rules::PLUGIN_FOLDER).is_dir());
        assert!(record.is_file());
        plugins.released("a2");
        assert!(!cwd.join(".agents").exists());
        assert!(!record.exists());
    }

    #[test]
    fn recovery_removes_only_unused_unchanged_plugins_0_0_1_placed() {
        let (home, cwd, plugins) = project("plugin-recover");
        fs::create_dir(cwd.join(".agents")).unwrap();
        placed_by_0_0_1(&plugins, &cwd);
        let recovered = Plugins::new(home.join("claims"));
        recovered.unused();
        assert!(cwd.join(".agents").exists());
        assert!(!cwd.join(".agents/plugins").exists());

        let record = placed_by_0_0_1(&recovered, &cwd);
        let hook = cwd.join(facade_rules::PLUGIN_FOLDER).join("hooks.json");
        fs::write(&hook, "A user's edited hook file.").unwrap();
        recovered.unused();
        assert_eq!(
            fs::read_to_string(hook).unwrap(),
            "A user's edited hook file."
        );
        assert!(!record.exists());
    }

    #[test]
    fn a_plugin_without_a_record_is_never_removed() {
        let (_home, cwd, plugins) = project("plugin-other");
        let folder = cwd.join(facade_rules::PLUGIN_FOLDER);
        fs::create_dir_all(&folder).unwrap();
        let files = facade_rules::plugin_files("prior/bin/facade-mcp", "prior/bin/facade");
        for (name, text) in &files {
            fs::write(folder.join(name), text).unwrap();
        }
        plugins.used("a1", &cwd); // A recovered run from before plugin ownership was recorded.
        plugins.unused();
        plugins.released("a1");
        for (name, text) in &files {
            assert_eq!(&fs::read_to_string(folder.join(name)).unwrap(), text);
        }
        assert!(!plugins.claims.exists());
    }
}
