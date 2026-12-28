//! Shared test helpers for building CLI catalogs. Each test specifies only the fields it needs.

use facade_base::model::error::ErrorBody;
use serde::Deserialize;
use serde_json::{Value, json};

use facade_kernel::interface::history::{History, SavedSession};
use facade_kernel::interface::launch::{Launch, LaunchPlan, Run};
use facade_kernel::interface::reading::Reading;
use facade_kernel::interface::session::Session;
use facade_kernel::interface::tools::Tools;
use facade_kernel::interface::{Catalog, Program, Registration};

/// A test driver for a CLI whose rule file has no `own` section. It adds nothing to the launch and
/// returns no saved sessions.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleOnly {}

impl Program for RuleOnly {}

impl Launch for RuleOnly {
    fn prepare(&self, _: &Run, _: &mut LaunchPlan) -> Result<(), ErrorBody> {
        Ok(())
    }
}

impl Tools for RuleOnly {}

impl Session for RuleOnly {
    fn history(&self, _: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        Ok(Vec::new())
    }
}

impl Reading for RuleOnly {}

/// Registers a test CLI using only its rule file.
pub(crate) const fn rule_only(cli: &'static str, json: &'static str) -> Registration {
    Registration::new::<RuleOnly>(cli, json)
}

/// The least JSON a CLI can have, with `more` merged into it.
pub(crate) fn profile_json(cli: &str, more: &Value) -> Value {
    let mut profile = json!({
        "format": 1,
        "catalog": { "cli": cli, "display_name": cli, "order": 1 },
        "program": { "name": cli },
        "launch": { "arguments": { "reserved": [] } },
        "tools": {},
        "session": { "capture": "none" },
        "typing": {},
        "reading": {},
    });
    merge(&mut profile, more);
    profile
}

/// Updates `into` with the contents of `more`, merging nested objects recursively.
pub(crate) fn merge(into: &mut Value, more: &Value) {
    match (into, more) {
        (Value::Object(into), Value::Object(more)) => {
            for (key, value) in more {
                merge(into.entry(key).or_insert(Value::Null), value);
            }
        }
        (into, more) => *into = more.clone(),
    }
}

/// A catalog of CLIs, each its name and what its JSON has beyond the least.
pub(crate) fn catalog(clis: &[(&'static str, Value)]) -> Catalog {
    let registrations: Vec<_> = clis
        .iter()
        .map(|(cli, more)| {
            let json = profile_json(cli, more).to_string().leak();
            rule_only(cli, json)
        })
        .collect();
    Catalog::new(registrations.leak())
}
