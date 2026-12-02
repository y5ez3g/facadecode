/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import { messageOf } from '../base/errors';
import type { AgentInfo, StartArgs } from '../base/frameworkProtocol';
import type { FrameworkUiDeps } from '../ui/commands/index';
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

suite('Facade Framework: New Agent\'s start in this window (LIFECYCLE-1.2, 1.5)', () => {
	test('LIFECYCLE-1.2, 1.5: only a start Facade Framework accepted updates the remembered CLI, location and this machine\'s folder; a refusal by this machine\'s settings file is the settings file\'s', async () => {
		const disposal = () => ({ dispose: () => undefined });
		const vscode = {
			EventEmitter: TestEmitter,
			RelativePattern: class { },
			env: { appName: 'Code' },
			workspace: { name: 'shop', workspaceFolders: [], onDidChangeWorkspaceFolders: disposal,
				createFileSystemWatcher: () => ({ onDidChange: disposal, onDidCreate: disposal, onDidDelete: disposal, dispose: () => undefined }) },
			Uri: { joinPath: (base: { path: string }, ...parts: string[]) => ({ path: [base.path, ...parts].join('/') }), file: (path: string) => ({ path }) },
			commands: { registerCommand: disposal },
			window: { showErrorMessage: async () => undefined },
			l10n: { t: (text: string, ...args: unknown[]) => text.replace(/\{(\d+)\}/g, (_, n: string) => String(args[Number(n)])) }
		};
		// What Facade Framework answers the next `agent.start`: its agent, or its refusal
		let answer: () => AgentInfo = () => assert.fail('no start expected');
		const sent: StartArgs[] = [];
		const link = {
			machineId: HERE, onDidConnect: disposal, dispose: () => undefined,
			watch: disposal,
			call: async (operation: string, args: StartArgs) => {
				assert.strictEqual(operation, 'agent.start');
				sent.push(args);
				return { agent: answer() };
			}
		};
		let pickers!: FrameworkUiDeps['pickers'];
		const modules: Record<string, unknown> = {
			vscode,
			'./rpc': { startDaemon: async () => undefined, errorOf: (error: unknown) => error, isConnectionError: () => false },
			'./connection': { connectFramework: async () => link },
			'../implementation': { stopLegacyAgents: async () => undefined },
			'./workspace': { openFrameworkWorkspace: () => ({
				onDidChange: disposal, snapshot: () => ({ members: [], pins: [] }), pendingLegacyPins: () => [],
				loadLocalPins: () => new Promise(() => undefined), reconcile: () => undefined, show: () => undefined, dispose: () => undefined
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
					openPair() { }
					bind() { }
					setLabels() { }
					setReachable() { }
					rename() { }
					spin() { }
					async reveal() { return true; }
					async attached() { }
					dispose() { }
				}
			},
			'../human': { WindowHuman: class { error() { } dispose() { } } },
			'../notify': { showNotification: async () => undefined },
			'./settings': { frameworkSettings: () => ({ register: disposal }), openSettingsOf: async () => undefined },
			'./machines': { facadeShell: () => ({}) },
			'./environment': { FacadeCommand: class { dispose() { } }, facadeInTerminals: () => undefined, startEnvironment: () => ({ FROM: 'window' }) },
			'../../ui/commands/index': { registerFrameworkUi: (deps: FrameworkUiDeps) => {
				pickers = deps.pickers;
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
		const size = { cols: 80, rows: 24 };
		try {
			const nothing = { cli: undefined, start: undefined, localFolder: undefined };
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

			// An accepted start on another machine: the CLI and the location Facade Framework reports, this machine's folder untouched
			answer = () => record(GPU, '/gpu/work', 'a2');
			assert.strictEqual(await pickers.start({ cli: 'muse', folder: '/gpu/work', scope: { kind: 'machine', machine: 'gpu' }, size }), `${GPU}/a2`);
			assert.deepStrictEqual(pickers.preferences.preferences(), { cli: 'muse', start: { machine: GPU, folder: '/gpu/work' }, localFolder: undefined });

			// An accepted start here: this machine's folder too, where the agent works
			answer = () => record(HERE, '/shop/sub', 'a3');
			await pickers.start({ cli: 'codex', folder: '/shop/sub', size });
			const accepted = pickers.preferences.preferences();
			assert.deepStrictEqual(accepted, { cli: 'codex', start: { machine: HERE, folder: '/shop/sub' }, localFolder: '/shop/sub' });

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
});
