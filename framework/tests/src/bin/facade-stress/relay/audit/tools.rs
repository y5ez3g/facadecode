//! Associate an exact onward baton with its native MCP tool result.

use std::collections::HashMap;

use facade_scenarios::serde_json::{self, Value};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in super::super) enum Outcome {
    #[default]
    NotObserved,
    Unavailable,
    Accepted,
    Error,
}

#[derive(Default)]
pub(super) struct Calls {
    results: HashMap<String, Option<bool>>,
    unmatched: bool,
}

impl Calls {
    fn started(&mut self, id: &Value) {
        if let Some(id) = id.as_str() {
            self.results.entry(id.to_owned()).or_default();
        } else {
            self.unmatched = true;
        }
    }

    fn result(&mut self, id: &Value, error: Option<bool>) {
        if let Some(stored) = id.as_str().and_then(|id| self.results.get_mut(id))
            && let Some(error) = error
        {
            // A later acceptance for this ID is sufficient evidence of a successful retry.
            *stored = Some(stored.unwrap_or(true) && error);
        }
    }

    fn terminal(&mut self, id: &Value, error: Option<bool>) {
        self.started(id);
        self.result(id, error);
    }

    pub fn outcome(&self) -> Outcome {
        if self.unmatched || self.results.values().any(Option::is_none) {
            Outcome::Unavailable
        } else if self.results.values().any(|result| *result == Some(false)) {
            Outcome::Accepted
        } else if self.results.is_empty() {
            Outcome::NotObserved
        } else {
            Outcome::Error
        }
    }

    pub fn jsonl(&mut self, cli: &str, record: &Value, baton: &str) {
        let message = &record["message"];
        match cli {
            "claude" => {
                for part in message["content"].as_array().into_iter().flatten() {
                    match part["type"].as_str() {
                        Some("tool_use") if named_send(&part["name"], &part["input"], baton) => {
                            self.started(&part["id"])
                        }
                        Some("tool_result") => {
                            self.result(&part["tool_use_id"], Some(part["is_error"] == true))
                        }
                        _ => {}
                    }
                }
            }
            "pi" if record["type"] == "message" => {
                if message["role"] == "assistant" {
                    for part in message["content"].as_array().into_iter().flatten() {
                        if part["type"] == "toolCall"
                            && named_send(&part["name"], &part["arguments"], baton)
                        {
                            self.started(&part["id"]);
                        }
                    }
                } else if message["role"] == "toolResult" {
                    self.result(&message["toolCallId"], message["isError"].as_bool());
                    for call in message["nestedCalls"]["calls"]
                        .as_array()
                        .into_iter()
                        .flatten()
                    {
                        if named_send(&call["name"], &call["arguments"], baton) {
                            self.terminal(&call["id"], status(call["status"].as_str()));
                        }
                    }
                }
            }
            "codex" => self.codex(record, baton),
            _ => {}
        }
    }

    fn codex(&mut self, record: &Value, baton: &str) {
        let item = &record["payload"];
        if record["type"] == "event_msg" && item["type"] == "mcp_tool_call_end" {
            let invocation = &item["invocation"];
            if invocation["server"] == "facade"
                && invocation["tool"] == "send_message"
                && argument_text(&invocation["arguments"], baton)
            {
                let result = &item["result"];
                let error = result.get("Err").map(|_| true).or_else(|| {
                    result
                        .get("Ok")
                        .map(|ok| ok["isError"].as_bool().unwrap_or(false))
                });
                self.terminal(&item["call_id"], error);
            }
        } else if record["type"] == "response_item" {
            match item["type"].as_str() {
                Some("function_call")
                    if named_send(&item["name"], &item["arguments"], baton)
                        || (item["namespace"] == "mcp__facade"
                            && item["name"] == "send_message"
                            && argument_text(&item["arguments"], baton)) =>
                {
                    self.started(&item["call_id"])
                }
                Some("function_call_output" | "mcp_tool_call_output") => {
                    self.result(&item["call_id"], result_error(&item["output"]))
                }
                _ => {}
            }
        }
    }

    pub fn opencode(&mut self, part: &Value, baton: &str) {
        let state = &part["state"];
        let name = part.get("name").unwrap_or(&part["tool"]);
        if part["type"] == "tool" && named_send(name, &state["input"], baton) {
            let id = part
                .get("id")
                .or(part.get("callID"))
                .unwrap_or(&Value::Null);
            let terminal = status(state["status"].as_str());
            let returned = if terminal == Some(false) {
                result_error(&state["content"])
                    .or_else(|| result_error(&state["output"]))
                    .or(terminal)
            } else {
                terminal
            };
            self.terminal(id, returned);
        }
    }
}

fn named_send(name: &Value, args: &Value, baton: &str) -> bool {
    matches!(
        name.as_str(),
        Some("mcp__facade__send_message" | "facade_send_message")
    ) && argument_text(args, baton)
}

fn argument_text(args: &Value, baton: &str) -> bool {
    args["text"] == baton
        || args
            .as_str()
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .is_some_and(|args| args["text"] == baton)
}

fn status(value: Option<&str>) -> Option<bool> {
    match value {
        Some("error") => Some(true),
        Some("completed" | "ok") => Some(false),
        _ => None,
    }
}

fn result_error(value: &Value) -> Option<bool> {
    let direct = || {
        value["isError"]
            .as_bool()
            .or_else(|| match value["status"].as_str() {
                Some("failure") => Some(true),
                Some("success") => Some(false),
                _ => None,
            })
    };
    if let Some(flag) = direct() {
        return Some(flag);
    }
    if let Some(text) = value.as_str() {
        let text = if text.starts_with("Wall time: ") {
            text.split_once("\nOutput:\n")?.1
        } else {
            text
        };
        let json: Value = serde_json::from_str(text).ok()?;
        return result_error(&json);
    }
    if let Some(items) = value.as_array() {
        return items.iter().find_map(|item| result_error(&item["text"]));
    }
    value.get("structuredContent").and_then(result_error)
}
