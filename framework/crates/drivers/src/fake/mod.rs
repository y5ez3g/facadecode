//! Fake CLI.

mod launch;

use facade_kernel::rules::catalog::{Program, Registration};
use facade_kernel::rules::project::Project;
use facade_kernel::rules::reading::Reading;
use facade_kernel::rules::session::Session;
use serde::Deserialize;

pub(super) const REGISTRATION: Registration =
    Registration::new::<Driver>("fake", include_str!("fake.json"));

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Driver {}

impl Program for Driver {}

impl Project for Driver {}

impl Reading for Driver {}

impl Session for Driver {}
