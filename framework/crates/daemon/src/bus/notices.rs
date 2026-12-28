//! What Facade Framework itself tells an agent or a Guest: that an agent it started waits, is in
//! Error or ended, that one of its sends failed, and the result of a start it asked for. Each goes
//! into the recipient's inbox. The machine that holds the inbox takes it only from the machine that
//! it is about.

use std::sync::{Arc, Weak};
use std::time::Duration;

use facade_base::api_v1::daemon::{self as wire, Caller};
use facade_base::model::agent::{
    ANSWER_WAIT, AgentRef, ManagedAgent, WaitKind, error_words, exit_words,
};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::message::{
    Delivery, DeliveryFailure, DeliverySeen, DeliveryStatus, FACADE, Message, Sender, TextWritten,
    UNCONFIRMED_SUBMISSION, input_facts, is_unconfirmed_submission,
};
use facade_base::model::terminal::display_name;
use facade_base::process::{ProcessExit, ProcessState};
use facade_base::test_points::gate_for_test;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::bus::Bus;
use crate::bus::delivery::{pending_message, settled_answer};
use crate::bus::messages::{
    Due, Earlier, Posted, PostedResult, PromptNotice, PromptWatch, Settled, stored_message,
};
use crate::bus::result_waits::start_key;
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

/// A run's exit and any notice due to the agent's creator.
pub(crate) struct Ending {
    agent_id: String,
    exit: ProcessExit,
    first_prompt: Option<u64>,
    notice: Option<(AgentRef, wire::Notice)>,
}

impl Bus {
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
        let (bus, id) = (Arc::downgrade(self), info.agent_id);
        tokio::spawn(watch_incidents(bus, id, agent.incidents(), prompt));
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

    /// Prepares the exit record and any notice for [`Self::save_ending`] using `agent` and `end`.
    pub(crate) fn ending(&self, agent: &AgentHandle, end: &RunEnd) -> Ending {
        Ending {
            agent_id: agent.id().to_owned(),
            exit: end.exit.clone(),
            first_prompt: agent.start_prompt(),
            notice: self.creator_end_notice(agent, end),
        }
    }

    /// Saves the run's exit before notifying the agent's creator. A local notice is saved in the
    /// same transaction and queued for delivery only after it commits. Only the call that first
    /// saves the exit sends a remote notice. The caller retries if the save fails.
    pub(crate) async fn save_ending(self: &Arc<Self>, ending: &Ending) -> Result<(), ErrorBody> {
        let due = Due::now();
        let is_local = |creator: &AgentRef| creator.machine_id == self.records.machine_id();
        let notice = ending.notice.as_ref();
        let local = notice
            .filter(|(creator, _)| is_local(creator))
            .map(|(creator, notice)| self.local_notice(creator, notice, &due))
            .transpose()?;
        let (bus, id, exit) = (self.clone(), ending.agent_id.clone(), ending.exit.clone());
        let first_prompt = ending.first_prompt;
        let saved = api::blocking(move || {
            let store = bus.records.store();
            bus.messages
                .record_exit(store, &id, &exit, first_prompt, local, &due)
        })
        .await?;
        if saved
            && let Some((creator, notice)) = notice
            && !is_local(creator)
        {
            self.route_notice(creator.clone(), notice.clone());
        }
        Ok(())
    }

    /// What `handle`'s creator is told as its run ended by `end`: nothing where the creator itself
    /// stopped it.
    fn creator_end_notice(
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
                .is_some_and(facade_kernel::interface::Cli::resumes);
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

    fn local_notice(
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
        let bus = self.clone();
        tokio::spawn(async move {
            let _work = work;
            let target = notice.recipient.machine_id.clone();
            let caller = Caller::Terminal {
                machine_id: bus.records.machine_id().to_owned(),
            };
            let left = due.instant.saturating_duration_since(Instant::now());
            let result = if target == bus.records.machine_id() {
                bus.deliver_wait_notice(&caller, notice, Some(left)).await
            } else {
                bus.routed_call::<wire::InternalDeliverWaitNotice>(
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

    pub(super) fn route_notice(self: &Arc<Self>, recipient: AgentRef, notice: wire::Notice) {
        let Some(work) = self.records.lifecycle().begin(Work::Send) else {
            return;
        };
        let due = Due::now();
        let bus = self.clone();
        tokio::spawn(async move {
            let _work = work;
            let target = recipient.machine_id.clone();
            let caller = Caller::Terminal {
                machine_id: bus.records.machine_id().to_owned(),
            };
            let args = wire::InternalDeliverNoticeArgs {
                recipient: api::wire_ref(&recipient),
                notice,
            };
            let left = due.instant.saturating_duration_since(Instant::now());
            let result = if target == bus.records.machine_id() {
                bus.deliver_notice(&caller, args, Some(left)).await
            } else {
                bus.routed_call::<wire::InternalDeliverNotice>(&target, &caller, args, due.instant)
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
        if let Posted::New(message, mut settled) = self.messages.post(message, None, false)?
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

    /// Selects the current member subscriptions before keeping one message under one number.
    pub(crate) async fn accept_start_result(
        self: &Arc<Self>,
        caller: &Caller,
        forwarded: wire::InternalDeliverStartResultArgs,
        remaining: Option<Duration>,
    ) -> Result<(), ErrorBody> {
        let mut args = facade_base::model::message::AgentDeliverStartResultArgs {
            recipient: api::agent_ref(forwarded.recipient),
            message: stored_message(forwarded.message),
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
    bus: Weak<Bus>,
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
            while let Some(mut settled) = bus
                .upgrade()
                .and_then(|bus| bus.report_incident(&id, incident.number, trouble, prompt.as_ref()))
            {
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
    bus: Arc<Bus>,
    mut results: mpsc::UnboundedReceiver<PostedResult>,
) {
    while let Some(result) = results.recv().await {
        let bus = bus.clone();
        tokio::spawn(async move {
            match result {
                PostedResult::Local {
                    message,
                    deadline,
                    settled,
                } => {
                    bus.deliver_local_result(message, deadline, settled).await;
                }
                PostedResult::Remote { args, deadline } => {
                    let target = args.recipient.machine_id.clone();
                    let owed =
                        args.message.message_ref.as_ref().map(|reference| {
                            start_key(&reference.machine_id, &reference.message_id)
                        });
                    let caller = Caller::Terminal {
                        machine_id: bus.records.machine_id().to_owned(),
                    };
                    let message = match bus.public_message(args.message) {
                        Ok(message) => message,
                        Err(error) => {
                            log("warn", &error.message);
                            if let Some(owed) = owed {
                                bus.result_waits.release(&owed);
                            }
                            return;
                        }
                    };
                    if let Err(error) = bus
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
                        bus.result_waits.release(&owed);
                    }
                }
            }
        });
    }
}

/// A failed Inbox send, including the actual submission facts and a safe next step.
fn send_failure_text(message: &str, target: &str, delivery: &Delivery, withdrawn: bool) -> String {
    let (typed, submitted) = input_facts(delivery);
    // MSG-54: what the input showed after Enter, where Facade Framework saw it, makes the reason.
    if !withdrawn && is_unconfirmed_submission(delivery) {
        if let Some(after) = delivery.seen.and_then(DeliverySeen::words) {
            return format!(
                "Message {message} to {target} failed.\n{typed} {submitted} Submission to {target}'s \
                 CLI was not confirmed before the deadline ({after}). Check the recipient's \
                 terminal before resending."
            );
        }
        return format!(
            "Message {message} to {target} failed.\n{typed} {submitted} {UNCONFIRMED_SUBMISSION}"
        );
    }
    let next = if withdrawn
        && delivery.text_written == TextWritten::None
        && delivery.enter_written == Some(false)
    {
        // MSG-23. An unrecognized composer can remain blocked after this send ends.
        if delivery.reason == Some(DeliveryFailure::InputUnknown) {
            "Facade Framework withdrew the message. Check the recipient's terminal before resending."
        } else {
            "Facade Framework withdrew the message. You can resend it."
        }
    } else {
        "Check the recipient's terminal before resending."
    };
    let why = delivery.failure_reason(target);
    format!(
        "Message {message} to {target} failed.\nDelivery failed because {why}. {typed} {submitted} {next}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// MSG-54: a failed send's notice says what became of the message and what to do next. After an
    /// Enter that was not confirmed, it says what the input showed, where Facade Framework saw it.
    #[test]
    fn a_failed_send_s_notice_says_what_was_entered_and_what_to_check() {
        let failed = |reason, seen, enter_written| Delivery {
            status: DeliveryStatus::Failure,
            reason: Some(reason),
            seen,
            text_written: TextWritten::Full,
            enter_written: Some(enter_written),
            deadline: None,
            delivered_via: None,
            delivered_at: None,
        };
        use DeliveryFailure::{InteractionAfterWrite, SubmissionUnconfirmed};
        for (seen, words) in [
            (
                DeliverySeen::LineBreak,
                "the input showed a line break after Enter was pressed",
            ),
            (
                DeliverySeen::DraftKept,
                "the input still showed the message after Enter was pressed",
            ),
        ] {
            assert_eq!(
                send_failure_text(
                    "m1",
                    "#a2",
                    &failed(SubmissionUnconfirmed, Some(seen), true),
                    false
                ),
                format!(
                    "Message m1 to #a2 failed.\nThe full message was entered. The submission key \
                     was pressed. Submission to #a2's CLI was not confirmed before the deadline \
                     ({words}). Check the recipient's terminal before resending."
                )
            );
        }
        let entered = failed(SubmissionUnconfirmed, None, true);
        assert_eq!(
            send_failure_text("m1", "#a2", &entered, false),
            "Message m1 to #a2 failed.\nThe full message was entered. The submission key was \
             pressed. Facade Framework could not confirm that the message was submitted. \
             Check the recipient's terminal before resending."
        );
        let asked = failed(InteractionAfterWrite, None, false);
        assert_eq!(
            send_failure_text("m1", "#a2", &asked, false),
            "Message m1 to #a2 failed.\nDelivery failed because #a2's CLI opened a question or \
             menu after Facade Framework sent input for the message. The pasted text or \
             submission key may have been treated as an answer. The full message was entered. The \
             submission key was not pressed. Check the recipient's terminal before resending."
        );
    }
}
