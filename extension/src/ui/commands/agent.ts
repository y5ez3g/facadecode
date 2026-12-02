/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import { clauseOf, messageOf } from '../../base/errors';
import { invalid } from '../../core/errors';
import { normalizeName } from '../../core/names';
import type { Agents, HumanPort, RunFacts, RunId } from '../../core/ports';
import { PanelModel } from '../model';
import { agentTarget } from '../presentation';
import { BACK, Flow } from '../pickers/stepping';

export interface FrameworkCardActions {
	open(run: RunId): Promise<boolean>;
	stop(run: RunId): Promise<void>;
	setPinned(run: RunId, pinned: boolean): Promise<void>;
	rename(run: RunId, name: string): Promise<void>;
}

/**
 * The run a command is about (UX-3.1, 3.2): the one named by `{run_id}` - a card's menu gives it - or, given nothing, the selected
 * run where the command is in the Command Palette (`palette`); a context-only command never substitutes it. Undefined where that run is not this window's now: a stale target does nothing.
 * Anything else is refused, never guessed at.
 */
export function targetOf(arg: unknown, model: Pick<PanelModel, 'selectedAgent'>, agents: Pick<Agents, 'get'>, palette: boolean): RunId | undefined {
	if (arg === undefined) {
		return palette ? model.selectedAgent()?.run : undefined;
	}
	const given = arg as { run_id?: unknown } | null;
	if (!given || typeof given !== 'object' || typeof given.run_id !== 'string') {
		throw invalid('invalid_argument', 'Expected { "run_id": "<run ID>" }.');
	}
	return agents.get(given.run_id) ? given.run_id : undefined;
}

export interface AgentActionDeps {
	readonly agents: Pick<Agents, 'get'> & Pick<FrameworkCardActions, 'stop' | 'rename' | 'setPinned'>;
	readonly repeated: (run: RunId) => boolean;
	readonly notifyError: HumanPort['error'];
}

/** What one running agent's commands do (LIFECYCLE-2.1, 3.1, 3.4): each acts on that exact agent and says its own failure. */
export interface AgentActions {
	renameAgent(run: RunId): Promise<void>;
	stopAgent(run: RunId): Promise<void>;
	setPinned(run: RunId, pinned: boolean): Promise<void>;
}

/** Rename, Stop, Pin and Unpin of the agent a command names: a failure says `Could not {action} {target}: {reason}.` (UX-1.3). */
export function agentActions(deps: AgentActionDeps): AgentActions {
	const { agents } = deps;
	const failing = async (facts: RunFacts, words: (target: string, reason: string) => string, does: () => Promise<unknown>) => {
		try {
			await does();
		} catch (error) {
			const target = agentTarget({ name: facts.name, cli: facts.cli, reference: facts.address ?? '', repeated: deps.repeated(facts.id) });
			deps.notifyError(words(target, clauseOf(messageOf(error))));
		}
	};
	return {
		async renameAgent(run) {
			const facts = agents.get(run);
			if (!facts) { return; }
			const flow = new Flow();
			const typed = await flow.text({
				title: vscode.l10n.t("Rename Agent"),
				value: facts.name,
				placeholder: vscode.l10n.t("Agent name"),
				prompt: facts.address
					? vscode.l10n.t("Rename {0}, or leave blank to auto-assign", facts.address)
					: vscode.l10n.t("Enter a new name, or leave blank to auto-assign")
			});
			flow.close();
			const name = typed === undefined || typed === BACK ? undefined : normalizeName(typed);
			if (name === undefined || name === facts.name || !agents.get(run)) { return; }
			await failing(facts, (target, reason) => vscode.l10n.t("Could not rename {0}: {1}.", target, reason), () => agents.rename(run, name));
		},
		async stopAgent(run) {
			const facts = agents.get(run);
			if (facts) {
				await failing(facts, (target, reason) => vscode.l10n.t("Could not stop {0}: {1}.", target, reason), () => agents.stop(run));
			}
		},
		async setPinned(run, pinned) {
			const facts = agents.get(run);
			if (!facts || (pinned ? !facts.pinnable || facts.pin : !facts.pin)) { return; }
			await failing(facts, (target, reason) => pinned ? vscode.l10n.t("Could not pin {0}: {1}.", target, reason)
				: vscode.l10n.t("Could not unpin {0}: {1}.", target, reason), () => agents.setPinned(run, pinned));
		}
	};
}
