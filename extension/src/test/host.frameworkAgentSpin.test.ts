/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import type { AgentInfo } from '../base/frameworkProtocol';
import { TestEmitter, withModules } from './withModules';

const MACHINE = '00000000-0000-4000-8000-000000000001';
const REFERENCE = { machine_id: MACHINE, agent_id: 'a7' };
const RUN = `${MACHINE}/a7`;

suite('Facade Framework agents: a busy tab spins (LIFECYCLE-2.2)', () => {
	test('an agent\'s tab spins while its card\'s dot is green, from the tab\'s opening on, and stops otherwise', async () => {
		const record: AgentInfo = {
			reference: REFERENCE, address: 'a7@here', type: 'managed', name: 'Fixture', cli: 'codex', args: [], cwd: '/work',
			process: 'running', state: 'working', created_at: new Date(0).toISOString(), started_at: new Date(0).toISOString(),
			root: REFERENCE, yolo: true, tools_state: 'available', session: 'session-1'
		};
		const vscode = {
			env: {}, workspace: {}, EventEmitter: TestEmitter,
			l10n: { t: (message: string, ...args: unknown[]) => message.replace(/\{(\d+)\}/g, (_, at: string) => String(args[Number(at)])) },
			window: { showErrorMessage: async () => undefined }
		};
		const { FrameworkAgents } = withModules({ vscode })<typeof import('../host/framework/agents')>(require.resolve('../host/framework/agents'));
		const disposal = () => ({ dispose: () => undefined });
		const workspace = {
			onDidChange: disposal, snapshot: () => ({ members: [REFERENCE], pins: [] }), reconcile: () => undefined, show: () => undefined
		};
		// What the tab shows: each turn of its spinner on or off, as it changes
		const turns: boolean[] = [];
		let spinning: boolean | undefined;
		const terminals = {
			onDidRequestRename: disposal, onDidPinTab: disposal, onDidCloseMarkedTab: disposal,
			setLabels: () => undefined, setReachable: () => undefined, rename: () => undefined, bind: () => undefined,
			openPair: () => undefined, reveal: async () => true, attached: async () => undefined, pin: () => undefined,
			spin: (run: string, busy: boolean) => {
				assert.strictEqual(run, RUN);
				if (busy !== spinning) { turns.push(busy); }
				spinning = busy;
			}
		};
		let agentsWatch!: { snapshot(view: unknown): void; change(change: unknown): void };
		const agents = new FrameworkAgents({
			link: {
				machineId: MACHINE, onDidConnect: disposal,
				watch: (_topic: string, _args: unknown, listener: typeof agentsWatch) => { agentsWatch = listener; return disposal(); },
				call: async () => ({ agent: record })
			},
			workspace, terminals,
			locations: { onDidChange: disposal, snapshot: () => ({ locations: [] }) },
			onDidChangeMachineNames: disposal, machineName: () => undefined, environment: () => ({}),
			notifyError: (error: unknown) => assert.fail(String(error)), log: { event: () => undefined }
		} as never);
		const update = (state: AgentInfo['state'], more: Partial<AgentInfo> = {}) =>
			agentsWatch.change({ kind: 'updated', agent: { ...record, state, ...more } });
		try {
			agentsWatch.snapshot({ agents: [record], machines: [] });
			assert.ok(await agents.open(RUN));
			assert.deepStrictEqual(turns.splice(0), [true], 'a tab that opens while its agent works spins at once');
			update('idle');
			update('waiting_for_you');
			update('starting');
			update('just_done');
			update('working');
			update('working', { unreachable: true });
			assert.deepStrictEqual(turns.splice(0), [false, true, false, true, false],
				'green - starting or working, reachable - spins; idle, attention, done and reconnecting do not');
		} finally {
			agents.dispose();
		}
	});
});
