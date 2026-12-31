//! The notices Facade Framework sends an agent, as a test finds them typed into a CLI or read from an
//! inbox. `bus/notices/text.rs` in the daemon has their words and the test of each.

use serde_json::json;

use crate::{McpTestClient, TestHome};

/// The notices that the test CLIs submitted, in order.
pub fn typed_notices(home: &TestHome) -> Vec<String> {
    home.submitted_messages()
        .into_iter()
        .filter(|text| text.starts_with("🔔"))
        .collect()
}

/// The notices in the inbox of `tools`' agent or Guest, in order. One that is still to be typed counts
/// as read from here on, and is not typed any more (MSG-16).
pub fn inbox_notices(tools: &mut McpTestClient) -> Vec<String> {
    let read = tools.call("read_messages", json!({ "last": 20 }));
    assert_eq!(read["status"], "success", "{read}");
    read["data"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["from"] == "facade")
        .map(|message| message["text"].as_str().unwrap_or_default().to_owned())
        .collect()
}

pub fn says_blocked(notice: &str, address: &str) -> bool {
    says_of_agent(notice, address, "Blocked")
}

pub fn says_error(notice: &str, address: &str) -> bool {
    says_of_agent(notice, address, "Error")
}

pub fn says_ended(notice: &str, address: &str) -> bool {
    says_of_agent(notice, address, "Ended")
}

/// `to` is the recipient as the title names it, such as `worker (a2@devbox)`.
pub fn says_not_delivered(notice: &str, message: &str, to: &str) -> bool {
    title(notice) == format!("Message {message} to {to} · Not delivered")
}

/// Whether the title says `what` of the agent at `address`, with its name before the address.
fn says_of_agent(notice: &str, address: &str, what: &str) -> bool {
    title(notice)
        .strip_prefix("Agent ")
        .and_then(|rest| rest.strip_suffix(&format!(" ({address}) · {what}")))
        .is_some_and(|name| !name.is_empty())
}

fn title(notice: &str) -> &str {
    let text = notice.strip_prefix("🔔 ").unwrap_or(notice);
    text.lines().next().unwrap_or_default()
}
