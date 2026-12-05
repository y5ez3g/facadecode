/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import { messageOf } from '../base/errors';
import type { AgentInfo, AgentsChange, AgentsSnapshot, ResumeArgs, StartArgs } from '../base/frameworkProtocol';
import type { PairFacts } from '../core/ports';
import type { FrameworkUiDeps } from '../ui/commands/index';
import { waitFor } from './util';
import { TestEmitter, withModules } from './withModules';

const HERE = '00000000-0000-4000-8000-000000000001';
const GPU = '00000000-0000-4000-8000-000000000002';

/** The workspace state the window keeps New Agent's preferences in, recording each write. */
class Memento {
	readonly values = new Map<string, unknown>();
	readonly writes: string[] = [];
	get<T>(key: string): T | undefined { return this.values.get(key) as T | undefined; }
	keys(): readonly string[] { return [...this.values.keys()]; }
	update(key: string, value: unknown): Thenable<void> { this.writes.push(key); this.values.set(key, value); return Promise.resolve(); }
}

suite('Facade Framework: New Agent\'s start in this window (PICK-16, AGENT-4)', () => {
	async function launchHarness(remoteName?: string) {
		const disposal = () => ({ dispose: () => undefined });
		const progress: Array<{ title: string; ended: boolean }> = [];
		const vscode = {
			EventEmitter: TestEmitter,
			RelativePattern: class { },
			env: { appName: 'Code', remoteName },
			workspace: { name: 'shop', workspaceFolders: [], onDidChangeWorkspaceFolders: disposal,
				createFileSystemWatcher: () => ({ onDidChange: disposal, onDidCreate: disposal, onDidDelete: disposal, dispose: () => undefined }) },
			Uri: { joinPath: (base: { path: string }, ...parts: string[]) => ({ path: [base.path, ...parts].join('/') }), file: (path: string) => ({ path, toString: () => path }) },
			commands: { registerCommand: disposal },
			window: {
				showErrorMessage: async () => undefined,
				withProgress: async ({ title }: { title: string }, run: () => Promise<void>) => {
					const shown = { title, ended: false };
					progress.push(shown);
					await run();
					shown.ended = true;
				}
			},
			ProgressLocation: { Notification: 15 },
			l10n: { t: (text: string, ...args: unknown[]) => text.replace(/\{(\d+)\}/g, (_, n: string) => String(args[Number(n)])) }
		};
		// What Facade Framework answers the next `agent.start`: its agent, or its refusal
		let answer: () => AgentInfo = () => assert.fail('no start expected');
		let queuedStart: ((queued: (limit: number) => void) => Promise<AgentInfo>) | undefined;
		let tabProblem: Error | undefined;
		const sent: StartArgs[] = [];
		const resumes: ResumeArgs[] = [];
		const opened: PairFacts[] = [];
		let watch!: { snapshot(view: AgentsSnapshot): void; change(change: AgentsChange): void; ended(error: Error): void };
		const shown: AgentInfo['reference'][] = [];
		const errors: unknown[][] = [];
		const notifications: unknown[][] = [];
		const link = {
			machineId: HERE, onDidConnect: disposal, dispose: () => undefined,
			watch: (topic: string, _: unknown, listener: typeof watch) => {
				if (topic === 'agents') { watch = listener; }
				return disposal();
			},
			call: async (operation: string, args: StartArgs | ResumeArgs, queued?: (limit: number) => void) => {
				if (operation === 'location.list') { return { locations: [] }; }
				if (operation === 'agent.resume') { resumes.push(args as ResumeArgs); }
				else {
					assert.strictEqual(operation, 'agent.start');
					sent.push(args as StartArgs);
				}
				return { agent: queued && queuedStart ? await queuedStart(queued) : answer() };
			}
		};
		let panel!: FrameworkUiDeps;
		const modules: Record<string, unknown> = {
			vscode,
			'./rpc': { startDaemon: async () => undefined, errorOf: (error: unknown) => error, isConnectionError: () => false },
			'./connection': { connectFramework: async () => link },
			'../implementation': { stopLegacyAgents: async () => undefined },
			'./workspace': { openFrameworkWorkspace: () => ({
				onDidChange: disposal, snapshot: () => ({ members: [], pins: [] }), pendingLegacyPins: () => [],
				loadLocalPins: () => new Promise(() => undefined), reconcile: () => undefined,
				show: (reference: AgentInfo['reference']) => shown.push(reference), dispose: () => undefined
			}) },
			'../windowComponent': { optionalTerminalOwner: async () => undefined },
			'../terminal/terminalColours': { WindowColours: class { dispose() { } } },
			'./terminals': {
				TerminalAgentError: class extends Error { },
				FrameworkTerminals: class {
					readonly onDidActivate = disposal;
					readonly onDidRequestRename = disposal;
					readonly onDidPinTab = disposal;
					readonly onDidCloseMarkedTab = disposal;
					openPair(facts: PairFacts) { opened.push(facts); }
					bind() { }
					setLabels() { }
					setReachable() { }
					rename() { }
					spin() { }
					async reveal() {
						if (tabProblem) { throw tabProblem; }
						return true;
					}
					async attached() { }
					dispose() { }
				}
			},
			'../human': { WindowHuman: class { error(...args: unknown[]) { errors.push(args); } dispose() { } } },
			'../notify': { showNotification: async (...args: unknown[]) => { notifications.push(args); } },
			'./settings': { frameworkSettings: () => ({ register: disposal }), openSettingsOf: async () => undefined },
			'./machines': { facadeShell: () => ({}) },
			'./environment': { FacadeCommand: class { dispose() { } }, facadeInTerminals: () => undefined,
				startEnvironment: (folder?: { uri: string }) => ({ FROM: folder?.uri ?? 'window' }) },
			'../../ui/commands/index': { registerFrameworkUi: (deps: FrameworkUiDeps) => {
				panel = deps;
				return { disposables: [], shownInThisWorkspace: () => false };
			} }
		};
		const load = withModules(modules);
		const { FrameworkLocations, LaunchLocationHistory } = load<typeof import('../host/framework/catalog')>(require.resolve('../host/framework/catalog'));
		modules['./catalog'] = { LaunchLocationHistory, FrameworkLocations: class extends FrameworkLocations {
			override refresh(): Promise<void> { return Promise.resolve(); }
		} };
		const { DaemonError } = load<typeof import('../host/framework/types')>(require.resolve('../host/framework/types'));
		const { activateFramework } = load<typeof import('../host/framework/index')>(require.resolve('../host/framework/index'));
		const state = new Memento();
		const context = {
			extension: { id: 'facade.facade', packageJSON: { facadeFrameworkVersion: '1.0.0' } },
			extensionPath: '/extension', extensionUri: { path: '/extension' },
			workspaceState: state, environmentVariableCollection: {}
		};
		const stop = await activateFramework(context as never, { root: '/home/.facade', home: '/home/.facade/extension', output: { info: () => undefined } as never });
		const { pickers } = panel;
		const record = (machine: string, cwd: string, agent: string): AgentInfo => ({
			reference: { machine_id: machine, agent_id: agent }, address: `${agent}@here`, type: 'managed', name: 'Ada', cli: 'codex', args: [], cwd,
			process: 'running', state: 'idle', created_at: new Date(0).toISOString(), started_at: new Date(0).toISOString(),
			root: { machine_id: machine, agent_id: agent }, yolo: true, tools_state: 'available'
		});
		const refused = async (args: StartArgs, error: Error) => {
			answer = () => { throw error; };
			return pickers.start(args).then(() => assert.fail('the start was refused'), (thrown: unknown) => thrown);
		};
		const refusal = (message: string, reason: string) => new DaemonError(message, reason, { reason });
		return {
			pickers, state, sent, resumes, opened, shown, errors, notifications, record, refused, refusal, stop, watch, agents: panel.agents,
			progress, queueNext: (handle: typeof queuedStart) => { queuedStart = handle; },
			answerNext: (agent: AgentInfo) => { answer = () => agent; },
			failTab: (error: Error) => { tabProblem = error; }
		};
	}

	test('CALL-15: the launch progress lasts until its original start succeeds', async () => {
		const { pickers, progress, queueNext, record, stop } = await launchHarness();
		try {
			let notify!: (limit: number) => void;
			let finish!: (agent: AgentInfo) => void;
			const reply = new Promise<AgentInfo>(resolve => { finish = resolve; });
			queueNext(queued => {
				notify = queued;
				return reply;
			});
			const result = pickers.start({ cli: 'codex', size: { cols: 80, rows: 24 }, folder: '/work' });
			await waitFor(() => notify !== undefined);
			assert.strictEqual(progress.length, 0);
			notify(32);
			assert.deepStrictEqual(progress, [{
				title: 'Waiting to start: this machine is already starting 32 agents.',
				ended: false
			}]);
			finish(record(HERE, '/work', 'a1'));
			await result;
			await waitFor(() => progress[0]?.ended === true);
		} finally {
			await stop();
		}
	});

	test('PICK-23, AGENT-4: only an accepted start updates the last CLI and, for a local start, the last folder', async () => {
		const { pickers, state, sent, record, refused, refusal, stop, answerNext } = await launchHarness();
		const size = { cols: 80, rows: 24 };
		try {
			const nothing = { cli: undefined, localFolder: undefined };
			assert.deepStrictEqual(pickers.preferences.preferences(), nothing);

			// A refused start remembers nothing; one this machine's settings file refused is the settings file's, another machine's is not
			const branch = await refused({ cli: 'codex', folder: '/shop', worktree: 'feat/x', size }, refusal('branch feat/x already exists.', 'invalid_argument'));
			const settings = await refused({ cli: 'codex', folder: '/shop', size }, refusal('facade.json line 3: unexpected token.', 'configuration_invalid'));
			const remoteSettings = await refused({ cli: 'codex', folder: '/gpu', scope: { kind: 'machine', machine: 'gpu' }, size },
				refusal('facade.json line 3: unexpected token.', 'configuration_invalid'));
			assert.deepStrictEqual([branch, settings, remoteSettings].map(error => [messageOf(error), pickers.isSettingsError(error)]), [
				['branch feat/x already exists.', false], ['facade.json line 3: unexpected token.', true], ['facade.json line 3: unexpected token.', false]
			]);
			assert.deepStrictEqual([pickers.preferences.preferences(), state.writes], [nothing, []]);

			// An accepted start on another machine remembers the CLI alone.
			answerNext(record(GPU, '/gpu/work', 'a2'));
			assert.strictEqual(await pickers.start({ cli: 'muse', folder: '/gpu/work', scope: { kind: 'machine', machine: 'gpu' }, size }), `${GPU}/a2`);
			assert.deepStrictEqual(pickers.preferences.preferences(), { cli: 'muse', localFolder: undefined });
			assert.deepStrictEqual(state.writes.filter(key => key.startsWith('facade.launch.')), ['facade.launch.cli']);

			// An accepted start here: this machine's folder too, where the agent works
			answerNext(record(HERE, '/shop/sub', 'a3'));
			await pickers.start({ cli: 'codex', folder: '/shop/sub', size });
			const accepted = pickers.preferences.preferences();
			assert.deepStrictEqual(accepted, { cli: 'codex', localFolder: '/shop/sub' });

			// A later refusal changes none of them
			await refused({ cli: 'claude', folder: '/docs', size }, new Error('claude is not installed.'));
			assert.deepStrictEqual(pickers.preferences.preferences(), accepted);
			assert.deepStrictEqual(sent.map(args => [args.cli, args.folder]), [
				['codex', '/shop'], ['codex', '/shop'], ['codex', '/gpu'], ['muse', '/gpu/work'], ['codex', '/shop/sub'], ['claude', '/docs']
			]);
		} finally {
			await stop();
		}
	});

	test('AGENT-8: an accepted resume whose tab fails reports only the open failure and keeps its running card and roster entry', async () => {
		const { pickers, agents, watch, shown, errors, record, stop, answerNext, failTab } = await launchHarness();
		try {
			const agent = record(HERE, '/shop', 'a4');
			watch.snapshot({ agents: [agent], machines: [] });
			answerNext(agent);
			failTab(new Error('the terminal did not open in time.'));
			const selected = await pickers.resume({
				target: { kind: 'agent', reference: agent.reference }, machine_id: HERE,
				cli: agent.cli, folder: agent.cwd, session: 'session'
			});
			assert.strictEqual(selected, undefined);
			assert.deepStrictEqual(shown, [agent.reference]);
			assert.ok(agents.get(`${HERE}/a4`));
			assert.deepStrictEqual(errors, [['Facade Code could not open Ada: the terminal did not open in time. Please resolve the issue and try again.', { settingsFile: false }]]);
		} finally {
			await stop();
		}
	});

	test('TAB-39, TAB-40: resuming an ended agent uses its folder’s terminal environment here and sends none to a peer', async () => {
		const { pickers, resumes, record, stop, answerNext } = await launchHarness();
		try {
			for (const machine of [HERE, GPU]) {
				const agent = record(machine, '/shop/sub', 'a6');
				answerNext(agent);
				const target = { kind: 'agent' as const, reference: agent.reference };
				await pickers.resume({ target, machine_id: machine, cli: agent.cli, folder: agent.cwd, session: 'session' });
				assert.deepStrictEqual(resumes.at(-1), {
					target, size: { cols: 80, rows: 24 }, ...(machine === HERE ? { env: { FROM: agent.cwd } } : {})
				});
			}
		} finally {
			await stop();
		}
	});

	test('VIEW-51: only a normal process end tells the panel to animate its card leaving', async () => {
		const { agents, watch, record, stop } = await launchHarness();
		const agent = record(HERE, '/shop', 'a7');
		const changes: unknown[] = [];
		const listener = agents.onDidChange(change => { if (change.kind === 'removed') { changes.push(change.cause); } });
		try {
			for (const how of ['normal', 'stopped', 'crashed', undefined] as const) {
				watch.snapshot({ agents: [agent], machines: [] });
				watch.change({ kind: 'updated', agent: { ...agent, process: 'ended', state: 'ended', state_detail: { how } } });
			}
			watch.snapshot({ agents: [agent], machines: [] });
			watch.change({ kind: 'removed', ...agent.reference, cause: 'expired' });
			assert.deepStrictEqual(changes, ['exit', 'close', 'close', 'close', 'close']);
		} finally {
			listener.dispose();
			await stop();
		}
	});

	test('WIN-20: losing the agents watch before its first snapshot reports the failure once', async () => {
		const { watch, errors, notifications, stop } = await launchHarness();
		try {
			watch.ended(new Error('agent updates unavailable.'));
			await new Promise(resolve => setImmediate(resolve));
			assert.deepStrictEqual(notifications, [['error', 'Facade Code stopped receiving agent updates: agent updates unavailable. Open Output and select Facade Code for details.']]);
			assert.deepStrictEqual(errors, []);
		} finally {
			await stop();
		}
	});

	test('TAB-10: only folders on the workspace host are available to copied tabs in a Remote-SSH window', async () => {
		const { pickers, opened, record, stop, answerNext } = await launchHarness('ssh-remote');
		try {
			for (const machine of [HERE, GPU]) {
				const agent = record(machine, '/same/path', 'a2');
				answerNext(agent);
				await pickers.resume({ target: { kind: 'agent', reference: agent.reference }, machine_id: machine,
					cli: agent.cli, folder: agent.cwd, session: 'session' });
			}
			assert.deepStrictEqual(opened.map(pair => pair.cwd), ['/same/path', undefined]);
		} finally {
			await stop();
		}
	});

	test('AGENT-8: an accepted start whose tab fails reports only the open failure', async () => {
		const { pickers, shown, errors, record, stop, answerNext, failTab } = await launchHarness();
		try {
			const agent = record(HERE, '/shop', 'a4');
			answerNext(agent);
			failTab(new Error('the terminal did not open in time'));
			const selected = await pickers.start({ cli: 'codex', folder: '/shop', size: { cols: 80, rows: 24 } });
			assert.strictEqual(selected, undefined);
			assert.deepStrictEqual(shown, [agent.reference]);
			assert.deepStrictEqual(pickers.preferences.preferences(), { cli: 'codex', localFolder: '/shop' });
			assert.deepStrictEqual(errors, [['Facade Code could not open Ada: the terminal did not open in time. Please resolve the issue and try again.', { settingsFile: false }]]);
		} finally {
			await stop();
		}
	});

	test('VIEW-28, VIEW-29: agentFacts keeps the CLI for the card to name, and preserves unnamed sender aliases', () => {
		const vscode = { l10n: { t: (text: string, ...args: unknown[]) => text.replace(/\{(\d+)\}/g, (_, n: string) => String(args[Number(n)])) } };
		const { agentFacts } = withModules({ vscode })<typeof import('../host/framework/agentFacts')>(require.resolve('../host/framework/agentFacts'));
		const at = new Date(0).toISOString();
		const base: AgentInfo = {
			reference: { machine_id: HERE, agent_id: 'a1' }, address: 'a1@here', type: 'managed', name: 'Ada', cli: 'claude', args: [], cwd: '/shop',
			process: 'running', state: 'starting', created_at: at, started_at: at,
			root: { machine_id: HERE, agent_id: 'a1' }, yolo: true, tools_state: 'available',
			said: { from: 'a2', from_name: '', text: 'hi', at }
		};
		const view = { local: true, disconnected: false };
		const claude = agentFacts(base, view);
		const blankSender = agentFacts({ ...base, cli: 'codex', said: { from: 'a3', text: 'yo', at } }, view);
		const namedSender = agentFacts({ ...base, said: { from: 'a2', from_name: 'Maker', text: 'ok', at } }, view);
		assert.strictEqual(claude.displayName, 'claude');
		const { cliDisplayName } = withModules({ vscode })<typeof import('../ui/presentation')>(require.resolve('../ui/presentation'));
		assert.strictEqual(cliDisplayName(claude.displayName), 'Claude Code');
		assert.deepStrictEqual(claude.saidSource, { kind: 'agent', alias: 'a2' });
		assert.strictEqual(cliDisplayName(blankSender.displayName), 'Codex');
		assert.deepStrictEqual(blankSender.saidSource, { kind: 'agent', alias: 'a3' });
		assert.deepStrictEqual(namedSender.saidSource, { kind: 'agent', name: 'Maker', alias: 'a2' });
	});
});
