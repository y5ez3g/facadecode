//! The message tools: `send_message` sends one message for the actor the server acts for, and the
//! checks of its arguments and of `read_messages`'.

use std::time::Instant;

use facade_base::address;
use facade_base::api_v1;
use facade_base::api_v1::daemon::{
    AgentTarget, DaemonCall, ReplyTo, SendArgs, SendResult, SendWait,
};
use facade_base::model::agent::AgentKind;
use facade_base::model::message::{
    DeliveredVia, DeliveryFailure, DeliveryStatus, TextWritten, check_message_text,
};
use serde_json::{Map, Value, json};

use crate::access::mcp::daemon_calls::result;
use crate::access::mcp::envelope;
use crate::access::mcp::schema::{Problems, optional, text};
use crate::access::mcp::verified_tools::ToolReply;
use crate::access::mcp::{ActorIdentity, Relay, ToolCall};
use crate::bus::{SendControl, SendTurn};
use crate::records::time_limits;

/// Refuses a message's text as Facade Framework would before keeping it.
pub(super) fn check_send(arguments: &Map<String, Value>, problems: &mut Problems) {
    let text = arguments.get("text").and_then(Value::as_str);
    if let Some(Err(problem)) = text.map(check_message_text) {
        problems.add(problem);
    }
}

/// Refuses `after` and `last` together: each selects the messages itself.
pub(super) fn check_read(arguments: &Map<String, Value>, problems: &mut Problems) {
    if arguments.contains_key("after") && arguments.contains_key("last") {
        problems.add("Cannot combine after with last; use only one");
    }
}

/// Sends once through the daemon, with the relay's original deadline and request ID.
pub(super) async fn send_verified(
    relay: &Relay,
    actor: &ActorIdentity,
    arguments: Map<String, Value>,
    call: &ToolCall,
    send_turn: Option<SendTurn>,
) -> ToolReply {
    let send_deadline = call.arrived + time_limits::DELIVERY_TIME;
    let left = send_deadline.saturating_duration_since(Instant::now());
    if left.is_zero() && call.replay == crate::access::mcp::lines::Replay::First {
        return send_before_deadline().into();
    }
    let mut cancel = call.cancellation();
    let turn = match send_turn {
        Some(turn) => tokio::select! {
            biased;
            () = cancel.requested() => None,
            turn = turn.until(send_deadline.into()) => turn,
        },
        None => None,
    };
    // A cancelled send can check and withdraw its own saved receipt without waiting for I5.
    if turn.is_none()
        && !cancel.is_requested()
        && call.replay == crate::access::mcp::lines::Replay::First
    {
        return send_before_deadline().into();
    }

    let args = SendArgs {
        to: AgentTarget::Selector(text(&arguments, "to")),
        text: text(&arguments, "text"),
        reply_to: optional(&arguments, "reply_to").map(ReplyTo::Address),
        request_id: Some(call.request_id.clone()),
        time_left_ms: Some(left.as_millis() as u64),
        wait_for: Some(SendWait::Inbox),
        allow_unsupported_receipt: false,
    };
    drop(arguments);
    facade_base::test_points::gate_for_test("mcp-writing-send");
    facade_base::test_points::gate_for_test("mcp-before-send");
    let sent = (relay.verified.services.call)(
        &actor.reference,
        DaemonCall::AgentSend(args),
        SendControl {
            deadline: Some(send_deadline),
            admission: turn.map(|turn| relay.send_order.admitted(turn)),
            relay: call.output.as_ref().map(|output| output.link.clone()),
            ..SendControl::default()
        },
        cancel.clone(),
        None,
    )
    .await;
    match result!(sent, Sent) {
        Ok(sent) => sent_result(*sent).into(),
        Err(error) if cancel.is_requested() && error.data.reason == "cancelled" => {
            ToolReply::Cancelled
        }
        Err(error) if expired_unsent(&error) => send_before_deadline().into(),
        Err(error) => send_failure(&error).into(),
    }
}

/// Whether the delivery deadline passed before the message was sent. Versions 0.1.0 and 0.1.1
/// return `unavailable` for several failures, so only the exact wording identifies this timeout.
fn expired_unsent(error: &api_v1::ErrorBody) -> bool {
    match error.data.reason.as_str() {
        "timeout" => true,
        "unavailable" => {
            error.message == "The delivery deadline passed before the message was sent."
        }
        _ => false,
    }
}

fn send_before_deadline() -> Value {
    envelope::failure(
        "timeout",
        format!(
            "The {}-second deadline expired before the send was accepted; nothing was sent",
            time_limits::SEND_TIMEOUT.as_secs()
        ),
    )
}

fn sent_result(sent: SendResult) -> Value {
    let delivery = &sent.message.delivery;
    match delivery_word(delivery.status, delivery.delivered_via) {
        Some(how) => envelope::success(json!({ "id": sent.id, "delivery": how })),
        None => delivery_failed(&sent),
    }
}

fn delivery_word(status: DeliveryStatus, via: Option<DeliveredVia>) -> Option<&'static str> {
    match status {
        DeliveryStatus::Success => via.and_then(delivered_word),
        DeliveryStatus::Pending => Some("waiting_in_inbox"),
        _ => None,
    }
}

fn delivered_word(via: DeliveredVia) -> Option<&'static str> {
    match via {
        DeliveredVia::TypedIntoInput => Some("typed_into_input"),
        DeliveredVia::ReadByRecipient => Some("read_by_recipient"),
        DeliveredVia::ReturnedToRequest => Some("returned_to_request"),
        _ => None,
    }
}

fn send_failure(wire: &api_v1::ErrorBody) -> Value {
    let mut error = envelope::tool_error(wire);
    let reference = error.data.message_ref.take();
    let delivered = error.data.delivered_via.take().and_then(delivered_word);
    let mut failure = envelope::refusal(&error);
    if let Some(reference) = reference {
        failure["data"]["id"] = json!(address::format_message_address(
            &reference.message_id,
            &reference.machine_id
        ));
    }
    if let Some(delivery) = delivered {
        failure["data"]["delivery"] = json!(delivery);
    }
    failure
}

fn delivery_failed(sent: &SendResult) -> Value {
    let delivery = &sent.message.delivery;
    let submission_unconfirmed = delivery.status != DeliveryStatus::Success
        && (delivery.enter_written != Some(true)
            || delivery.reason == Some(DeliveryFailure::SubmissionUnconfirmed));
    let unconfirmed = sent.recipient.as_ref().filter(|recipient| {
        !sent.withdrawn
            && recipient.kind == AgentKind::Managed
            && delivery.text_written != TextWritten::None
            && submission_unconfirmed
    });
    let to = unconfirmed.map_or(sent.message.to.as_str(), |recipient| {
        recipient.address.as_str()
    });
    let mut words = delivery.failure_words(to);
    if sent.withdrawn {
        words +=
            &format!("; the message was withdrawn from {to}'s inbox and can be sent again later");
    } else if unconfirmed.is_some()
        && facade_base::model::message::is_unconfirmed_submission(delivery)
    {
        words = facade_base::model::message::UNCONFIRMED_SUBMISSION.to_string();
    } else if unconfirmed.is_some()
        && delivery.reason != Some(DeliveryFailure::InteractionAfterWrite)
    {
        words += &format!(
            ". Use read_screen to check {to}'s terminal. Resend only after confirming that the \
             message did not arrive."
        );
    }
    let reason = serde_json::to_value(delivery.reason.unwrap_or(DeliveryFailure::Unknown))
        .ok()
        .and_then(|reason| reason.as_str().map(str::to_string))
        .unwrap_or_default();
    let mut failure = envelope::failure(&reason, words);
    failure["data"] = json!({ "id": sent.id });
    failure
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The MCP server distinguishes a timeout before sending from a lost connection even when the
    /// recipient's machine reports `unavailable` for both, as in versions 0.1.0 and 0.1.1.
    #[test]
    fn a_send_that_expired_unsent_is_a_timeout_from_every_supported_version() {
        let expired = |reason: &str, message: &str| {
            expired_unsent(&api_v1::ErrorBody {
                code: -32000,
                message: message.into(),
                data: api_v1::ErrorData {
                    reason: reason.into(),
                    details: None,
                },
            })
        };
        let words = "The delivery deadline passed before the message was sent.";
        assert!(expired("timeout", words));
        assert!(expired("unavailable", words));
        assert!(!expired(
            "unavailable",
            "gpu: The machine session closed. The result is unknown."
        ));
    }
}
