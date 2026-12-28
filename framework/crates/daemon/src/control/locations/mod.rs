//! The places a start can work in, and the worktrees a start creates.

mod worktrees;

pub(super) use worktrees::preflight;

use std::path::Path;

use facade_base::api_v1::daemon as wire;
use facade_base::model::error::ErrorBody;
use facade_base::model::machine::WorkingLocation;

use crate::control::{Control, launch};
use worktrees::Creations;

/// The worktree creations under way on this machine.
#[derive(Default)]
pub(super) struct Locations {
    creations: Creations,
}

impl Locations {
    /// Creates a worktree for a start on this machine. Creations into one `.worktrees` folder
    /// take turns.
    pub(super) async fn create_worktree(
        &self,
        source: &Path,
        branch: &str,
    ) -> Result<WorkingLocation, ErrorBody> {
        worktrees::create_worktree(source, branch, &self.creations).await
    }
}

impl Control {
    /// Lists the locations in `folders` where an agent can start. If `folders` is empty, checks the
    /// user's home folder and the working folders of local agents, skipping any working folder that
    /// no longer exists.
    pub(crate) async fn list_locations(
        &self,
        mut folders: Vec<String>,
    ) -> Result<Vec<wire::LocationInfo>, ErrorBody> {
        let recent = folders.is_empty();
        if recent {
            let (_, home) = launch::read_login_environment().await?;
            let mut stored = self.records.agent_infos();
            stored.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            folders.push(home);
            for record in stored {
                if !folders.contains(&record.cwd) && Path::new(&record.cwd).is_dir() {
                    folders.push(record.cwd);
                }
            }
        }
        let mut locations = Vec::new();
        for folder in folders {
            preflight(Path::new(&folder), None).await?;
            let catalog = worktrees::read(std::slice::from_ref(&folder), &Default::default()).await;
            locations.extend(
                catalog
                    .locations()
                    .iter()
                    .map(|location| wire::LocationInfo {
                        location_id: location.location_id.clone(),
                        label: location.label.clone(),
                        path: location.path.clone(),
                        kind: location.kind,
                        source_folder: (!recent).then(|| folder.clone()),
                    }),
            );
        }
        Ok(locations)
    }
}
