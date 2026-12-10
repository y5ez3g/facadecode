/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import { EventEmitter } from 'events';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { isWindowIdentity, WINDOW_IDENTITY_COMMAND, WINDOW_LEGACY_INSTANCE_COMMAND, WINDOW_TERMINAL_OWNER_COMMAND, WINDOW_TERMINALS_COMMAND } from '../base/windowIdentity';
import { withModules } from './withModules';

suite('A window whose Facade Extension cannot start says what helps (WIN-32, WIN-4)', () => {
	let temp: string;
	let commands: Map<string, (...args: unknown[]) => unknown>;
	let shown: { readonly text: string; readonly items: readonly string[] }[];
	let executed: string[];
	/** Facade Extension: Home as the person set it in their user settings; none, never set. */
	let home: unknown;
	let terminalHome: string[];
	/** The remote's name in a remote window; none in a local one. */
	let remoteName: string | undefined;
	/** How the person's editor opens its Settings: `json` as settings.json; else as its Settings page. */
	let settingsEditor: string | undefined;
	/** The button a notification's person chooses; none, it is dismissed. */
	let choose: string | undefined;
	let informed: { readonly text: string; readonly items: readonly string[] }[];
	/** What the person chooses on an information notice, when they do. */
	let answer: () => Promise<string | undefined>;
	let configurationChanged: ((event: { affectsConfiguration: (section: string) => boolean }) => void)[];
	const session = 'session-now';
	const none = { dispose: () => undefined };
	/** The `Facade Extension` log: what a failed start wrote there, and whether Show Log opened it. */
	let logged: string[];
	const log = { info: () => undefined, error: (line: string) => { logged.push(line); }, show: () => { logged.push('shown'); } };
	const api = (sessionId = session, handlers = commands) => ({
		env: { sessionId, remoteName, appName: 'Visual Studio Code' },
		Uri: { from: (parts: object) => parts },
		l10n: { t: (text: string, ...args: unknown[]) => text.replace(/\{(\d+)\}/g, (_, n) => String(args[Number(n)])) },
		commands: {
			registerCommand: (id: string, handler: (...args: unknown[]) => unknown) => {
				handlers.set(id, handler);
				return { dispose: () => { if (handlers.get(id) === handler) { handlers.delete(id); } } };
			},
			executeCommand: async (id: string, ...args: unknown[]) => {
				executed.push(id);
				if (id === 'setContext') { return undefined; }
				const handler = handlers.get(id);
				if (!handler) {
					throw new Error(`command '${id}' not found`);
				}
				return handler(...args);
			}
		},
		window: {
			terminals: [],
			onDidOpenTerminal: () => none,
			onDidCloseTerminal: () => none,
			registerWebviewViewProvider: () => none,
			showErrorMessage: async (text: string, ...items: string[]) => { shown.push({ text, items }); return choose; },
			showInformationMessage: async (text: string, ...items: string[]) => { informed.push({ text, items }); return answer(); }
		},
		workspace: {
			workspaceFolders: undefined, workspaceFile: undefined,
			getConfiguration: (section: string) => ({
				inspect: (key: string) => section === 'facade' && key === 'home' ? { defaultValue: '~/.facade', globalValue: home } : undefined,
				get: (key: string) => section === 'workbench.settings' && key === 'editor' ? settingsEditor : undefined
			}),
			onDidChangeConfiguration: (listener: (event: { affectsConfiguration: (section: string) => boolean }) => void) => { configurationChanged.push(listener); return none; }
		}
	});
	/** The extension's context: its terminals' environment is what the test reads. */
	const context = () => ({
		extensionPath: temp,
		subscriptions: [] as unknown[],
		environmentVariableCollection: {
			replace: (variable: string, value: string) => { terminalHome.push(`${variable}=${value}`); },
			delete: (variable: string) => { terminalHome.push(`${variable} removed`); }
		}
	});

	function assertOnlyTerminalCommands(): void {
		assert.deepStrictEqual([...commands.keys()].sort(), [
			WINDOW_IDENTITY_COMMAND, WINDOW_LEGACY_INSTANCE_COMMAND, WINDOW_TERMINAL_OWNER_COMMAND, WINDOW_TERMINALS_COMMAND
		].sort());
	}

	setup(() => {
		temp = fs.mkdtempSync(path.join(os.tmpdir(), 'fd-activation-'));
		commands = new Map();
		shown = [];
		executed = [];
		home = undefined;
		terminalHome = [];
		remoteName = undefined;
		settingsEditor = undefined;
		answer = async () => undefined;
		choose = undefined;
		informed = [];
		configurationChanged = [];
		logged = [];
	});

	teardown(() => {
		fs.rmSync(temp, { recursive: true, force: true });
	});

	function componentEditor(editorSession = session) {
		const handlers = new Map<string, (...args: unknown[]) => unknown>();
		const vscode = api(editorSession, handlers);
		return {
			vscode,
			command: (id: string, ...args: unknown[]) => {
				assert.ok(handlers.has(id), id + ' is registered');
				return vscode.commands.executeCommand(id, ...args);
			}
		};
	}

	/** Real component activation with the editor command dispatch supplied by the fixture. */
	function activateWindowComponent(logUri: string, editorSession = session, component = '0.1.6', editor = componentEditor(editorSession), files = fs) {
		const subscriptions: { dispose(): void }[] = [];
		const { activate } = withModules({ vscode: editor.vscode, fs: files })<typeof import('../host/window')>(require.resolve('../host/window'));
		activate({
			logUri: { fsPath: logUri }, globalStorageUri: { fsPath: path.join(logUri, 'storage') }, subscriptions,
			extension: { packageJSON: { version: component } }
		} as never);
		return { ...editor, dispose: () => subscriptions.splice(0).reverse().forEach(subscription => subscription.dispose()) };
	}

	test('the identity command answers the current session with the persisted window token and component version, refuses stale sessions and leaves damaged records intact (WIN-32)', async () => {
		const before = process.env.FACADE_HOME;
		const facadeRoot = path.join(temp, 'home');
		home = facadeRoot;
		const record = path.join(temp, 'handover.json');
		const initial = activateWindowComponent(temp);
		const restartedSession = 'session-restarted';
		const restarted = activateWindowComponent(temp, restartedSession, '0.1.7');
		const damaged = activateWindowComponent(temp, restartedSession);
		try {
			assert.strictEqual(await initial.command(WINDOW_IDENTITY_COMMAND, 'older-session'), undefined);
			assert.ok(!fs.existsSync(record), 'stale requests do not mint an identity');

			const identity = await initial.command(WINDOW_IDENTITY_COMMAND, session);
			assert.ok(isWindowIdentity(identity, session));
			assert.deepStrictEqual(identity, { version: 1, session, token: identity.token, component: '0.1.6' });
			const serialized = fs.readFileSync(record, 'utf8');
			assert.deepStrictEqual(JSON.parse(serialized), { version: 1, token: identity.token });
			initial.dispose();

			assert.strictEqual(await restarted.command(WINDOW_IDENTITY_COMMAND, session), undefined);
			assert.deepStrictEqual(await restarted.command(WINDOW_IDENTITY_COMMAND, restartedSession), {
				version: 1, session: restartedSession, token: identity.token, component: '0.1.7'
			});
			assert.strictEqual(fs.readFileSync(record, 'utf8'), serialized);
			restarted.dispose();

			fs.writeFileSync(record, '{');
			assert.strictEqual(await damaged.command(WINDOW_IDENTITY_COMMAND, session), undefined);
			assert.deepStrictEqual(await damaged.command(WINDOW_IDENTITY_COMMAND, restartedSession),
				{ version: 1, session: restartedSession, damaged: true });
			assert.strictEqual(fs.readFileSync(record, 'utf8'), '{');
		} finally {
			damaged.dispose();
			restarted.dispose();
			initial.dispose();
			if (before === undefined) { delete process.env.FACADE_HOME; } else { process.env.FACADE_HOME = before; }
		}
	});

	test('a damaged handover record: the window component reports the damage without inventing an identity', async () => {
		const vscode = api();
		fs.writeFileSync(path.join(temp, 'handover.json'), '{');
		const { activate } = withModules({ vscode })<typeof import('../host/window')>(require.resolve('../host/window'));
		const windowContext = { logUri: { fsPath: temp }, globalStorageUri: { fsPath: path.join(temp, 'storage') }, subscriptions: [] as unknown[] };
		activate(windowContext as never);
		assert.strictEqual(fs.readFileSync(path.join(temp, 'handover.json'), 'utf8'), '{', 'no other identity is written');
		assertOnlyTerminalCommands();
		assert.deepStrictEqual(await commands.get(WINDOW_IDENTITY_COMMAND)!(session), { version: 1, session, damaged: true });
		assert.strictEqual(await commands.get(WINDOW_IDENTITY_COMMAND)!('session-before'), undefined, 'a late request of another editor session is not answered');
	});

	test('native identity starts the local writer of the remembered Facade home (WIN-9)', async () => {
		const before = process.env.FACADE_HOME;
		const initial = path.join(temp, 'local-home');
		const changed = path.join(temp, 'changed-home');
		const record = path.join(temp, 'storage', 'home.json');
		const change = () => configurationChanged.forEach(listener => listener({ affectsConfiguration: section => section === 'facade.home' }));
		home = initial;
		const window = activateWindowComponent(temp);
		try {
			assert.ok(isWindowIdentity(await window.command(WINDOW_IDENTITY_COMMAND, session), session));
			assert.deepStrictEqual(JSON.parse(fs.readFileSync(record, 'utf8')), { home: initial });
			assert.strictEqual(process.env.FACADE_HOME, initial);
			const timestamp = fs.statSync(record).mtimeMs;
			change();
			assert.strictEqual(fs.statSync(record).mtimeMs, timestamp);
			home = changed;
			change();
			assert.deepStrictEqual(JSON.parse(fs.readFileSync(record, 'utf8')), { home: changed });
			assert.strictEqual(process.env.FACADE_HOME, initial);
			home = { unusable: true };
			change();
			assert.deepStrictEqual(JSON.parse(fs.readFileSync(record, 'utf8')), { home: changed });
			home = '';
			change();
			assert.ok(!fs.existsSync(record));
		} finally {
			window.dispose();
			if (before === undefined) { delete process.env.FACADE_HOME; } else { process.env.FACADE_HOME = before; }
		}
	});

	test('native remote identity reads the remembered local home and sees writes during watch registration (WIN-9)', async () => {
		const before = process.env.FACADE_HOME;
		const storage = path.join(temp, 'storage');
		const record = path.join(storage, 'home.json');
		const local = path.join(temp, 'recorded-local');
		const fallback = path.join(temp, 'fallback-local');
		const later = path.join(temp, 'later-local');
		const save = (home: string) => fs.writeFileSync(record, JSON.stringify({ home }));
		let notify = () => {};
		let closed = false;
		let choose!: (answer: string) => void;
		const watcher = Object.assign(new EventEmitter(), { close: () => { closed = true; } });
		const files = {
			...fs,
			watch: (_dir: string, _options: unknown, listener: () => void) => {
				save(later);
				notify = listener;
				return watcher;
			}
		} as unknown as typeof fs;
		fs.mkdirSync(storage);
		save(local);
		home = path.join(temp, 'remote-setting');
		remoteName = 'ssh-remote';
		process.env.FACADE_HOME = fallback;
		answer = () => new Promise(resolve => { choose = resolve; });
		const window = activateWindowComponent(temp, session, '0.1.6', componentEditor(), files);
		try {
			assert.ok(isWindowIdentity(await window.command(WINDOW_IDENTITY_COMMAND, session), session));
			assert.strictEqual(process.env.FACADE_HOME, local);
			assert.deepStrictEqual(informed, [{ text: 'The "facade.home" setting has changed. Select Reload Window to apply it.', items: ['Reload Window'] }]);
			notify();
			assert.strictEqual(informed.length, 1);
			watcher.emit('error', new Error('Watch closed'));
			assert.ok(closed);
			window.dispose();
			choose('Reload Window');
			await new Promise(resolve => setImmediate(resolve));
			assert.ok(!executed.includes('workbench.action.reloadWindow'));
		} finally {
			window.dispose();
			if (before === undefined) { delete process.env.FACADE_HOME; } else { process.env.FACADE_HOME = before; }
		}
	});

	test('a handover record that cannot be read is reported as unreadable by the window component', async () => {
		const vscode = api();
		// A folder where the record would be: reading it fails, as a lock or a lack of file handles would
		fs.mkdirSync(path.join(temp, 'handover.json'));
		const { activate } = withModules({ vscode })<typeof import('../host/window')>(require.resolve('../host/window'));
		activate({ logUri: { fsPath: temp }, globalStorageUri: { fsPath: path.join(temp, 'storage') }, subscriptions: [] } as never);
		assertOnlyTerminalCommands();
		const answer = await commands.get(WINDOW_IDENTITY_COMMAND)!(session) as { unreadable?: unknown };
		assert.deepStrictEqual([typeof answer.unreadable, 'damaged' in answer, 'token' in answer], ['string', false, false]);
	});

	test('a window whose Facade Extension could not start: each of its commands says why, as its notification does, never that the editor has no such command; a start that failed other than in Facade Framework\'s program says Facade Code (WIN-18, WIN-15, EXT-12)', async () => {
		const vscode = api();
		const service = withModules({ vscode })<typeof import('../host/service')>(require.resolve('../host/service'));
		const manifest = JSON.parse(fs.readFileSync(path.join(__dirname, '..', '..', '..', 'package.json'), 'utf8')) as { contributes: { commands: { command: string }[] } };
		const failure = new Error('Could not set up the terminals.', { cause: new Error('The terminals did not start.') });
		service.sayActivationFailed({ subscriptions: [] } as never, failure, log);
		assert.deepStrictEqual(manifest.contributes.commands.map(each => each.command).filter(id => !commands.has(id)), [], 'every contributed command answers');
		await vscode.commands.executeCommand('facade.newAgent');
		await vscode.commands.executeCommand('facade.resumeAgent');
		// The innermost reason alone, and the whole chain in the log (WIN-15)
		assert.deepStrictEqual(shown, Array(3).fill({ text: 'Facade Code could not start: The terminals did not start. Open the Facade Code log for details.', items: ['Show Log'] }));
		assert.deepStrictEqual(logged, ['Facade Extension could not start: Could not set up the terminals. <- The terminals did not start.']);
	});

	test("a Windows block points Learn More to facadecode.com's Windows Security page, in the language of the extension's words (WIN-17, VIEW-8, EXT-21)", async () => {
		const opened = async (language: string, bundle?: Record<string, string>) => {
			shown = [];
			const editor = api();
			const urls: string[] = [];
			const panel = { webview: { html: '' } };
			const vscode = { ...editor,
				env: { ...editor.env, language, openExternal: async (url: string) => { urls.push(url); return true; } },
				l10n: { ...editor.l10n, bundle },
				Uri: { ...editor.Uri, parse: (url: string) => url },
				window: { ...editor.window, registerWebviewViewProvider: (_id: string, provider: { resolveWebviewView(view: unknown): void }) => {
					provider.resolveWebviewView(panel);
					return none;
				} }
			};
			const service = withModules({ vscode, './framework/rpc': { startupFailureOf: () => ({ kind: 'windowsSecurity' }) } })<typeof import('../host/service')>(require.resolve('../host/service'));
			choose = 'Learn More';
			service.sayActivationFailed({ subscriptions: [] } as never, new Error('spawn facade.exe UNKNOWN'), log);
			await new Promise(resolve => setImmediate(resolve));
			assert.deepStrictEqual(shown, [{ text: 'Windows Security blocked Facade Code from starting. Select Learn More to see why this can happen and how to resolve it.', items: ['Learn More'] }]);
			// The panel's Learn More links the page the notification's Learn More opens (VIEW-8)
			assert.deepStrictEqual([...panel.webview.html.matchAll(/href="([^"]*)"/g)].map(link => link[1]), urls);
			return urls;
		};
		assert.deepStrictEqual(await opened('en'), ['https://facadecode.com/docs/extension/windows-security/']);
		// An editor whose language the extension speaks opens the page in it; one it does not speak, in English
		assert.deepStrictEqual(await opened('zh-cn', {}), ['https://facadecode.com/zh-cn/docs/extension/windows-security/']);
		assert.deepStrictEqual(await opened('pt-br', {}), ['https://facadecode.com/pt-br/docs/extension/windows-security/']);
		assert.deepStrictEqual(await opened('id'), ['https://facadecode.com/docs/extension/windows-security/']);
	});

	test('Facade Extension: Home that the person set is this window\'s Facade home before anything reads it: FACADE_HOME for what the window starts, and for its terminals; never set, FACADE_HOME is left as it is (WIN-4, WIN-7)', async () => {
		const before = process.env.FACADE_HOME;
		try {
			home = '~/facade-elsewhere';
			const verified: string[] = [];
			const connected: string[] = [];
			const service = withModules({ vscode: api(),
				'./implementation': { legacyPredecessor: async (_context: unknown, home: string) => { verified.push(home); } },
				'./framework/index': { activateFramework: async (_context: unknown, deps: { root: string }) => {
					connected.push(deps.root);
					return async () => undefined;
				} }
			})<typeof import('../host/service')>(require.resolve('../host/service'));
			await (await service.activateFacade(context() as never, log as never))();
			const set = path.join(os.homedir(), 'facade-elsewhere');
			assert.deepStrictEqual([process.env.FACADE_HOME, terminalHome], [set, [`FACADE_HOME=${set}`]]);
			process.env.FACADE_HOME = before ?? '';
			home = undefined;
			terminalHome = [];
			await (await service.activateFacade(context() as never, log as never))();
			assert.deepStrictEqual([process.env.FACADE_HOME, terminalHome], [before ?? '', ['FACADE_HOME removed']]);
			assert.ok(before);
			assert.deepStrictEqual(verified, [path.join(set, 'extension'), path.join(before, 'extension')]);
			assert.deepStrictEqual(connected, [set, before]);
		} finally {
			if (before === undefined) { delete process.env.FACADE_HOME; } else { process.env.FACADE_HOME = before; }
		}
	});

	test('a Windows Facade home names its drive or share: \\folder alone, on whichever drive a process is in, is refused as a relative path is, and so is such a FACADE_HOME (WIN-5, WIN-6)', () => {
		const { homePathOf } = withModules({ vscode: api() })<typeof import('../host/home')>(require.resolve('../host/home'));
		const { facadeRoot } = withModules({})<typeof import('../record/paths')>(require.resolve('../record/paths'));
		const windows = ['C:\\Users\\Ada\\.facade', 'c:/facade', '\\\\server\\share\\facade', '//server/share/facade', '~\\.facade', '\\Users\\Ada\\.facade', '/facade', 'C:facade', '\\\\server', 'facade'];
		assert.deepStrictEqual(windows.map(value => homePathOf(value, 'C:\\Users\\Ada', 'win32')),
			['C:\\Users\\Ada\\.facade', 'c:/facade', '\\\\server\\share\\facade', '//server/share/facade', 'C:\\Users\\Ada\\.facade', undefined, undefined, undefined, undefined, undefined]);
		assert.deepStrictEqual(['/srv/facade', '~/facade', 'facade'].map(value => homePathOf(value, '/home/ada', 'linux')), ['/srv/facade', '/home/ada/facade', undefined]);
		assert.throws(() => facadeRoot({ FACADE_HOME: '\\facade' }, 'win32'), /FACADE_HOME must be an absolute path: \\facade\./);
		assert.deepStrictEqual([facadeRoot({ FACADE_HOME: 'D:\\facade' }, 'win32'), facadeRoot({ FACADE_HOME: '/srv/facade' }, 'linux')], ['D:\\facade', '/srv/facade']);
		// A written-down home of no drive supplies none, as an unreadable one does; one of a drive or a share does
		const { rememberedHome } = withModules({ vscode: api() })<typeof import('../host/home')>(require.resolve('../host/home'));
		const record = path.join(temp, 'home.json');
		const read = (home: string) => { fs.writeFileSync(record, JSON.stringify({ home })); return rememberedHome(record, 'win32'); };
		assert.deepStrictEqual(['/facade', '\\facade', 'C:facade', 'C:\\facade', '\\\\server\\share'].map(read), [undefined, undefined, undefined, 'C:\\facade', '\\\\server\\share']);
	});

	test('a Facade Extension: Home that is no path starts nothing in this window, never another home, and offers Open Settings at that setting (WIN-6, WIN-4)', async () => {
		const before = process.env.FACADE_HOME;
		home = 'facade';
		const vscode = api();
		const service = withModules({ vscode })<typeof import('../host/service')>(require.resolve('../host/service'));
		const failure = await service.activateFacade(context() as never, log as never).then(() => assert.fail('Facade Extension started'), (err: unknown) => err);
		assert.ok(failure instanceof service.ActivationError);
		assert.deepStrictEqual([failure.message, failure.opensSetting, process.env.FACADE_HOME],
			['The "facade.home" setting has an invalid path: "facade". Open Settings and enter an absolute path or a path starting with ~/.', 'facade.home', before]);
		service.sayActivationFailed({ subscriptions: [] } as never, failure, log);
		assert.deepStrictEqual(shown, [{ text: failure.message, items: ['Open Settings'] }]);
		// One of another JSON type is set all the same, and no path: never read as unset, which would use another home
		home = 42;
		const typed = await withModules({ vscode: api() })<typeof import('../host/service')>(require.resolve('../host/service')).activateFacade(context() as never, log as never)
			.then(() => assert.fail('Facade Extension started'), (err: unknown) => err as Error);
		assert.deepStrictEqual([typed.message, process.env.FACADE_HOME], ['The "facade.home" setting has an invalid path: "42". Open Settings and enter an absolute path or a path starting with ~/.', before]);
	});

	test('fixing an unusable Facade Extension: Home offers the reload that uses it, as any other change does; a change elsewhere offers nothing (WIN-8)', async () => {
		home = 'facade';
		const service = withModules({ vscode: api() })<typeof import('../host/service')>(require.resolve('../host/service'));
		await service.activateFacade(context() as never, log as never).then(() => assert.fail('Facade Extension started'), () => undefined);
		const change = (section: string) => configurationChanged.forEach(listener => listener({ affectsConfiguration: (each: string) => each === section }));
		change('editor.fontSize');
		home = '~/facade';
		change('facade.home');
		await new Promise(resolve => setImmediate(resolve));
		assert.deepStrictEqual(informed, [{ text: 'The "facade.home" setting has changed. Select Reload Window to apply it.', items: ['Reload Window'] }]);
	});

	test('in a remote window, Open Settings opens the Remote tab of the editor\'s Settings, where Facade Extension\'s machine settings are; in a local window, the User tab (WIN-6)', async () => {
		home = 'facade';
		choose = 'Open Settings';
		for (const [remote, command] of [[undefined, 'workbench.action.openSettings2'], ['ssh-remote', 'workbench.action.openRemoteSettings']] as const) {
			remoteName = remote;
			executed = [];
			const opened: unknown[] = [];
			const vscode = api();
			commands.set(command, (...args: unknown[]) => { opened.push(...args); });
			const service = withModules({ vscode })<typeof import('../host/service')>(require.resolve('../host/service'));
			const failure = await service.activateFacade(context() as never, log as never).then(() => assert.fail('Facade Extension started'), (err: unknown) => err);
			service.sayActivationFailed({ subscriptions: [] } as never, failure as never, log);
			await new Promise(resolve => setImmediate(resolve));
			assert.deepStrictEqual([executed.filter(each => each.startsWith('workbench.action.open')), opened],
				[[command], [{ query: '@id:facade.home' }]], remote ?? 'local');
		}
	});

	test('Open Settings opens Facade Extension\'s section on the User tab, or the Remote tab in a remote window; there a person whose Settings open as JSON, whom the editor would show the remote settings.json without the section, gets facade.json itself (CMD-10)', async () => {
		const opened: string[] = [];
		for (const [remote, editor, expected] of [
			[undefined, undefined, 'workbench.action.openSettings2 {"query":"@ext:facade.facade-code"}'],
			[undefined, 'json', 'workbench.action.openSettings2 {"query":"@ext:facade.facade-code"}'],
			['ssh-remote', 'ui', 'workbench.action.openRemoteSettings {"query":"@ext:facade.facade-code"}'],
			['ssh-remote', 'json', 'facade.openSettingsFile']
		] as const) {
			remoteName = remote;
			settingsEditor = editor;
			executed = [];
			const vscode = api();
			for (const command of ['workbench.action.openSettings2', 'workbench.action.openRemoteSettings', 'facade.openSettingsFile']) {
				commands.set(command, (...args: unknown[]) => { opened.push([command, ...args.map(arg => typeof arg === 'string' ? arg : JSON.stringify(arg))].join(' ')); });
			}
			await withModules({ vscode })<typeof import('../host/framework/settings')>(require.resolve('../host/framework/settings')).openSettingsOf('facade.facade-code');
			assert.strictEqual(opened.pop(), expected, `${remote ?? 'local'}, ${editor ?? 'default'}`);
		}
	});

	test('a change of Facade Extension: Home that leaves the folder the window uses - the same written another way, or FACADE_HOME\'s own folder where none was set - offers no reload; one to another folder does (WIN-8)', async () => {
		const before = process.env.FACADE_HOME;
		try {
			const change = () => configurationChanged.forEach(listener => listener({ affectsConfiguration: (each: string) => each === 'facade.home' }));
			const settle = () => new Promise(resolve => setImmediate(resolve));
			const start = () => withModules({ vscode: api() })<typeof import('../host/home')>(require.resolve('../host/home'))
				.useFacadeHome(context() as never, { terminals: false, offerReload: true, reloadText: () => 'reload' });
			// Set: the same folder written in full, then another
			home = '~/facade-same';
			start();
			home = path.join(os.homedir(), 'facade-same');
			change();
			await settle();
			const same = informed.length;
			home = '~/facade-else';
			change();
			await settle();
			const other = informed.length;
			// None set, FACADE_HOME's folder: that folder set offers nothing
			configurationChanged = [];
			informed = [];
			process.env.FACADE_HOME = path.join(temp, 'facade-env');
			home = undefined;
			start();
			home = path.join(temp, 'facade-env');
			change();
			await settle();
			const fallback = informed.length;
			// Through a link to the folder in use: the same folder
			configurationChanged = [];
			const real = path.join(temp, 'facade-real'), link = path.join(temp, 'facade-link');
			fs.mkdirSync(real);
			fs.symlinkSync(real, link, 'junction');
			home = real;
			start();
			home = link;
			change();
			await settle();
			assert.deepStrictEqual([same, other, fallback, informed.length], [0, 1, 0, 0]);
		} finally {
			if (before === undefined) { delete process.env.FACADE_HOME; } else { process.env.FACADE_HOME = before; }
		}
	});

	test('a window that an update by Restart Extensions left with the earlier version\'s settings reloads, once per version of its workspace; a window that loaded this version\'s settings does not (WIN-38)', async () => {
		const manifest = JSON.parse(fs.readFileSync(path.join(__dirname, '..', '..', '..', 'package.json'), 'utf8')) as { version: string; contributes: { configuration: unknown } };
		const sections = [manifest.contributes.configuration].flat() as { properties?: Record<string, { default?: unknown }> }[];
		// What a window that loaded this version holds: the default of each setting that declares one
		const loaded = new Map(sections.flatMap(section => Object.entries(section.properties ?? {})).filter(([, setting]) => 'default' in setting).map(([key, setting]) => [key, setting.default]));
		const workspace = new Map<string, unknown>();
		commands.set('workbench.action.reloadWindow', () => undefined);
		const reloads = async (defaults: ReadonlyMap<string, unknown>) => {
			executed = [];
			const editor = api();
			const vscode = { ...editor, workspace: { ...editor.workspace, getConfiguration: () => ({ inspect: (key: string) => defaults.has(key) ? { key, defaultValue: defaults.get(key) } : undefined }) } };
			const service = withModules({ vscode })<typeof import('../host/service')>(require.resolve('../host/service'));
			const workspaceState = { get: (key: string) => workspace.get(key), update: async (key: string, value: unknown) => { workspace.set(key, value); } };
			const reloaded = await service.reloadAfterUpdate({ subscriptions: [], extension: { packageJSON: manifest }, workspaceState } as never);
			assert.strictEqual(executed.includes('workbench.action.reloadWindow'), reloaded);
			return reloaded;
		};
		assert.strictEqual(await reloads(loaded), false);
		// 0.1.5's window lacks facade.stopAgentsOnWindowClose
		const earlier = new Map(loaded);
		assert.ok(earlier.delete('facade.stopAgentsOnWindowClose'));
		assert.strictEqual(await reloads(earlier), true);
		assert.strictEqual(workspace.get('facade.reloadedForUpdate'), manifest.version);
		// Defaults that the reload did not change start the window rather than reload it again
		assert.strictEqual(await reloads(earlier), false);
		// The next version's update reloads again, and another default for a setting counts as a missing one does
		workspace.set('facade.reloadedForUpdate', '0.1.5');
		assert.strictEqual(await reloads(new Map([...loaded, ['facade.stopAgentsOnWindowClose', 'none']])), true);
	});

	test('a window reloaded for an update starts nothing first, so its reload stops no agent; a window that loaded this version starts (WIN-38, WIN-21)', async () => {
		const run = async (reload: boolean) => {
			const started: string[] = [];
			const service = {
				reloadAfterUpdate: async () => reload,
				activateFacade: async () => { started.push('activateFacade'); return async () => { started.push('stop policy'); }; },
				sayActivationFailed: () => undefined
			};
			const vscode = { window: { createOutputChannel: () => ({ dispose: () => undefined }) } };
			const extension = withModules({ vscode, './host/service': service })<typeof import('../extension')>(require.resolve('../extension'));
			await extension.activate({ subscriptions: [] } as never);
			await extension.deactivate();
			return started;
		};
		assert.deepStrictEqual(await run(true), []);
		assert.deepStrictEqual(await run(false), ['activateFacade', 'stop policy']);
	});
});
