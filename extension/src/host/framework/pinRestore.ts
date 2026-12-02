/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import type { DaemonOperations, DaemonTopics } from '../../base/frameworkProtocol';
import type { FrameworkPin } from '../../core/ports';

type AgentInfo = DaemonOperations['agent.inspect']['result']['agent'];
type AgentRemoval = Extract<DaemonTopics['agents']['change'], { kind: 'removed' }>['cause'];
type PinRecord = { readonly agent: AgentInfo } | { readonly removal: AgentRemoval };

export interface PinRestoreDeps {
	/** Whether the workspace still has this Pin for this agent, including edits its watcher has yet to deliver. */
	isCurrent(pin: FrameworkPin): boolean;
	/** Returns the running machine's record or a confirmed reason for removal. */
	lookup(pin: FrameworkPin): Promise<PinRecord>;
	resumeExisting(agent: AgentInfo): Promise<AgentInfo>;
	resumeSession(pin: FrameworkPin): Promise<AgentInfo>;
	restart(pin: FrameworkPin): Promise<AgentInfo>;
	opened(pin: FrameworkPin, agent: AgentInfo): Promise<void>;
	removed(pin: FrameworkPin): void;
	expired(pin: FrameworkPin): void;
	failed(pin: FrameworkPin, error: unknown): void;
	isMissingSession(error: unknown): boolean;
	/** The running managed agent of the watch with the Pin's machine, CLI and session, if any (AGENT-25 case 2). */
	runningWithSession(pin: FrameworkPin): AgentInfo | undefined;
	/** Resolves after the next connection's first `agents` snapshot; rejects once the window's agents are disposed. */
	reconnected(): Promise<void>;
	/** Whether a failed call may have run: no answer in time, or the connection closed - not a refusal. */
	isUncertain(error: unknown): boolean;
}

/** Restore Pins in saved order, once each, using the running machine's facts (AGENT-24). */
export async function restoreFrameworkPins(pins: readonly FrameworkPin[], deps: PinRestoreDeps): Promise<void> {
	for (const pin of pins) {
		let result: PinRecord;
		try {
			result = await deps.lookup(pin);
		} catch (error) {
			deps.failed(pin, error);
			continue;
		}
		if ('removal' in result && result.removal === 'removed') {
			deps.removed(pin);
			continue;
		}
		let record: AgentInfo | undefined;
		try {
			const agent = 'agent' in result ? result.agent : undefined;
			if (agent?.process === 'running') {
				record = agent;
			} else if (pin.restartAttempt) {
				record = await deps.restart(pin);
			} else if (agent?.session) {
				const sessionPin = pin.conversation.sessionId ? pin : {
					...pin, conversation: { ...pin.conversation, sessionId: agent.session }
				};
				record = await resumePin(sessionPin, () => deps.resumeExisting(agent), deps);
			} else if (pin.conversation.sessionId) {
				record = await resumePin(pin, () => deps.resumeSession(pin), deps);
			} else {
				record = await deps.restart(pin);
			}
		} catch (error) {
			if (deps.isMissingSession(error)) {
				deps.expired(pin);
			} else {
				deps.failed(pin, error);
			}
			continue;
		}
		try {
			if (record) { await deps.opened(pin, record); }
		} catch (error) {
			deps.failed(pin, error);
		}
	}
}

/** Reconcile a lost resume reply against the next agents snapshot (AGENT-25). */
async function resumePin(pin: FrameworkPin, resume: () => Promise<AgentInfo>, deps: PinRestoreDeps): Promise<AgentInfo | undefined> {
	// AGENT-23: another window may have removed this Pin during inspection or while the connection came back.
	if (!deps.isCurrent(pin)) { return undefined; }
	const running = deps.runningWithSession(pin);
	if (running) { return running; }
	try {
		return await resume();
	} catch (error) {
		if (!deps.isUncertain(error)) { throw error; }
	}
	await deps.reconnected();
	if (!deps.isCurrent(pin)) { return undefined; }
	return deps.runningWithSession(pin) ?? resume();
}
