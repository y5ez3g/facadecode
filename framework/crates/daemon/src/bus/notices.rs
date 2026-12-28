//! What Facade Framework itself tells an agent or a Guest: that an agent it started waits, is in
//! Error or ended, that one of its sends failed, and the result of a start it asked for. Each goes
//! into the recipient's inbox. The machine that holds the inbox takes it only from the machine that
//! it is about.

use std::sync::{Arc, Weak};
use std::time::Duration;

use facade_base::address as addresses;
use facade_base::api_v1::Operation;
use facade_base::api_v1::daemon::{self as wire, Caller};
use facade_base::model::agent::{
    ANSWER_WAIT, AgentRef, ManagedAgent, WaitKind, error_words, exit_words,
};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::machine::MachineIdentity;
use facade_base::model::message::{
    Delivery, DeliveryFailure, DeliveryStatus, FACADE, Message, MessageRef, Sender, StartOutcome,
    TextWritten, send_failure_text, start_result_text_at,
};
use facade_base::model::terminal::display_name;
use facade_base::process::ProcessState;
use facade_base::test_points::gate_for_test;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::Daemon;
use crate::bus::delivery::{pending_message, settled_answer};
use crate::bus::messages::{
    Due, Earlier, Posted, PostedResult, PromptNotice, PromptWatch, Settled,
};
use crate::bus::result_waits::start_key;
use crate::network::machine_address_part;
use crate::records::{AgentHandle, Work, api, log};
use facade_kernel::runtime::{EndCause, Incident, RunEnd, Trouble};

/// How long a continuously blocked or errored run waits before its creator is told.
const WAIT_REPORT_DELAY: Duration = Duration::from_secs(30);

#[derive(Deserialize, Serialize)]
pub(crate) struct WaitNotice {
    pub(crate) recipient: AgentRef,
    pub(crate) waiting: AgentRef,
    pub(crate) name: String,
    pub(crate) kind: WaitKind,
}

impl Daemon {
    /// Tells the creator of a started agent about trouble that lasts, once per incident and for as
    /// long as the agent is kept (START-43, MSG-24). `prompt` is the agent's start prompt where it
    /// owes the creator a result: its failure can tell the same.
    pub(crate) fn watch_creator(
        self: &Arc<Self>,
        agent: &AgentHandle,
        prompt: Option<PromptWatch>,
    ) {
        let info = agent.info();
        if info.creator.is_none() || info.guest {
            return;
        }
        let (daemon, id) = (Arc::downgrade(self), info.agent_id);
        tokio::spawn(watch_incidents(daemon, id, agent.incidents(), prompt));
    }

    /// Tells the creator of agent `id` about incident `number`, unless the failure of its start
    /// prompt does or another incident came. Returns how the prompt's delivery ends where that
    /// says who tells it.
    fn report_incident(
        self: &Arc<Self>,
        id: &str,
        number: u64,
        trouble: Trouble,
        prompt: Option<&PromptWatch>,
    ) -> Option<watch::Receiver<Option<Settled>>> {
        let (info, _) = self
            .records
            .agent(id)
            .map(|agent| agent.prompt_result_facts())
            .filter(|(_, now)| *now == number)?;
        let fails_prompt = match trouble {
            // Nothing says what it waits for. That is told only while the start prompt is still to
            // be typed, and leaves it queued: someone can read the screen and answer, and the
            // prompt is typed then.
            Trouble::Waiting(kind) if kind.waiting_for().is_none() => {
                if !prompt.is_some_and(|prompt| self.messages.prompt_still_to_type(prompt)) {
                    return None;
                }
                None
            }
            Trouble::Waiting(_) => Some(DeliveryFailure::InputInteraction),
            Trouble::Error => Some(DeliveryFailure::Timeout),
        };
        if let Some((prompt, reason)) = prompt.zip(fails_prompt) {
            match self.messages.prompt_notice(prompt, &info, number, reason) {
                PromptNotice::Owned => return None,
                PromptNotice::InFlight(settled) => return Some(settled),
                PromptNotice::Report => {}
            }
        }
        self.tell_creator(info, trouble);
        None
    }

    fn tell_creator(self: &Arc<Self>, info: ManagedAgent, trouble: Trouble) {
        let Some(recipient) = info.creator_ref() else {
            return;
        };
        let agent = api::wire_ref(&info.reference());
        let notice = match trouble {
            Trouble::Waiting(kind) => {
                self.route_wait_notice(WaitNotice {
                    recipient,
                    waiting: info.reference(),
                    name: info.name,
                    kind,
                });
                return;
            }
            Trouble::Error => wire::Notice::AgentError {
                agent,
                name: info.name,
                state_detail: info.state_detail,
                tools_reason: info.tools_reason,
            },
        };
        self.route_notice(recipient, notice);
    }

    /// What `handle`'s creator is told as its run ended by `end`: nothing where the creator itself
    /// stopped it.
    pub(crate) fn creator_end_notice(
        &self,
        handle: &AgentHandle,
        end: &RunEnd,
    ) -> Option<(AgentRef, wire::Notice)> {
        let info = handle.info();
        let creator = info.creator_ref()?;
        let stopped_by_creator = match &end.cause {
            EndCause::StoppedByCreator => true,
            EndCause::Stopped(Some(stopper)) => stopper.agent_ref().as_ref() == Some(&creator),
            EndCause::Stopped(None) | EndCause::Exited => false,
        };
        if stopped_by_creator {
            return None;
        }
        let agent = api::wire_ref(&info.reference());
        let resumable = info.session.is_some()
            && crate::records::cli_if_valid(handle.rule())
                .is_some_and(facade_kernel::interface::catalog::Cli::resumes);
        let notice = wire::Notice::AgentEnded {
            agent,
            name: info.name,
            // The status has no exit where the agent's actor stopped by itself.
            exit: end.exit.clone(),
            how: info.state_detail.and_then(|detail| detail.how),
            resumable,
        };
        Some((creator, notice))
    }

    pub(crate) fn local_notice(
        &self,
        recipient: &AgentRef,
        notice: &wire::Notice,
        due: &Due,
    ) -> Result<Message, ErrorBody> {
        let text = self.notice_text(notice)?;
        Ok(self.notice_message(recipient, self.records.machine_id(), text, due))
    }

    fn route_wait_notice(self: &Arc<Self>, notice: WaitNotice) {
        let Some(work) = self.records.lifecycle().begin(Work::Send) else {
            return;
        };
        let due = Due::now();
        let daemon = self.clone();
        tokio::spawn(async move {
            let _work = work;
            let target = notice.recipient.machine_id.clone();
            let caller = Caller::Terminal {
                machine_id: daemon.records.machine_id().to_owned(),
            };
            let left = due.instant.saturating_duration_since(Instant::now());
            let result = if target == daemon.records.machine_id() {
                daemon
                    .deliver_wait_notice(&caller, notice, Some(left))
                    .await
            } else {
                daemon
                    .routed_call::<wire::InternalDeliverWaitNotice>(
                        &target,
                        &caller,
                        wire::InternalDeliverWaitNoticeArgs {
                            recipient: api::wire_ref(&notice.recipient),
                            waiting: api::wire_ref(&notice.waiting),
                            name: notice.name,
                            kind: notice.kind,
                        },
                        due.instant,
                    )
                    .await
                    .map(|_| ())
            };
            log_notice_error(result);
        });
    }

    /// Makes a background call to another machine the way a send does: it opens the connection
    /// first, waking the machine where needed, all before `until`. Without a usable connection
    /// the call fails once; nothing retries it or keeps it.
    pub(crate) async fn routed_call<O: Operation>(
        &self,
        target: &str,
        caller: &Caller,
        args: O::Args,
        until: Instant,
    ) -> Result<Value, ErrorBody> {
        tokio::time::timeout_at(until, self.network.open_route(target, caller))
            .await
            .map_err(|_| {
                ErrorBody::new(
                    Reason::OperationTimeout,
                    "the connection did not open before the deadline",
                )
            })??;
        let left = until.saturating_duration_since(Instant::now());
        self.network
            .call::<O>(target, caller, args, Some(left))
            .await
    }

    pub(crate) fn route_notice(self: &Arc<Self>, recipient: AgentRef, notice: wire::Notice) {
        let Some(work) = self.records.lifecycle().begin(Work::Send) else {
            return;
        };
        let due = Due::now();
        let daemon = self.clone();
        tokio::spawn(async move {
            let _work = work;
            let target = recipient.machine_id.clone();
            let caller = Caller::Terminal {
                machine_id: daemon.records.machine_id().to_owned(),
            };
            let args = wire::InternalDeliverNoticeArgs {
                recipient: api::wire_ref(&recipient),
                notice,
            };
            let left = due.instant.saturating_duration_since(Instant::now());
            let result = if target == daemon.records.machine_id() {
                daemon.deliver_notice(&caller, args, Some(left)).await
            } else {
                daemon
                    .routed_call::<wire::InternalDeliverNotice>(&target, &caller, args, due.instant)
                    .await
                    .map(|_| ())
            };
            log_notice_error(result);
        });
    }

    pub(crate) async fn deliver_wait_notice(
        &self,
        caller: &Caller,
        notice: WaitNotice,
        remaining: Option<Duration>,
    ) -> Result<(), ErrorBody> {
        let source = &notice.waiting.machine_id;
        self.check_notice(caller, &notice.recipient, source)?;
        let address = self.network.agent_address(&notice.waiting)?;
        let name = display_name(&notice.name);
        let what = notice.kind.waiting_for().unwrap_or("the person");
        let seconds = WAIT_REPORT_DELAY.as_secs();
        let text = format!(
            "{name} ({address}), which you started, waits for {what}.\nIt has waited {seconds} seconds. {ANSWER_WAIT}"
        );
        self.post_notice(&notice.recipient, source, text, remaining)
            .await
    }

    pub(crate) async fn deliver_notice(
        &self,
        caller: &Caller,
        args: wire::InternalDeliverNoticeArgs,
        remaining: Option<Duration>,
    ) -> Result<(), ErrorBody> {
        let recipient = api::agent_ref(args.recipient);
        let source = match &args.notice {
            wire::Notice::AgentError { agent, .. } | wire::Notice::AgentEnded { agent, .. } => {
                &agent.machine_id
            }
            wire::Notice::SendFailed {
                target,
                message,
                delivery,
                ..
            } => {
                if message.machine_id != target.machine_id
                    || delivery.status != DeliveryStatus::Failure
                {
                    return Err(ErrorBody::refused(
                        "a failed-send notice needs a failed message on the target's machine",
                    ));
                }
                &target.machine_id
            }
        };
        self.check_notice(caller, &recipient, source)?;
        let text = self.notice_text(&args.notice)?;
        self.post_notice(&recipient, caller.machine_id(), text, remaining)
            .await
    }

    fn notice_text(&self, notice: &wire::Notice) -> Result<String, ErrorBody> {
        Ok(match notice {
            wire::Notice::AgentError {
                agent,
                name,
                state_detail,
                tools_reason,
            } => {
                let label = self.notice_agent(agent, name)?;
                let error = error_words(state_detail.as_ref(), *tools_reason);
                format!(
                    "{label} {error}.\nIt has been in Error for {} seconds. Use `read_screen` to inspect its terminal.",
                    WAIT_REPORT_DELAY.as_secs()
                )
            }
            wire::Notice::AgentEnded {
                agent,
                name,
                exit,
                how,
                resumable,
            } => {
                let label = self.notice_agent(agent, name)?;
                let ended = exit_words(exit, *how);
                let next = if *resumable {
                    "Its saved session can be resumed."
                } else {
                    "It has no saved session to resume."
                };
                format!("{label} {ended}.\n{next}")
            }
            wire::Notice::SendFailed {
                target,
                message,
                delivery,
                withdrawn,
            } => {
                let target = self
                    .network
                    .agent_address(&api::agent_ref(target.clone()))?;
                let message = self.message_address(&api::message_ref(message.clone()))?;
                send_failure_text(&message, &target, delivery, *withdrawn)
            }
        })
    }

    fn notice_agent(&self, agent: &wire::AgentRef, name: &str) -> Result<String, ErrorBody> {
        let address = self.network.agent_address(&api::agent_ref(agent.clone()))?;
        Ok(format!("{} ({address})", display_name(name)))
    }

    fn check_notice(
        &self,
        caller: &Caller,
        recipient: &AgentRef,
        source: &str,
    ) -> Result<(), ErrorBody> {
        if !matches!(caller, Caller::Terminal { .. })
            || caller.machine_id() != source
            || self.records.machine_id() != recipient.machine_id
        {
            return Err(ErrorBody::refused(
                "the notice does not match the sending or receiving machine",
            ));
        }
        Ok(())
    }

    async fn post_notice(
        &self,
        recipient: &AgentRef,
        source: &str,
        text: String,
        remaining: Option<Duration>,
    ) -> Result<(), ErrorBody> {
        let agent = self.records.agent(&recipient.agent_id).ok_or_else(|| {
            ErrorBody::new(Reason::NotFound, "the notice recipient is no longer listed")
        })?;
        if agent.info().process != ProcessState::Running {
            return Err(ErrorBody::new(
                Reason::Ended,
                "the notice recipient has stopped",
            ));
        }
        let due = Due::within(remaining.map(|time| time.as_millis() as u64));
        let message = self.notice_message(recipient, source, text, &due);
        if let Posted::New(message, mut settled) = self.messages.post(message, None, None, false)?
            && (agent.is_guest()
                || self
                    .hand_to_typist(&agent, &message, due.instant, false)
                    .await)
        {
            self.messages
                .settle_by_deadline(api::number(&message), &mut settled, due.instant)
                .await;
        }
        Ok(())
    }

    fn notice_message(
        &self,
        recipient: &AgentRef,
        source: &str,
        text: String,
        due: &Due,
    ) -> Message {
        let from = Sender {
            from: FACADE.to_string(),
            from_name: None,
        };
        let mut message =
            pending_message(from, &recipient.agent_id, text, None, Some(due.at.clone()));
        message.from_machine_id = (source != self.records.machine_id()).then(|| source.to_string());
        message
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
                    seen: None,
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
                .unwrap_or_else(|| self.records.machine_id().to_owned()),
            agent_id: sent.from.clone(),
        };
        self.route_notice(
            sender,
            wire::Notice::SendFailed {
                target: wire::AgentRef {
                    machine_id: self.records.machine_id().to_owned(),
                    agent_id: sent.to.clone(),
                },
                message: wire::MessageRef {
                    machine_id: self.records.machine_id().to_owned(),
                    message_id: sent.message_id.clone(),
                },
                delivery,
                withdrawn,
            },
        );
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
            message: crate::access::calls::stored_message(forwarded.message),
        };
        if !matches!(caller, Caller::Terminal { .. })
            || args.recipient.machine_id != self.records.machine_id()
            || args.message.from != facade_base::model::message::FACADE
            || args
                .message
                .result
                .as_ref()
                .is_none_or(|result| result.agent.machine_id != caller.machine_id())
        {
            return Err(ErrorBody::refused(
                "The start result does not belong to the forwarding machine and local recipient",
            ));
        }
        self.result_waits.release(&start_key(
            self.records.machine_id(),
            &args.message.message_id,
        ));
        args.message.from_machine_id = Some(caller.machine_id().to_string());
        let due = Due::within(remaining.map(|time| time.as_millis().min(u64::MAX as u128) as u64));
        args.message.delivery.deadline = Some(due.at);
        let Some(posted) = self
            .messages
            .accept_reserved_result(&args.recipient, &args.message)?
        else {
            return Err(ErrorBody::new(
                Reason::NotFound,
                "The original creator or its reserved result is gone",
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
                    "A start result was addressed to the person",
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
        let to = self.records.agent(&message.to)?;
        if to.is_guest() || self.hand_to_typist(&to, &message, deadline, false).await {
            self.messages
                .settle_by_deadline(api::number(&message), &mut settled, deadline)
                .await;
        }
        settled.borrow().clone()
    }
}

/// Times agent `id`'s incidents, until the agent is removed.
async fn watch_incidents(
    daemon: Weak<Daemon>,
    id: String,
    mut incidents: watch::Receiver<Incident>,
    prompt: Option<PromptWatch>,
) {
    loop {
        let incident = *incidents.borrow_and_update();
        let lasts = async {
            let Some(trouble) = incident.trouble else {
                return;
            };
            tokio::time::sleep(WAIT_REPORT_DELAY).await;
            while let Some(mut settled) = daemon.upgrade().and_then(|daemon| {
                daemon.report_incident(&id, incident.number, trouble, prompt.as_ref())
            }) {
                let _ = settled.wait_for(Option::is_some).await;
            }
        };
        tokio::select! {
            changed = incidents.changed() => if changed.is_err() { return },
            () = lasts => if incidents.changed().await.is_err() { return },
        }
    }
}

fn log_notice_error(result: Result<(), ErrorBody>) {
    if let Err(error) = result {
        log(
            "warn",
            &format!("could not deliver a notice: {}", error.message),
        );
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
                        machine_id: daemon.records.machine_id().to_owned(),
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
