//! Fake CLI.

mod launch;

use facade_kernel::rules::catalog::Program;
use facade_kernel::rules::project::Project;
use facade_kernel::rules::reading::Reading;
use facade_kernel::rules::session::Session;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {}

impl Program for Driver {}

impl Project for Driver {}

impl Reading for Driver {}

impl Session for Driver {}
