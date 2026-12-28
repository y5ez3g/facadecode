//! Calling the daemon for a verified actor and projecting its typed result.

use std::time::{Duration, Instant};

use facade_base::api_v1::{
    self,
    daemon::{BatchStopAccepted, DaemonCall, StopArgs},
};

use crate::access::calls::CallResult;
use crate::access::mcp::{ActorIdentity, Relay};
use crate::bus::delivery::SendControl;
use crate::records::api::Cancel;

/// The maximum time used for a tool's daemon query.
pub(super) const CALL_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) async fn call(
    relay: &Relay,
    actor: &ActorIdentity,
    operation: DaemonCall,
    deadline: Option<Instant>,
) -> Result<CallResult, api_v1::ErrorBody> {
    (relay.verified.services.call)(
        &actor.reference,
        operation,
        SendControl {
            deadline,
            ..SendControl::default()
        },
        Cancel::default(),
        None,
    )
    .await
}

/// Calls the daemon for at most `deadline`. With `answer_by`, an operation that can answer in part,
/// such as the roster, answers by then.
pub(super) async fn query(
    relay: &Relay,
    actor: &ActorIdentity,
    operation: DaemonCall,
    deadline: Instant,
    answer_by: Option<Instant>,
) -> Result<CallResult, api_v1::ErrorBody> {
    tokio::time::timeout_at(deadline.into(), call(relay, actor, operation, answer_by))
        .await
        .map_err(|_| {
            crate::records::api::error(
                "unavailable",
                "Facade Framework did not respond to the query before the deadline",
            )
        })?
}

/// A response that crossed a machine connection has already been serialized by its holder.
macro_rules! result {
    ($response:expr, $variant:ident) => {
        match $response {
            Ok(crate::access::calls::CallResult::$variant(result)) => Ok(result),
            Ok(crate::access::calls::CallResult::Wire(result)) => {
                facade_base::api_v1::decode_arguments(result)
            }
            Ok(_) => Err(crate::records::api::error(
                "internal",
                "Facade Framework returned the result of a different operation",
            )),
            Err(error) => Err(error),
        }
    };
}

pub(super) use result;

/// MCP-10: An accepted job outlives the tool call that requested it.
pub(super) async fn call_stop(
    relay: &Relay,
    actor: &ActorIdentity,
    args: StopArgs,
    deadline: Instant,
    cancel: Cancel,
) -> Result<BatchStopAccepted, api_v1::ErrorBody> {
    let (send, mut received) = tokio::sync::oneshot::channel();
    let waiting = (relay.verified.services.call)(
        &actor.reference,
        DaemonCall::AgentStop(args),
        SendControl {
            deadline: Some(deadline),
            ..SendControl::default()
        },
        cancel,
        Some(Box::new(move |result| {
            let _ = send.send(result);
        })),
    );
    tokio::select! {
        biased;
        Ok(accepted) = &mut received => Ok(accepted),
        final_reply = waiting => {
            if let Ok(accepted) = received.try_recv() {
                return Ok(accepted);
            }
            let final_reply = result!(final_reply, Stopped)?;
            Ok(final_reply.into())
        }
    }
}
