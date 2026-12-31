//! What Facade Framework itself tells an agent or a Guest: that one of its messages failed, or that
//! an agent it started is blocked, is in Error or has ended. Each notice is a message from `facade`.
//! The machine of the agent it is about reports it. The recipient's machine writes its text.

mod text;

use std::sync::{Arc, Weak};
use std::time::Duration;

use facade_base::api_v1::daemon::{self as wire, Caller};
use facade_base::model::agent::{AgentRef, StateReason, error_words, exit_words};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::message::{
    Delivery, DeliveryFailure, DeliveryStatus, FACADE, Message, Sender, TextWritten,
};
use facade_base::process::ProcessState;
use facade_base::test_points::gate_for_test;
use tokio::sync::watch;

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

impl Bus {
    /// Tells the verified sender of a message to `to` that it failed (MSG-23). An agent's creator is
    /// not told of its own message that failed because the agent ended: the end notice says so
    /// (LIFE-31).
    pub(super) fn report_send_failure(
        self: &Arc<Self>,
        sent: &Message,
        to: Option<&AgentHandle>,
        settled: Option<Settled>,
    ) {
        let (delivery, withdrawn) = match settled {
            Some(Settled::Kept(message)) => (message.delivery, false),
            Some(Settled::Withdrawn(message)) => (message.delivery, true),
            Some(Settled::Cancelled) => return,
            // A Guest left without reading it, and its inbox went too. Nothing is typed into a Guest.
            None => (
                Delivery {
                    status: DeliveryStatus::Failure,
                    reason: Some(DeliveryFailure::Ended),
                    seen: None,
                    text_written: TextWritten::None,
                    enter_written: Some(false),
                    deadline: None,
                    delivered_via: None,
                    delivered_at: None,
                },
                true,
            ),
        };
        let sender = AgentRef {
            machine_id: sent
                .from_machine_id
                .clone()
                .unwrap_or_else(|| self.records.machine_id().to_owned()),
            agent_id: sent.from.clone(),
        };
        let to = to.map(|agent| agent.info());
        let creator = to.as_ref().and_then(|info| info.creator_ref());
        if delivery.status != DeliveryStatus::Failure
            || (delivery.reason == Some(DeliveryFailure::Ended)
                && creator.as_ref() == Some(&sender))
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
        let recipient = (&sender).into();
        let notice = NoticeArgs::Event(wire::InternalDeliverNoticeArgs { recipient, notice });
        self.route_notice(notice, to.map(|info| info.name));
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
        let notice = match trouble {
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
        };
        self.route_notice(notice, None);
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
        let notice = NoticeArgs::Event(wire::InternalDeliverNoticeArgs {
            recipient: (&creator).into(),
            notice: wire::Notice::AgentEnded {
                agent: wire::AgentRef::from(&info.reference()),
                name: info.name,
                // The status has no exit where the agent's actor stopped by itself.
                exit: end.exit.clone(),
                how: info.state_detail.and_then(|detail| detail.how),
                resumable,
            },
        });
        self.route_notice(notice, None);
    }

    /// Sends a notice in the background: into an inbox here, or to the machine that keeps it.
    /// `to_name` names the recipient of a failed message. Between machines no notice carries it.
    fn route_notice(self: &Arc<Self>, notice: NoticeArgs, to_name: Option<String>) {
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
            let kept = self.deliver_notice(&caller, notice, to_name, None);
            Box::pin(async move {
                kept?.await;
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

    /// Puts a notice from `caller`'s machine into its recipient's inbox here and returns its delivery.
    pub(crate) fn deliver_notice(
        self: &Arc<Self>,
        caller: &Caller,
        notice: NoticeArgs,
        to_name: Option<String>,
        remaining: Option<Duration>,
    ) -> Result<SendFuture<'static, ()>, ErrorBody> {
        let label = |agent: &wire::AgentRef, name: &str| {
            let address = self.network.agent_address(&agent.clone().into())?;
            Ok::<_, ErrorBody>(display_agent(name, &address))
        };
        let (recipient, about, text) = match &notice {
            NoticeArgs::Waiting(args) => (
                &args.recipient,
                &args.waiting,
                text::blocked(&label(&args.waiting, &args.name)?, args.kind.waiting_for()),
            ),
            NoticeArgs::Event(args) => {
                let (about, text) = match &args.notice {
                    wire::Notice::AgentError {
                        agent,
                        name,
                        state_detail,
                        tools_reason,
                    } => {
                        let error = error_words(state_detail.as_ref(), *tools_reason);
                        (agent, text::error(&label(agent, name)?, &error))
                    }
                    wire::Notice::AgentEnded {
                        agent,
                        name,
                        exit,
                        how,
                        ..
                    } => {
                        let ended = exit_words(exit, *how);
                        (agent, text::ended(&label(agent, name)?, &ended))
                    }
                    wire::Notice::SendFailed {
                        target,
                        message,
                        delivery,
                        withdrawn,
                    } => {
                        if message.machine_id != target.machine_id
                            || delivery.status != DeliveryStatus::Failure
                        {
                            return Err(ErrorBody::refused(
                                "a failed-send notice needs a failed message on the target's machine",
                            ));
                        }
                        let message = self.message_address(&message.clone().into())?;
                        let to = self.recipient_label(target, to_name)?;
                        let text = text::send_failed(&message, &to, delivery, *withdrawn);
                        (target, text)
                    }
                };
                (&args.recipient, about, text)
            }
        };
        let here = self.records.machine_id();
        if !matches!(caller, Caller::Terminal { .. })
            || caller.machine_id() != about.machine_id
            || here != recipient.machine_id
        {
            return Err(ErrorBody::refused(
                "the notice does not match the sending or receiving machine",
            ));
        }
        let to = self.records.agent(&recipient.agent_id).ok_or_else(|| {
            ErrorBody::new(Reason::NotFound, "the notice recipient is no longer listed")
        })?;
        if to.info().process != ProcessState::Running {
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
        let message = Message {
            from_machine_id: (about.machine_id != here).then(|| about.machine_id.clone()),
            ..pending_message(from, to.id(), text, None, Some(due.at))
        };
        let Posted::New(message, mut settled) = self.messages.post(message, None, false, None)?
        else {
            unreachable!("a notice has no request ID");
        };
        let bus = self.clone();
        Ok(Box::pin(async move {
            gate_for_test("before-notice-delivery");
            bus.deliver_message(&to, &message, &mut settled, due.instant)
                .await;
        }))
    }

    /// How a notice names the recipient of a message: by `name`, else as the list of its connected
    /// machine has it, else by its address alone.
    fn recipient_label(
        &self,
        to: &wire::AgentRef,
        name: Option<String>,
    ) -> Result<String, ErrorBody> {
        let address = self.network.agent_address(&to.clone().into())?;
        let name = name.or_else(|| {
            let machines = self.network.remote_agent_states().into_iter();
            let mut agents = machines.filter_map(|machine| machine.agents).flatten();
            let info = agents.find(|info| info.reference == *to)?;
            Some(info.name)
        });
        Ok(match name {
            Some(name) => display_agent(&name, &address),
            None => address,
        })
    }

    /// Gives an agent here the notice this build would have sent for a start prompt that failed on a
    /// machine with 0.1.0 or 0.1.1.
    pub(crate) fn accept_start_result(
        self: &Arc<Self>,
        caller: &Caller,
        args: wire::InternalDeliverStartResultArgs,
        remaining: Option<Duration>,
    ) -> Result<SendFuture<'static, ()>, ErrorBody> {
        let (agent, prompt) = (args.message.result.agent, args.message.result.prompt);
        let notice = match agent.exit {
            Some(exit) => wire::Notice::AgentEnded {
                agent: agent.reference,
                name: agent.name,
                exit,
                how: agent.state_detail.and_then(|detail| detail.how),
                resumable: agent.session.is_some(),
            },
            // That machine sends the end notice once it has the exit.
            None if prompt.delivery.reason == Some(DeliveryFailure::Ended) => {
                return Ok(Box::pin(async {}));
            }
            None => wire::Notice::SendFailed {
                message: wire::MessageRef {
                    machine_id: agent.reference.machine_id.clone(),
                    message_id: prompt.message_id,
                },
                target: agent.reference,
                // Both releases take back a prompt of which they typed nothing.
                withdrawn: prompt.delivery.text_written == TextWritten::None,
                delivery: prompt.delivery,
            },
        };
        let recipient = args.recipient;
        let notice = NoticeArgs::Event(wire::InternalDeliverNoticeArgs { recipient, notice });
        self.deliver_notice(caller, notice, None, remaining)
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
