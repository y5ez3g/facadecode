/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import { EventEmitter } from 'events';
import * as fs from 'fs';
import type { AgentInfo } from '../base/frameworkProtocol';
import type { FrameworkPin } from '../core/ports';
import { tempDir } from './util';
import { TestEmitter, withModules } from './withModules';

const MACHINE = '00000000-0000-4000-8000-000000000001';
const REFERENCE = { machine_id: MACHINE, agent_id: 'a7' };
const RUN = `${MACHINE}/a7`;

suite('Facade Framework agents: Pins and native tab pins (AGENT-17)', () => {
	test('WIN-21 stops the roster, its descendants or Auto in one batch and can keep every agent running', async () => {
		const temp = tempDir('fc-window-close-');
		const disposal = () => ({ dispose: () => undefined });
		const modules = withModules({ vscode: { EventEmitter: TestEmitter, env: {}, l10n: { t: (text: string) => text } } });
		const { FrameworkWorkspace } = modules<typeof import('../host/framework/workspace')>(require.resolve('../host/framework/workspace'));
		const { FrameworkAgents } = modules<typeof import('../host/framework/agents')>(require.resolve('../host/framework/agents'));
		const log = { event: (message: string) => assert.fail(message) };
		const workspace = new FrameworkWorkspace(temp.dir, {}, log);
		const stamp = new Date(0).toISOString();
		const record = (id: string, machine = MACHINE, creator?: AgentInfo['reference']): AgentInfo => ({
			reference: { machine_id: machine, agent_id: id }, root: REFERENCE, creator, address: id + '@' + machine, type: 'managed',
			name: id, cli: 'codex', cwd: '/work', args: [], process: 'running', state: 'idle', created_at: stamp,
			started_at: stamp, yolo: true, tools_state: 'available'
		});
		const top = record('a7');
		const child = record('a8', MACHINE, top.reference);
		const grandchild = record('a1', 'peer', child.reference);
		const outside = record('a9');
		workspace.show(top.reference);
		const stopped: unknown[] = [];
		const agents = new FrameworkAgents({
			link: { machineId: MACHINE, onDidConnect: disposal,
				watch: (_topic: string, _: unknown, listener: { snapshot(view: unknown): void }) => {
					listener.snapshot({ agents: [grandchild, child, outside, top], machines: [] });
					return disposal();
				},
				stopOnClose: async (args: unknown) => { stopped.push(args); } },
			workspace, terminals: { onDidRequestRename: disposal, onDidPinTab: disposal, onDidCloseMarkedTab: disposal, setLabels: () => undefined },
			locations: { onDidChange: disposal }, onDidChangeMachineNames: disposal, machineName: () => undefined,
			environment: () => ({}), notifyError: assert.fail, log, shownInThisWorkspace: (card: { name: string }) => card.name === outside.name
		} as never);
		try {
			for (const [value, targets] of [
				['workspaceanddescendants', [top.reference, child.reference, grandchild.reference]],
				['workspace', [top.reference]], ['auto', [outside.reference]], ['none', []]
			] as const) {
				await agents.stopOnClose(value);
				assert.deepStrictEqual(stopped.splice(0), targets.length ? [{ selection: { kind: 'targets', targets } }] : [], value);
			}
		} finally {
			agents.dispose();
			workspace.dispose();
			temp.remove();
		}
	});

	test('START-65: a start and a resume outside the Windows desktop warn with the reason\'s two sentences, and say nothing without one', async () => {
		const temp = tempDir('fc-outside-desktop-');
		const disposal = () => ({ dispose: () => undefined });
		const modules = withModules({ vscode: { EventEmitter: TestEmitter, env: {}, l10n: {
			t: (text: string, ...values: unknown[]) => text.replace(/\{(\d)\}/g, (_, at) => String(values[Number(at)]))
		} } });
		const { FrameworkWorkspace } = modules<typeof import('../host/framework/workspace')>(require.resolve('../host/framework/workspace'));
		const { FrameworkAgents } = modules<typeof import('../host/framework/agents')>(require.resolve('../host/framework/agents'));
		const log = { event: () => undefined };
		const workspace = new FrameworkWorkspace(temp.dir, {}, log);
		const record = { reference: REFERENCE, address: 'a7@gpu', type: 'managed', name: 'a7', cli: 'codex', cwd: '/work', args: [], process: 'running' };
		let reason: string | undefined;
		const warnings: string[] = [];
		const agents = new FrameworkAgents({
			link: {
				machineId: MACHINE, onDidConnect: disposal, watch: disposal,
				call: async () => ({ agent: record, outside_desktop: reason })
			},
			workspace,
			terminals: {
				onDidRequestRename: disposal, onDidPinTab: disposal, onDidCloseMarkedTab: disposal, setLabels: () => undefined,
				setReachable: () => undefined, rename: () => undefined, bind: () => undefined, spin: () => undefined, pin: () => undefined,
				openPair: () => undefined, reveal: async () => true, attached: async () => undefined, isOpen: () => false
			},
			locations: { onDidChange: disposal, snapshot: () => ({ locations: [] }) },
			onDidChangeMachineNames: disposal, machineName: () => undefined, environment: () => ({}),
			// The tab of the started agent is none of this test's: its failure to open is ignored
			notifyError: () => undefined, notifyWarning: (text: string) => { warnings.push(text); }, log
		} as never);
		const unavailable = 'Some CLI programs or saved sign-ins may be unavailable.';
		const said: Record<string, string[]> = {
			signed_out: [
				`Facade Framework on gpu started while the Windows account running it was not signed in to the desktop. ${unavailable}`,
				'Please sign in to the Windows desktop on gpu using the account running Facade Framework. After the running agents on gpu end, Facade Framework will try to use the desktop session on its next start.'
			],
			task_failed: [
				`Facade Framework on gpu could not start in the Windows desktop session. ${unavailable}`,
				'Check framework/logs/daemon.log in the Facade Framework home on gpu for details.'
			]
		};
		try {
			for (const each of ['signed_out', 'task_failed', 'a_later_reason', undefined]) {
				reason = each;
				await agents.start({ cli: 'codex', folder: '/work' } as never, () => undefined);
				assert.deepStrictEqual(warnings.splice(0), said[each ?? ''] ?? [], `start ${each}`);
				await agents.resume({ target: { kind: 'agent', reference: REFERENCE }, machine_id: MACHINE, folder: '/work' } as never);
				assert.deepStrictEqual(warnings.splice(0), said[each ?? ''] ?? [], `resume ${each}`);
			}
		} finally {
			agents.dispose();
			workspace.dispose();
			temp.remove();
		}
	});

	for (const action of ['stop', 'restore'] as const) {
		const behavior = action === 'stop' ? 'AGENT-13: Stop removes a Pin just saved by another window'
			: 'AGENT-23: restoration skips a session unpinned by another window during inspection';
		test(behavior + ', even before the roster watcher fires', async () => {
			const temp = tempDir('fc-shared-pin-action-');
			const disposal = () => ({ dispose: () => undefined });
			const modules = withModules({
				vscode: { EventEmitter: TestEmitter, env: {}, l10n: { t: (message: string) => message } },
				fs: { ...fs, watch: () => Object.assign(new EventEmitter(), { close() {} }) }
			});
			const { FrameworkWorkspace } = modules<typeof import('../host/framework/workspace')>(require.resolve('../host/framework/workspace'));
			const { FrameworkAgents } = modules<typeof import('../host/framework/agents')>(require.resolve('../host/framework/agents'));
			const log = { event: (message: string) => assert.fail(message) };
			const workspace = new FrameworkWorkspace(temp.dir, {}, log);
			const other = new FrameworkWorkspace(temp.dir, {}, log);
			const pin: FrameworkPin = { id: 'saved-pin', agent: REFERENCE.agent_id, machine_id: MACHINE, name: 'Ada', cwd: '/work', location: '/work',
				conversation: { environment: 'local', cli: 'codex', sessionId: 'session-1' } };
			const at = new Date(0).toISOString();
			const record: AgentInfo = { reference: REFERENCE, root: REFERENCE, address: 'a7@here', type: 'managed', name: pin.name, cli: 'codex',
				cwd: pin.cwd, args: [], session: 'session-1', process: 'running', state: 'idle', created_at: at, started_at: at, yolo: true, tools_state: 'available' };
			const calls: string[] = [];
			const agents = new FrameworkAgents({
				link: { machineId: MACHINE, onDidConnect: disposal,
					watch: (_topic: string, _: unknown, listener: { snapshot(view: unknown): void }) => {
						listener.snapshot({ agents: action === 'stop' ? [record] : [], machines: [] });
						return disposal();
					},
					call: async (op: string) => {
						calls.push(op);
						if (op === 'agent.stop') { other.savePin(pin); return { items: [{ status: 'stopped' }] }; }
						if (op === 'agent.inspect') {
							other.removePin(pin.id);
							return { agent: { ...record, process: 'ended', state: 'ended' } };
						}
						assert.strictEqual(op, 'agent.resume');
						return { agent: record };
					} },
				workspace, terminals: { onDidRequestRename: disposal, onDidPinTab: disposal, onDidCloseMarkedTab: disposal,
					setLabels: () => undefined, pinnedOpened: () => undefined },
				locations: { onDidChange: disposal }, onDidChangeMachineNames: disposal, machineName: () => undefined,
				environment: () => ({}), notifyError: assert.fail, log
			} as never);
			try {
				if (action === 'stop') {
					await agents.stop(RUN);
					assert.deepStrictEqual(calls, ['agent.stop']);
				} else {
					workspace.savePin(pin);
					await agents.restorePins();
					assert.deepStrictEqual(calls, ['agent.inspect']);
				}
				// Open again to read the durable roster independently of either window's missed watch.
				const reopened = new FrameworkWorkspace(temp.dir, {}, log);
				try { assert.deepStrictEqual(reopened.snapshot().pins, []); }
				finally { reopened.dispose(); }
			} finally {
				agents.dispose();
				other.dispose();
				workspace.dispose();
				temp.remove();
			}
		});
	}

	test('a Pin from either surface saves and updates the other; a marked close Unpins; a Pin or Unpin that cannot be saved is undone and said', async () => {
		const record: AgentInfo = {
			reference: REFERENCE, address: 'a7@here', type: 'managed', name: 'Fixture', cli: 'codex', args: [], cwd: '/work',
			process: 'running', state: 'idle', created_at: new Date(0).toISOString(), started_at: new Date(0).toISOString(),
			root: REFERENCE, yolo: true, tools_state: 'available', session: 'session-1'
		};
		const errors: string[] = [];
		const vscode = {
			env: {}, workspace: {}, EventEmitter: TestEmitter,
			l10n: { t: (message: string, ...args: unknown[]) => message.replace(/\{(\d+)\}/g, (_, at: string) => String(args[Number(at)])) },
			window: { showErrorMessage: async (message: string) => { errors.push(message); return undefined; } }
		};
		const { FrameworkAgents } = withModules({ vscode })<typeof import('../host/framework/agents')>(require.resolve('../host/framework/agents'));
		const disposal = () => ({ dispose: () => undefined });
		let pins: FrameworkPin[] = [];
		let failSave: Error | undefined;
		const rosterChanged = new TestEmitter<void>();
		const workspace = {
			onDidChange: rosterChanged.event,
			snapshot: () => ({ members: [REFERENCE], pins }),
			reconcile: () => undefined,
			show: () => undefined,
			savePin(pin: FrameworkPin) {
				if (failSave) { throw failSave; }
				pins = [...pins, pin];
				rosterChanged.fire();
				return pin;
			},
			removePin(id: string) {
				if (failSave) { throw failSave; }
				pins = pins.filter(pin => pin.id !== id);
				rosterChanged.fire();
			}
		};
		const nativePins = new TestEmitter<{ readonly run: string; readonly pinned: boolean }>();
		const markedCloses = new TestEmitter<string>();
		const effects: unknown[][] = [];
		let open = true;
		const terminals = {
			onDidRequestRename: disposal, onDidPinTab: nativePins.event, onDidCloseMarkedTab: markedCloses.event,
			setLabels: () => undefined, setReachable: () => undefined, rename: () => undefined, bind: () => undefined,
			openPair: (facts: { readonly run: string; readonly pinned?: true }) => effects.push(['openPair', facts.run, !!facts.pinned]),
			reveal: async (run: string) => { effects.push(['reveal', run]); return true; },
			attached: async () => undefined,
			isOpen: () => open,
			pin: (run: string, pinned: boolean) => effects.push(['mark', run, pinned]),
			spin: () => undefined
		};
		let agentsWatch!: { snapshot(view: unknown): void };
		const agents = new FrameworkAgents({
			link: {
				machineId: MACHINE, onDidConnect: disposal,
				watch: (_topic: string, _args: unknown, listener: typeof agentsWatch) => { agentsWatch = listener; return disposal(); },
				call: async (operation: string) => {
					assert.strictEqual(operation, 'agent.inspect');
					return { agent: record };
				}
			},
			workspace, terminals,
			locations: { onDidChange: disposal, snapshot: () => ({ locations: [] }) },
			onDidChangeMachineNames: disposal, machineName: () => undefined, environment: () => ({}),
			notifyError: (error: unknown) => assert.fail(String(error)), log: { event: () => undefined }
		} as never);
		try {
			agentsWatch.snapshot({ agents: [record], machines: [] });
			assert.ok(await agents.open(RUN));
			assert.deepStrictEqual(effects.splice(0), [['openPair', RUN, false], ['reveal', RUN]]);
			const pinned = () => !!agents.get(RUN)?.pin;

			// The tab's native pin saves the Pin, and its unpin removes it; the tab already shows them
			nativePins.fire({ run: RUN, pinned: true });
			assert.ok(pinned());
			nativePins.fire({ run: RUN, pinned: false });
			assert.ok(!pinned());
			assert.deepStrictEqual(effects.splice(0), [['mark', RUN, true], ['mark', RUN, false]]);

			// The person's Pin from its card: saved, its tab shown as a click on the card shows it, and marked
			await agents.setPinned(RUN, true);
			assert.ok(pinned());
			assert.deepStrictEqual(effects.splice(0), [['mark', RUN, true], ['reveal', RUN]]);

			// The person's close of the tab showing its mark Unpins
			markedCloses.fire(RUN);
			assert.ok(!pinned());
			assert.deepStrictEqual(effects.splice(0), [['mark', RUN, false]]);

			// An Unpin of a hidden agent keeps it hidden; a Pin opens it
			open = false;
			await agents.setPinned(RUN, true);
			await agents.setPinned(RUN, false);
			assert.deepStrictEqual(effects.splice(0), [['mark', RUN, true], ['reveal', RUN], ['mark', RUN, false]]);

			// A native pin that cannot be saved is undone on the tab, and the person is told
			failSave = new Error('the disk is full');
			nativePins.fire({ run: RUN, pinned: true });
			assert.ok(!pinned());
			assert.deepStrictEqual(effects.splice(0), [['mark', RUN, false]]);
			assert.deepStrictEqual(errors.splice(0), ['Facade Code could not pin Fixture: the disk is full. Please resolve the issue and try again.']);

			// An Unpin that cannot be saved keeps the Pin - by the tab's native unpin, its mark put back; by a close of the tab showing
			// its mark, the tab opened again pinned - and the person is told
			failSave = undefined;
			nativePins.fire({ run: RUN, pinned: true });
			effects.splice(0);
			failSave = new Error('the disk is full');
			nativePins.fire({ run: RUN, pinned: false });
			assert.ok(pinned());
			assert.deepStrictEqual(effects.splice(0), [['mark', RUN, true]]);
			markedCloses.fire(RUN);
			assert.ok(pinned());
			assert.deepStrictEqual(effects.splice(0), [['mark', RUN, true], ['reveal', RUN]]);
			assert.deepStrictEqual(errors, ['Facade Code could not unpin Fixture: the disk is full. Please resolve the issue and try again.', 'Facade Code could not unpin Fixture: the disk is full. Please resolve the issue and try again.']);
		} finally {
			agents.dispose();
		}
	});
});
