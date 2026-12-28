//! The one envelope every tool answers with. A success is `{"status": "success"}`, with `data`
//! where the call has facts to give. A failure is `{"status": "failure", "reason", "message"}`,
//! whose message says what is wrong, whether anything was done and what to do next. The model reads
//! it as JSON text and gets the same object as the call's structured content.

use facade_base::address::{format_message_address, machine_id_selector};
use facade_base::api_v1;
use facade_base::model::error::{ErrorBody, Reason};
use serde::Serialize;
use serde_json::{Value, json};

/// A success, carrying `data` where it holds anything.
pub(super) fn success(data: Value) -> Value {
    match data {
        Value::Object(fields) if !fields.is_empty() => {
            json!({ "status": "success", "data": fields })
        }
        _ => json!({ "status": "success" }),
    }
}

pub(super) fn encode(data: impl Serialize) -> Result<Value, ErrorBody> {
    serde_json::to_value(data)
        .map(success)
        .map_err(ErrorBody::internal)
}

/// A failure for `reason`, a short word, saying in `message` what went wrong, whether anything was
/// done, and what to do next.
pub(super) fn failure(reason: &str, message: impl Into<String>) -> Value {
    json!({ "status": "failure", "reason": reason, "message": message.into() })
}

pub(super) fn daemon_refusal(error: &api_v1::ErrorBody) -> Value {
    refusal(&tool_error(error))
}

/// Restores the details used by the MCP receipt from the daemon's error.
pub(super) fn tool_error(error: &api_v1::ErrorBody) -> ErrorBody {
    let mut data = error.data.details.clone().unwrap_or_default();
    for field in ["agents", "machines", "sessions", "available_clis"] {
        data.remove(field);
    }
    match error.data.reason.as_str() {
        "unavailable" if data.contains_key("execution") => {
            let fields = ["execution", "machine", "matches", "unanswered"];
            let unavailable = fields
                .into_iter()
                .filter_map(|field| data.remove(field).map(|value| (field.to_string(), value)))
                .collect();
            data.insert("unavailable".into(), Value::Object(unavailable));
        }
        "machine_id_conflict" => {
            let conflict =
                json!({ "machine_id": data.remove("machine_id"), "paths": data.remove("paths") });
            data.insert("machine_id_conflict".into(), conflict);
        }
        "ssh_interaction_required" => {
            // SEC-13. A relay can report the cause, but not the login command or its details.
            data.remove("message");
            data.remove("command");
        }
        _ => {}
    }
    data.insert("reason".into(), json!(error.data.reason));
    let mut projected = ErrorBody::new(
        serde_json::from_value(json!(error.data.reason)).unwrap_or(Reason::Unknown),
        &error.message,
    );
    if let Ok(details) = serde_json::from_value(Value::Object(data)) {
        projected.data = details;
    }
    projected.code = error.code;
    projected
}

/// The daemon's error with the public reason and structured details.
pub(super) fn refusal(error: &ErrorBody) -> Value {
    let reason = error.data.reason.canonical_name();
    let mut refused = failure(reason, error.message.clone());
    if let Value::Object(mut details) = json!(error.data) {
        // The terminal's diagnostic rows belong to the daemon protocol.
        for field in ["reason", "agents", "machines", "sessions", "available_clis"] {
            details.remove(field);
        }
        if let Some(message) = &error.data.message_ref {
            let id = &message.message_id;
            details.remove("message_ref");
            let machine = machine_id_selector(&message.machine_id);
            details.insert(
                "address".into(),
                json!(format_message_address(id, &machine)),
            );
            details.insert("id".into(), json!(id));
        }
        if !details.is_empty() {
            refused["data"] = Value::Object(details);
        }
    }
    refused
}

#[cfg(test)]
mod tests {
    use facade_base::model::machine::{ExecutionOutcome, Unavailable};
    use facade_base::model::message::{MessageRef, TextWritten};

    use super::*;

    #[test]
    fn a_refusal_names_its_message_by_a_copyable_address() {
        let here = "00000000-0000-4000-8000-000000000001";
        let mut error = ErrorBody::new(Reason::Unavailable, "the receipt was lost");
        error.data.message_ref = Some(MessageRef {
            machine_id: here.into(),
            message_id: "m7".into(),
        });
        error.data.unavailable = Some(Unavailable {
            execution: ExecutionOutcome::OutcomeUnknown,
            machine: None,
            matches: Vec::new(),
            unanswered: Vec::new(),
        });
        let refusal = refusal(&error);
        assert_eq!(refusal["reason"], "unavailable");
        assert_eq!(
            refusal["data"],
            json!({
                "id": "m7", "address": "m7@id:00000000000040008000000000000001",
                "unavailable": { "execution": "outcome_unknown" },
            })
        );
        let displayed = refusal["data"]["address"].as_str().unwrap();
        let parsed = facade_base::address::parse_message_address(displayed).unwrap();
        assert_eq!(parsed.message_id, "m7");
        assert!(
            parsed
                .machine
                .unwrap()
                .matches(&facade_base::model::machine::MachineIdentity {
                    machine_id: here.into(),
                    name: "another-name".into(),
                })
        );
    }

    /// The envelope carries data only when the tool has facts to report.
    #[test]
    fn the_envelope_holds_status_and_data_or_reason_and_message() {
        assert_eq!(success(json!({})), json!({ "status": "success" }));
        assert_eq!(
            success(json!({ "id": "#m3" })),
            json!({ "status": "success", "data": { "id": "#m3" } })
        );
        assert_eq!(
            serde_json::to_string(&failure("not_found", "no agent #a9")).unwrap(),
            r#"{"status":"failure","reason":"not_found","message":"no agent #a9"}"#
        );
    }

    #[test]
    fn daemon_refusals_keep_their_canonical_reason_and_details() {
        for (reason, name) in [
            (Reason::InvalidSettings, "invalid_settings"),
            (Reason::CallerUnavailable, "caller_unavailable"),
            (Reason::IncompatibleProtocol, "incompatible_protocol"),
            (Reason::Refused, "refused"),
            (Reason::Upgrading, "upgrading"),
            (Reason::NotFound, "not_found"),
            (Reason::InvalidArgument, "invalid_argument"),
        ] {
            let error = ErrorBody::new(reason, "the call could not go ahead");
            assert_eq!(refusal(&error), failure(name, error.message));
        }
        let mut partial = ErrorBody::new(Reason::PartialInput, "the run ended during input");
        partial.data.text_written = Some(TextWritten::Partial);
        partial.data.enter_written = Some(false);
        let reply = refusal(&partial);
        assert_eq!(reply["reason"], "partial_input", "{reply}");
        assert_eq!(
            reply["data"],
            json!({ "text_written": "partial", "enter_written": false })
        );
    }
}
