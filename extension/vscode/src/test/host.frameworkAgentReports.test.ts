/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import type { AgentInfo } from '../base/frameworkProtocol';
import type { RunChange } from '../core/ports';
import { TestEmitter, withModules } from './withModules';

const MACHINE = '00000000-0000-4000-8000-000000000001';

function record(agent_id: string, more: Partial<AgentInfo> = {}): AgentInfo {
	const reference = { machine_id: MACHINE, agent_id };
	return {
		reference, address: `${agent_id}@here`, type: 'managed', name: `Agent ${agent_id}`, cli: 'codex', args: [], cwd: '/work',
		process: 'running', state: 'working', created_at: new Date(0).toISOString(), started_at: new Date(0).toISOString(),
		root: reference, yolo: true, tools_state: 'available', session: `session-${agent_id}`, ...more
	};
}

suite('Facade Framework agents: one agent\'s report (VIEW-57, TAB-11)', () => {
	test('rebuilds that agent\'s card alone, the others kept as they were, and titles the tabs again only as a name, a reference or the cards change', () => {
		const vscode = {
			env: {}, workspace: {}, EventEmitter: TestEmitter,
			l10n: { t: (message: string, ...args: unknown[]) => message.replace(/\{(\d+)\}/g, (_, at: string) => String(args[Number(at)])) },
			window: { showErrorMessage: async () => undefined }
		};
		const { FrameworkAgents } = withModules({ vscode })<typeof import('../host/framework/agents')>(require.resolve('../host/framework/agents'));
		const disposal = () => ({ dispose: () => undefined });
		const workspace = { onDidChange: disposal, snapshot: () => ({ members: [], pins: [] }), reconcile: () => undefined, show: () => undefined };
		// Each time the tabs' titles are given again, and the name and reference each is given
		const titled: string[][] = [];
		const terminals = {
			onDidPinTab: disposal, onDidCloseMarkedTab: disposal,
			setLabels: (cards: readonly { readonly name: string; readonly reference: string }[]) => { titled.push(cards.map(card => `${card.name} ${card.reference}`)); },
			setReachable: () => undefined, rename: () => undefined, bind: () => undefined, openPair: () => undefined,
			reveal: async () => true, attached: async () => undefined, pin: () => undefined, spin: () => undefined
		};
		let agentsWatch!: { snapshot(view: unknown): void; change(change: unknown): void };
		const agents = new FrameworkAgents({
			link: {
				machineId: MACHINE, onDidConnect: disposal,
				watch: (_topic: string, _args: unknown, listener: typeof agentsWatch) => { agentsWatch = listener; return disposal(); },
				call: async () => ({})
			},
			workspace, terminals,
			locations: { onDidChange: disposal, snapshot: () => ({ locations: [] }) },
			onDidChangeMachineNames: disposal, machineName: () => undefined, environment: () => ({}),
			notifyError: (error: unknown) => assert.fail(String(error)), log: { event: () => undefined }
		} as never);
		const changes: RunChange[] = [];
		const listening = agents.onDidChange(change => changes.push(change));
		const report = (agent: AgentInfo) => agentsWatch.change({ kind: 'updated', agent });
		try {
			agentsWatch.snapshot({ agents: [record('a1'), record('a2')], machines: [] });
			const other = agents.get(`${MACHINE}/a2`);
			titled.length = 0;
			changes.length = 0;
			report(record('a1', { state: 'idle' }));
			report(record('a1', { state: 'idle', title: 'OC | Step 2' }));
			const reports = [changes.splice(0).map(change => change.kind), titled.splice(0), agents.get(`${MACHINE}/a2`) === other];
			report(record('a1', { state: 'idle', title: 'OC | Step 2', name: 'Reviewer' }));
			// Its machine renamed: the reference alone changes
			report(record('a2', { address: 'a2@there' }));
			report(record('a3'));
			assert.deepStrictEqual([reports, changes.map(change => [change.run, change.kind]), titled, agents.get(`${MACHINE}/a2`) === other], [
				[['reported', 'reported'], [], true],
				[[`${MACHINE}/a1`, 'renamed'], [`${MACHINE}/a2`, 'reported'], [`${MACHINE}/a3`, 'added']],
				[['Reviewer a1@here', 'Agent a2 a2@here'], ['Reviewer a1@here', 'Agent a2 a2@there'], ['Reviewer a1@here', 'Agent a2 a2@there', 'Agent a3 a3@here']],
				false
			]);
		} finally {
			listening.dispose();
			agents.dispose();
		}
	});
});
