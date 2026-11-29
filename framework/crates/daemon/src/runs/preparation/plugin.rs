//! Places Antigravity's project plugin and retires it after its last use.

use std::collections::HashMap;
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use facade_base::files::{create_private_folder_all, private_options, real_path, sync_folder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Keeps a workspace plugin available until a start becomes a recorded run or is abandoned.
pub(crate) struct PluginHold {
    plugins: Arc<Plugins>,
    project: PathBuf,
    pub(super) launch_notes: Vec<String>,
}

#[derive(Default)]
struct Usage {
    starts: HashMap<PathBuf, usize>,
    runs: HashMap<String, PathBuf>,
}

pub(super) struct Plugins {
    usage: Mutex<Usage>,
    claims: PathBuf,
}

impl Drop for PluginHold {
    fn drop(&mut self) {
        let mut usage = self.plugins.usage.lock().unwrap();
        if let Some(count) = usage.starts.get_mut(&self.project) {
            *count -= 1;
            if *count == 0 {
                usage.starts.remove(&self.project);
            }
        }
        self.plugins.clean(&usage, &self.project);
    }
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

    /// Uses an existing compatible plugin as-is, or creates a missing one. A different
    /// plugin stays in place and the caller gives this run its own Antigravity plugin.
    pub(super) fn hold(
        self: &Arc<Self>,
        cwd: &Path,
        files: &[(String, String)],
    ) -> Result<Option<PluginHold>, String> {
        let project = real_path(cwd).map_err(|error| format!("{}: {error}", cwd.display()))?;
        let folder = project.join(facade_rules::PLUGIN_FOLDER);
        let mut usage = self.usage.lock().unwrap();
        let owned = read_claim(&self.claim_path(&project))
            .is_some_and(|claim| claim.project == project && claim.matches(&folder));

        let created = match fs::symlink_metadata(&folder) {
            Ok(_) if !is_plain_folder(&folder) => return Ok(None),
            Ok(_) if !matches_template(&folder, files, owned) => {
                let manifest = folder.join("plugin.json");
                if fs::symlink_metadata(&manifest).is_ok_and(|metadata| metadata.is_file())
                    && let Ok(bytes) = fs::read(manifest)
                    && let Ok(manifest) = serde_json::from_slice::<serde_json::Value>(&bytes)
                    && manifest["name"]
                        .as_str()
                        .is_some_and(|name| name != "facade")
                {
                    return Err(format!("{} contains another plugin", folder.display()));
                }
                return Ok(None);
            }
            Ok(_) => false,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let Some(parents) = make_plugin_folder(&project, &folder)
                    .map_err(|error| format!("{}: {error}", folder.display()))?
                else {
                    return Ok(None);
                };
                self.publish(&project, &folder, parents, files)
                    .map_err(|error| format!("{}: {error}", folder.display()))?;
                crate::pause_for_test("after-plugin-placed");
                true
            }
            Err(error) => return Err(format!("{}: {error}", folder.display())),
        };
        let action = if created { "Wrote" } else { "Reused" };
        let upkeep = if created || owned {
            " Facade removes its own plugin files when the last run using them ends."
        } else {
            " The existing files stay in the workspace after this run."
        };
        let hook = if created { "Added" } else { "Reused" };
        let mut launch_notes = vec![format!(
            "{hook} a PreInvocation hook to give the model Facade's instructions."
        )];
        launch_notes.extend(files.iter().map(|(name, _)| {
            format!(
                "{action} {}/{name} in the workspace.{upkeep}",
                facade_rules::PLUGIN_FOLDER
            )
        }));
        if created {
            launch_notes.push(format!(
                "Wrote {} to track the workspace plugin files Facade placed. Facade removes this record after the last run using those files.",
                self.claim_path(&project).display()
            ));
        }
        *usage.starts.entry(project.clone()).or_default() += 1;
        Ok(Some(PluginHold {
            plugins: self.clone(),
            project,
            launch_notes,
        }))
    }

    fn claim_path(&self, project: &Path) -> PathBuf {
        let key = Sha256::digest(project.as_os_str().as_encoded_bytes());
        self.claims.join(format!("{key:x}.json"))
    }

    fn publish(
        &self,
        project: &Path,
        folder: &Path,
        parents: usize,
        files: &[(String, String)],
    ) -> io::Result<()> {
        let mut placed = Vec::new();
        let result = (|| {
            let mut members = Vec::new();
            for (name, text) in files {
                let at = folder.join(name);
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&at)?;
                placed.push(at);
                file.write_all(text.as_bytes())?;
                file.sync_all()?;
                members.push(Member {
                    name: name.clone(),
                    stamp: Stamp::of(&file.metadata()?)?,
                    digest: Sha256::digest(text).into(),
                });
            }
            sync_folder(folder)?;
            let claim = Claim {
                project: project.into(),
                parents,
                folder: Stamp::of(&fs::symlink_metadata(folder)?)?,
                members,
            };
            create_private_folder_all(&self.claims)?;
            let path = self.claim_path(project);
            // A fresh workspace folder has replaced any directory this installation once owned.
            let mut file = private_options()
                .create(true)
                .truncate(true)
                .write(true)
                .open(path)?;
            serde_json::to_writer(&mut file, &claim)?;
            file.sync_all()?;
            sync_folder(&self.claims)
        })();
        if result.is_err() {
            for file in placed {
                let _ = fs::remove_file(file);
            }
            prune(folder, parents);
        }
        result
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
        if usage.starts.contains_key(project) || usage.runs.values().any(|at| at == project) {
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
                    "{} was changed since Facade Code Framework wrote it. Facade Code Framework kept the existing files.",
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

fn matches_template(folder: &Path, files: &[(String, String)], owned: bool) -> bool {
    files.iter().all(|(name, text)| {
        let at = folder.join(name);
        // The stable launchers are shared by builds of this installation. A
        // version change in our own manifest's description need not split users.
        let allow_old_description = owned && name == "plugin.json";
        fs::symlink_metadata(&at).is_ok_and(|metadata| {
            metadata.is_file() && (allow_old_description || metadata.len() == text.len() as u64)
        }) && fs::read(at).is_ok_and(|data| {
            data == text.as_bytes()
                || (allow_old_description && same_manifest_without_description(&data, text))
        })
    })
}

fn same_manifest_without_description(before: &[u8], proposed: &str) -> bool {
    type Manifest = serde_json::Map<String, serde_json::Value>;
    let (Ok(mut before), Ok(mut proposed)) = (
        serde_json::from_slice::<Manifest>(before),
        serde_json::from_str::<Manifest>(proposed),
    ) else {
        return false;
    };
    before.remove("description").is_some()
        && proposed.remove("description").is_some()
        && before == proposed
}

fn make_plugin_folder(project: &Path, folder: &Path) -> io::Result<Option<usize>> {
    let mut parents = 0;
    for path in [project.join(".agents"), project.join(".agents/plugins")] {
        match fs::create_dir(&path) {
            Ok(()) => parents += 1,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                if !is_plain_folder(&path) {
                    return Ok(None);
                }
            }
            Err(error) => return Err(error),
        }
    }
    match fs::create_dir(folder) {
        Ok(()) => Ok(Some(parents)),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(None),
        Err(error) => Err(error),
    }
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

    fn template() -> Vec<(String, String)> {
        facade_rules::plugin_files("current/bin/facade-mcp", "current/bin/facade")
    }

    fn existing(cwd: &Path, files: &[(String, String)]) -> Vec<Stamp> {
        let folder = cwd.join(facade_rules::PLUGIN_FOLDER);
        fs::create_dir_all(&folder).unwrap();
        for (name, body) in files {
            fs::write(folder.join(name), body).unwrap();
        }
        stamps(cwd, files)
    }

    fn stamps(cwd: &Path, files: &[(String, String)]) -> Vec<Stamp> {
        let folder = cwd.join(facade_rules::PLUGIN_FOLDER);
        files
            .iter()
            .map(|(name, body)| {
                let file = folder.join(name);
                assert_eq!(fs::read(&file).unwrap(), body.as_bytes());
                Stamp::of(&fs::symlink_metadata(file).unwrap()).unwrap()
            })
            .collect()
    }

    #[test]
    fn a_new_workspace_plugin_stays_through_the_last_start_and_run() {
        let (_home, cwd, plugins) = project("plugin-own");
        let files = template();
        let first = plugins.hold(&cwd, &files).unwrap().unwrap();
        let second = plugins.hold(&cwd, &files).unwrap().unwrap();
        plugins.used("a1", &cwd);
        drop(first);
        plugins.released("a1");
        assert!(cwd.join(facade_rules::PLUGIN_FOLDER).is_dir());
        plugins.used("a2", &cwd);
        drop(second);
        assert!(cwd.join(facade_rules::PLUGIN_FOLDER).is_dir());
        plugins.released("a2");
        assert!(!cwd.join(".agents").exists());
        assert_eq!(fs::read_dir(&plugins.claims).unwrap().count(), 0);
    }

    #[test]
    fn an_owned_plugin_with_an_old_description_keeps_serving_matching_launchers() {
        let (home, cwd, plugins) = project("plugin-upgrade");
        let mut before = template();
        before
            .iter_mut()
            .find(|(name, _)| name == "plugin.json")
            .unwrap()
            .1 = r#"{"name":"facade","description":"Facade Code Framework 0.0.1"}"#.into();
        let first = plugins.hold(&cwd, &before).unwrap().unwrap();
        plugins.used("a1", &cwd);
        drop(first);
        let initial = stamps(&cwd, &before);

        let recovered = Plugins::new(home.join("claims"));
        recovered.used("a1", &cwd);
        let changed = facade_rules::plugin_files("new/bin/facade-mcp", "current/bin/facade");
        assert!(recovered.hold(&cwd, &changed).unwrap().is_none());

        let next = recovered.hold(&cwd, &template()).unwrap().unwrap();
        recovered.used("a2", &cwd);
        drop(next);
        recovered.released("a1");
        assert!(stamps(&cwd, &before) == initial);
        recovered.released("a2");
        assert!(!cwd.join(facade_rules::PLUGIN_FOLDER).exists());
        assert_eq!(fs::read_dir(&recovered.claims).unwrap().count(), 0);
    }

    #[test]
    fn another_installations_plugin_is_never_written_or_removed() {
        let (_home, cwd, plugins) = project("plugin-other");
        let old = facade_rules::plugin_files("prior/bin/facade-mcp", "prior/bin/facade");
        let before = existing(&cwd, &old);
        assert!(plugins.hold(&cwd, &template()).unwrap().is_none());
        plugins.used("a1", &cwd); // A recovered run from before plugin ownership was recorded.
        plugins.unused();
        plugins.released("a1");
        assert!(stamps(&cwd, &old) == before);
        assert!(!plugins.claims.exists());
    }

    #[test]
    fn a_matching_plugin_already_in_the_project_is_borrowed() {
        let (_home, cwd, plugins) = project("plugin-borrow");
        let files = template();
        let before = existing(&cwd, &files);
        let hold = plugins.hold(&cwd, &files).unwrap().unwrap();
        assert!(
            hold.launch_notes
                .iter()
                .any(|note| note.contains("stay in the workspace"))
        );
        plugins.used("a1", &cwd);
        drop(hold);
        plugins.released("a1");
        assert!(stamps(&cwd, &files) == before);
        assert!(!plugins.claims.exists());
    }

    #[test]
    fn recovery_removes_only_unused_unchanged_plugins_this_installation_created() {
        let (home, cwd, plugins) = project("plugin-recover");
        fs::create_dir(cwd.join(".agents")).unwrap();
        let files = template();
        let start = plugins.hold(&cwd, &files).unwrap().unwrap();
        plugins.used("a1", &cwd);
        drop(start);
        let recovered = Plugins::new(home.join("claims"));
        recovered.used("a1", &cwd);
        recovered.unused();
        assert!(cwd.join(facade_rules::PLUGIN_FOLDER).exists());
        recovered.released("a1");
        assert!(cwd.join(".agents").exists());
        assert!(!cwd.join(".agents/plugins").exists());

        let start = recovered.hold(&cwd, &files).unwrap().unwrap();
        let hook = cwd.join(facade_rules::PLUGIN_FOLDER).join("hooks.json");
        fs::write(&hook, "A user's edited hook file.").unwrap();
        drop(start);
        assert_eq!(
            fs::read_to_string(hook).unwrap(),
            "A user's edited hook file."
        );
    }
}
