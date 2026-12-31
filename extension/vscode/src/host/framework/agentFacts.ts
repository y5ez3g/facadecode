/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import type { AgentRef, DaemonOperations } from '../../base/frameworkProtocol';
import type { FrameworkPin, RunFacts, RunId } from '../../core/ports';

type AgentInfo = DaemonOperations['agent.inspect']['result']['agent'];

export function agentKey(ref: AgentRef): RunId {
	return `${ref.machine_id}/${ref.agent_id}`;
}

export function referenceOf(agent: AgentRef): AgentRef {
	return { machine_id: agent.machine_id, agent_id: agent.agent_id };
}

export function referenceOfPin(pin: FrameworkPin): AgentRef {
	return { machine_id: pin.machine_id, agent_id: pin.agent };
}

interface AgentPresentation {
	readonly local: boolean;
	readonly machine?: string;
	readonly disconnected: boolean;
	readonly pin?: FrameworkPin;
}

/** A managed agent's facts (VIEW-9): Facade Framework's record as it reports it. Only the card turns a state, its detail and what was sent into words. */
export function agentFacts(info: AgentInfo, view: AgentPresentation): RunFacts {
	const { reference } = info;
	// The CLI's own name for its session, from the agents watch (VIEW-33, DAPI-17)
	const sessionName = info.session_name?.trim();
	return {
		id: agentKey(reference),
		framework: {
			reference, state: info.state, local: view.local,
			...(info.state_detail ? { detail: info.state_detail } : {}),
			...(view.machine !== undefined ? { machine: view.machine } : {})
		},
		alias: reference.agent_id,
		address: info.address,
		name: info.name,
		cli: info.cli,
		location: `${reference.machine_id}:${info.cwd}`,
		cwd: info.cwd,
		createdAt: Date.parse(info.created_at),
		startedAt: Date.parse(info.started_at),
		disconnected: view.disconnected,
		pinnable: true,
		...(info.title !== undefined ? { title: info.title } : {}),
		...(sessionName ? { sessionName } : {}),
		...(info.said ? { said: info.said } : {}),
		...(view.pin !== undefined ? { pin: view.pin.id } : {})
	};
}
