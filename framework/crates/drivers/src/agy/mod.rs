//! Antigravity.
//!
//! A run reads its plugin from its private folder. The plugin that Facade Framework 0.0.1 placed in a
//! project is retired: the ownership record 0.0.1 wrote tells its unchanged files from anyone else's.

mod launch;
mod session;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use facade_base::files::real_path;
use facade_base::model::error::ErrorBody;
use facade_kernel::interface::history::uuid;
use facade_kernel::interface::hooks::{Hook, HookHost, HookOutcome};
use facade_kernel::interface::reading::Reading;
use facade_kernel::interface::tools::{NativeRelay, RecoveredProject, RelayOwner, Tools};
use facade_kernel::interface::{Profile, Program};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {}

impl Program for Driver {}

impl Tools for Driver {
    /// Reads the current conversation ID from the input to Antigravity's title command. For runs
    /// started by earlier versions, the `instructions` hook must also return a JSON object when no
    /// instructions are available.
    fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
        match hook.event {
            "title" => HookOutcome {
                session: session::shown_by_title(hook.input).unwrap_or_default(),
                output: None,
            },
            "instructions" => HookOutcome {
                output: Some(hook.instructions.map_or("{}".into(), |instructions| {
                    json!({ "injectSteps": [{ "ephemeralMessage": instructions }] }).to_string()
                })),
                ..HookOutcome::default()
            },
            _ => HookOutcome::default(),
        }
    }

    /// Checks the conversation ID in each call's metadata because all conversations in an
    /// Antigravity process share one relay. The recorded ID must be a canonical UUID.
    fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        if !relay.helpers.is_empty() {
            return Ok(RelayOwner::Other);
        }
        let key = "antigravity.google/root_conversation_id";
        let named = relay.meta.and_then(|meta| meta.get(key)?.as_str());
        let own = relay.session.filter(|id| uuid(id).as_deref() == Some(*id));
        Ok(if own.is_some() && named == own {
            RelayOwner::Run
        } else {
            RelayOwner::OtherSession
        })
    }

    /// A run without a private plugin reads the project's.
    fn recover(
        &self,
        _: &Profile,
        run: Option<&Path>,
        _: &str,
        _: HookHost<'_>,
    ) -> RecoveredProject {
        RecoveredProject {
            uses_legacy_project: !run.is_some_and(|run| run.join(PLUGIN_ROOT).is_dir()),
            ..RecoveredProject::default()
        }
    }

    fn placed_projects(&self, records: &Path) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(records) else {
            return Vec::new();
        };
        (entries.flatten())
            .filter_map(|entry| {
                let claim = read_claim(&entry.path())?;
                (claim_path(records, &claim.project) == entry.path()).then_some(claim.project)
            })
            .collect()
    }

    fn retire_placed(&self, records: &Path, project: &Path) -> Result<Option<String>, String> {
        let record = claim_path(records, project);
        let Some(claim) = read_claim(&record).filter(|claim| claim.project == project) else {
            return Ok(None);
        };
        let folder = project.join(PLUGIN_FOLDER);
        let mut kept = None;
        if claim.matches(&folder) {
            for member in &claim.members {
                let file = folder.join(&member.name);
                fs::remove_file(&file).map_err(|error| {
                    format!(
                        "could not remove Facade's plugin file {}: {error}",
                        file.display()
                    )
                })?;
            }
            prune(&folder, claim.parents);
        } else if folder.exists() {
            kept = Some(format!(
                "{} was changed since Facade wrote it. Facade kept the existing files.",
                folder.display()
            ));
        }
        let _ = fs::remove_file(record);
        Ok(kept)
    }
}

impl Reading for Driver {}

/// The dedicated Antigravity workspace root inside one run's private folder.
const PLUGIN_ROOT: &str = "agy-plugin";

/// Where Antigravity reads a plugin named `facade` in a workspace root. Facade Framework 0.0.1 placed
/// its plugin there in a project.
const PLUGIN_FOLDER: &str = ".agents/plugins/facade";

/// The files 0.0.1 wrote in its plugin. They stay as 0.0.1 had them, whatever a run's own plugin holds
/// now.
const MEMBERS: [&str; 3] = ["plugin.json", "mcp_config.json", "hooks.json"];

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
struct Claim {
    project: PathBuf,
    parents: usize,
    folder: Stamp,
    members: Vec<Member>,
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
struct Member {
    name: String,
    stamp: Stamp,
    digest: [u8; 32],
}

#[derive(Deserialize, Eq, PartialEq)]
#[cfg_attr(test, derive(serde::Serialize))]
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
                || self.members.len() != MEMBERS.len()
                || !is_plain_folder(folder)
                || Stamp::of(&fs::symlink_metadata(folder)?)? != self.folder
                || fs::read_dir(folder)?.count() != self.members.len()
            {
                return Ok(false);
            }
            for member in &self.members {
                if !MEMBERS.contains(&member.name.as_str()) {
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

fn claim_path(records: &Path, project: &Path) -> PathBuf {
    let key = Sha256::digest(project.as_os_str().as_encoded_bytes());
    records.join(format!("{key:x}.json"))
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
    use facade_base::test_support::TestFolder;
    use facade_kernel::interface::config::encoded_powershell;

    use super::*;
    use crate::test_support::{by_system, in_run, words};

    /// The plugin's files as 0.0.1 wrote them on macOS and Linux.
    const FILES: [(&str, &str); 3] = [
        (
            "plugin.json",
            r#"{
  "description": "Facade Code Framework 0.0.1: start agents, send and read messages, and read or type into agent terminals.",
  "name": "facade"
}
"#,
        ),
        (
            "mcp_config.json",
            r#"{
  "mcpServers": {
    "facade": {
      "args": [
        "-c",
        "token=$FACADE_RUN_TOKEN\nunset FACADE_RUN_TOKEN\nif [ -n \"$token\" ]; then exec \"$1\" --run-credential \"$token\"; fi\nexec \"$1\"",
        "facade-mcp",
        "old/bin/facade-mcp"
      ],
      "command": "/bin/sh"
    }
  }
}
"#,
        ),
        (
            "hooks.json",
            r#"{
  "facade": {
    "PreInvocation": [
      {
        "command": "old/bin/facade hook instructions agy",
        "type": "command"
      }
    ]
  }
}
"#,
        ),
    ];

    fn retire(records: &Path, project: &Path) -> Result<Option<String>, String> {
        Driver {}.retire_placed(records, project)
    }

    fn project(test: &str) -> (TestFolder, PathBuf, PathBuf) {
        let home = TestFolder::new(test);
        let project = home.join("project");
        fs::create_dir(&project).unwrap();
        let project = real_path(&project).unwrap();
        let records = home.join("records");
        (home, project, records)
    }

    /// The plugin in `project`, and its record with these members.
    fn placed(records: &Path, project: &Path, files: &[(&str, &str)]) -> PathBuf {
        let mut parents = 0;
        for folder in [".agents", ".agents/plugins"] {
            if fs::create_dir(project.join(folder)).is_ok() {
                parents += 1;
            }
        }
        let folder = project.join(PLUGIN_FOLDER);
        fs::create_dir(&folder).unwrap();
        let stamp = |path: &Path| Stamp::of(&fs::symlink_metadata(path).unwrap()).unwrap();
        let mut members = Vec::new();
        for (name, text) in files {
            fs::write(folder.join(name), text).unwrap();
            members.push(Member {
                name: (*name).into(),
                stamp: stamp(&folder.join(name)),
                digest: Sha256::digest(text).into(),
            });
        }
        let claim = Claim {
            folder: stamp(&folder),
            project: project.into(),
            parents,
            members,
        };
        fs::create_dir_all(records).unwrap();
        let record = claim_path(records, project);
        fs::write(&record, serde_json::to_vec(&claim).unwrap()).unwrap();
        record
    }

    #[test]
    fn an_unchanged_plugin_goes_with_its_record_and_the_folders_0_0_1_made() {
        let (_home, project, records) = project("agy-placed-unchanged");
        let record = placed(&records, &project, &FILES);
        fs::write(records.join("other.json"), fs::read(&record).unwrap()).unwrap();
        assert_eq!(
            Driver {}.placed_projects(&records),
            std::slice::from_ref(&project)
        );
        assert_eq!(retire(&records, &project), Ok(None));
        assert!(!project.join(".agents").exists() && !record.exists());

        fs::create_dir(project.join(".agents")).unwrap();
        placed(&records, &project, &FILES);
        assert_eq!(retire(&records, &project), Ok(None));
        assert!(project.join(".agents").is_dir());
        assert!(!project.join(".agents/plugins").exists());
    }

    #[test]
    fn a_changed_plugin_stays_and_loses_its_record() {
        let (_home, project, records) = project("agy-placed-changed");
        let record = placed(&records, &project, &FILES);
        let folder = project.join(PLUGIN_FOLDER);
        let hook = folder.join("hooks.json");
        fs::write(&hook, "A user's edited hook file.").unwrap();
        let why = retire(&records, &project).unwrap().unwrap();
        assert_eq!(
            why,
            format!(
                "{} was changed since Facade wrote it. Facade kept the existing files.",
                folder.display()
            )
        );
        let kept = fs::read_to_string(hook).unwrap();
        assert_eq!(kept, "A user's edited hook file.");
        assert!(!record.exists());
    }

    /// A record vouches only for the files 0.0.1 wrote.
    #[test]
    fn a_record_of_other_files_removes_none() {
        let (_home, project, records) = project("agy-placed-members");
        let mut files = FILES;
        files[2].0 = "notes.md";
        placed(&records, &project, &files);
        assert!(retire(&records, &project).unwrap().is_some());
        for (name, text) in files {
            let left = fs::read_to_string(project.join(PLUGIN_FOLDER).join(name)).unwrap();
            assert_eq!(left, text);
        }
    }

    #[test]
    fn a_plugin_without_a_record_is_never_removed() {
        let (_home, project, records) = project("agy-placed-other");
        let folder = project.join(PLUGIN_FOLDER);
        fs::create_dir_all(&folder).unwrap();
        for (name, text) in FILES {
            fs::write(folder.join(name), text).unwrap();
        }
        assert!(Driver {}.placed_projects(&records).is_empty());
        assert_eq!(retire(&records, &project), Ok(None));
        for (name, text) in FILES {
            assert_eq!(fs::read_to_string(folder.join(name)).unwrap(), text);
        }
        assert!(!records.exists());
    }

    #[test]
    fn a_run_without_a_private_plugin_uses_the_project_s() {
        let run = TestFolder::new("agy-placed-run");
        let cli = crate::catalog().get("agy").unwrap().unwrap();
        let uses = |run| {
            let recovered =
                Driver {}.recover(cli.profile(), run, "facade-mcp", crate::test_support::HOST);
            recovered.uses_legacy_project
        };
        assert!(uses(None) && uses(Some(&run)));
        fs::create_dir(run.join(PLUGIN_ROOT)).unwrap();
        assert!(!uses(Some(&run)));
    }

    /// Antigravity's title command for the runs of these tests, which reports their session.
    pub(super) fn title_hook() -> String {
        title_hook_before("")
    }

    /// [`title_hook`], with `theirs`, the person's own title command as a quoted word after a
    /// space, for the shell Antigravity runs it with.
    pub(super) fn title_hook_before(theirs: &str) -> String {
        const FILE: &str = "'/home/.facade/framework/runs/a3/1f/session'";
        by_system(
            &format!("'/opt/facade' hook title {FILE}{theirs} --cli agy --home '/home/.facade'"),
            &encoded_powershell(&format!(
                "& '/opt/facade' 'hook' 'title' {FILE}{theirs} '--cli' 'agy' '--home' '/home/.facade'; exit $LASTEXITCODE"
            )),
        )
    }

    /// The command that starts Antigravity with the run's settings and plugin, and with `given` left
    /// of the person's words.
    pub(super) fn agy_command(given: &[&str]) -> Vec<String> {
        let (settings, plugin) = (in_run("settings.json"), in_run("agy-plugin"));
        let before = ["agy", "--settings", &settings];
        words(&[&before[..], given, &["--add-dir", &plugin]].concat())
    }
}
