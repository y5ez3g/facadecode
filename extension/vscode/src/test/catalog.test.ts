/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import * as fs from 'fs';
import * as path from 'path';
import { ROBOTS } from '../base/robot';
import { COMMANDS } from '../ui/catalog';
import { TestEmitter, withModules } from './withModules';

const ROOT = path.join(__dirname, '..', '..', '..');
const manifest = JSON.parse(fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8'));
const nls: Record<string, string> = JSON.parse(fs.readFileSync(path.join(ROOT, '..', 'l10n', 'package.nls.json'), 'utf8'));
const contributes = manifest.contributes;

/** A manifest string as the English window shows it. */
const english = (value: string) => value.replace(/^%(.+)%$/, (_, key) => nls[key] ?? `<missing ${key}>`);

/** The catalog of CMD-1 (public, in its table's order) and CMD-4 (context only) of this build: ID, English title, icon. */
const PUBLIC: readonly [string, string, string?][] = [
	// Facade Extension's own copy of codicons' `new-session`, which VS Code before 1.111 has not (VIEW-2)
	['facade.newAgent', 'New Agent...', '$(facade-new-agent)'],
	['facade.resumeAgent', 'Resume Agent...', '$(history)'],
	// The same icon whether or not a filter is active (VIEW-1)
	['facade.filter', 'Filter Agents...', '$(list-filter)'],
	['facade.goToAgent', 'Go to Agent...'],
	['facade.renameAgent', 'Rename Agent...'],
	['facade.stopAgent', 'Stop Agent'],
	['facade.pinAgent', 'Pin Agent'],
	['facade.unpinAgent', 'Unpin Agent'],
	['facade.showAgentDetails', 'Show Agent Details'],
	['facade.moveUp', 'Move Up'],
	['facade.moveDown', 'Move Down'],
	['facade.manageMachines', 'Manage Machines...'],
	['facade.installCommand', "Install 'facade' Command in PATH..."],
	['facade.openSettings', 'Open Settings']
];
const HIDDEN: readonly [string, string, string?][] = [
	['facade.openSettingsFile', 'Edit in facade.json'],
	['facade.moveProjectUp', 'Move Up'],
	['facade.moveProjectDown', 'Move Down'],
	['facade.stopProjectAgents', 'Stop All in This Group'],
	['facade.stopPinnedAgents', 'Stop and Unpin All'],
	['facade.newAgentHere', 'New Agent Here...'],
	['facade.resumeAgentHere', 'Resume Agent Here...']
];
/** Registered by the host itself rather than the panel, beside what they act on. */
const OUTSIDE_PANEL = new Set(['facade.openSettingsFile', 'facade.installCommand']);
const TEST_COMMANDS = ['facade.state', 'facade.selectRow', 'facade.openAgent', 'facade.probe'];

suite('The manifest equals the command and settings catalog (CMD-1, CMD-13, U06)', () => {

	test('one view container and webview, startup activation, native New Agent and CLI icons; no keybindings or languages (VIEW-1, TAB-13, VIEW-47, CMD-8)', () => {
		assert.deepStrictEqual([Object.keys(contributes), manifest.activationEvents], [['viewsContainers', 'views', 'commands', 'menus', 'icons', 'configuration', 'jsonValidation'], ['onStartupFinished']]);
		// Facade Extension's own copies of codicons' `new-session`, `folder`, `repo` and `worktree`, each at its codicon's code point in
		// the font beside the manifest, which every editor then draws (VIEW-2, PICK-5)
		const codicon = (description: string, fontCharacter: string) => ({ description, default: { fontPath: './media/codicons.woff', fontCharacter } });
		assert.deepStrictEqual(['facade-new-agent', 'facade-folder', 'facade-repo', 'facade-worktree'].map(id => contributes.icons[id]), [
			codicon('%icon.newAgent%', '\\EC84'), codicon('%icon.folder%', '\\EA83'), codicon('%icon.repo%', '\\EA62'), codicon('%icon.worktree%', '\\EC7E')
		]);
		// The activity bar's logo, drawn from media/facade.svg in one color as an editor colors its own icons (VIEW-1)
		assert.deepStrictEqual(contributes.icons['facade-logo'], { description: '%icon.logo%', default: { fontPath: './media/facade-logo.woff', fontCharacter: '\\E100' } });
		assert.ok(fs.statSync(path.join(ROOT, 'media', 'facade-logo.woff')).isFile());
		assert.strictEqual(english('%icon.logo%'), 'Facade Code logo');
		// Besides those, each built-in's logo and each of Facade Extension's robots, for terminal tabs (TAB-13)
		assert.deepStrictEqual(Object.keys(contributes.icons).sort(), ['facade-logo', 'facade-new-agent', 'facade-folder', 'facade-repo', 'facade-worktree', ...['claude', 'codex', 'agy', 'muse', 'opencode', 'pi', 'devin', 'grok', 'kiro-cli', 'qoder', 'omp', 'copilot', 'kimi', 'qwen'].map(cli => `facade-cli-${cli}`), ...ROBOTS.map(robot => `facade-robot-${robot}`)].sort());
		assert.ok(fs.statSync(path.join(ROOT, 'media', 'codicons.woff')).isFile());
		assert.deepStrictEqual(['%icon.newAgent%', '%icon.folder%', '%icon.repo%', '%icon.worktree%'].map(english), ['New Agent icon', 'Folder icon', 'Repository icon', 'Worktree icon']);
		assert.deepStrictEqual(contributes.viewsContainers, { activitybar: [{ id: 'facade', title: '%view.container%', icon: '$(facade-logo)' }] });
		assert.deepStrictEqual(contributes.views, { facade: [{ type: 'webview', id: 'facade.agents', name: '%view.container%' }] });
		assert.strictEqual(english('%view.container%'), 'Facade Code');
	});

	test('every command has one catalog ID and its title in the Facade Code category (CMD-1)', () => {
		const commands = contributes.commands.map((each: { command: string; title: string; category: string; icon?: string }) => [each.command, english(each.title), ...each.icon ? [each.icon] : []]);
		assert.deepStrictEqual(commands, [...PUBLIC, ...HIDDEN].map(([id, title, icon]) => [id, title, ...icon ? [icon] : []]));
		assert.deepStrictEqual(commands.map(([id]: string[]) => id).sort(), Object.values(COMMANDS).sort());
		assert.ok(contributes.commands.every((each: { category: string }) => english(each.category) === 'Facade Code'));
		const text = JSON.stringify(manifest);
		// Gone in this step too: Refresh, the working-location commands and their context keys
		for (const retired of ['facade.openTerminal', 'facade.deleteAgent', 'facade.copyAgentReference', 'facade.revealAgent', 'facade.newWorktree', 'facade.continueSession', 'facade.dismissAgent', 'facade.showAgentLaunch', 'facade.showAgentsLog', 'facade.filterOn', 'addRootFolder', 'facadeDots', 'facade.closeAgent', 'facade.history', 'facade.showActiveAgents', 'facade.nextAgent', 'facade.startAgent', 'ChatRoom', 'deleteWorktree', 'facade.refresh', 'webviewHere',
			'facade.hideAgent', 'facade.customize', 'facade.openInNewWindow', 'facade.revealIn', 'facade.openContainingFolder', 'facade.revealRemote', 'facade.copyPath', 'facade.openTerminalHere', 'canManageWorktrees', 'facade.remote']) {
			assert.ok(!text.includes(retired), retired);
		}
	});

	test('menus and their conditions are as specified: the title bar, the `…` menu, the card menu and the Command Palette (VIEW-2, VIEW-3, VIEW-44, CMD-2, CMD-3, CMD-4, CMD-5, CMD-6)', () => {
		const card = "webviewId == 'facade.agents' && webviewSection == 'agent'";
		const project = "webviewId == 'facade.agents' && webviewSection == 'project'";
		const here = `${project} && projectKey != 'pinned'`;
		const ready = 'facade.implementation == framework';
		assert.deepStrictEqual(contributes.menus, {
			'view/title': [
				{ command: 'facade.filter', when: `view == facade.agents && ${ready}`, group: 'navigation@1' },
				{ command: 'facade.resumeAgent', when: `view == facade.agents && ${ready}`, group: 'navigation@2' },
				// All three title-bar buttons wait for Facade Framework together (CMD-2, VIEW-2)
				{ command: 'facade.newAgent', when: `view == facade.agents && ${ready}`, group: 'navigation@3' },
				{ command: 'facade.installCommand', when: 'view == facade.agents && facade.facadeCommandMissing', group: '1_facade@1' },
				{ command: 'facade.manageMachines', when: `view == facade.agents && ${ready}`, group: '1_facade@2' },
				{ command: 'facade.openSettings', when: 'view == facade.agents', group: '9_configure@1' }
			],
			'webview/context': [
				{ command: 'facade.showAgentDetails', when: `${card} && webviewSession`, group: '1_agent@0' },
				{ command: 'facade.pinAgent', when: `${card} && webviewPin`, group: '1_agent@1' },
				{ command: 'facade.unpinAgent', when: `${card} && webviewUnpin`, group: '1_agent@1' },
				{ command: 'facade.renameAgent', when: card, group: '1_agent@2' },
				{ command: 'facade.newAgentHere', when: here, group: '2_here@1' },
				{ command: 'facade.resumeAgentHere', when: here, group: '2_here@2' },
				{ command: 'facade.moveUp', when: `${card} && webviewMoveUp`, group: '3_move@1' },
				{ command: 'facade.moveDown', when: `${card} && webviewMoveDown`, group: '3_move@2' },
				// Stops at once, with no confirmation (AGENT-12)
				{ command: 'facade.stopAgent', when: card, group: '4_stop@1' },
				{ command: 'facade.moveProjectUp', when: `${project} && webviewMoveUp`, group: '3_move@1' },
				{ command: 'facade.moveProjectDown', when: `${project} && webviewMoveDown`, group: '3_move@2' },
				{ command: 'facade.stopProjectAgents', when: project + " && projectKey != 'pinned'", group: '4_stop@1' },
				{ command: 'facade.stopPinnedAgents', when: project + " && projectKey == 'pinned'", group: '4_stop@1' }
			],
			// Open Settings always; the rest once Facade Framework is ready or as the selected card allows (CMD-6)
			commandPalette: [
				{ command: 'facade.newAgent', when: ready },
				{ command: 'facade.resumeAgent', when: ready },
				{ command: 'facade.filter', when: ready },
				{ command: 'facade.goToAgent', when: ready },
				{ command: 'facade.renameAgent', when: 'facade.agentSelected' },
				{ command: 'facade.stopAgent', when: 'facade.agentSelected' },
				{ command: 'facade.pinAgent', when: 'facade.agentSelected && facade.agentSelectedPinnable && !facade.agentSelectedPinned' },
				{ command: 'facade.unpinAgent', when: 'facade.agentSelected && facade.agentSelectedPinned' },
				{ command: 'facade.showAgentDetails', when: 'facade.agentSelected && facade.agentSelectedVisible' },
				{ command: 'facade.moveUp', when: 'facade.agentSelected && facade.agentSelectedCanMoveUp' },
				{ command: 'facade.moveDown', when: 'facade.agentSelected && facade.agentSelectedCanMoveDown' },
				{ command: 'facade.manageMachines', when: ready },
				{ command: 'facade.installCommand', when: 'facade.facadeCommandMissing' },
				...HIDDEN.map(([command]) => ({ command, when: 'false' }))
			]
		});
	});

	test('VIEW-3: the view\'s native `…` menu is Install \'facade\' Command in PATH while offered, Manage Machines..., a line, Open Settings - in that order, as the editor sorts groups and their order', () => {
		type Entry = { command: string; group: string };
		const more = (contributes.menus['view/title'] as Entry[]).filter(each => !each.group.startsWith('navigation'));
		const placed = more.map(each => ({ command: each.command, group: each.group.split('@')[0], order: Number(each.group.split('@')[1]) }))
			.sort((a, b) => a.group.localeCompare(b.group) || a.order - b.order);
		const shown = placed.flatMap((each, at) => at > 0 && placed[at - 1].group !== each.group ? ['──', each.command] : [each.command]);
		assert.deepStrictEqual(shown, ['facade.installCommand', 'facade.manageMachines', '──', 'facade.openSettings']);
	});

	test('settings retain Facade Home, link to facade.json, and keep its schema (CMD-13, CMD-14)', () => {
		assert.deepStrictEqual(contributes.configuration.map((section: { id: string; title: string; order: number }) => [section.id, english(section.title), section.order]), [['facade.agents', 'Facade Code', 2]]);
		const settings: Record<string, { type: string; default: unknown; scope: string; order?: number; pattern?: string; patternErrorMessage?: string; markdownDescription: string }> = contributes.configuration[0].properties;
		// A real setting, a path: the box VS Code draws for it has no Edit in settings.json button; a workspace cannot set it
		assert.deepStrictEqual(settings['facade.home'], { type: 'string', default: '~/.facade', scope: 'machine', order: 0, pattern: '^$|^(~[\\\\/]|/|[A-Za-z]:[\\\\/]|\\\\\\\\)', patternErrorMessage: '%config.home.pattern%', markdownDescription: '%config.home%' });
		const usable = new RegExp(settings['facade.home'].pattern!);
		assert.deepStrictEqual(['', '~/.facade', '/Volumes/Data/facade', 'D:\\Facade Extension', 'D:/Facade Extension', '\\\\server\\share', 'facade', './facade', '~', 'D:Facade Extension'].map(value => usable.test(value)),
			[true, true, true, true, true, true, false, false, false, false]);
		assert.strictEqual(english(settings['facade.home'].markdownDescription), 'Folder for Facade Code settings and agent data. '
			+ 'Leave blank to use `FACADE_HOME` if set, or `~/.facade` otherwise.\n\n'
			+ 'Configure YOLO mode, default agent names, and CLI launch options in [facade.json](command:facade.openSettingsFile).');
		assert.strictEqual(english('%config.home.pattern%'), 'Enter an absolute path or a path starting with ~/.');
		assert.deepStrictEqual(Object.keys(settings), ['facade.home', 'facade.agentListStyle', 'facade.groupAgentsByFolder', 'facade.stopAgentsOnWindowClose']);
		const style = contributes.configuration[0].properties['facade.agentListStyle'];
		assert.deepStrictEqual([style.scope, style.default, style.order], ['window', 'session', 2]);
		assert.deepStrictEqual(style.enum, ['session', 'contact']);
		assert.deepStrictEqual(style.enumItemLabels.map(english), ['Single-line list', 'Two-line cards']);
		assert.strictEqual(english(style.description), 'Show each agent’s summary next to its name or on the line below.');
		const grouping = contributes.configuration[0].properties['facade.groupAgentsByFolder'];
		assert.deepStrictEqual(grouping, { type: 'boolean', scope: 'window', order: 3, default: true, description: '%config.groupAgentsByFolder%' });
		assert.strictEqual(english(grouping.description), 'Group agents by folder. Agents in linked worktrees appear under the repository’s main folder.');
		const stop = contributes.configuration[0].properties['facade.stopAgentsOnWindowClose'];
		assert.deepStrictEqual([stop.scope, stop.default, stop.order], ['window', 'workspaceanddescendants', 1]);
		assert.deepStrictEqual(stop.enum, ['workspaceanddescendants', 'workspace', 'auto', 'none']);
		assert.strictEqual(english(stop.description), 'Choose which agents to stop when you close or reload this window, switch workspaces, or restart extensions.');
		assert.deepStrictEqual(stop.enumItemLabels.map(english), [
			'Stop workspace agents and all their descendants', 'Stop workspace agents only',
			'Stop agents matching the Auto filter', 'Keep all agents running'
		]);
		// facade.json is checked against its schema wherever the Facade home is: the file's name is Facade Extension's own
		assert.deepStrictEqual(contributes.jsonValidation, [{ fileMatch: ['**/facade.json'], url: './media/settings.schema.json' }]);
		assert.ok(fs.existsSync(path.join(ROOT, 'media', 'settings.schema.json')));
		// Every description resolves; no retired setting survives
		const keys = [...JSON.stringify(contributes).matchAll(/"%([\w.]+)%"/g)].map(match => match[1]);
		assert.deepStrictEqual(keys.filter(key => nls[key] === undefined), []);
		// How long a start or stop is waited for is no setting (CMD-13)
		for (const retired of ['agentLocation', 'worktrees"', 'taskDelay', 'unattended', 'enterDelay', 'trust', 'facade.agents.', 'waitSeconds']) {
			assert.ok(!JSON.stringify(contributes.configuration).includes(retired), retired);
		}
	});

	test('the settings schema covers the CLI icons and reserves built-in names (CMD-14, SET-8, SET-18)', () => {
		const schema = JSON.parse(fs.readFileSync(path.join(ROOT, 'media', 'settings.schema.json'), 'utf8'));
		const clis = schema.properties.clis;
		const prefix = 'facade-cli-';
		const builtIns = Object.keys(contributes.icons).filter(key => key.startsWith(prefix)).map(key => key.slice(prefix.length));
		assert.deepStrictEqual(Object.keys(clis.properties), builtIns);
		assert.strictEqual(english(contributes.icons['facade-cli-kimi'].description), 'Kimi Code');
		assert.deepStrictEqual(schema.definitions.added.properties.type.enum, [...builtIns, 'custom']);
		assert.deepStrictEqual(schema.definitions.icon.enum.filter((icon: string) => !icon.startsWith('facade-')), builtIns);
		assert.strictEqual(clis.additionalProperties.$ref, '#/definitions/added');
		assert.ok(schema.definitions.added.required.includes('type'));
		const accepts = new RegExp(clis.propertyNames.pattern, 'u');
		for (const id of builtIns) {
			assert.ok(clis.markdownDescription.includes('`' + id + '`'), `Missing CLI ID in settings help: ${id}`);
		}
		for (const name of [...builtIns, 'agent', 'Agent', 'Cursor', 'Grok Build · work', 'Kimi Code · work', 'Qwen Code · work']) {
			assert.match(name, accepts);
		}
		for (const name of ['GROK', 'Grok Build', 'gRoK bUiLd', 'GroK Build', 'KIMI', 'Kimi Code', 'Kimi', 'kiMi coDe',
			'QWEN', 'Qwen Code', 'Qwen', 'qwEn coDe',
			'Claude Code', '', ' ', '\u200b', ' padded', 'padded ', 'has\tcontrol']) {
			assert.doesNotMatch(name, accepts);
		}
	});

	/** Checks the fields of the built-in entry `id` and those of an added entry with that type. */
	const acceptsModelOnly = (id: string) => {
		const schema = JSON.parse(fs.readFileSync(path.join(ROOT, 'media', 'settings.schema.json'), 'utf8'));
		const resolve = (ref: string) => schema.definitions[ref.slice('#/definitions/'.length)];
		assert.ok(schema.properties.clis.properties[id], `${id} has a built-in entry`);
		const builtIn = resolve(schema.properties.clis.properties[id].$ref);
		assert.strictEqual(builtIn.properties.type.const, id);
		const variants = new Map<string, string>();
		for (const rule of schema.definitions.added.allOf) {
			if (rule.if) { variants.set(rule.if.properties.type.const, rule.then.$ref); }
		}
		const added = variants.get(id);
		assert.ok(added, `Added entries of type ${id} have their own field rules`);
		for (const entry of [builtIn, resolve(added)]) {
			assert.strictEqual(entry.properties.model.$ref, '#/definitions/model');
			assert.strictEqual(entry.properties.icon.$ref, '#/definitions/icon');
			assert.strictEqual(entry.additionalProperties, false);
			assert.ok(!Object.hasOwn(entry.properties, 'effort'));
		}
	};

	test('Kimi Code entries accept a model but no reasoning effort (CMD-14)', () => acceptsModelOnly('kimi'));

	test('Qwen Code entries accept a model but no reasoning effort (CMD-14)', () => acceptsModelOnly('qwen'));

	suite('what the panel registers', () => {
		/** What the panel asked of the mocked launch flow besides New Agent. */
		const launchCalls: string[] = [];
		/** The active panel's command registry and the integration-only additions. */
		const registered = (testMode: boolean, launches?: unknown[][]): string[] => {
			const ids: string[] = [];
			const none = { dispose: () => undefined };
			const api = {
				Uri: { joinPath: (base: { path: string }, ...parts: string[]) => ({ path: [base.path, ...parts].join('/') }) },
				l10n: { t: (text: string) => text },
				env: { language: 'en', remoteName: undefined, clipboard: { writeText: async () => undefined } },
				commands: { registerCommand: (id: string) => { ids.push(id); return none; }, executeCommand: async () => undefined },
				window: { registerWebviewViewProvider: () => none, withProgress: async () => undefined },
				workspace: { onDidChangeConfiguration: () => none, onDidChangeWorkspaceFolders: () => none, getConfiguration: () => ({ get: () => undefined }) },
				ThemeIcon: class { constructor(readonly id: string) { } }
			};
			(globalThis as { FACADE_TEST_MODE?: boolean }).FACADE_TEST_MODE = testMode;
			try {
				let newFromPanel: (() => Promise<unknown>) | undefined;
				const { registerFrameworkUi } = withModules({ vscode: api, ...launches ? {
					'../panel': { PanelView: class {
						constructor(_uri: unknown, _model: unknown, act: (what: 'new') => Promise<unknown>) { newFromPanel = () => act('new'); }
						dispose() { }
					} },
					'../pickers/framework': {
						createFrameworkPickers: () => ({ newAgent: async (...args: unknown[]) => void launches.push(args), prefetch: async () => void launchCalls.push('prefetch'), settingsChanged: () => void launchCalls.push('settingsChanged') }),
						createAgentPickers: () => ({})
					}
				} : {} })<typeof import('../ui/commands/index')>(require.resolve('../ui/commands/index'));
				const emitter = new TestEmitter<never>();
				const settings = new TestEmitter<void>();
				const disposables = registerFrameworkUi({
					agents: { list: () => [], get: () => undefined, onDidChange: emitter.event, pins: () => [], reorderPins: () => undefined,
						open: async () => false, stop: async () => undefined,
						setPinned: async () => undefined, rename: async () => undefined },
					locations: { snapshot: () => ({ locations: [], folders: [], pending: false }), resolve: () => undefined,
						refresh: async () => undefined, onDidChange: emitter.event,
						workspaceLocations: () => [], placeOf: (machine, folder) => ({ machine, path: folder, kind: 'folder', label: folder }), locationAt: () => undefined, readFolder: () => assert.fail() },
					pickers: { hostMachineId: () => 'local-id' } as never,
					icons: () => cli => cli,
					onDidActivate: emitter.event, onDidChangeSettings: settings.event, openSettings: async () => undefined,
					workspaceState: {
						get: key => key === 'facade.panel.filter' && launches ? ({
							kind: 'agents', choices: [{ kind: 'directory', machineId: 'gpu-id', folder: '/other', label: 'other' }]
						} as never) : undefined,
						update: async () => undefined
					},
					extensionUri: { path: '/extension' } as never, log: { event: () => undefined },
					notifyError: assert.fail, ready: Promise.resolve(), motion: () => undefined
				});
				void newFromPanel?.();
				if (launches) { settings.fire(); }
				disposables.disposables.forEach(each => each.dispose());
			} finally {
				delete (globalThis as { FACADE_TEST_MODE?: boolean }).FACADE_TEST_MODE;
			}
			return ids;
		};

		test('the Facade Framework panel registers exactly its UI commands from the manifest (CMD-1, E03)', () => {
			const expected = [...PUBLIC, ...HIDDEN].map(([id]) => id).filter(id => !OUTSIDE_PANEL.has(id));
			assert.deepStrictEqual(registered(false).sort(), expected.sort());
		});

		test('PICK-16: New Agent from the filtered empty panel passes no location to the launch flow', () => {
			const launches: unknown[][] = [];
			registered(false, launches);
			assert.deepStrictEqual(launches, [[]]);
		});

		test('PICK-18: the panel prefetches New Agent\'s CLI list once the workspace is loaded and asks again when facade.json changes', async () => {
			launchCalls.splice(0);
			registered(false, []);
			assert.deepStrictEqual(launchCalls, ['settingsChanged']);
			await new Promise(resolve => setImmediate(resolve));
			assert.deepStrictEqual(launchCalls, ['settingsChanged', 'prefetch']);
		});

		test('the integration build adds only state, selectRow, openAgent and probe, which no manifest lists (CMD-16)', () => {
			const shipping = new Set(registered(false));
			const extra = registered(true).filter(id => !shipping.has(id));
			assert.deepStrictEqual(extra.sort(), [...TEST_COMMANDS].sort());
			assert.ok(extra.every(id => !contributes.commands.some((each: { command: string }) => each.command === id)));
		});
	});
});
