//! The checks of the terminal tools' arguments, and what a refused input answers. Text and keys go
//! in without draft protection: they can edit a draft or answer a menu.

use facade_base::api_v1::ErrorBody;
use facade_base::key_input::{KeyProblem, NAMED_KEYS, key_problems};
use facade_base::model::terminal::first_control;
use serde_json::{Map, Value, json};

use crate::access::mcp::envelope;
use crate::access::mcp::schema::Problems;

/// Refuses control characters before any text is typed.
pub(super) fn check_text(arguments: &Map<String, Value>, problems: &mut Problems) {
    let Some(text) = arguments.get("text").and_then(Value::as_str) else {
        return;
    };
    if let Some(problem) = first_control(text) {
        problems.add(format!(
            "{problem}. Use press_keys with Esc or another key name"
        ));
    }
}

/// Refuses all problems in the key batch the schema read.
pub(super) fn check_keys(arguments: &Map<String, Value>, problems: &mut Problems) {
    if !arguments.contains_key("keys") {
        return;
    }
    for problem in key_problems(&key_strings(arguments)) {
        let words = match &problem {
            KeyProblem::Count(_) => problem.to_string(),
            KeyProblem::Unknown {
                replacement: Some(name),
                ..
            } => format!("{problem}. Use {name:?}"),
            KeyProblem::Unknown { .. } => format!(
                "{problem}. Use {}, Ctrl+A to Ctrl+Z, or one non-control Unicode character",
                NAMED_KEYS.join(", ")
            ),
        };
        problems.add(words);
    }
}

/// The keys argument's strings, in order.
fn key_strings(arguments: &Map<String, Value>) -> Vec<String> {
    let Some(keys) = arguments.get("keys").and_then(Value::as_array) else {
        return Vec::new();
    };
    keys.iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// What input that did not all go in answers: cut off partway, or refused with nothing typed.
pub(super) fn input_failure(error: &ErrorBody) -> Value {
    let mut refusal = envelope::daemon_refusal(error);
    if error.data.reason == "partial_input" {
        // Versions 0.1.0 and 0.1.1 omit the final period.
        let message = error.message.trim_end_matches('.');
        refusal["message"] = json!(format!("{message}. Use read_screen before typing again."));
    }
    refusal
}

#[cfg(test)]
mod tests {
    use facade_base::api_v1::ErrorData;

    use super::*;

    /// After partial input, the advice to use `read_screen` starts a new sentence even when the
    /// agent's machine runs 0.1.0 or 0.1.1. If nothing was typed, the original message stays
    /// unchanged.
    #[test]
    fn partial_input_says_to_read_the_screen() {
        let said = |reason: &str, message: &str| {
            let refusal = input_failure(&ErrorBody {
                code: -32000,
                message: message.into(),
                data: ErrorData {
                    reason: reason.into(),
                    details: None,
                },
            });
            refusal["message"].as_str().unwrap().to_owned()
        };
        assert_eq!(
            said(
                "partial_input",
                "Agent a3 stopped. Only part of the text was typed."
            ),
            "Agent a3 stopped. Only part of the text was typed. Use read_screen before typing again."
        );
        assert_eq!(
            said("partial_input", "a3 ended; part of the text was typed"),
            "a3 ended; part of the text was typed. Use read_screen before typing again."
        );
        let nothing = "Agent a3 stopped. Nothing was typed.";
        assert_eq!(said("ended", nothing), nothing);
    }
}
