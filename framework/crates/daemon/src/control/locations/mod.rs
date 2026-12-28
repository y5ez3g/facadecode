//! The places a start can work in, and the worktrees a start creates.

mod worktrees;

pub(super) use worktrees::{Creations, create_worktree, preflight};

use std::path::Path;

use facade_base::api_v1::daemon as wire;
use facade_base::model::error::ErrorBody;

use crate::control::{Control, launch};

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
            let login = launch::read_login_environment().await?;
            let mut stored = self.records.agent_infos();
            stored.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            folders.push(login.home);
            for record in stored {
                if !folders.contains(&record.cwd) && Path::new(&record.cwd).is_dir() {
                    folders.push(record.cwd);
                }
            }
        }
        let mut locations = Vec::new();
        for folder in folders {
            preflight(Path::new(&folder), None).await?;
            let places = worktrees::places(&folder).await;
            locations.extend(places.into_iter().map(|place| wire::LocationInfo {
                location_id: place.location_id,
                label: place.label,
                path: place.path,
                kind: place.kind,
                source_folder: (!recent).then(|| folder.clone()),
            }));
        }
        Ok(locations)
    }
}
