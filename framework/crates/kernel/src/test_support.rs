//! Shared test helpers for building CLI catalogs. Each test specifies only the fields it needs.

use serde_json::{Value, json};

use crate::interface::catalog::{Catalog, FORMAT, Registration};

/// The least JSON a CLI can have, with `more` merged into it.
pub(crate) fn profile_json(cli: &str, more: &Value) -> Value {
    let mut profile = json!({
        "format": FORMAT,
        "catalog": { "cli": cli, "display_name": cli, "order": 1 },
        "program": { "name": cli },
        "launch": { "arguments": { "reserved": [] } },
        "project": {},
        "mcp": {},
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
            Registration::rule_only(cli, json)
        })
        .collect();
    Catalog::new(registrations.leak())
}
