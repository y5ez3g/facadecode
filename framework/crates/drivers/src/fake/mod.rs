//! Fake CLI.

mod launch;

use facade_kernel::interface::catalog::Program;
use facade_kernel::interface::project::Project;
use facade_kernel::interface::reading::Reading;
use facade_kernel::interface::session::Session;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {}

impl Program for Driver {}

impl Project for Driver {}

impl Reading for Driver {}

impl Session for Driver {}
