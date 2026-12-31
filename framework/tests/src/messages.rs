//! Shared helpers for typing drafts, tracking sends in progress and checking delivery receipts.

use std::path::Path;
use std::process::{Child, Output, Stdio};

use serde_json::{Value, json};

use crate::*;

/// Starts `facade send` in the background.
pub fn send_in_background(home: &TestHome, args: &[&str]) -> Child {
    let mut command = home.command(&test_binaries().facade);
    command
        .arg("send")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.spawn().expect("could not run facade send")
}

/// An `agent.send` from the command line under way: its connection and the call's ID.
pub struct Sending(pub DaemonTestClient, pub u64);

/// Starts an `agent.send` of `text` to `to` from the command line, with request ID `request` where
/// given, without waiting for its receipt.
pub fn begin_send(home: &TestHome, to: &str, text: &str, request: Option<&str>) -> Sending {
    let mut wire = connect(home);
    let mut args = json!({ "to": to, "text": text });
    if let Some(request) = request {
        args["request_id"] = json!(request);
    }
    let call = wire.send("call", json!({ "op": "agent.send", "args": args }));
    Sending(wire, call)
}

impl Sending {
    /// The send's answer, once it comes, within the 30 seconds a send has and some to spare.
    pub fn answer(self) -> Value {
        let Sending(wire, call) = self;
        wire.wait_for_response(call, secs(45))
            .expect("the send answers")
    }

    /// The send's receipt, once it comes.
    pub fn receipt(self) -> Value {
        let answer = self.answer();
        assert!(answer["result"].is_object(), "{answer}");
        answer["result"].clone()
    }

    /// Whether the send has answered after `wait`.
    pub fn answered_within(&self, wait: std::time::Duration) -> bool {
        self.0.wait_for_response(self.1, wait).is_some()
    }
}

/// The delivery facts of a receipt: its status, reason, how much was typed, how it was delivered.
pub fn delivery_of(receipt: &Value) -> (Value, Value, Value, Value) {
    let delivery = &receipt["message"]["delivery"];
    (
        delivery["status"].clone(),
        delivery["reason"].clone(),
        delivery["text_written"].clone(),
        delivery["delivered_via"].clone(),
    )
}

/// A receipt's facts of a message typed and submitted: delivered through the terminal, all of it.
pub fn typed_in() -> (Value, Value, Value, Value) {
    (
        json!("success"),
        Value::Null,
        json!("full"),
        json!("terminal"),
    )
}

/// The receipt address of message `message` on the machine agent `agent` runs on, such as
/// `m1@laptop`.
pub fn receipt_id(home: &TestHome, agent: &str, message: &str) -> String {
    let address = address(home, agent);
    let (_, machine) = address.split_once('@').unwrap();
    format!("{message}@{machine}")
}

/// The fake CLI agent `agent`'s own Facade Framework tools.
pub fn delivered(home: &TestHome, agent: &str, message: &str) -> String {
    let record = home.agent_record(agent).expect("the recipient");
    let address = record["address"].as_str().unwrap();
    let name = record["name"].as_str().unwrap();
    let machine = address.split_once('@').unwrap().1;
    format!("Delivered {message}@{machine} to {name} ({address}).")
}

pub fn tools_of(home: &TestHome, agent: &str) -> McpTestClient {
    McpTestClient::open_configured(home, agent)
}

/// Reads agent `agent`'s inbox through its own `read_messages` with `arguments`, and returns the
/// messages it gave.
pub fn read_messages(tools: &mut McpTestClient, arguments: Value) -> Vec<Value> {
    let read = tools.call("read_messages", arguments);
    assert_eq!(read["status"], "success", "{read}");
    read["data"]["messages"].as_array().unwrap().clone()
}

/// The IDs of `messages`, as `read_messages` gives them.
pub fn ids(messages: &[Value]) -> Vec<&str> {
    messages
        .iter()
        .map(|message| message["id"].as_str().unwrap())
        .collect()
}

/// Waits until message `number` is kept and waits for its recipient's input. Read from `facade.db`
/// itself: a read through Facade Framework would deliver it, and a send's receipt comes only once it is
/// settled.
pub fn wait_pending(home: &TestHome, number: u64) {
    assert!(
        wait_until(secs(30), || kept(home, number)
            .is_some_and(|kept| kept.0 == "pending")),
        "#m{number} is not pending: {:?}\n{}",
        kept(home, number),
        home.daemon_log()
    );
}

/// Waits until the typist has probed its recipient's draft with 📨 `probes` times and taken the
/// symbol back each time, so that message `number` waits with nothing of it typed (MSG-33). Each
/// daemon probes once per message. `keys` is the recipient's `FAKECLI_KEYS`, which also shows a
/// probe that is already over.
pub fn wait_probed(home: &TestHome, number: u64, keys: &Path, probes: usize) {
    let read = || std::fs::read(keys).unwrap_or_default();
    assert!(
        wait_until(secs(30), || {
            read().iter().filter(|key| **key == 0x7f).count() == probes
                && kept(home, number).is_some_and(|row| row.0 == "pending" && row.4.is_none())
        }),
        "#m{number} was not probed {probes} times: {:?}, {:?}\n{}",
        String::from_utf8_lossy(&read()),
        kept(home, number),
        home.daemon_log()
    );
}

/// Puts a draft into the agent's input, as a person typing does, and waits until its screen shows
/// it.
pub fn type_draft(home: &TestHome, agent: &str, draft: &str) {
    type_raw(&mut connect(home), agent, draft);
    assert!(
        wait_until(secs(10), || home
            .screen(agent)
            .contains(&format!("❯ {draft}"))),
        "{}",
        home.screen(agent)
    );
}

/// Waits up to `timeout` for a command started in the background, and returns its output, or none
/// if it is still running.
pub fn output_within(mut child: Child, timeout: std::time::Duration) -> Option<Output> {
    if !wait_until(timeout, || {
        child.try_wait().is_ok_and(|status| status.is_some())
    }) {
        let _ = child.kill();
        return None;
    }
    child.wait_with_output().ok()
}

/// What the store keeps of message `number`: its status, its reason, how much of it was typed, how
/// it was delivered, and the paste it went in. None where it is not kept, or only its outcome is,
/// for a repeat of its send. Read from `facade.db` itself, since a read through Facade Framework would
/// deliver the message.
pub type Kept = (String, Option<String>, String, Option<String>, Option<i64>);

pub fn kept(home: &TestHome, number: u64) -> Option<Kept> {
    let connection = rusqlite::Connection::open(home.path.join("framework/facade.db")).ok()?;
    connection
        .query_row(
            "SELECT status, reason, text_written, delivered_via, paste FROM messages \
             WHERE number = ?1 AND withdrawn = 0 AND private_receipt = 0",
            [number as i64],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .ok()
}
