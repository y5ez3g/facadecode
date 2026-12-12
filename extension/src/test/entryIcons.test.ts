/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import * as fs from 'fs';
import * as path from 'path';
import type { RunFacts } from '../core/ports';
import type { PanelState } from '../webview/protocol';
import { TEST_COMMANDS } from '../ui/catalog';
import { tempDir } from './util';
import { TestEmitter, withModules } from './withModules';

suite('Entry icons (VIEW-16)', () => {
	test('each CLI shows its entry\'s icon, else its type\'s, else its own ID, read from facade.json as it is now', () => {
		const { entryIcon } = withModules({ vscode: {} })<typeof import('../host/framework/settings')>(require.resolve('../host/framework/settings'));
		const home = tempDir('facade-icons-');
		try {
			const file = path.join(home.dir, 'facade.json');
			// No file: every CLI by its own ID
			assert.strictEqual(entryIcon(file, 'codex'), 'codex');
			fs.writeFileSync(file, `{
				// JSONC: comments and trailing commas
				"clis": {
					"codex": { "icon": "facade-sky" },
					"Codex · work": { "type": "codex", "icon": "facade-blue", },
					"Codex · home": { "type": "codex" },
					"My tool": { "type": "custom", "program": "tool" },
					"claude": {},
				},
			}`);
			assert.deepStrictEqual(['codex', 'Codex · work', 'Codex · home', 'My tool', 'claude', 'pi', 'Gone'].map(cli => entryIcon(file, cli)),
				['facade-sky', 'facade-blue', 'codex', 'custom', 'claude', 'pi', 'Gone']);
			// Read when asked: a save shows at once
			fs.writeFileSync(file, '{ "clis": { "codex": { "icon": "facade-green" } } }');
			assert.strictEqual(entryIcon(file, 'codex'), 'facade-green');
		} finally {
			home.remove();
		}
	});

	test('the cards\' icons come from one reading of facade.json, however many CLIs they ask for', () => {
		let reads = 0;
		const { entryIcons } = withModules({ vscode: {}, fs: { ...fs, readFileSync: (...args: Parameters<typeof fs.readFileSync>) => { reads++; return fs.readFileSync(...args); } } })<typeof import('../host/framework/settings')>(require.resolve('../host/framework/settings'));
		const home = tempDir('facade-icons-');
		try {
			const file = path.join(home.dir, 'facade.json');
			fs.writeFileSync(file, '{ "clis": { "codex": { "icon": "facade-sky" }, "Codex · home": { "type": "codex" } } }');
			const icon = entryIcons(file);
			const icons = Array.from({ length: 300 }, (_, at) => icon(['codex', 'Codex · home', 'pi'][at % 3]));
			assert.deepStrictEqual([reads, icons.slice(0, 3), new Set(icons).size], [1, ['facade-sky', 'codex', 'pi'], 3]);
		} finally {
			home.remove();
		}
	});

	test('saving, creating or removing facade.json draws the cards again with the icons it names now', async () => {
		const handlers = new Map<string, (...args: unknown[]) => unknown>();
		const none = { dispose: () => undefined };
		const api = {
			Uri: { joinPath: (base: { path: string }, ...parts: string[]) => ({ path: [base.path, ...parts].join('/') }) },
			l10n: { t: (text: string, ...args: unknown[]) => text.replace(/\{(\d+)\}/g, (_, n: string) => String(args[Number(n)])) },
			env: { language: 'en', remoteName: undefined, clipboard: { writeText: async () => undefined } },
			commands: { registerCommand: (id: string, handler: (...args: unknown[]) => unknown) => { handlers.set(id, handler); return none; }, executeCommand: async () => undefined },
			window: { registerWebviewViewProvider: () => none, withProgress: async () => undefined, onDidChangeWindowState: () => none, state: { focused: true } },
			workspace: { onDidChangeConfiguration: () => none, onDidChangeWorkspaceFolders: () => none, getConfiguration: () => ({ get: () => undefined }) },
			ThemeIcon: class { constructor(readonly id: string) { } }
		};
		const agent = {
			id: 'here/a1', alias: 'a1', address: 'a1@here', name: 'Agent 1', cli: 'Codex · work', displayName: 'Codex · work', command: 'codex',
			location: 'here:/shop', cwd: '/shop', environment: 'machine:here', yolo: true, createdAt: 1,
			activity: 'working', reporting: true, root: 'here/a1', origin: 'human', tools: 'available',
			framework: { reference: { machine_id: 'here', agent_id: 'a1' }, state: 'working', local: true }
		} satisfies RunFacts;
		let icon = 'codex';
		const settings = new TestEmitter<void>();
		const emitter = new TestEmitter<never>();
		(globalThis as { FACADE_TEST_MODE?: boolean }).FACADE_TEST_MODE = true;
		let disposables: { dispose(): void }[] = [];
		try {
			const { registerFrameworkUi } = withModules({ vscode: api })<typeof import('../ui/commands/index')>(require.resolve('../ui/commands/index'));
			disposables = registerFrameworkUi({
				agents: { list: () => [agent], get: run => run === agent.id ? agent : undefined, onDidChange: emitter.event, pins: () => [],
					reorderPins: () => undefined, open: async () => false, stop: async () => undefined,
					setPinned: async () => undefined, rename: async () => undefined },
				locations: { snapshot: () => ({ locations: [], folders: [], pending: false }), resolve: () => undefined,
					refresh: async () => undefined, onDidChange: emitter.event,
					// The agent works in the workspace's folder, so Auto shows its card (PICK-11)
					workspaceLocations: () => [{ machine: 'here', path: '/shop', kind: 'folder', label: 'shop' }], placeOf: (machine, path) => ({ machine, path, kind: 'folder', label: 'shop' }),
					locationAt: () => undefined, readFolder: () => assert.fail() },
				pickers: { hostMachineId: () => 'here', machines: () => [], icons: () => icon } as never,
				icons: () => () => icon,
				onDidActivate: emitter.event, onDidChangeSettings: settings.event, openSettings: async () => undefined,
				workspaceState: { get: () => undefined, update: async () => undefined },
				extensionUri: { path: '/extension' } as never, log: { event: () => undefined },
				notifyError: assert.fail, ready: Promise.resolve(), motion: () => undefined
			}).disposables;
		} finally {
			delete (globalThis as { FACADE_TEST_MODE?: boolean }).FACADE_TEST_MODE;
		}
		try {
			const avatar = async () => {
				await new Promise(resolve => setImmediate(resolve));
				return (handlers.get(TEST_COMMANDS.state)!() as PanelState).cards.map(card => card.avatar?.file);
			};
			assert.deepStrictEqual(await avatar(), ['avatar-codex.png']);
			icon = 'facade-blue';
			settings.fire();
			assert.deepStrictEqual(await avatar(), ['robot-blue-face.svg']);
		} finally {
			disposables.forEach(each => each.dispose());
		}
	});
});
