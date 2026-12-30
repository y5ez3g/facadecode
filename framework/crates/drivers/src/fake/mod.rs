//! Fake CLI.

mod launch;

use facade_base::model::error::ErrorBody;
use facade_kernel::interface::Program;
use facade_kernel::interface::history::{History, SavedSession};
use facade_kernel::interface::reading::Reading;
use facade_kernel::interface::session::Session;
use facade_kernel::interface::tools::Tools;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {}

impl Program for Driver {}

impl Tools for Driver {}

impl Reading for Driver {}

impl Session for Driver {
    /// Returns an empty history because the test CLI saves no sessions.
    fn history(&self, _: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        Ok(Vec::new())
    }
}
