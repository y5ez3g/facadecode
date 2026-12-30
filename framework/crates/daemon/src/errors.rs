//! Converts between the daemon's internal errors and protocol errors. For clients and other
//! machines, the daemon sends only the details allowed for each error reason. It converts errors
//! from other machines to its own format so it can handle local and remote errors the same way
//! during lookups and stops.

use facade_base::api_v1::{self, from_json, to_json};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::message::DeliveredVia;
use serde_json::{Map, Value, json};

pub(crate) fn project_error(error: ErrorBody) -> api_v1::ErrorBody {
    let mut fields = object(to_json(&error.data));
    let mut reason = fields.remove("reason").unwrap_or(Value::Null);
    let mut code = error.code;
    if error.data.available_clis.is_some() {
        reason = to_json(Reason::InvalidArgument);
        code = -32602;
    }
    if let Some(Value::Object(details)) = fields.remove("unavailable") {
        fields.extend(details);
    }
    if let Some(Value::Object(details)) = fields.remove("machine_id_conflict") {
        fields.extend(details);
    }
    if let Some(Value::Object(mut details)) = fields.remove("ssh_interaction") {
        rename(&mut details, "reason", "message");
        fields.extend(details);
    }
    let reason = reason.as_str().unwrap_or("internal");
    let allowed: &[&str] = match reason {
        "invalid_argument" => &["available_clis"],
        // A lookup by name or number alone names the machines it could not search.
        "not_found" => &[
            "record_removal",
            "agents",
            "machines",
            "program_not_on_path",
            "unreached",
        ],
        "session_not_found" => &["sessions"],
        "ambiguous_reference" => &["candidates", "agents", "machines", "sessions"],
        "ended" | "unsupported" => &["agents"],
        "partial_input" => &["text_written", "enter_written", "keys_sent", "agents"],
        "unavailable" => &[
            "agents",
            "execution",
            "machine",
            "unanswered",
            "matches",
            "machines",
            "message_ref",
            "unreached",
        ],
        "protocol_incompatible" => &["offered_api_versions", "supported_api_versions", "agents"],
        "machine_id_conflict" => &["machine_id", "paths"],
        "ssh_interaction_required" => &["message", "command"],
        "refused" => &["entry", "agents"],
        "configuration_invalid" => &["entry"],
        "worktree_failed" => &["kept"],
        _ => &[],
    };
    let confirmed_delivery = error.data.message_ref.is_some()
        && matches!(
            error.data.delivered_via,
            Some(DeliveredVia::TypedIntoInput | DeliveredVia::ReadByRecipient)
        );
    fields.retain(|key, _| {
        allowed.contains(&key.as_str())
            || key == "message_ref"
            || key == "message_address"
            || (key == "delivered_via" && confirmed_delivery)
    });
    // These reasons may report one already-authorized target. A reach refusal has no label.
    if matches!(reason, "unavailable" | "refused") && error.data.agents.len() != 1 {
        fields.remove("agents");
    }
    if let Some(Value::Array(agents)) = fields.get_mut("agents") {
        for agent in agents {
            project_label(agent);
        }
    }
    api_v1::ErrorBody {
        code,
        message: error.message,
        data: api_v1::ErrorData {
            reason: reason.to_owned(),
            details: (!fields.is_empty()).then_some(fields),
        },
    }
}

/// Peer errors enter the same in-process path as local errors for lookup and stop receipts.
pub(crate) fn received_error(error: api_v1::ErrorBody) -> ErrorBody {
    let mut details = error.data.details.unwrap_or_default();
    if let Some(execution) = details.remove("execution") {
        let mut unavailable = Map::from_iter([("execution".into(), execution)]);
        for name in ["machine", "matches", "unanswered"] {
            if let Some(value) = details.remove(name) {
                unavailable.insert(name.into(), value);
            }
        }
        details.insert("unavailable".into(), Value::Object(unavailable));
    }
    if error.data.reason == "ssh_interaction_required" {
        let mut ssh = Map::new();
        if let Some(message) = details.remove("message") {
            ssh.insert("reason".into(), message);
        }
        if let Some(command) = details.remove("command") {
            ssh.insert("command".into(), command);
        }
        if !ssh.is_empty() {
            details.insert("ssh_interaction".into(), Value::Object(ssh));
        }
    }
    if error.data.reason == "machine_id_conflict"
        && let (Some(id), Some(paths)) = (details.remove("machine_id"), details.remove("paths"))
    {
        details.insert(
            "machine_id_conflict".into(),
            json!({ "machine_id": id, "paths": paths }),
        );
    }
    details.insert("reason".into(), Value::String(error.data.reason));
    let data = from_json(Value::Object(details))
        .unwrap_or_else(|_| ErrorBody::new(Reason::Unavailable, "").data);
    ErrorBody {
        code: error.code,
        message: error.message,
        data,
    }
}

fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(value) => value,
        _ => Map::new(),
    }
}

fn rename(fields: &mut Map<String, Value>, old: &str, new: &str) {
    if let Some(value) = fields.remove(old) {
        fields.insert(new.into(), value);
    }
}

fn project_label(label: &mut Value) {
    if let Some(fields) = label.as_object_mut() {
        let kind = if fields.get("state").and_then(Value::as_str) == Some("online") {
            "guest"
        } else {
            "managed"
        };
        fields.insert("type".into(), Value::String(kind.into()));
    }
}
