/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import type { AgentRef, DaemonOperations } from '../../base/frameworkProtocol';
import type { FacadeResult, FrameworkPin, RunFacts, RunId, SaidSource } from '../../core/ports';

type AgentInfo = DaemonOperations['agent.inspect']['result']['agent'];
const CARD_STATES = new Set<AgentInfo['state']>([
	'starting', 'working', 'waiting_for_you', 'just_done', 'idle', 'error', 'ended', 'unknown'
]);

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
	readonly member: boolean;
	readonly machine?: string;
	readonly disconnected: boolean;
	readonly pin?: FrameworkPin;
}

/** Reads the opening clause of the Framework's result, as stored on one line in `said` (COLLABORATION-2.2). */
function facadeResult(text: string): FacadeResult {
	const result = text.replace(/^🔔\s+(?:Facade \(cannot reply\) · )?/u, '');
	const failed = /^Message \S+ to (\S+) failed\./.exec(result);
	if (failed) { return { kind: 'sendFailed', recipient: failed[1] }; }
	const notice = /^(.+?) \(a\d+(?:@[^\s()]+)?\)(.*)/.exec(result);
	if (!notice) { return { kind: 'other' }; }
	const agent = notice[1];
	const report = notice[2].trimStart();
	const waiting = /^, which you started, waits for (permission|an answer to its question|someone to sign in|the person)\./.exec(report);
	if (waiting) {
		const need = waiting[1] === 'permission' ? 'permission' : waiting[1] === 'an answer to its question' ? 'input'
			: waiting[1] === 'someone to sign in' ? 'sign-in' : 'attention';
		return { kind: 'requires', agent, need };
	}
	if (report.startsWith('has started.')) { return { kind: 'started', agent }; }
	if (report.startsWith('is in Error because its Facade tools are unavailable:')) { return { kind: 'toolsUnavailable', agent }; }
	if (/^(?:reported an error:|is in Error\b)/.test(report)) { return { kind: 'error', agent }; }
	const ending = /^(was stopped|crashed|ended)(?:\.| with (?:exit code|signal) | after its terminal closed\.)/.exec(report);
	if (ending) {
		const how = ending[1] === 'was stopped' ? 'stopped' : ending[1] === 'crashed' ? 'crashed' : 'ended';
		return { kind: 'ended', agent, how };
	}
	return { kind: 'other' };
}

function saidSource({ from, from_name, text }: NonNullable<AgentInfo['said']>): SaidSource {
	switch (from) {
		case 'human': return { kind: 'person' };
		case 'command_line': return { kind: 'commandLine' };
		case 'facade': return { kind: 'facade', result: facadeResult(text) };
		default: {
			const name = from_name?.trim();
			return { kind: 'agent', ...(name ? { name } : {}), ...(from ? { alias: from } : {}) };
		}
	}
}

/** Card facts for a managed agent (PANEL-4.1). */
/**
 * Its CLI's own name for the session, as the agents watch gives it to the editor (PANEL-1.5). Facade Framework 0.0.2 gives none: its
 * `AgentInfo` has no `session_name`, which it gives a Terminal's list and inspect alone (DAPI-17). A blank one is none.
 */
function sessionNameOf(info: AgentInfo): string | undefined {
	const name: unknown = (info as AgentInfo & { readonly session_name?: unknown }).session_name;
	return typeof name === 'string' && name.trim() ? name.trim() : undefined;
}

export function agentFacts(info: AgentInfo, view: AgentPresentation): RunFacts {
	const { reference, creator } = info;
	const { agent_id, machine_id } = reference;
	const id = agentKey(reference);
	const state = info.state !== 'online' && CARD_STATES.has(info.state) ? info.state : 'unknown';
	const detail = info.state_detail;
	const createdAt = Date.parse(info.created_at);
	const startedAt = Date.parse(info.started_at);
	return {
		id,
		framework: { reference, state, local: view.local, ...(view.machine !== undefined ? { machine: view.machine } : {}) },
		alias: agent_id,
		address: info.address,
		name: info.name,
		cli: info.cli,
		displayName: info.cli,
		command: info.cli,
		location: `${machine_id}:${info.cwd}`,
		cwd: info.cwd,
		environment: `machine:${machine_id}`,
		yolo: info.yolo,
		createdAt,
		...(Number.isFinite(startedAt) ? { startedAt } : {}),
		activity: state === 'working' ? 'working'
			: state === 'idle' || state === 'just_done' || state === 'waiting_for_you' ? 'not_working' : 'unknown',
		reporting: state === 'working' || state === 'idle' || state === 'just_done' || state === 'waiting_for_you',
		disconnected: view.disconnected,
		tools: info.tools_state,
		root: agentKey(info.root),
		origin: info.creator_kind === 'agent' || creator ? 'agent' : 'human',
		...(creator ? { creator: agentKey(creator) } : {}),
		pinnable: true,
		...(info.session ? { sessionId: info.session, resumable: true } : {}),
		...(info.title !== undefined ? { title: info.title } : {}),
		...(sessionNameOf(info) ? { sessionName: sessionNameOf(info) } : {}),
		...(info.said ? { said: info.said.text, saidSource: saidSource(info.said) } : {}),
		...(info.model !== undefined ? { model: info.model } : {}),
		...(info.effort !== undefined ? { effort: info.effort } : {}),
		...(view.pin !== undefined ? { pin: view.pin.id } : {}),
		...(view.member ? { member: true as const } : {}),
		...(state === 'waiting_for_you' ? { blocker: { kind: detail?.kind ?? 'unknown', ...(detail?.text ? { text: detail.text } : {}) } } : {}),
		...(state === 'error' && detail?.reason === 'not_ready' ? { notReady: true } : {}),
		...(info.tools_reason === 'disconnected' ? { toolsProblem: 'disconnected' } : {}),
		...(state === 'error' && detail?.text ? { error: { reason: detail.text, source: 'cli', at: Number.isFinite(startedAt) ? startedAt : createdAt } } : {})
	};
}
