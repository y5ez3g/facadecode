//! Converts between stored messages and the public format, using addresses as they appear on this
//! machine. Also formats start results.

use facade_base::address as addresses;
use facade_base::api_v1::daemon as wire;
use facade_base::model::agent::{
    ANSWER_WAIT, AgentKind, AgentState, ManagedAgent, ManagedAgentState, StateReason, ToolsState,
    error_words, exit_words,
};
use facade_base::model::error::ErrorBody;
use facade_base::model::machine::{MachineIdentity, location_id};
use facade_base::model::message::{
    DeliveredVia, Delivery, DeliveryStatus, Message, MessageRef, StartOutcome, TextWritten,
    input_facts, sender_role_label,
};
use facade_base::model::terminal::display_name;
use facade_base::process::ProcessState;

use crate::bus::Bus;
use crate::network::machine_address_part;
use crate::records::api;

impl Bus {
    pub(crate) fn public_message(&self, message: Message) -> Result<wire::Message, ErrorBody> {
        let from_name = sender_role_label(&message.from)
            .map(str::to_owned)
            .or(message.from_name);
        let text = match &message.result {
            Some(result) => render_start_result(result, &self.network.machine_identities()?)?,
            None => message.text,
        };
        let result = message
            .result
            .map(|result| {
                self.network
                    .public_agent(result.agent)
                    .map(|agent| wire::StartOutcome {
                        agent,
                        prompt: result.prompt,
                    })
            })
            .transpose()?;
        Ok(wire::Message {
            message_id: message.message_id,
            message_ref: message.message_ref.map(api::wire_message_ref),
            from: message.from,
            from_name,
            from_machine_id: message.from_machine_id,
            to: message.to,
            text,
            reply_to: message.reply_to,
            reply_to_machine_id: message.reply_to_machine_id,
            call_id: message.call_id,
            result,
            at: message.at,
            delivery: message.delivery,
        })
    }
}

pub(in crate::bus) fn stored_message(message: wire::Message) -> Message {
    let result = message.result.map(|result| {
        let agent = result.agent;
        let state = match agent.state {
            AgentState::Starting => ManagedAgentState::Starting,
            AgentState::Working => ManagedAgentState::Working,
            AgentState::WaitingForYou => ManagedAgentState::WaitingForYou,
            AgentState::JustDone => ManagedAgentState::JustDone,
            AgentState::Idle => ManagedAgentState::Idle,
            AgentState::Error => ManagedAgentState::Error,
            AgentState::Ended => ManagedAgentState::Ended,
            _ => ManagedAgentState::Unknown,
        };
        StartOutcome {
            prompt: result.prompt,
            agent: ManagedAgent {
                agent_id: agent.reference.agent_id,
                address: Some(agent.address),
                label: agent.label,
                unreachable: agent.unreachable,
                name: agent.name,
                cli: agent.cli,
                location_id: location_id(&agent.cwd),
                cwd: agent.cwd,
                machine_id: agent.reference.machine_id.clone(),
                pid: agent.pid,
                process: match agent.process {
                    wire::ProcessState::Running => ProcessState::Running,
                    wire::ProcessState::Ended => ProcessState::Ended,
                    wire::ProcessState::Unknown => ProcessState::Unknown,
                },
                cols: agent.size.map(|size| size.cols),
                rows: agent.size.map(|size| size.rows),
                created_at: agent.created_at,
                creator_machine_id: agent
                    .creator
                    .as_ref()
                    .filter(|creator| creator.machine_id != agent.reference.machine_id)
                    .map(|creator| creator.machine_id.clone()),
                creator: agent.creator.map(|creator| creator.agent_id),
                root_machine_id: (agent.root.machine_id != agent.reference.machine_id)
                    .then_some(agent.root.machine_id),
                root: agent.root.agent_id,
                yolo: agent.yolo,
                exit: agent.exit,
                session: agent.session,
                state,
                state_detail: agent.state_detail,
                said: agent.said,
                tools_state: agent.tools_state,
                tools_reason: agent.tools_reason,
                guest: agent.kind == AgentKind::Guest,
            },
        }
    });
    Message {
        message_id: message.message_id,
        message_ref: message.message_ref.map(api::message_ref),
        from: message.from,
        from_name: message.from_name,
        from_machine_id: message.from_machine_id,
        to: message.to,
        text: message.text,
        reply_to: message.reply_to,
        reply_to_machine_id: message.reply_to_machine_id,
        command_line_reply: false,
        call_id: message.call_id,
        result,
        at: message.at,
        delivery: message.delivery,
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

/// A start result's words, as Facade Framework's editor extension words them: the agent started, whether its
/// tools are there, and what became of its prompt, with what of it reached the terminal and, where
/// it was not delivered, why.
pub(super) fn start_result_text(outcome: &StartOutcome) -> String {
    start_result_text_at(outcome, &outcome.agent.agent_id, &outcome.prompt.message_id)
}

/// Formats a start result using the agent and prompt addresses resolved for the recipient.
fn start_result_text_at(
    outcome: &StartOutcome,
    agent_address: &str,
    prompt_address: &str,
) -> String {
    let agent = &outcome.agent;
    let mut lines = vec![format!(
        "{} ({agent_address}) has started.",
        display_name(&agent.name)
    )];
    // START-44: for a CLI that has not finished starting, the agent's Error says why.
    let not_ready =
        agent.state_detail.as_ref().and_then(|detail| detail.reason) == Some(StateReason::NotReady);
    match (agent.tools_state, agent.tools_reason) {
        (ToolsState::Connecting, _) => {
            lines.push("Its Facade Framework tools are still connecting.".into())
        }
        (ToolsState::Unavailable, Some(reason)) if !not_ready => lines.push(format!(
            "Its Facade Framework tools are unavailable: {}.",
            agent
                .state_detail
                .as_ref()
                .filter(|detail| detail.reason == Some(StateReason::ToolsUnavailable))
                .and_then(|detail| detail.text.as_deref())
                .unwrap_or_else(|| reason.words())
        )),
        (ToolsState::Unavailable | ToolsState::NotInjected, _) => {
            lines.push("Its Facade Framework tools are unavailable.".into())
        }
        _ => {}
    }
    let delivery = &outcome.prompt.delivery;
    let untouched =
        delivery.text_written == TextWritten::None && delivery.enter_written == Some(false);
    match delivery.status {
        DeliveryStatus::Success
            if delivery.delivered_via == Some(DeliveredVia::ReadByRecipient) =>
        {
            lines.push(format!(
                "Your prompt {prompt_address} was read by the recipient through read_messages."
            ));
            if !untouched {
                lines.push(input_words(delivery, false));
            }
        }
        DeliveryStatus::Success => {
            lines.push(format!("Your prompt {prompt_address} was delivered."))
        }
        _ => {
            lines.push(match untouched {
                true => format!(
                    "Your prompt {prompt_address} could not be delivered. {}",
                    input_words(delivery, true)
                ),
                false => format!(
                    "Delivery of your prompt {prompt_address} could not be confirmed. {}",
                    input_words(delivery, true)
                ),
            });
            let mut why = delivery.failure_reason(agent_address);
            if !why.starts_with(agent_address) {
                let mut letters = why.chars();
                why = letters
                    .next()
                    .map(|first| first.to_uppercase().chain(letters).collect::<String>())
                    .unwrap_or_default();
            }
            why.push('.');
            lines.push(why);
            let detail = agent.state_detail.as_ref();
            if agent.process == ProcessState::Ended || agent.exit.is_some() {
                let exit = agent.exit.as_ref().map_or_else(
                    || "ended. Its exit status is unavailable".into(),
                    |exit| exit_words(exit, detail.and_then(|detail| detail.how)),
                );
                lines.push(format!("The agent {exit}."));
                lines.push(match &agent.session {
                    Some(session) => format!(
                        "Facade Framework recorded session {}. Use the CLI command `facade resume` \
                         to check this session before starting a new agent.",
                        display_name(session)
                    ),
                    None => {
                        "Facade Framework has no recorded session to resume. Use `read_screen` \
                             to inspect its terminal before starting a new agent."
                            .into()
                    }
                });
            } else if agent.state == ManagedAgentState::Error {
                let error = error_words(detail, agent.tools_reason);
                lines.push(format!(
                    "The agent {error}. Use `read_screen` to inspect its terminal."
                ));
            } else if agent.state == ManagedAgentState::WaitingForYou
                && let Some(wait) = detail
                    .and_then(|detail| detail.kind)
                    .and_then(|kind| kind.waiting_for())
            {
                lines.push(format!("The agent is waiting for {wait}. {ANSWER_WAIT}"));
            }
        }
    }
    lines.join("\n")
}

/// What of a message reached the terminal, then what to check: before sending it again, or, after
/// it was delivered, for input left over.
fn input_words(delivery: &Delivery, before_retry: bool) -> String {
    if delivery.text_written == TextWritten::None && delivery.enter_written == Some(false) {
        return "Nothing was entered in the terminal.".into();
    }
    let (text, submitted) = input_facts(delivery);
    let check = if before_retry {
        "Check the recipient's terminal before resending."
    } else {
        "Check the recipient's terminal for leftover input."
    };
    format!("{text} {submitted} {check}")
}

#[cfg(test)]
mod tests {
    use facade_base::model::agent::{StateDetail, ToolsReason};
    use facade_base::model::message::{DeliveryFailure, PromptOutcome};
    use facade_base::process::ProcessExit;

    use super::*;

    /// A result shows `🔔`, its first line and its own number, then the rest: no sender's header
    /// and no reply. Its words say the agent started, whether its tools are there, and what became
    /// of its prompt: passed on, through a read, or not delivered with what reached the terminal
    /// and why.
    #[test]
    fn a_result_shows_under_a_bell_and_words_what_became_of_the_prompt() {
        let agent: ManagedAgent = serde_json::from_value(serde_json::json!({
            "agent_id": "a5", "name": "helper", "cli": "claude", "cwd": "/w",
            "machine_id": "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
            "location_id": "loc-1", "pid": 7, "process": "running",
            "cols": 80, "rows": 24, "created_at": "2026-11-11T00:00:00.000Z", "root": "a5",
            "yolo": true, "state": "idle", "tools_state": "available",
        }))
        .unwrap();
        let delivery = |status, reason, text_written, enter_written, delivered_via| Delivery {
            status,
            reason,
            seen: None,
            text_written,
            enter_written,
            deadline: None,
            delivered_via,
            delivered_at: None,
        };
        let outcome = |agent: &ManagedAgent, delivery: Delivery| StartOutcome {
            agent: agent.clone(),
            prompt: PromptOutcome {
                message_id: "m42".into(),
                delivery,
            },
        };
        let words = |agent: &ManagedAgent, delivery| start_result_text(&outcome(agent, delivery));
        let typed = delivery(
            DeliveryStatus::Success,
            None,
            TextWritten::Full,
            Some(true),
            Some(DeliveredVia::TypedIntoInput),
        );
        assert_eq!(
            words(&agent, typed.clone()),
            "helper (a5) has started.\nYour prompt m42 was delivered."
        );
        let read = delivery(
            DeliveryStatus::Success,
            None,
            TextWritten::None,
            Some(false),
            Some(DeliveredVia::ReadByRecipient),
        );
        assert_eq!(
            words(&agent, read),
            "helper (a5) has started.\nYour prompt m42 was read by the recipient through \
             read_messages."
        );
        let read_while_typed = delivery(
            DeliveryStatus::Success,
            None,
            TextWritten::Unknown,
            None,
            Some(DeliveredVia::ReadByRecipient),
        );
        assert_eq!(
            words(&agent, read_while_typed),
            "helper (a5) has started.\nYour prompt m42 was read by the recipient through \
             read_messages.\n\
             How much text was entered is unknown. Whether the submission key was pressed is \
             unknown. Check the recipient's terminal for leftover input."
        );
        let ended = delivery(
            DeliveryStatus::Failure,
            Some(DeliveryFailure::Ended),
            TextWritten::None,
            Some(false),
            None,
        );
        assert_eq!(
            words(&agent, ended.clone()),
            "helper (a5) has started.\nYour prompt m42 could not be delivered. Nothing \
             was entered in the terminal.\n\
             a5 ended before the message was delivered."
        );
        assert_eq!(
            start_result_text_at(&outcome(&agent, ended.clone()), "a5@devbox", "m42@devbox"),
            "helper (a5@devbox) has started.\nYour prompt m42@devbox could not be delivered. \
             Nothing was entered in the terminal.\na5@devbox ended before the message was delivered."
        );
        let ended_agent = ManagedAgent {
            process: ProcessState::Ended,
            state: ManagedAgentState::Ended,
            ..agent.clone()
        };
        assert!(words(&ended_agent, ended.clone()).ends_with(
            "The agent ended. Its exit status is unavailable.\n\
             Facade Framework has no recorded session to resume. Use `read_screen` to inspect its \
             terminal before starting a new agent."
        ));
        let ended_with_session = ManagedAgent {
            exit: Some(ProcessExit {
                code: Some(7),
                signal: None,
                reason: None,
                at: agent.created_at.clone(),
            }),
            session: Some("recorded-session".into()),
            ..ended_agent
        };
        assert!(words(&ended_with_session, ended).ends_with(
            "The agent ended with exit code 7.\n\
             Facade Framework recorded session recorded-session. Use the CLI command `facade \
             resume` to check this session before starting a new agent."
        ));
        let unconfirmed = delivery(
            DeliveryStatus::Failure,
            Some(DeliveryFailure::SubmissionUnconfirmed),
            TextWritten::Full,
            Some(false),
            None,
        );
        assert_eq!(
            words(&agent, unconfirmed),
            "helper (a5) has started.\nDelivery of your prompt m42 could not be \
             confirmed. The full message was entered. The submission key was not pressed. \
             Check the recipient's terminal before resending.\nSubmission to a5's CLI was not \
             confirmed before the deadline."
        );
        let unavailable = ManagedAgent {
            tools_state: ToolsState::Unavailable,
            tools_reason: Some(ToolsReason::NotConnected),
            ..agent.clone()
        };
        assert_eq!(
            words(&unavailable, typed.clone()).lines().nth(1),
            Some(
                "Its Facade Framework tools are unavailable: its Facade Framework tools did not \
                 connect within 30 seconds of startup."
            )
        );
        // START-44: an agent whose CLI has not finished starting says that, not its tools.
        let not_started = ManagedAgent {
            state: ManagedAgentState::Error,
            state_detail: Some(StateDetail {
                reason: Some(StateReason::NotReady),
                ..Default::default()
            }),
            ..unavailable.clone()
        };
        let not_taken = delivery(
            DeliveryStatus::Failure,
            Some(DeliveryFailure::SubmissionUnconfirmed),
            TextWritten::Full,
            Some(false),
            None,
        );
        let text = words(&not_started, not_taken);
        assert_eq!(
            text.lines().nth(1),
            Some("Its Facade Framework tools are unavailable.")
        );
        assert!(text.ends_with(
            "The agent is in Error: its CLI's activity could not be determined within 30 \
             seconds of startup. Use `read_screen` to inspect its terminal."
        ));
    }
}
