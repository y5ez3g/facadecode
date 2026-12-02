//! Messages between agents and to the person, as `agent.send` asks: records resolve the recipient,
//! messages keep the message and settle it, and the recipient's typist types it. A start's prompt
//! and the results messages write go the same way. Input of any kind reaches an agent through
//! [`Daemon::hand_input`].

mod order;

use std::borrow::Cow;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use facade_base::address::selector as addresses;
use facade_base::api_v1::daemon as wire;
use facade_base::api_v1::daemon::Caller;
use facade_base::model::agent::AgentLabel;
use facade_base::model::message::{
    COMMAND_LINE_LABEL, DeliveredVia, Delivery, DeliveryFailure, DeliveryStatus, FACADE,
    FACADE_LABEL, Message, SendOutcome, StartOutcome, TextWritten, start_result_text_at,
};
use facade_base::{
    jsonrpc::decode_arguments,
    model::error::{ErrorBody, Reason, SendFailure},
};
use facade_base::{
    model::agent::AgentRef,
    model::machine::{ExecutionOutcome, MachineIdentity},
    model::message::MessageRef,
};
use tokio::sync::{OwnedRwLockReadGuard, mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::agent::{
    self, AgentCommand, AgentHandle, Input, InputRejection, MessageTyping, Submission,
};
use crate::api;
use crate::command_replies::{Answer, CommandWait};
use crate::lifecycle::{RelayLink, Work};
use crate::machine_service::machine_address_part;
use crate::messages::{self, Due, Earlier, Outcome, Posted, PostedResult, Settled};
use crate::operations::{check_request_id, request_words};
use crate::records::{OperationTarget, Reach};
use crate::result_waits::{reply_key, start_key};
use crate::service::{Forwarded, sender_from};
use crate::store::{PasteHeader, SendRoute, SendRouteBinding};
use crate::{
    Cancel, Daemon, MAX_TERMINAL_SEND, Sender, delivery_limit, gate_for_test, log,
    send_route_cutoff,
};

pub(crate) use order::{SendAdmission, SendOrder, SendTurn};

/// A resolved reply address refers to a message absent from the sender's inbox.
pub(crate) fn missing_reply_inbox(reply: &wire::ReplyTo) -> ErrorBody {
    let address = match reply {
        wire::ReplyTo::Address(address) => address.as_str(),
        wire::ReplyTo::Reference(reference) => reference.message_id.as_str(),
    };
    ErrorBody::new(
        Reason::NotFound,
        format!("no message {address} is in the sender's inbox"),
    )
}

type SendFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
type LocalReceipt = (SendOutcome, Option<MessageRef>, Option<AgentLabel>);
type DeliveryFuture<'a> = SendFuture<'a, Result<LocalReceipt, SendFailure>>;
type ReceiptFuture<'a> = SendFuture<'a, Result<wire::SendResult, ErrorBody>>;

struct SendOrigin<'a> {
    machine: &'a str,
    sender: Sender,
    admission: Option<SendAdmission>,
    relay: Option<Arc<RelayLink>>,
    binding: Option<RouteSave<'a>>,
}

type SaveTurn<'a> = (
    tokio::sync::MutexGuard<'a, ()>,
    Option<OwnedRwLockReadGuard<()>>,
);

struct RouteSave<'a> {
    _turn: SaveTurn<'a>,
    route: SendRouteBinding,
}

#[derive(Default)]
pub(crate) struct SendControl {
    pub(crate) deadline: Option<std::time::Instant>,
    pub(crate) admission: Option<SendAdmission>,
    pub(crate) relay: Option<Arc<RelayLink>>,
}

async fn send_effect(
    relay: Option<&RelayLink>,
    until: Instant,
    cancel: &mut Cancel,
) -> Result<Option<OwnedRwLockReadGuard<()>>, ErrorBody> {
    let Some(relay) = relay else { return Ok(None) };
    tokio::select! {
        biased;
        () = cancel.requested() => Err(send_cancelled_before_save()),
        () = tokio::time::sleep_until(until) => Err(send_before_deadline()),
        admitted = relay.effect() => admitted.map(Some),
    }
}

fn send_cancelled_before_save() -> ErrorBody {
    ErrorBody::new(
        Reason::Cancelled,
        "the send was cancelled before it was saved",
    )
}

fn log_repeat(message: &Message, request_id: &str) {
    log(
        "info",
        &format!(
            "{}, #{}'s to #{}, answers its request {request_id} again",
            message.message_id, message.from, message.to
        ),
    );
}

fn terminal_send_window(remaining: Duration, wait: wire::SendWait) -> Duration {
    // Settlement can take two grace periods past delivery. Leave another for the receipt to travel
    // back before the request deadline. An inbox receipt does not wait for settlement.
    let periods = match wait {
        wire::SendWait::Inbox => 1,
        wire::SendWait::Delivery | wire::SendWait::Result => 3,
    };
    remaining.saturating_sub(messages::RESPONSE_GRACE * periods)
}

/// How input waits where its agent has no room for it now, or a resize waits to take effect.
pub(crate) enum InputWait {
    /// It does not wait: a call with an ID fails with `capacity_exceeded`.
    Refuse,
    /// It waits until its call is cancelled: a notification, which its connection's end cancels.
    UntilCancelled(Cancel),
    /// It waits as long as its caller does: a message, which its deadline bounds.
    Always,
}

/// A message from `from` to `to`, pending until `deadline`, or with no deadline: a start's prompt
/// until its delivery begins, or a guest's until its next turn. The store numbers it.
pub(crate) fn pending_message(
    from: Sender,
    to: &str,
    text: String,
    reply_to: Option<String>,
    deadline: Option<String>,
) -> Message {
    Message {
        message_ref: None,
        from_machine_id: None,
        reply_to_machine_id: None,
        message_id: String::new(),
        from: from.from,
        from_name: from.from_name,
        to: to.to_string(),
        text,
        reply_to,
        command_line_reply: false,
        from_window: None,
        call_id: None,
        result: None,
        at: facade_base::time::iso_now(),
        delivery: Delivery {
            status: DeliveryStatus::Pending,
            reason: None,
            text_written: TextWritten::None,
            enter_written: Some(false),
            deadline,
            delivered_via: None,
            delivered_at: None,
        },
    }
}

/// The message, its withdrawal status, and any reply the Guest was waiting for. A cancel and
/// a removed inbox still answer with their respective errors.
fn settled_answer(
    settled: Option<Settled>,
    to: &str,
    message_id: &str,
) -> Result<(Message, bool, Option<MessageRef>), ErrorBody> {
    match settled {
        Some(Settled::Kept(message)) => Ok((*message, false, None)),
        Some(Settled::Withdrawn(message)) => Ok((*message, true, None)),
        Some(Settled::WithdrawnWhileWaiting {
            message,
            expected_reply_to,
        }) => Ok((*message, true, Some(expected_reply_to))),
        Some(Settled::Cancelled) => Err(ErrorBody::new(
            Reason::Cancelled,
            format!("{message_id} was withdrawn before anything of it was typed; it is not kept"),
        )),
        None => Err(ErrorBody::new(
            Reason::Ended,
            format!("{to} was removed with its messages; what became of {message_id} is not known"),
        )),
    }
}

/// What the typist says an agent said: the message's text, from its sender.
pub(crate) fn submission_of(message: &Message) -> Submission {
    Submission {
        text: message.text.clone(),
        sender: Sender {
            from: message.from.clone(),
            from_name: message.from_name.clone(),
        },
    }
}

/// Projects the result's agent and prompt, which both belong to the machine that started it.
pub(crate) fn render_start_result(
    result: &StartOutcome,
    visible: &[MachineIdentity],
) -> Result<String, ErrorBody> {
    let agent = result.agent.reference();
    let selector = machine_address_part(&agent.machine_id, visible)?;
    let prompt = MessageRef {
        machine_id: agent.machine_id.clone(),
        message_id: result.prompt.message_id.clone(),
    };
    Ok(start_result_text_at(
        result,
        &addresses::format_agent_address(&agent.agent_id, &selector),
        &addresses::format_message_address(&prompt.message_id, &selector),
    ))
}

impl Daemon {
    /// The store serializes its transactions. MCP contenders wait for their turn on the
    /// runtime before entering a blocking store section.
    async fn send_store_turn(
        &self,
        relay: Option<&RelayLink>,
    ) -> Option<tokio::sync::MutexGuard<'_, ()>> {
        if relay.is_some() {
            Some(self.send_store.lock().await)
        } else {
            None
        }
    }

    /// Serializes route saves (MSG-4). A relay also needs a handover permit. Neither is held
    /// while waiting for the other.
    async fn send_save_turn(
        &self,
        relay: Option<&RelayLink>,
        until: Instant,
        cancel: &mut Cancel,
    ) -> Result<SaveTurn<'_>, ErrorBody> {
        loop {
            let store = tokio::select! {
                biased;
                () = cancel.requested() => return Err(send_cancelled_before_save()),
                () = tokio::time::sleep_until(until) => return Err(send_before_deadline()),
                store = self.send_store.lock() => store,
            };
            let Some(relay) = relay else {
                return Ok((store, None));
            };
            if let Some(effect) = relay.try_effect()? {
                send_time_left(until)?;
                if cancel.is_requested() {
                    return Err(send_cancelled_before_save());
                }
                return Ok((store, Some(effect)));
            }
            drop(store);
            drop(send_effect(Some(relay), until, cancel).await?);
        }
    }

    /// Projects durable machine IDs into the references read on this machine's terminal.
    pub(crate) fn message_text(&self, message: &Message) -> String {
        self.render_message_text(message, PasteHeader::ReplyGuidance)
    }

    /// MSG-11: Renders the heading used for this paste, including after daemon takeover.
    pub(crate) fn render_message_text(&self, message: &Message, header: PasteHeader) -> String {
        let legacy = header == PasteHeader::Legacy;
        let sender_labels = matches!(
            header,
            PasteHeader::SenderLabels | PasteHeader::ReplyGuidance
        );
        if message.from == FACADE {
            let projected = message.result.as_ref().and_then(|result| {
                self.machine_identities()
                    .and_then(|visible| render_start_result(result, &visible))
                    .ok()
            });
            let text = projected.as_deref().unwrap_or(&message.text);
            if legacy {
                let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
                let id = &message.message_id;
                return if rest.is_empty() {
                    format!("🔔 {first} · {id}")
                } else {
                    format!("🔔 {first} · {id}\n{rest}")
                };
            }
            if sender_labels {
                return format!("🔔 {FACADE_LABEL} (cannot reply) · {text}");
            }
            return format!("🔔 {text}");
        }
        let (sender, address) = if matches!(message.from.as_str(), "human" | "command_line") {
            let command_line = if legacy {
                "the command line"
            } else {
                COMMAND_LINE_LABEL
            };
            if message.command_line_reply && message.from == "command_line" {
                let machine = self
                    .machine_address_part(&self.machine_id)
                    .unwrap_or_else(|_| self.machine_id.clone());
                let address =
                    addresses::format_command_reply_address(&message.message_id, &machine);
                let marker = if sender_labels { "" } else { "#" };
                (format!("{command_line} ({marker}{address})"), Some(address))
            } else {
                (command_line.to_owned(), None)
            }
        } else {
            let from = AgentRef {
                agent_id: message.from.clone(),
                machine_id: message
                    .from_machine_id
                    .clone()
                    .unwrap_or_else(|| self.machine_id.clone()),
            };
            let address = self.agent_address(&from).unwrap_or_else(|_| {
                if legacy {
                    from.exact_address()
                } else {
                    addresses::format_agent_address(&from.agent_id, &from.machine_id)
                }
            });
            let sender = message.from_name.as_ref().map_or_else(
                || address.clone(),
                |name| {
                    format!(
                        "{} ({address})",
                        facade_base::model::terminal::display_name(name)
                    )
                },
            );
            (sender, Some(address))
        };
        let reply = message
            .reply_to
            .as_ref()
            .map(|message_id| {
                let reference = MessageRef {
                    message_id: message_id.clone(),
                    machine_id: message
                        .reply_to_machine_id
                        .clone()
                        .unwrap_or_else(|| self.machine_id.clone()),
                };
                let address = if reference.machine_id == self.machine_id {
                    reference.message_id
                } else {
                    self.message_address(&reference).unwrap_or_else(|_| {
                        format!("{}@{}", reference.message_id, reference.machine_id)
                    })
                };
                let label = if legacy { "Reply to" } else { "in reply to" };
                format!(" · {label} {address}")
            })
            .unwrap_or_default();
        if legacy {
            return format!(
                "📨 Message from {sender} · {}{reply}\n{}",
                message.message_id, message.text
            );
        }
        let id = &message.message_id;
        let answer = if header == PasteHeader::ReplyGuidance {
            match address {
                Some(address) => {
                    format!(
                        " · only send_message reaches the sender: answer with send_message(to=\"{address}\", reply_to=\"{id}\", text=…)"
                    )
                }
                None => " · no reply address: answer in your terminal".to_owned(),
            }
        } else {
            String::new()
        };
        format!(
            "📨 Message {id} from {sender}{reply}{answer}\n{}",
            message.text
        )
    }

    /// Hands input to `agent`'s current run, waiting for room as `wait` says, until the run takes
    /// it or ends. Input waiting for a run that ended never reaches the next one.
    pub(crate) async fn hand_input(
        &self,
        agent: &AgentHandle,
        mut input: Input,
        wait: InputWait,
    ) -> Result<(), ErrorBody> {
        let id = agent.id().to_string();
        let run = agent.run();
        let room_changed = agent.input_room_changed();
        let mut cancel = match wait {
            InputWait::UntilCancelled(ref cancel) => Some(cancel.clone()),
            _ => None,
        };
        loop {
            // Listening before the input goes, so that no change of room is missed.
            let room = room_changed.notified();
            tokio::pin!(room);
            room.as_mut().enable();
            let (reply, taken) = oneshot::channel();
            if !agent
                .send(AgentCommand::WriteInput { input, run, reply })
                .await
            {
                return Err(crate::operations::agent_stopped(&id));
            }
            match taken
                .await
                .map_err(|_| crate::operations::agent_stopped(&id))?
            {
                Ok(()) => return Ok(()),
                Err(InputRejection::AgentExited) => {
                    return Err(ErrorBody::new(Reason::Ended, format!("{id} ended")));
                }
                Err(InputRejection::Backpressured(back)) => input = back,
                Err(InputRejection::TooLarge(bytes)) => {
                    return Err(ErrorBody::new(
                        Reason::CapacityExceeded,
                        format!(
                            "input is limited to 1 MiB a call; in agent {id}'s terminal this \
                             input takes {bytes} bytes"
                        ),
                    ));
                }
            }
            match (&wait, cancel.as_mut()) {
                (InputWait::Refuse, _) => {
                    return Err(ErrorBody::new(
                        Reason::CapacityExceeded,
                        format!(
                            "agent {id} cannot accept this input: its {} KiB of waiting input \
                             is full, or a resize is waiting to take effect",
                            agent::MAX_INPUT_BYTES / 1024
                        ),
                    ));
                }
                (InputWait::UntilCancelled(_), Some(cancel)) => {
                    tokio::select! {
                        () = room => {}
                        () = cancel.requested() => {
                            return Err(ErrorBody::new(Reason::Unavailable, "the connection closed"));
                        }
                    }
                }
                _ => room.await,
            }
            gate_for_test("before-input-retry");
        }
    }

    pub(crate) async fn route_send(
        self: &Arc<Self>,
        caller: &Caller,
        args: wire::SendArgs,
        incoming: Option<Forwarded>,
        cancel: Cancel,
        control: SendControl,
    ) -> Result<wire::SendResult, ErrorBody> {
        // Admission uses the addressing and storage state. Release that frame before waiting
        // for terminal delivery, retaining only the saved receipt and what settles it.
        let received = facade_base::perf_now!();
        let receipt = Box::pin(self.admit_send(caller, args, incoming, cancel, control)).await?;
        let result = receipt.await;
        if let Ok(sent) = &result {
            let key = &sent.message.message_id;
            facade_base::perf_mark_at!(received, "c1.daemon.received", key);
            facade_base::perf_mark!("c1.daemon.answer", key);
        }
        result
    }

    async fn admit_send<'a>(
        self: &'a Arc<Self>,
        caller: &'a Caller,
        mut args: wire::SendArgs,
        incoming: Option<Forwarded>,
        mut cancel: Cancel,
        control: SendControl,
    ) -> Result<ReceiptFuture<'a>, ErrorBody> {
        if args.allow_unsupported_receipt && !matches!(caller, Caller::Terminal { .. }) {
            return Err(ErrorBody::refused(
                "only a terminal can request an unsupported delivery receipt",
            ));
        }
        let forwarded = incoming.is_some();
        let limit = incoming
            .as_ref()
            .and_then(|call| call.remaining)
            .map(|remaining| remaining.as_millis().min(u64::MAX as u128) as u64);
        let budget = match (limit, args.time_left_ms) {
            (Some(outer), Some(inner)) => Some(outer.min(inner)),
            (outer, inner) => outer.or(inner),
        };
        let terminal = matches!(caller, Caller::Terminal { .. });
        let forward_delivery = terminal
            && !forwarded
            && args.time_left_ms.is_some()
            && matches!(
                args.wait_for,
                Some(wire::SendWait::Delivery | wire::SendWait::Result)
            );
        let (due, forward_until) = match args.wait_for {
            None => {
                let due = Due::within(budget);
                let until = due.instant;
                (due, until)
            }
            Some(wait) => {
                let cap = if terminal {
                    MAX_TERMINAL_SEND
                } else {
                    Duration::from_secs(30)
                };
                let left = budget
                    .map(Duration::from_millis)
                    .unwrap_or_else(delivery_limit)
                    .min(cap);
                let window = if terminal && !forwarded {
                    terminal_send_window(left, wait)
                } else {
                    left
                };
                let now = Instant::now();
                let cutoff = control.deadline.map(Instant::from_std);
                let bound = |until: Instant| cutoff.map_or(until, |cutoff| cutoff.min(until));
                let due = bound(now + window);
                // Leave part of the peer exchange for settlement and the receipt, just as for a
                // local send. The holder caps delivery with the shorter budget in the send args.
                let forward_until = if forward_delivery {
                    bound(now + left)
                } else {
                    due
                };
                (Due::until(due), forward_until)
            }
        };
        let command_request = args.wait_for == Some(wire::SendWait::Result) && terminal;
        if command_request && args.request_id.is_none() {
            return Err(ErrorBody::invalid_argument(
                "a command-line reply wait needs a request ID",
            ));
        }
        let mut binding = None;
        let (recipient, sender, replay) = if let Some(call) = incoming {
            let recipient = match &args.to {
                wire::AgentTarget::Reference(reference)
                    if reference.machine_id == self.machine_id =>
                {
                    api::agent_ref(reference.clone())
                }
                _ => {
                    return Err(ErrorBody::invalid_argument(
                        "a forwarded send needs the resolved local recipient",
                    ));
                }
            };
            (recipient, sender_from(caller, call.from_name), true)
        } else {
            let sender = sender_from(caller, self.caller_name(caller));
            let request = args.request_id.as_deref();
            if let Some(id) = request {
                check_request_id(id)?;
            }
            let target = match &args.to {
                wire::AgentTarget::Selector(address) => Cow::Borrowed(address.as_str()),
                wire::AgentTarget::Reference(reference) => {
                    Cow::Owned(api::agent_ref(reference.clone()).exact_address())
                }
            };
            let target = target.trim_matches(facade_base::settings::is_space);
            let table = self.store.message_table();
            let retained = if let Some(request) = request {
                let _store = self.send_store_turn(control.relay.as_deref()).await;
                crate::blocking_in_place(|| {
                    table.send_target(&sender.from, request, target, send_route_cutoff)
                })
                .map_err(ErrorBody::internal)?
            } else {
                None
            };
            let (route, replay) = match retained {
                Some(route) => (route, true),
                None => {
                    if let Some(address) = addresses::parse_command_reply_address(target)
                        .map_err(|error| ErrorBody::invalid_argument(error.to_string()))?
                    {
                        let _effect =
                            send_effect(control.relay.as_deref(), due.instant, &mut cancel).await?;
                        let result = self
                            .send_command_reply(caller, &args, address, due.instant, cancel)
                            .await?;
                        return Ok(Box::pin(async move { Ok(result) }));
                    }
                    if control.deadline.is_some() {
                        if cancel.is_requested() {
                            return Err(send_cancelled_before_save());
                        }
                        send_time_left(due.instant)?;
                    }
                    self.check_message_sender(caller)?;
                    let reply = if args.reply_to.is_some() {
                        let _store = self.send_store_turn(control.relay.as_deref()).await;
                        self.original_reply(caller, args.reply_to.as_ref())?
                    } else {
                        None
                    };
                    if control.relay.is_some() {
                        gate_for_test("mcp-send-before-resolve");
                    }
                    let resolving = self.addressed_agent(
                        caller,
                        args.to.clone(),
                        OperationTarget::Send {
                            allow_unsupported_receipt: args.allow_unsupported_receipt,
                        },
                    );
                    let recipient = tokio::select! {
                        biased;
                        () = cancel.requested() => return Err(send_cancelled_before_save()),
                        result = tokio::time::timeout_at(due.instant, resolving) => {
                            result.map_err(|_| send_before_deadline())??
                        }
                    };
                    if let Some((_, original)) = &reply
                        && original != &recipient
                    {
                        return Err(ErrorBody::invalid_argument(
                            "reply_to belongs to a different sender; use the original sender's address or omit reply_to",
                        ));
                    }
                    let route = SendRoute {
                        recipient,
                        reply: reply.map(|(message, _)| message),
                    };
                    if let Some(request) = request {
                        let turn = self
                            .send_save_turn(control.relay.as_deref(), due.instant, &mut cancel)
                            .await?;
                        if route.recipient.machine_id == self.machine_id {
                            // Recheck under the save turn. An earlier attempt with this ID may
                            // have saved while the address was being resolved (MSG-4).
                            let retained = crate::blocking_in_place(|| {
                                table.send_target(&sender.from, request, target, send_route_cutoff)
                            })
                            .map_err(ErrorBody::internal)?;
                            if let Some(retained) = retained {
                                (retained, true)
                            } else {
                                // Keep the route with the inbox message before a receipt or
                                // paste can follow (MSG-2, MSG-10).
                                binding = Some(RouteSave {
                                    _turn: turn,
                                    route: SendRouteBinding {
                                        target: target.into(),
                                        route: route.clone(),
                                    },
                                });
                                (route, false)
                            }
                        } else {
                            // A remote inbox may accept the message before we see its answer.
                            // Make the route durable before forwarding (MSG-45).
                            let pinned = crate::blocking_in_place(|| {
                                table.keep_send_target(
                                    &sender.from,
                                    request,
                                    target,
                                    &route,
                                    send_route_cutoff,
                                )
                            })
                            .map_err(ErrorBody::internal)?;
                            drop(turn);
                            pinned
                        }
                    } else {
                        (route, false)
                    }
                }
            };
            args.reply_to = route
                .reply
                .map(|reply| wire::ReplyTo::Reference(api::wire_message_ref(reply)));
            (route.recipient, sender, replay)
        };
        let until = due.instant;
        let command_wait = if command_request && !forwarded {
            if replay {
                return Err(send_unconfirmed());
            }
            send_time_left(until)?;
            Some(self.command_replies.begin(
                args.request_id.as_deref().expect("checked request ID"),
                recipient.clone(),
                until,
                cancel.clone(),
            )?)
        } else {
            None
        };
        let allow_reply_hint = matches!(caller, Caller::Agent { .. }) && args.reply_to.is_none();
        if recipient.machine_id != self.machine_id {
            drop(binding);
            // The peer answers after delivery. Keep this connection's order until that answer.
            let _order = control.admission;
            let target = &recipient.machine_id;
            let route = self.ensure_machine_route(target, caller);
            let routed = tokio::select! {
                biased;
                () = cancel.requested() => {
                    return Err(if replay { send_unconfirmed() } else { send_cancelled_before_save() });
                }
                result = tokio::time::timeout_at(due.instant, route) => result,
            };
            match routed {
                Ok(Ok(())) => {}
                _ if replay => return Err(send_unconfirmed()),
                Ok(Err(error)) => return Err(error),
                Err(_) => return Err(send_before_deadline()),
            }
            if cancel.is_requested() {
                if replay {
                    return Err(send_unconfirmed());
                }
                return Err(ErrorBody::new(
                    Reason::Cancelled,
                    "the send was cancelled before it was forwarded",
                ));
            }
            drop(send_effect(control.relay.as_deref(), due.instant, &mut cancel).await?);
            let retry = args.request_id.is_some();
            let forward = |left: Duration, from_name| {
                let call = api::call::<wire::AgentSend>(wire::SendArgs {
                    to: wire::AgentTarget::Reference(api::wire_ref(&recipient)),
                    time_left_ms: forward_delivery.then_some(left.as_millis() as u64),
                    ..args.clone()
                });
                self.forward_call(
                    target,
                    caller,
                    call,
                    from_name,
                    None,
                    Some(forward_until.saturating_duration_since(Instant::now())),
                )
            };
            let delivering = async {
                let left = send_time_left(until)
                    .map_err(|error| if replay { send_unconfirmed() } else { error })?;
                let mut response = forward(left, sender.from_name.clone()).await;
                if retry
                    && response.as_ref().is_err_and(|error| {
                        error.data.unavailable.as_ref().is_some_and(|unavailable| {
                            unavailable.execution == ExecutionOutcome::OutcomeUnknown
                        })
                    })
                    && let Ok(Ok(())) = tokio::time::timeout_at(
                        due.instant,
                        self.ensure_machine_route(target, caller),
                    )
                    .await
                    && let Ok(left) = send_time_left(until)
                {
                    let retried = forward(left, sender.from_name).await;
                    if retried.is_ok()
                        || retried
                            .as_ref()
                            .is_err_and(|err| err.data.reason == Reason::Cancelled)
                    {
                        response = retried;
                    }
                }
                response.map_err(|error| {
                    if replay
                        && error.data.unavailable.as_ref().is_some_and(|unavailable| {
                            unavailable.execution == ExecutionOutcome::NotExecuted
                        })
                    {
                        send_unconfirmed()
                    } else {
                        error
                    }
                })
            };
            let mut result: wire::SendResult = tokio::select! {
                biased;
                result = delivering => decode_arguments(result?)?,
                () = cancel.requested() => return Err(send_unconfirmed()),
            };
            let candidate = result.expected_reply_to.take().filter(|_| {
                allow_reply_hint
                    && result.withdrawn
                    && result.message.delivery.reason == Some(DeliveryFailure::Timeout)
            });
            result.expected_reply_to = self
                .checked_reply_hint(caller, &recipient, candidate.map(api::message_ref))
                .map(api::wire_message_ref);
            if let Some(label) = &mut result.recipient {
                if label.reference != api::wire_ref(&recipient) {
                    return Err(ErrorBody::refused("the machine reported a different agent"));
                }
                label.address = self.agent_address(&recipient)?;
                label.kind = if label.state == wire::AgentState::Online {
                    wire::AgentKind::Guest
                } else {
                    wire::AgentKind::Managed
                };
            }
            // Over a one-way connection, the reply can arrive only while this connection stays open.
            let hold = command_wait
                .as_ref()
                .and_then(|_| self.network.hold_route(&recipient.machine_id));
            let message = MessageRef {
                machine_id: recipient.machine_id,
                message_id: result.message.message_id.clone(),
            };
            result.id = self.message_address(&message)?;
            return Ok(Box::pin(async move {
                let _hold = hold;
                finish_command_send(result, message, command_wait, until, cancel).await
            }));
        }
        let origin = SendOrigin {
            machine: caller.machine_id(),
            sender,
            admission: control.admission,
            relay: control.relay,
            binding,
        };
        let owed_reply = (forwarded && command_request)
            .then(|| args.request_id.clone())
            .flatten()
            .map(|request| (caller.machine_id().to_owned(), request));
        let delivery = self
            .send_to_agent(caller, &recipient, args, origin, due, cancel.clone())
            .await?;
        Ok(Box::pin(async move {
            let (sent, candidate, label) = delivery.await?;
            if let Some((origin, request)) = owed_reply
                && sent.message.delivery.status == DeliveryStatus::Success
                && let Some(hold) = self.network.hold_route(&origin)
            {
                self.result_waits.keep(
                    reply_key(&origin, &request),
                    hold,
                    crate::MAX_TERMINAL_SEND,
                );
            }
            let candidate = candidate.filter(|_| allow_reply_hint);
            let expected_reply_to = if forwarded {
                candidate
            } else {
                self.checked_reply_hint(caller, &recipient, candidate)
            };
            let reference = MessageRef {
                machine_id: self.machine_id.clone(),
                message_id: sent.message.message_id.clone(),
            };
            let result = wire::SendResult {
                id: self.message_address(&reference)?,
                message: self.public_message(sent.message)?,
                recipient: label.map(api::wire_label),
                repeated: sent.repeated,
                withdrawn: sent.withdrawn,
                expected_reply_to: expected_reply_to.map(api::wire_message_ref),
                reply: None,
            };
            finish_command_send(result, reference, command_wait, until, cancel).await
        }))
    }

    async fn send_command_reply(
        &self,
        caller: &Caller,
        args: &wire::SendArgs,
        address: addresses::CommandReplyAddress<'_>,
        until: Instant,
        mut cancel: Cancel,
    ) -> Result<wire::SendResult, ErrorBody> {
        let Caller::Agent { agent, .. } = caller else {
            return Err(ErrorBody::refused(
                "only the original agent can answer the command line",
            ));
        };
        let reply_to = args
            .reply_to
            .as_ref()
            .filter(|_| agent.machine_id == self.machine_id)
            .ok_or_else(|| {
                ErrorBody::invalid_argument(
                    "a command-line reply needs the original inbox message as reply_to",
                )
            })?;
        let original = self.reply_reference(reply_to)?;
        let Some(request) = self.messages.command_request(&agent.agent_id, &original)? else {
            self.original_reply(caller, Some(reply_to))?;
            return Err(ErrorBody::invalid_argument(
                "reply_to must name a command-line request that awaits a reply",
            ));
        };
        self.check_message_sender(caller)?;
        if args.wait_for == Some(wire::SendWait::Result) {
            return Err(ErrorBody::invalid_argument(
                "a command-line reply cannot ask for another reply",
            ));
        }
        let request_id = args.request_id.as_deref();
        if let Some(request_id) = request_id {
            check_request_id(request_id)?;
        }
        facade_base::model::message::check_message_text(&args.text)
            .map_err(ErrorBody::invalid_argument)?;
        let addressed_machine = address
            .machine
            .map(|selector| self.select_machine(selector).map(|row| row.machine_id))
            .transpose()?;
        if original.machine_id != self.machine_id
            || addressed_machine
                .as_ref()
                .is_some_and(|machine| machine != &original.machine_id)
            || original.message_id.strip_prefix('m') != Some(address.number)
        {
            return Err(ErrorBody::invalid_argument(
                "the command-line address and reply_to must name the same inbox message",
            ));
        }
        // Keep the stored receipt key that earlier daemons used for either spelling.
        let destination = format!("#c{}", address.number);
        if let Some(request_id) = request_id
            && let Some(Earlier::Settled(message)) = self.messages.find_request(
                &self.machine_id,
                &agent.agent_id,
                &destination,
                request_id,
                None,
            )?
        {
            return self.command_reply_result(message, true);
        }
        send_time_left(until)?;
        if cancel.is_requested() {
            return Err(ErrorBody::new(
                Reason::Cancelled,
                "the command-line reply was cancelled before handoff",
            ));
        }
        facade_base::perf_mark!("c2.reply.received", original.message_id);
        let reference = self.messages.reserve_result()?;
        let sender = sender_from(caller, self.caller_name(caller));
        let owed_reply = reply_key(&request.origin_machine, &request.request_id);
        let answer = wire::CommandReplyArgs {
            request_id: request.request_id,
            original: api::wire_message_ref(original.clone()),
            reply: wire::CommandReply {
                reference: api::wire_message_ref(reference.clone()),
                text: args.text.clone(),
            },
        };
        if request.origin_machine == self.machine_id {
            self.accept_command_reply(caller, answer)?;
        } else {
            send_time_left(until)?;
            let sending = self.routed_call::<wire::InternalCommandReply>(
                &request.origin_machine,
                caller,
                answer,
                until,
            );
            let response = tokio::select! {
                biased;
                response = sending => response,
                () = cancel.requested() => Err(send_unconfirmed()),
            };
            self.result_waits.release(&owed_reply);
            decode_arguments::<facade_base::api_v1::EmptyResult>(response?)?;
        }
        let now = facade_base::time::iso_now();
        let message = Message {
            message_id: reference.message_id.clone(),
            message_ref: Some(reference),
            reply_to_machine_id: Some(original.machine_id),
            delivery: Delivery {
                status: DeliveryStatus::Success,
                reason: None,
                text_written: TextWritten::None,
                enter_written: Some(false),
                deadline: None,
                delivered_via: Some(DeliveredVia::ReturnedToRequest),
                delivered_at: Some(now),
            },
            ..pending_message(
                sender,
                &destination,
                args.text.clone(),
                Some(original.message_id),
                None,
            )
        };
        let message = match self.messages.keep_command_reply(&message, request_id) {
            Ok(saved) => saved,
            Err(error) => {
                log(
                    "warn",
                    &format!(
                        "could not save {}'s command reply receipt: {}",
                        message.message_id, error.message
                    ),
                );
                message
            }
        };
        self.command_reply_result(message, false)
    }

    pub(crate) fn accept_command_reply(
        &self,
        caller: &Caller,
        args: wire::CommandReplyArgs,
    ) -> Result<(), ErrorBody> {
        let Caller::Agent { agent, .. } = caller else {
            return Err(ErrorBody::refused(
                "only the original agent can answer the command line",
            ));
        };
        check_request_id(&args.request_id)?;
        facade_base::model::message::check_message_text(&args.reply.text)
            .map_err(ErrorBody::invalid_argument)?;
        let original = api::message_ref(args.original);
        let address = self.message_address(&original).unwrap_or_else(|_| {
            addresses::format_message_address(&original.message_id, &original.machine_id)
        });
        self.command_replies.accept(
            &args.request_id,
            &api::agent_ref(agent.clone()),
            &address,
            Answer {
                original,
                reference: api::message_ref(args.reply.reference),
                text: args.reply.text,
            },
        )
    }

    fn command_reply_result(
        &self,
        message: Message,
        repeated: bool,
    ) -> Result<wire::SendResult, ErrorBody> {
        let reference = MessageRef {
            machine_id: self.machine_id.clone(),
            message_id: message.message_id.clone(),
        };
        let mut message = self.public_message(message)?;
        if let Some(original) = message.reply_to.as_deref() {
            let machine = self.machine_address_part(
                message
                    .reply_to_machine_id
                    .as_deref()
                    .unwrap_or(&self.machine_id),
            )?;
            message.to = addresses::format_command_reply_address(original, &machine);
        }
        Ok(wire::SendResult {
            id: self.message_address(&reference)?,
            message,
            recipient: None,
            repeated,
            withdrawn: false,
            expected_reply_to: None,
            reply: None,
        })
    }

    pub(crate) fn message_address(&self, message: &MessageRef) -> Result<String, ErrorBody> {
        let machine = self.machine_address_part(&message.machine_id)?;
        Ok(addresses::format_message_address(
            &message.message_id,
            &machine,
        ))
    }

    fn check_message_sender(&self, caller: &Caller) -> Result<(), ErrorBody> {
        if let Caller::Agent { agent, .. } = caller {
            let from = self.get_agent(&agent.agent_id).ok_or_else(|| {
                ErrorBody::new(Reason::CallerUnavailable, "the sender is no longer listed")
            })?;
            if !from.is_guest() && from.rule().is_none() {
                return Err(ErrorBody::new(
                    Reason::Unsupported,
                    "a custom program cannot send messages",
                ));
            }
        }
        Ok(())
    }

    fn original_reply(
        &self,
        caller: &Caller,
        reply: Option<&wire::ReplyTo>,
    ) -> Result<Option<(MessageRef, AgentRef)>, ErrorBody> {
        let Some(reply) = reply else {
            return Ok(None);
        };
        let Caller::Agent { agent, .. } = caller else {
            return Err(ErrorBody::invalid_argument(
                "the command line has no inbox; omit reply_to to send a new message",
            ));
        };
        let reference = self.reply_reference(reply)?;
        let original = self
            .messages
            .reply_in_inbox(&agent.agent_id, &reference, None)?
            .ok_or_else(|| missing_reply_inbox(reply))?;
        match original.from.as_str() {
            "human" | "command_line" => Err(ErrorBody::invalid_argument(
                "the original message came from the command line, which has no reply address; omit reply_to to send a new message",
            )),
            FACADE => Err(ErrorBody::invalid_argument(
                "the original message is a Facade notice, which takes no reply; omit reply_to to send a new message",
            )),
            _ => Ok(Some((
                reference.clone(),
                AgentRef {
                    machine_id: original.from_machine_id.unwrap_or(reference.machine_id),
                    agent_id: original.from,
                },
            ))),
        }
    }

    fn reply_reference(&self, reply: &wire::ReplyTo) -> Result<MessageRef, ErrorBody> {
        let (input, exact_machine) = match reply {
            wire::ReplyTo::Address(address) => (address.as_str(), None),
            wire::ReplyTo::Reference(reference) => (
                reference.message_id.as_str(),
                Some(reference.machine_id.as_str()),
            ),
        };
        let parsed = addresses::parse_message_address(input)
            .map_err(|error| ErrorBody::invalid_argument(error.to_string()))?;
        let machine_id = if let Some(machine) = exact_machine {
            if parsed.machine.is_some() || !crate::network::is_uuid_v4(machine) {
                return Err(ErrorBody::invalid_argument(
                    "reply_to requires a full machine ID",
                ));
            }
            machine.to_owned()
        } else {
            parsed
                .machine
                .map(|selector| self.select_machine(selector).map(|row| row.machine_id))
                .transpose()?
                .unwrap_or_else(|| self.machine_id.clone())
        };
        Ok(MessageRef {
            machine_id,
            message_id: parsed.message_id.into(),
        })
    }

    fn checked_reply_hint(
        &self,
        caller: &Caller,
        recipient: &AgentRef,
        candidate: Option<MessageRef>,
    ) -> Option<MessageRef> {
        let candidate = candidate.filter(|reference| reference.machine_id == self.machine_id)?;
        let reply = wire::ReplyTo::Address(candidate.message_id.clone());
        let (reference, original_sender) = self.original_reply(caller, Some(&reply)).ok()??;
        (reference == candidate && &original_sender == recipient).then_some(candidate)
    }

    async fn send_to_agent<'a>(
        self: &'a Arc<Self>,
        caller: &Caller,
        recipient: &AgentRef,
        args: wire::SendArgs,
        origin: SendOrigin<'_>,
        due: Due,
        mut cancel: Cancel,
    ) -> Result<DeliveryFuture<'a>, SendFailure> {
        let SendOrigin {
            sender,
            machine,
            admission,
            relay,
            binding,
        } = origin;
        let inbox = sender.from.clone();
        let wait_for = args.wait_for;
        let wait_inbox = wait_for == Some(wire::SendWait::Inbox);
        let notify_failure = wait_inbox && matches!(caller, Caller::Agent { .. });
        let call_until = due.instant;
        if let Some(request_id) = args.request_id.as_deref() {
            check_request_id(request_id)?;
            let earlier = {
                let _store = if binding.is_none() {
                    self.send_store_turn(relay.as_deref()).await
                } else {
                    None
                };
                self.messages.find_request(
                    machine,
                    &inbox,
                    &recipient.agent_id,
                    request_id,
                    None,
                )?
            };
            if let Some(earlier) = earlier {
                drop(admission);
                if let Some(binding) = binding {
                    // A receipt from before route retention can still name this exact recipient.
                    crate::blocking_in_place(|| {
                        self.store.message_table().keep_send_target(
                            &inbox,
                            request_id,
                            &binding.route.target,
                            &binding.route.route,
                            send_route_cutoff,
                        )
                    })
                    .map_err(ErrorBody::internal)?;
                }
                let label = self
                    .get_agent(&recipient.agent_id)
                    .filter(|agent| Reach::from(caller).reaches(&agent.info()))
                    .map(|agent| self.agent_label(&agent))
                    .transpose()?;
                let request_id = request_id.to_owned();
                return Ok(Box::pin(async move {
                    let (sent, reply) = self
                        .repeat_send(earlier, &request_id, wait_for, call_until, cancel)
                        .await?;
                    Ok((sent, reply, label))
                }));
            }
        }
        let to = self.local_target(
            caller,
            recipient,
            OperationTarget::Send {
                allow_unsupported_receipt: args.allow_unsupported_receipt,
            },
        )?;
        facade_base::model::message::check_message_text(&args.text)
            .map_err(ErrorBody::invalid_argument)?;
        let reply = match args.reply_to {
            Some(wire::ReplyTo::Reference(reference)) if reference.machine_id == machine => {
                Some(api::message_ref(reference))
            }
            None => None,
            _ => {
                return Err(ErrorBody::invalid_argument(
                    "a forwarded reply needs the checked message reference",
                )
                .into());
            }
        };
        if to.exit().borrow().is_some() {
            let error = ErrorBody::new(
                Reason::Ended,
                format!(
                    "{} ended; it takes no messages",
                    self.agent_address(recipient)?
                ),
            );
            return Err(self.with_agent_error(&to, error).into());
        }
        if !args.allow_unsupported_receipt && !to.is_guest() && to.rule().is_none() {
            let error = ErrorBody::new(
                Reason::Unsupported,
                format!(
                    "{} is a custom program and cannot receive messages",
                    to.info().name
                ),
            );
            return Err(self.with_agent_error(&to, error).into());
        }
        let turn = match (binding.is_none(), relay.as_deref()) {
            (true, Some(relay)) => Some(
                self.send_save_turn(Some(relay), due.instant, &mut cancel)
                    .await?,
            ),
            _ => None,
        };
        if args.wait_for.is_some() {
            send_time_left(due.instant)?;
            if cancel.is_requested() {
                return Err(send_cancelled_before_save().into());
            }
        }
        let background = if wait_inbox || admission.is_some() {
            let work = self.lifecycle.begin(Work::Send).ok_or_else(|| {
                ErrorBody::new(
                    Reason::Unavailable,
                    "Facade is exiting before the send was saved",
                )
            })?;
            Some(work)
        } else {
            None
        };
        let due = if wait_inbox { Due::now() } else { due };
        let message = Message {
            from_machine_id: (machine != self.machine_id).then(|| machine.to_string()),
            reply_to_machine_id: reply.as_ref().map(|reference| reference.machine_id.clone()),
            command_line_reply: args.wait_for == Some(wire::SendWait::Result)
                && matches!(caller, Caller::Terminal { .. }),
            from_window: None,
            ..pending_message(
                sender,
                to.id(),
                args.text,
                reply.map(|reference| reference.message_id),
                Some(due.at.clone()),
            )
        };
        let saving = facade_base::perf_now!();
        let saved = self.messages.post_with_route(
            message,
            args.request_id.as_deref(),
            None,
            notify_failure,
            binding.as_ref().map(|binding| &binding.route),
        )?;
        drop((binding, turn));
        let (message, mut settled) = match saved {
            Posted::New(message, settled) => {
                facade_base::perf_mark_at!(saving, "c1.commit.inbox.start", message.message_id);
                facade_base::perf_mark!("c1.commit.inbox.end", message.message_id);
                if let Some(original) = &message.reply_to {
                    facade_base::perf_mark!("c2.reply.saved", original, messages::number(&message));
                }
                (message, settled)
            }
            // A call with the same ID kept its message first: this one joins it.
            Posted::Earlier(earlier) => {
                drop(admission);
                let request_id = args.request_id.unwrap_or_default();
                return Ok(Box::pin(async move {
                    let (sent, reply) = self
                        .repeat_send(earlier, &request_id, wait_for, call_until, cancel)
                        .await?;
                    Ok((sent, reply, Some(self.agent_label(&to)?)))
                }));
            }
        };
        log(
            "info",
            &format!(
                "#{inbox} sent {} to #{}{}",
                message.message_id,
                to.id(),
                request_words(args.request_id.as_deref())
            ),
        );
        let handoff = if to.is_guest() {
            drop(admission);
            None
        } else {
            admission.map(|turn| turn.saved(to.id()))
        };
        let background = background.map(|work| {
            let daemon = self.clone();
            let agent = to.clone();
            let deliver = message.clone();
            let mut settled = settled.clone();
            let deadline = due.instant;
            tokio::spawn(async move {
                let _work = work;
                let hand = async {
                    let _turn = match handoff {
                        Some(turn) => {
                            let Some(turn) = turn.until(deadline).await else {
                                return false;
                            };
                            Some(turn)
                        }
                        None => None,
                    };
                    daemon.hand_to_typist(&agent, &deliver, deadline).await
                };
                let handed = agent.is_guest()
                    || tokio::select! {
                        handed = hand => handed,
                        _ = settled.wait_for(Option::is_some) => false,
                    };
                if handed || settled.borrow().is_none() {
                    daemon
                        .messages
                        .settle_by_deadline(messages::number(&deliver), &mut settled, deadline)
                        .await;
                }
                if notify_failure {
                    daemon.report_send_failure(&deliver, settled.borrow().clone());
                }
            })
        });
        if wait_inbox {
            let receipt = (
                SendOutcome {
                    message,
                    repeated: false,
                    withdrawn: false,
                    window_delivery: None,
                },
                None,
                Some(self.agent_label(&to)?),
            );
            return Ok(Box::pin(async move { Ok(receipt) }));
        }
        Ok(Box::pin(async move {
            let number = messages::number(&message);
            {
                let delivered = async {
                    if let Some(task) = background {
                        let _ = task.await;
                    } else {
                        self.deliver_message(&to, &message, &mut settled, due.instant)
                            .await;
                    }
                };
                tokio::pin!(delivered);
                tokio::select! {
                    () = &mut delivered => {}
                    // A cancel withdraws the message while its paste has not begun; once it began, the
                    // delivery goes on.
                    () = cancel.requested() => {
                        if self.messages.withdraw(number) {
                            log(
                                "info",
                                &format!(
                                    "{}, #{inbox}'s to #{}, was withdrawn by its send's cancel before \
                                     its paste began",
                                    message.message_id,
                                    to.id()
                                ),
                            );
                        } else {
                            delivered.await;
                        }
                    }
                }
            }
            gate_for_test("before-send-answer");
            let answer = settled.borrow().clone();
            let (message, withdrawn, expected_reply_to) =
                settled_answer(answer, to.id(), &message.message_id).map_err(|error| {
                    self.with_agent_error(&to, self.admitted_send_error(error, &message, wait_for))
                })?;
            Ok((
                SendOutcome {
                    message,
                    repeated: false,
                    withdrawn,
                    window_delivery: None,
                },
                expected_reply_to,
                Some(self.agent_label(&to)?),
            ))
        }))
    }

    /// Reports the settlement of an Inbox send marked at admission for its verified sender.
    pub(crate) fn report_send_failure(self: &Arc<Self>, sent: &Message, settled: Option<Settled>) {
        let (delivery, withdrawn) = match settled {
            Some(Settled::Kept(message)) => (message.delivery, false),
            Some(Settled::Withdrawn(message) | Settled::WithdrawnWhileWaiting { message, .. }) => {
                (message.delivery, true)
            }
            Some(Settled::Cancelled) => return,
            // The inbox was removed after admission, so the submission is unconfirmed.
            None => (
                Delivery {
                    status: DeliveryStatus::Failure,
                    reason: Some(DeliveryFailure::Ended),
                    text_written: TextWritten::Unknown,
                    enter_written: None,
                    deadline: None,
                    delivered_via: None,
                    delivered_at: None,
                },
                false,
            ),
        };
        if delivery.status != DeliveryStatus::Failure {
            return;
        }
        let sender = AgentRef {
            machine_id: sent
                .from_machine_id
                .clone()
                .unwrap_or_else(|| self.machine_id.clone()),
            agent_id: sent.from.clone(),
        };
        self.route_notice(
            sender,
            wire::Notice::SendFailed {
                target: wire::AgentRef {
                    machine_id: self.machine_id.clone(),
                    agent_id: sent.to.clone(),
                },
                message: wire::MessageRef {
                    machine_id: self.machine_id.clone(),
                    message_id: sent.message_id.clone(),
                },
                delivery,
                withdrawn,
            },
        );
    }

    async fn deliver_message(
        &self,
        agent: &AgentHandle,
        message: &Message,
        settled: &mut watch::Receiver<Option<Settled>>,
        deadline: Instant,
    ) {
        if agent.is_guest() || self.hand_to_typist(agent, message, deadline).await {
            self.messages
                .settle_by_deadline(messages::number(message), settled, deadline)
                .await;
        }
    }

    /// Answers a send that repeats an earlier one by its request ID with the message that one
    /// kept, joining its delivery while it lasts. A cancel of the repeat withdraws the message
    /// while its paste has not begun, as one of the first call would.
    async fn repeat_send(
        &self,
        earlier: Earlier,
        request_id: &str,
        wait_for: Option<wire::SendWait>,
        until: Instant,
        mut cancel: Cancel,
    ) -> Result<(SendOutcome, Option<MessageRef>), SendFailure> {
        let (message, settled) = match earlier {
            Earlier::HumanReady(result) => {
                log_repeat(&result.message, request_id);
                return messages::human_result(result).map(|sent| (sent, None));
            }
            Earlier::Withdrawn(message) => {
                if message.delivery.reason.is_none() {
                    return settled_answer(
                        Some(Settled::Cancelled),
                        &message.to,
                        &message.message_id,
                    )
                    .map(|(message, withdrawn, expected_reply_to)| {
                        (
                            SendOutcome {
                                message,
                                repeated: true,
                                withdrawn,
                                window_delivery: None,
                            },
                            expected_reply_to,
                        )
                    })
                    .map_err(|error| self.admitted_send_error(error, &message, wait_for))
                    .map_err(Into::into);
                }
                log_repeat(&message, request_id);
                return Ok((
                    SendOutcome {
                        message,
                        repeated: true,
                        withdrawn: true,
                        window_delivery: None,
                    },
                    None,
                ));
            }
            Earlier::Settled(message) => (message, None),
            Earlier::Delivering(message, settled) => (message, Some(settled)),
        };
        log_repeat(&message, request_id);
        let (message, withdrawn, expected_reply_to) = match settled {
            // A guest's message waits with no deadline for its next turn.
            Some(mut settled)
                if cancel.is_requested()
                    || (wait_for != Some(wire::SendWait::Inbox)
                        && message.delivery.deadline.is_some()) =>
            {
                let number = messages::number(&message);
                let delivery = async {
                    let settling = async {
                        let _ = settled.wait_for(Option::is_some).await;
                    };
                    tokio::pin!(settling);
                    tokio::select! {
                        () = &mut settling => {}
                        () = cancel.requested() => {
                            if self.messages.withdraw(number) {
                                log(
                                    "info",
                                    &format!(
                                        "{}, #{}'s to #{}, was withdrawn by its send's cancel \
                                         before its paste began",
                                        message.message_id, message.from, message.to
                                    ),
                                );
                            } else {
                                settling.await;
                            }
                        }
                    }
                };
                if let Some(wait) = wait_for {
                    // Only delivery and result waits reserve time for settlement.
                    let until = match wait {
                        wire::SendWait::Inbox => until,
                        wire::SendWait::Delivery | wire::SendWait::Result => {
                            until + messages::RESPONSE_GRACE * 2
                        }
                    };
                    tokio::time::timeout_at(until, delivery)
                        .await
                        .map_err(|_| {
                            self.admitted_send_error(
                                ErrorBody::new(
                                    Reason::Unavailable,
                                    "the send deadline expired while checking delivery",
                                ),
                                &message,
                                wait_for,
                            )
                        })?;
                } else {
                    delivery.await;
                }
                let answer = settled.borrow().clone();
                settled_answer(answer, &message.to, &message.message_id)
                    .map_err(|error| self.admitted_send_error(error, &message, wait_for))?
            }
            _ => (message, false, None),
        };
        Ok((
            SendOutcome {
                message,
                repeated: true,
                withdrawn,
                window_delivery: None,
            },
            expected_reply_to,
        ))
    }

    /// Retains the number this daemon assigned, even if settlement no longer has the message.
    fn admitted_send_error(
        &self,
        mut error: ErrorBody,
        message: &Message,
        wait_for: Option<wire::SendWait>,
    ) -> ErrorBody {
        if wait_for.is_some() {
            error.data.message_ref = Some(MessageRef {
                machine_id: self.machine_id.clone(),
                message_id: message.message_id.clone(),
            });
        }
        error
    }

    /// Delivers `agent`'s start prompt once its start settled (`started`): its CLI's tools
    /// connected or will not. It goes before every message held for it until it starts or settles.
    /// A run that ends first fails it as ended. Nobody waits on it; its result, where it owes one,
    /// and the log say how it went. A prompt not delivered in time fails: withdrawn where nothing
    /// of it was typed, kept as failed otherwise.
    pub(crate) async fn send_start_prompt(
        self: Arc<Self>,
        agent: AgentHandle,
        prompt: Message,
        text: String,
        mut settled: watch::Receiver<Option<Settled>>,
        started: oneshot::Receiver<()>,
    ) {
        let (id, number) = (agent.id().to_string(), messages::number(&prompt));
        let mut exit = agent.exit();
        let started = tokio::select! {
            biased;
            _ = settled.wait_for(Option::is_some) => false,
            _ = exit.wait_for(Option::is_some) => false,
            started = started => started.is_ok(),
        };
        let already_settled = settled.borrow().is_some();
        if started {
            gate_for_test("before-prompt-delivery");
            let due = Due::now();
            let typing = self
                .messages
                .begin_prompt(number, &due.at, prompt.from_name)
                .map(|begun| {
                    MessageTyping::start_prompt(text, number, due.instant, submission_of(&begun))
                });
            let prompt_command = AgentCommand::StartPrompt {
                run: agent::FIRST_RUN,
                prompt: typing,
            };
            if agent.send(prompt_command).await {
                self.messages
                    .settle_by_deadline(number, &mut settled, due.instant)
                    .await;
            } else {
                self.messages
                    .settle(&[number], Outcome::untyped(DeliveryFailure::Ended));
            }
        } else if already_settled {
            // The prompt cannot take its reserved room after settlement.
            agent
                .send(AgentCommand::StartPrompt {
                    run: agent::FIRST_RUN,
                    prompt: None,
                })
                .await;
        } else {
            self.messages
                .settle(&[number], Outcome::untyped(DeliveryFailure::Ended));
        }
        let delivery = match &*settled.borrow() {
            Some(Settled::Kept(message)) => Some((message.delivery.clone(), false)),
            Some(Settled::Withdrawn(message) | Settled::WithdrawnWhileWaiting { message, .. }) => {
                Some((message.delivery.clone(), true))
            }
            Some(Settled::Cancelled) | None => None,
        };
        let prompt_id = prompt.message_id;
        match delivery {
            Some((delivery, _)) if delivery.status == DeliveryStatus::Success => log(
                "info",
                &format!("#{id}'s start prompt, {prompt_id}, was delivered"),
            ),
            Some((delivery, withdrawn)) => log(
                "warn",
                &format!(
                    "#{id}'s start prompt, {prompt_id}, was not delivered{}: {}",
                    if withdrawn { " and was withdrawn" } else { "" },
                    delivery.failure_words(&format!("#{id}"))
                ),
            ),
            None => log(
                "info",
                &format!("#{id} was removed with its start prompt, {prompt_id}"),
            ),
        }
    }

    /// Selects the current member subscriptions before keeping one message under one number.
    pub(crate) async fn accept_start_result(
        self: &Arc<Self>,
        caller: &Caller,
        forwarded: wire::InternalDeliverStartResultArgs,
        remaining: Option<Duration>,
    ) -> Result<(), ErrorBody> {
        let mut args = facade_base::model::message::AgentDeliverStartResultArgs {
            recipient: api::agent_ref(forwarded.recipient),
            message: crate::service::stored_message(forwarded.message),
        };
        if !matches!(caller, Caller::Terminal { .. })
            || args.recipient.machine_id != self.machine_id
            || args.message.from != facade_base::model::message::FACADE
            || args
                .message
                .result
                .as_ref()
                .is_none_or(|result| result.agent.machine_id != caller.machine_id())
        {
            return Err(ErrorBody::refused(
                "the start result does not belong to the forwarding machine and local recipient",
            ));
        }
        self.result_waits
            .release(&start_key(&self.machine_id, &args.message.message_id));
        args.message.from_machine_id = Some(caller.machine_id().to_string());
        let due = Due::within(remaining.map(|time| time.as_millis().min(u64::MAX as u128) as u64));
        args.message.delivery.deadline = Some(due.at);
        let Some(posted) = self
            .messages
            .accept_reserved_result(&args.recipient, &args.message)?
        else {
            return Err(ErrorBody::new(
                Reason::NotFound,
                "the original creator or its reserved result is gone",
            ));
        };
        let to = &args.recipient.agent_id;
        let id = &args.message.message_id;
        let delivered = match posted {
            Posted::New(message, settled) => {
                let outcome = self
                    .deliver_local_result(message, due.instant, settled)
                    .await;
                settled_answer(outcome, to, id)?.0
            }
            Posted::Earlier(Earlier::Delivering(_, mut settled)) => {
                let outcome = settled
                    .wait_for(Option::is_some)
                    .await
                    .ok()
                    .and_then(|outcome| outcome.clone());
                settled_answer(outcome, to, id)?.0
            }
            Posted::Earlier(Earlier::Settled(message) | Earlier::Withdrawn(message)) => message,
            Posted::Earlier(Earlier::HumanReady(_)) => {
                return Err(ErrorBody::internal(
                    "a start result was addressed to the person",
                ));
            }
        };
        if delivered.delivery.status != DeliveryStatus::Success {
            return Err(ErrorBody::new(
                Reason::Unavailable,
                delivered.delivery.failure_words(to),
            ));
        }
        Ok(())
    }

    async fn deliver_local_result(
        &self,
        message: Message,
        deadline: tokio::time::Instant,
        mut settled: watch::Receiver<Option<Settled>>,
    ) -> Option<Settled> {
        gate_for_test(if message.result.is_some() {
            "before-result-delivery"
        } else {
            "before-end-notice-delivery"
        });
        let to = self.get_agent(&message.to)?;
        if to.is_guest() || self.hand_to_typist(&to, &message, deadline).await {
            self.messages
                .settle_by_deadline(messages::number(&message), &mut settled, deadline)
                .await;
        }
        settled.borrow().clone()
    }

    /// Hands a pending message to `to`'s typist, which settles it. False where the typist could
    /// not take it: it then fails as `timeout` by `deadline`, or as `ended`.
    pub(crate) async fn hand_to_typist(
        &self,
        to: &AgentHandle,
        message: &Message,
        deadline: tokio::time::Instant,
    ) -> bool {
        let number = messages::number(message);
        facade_base::perf_mark!("c1.daemon.handed", message.message_id);
        let typing = MessageTyping::new(
            self.message_text(message),
            number,
            deadline,
            submission_of(message),
        );
        self.hand_message_typing(to, number, typing, deadline).await
    }

    pub(crate) async fn hand_message_typing(
        &self,
        to: &AgentHandle,
        number: u64,
        typing: MessageTyping,
        deadline: Instant,
    ) -> bool {
        let handed = tokio::time::timeout_at(
            deadline,
            self.hand_input(to, Input::Message(typing), InputWait::Always),
        )
        .await;
        let failure = match handed {
            Ok(Ok(())) => return true,
            Err(_late) => DeliveryFailure::Timeout,
            Ok(Err(_ended)) => DeliveryFailure::Ended,
        };
        self.messages.settle(&[number], Outcome::untyped(failure));
        false
    }
}

/// Delivers each result messages wrote, as a message is: to its recipient's typist by its
/// deadline. A guest's waits for its next turn to take it.
pub(crate) async fn deliver_results(
    daemon: Arc<Daemon>,
    mut results: mpsc::UnboundedReceiver<PostedResult>,
) {
    while let Some(result) = results.recv().await {
        let daemon = daemon.clone();
        tokio::spawn(async move {
            match result {
                PostedResult::Local {
                    message,
                    deadline,
                    settled,
                } => {
                    daemon
                        .deliver_local_result(message, deadline, settled)
                        .await;
                }
                PostedResult::Remote { args, deadline } => {
                    let target = args.recipient.machine_id.clone();
                    let owed =
                        args.message.message_ref.as_ref().map(|reference| {
                            start_key(&reference.machine_id, &reference.message_id)
                        });
                    let caller = Caller::Terminal {
                        machine_id: daemon.machine_id.clone(),
                    };
                    let message = match daemon.public_message(args.message) {
                        Ok(message) => message,
                        Err(error) => {
                            log("warn", &error.message);
                            if let Some(owed) = owed {
                                daemon.result_waits.release(&owed);
                            }
                            return;
                        }
                    };
                    if let Err(error) = daemon
                        .routed_call::<wire::InternalDeliverStartResult>(
                            &target,
                            &caller,
                            wire::InternalDeliverStartResultArgs {
                                recipient: api::wire_ref(&args.recipient),
                                message,
                            },
                            deadline,
                        )
                        .await
                    {
                        log(
                            "warn",
                            &format!("could not deliver the start result: {}", error.message),
                        );
                    }
                    if let Some(owed) = owed {
                        daemon.result_waits.release(&owed);
                    }
                }
            }
        });
    }
}

fn send_time_left(deadline: tokio::time::Instant) -> Result<Duration, ErrorBody> {
    let left = deadline.saturating_duration_since(tokio::time::Instant::now());
    if left.is_zero() {
        Err(send_before_deadline())
    } else {
        Ok(left)
    }
}

async fn finish_command_send(
    mut result: wire::SendResult,
    original: MessageRef,
    wait: Option<CommandWait<'_>>,
    until: Instant,
    mut cancel: Cancel,
) -> Result<wire::SendResult, ErrorBody> {
    let Some(mut wait) = wait.filter(|_| result.message.delivery.status == DeliveryStatus::Success)
    else {
        return Ok(result);
    };
    let failed = |reason, message: String| {
        let mut error = ErrorBody::new(reason, message);
        error.data.message_ref = Some(original.clone());
        error.data.message_address = Some(result.id.clone());
        error.data.delivered_via = result.message.delivery.delivered_via;
        error
    };
    let answer = tokio::select! {
        biased;
        reply = &mut wait.reply => reply.map_err(|_| {
            failed(Reason::Unavailable, format!("Could not check for a reply to {}. The message was delivered.", result.id))
        })?,
        () = cancel.requested() => {
            return Err(failed(Reason::Cancelled, format!("Stopped waiting for a reply to {}. The message was delivered.", result.id)));
        }
        () = tokio::time::sleep_until(until) => {
            return Err(failed(Reason::ReplyTimeout, format!("No reply to {} before the deadline. The message was delivered.", result.id)));
        }
    };
    facade_base::perf_mark!("c2.daemon.reply", original.message_id);
    if answer.original != original {
        return Err(failed(
            Reason::Unavailable,
            format!(
                "Could not check for a reply to {}. The message was delivered.",
                result.id
            ),
        ));
    }
    result.reply = Some(wire::CommandReply {
        reference: api::wire_message_ref(answer.reference),
        text: answer.text,
    });
    Ok(result)
}

fn send_unconfirmed() -> ErrorBody {
    let mut error = ErrorBody::new(
        Reason::Unavailable,
        "whether the message was delivered is not known; send it again only if you establish \
         that it did not arrive",
    );
    error.data.unavailable = Some(facade_base::model::machine::Unavailable {
        execution: ExecutionOutcome::OutcomeUnknown,
        machine: None,
        window: None,
        matches: Vec::new(),
        unanswered: Vec::new(),
    });
    error
}

pub(crate) const SEND_BEFORE_DEADLINE: &str =
    "the delivery time expired before the message was sent";

fn send_before_deadline() -> ErrorBody {
    ErrorBody::new(Reason::Unavailable, SEND_BEFORE_DEADLINE)
}

#[cfg(test)]
mod tests {
    use super::{Duration, messages::RESPONSE_GRACE, terminal_send_window, wire::SendWait};
    use facade_base::model::message::{MAX_MESSAGE_CHARS, MAX_MESSAGE_LINES};

    #[test]
    fn a_terminal_delivery_or_reply_wait_keeps_time_to_settle_and_send_its_receipt() {
        let remaining = Duration::from_secs(1);
        for wait in [SendWait::Delivery, SendWait::Result] {
            let window = terminal_send_window(remaining, wait);
            assert!(window > Duration::ZERO);
            assert_eq!(window + RESPONSE_GRACE * 3, remaining);
            assert_eq!(terminal_send_window(RESPONSE_GRACE, wait), Duration::ZERO);
        }
        assert_eq!(
            terminal_send_window(remaining, SendWait::Inbox),
            remaining - RESPONSE_GRACE
        );
    }

    #[test]
    fn accepts_a_message_at_both_public_limits() {
        let mut lines = vec!["\u{1D54F}".repeat(13); MAX_MESSAGE_LINES];
        let length = |lines: &[String]| {
            lines.iter().map(|line| line.chars().count()).sum::<usize>() + lines.len() - 1
        };
        let rest = MAX_MESSAGE_CHARS - length(&lines);
        lines[0].push_str(&"\u{1D54F}".repeat(rest));
        let text = lines.join("\n");
        assert_eq!(
            (
                text.chars().count(),
                facade_base::model::message::check_message_text(&text)
            ),
            (MAX_MESSAGE_CHARS, Ok(()))
        );
    }
}
