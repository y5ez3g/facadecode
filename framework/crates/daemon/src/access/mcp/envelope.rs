//! The one envelope every tool answers with. A success is `{"status": "success"}`, with `data`
//! where the call has facts to give. A failure is `{"status": "failure", "reason", "message"}`,
//! whose message says what is wrong, whether anything was done and what to do next. The model reads
//! it as JSON text and gets the same object as the call's structured content.

use facade_base::api_v1;
use facade_base::model::error::{ErrorBody, Reason, SendFailure};
use facade_base::model::message::WindowDeliveryOutcome;
use serde::Serialize;
use serde_json::{Value, json};

use crate::access::mcp::addresses::Addresses;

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

/// The daemon's error with the public reason and structured details.
pub(super) fn refusal(error: &ErrorBody) -> Value {
    refusal_with_addresses(error, &Addresses::default())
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
            let fields = ["execution", "machine", "window", "matches", "unanswered"];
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

fn refusal_with_addresses(error: &ErrorBody, addresses: &Addresses<'_>) -> Value {
    let SendFailure {
        mut error,
        window_delivery: outcomes,
    } = error.clone().into();
    direct_login_path_advice(&mut error);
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
            details.insert(
                "address".into(),
                json!(addresses.qualified(id, &message.machine_id)),
            );
            details.insert("id".into(), json!(id));
        }
        if let Some(outcomes) = outcomes {
            details.insert(
                "window_delivery".into(),
                window_delivery(&outcomes, addresses),
            );
        }
        if let Some(unavailable) = details.get_mut("unavailable")
            && let Some(window) = error
                .data
                .unavailable
                .as_ref()
                .and_then(|data| data.window.as_ref())
        {
            unavailable["window"] = json!(addresses.window(window));
        }
        if !details.is_empty() {
            refused["data"] = Value::Object(details);
        }
    }
    refused
}

/// MCP-6: change only the complete known login-shell hint, in both reader-facing copies at once.
fn direct_login_path_advice(error: &mut ErrorBody) {
    if error.data.reason != Reason::NotFound {
        return;
    }
    let Some(missing) = &mut error.data.program_not_on_path else {
        return;
    };
    let Some(hint) = missing.login_shell.as_deref() else {
        return;
    };
    let Some(direct) = direct_login_path_hint(hint) else {
        return;
    };
    let (problem, available) = match error.message.rsplit_once("\nAvailable CLIs: ") {
        Some((problem, available)) if !available.contains('\n') && available.ends_with('.') => {
            (problem, Some(available))
        }
        Some(_) => return,
        None => (error.message.as_str(), None),
    };
    let Some(prefix) = problem.strip_suffix(&format!(". {hint}")) else {
        return;
    };
    if prefix.is_empty() {
        return;
    }
    let mut message = format!("{prefix}. {direct}");
    if let Some(available) = available {
        message.push_str(&format!("\nAvailable CLIs: {available}"));
    }
    error.message = message;
    missing.login_shell = Some(direct);
}

/// The existing zsh, bash and other-shell templates, without rereading their source facts.
fn direct_login_path_hint(hint: &str) -> Option<String> {
    let (facts, location) = hint.rsplit_once("\n  Tip: Please add the CLI's folder to PATH in ")?;
    let location = location.strip_suffix('.')?;
    let (name, reads) = facts
        .strip_prefix("Facade Framework reads PATH from ")?
        .split_once(" as a login shell without a terminal.")?;
    let known = match name {
        "zsh" => {
            let folder = location.strip_suffix("/.zprofile")?;
            reads == format!(" This reads {folder}/.zprofile but not {folder}/.zshrc.")
        }
        "bash" => {
            matches!(location, "~/.bash_profile" | "~/.bash_login" | "~/.profile")
                && reads
                    == format!(
                        " This reads {location}; changes to PATH in ~/.bashrc after its terminal check do not apply."
                    )
        }
        _ => reads.is_empty() && location == format!("the login configuration for {name}"),
    };
    known.then(|| format!("{facts} Add the CLI's folder to PATH in {location}."))
}

/// Each attempted window's receipt uses a copyable address.
pub(super) fn window_delivery(
    outcomes: &[WindowDeliveryOutcome],
    addresses: &Addresses<'_>,
) -> Value {
    Value::Array(
        outcomes
            .iter()
            .map(|outcome| {
                let window = addresses.window(outcome.window());
                match outcome {
                    WindowDeliveryOutcome::Delivered { .. } => {
                        json!({ "window": window, "state": "delivered" })
                    }
                    WindowDeliveryOutcome::NotDelivered { reason, .. } => {
                        json!({ "window": window, "state": "not_delivered", "reason": reason })
                    }
                    WindowDeliveryOutcome::OutcomeUnknown { .. } => {
                        json!({ "window": window, "state": "outcome_unknown" })
                    }
                }
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use facade_base::model::error::{ProgramNotOnPath, Reason};
    use facade_base::model::machine::{ExecutionOutcome, Unavailable, WindowRef};
    use facade_base::model::message::{
        MessageRef, TextWritten, WindowDelivery, WindowDeliveryFailure,
    };

    use super::*;

    #[test]
    fn path_refusals_convert_only_matching_login_shell_advice() {
        let hints = [
            (
                "Facade Framework reads PATH from zsh as a login shell without a terminal. This reads ~/.zprofile but not ~/.zshrc.\n  Tip: Please add the CLI's folder to PATH in ~/.zprofile.",
                "Facade Framework reads PATH from zsh as a login shell without a terminal. This reads ~/.zprofile but not ~/.zshrc. Add the CLI's folder to PATH in ~/.zprofile.",
            ),
            (
                "Facade Framework reads PATH from zsh as a login shell without a terminal. This reads /custom zsh/.zprofile but not /custom zsh/.zshrc.\n  Tip: Please add the CLI's folder to PATH in /custom zsh/.zprofile.",
                "Facade Framework reads PATH from zsh as a login shell without a terminal. This reads /custom zsh/.zprofile but not /custom zsh/.zshrc. Add the CLI's folder to PATH in /custom zsh/.zprofile.",
            ),
            (
                "Facade Framework reads PATH from bash as a login shell without a terminal. This reads ~/.bash_profile; changes to PATH in ~/.bashrc after its terminal check do not apply.\n  Tip: Please add the CLI's folder to PATH in ~/.bash_profile.",
                "Facade Framework reads PATH from bash as a login shell without a terminal. This reads ~/.bash_profile; changes to PATH in ~/.bashrc after its terminal check do not apply. Add the CLI's folder to PATH in ~/.bash_profile.",
            ),
            (
                "Facade Framework reads PATH from bash as a login shell without a terminal. This reads ~/.bash_login; changes to PATH in ~/.bashrc after its terminal check do not apply.\n  Tip: Please add the CLI's folder to PATH in ~/.bash_login.",
                "Facade Framework reads PATH from bash as a login shell without a terminal. This reads ~/.bash_login; changes to PATH in ~/.bashrc after its terminal check do not apply. Add the CLI's folder to PATH in ~/.bash_login.",
            ),
            (
                "Facade Framework reads PATH from bash as a login shell without a terminal. This reads ~/.profile; changes to PATH in ~/.bashrc after its terminal check do not apply.\n  Tip: Please add the CLI's folder to PATH in ~/.profile.",
                "Facade Framework reads PATH from bash as a login shell without a terminal. This reads ~/.profile; changes to PATH in ~/.bashrc after its terminal check do not apply. Add the CLI's folder to PATH in ~/.profile.",
            ),
            (
                "Facade Framework reads PATH from fish as a login shell without a terminal.\n  Tip: Please add the CLI's folder to PATH in the login configuration for fish.",
                "Facade Framework reads PATH from fish as a login shell without a terminal. Add the CLI's folder to PATH in the login configuration for fish.",
            ),
        ];
        let problems = [
            (
                "opencode",
                "opencode was not found on the login shell's PATH in /work tree, and clis.alias does not specify its location",
            ),
            (
                "my executable",
                "/settings/facade.json:3:20: clis.alias.program is set to \"my executable\", which was not found on the login shell's PATH in /work tree",
            ),
            (
                "another executable",
                "/settings/facade.json:4:18: clis.alias.command is set to \"another executable\", which was not found on the login shell's PATH in /work tree",
            ),
        ];
        for (hint, direct) in hints {
            for (program, problem) in problems {
                for available in [
                    "\nAvailable CLIs: zeta, alpha.",
                    "\nAvailable CLIs: none.",
                    "",
                ] {
                    let mut error =
                        ErrorBody::new(Reason::NotFound, format!("{problem}. {hint}{available}"));
                    error.data.program_not_on_path = Some(ProgramNotOnPath {
                        program: program.into(),
                        login_shell: Some(hint.into()),
                    });
                    let original = error.clone();
                    let expected = json!({
                        "status": "failure",
                        "reason": "not_found",
                        "message": format!("{problem}. {direct}{available}"),
                        "data": { "program_not_on_path": {
                            "program": program, "login_shell": direct,
                        } },
                    });
                    assert_eq!(refusal(&error), expected);
                    assert_eq!(error, original);

                    let wire: api_v1::ErrorBody = serde_json::from_value(json!({
                        "code": error.code, "message": error.message,
                        "data": { "reason": "not_found", "details": {
                            "program_not_on_path": error.data.program_not_on_path,
                        } },
                    }))
                    .unwrap();
                    let original = wire.clone();
                    assert_eq!(daemon_refusal(&wire), expected);
                    assert_eq!(wire, original);
                }
            }
        }

        let (hint, direct) = hints[0];
        let known_message = format!("{}. {hint}\nAvailable CLIs: none.", problems[0].1);
        let missing = |hint: Option<&str>| {
            Some(ProgramNotOnPath {
                program: "opencode".into(),
                login_shell: hint.map(str::to_owned),
            })
        };
        let unknown = "The shell supplied different advice.\n  Tip: Please keep this text.";
        let inconsistent = hint.replace("in ~/.zprofile.", "in ~/.zshrc.");
        let cases = [
            (Reason::NotFound, None, known_message.clone()),
            (Reason::NotFound, missing(None), known_message.clone()),
            (Reason::Unavailable, missing(Some(hint)), known_message.clone()),
            (Reason::NotFound, missing(Some(unknown)), format!("Missing. {unknown}")),
            (Reason::NotFound, missing(Some(&inconsistent)), format!("Missing. {inconsistent}")),
            (Reason::NotFound, missing(Some(hint)), format!("{known_message}\nOther detail")),
            (Reason::NotFound, missing(Some(hint)), format!("Missing. {hint}\nAvailable CLIs: none")),
            (Reason::NotFound, missing(Some(hint)), format!("Missing. {hint}\n  Tip: Keep this other advice.")),
            (Reason::NotFound, missing(Some(hint)), hint.to_string()),
            (Reason::NotFound, missing(Some(direct)), format!("Missing. {direct}")),
            (Reason::NotFound, None, "clis.tool.program is \"/not-runnable\", and /not-runnable is not a program that can be run".into()),
            (
                Reason::Unavailable,
                None,
                "Could not start keeper from /example/.keeper/facade: Facade Framework could not \
                 verify that the keeper can request folder access for itself on macOS. Startup \
                 was stopped.\n  Tip: Please update Facade Framework. If you already have the \
                 latest version, report this error to the Facade Framework maintainers and \
                 include your macOS version."
                    .into(),
            ),
        ];
        for (reason, missing, message) in cases {
            let mut error = ErrorBody::new(reason, &message);
            error.data.program_not_on_path = missing.clone();
            let original = error.clone();
            let mut expected = failure(reason.canonical_name(), message);
            if let Some(missing) = missing {
                expected["data"] = json!({ "program_not_on_path": missing });
            }
            assert_eq!(refusal(&error), expected);
            assert_eq!(error, original);
        }
    }

    #[test]
    fn refusals_project_each_window_delivery_state() {
        let here = "00000000-0000-4000-8000-000000000001";
        let remote = "00000000-0000-4000-8000-000000000002";
        let addresses = Addresses {
            here,
            machines: &[],
        };
        let window = WindowRef {
            machine_id: here.into(),
            window_id: "win-2".into(),
        };
        let unknown = WindowRef {
            machine_id: remote.into(),
            window_id: "win-3".into(),
        };
        let mut error = ErrorBody::new(Reason::Unavailable, "the receipt was lost");
        error.data.message_ref = Some(MessageRef {
            machine_id: here.into(),
            message_id: "m7".into(),
        });
        error.data.unavailable = Some(Unavailable {
            execution: ExecutionOutcome::OutcomeUnknown,
            machine: None,
            window: Some(unknown.clone()),
            matches: Vec::new(),
            unanswered: Vec::new(),
        });
        error.data.window_delivery = Some(WindowDelivery {
            delivered: Vec::new(),
            not_delivered: vec![WindowDeliveryFailure {
                window: window.clone(),
                reason: "not_watching".into(),
            }],
            outcome_unknown: vec![unknown],
        });
        assert_eq!(ErrorBody::from(SendFailure::from(error.clone())), error);
        let refusal = refusal_with_addresses(&error, &addresses);
        assert_eq!(refusal["reason"], "unavailable");
        assert_eq!(
            refusal["data"],
            json!({
                "id": "m7", "address": "m7@id:00000000000040008000000000000001",
                "unavailable": {
                    "execution": "outcome_unknown", "window": "win-3@id:00000000000040008000000000000002",
                },
                "window_delivery": [
                    {"window": "win-2", "state": "not_delivered", "reason": "not_watching"},
                    {"window": "win-3@id:00000000000040008000000000000002", "state": "outcome_unknown"},
                ],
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

        let mut error = ErrorBody::new(Reason::Unavailable, "no window took it");
        error.data.windows = Some(vec![WindowDeliveryFailure {
            window,
            reason: "window_disconnected".into(),
        }]);
        assert_eq!(ErrorBody::from(SendFailure::from(error.clone())), error);
        assert_eq!(
            refusal_with_addresses(&error, &addresses)["data"],
            json!({
                "window_delivery": [
                    {"window": "win-2", "state": "not_delivered", "reason": "window_disconnected"},
                ],
            })
        );
        error.data.windows = Some(Vec::new());
        assert_eq!(
            refusal_with_addresses(&error, &addresses)["data"],
            json!({ "window_delivery": [] }),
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
