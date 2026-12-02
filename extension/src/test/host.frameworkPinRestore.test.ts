/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import type { AgentInfo } from '../base/frameworkProtocol';
import type { FrameworkPin } from '../core/ports';
import { TestEmitter, withModules } from './withModules';

const MACHINE = '00000000-0000-4000-8000-000000000001';

suite('Facade Framework agents: a reload brings the pinned tabs back (LIFECYCLE-3.5)', () => {
	test('the selection moves once, to the last pinned tab, after all of them are open', async () => {
		const record = (agent: string): AgentInfo => ({
			reference: { machine_id: MACHINE, agent_id: agent }, address: `${agent}@here`, type: 'managed', name: agent, cli: 'codex', args: [],
			cwd: '/work', process: 'running', state: 'idle', created_at: new Date(0).toISOString(), started_at: new Date(0).toISOString(),
			root: { machine_id: MACHINE, agent_id: agent }, yolo: true, tools_state: 'available', session: `session-${agent}`
		});
		const pin = (agent: string): FrameworkPin => ({
			id: `pin-${agent}`, conversation: { environment: 'local', cli: 'codex', sessionId: `session-${agent}` }, location: 'local',
			cwd: '/work', name: agent, agent, machine_id: MACHINE
		});
		const vscode = {
			env: {}, workspace: {}, EventEmitter: TestEmitter,
			l10n: { t: (message: string, ...args: unknown[]) => message.replace(/\{(\d+)\}/g, (_, at: string) => String(args[Number(at)])) },
			window: { showErrorMessage: async () => undefined }
		};
		const { FrameworkAgents } = withModules({ vscode })<typeof import('../host/framework/agents')>(require.resolve('../host/framework/agents'));
		const disposal = () => ({ dispose: () => undefined });
		const pins = [pin('a1'), pin('a2'), pin('a3')];
		const workspace = {
			onDidChange: disposal,
			snapshot: () => ({ members: pins.map(each => ({ machine_id: MACHINE, agent_id: each.agent })), pins }),
			reconcile: () => undefined,
			show: () => undefined,
			restorePinsOnce: async () => ({ performed: false, failures: [] }),
			pendingLegacyPins: () => []
		};
		// What the pinned tabs' terminals were asked, in order: each opening in its turn, and the selection's move once they are open
		const steps: string[] = [];
		const terminals = {
			onDidRequestRename: disposal, onDidPinTab: disposal, onDidCloseMarkedTab: disposal,
			setLabels: () => undefined, setReachable: () => undefined, rename: () => undefined, bind: () => undefined,
			spin: () => undefined, pin: () => undefined, isOpen: () => true,
			openPair: () => undefined,
			openPinned: async (run: string) => { steps.push(`open ${run.split('/')[1]}`); },
			pinnedOpened: () => { steps.push('select the last'); },
			attached: async () => undefined
		};
		const agents = new FrameworkAgents({
			link: {
				machineId: MACHINE, onDidConnect: disposal,
				watch: (_topic: string, _args: unknown, listener: { snapshot(view: unknown): void }) => {
					listener.snapshot({ agents: [], machines: [] });
					return disposal();
				},
				call: async (operation: string, args: { readonly target: { readonly agent_id: string } }) => {
					assert.strictEqual(operation, 'agent.inspect');
					return { agent: record(args.target.agent_id) };
				}
			},
			workspace, terminals,
			locations: { onDidChange: disposal, snapshot: () => ({ locations: [] }) },
			onDidChangeMachineNames: disposal, machineName: () => undefined, environment: () => ({}),
			notifyError: (error: unknown) => assert.fail(String(error)), log: { event: () => undefined }
		} as never);
		try {
			await agents.restorePins();
			assert.deepStrictEqual(steps, ['open a1', 'open a2', 'open a3', 'select the last']);
		} finally {
			agents.dispose();
		}
	});
});
