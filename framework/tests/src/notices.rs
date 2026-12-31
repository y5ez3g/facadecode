//! The notices Facade Framework sends an agent, as a test finds them typed into a CLI or read from an
//! inbox. `bus/notices.rs` in the daemon has their words.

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

pub fn says_blocked(notice: &str, agent: &str) -> bool {
    notice.contains(&format!("({agent}), which you started, waits for "))
}

pub fn says_error(notice: &str, agent: &str) -> bool {
    notice.contains(&format!("({agent}) ")) && notice.contains("It has been in Error for ")
}

pub fn says_ended(notice: &str, agent: &str) -> bool {
    notice.contains(&format!("({agent}) ")) && notice.contains(" saved session ")
}

pub fn says_not_delivered(notice: &str, message: &str, to: &str) -> bool {
    notice.contains(&format!("Message {message} to {to} failed."))
}
