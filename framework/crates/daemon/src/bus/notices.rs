//! What Facade Framework itself tells an agent or a Guest: that an agent it started waits, is in
//! Error or ended, or that one of its messages failed. Each goes into the recipient's inbox. The
//! machine that holds the inbox takes it only from the machine that it is about.

use std::sync::{Arc, Weak};
use std::time::Duration;

use facade_base::api_v1::daemon::{self as wire, Caller};
use facade_base::model::agent::{ANSWER_WAIT, AgentRef, StateReason, error_words, exit_words};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::message::{
    Delivery, DeliveryFailure, DeliverySeen, DeliveryStatus, FACADE, Message, Sender, TextWritten,
    UNCONFIRMED_SUBMISSION, input_facts, is_unconfirmed_submission,
};
use facade_base::process::ProcessState;
use facade_base::test_points::gate_for_test;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::bus::Bus;
use crate::bus::delivery::{SendFuture, pending_message};
use crate::bus::messages::{Due, Posted, Settled};
use crate::network::display_agent;
use crate::records::{AgentHandle, AgentTable, Work, blocking, log};
use facade_kernel::runtime::{EndCause, Incident, RunEnd, Trouble};

/// How long a continuously blocked or errored run waits before its creator is told.
const WAIT_REPORT_DELAY: Duration = Duration::from_secs(30);

/// A notice with its recipient, as the operation that takes it to another machine carries it.
pub(crate) enum NoticeArgs {
    Waiting(wire::InternalDeliverWaitNoticeArgs),
    /// An error, an exit or a failed send.
    Event(wire::InternalDeliverNoticeArgs),
}

/// A notice in its recipient's inbox here, still to be delivered by the deadline.
type KeptNotice = (
    AgentHandle,
    Message,
    watch::Receiver<Option<Settled>>,
    Instant,
);

impl Bus {
    /// Tells the verified sender of a message that it failed (MSG-23). An agent's creator is not told
    /// of its own message that failed because the agent ended: the end notice says so (LIFE-31).
    pub(super) fn report_send_failure(self: &Arc<Self>, sent: &Message, settled: Option<Settled>) {
        let (delivery, withdrawn) = match settled {
            Some(Settled::Kept(message)) => (message.delivery, false),
            Some(Settled::Withdrawn(message)) => (message.delivery, true),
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
        let sender = AgentRef {
            machine_id: sent
                .from_machine_id
                .clone()
                .unwrap_or_else(|| self.records.machine_id().to_owned()),
            agent_id: sent.from.clone(),
        };
        let to_its_own_agent = || {
            let recipient = self.records.agent(&sent.to);
            recipient.and_then(|agent| agent.info().creator_ref()) == Some(sender.clone())
        };
        if delivery.status != DeliveryStatus::Failure
            || (delivery.reason == Some(DeliveryFailure::Ended) && to_its_own_agent())
        {
            return;
        }
        let notice = wire::Notice::SendFailed {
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
        };
        self.route_notice(NoticeArgs::Event(wire::InternalDeliverNoticeArgs {
            recipient: (&sender).into(),
            notice,
        }));
    }

    /// Tells the creator of a started agent about trouble that lasts, once per incident and for as
    /// long as the agent is kept (LIFE-31).
    pub(crate) fn watch_creator(self: &Arc<Self>, agent: &AgentHandle) {
        let info = agent.info();
        if info.creator.is_none() || info.guest {
            return;
        }
        let (bus, id) = (Arc::downgrade(self), info.agent_id);
        tokio::spawn(watch_incidents(bus, id, agent.incidents()));
    }

    /// Tells the creator of agent `id` about trouble that has lasted. A CLI that is not ready in time
    /// fails its first message, and that failure is what the creator is told (START-44, MSG-23).
    fn report_incident(self: &Arc<Self>, id: &str, trouble: Trouble) {
        let Some(info) = self.records.agent(id).map(|agent| agent.info()) else {
            return;
        };
        let Some(creator) = info.creator_ref() else {
            return;
        };
        let recipient = wire::AgentRef::from(&creator);
        let agent = wire::AgentRef::from(&info.reference());
        let reason = info.state_detail.as_ref().and_then(|detail| detail.reason);
        self.route_notice(match trouble {
            Trouble::Waiting(kind) => NoticeArgs::Waiting(wire::InternalDeliverWaitNoticeArgs {
                recipient,
                waiting: agent,
                name: info.name,
                kind,
            }),
            Trouble::Error if reason == Some(StateReason::NotReady) => return,
            Trouble::Error => NoticeArgs::Event(wire::InternalDeliverNoticeArgs {
                recipient,
                notice: wire::Notice::AgentError {
                    agent,
                    name: info.name,
                    state_detail: info.state_detail,
                    tools_reason: info.tools_reason,
                },
            }),
        });
    }

    /// Saves how `agent`'s run ended, then tells its creator. Only the call that first saves the exit
    /// tells it. The caller retries if the save fails.
    pub(crate) async fn save_ending(
        self: &Arc<Self>,
        agent: &AgentHandle,
        end: &RunEnd,
    ) -> Result<(), ErrorBody> {
        let table: AgentTable = self.records.agent_table();
        let (id, exit) = (agent.id().to_owned(), end.exit.clone());
        if blocking(move || table.record_exit(&id, &exit)).await? {
            self.report_end(agent, end);
        }
        Ok(())
    }

    /// Tells `handle`'s creator that its run ended by `end`: nothing where the creator itself stopped
    /// it.
    fn report_end(self: &Arc<Self>, handle: &AgentHandle, end: &RunEnd) {
        let info = handle.info();
        let Some(creator) = info.creator_ref() else {
            return;
        };
        let stopped_by_creator = match &end.cause {
            EndCause::StoppedByCreator => true,
            EndCause::Stopped(Some(stopper)) => stopper.agent_ref().as_ref() == Some(&creator),
            EndCause::Stopped(None) | EndCause::Exited => false,
        };
        if stopped_by_creator {
            return;
        }
        let resumable =
            info.session.is_some() && crate::records::cli_if_valid(handle.rule()).is_some();
        self.route_notice(NoticeArgs::Event(wire::InternalDeliverNoticeArgs {
            recipient: (&creator).into(),
            notice: wire::Notice::AgentEnded {
                agent: wire::AgentRef::from(&info.reference()),
                name: info.name,
                // The status has no exit where the agent's actor stopped by itself.
                exit: end.exit.clone(),
                how: info.state_detail.and_then(|detail| detail.how),
                resumable,
            },
        }));
    }

    /// Sends a notice in the background: into an inbox here, or to the machine that keeps it.
    fn route_notice(self: &Arc<Self>, notice: NoticeArgs) {
        let Some(work) = self.records.lifecycle().begin(Work::Send) else {
            return;
        };
        let target = match &notice {
            NoticeArgs::Waiting(args) => args.recipient.machine_id.clone(),
            NoticeArgs::Event(args) => args.recipient.machine_id.clone(),
        };
        let caller = Caller::Terminal {
            machine_id: self.records.machine_id().to_owned(),
        };
        let bus = self.clone();
        let sent: SendFuture<'static, Result<(), ErrorBody>> = if target == caller.machine_id() {
            // Kept before this returns, so that a daemon that takes over delivers it.
            let kept = self.keep_notice(&caller, notice, None);
            Box::pin(async move {
                bus.deliver_kept(kept?).await;
                Ok(())
            })
        } else {
            let until = Due::now().instant;
            Box::pin(async move {
                match notice {
                    NoticeArgs::Waiting(args) => {
                        bus.routed_call::<wire::InternalDeliverWaitNotice>(
                            &target, &caller, args, until,
                        )
                        .await
                    }
                    NoticeArgs::Event(args) => {
                        bus.routed_call::<wire::InternalDeliverNotice>(
                            &target, &caller, args, until,
                        )
                        .await
                    }
                }
                .map(drop)
            })
        };
        tokio::spawn(async move {
            let _work = work;
            if let Err(error) = sent.await {
                log(
                    "warn",
                    &format!("could not deliver a notice: {}", error.message),
                );
            }
        });
    }

    /// Puts a notice from `caller`'s machine into its recipient's inbox here and delivers it.
    pub(crate) async fn deliver_notice(
        &self,
        caller: &Caller,
        notice: NoticeArgs,
        remaining: Option<Duration>,
    ) -> Result<(), ErrorBody> {
        let kept = self.keep_notice(caller, notice, remaining)?;
        self.deliver_kept(kept).await;
        Ok(())
    }

    async fn deliver_kept(&self, (to, message, mut settled, deadline): KeptNotice) {
        gate_for_test("before-notice-delivery");
        self.deliver_message(&to, &message, &mut settled, deadline)
            .await;
    }

    fn keep_notice(
        &self,
        caller: &Caller,
        notice: NoticeArgs,
        remaining: Option<Duration>,
    ) -> Result<KeptNotice, ErrorBody> {
        let (recipient, text) = match notice {
            NoticeArgs::Waiting(args) => {
                let recipient = AgentRef::from(args.recipient);
                self.check_notice(caller, &recipient, &args.waiting.machine_id)?;
                let agent = self.notice_agent(&args.waiting, &args.name)?;
                let what = args.kind.waiting_for().unwrap_or("the person");
                let seconds = WAIT_REPORT_DELAY.as_secs();
                let text = format!(
                    "{agent}, which you started, waits for {what}.\nIt has waited {seconds} seconds. {ANSWER_WAIT}"
                );
                (recipient, text)
            }
            NoticeArgs::Event(args) => {
                let recipient = AgentRef::from(args.recipient);
                let source = match &args.notice {
                    wire::Notice::AgentError { agent, .. }
                    | wire::Notice::AgentEnded { agent, .. } => &agent.machine_id,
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
                (recipient, self.notice_text(&args.notice)?)
            }
        };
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
        let from = Sender {
            from: FACADE.to_string(),
            from_name: None,
        };
        let source = caller.machine_id();
        let message = Message {
            from_machine_id: (source != self.records.machine_id()).then(|| source.to_string()),
            ..pending_message(from, &recipient.agent_id, text, None, Some(due.at))
        };
        match self.messages.post(message, None, false, None)? {
            Posted::New(message, settled) => Ok((agent, message, settled, due.instant)),
            Posted::Earlier(_) => unreachable!("a notice has no request ID"),
        }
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
                let target = self.network.agent_address(&target.clone().into())?;
                let message = self.message_address(&message.clone().into())?;
                send_failure_text(&message, &target, delivery, *withdrawn)
            }
        })
    }

    fn notice_agent(&self, agent: &wire::AgentRef, name: &str) -> Result<String, ErrorBody> {
        let address = self.network.agent_address(&agent.clone().into())?;
        Ok(display_agent(name, &address))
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

    /// Tells an agent here what 0.1.0 or 0.1.1 says of a start prompt that failed there: the notice
    /// this build would have sent. An end that is still to come has a notice of its own.
    pub(crate) async fn accept_start_result(
        &self,
        caller: &Caller,
        forwarded: wire::InternalDeliverStartResultArgs,
        remaining: Option<Duration>,
    ) -> Result<(), ErrorBody> {
        let (agent, prompt) = (
            forwarded.message.result.agent,
            forwarded.message.result.prompt,
        );
        let notice = match agent.exit {
            Some(exit) => wire::Notice::AgentEnded {
                agent: agent.reference,
                name: agent.name,
                exit,
                how: agent.state_detail.and_then(|detail| detail.how),
                resumable: agent.session.is_some(),
            },
            None if prompt.delivery.reason == Some(DeliveryFailure::Ended) => return Ok(()),
            None => wire::Notice::SendFailed {
                message: wire::MessageRef {
                    machine_id: agent.reference.machine_id.clone(),
                    message_id: prompt.message_id,
                },
                target: agent.reference,
                delivery: prompt.delivery,
                withdrawn: false,
            },
        };
        let notice = wire::InternalDeliverNoticeArgs {
            recipient: forwarded.recipient,
            notice,
        };
        self.deliver_notice(caller, NoticeArgs::Event(notice), remaining)
            .await
    }
}

/// Times agent `id`'s incidents, until the agent is removed.
async fn watch_incidents(bus: Weak<Bus>, id: String, mut incidents: watch::Receiver<Incident>) {
    loop {
        let trouble = incidents.borrow_and_update().trouble;
        let lasts = async {
            if let Some(trouble) = trouble {
                tokio::time::sleep(WAIT_REPORT_DELAY).await;
                if let Some(bus) = bus.upgrade() {
                    bus.report_incident(&id, trouble);
                }
            }
            std::future::pending::<()>().await;
        };
        tokio::select! {
            biased;
            changed = incidents.changed() => if changed.is_err() { return },
            () = lasts => {}
        }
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
