/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import type { AgentInfo, StartArgs } from '../base/frameworkProtocol';
import type { FrameworkPin } from '../core/ports';
import { TestEmitter, withModules } from './withModules';

const MACHINE = '00000000-0000-4000-8000-000000000001';

suite('Facade Framework agents: a reload brings the pinned tabs back (TAB-36)', () => {
	test('DAPI-28: a lost Pin restart reuses its request ID and an expired restart sends nothing', async () => {
		const now = Date.now();
		const requestId = `start-${now - 5_000}-${'f'.repeat(32)}`;
		const expiredId = `start-${now - 3_600_001}-${'e'.repeat(32)}`;
		const pin = (agent: string, restartAttempt: string): FrameworkPin => ({
			id: `pin-${agent}`, agent, machine_id: MACHINE, name: agent, location: '/work', cwd: '/work',
			conversation: { environment: 'local', cli: 'codex' }, launch: { args: ['--flag'] }, restartAttempt
		});
		const fresh = pin('a1', requestId);
		const expired = pin('a2', expiredId);
		const undated = pin('a3', 'start-legacy');
		const blocked = pin('a5', requestId);
		let pins = [fresh, expired, undated, blocked];
		const record = (agent: string, running = false): AgentInfo => {
			const reference = { machine_id: MACHINE, agent_id: agent };
			const at = new Date(now).toISOString();
			return { reference, address: `${agent}@here`, type: 'managed', name: agent, cli: 'codex', args: [], cwd: '/work',
				process: running ? 'running' : 'ended', state: running ? 'idle' : 'ended', created_at: at, started_at: at,
				root: reference, yolo: true, tools_state: 'available' };
		};
		const sent: StartArgs[] = [];
		const notified: string[] = [];
		const vscode = {
			env: {}, workspace: {}, EventEmitter: TestEmitter,
			l10n: { t: (message: string, ...args: unknown[]) => message.replace(/\{(\d+)\}/g, (_, at: string) => String(args[Number(at)])) },
			window: { showErrorMessage: async (message: string) => { notified.push(message); } }
		};
		const load = withModules({ vscode });
		const { FrameworkAgents } = load<typeof import('../host/framework/agents')>(require.resolve('../host/framework/agents'));
		const { GuidedError } = load<typeof import('../base/errors')>(require.resolve('../base/errors'));
		const disposal = () => ({ dispose: () => undefined });
		const workspace = {
			onDidChange: disposal,
			snapshot: () => ({ members: [], pins }),
			hasPin: (pin: FrameworkPin) => pins.includes(pin),
			reconcile: () => undefined,
			restorePinsOnce: async (restore: () => Promise<unknown>) => ({ performed: true, failures: await restore() }),
			pendingLegacyPins: () => [],
			legacyPinMigration: () => undefined,
			beginPinRestart: (expected: FrameworkPin, id: string) => expected.restartAttempt === id,
			replacePin: (before: FrameworkPin, after: FrameworkPin) => { pins = pins.map(each => each === before ? after : each); }
		};
		const terminals = {
			onDidRequestRename: disposal, onDidPinTab: disposal, onDidCloseMarkedTab: disposal,
			setLabels: () => undefined, setReachable: () => undefined, rename: () => undefined, bind: () => undefined,
			spin: () => undefined, pin: () => undefined, isOpen: () => true, openPair: () => undefined,
			openPinned: async () => undefined, pinnedOpened: () => undefined, attached: async () => undefined
		};
		const agents = new FrameworkAgents({
			link: {
				machineId: MACHINE, onDidConnect: disposal, watch: disposal,
				call: async (operation: string, args: StartArgs & { target: { agent_id: string } }) => {
					if (operation === 'agent.inspect') {
						if (args.target.agent_id === blocked.agent) { throw new GuidedError('sign-in required', "Run 'facade machine add devbox' in a terminal."); }
						return { agent: record(args.target.agent_id) };
					}
					assert.strictEqual(operation, 'agent.start');
					sent.push(args);
					return { agent: record('a4', true) };
				}
			},
			workspace, terminals, locations: { onDidChange: disposal, snapshot: () => ({ locations: [] }) },
			onDidChangeMachineNames: disposal, machineName: () => undefined, environment: () => ({}),
			notifyError: (error: unknown) => assert.fail(String(error)), log: { event: () => undefined }
		} as never);
		try {
			await agents.restorePins();
			assert.deepStrictEqual(sent.map(args => [args.request_id, args.cli, args.folder, args.args]), [[requestId, 'codex', '/work', ['--flag']]]);
			assert.deepStrictEqual(pins.map(each => [each.agent, each.restartAttempt]), [['a4', undefined], ['a2', expiredId], ['a3', undated.restartAttempt], ['a5', requestId]]);
			assert.match(notified[0], /previous start could not be confirmed within one hour/u);
			assert.match(notified[1], /previous start could not be confirmed/u);
			assert.strictEqual(notified[2], "Facade Code could not resume pinned agent a5: sign-in required. Run 'facade machine add devbox' in a terminal.");
		} finally {
			agents.dispose();
		}
	});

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
			hasPin: (pin: FrameworkPin) => pins.includes(pin),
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
