//! The places a start can work in, and the worktrees a start creates.

pub(crate) mod worktrees;

pub(crate) use crate::control::locations::worktrees::{preflight, read as read_locations};

use std::path::Path;

use facade_base::model::error::ErrorBody;
use facade_base::model::machine::WorkingLocation;

use crate::control::locations::worktrees::Creations;

/// The worktree creations under way on this machine.
#[derive(Default)]
pub(crate) struct Windows {
    creations: Creations,
}

impl Windows {
    /// Creates a worktree for a start on this machine. Creations into one `.worktrees` folder
    /// take turns.
    pub(crate) async fn create_local_worktree(
        &self,
        source: &Path,
        branch: &str,
    ) -> Result<WorkingLocation, ErrorBody> {
        crate::control::locations::worktrees::create_worktree(source, branch, &self.creations).await
    }
}
