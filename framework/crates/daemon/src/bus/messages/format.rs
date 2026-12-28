//! Converts between stored messages and the public format, using addresses as they appear on this
//! machine.

use facade_base::address as addresses;
use facade_base::api_v1::daemon as wire;
use facade_base::model::agent::{AgentKind, AgentState, ManagedAgent, ManagedAgentState};
use facade_base::model::error::ErrorBody;
use facade_base::model::machine::{MachineIdentity, location_id};
use facade_base::model::message::{
    Message, MessageRef, StartOutcome, sender_role_label, start_result_text_at,
};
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
            from: if message.from == "human" {
                "command_line".into()
            } else {
                message.from
            },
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
                windows: Vec::new(),
                location_source_window: None,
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
        from_window: None,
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
