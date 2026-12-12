/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import type { CliListArgs, LocationListArgs, MachineInfo, ResumeCandidate, ResumeListArgs, StartArgs, MachineRemoveResult } from '../base/frameworkProtocol';
import type { LaunchPreferences, Location, MachineLocation, WorkspaceFolderInfo } from '../core/ports';
import type { AgentPickerDeps, FrameworkPickerDeps } from '../ui/pickers/framework';
import type { LaunchLocationDeps } from '../ui/pickers/launchLocation';
import { waitFor } from './util';
import { TestEmitter, withModules } from './withModules';

const BACK_BUTTON = { id: 'back' };

/** The editor's quick inputs as the pickers drive them: one shown at a time, the next hiding the one before, as VS Code does. */
class Ui {
	current: Input | undefined;
	readonly commands: unknown[][] = [];
	/** The editor's dialogs as they were asked, with the step up at the time: none, as a dialog hides it. */
	readonly dialogs: { readonly kind: 'warning' | 'addFolder'; readonly args: unknown[]; readonly over: string | undefined }[] = [];
	/** The terminals the editor was asked to open: their name, program and arguments. */
	readonly terminals: { readonly name: string; readonly shellPath: string; readonly shellArgs: readonly string[] }[] = [];
	/** What a modal warning answers: the action chosen, or none for Cancel. */
	answer: string | undefined;
	/** The workspace folders as the editor has them. */
	workspaceFolders: readonly WorkspaceFolderInfo[] = [];
	/** What the editor's own Add Folder to Workspace... does once its dialog is answered: nothing where it is not set, as Cancel. */
	addRootFolder: (() => void) | undefined;
	/** `updateWorkspaceFolders` as it was called; `folders` applies a change the way the editor does, after it was asked. */
	readonly updates: unknown[][] = [];
	folders: ((start: number, deleteCount: number, added: readonly { readonly uri: { readonly path: string } }[]) => void) | undefined;
	/** Whether a Quick Pick has the extension host's internal `update`, as VS Code's has (DEV-2), or one that throws. */
	native: boolean | 'throws' = false;
	/** The editor's name, `vscode.env.appName`: Devin's pickers have their own look (PICK-57). */
	appName = 'Visual Studio Code';
}

type Item = { label: string; description?: string; detail?: string; kind?: number; alwaysShow?: boolean; buttons?: readonly unknown[] } & Record<string, unknown>;

const themeIconId = (item: Item) => (item.iconPath as { readonly id?: string } | undefined)?.id;

class Input {
	title: string | undefined;
	placeholder: string | undefined;
	prompt: string | undefined;
	value = '';
	valueSelection: unknown;
	validationMessage: string | undefined;
	busy = false;
	buttons: readonly unknown[] = [];
	readonly draws: (readonly Item[])[] = [];
	get items(): readonly Item[] { return this.draws.at(-1) ?? []; }
	set items(items: readonly Item[]) { this.draws.push(items); this.activeItems = []; }
	activeItems: readonly Item[] = [];
	keepScrollPosition = false;
	matchOnDescription = false;
	matchOnDetail = false;
	canSelectMany = false;
	selectedItems: readonly Item[] = [];
	shown = false;
	private readonly accepted = new TestEmitter<void>();
	private readonly hidden = new TestEmitter<void>();
	private readonly button = new TestEmitter<unknown>();
	private readonly itemButton = new TestEmitter<{ item: Item; button: unknown }>();
	private readonly changed = new TestEmitter<string>();
	private readonly activeChanged = new TestEmitter<readonly Item[]>();
	private readonly selectionChanged = new TestEmitter<readonly Item[]>();
	readonly onDidChangeSelection = this.selectionChanged.event;
	readonly onDidChangeActive = this.activeChanged.event;
	readonly onDidAccept = this.accepted.event;
	readonly onDidHide = this.hidden.event;
	readonly onDidTriggerButton = this.button.event;
	readonly onDidTriggerItemButton = this.itemButton.event;
	readonly onDidChangeValue = this.changed.event;
	constructor(readonly kind: 'pick' | 'text', private readonly ui: Ui) { }
	show(): void {
		if (this.ui.current && this.ui.current !== this) {
			this.ui.current.hide();
		}
		this.ui.current = this;
		this.shown = true;
	}
	hide(): void {
		if (this.shown) {
			this.shown = false;
			if (this.ui.current === this) {
				this.ui.current = undefined;
			}
			this.hidden.fire();
		}
	}
	dispose(): void { /* nothing held */ }
	labels(): string[] { return this.items.map(item => item.label); }
	item(label: string): Item { return this.items.find(item => item.label === label)!; }
	/** Enter on the item `label`, else on the active item - the first that is not a separator where none is, as VS Code has it. */
	accept(label?: string): void {
		if (label !== undefined) {
			this.activeItems = [this.item(label)];
		} else if (!this.activeItems.length && this.items.length) {
			this.activeItems = this.items.filter(item => item.kind !== -1).slice(0, 1);
		}
		this.accepted.fire();
	}
	type(value: string): void { this.value = value; this.changed.fire(value); }
	/** Moves the keyboard to the `at`th item, as scrolling down the list does. */
	activate(at: number): void { this.activeItems = [this.items[at]]; this.activeChanged.fire(this.activeItems); }
	/** The person checks or unchecks rows of a multi-select: the items `labels` are checked now. */
	check(...labels: string[]): void { this.selectedItems = labels.map(label => this.item(label)); this.selectionChanged.fire(this.selectedItems); }
	back(): void { this.button.fire(BACK_BUTTON); }
	/** Presses `button` on the `at`th item: labels can repeat. */
	press(at: number, button: unknown): void { this.itemButton.fire({ item: this.items[at], button }); }
}

/** A Quick Pick with the internal `update` of VS Code's extension host, recording what it is given for the workbench. */
class NativeInput extends Input {
	readonly updates: unknown[] = [];
	update(properties: unknown): void { this.updates.push(properties); }
}

/** A Quick Pick whose internal `update` refuses what it is given, as one of another editor's might. */
class BrokenInput extends Input {
	update(): void { throw new Error('unknown property hideCheckAll'); }
}

/** A row's badge button: its tooltip and the SVG of its dark and light images. */
function badgeOf(item: Item): { readonly tooltip: string; readonly dark: string; readonly light: string } | undefined {
	const [button] = (item.buttons ?? []) as readonly { readonly tooltip: string; readonly iconPath: { readonly dark: { readonly path: string }; readonly light: { readonly path: string } } }[];
	const svg = (uri: { readonly path: string }) => Buffer.from(uri.path.replace(/^data:image\/svg\+xml;base64,/u, ''), 'base64').toString('utf8');
	return button && { tooltip: button.tooltip, dark: svg(button.iconPath.dark), light: svg(button.iconPath.light) };
}

function vscodeFor(ui: Ui) {
	return {
		env: { language: 'en', get appName() { return ui.appName; } },
		EventEmitter: TestEmitter,
		window: {
			createQuickPick: () => ui.native === 'throws' ? new BrokenInput('pick', ui) : ui.native ? new NativeInput('pick', ui) : new Input('pick', ui),
			createInputBox: () => new Input('text', ui),
			showWarningMessage: async (...args: unknown[]) => { ui.dialogs.push({ kind: 'warning', args, over: ui.current?.placeholder }); return ui.answer; },
			createTerminal: (options: Ui['terminals'][number]) => {
				ui.terminals.push({ name: options.name, shellPath: options.shellPath, shellArgs: options.shellArgs });
				return { show: () => undefined };
			}
		},
		QuickInputButtons: { Back: BACK_BUTTON },
		QuickPickItemKind: { Separator: -1, Default: 0 },
		ThemeIcon: class { constructor(readonly id: string) { } },
		Uri: {
			joinPath: (base: { path: string }, ...parts: string[]) => ({ path: [base.path, ...parts].join('/') }),
			file: (path: string) => ({ path }),
			parse: (uri: string) => ({ path: uri, with: ({ path }: { path: string }) => ({ toString: () => new URL(path, uri).href }) })
		},
		workspace: {
			get workspaceFolders() { return ui.workspaceFolders.map(each => ({ index: each.index, name: each.name, uri: { toString: () => each.uri } })); },
			updateWorkspaceFolders: (start: number, deleteCount: number, ...added: { readonly uri: { readonly path: string } }[]) => {
				ui.updates.push([start, deleteCount, ...added.map(each => each.uri.path)]);
				setImmediate(() => ui.folders?.(start, deleteCount, added));
				return true;
			}
		},
		l10n: { t: (text: string, ...args: unknown[]) => text.replace(/\{(\d+)\}/g, (_, n) => String(args[Number(n)])) },
		commands: {
			executeCommand: async (...args: unknown[]) => {
				ui.commands.push(args);
				if (args[0] === 'workbench.action.addRootFolder') {
					ui.dialogs.push({ kind: 'addFolder', args: [], over: ui.current?.placeholder });
					ui.addRootFolder?.();
				}
			}
		}
	};
}

const SHOP: WorkspaceFolderInfo = { index: 0, name: 'shop', uri: 'file:///shop', path: '/shop' };
const DOCS: WorkspaceFolderInfo = { index: 1, name: 'docs', uri: 'file:///docs', path: '/docs' };
const place = (id: string, label: string, folder: WorkspaceFolderInfo, more: Partial<Location> = {}): Location => ({ id, path: `/${label}`, uri: `file:///${label}`, environment: 'local', label, folders: [folder], kind: 'checkout', opened: false, git: 'ok', ...more });
// The location a folder opened has the folder's own URI, as the catalog gives it
const MAIN = place('loc-main', 'main', SHOP, { opened: true, isMain: true, uri: SHOP.uri });
const LOGIN = place('loc-login', 'login-fix', SHOP, { branch: 'login-fix' });
const GUIDE = place('loc-guide', 'guide', DOCS, { kind: 'folder' });
const settle = () => new Promise(resolve => setImmediate(resolve));

suite('Pickers: New Agent, Change Working Location, Change Name, Filter, Stop Agent (PICK-15, PICK-1, AGENT-12)', () => {
	let ui: Ui;
	let load: <T>(file: string) => T;

	setup(() => {
		ui = new Ui();
		load = withModules({ vscode: vscodeFor(ui) });
	});

	function frameworkPickers(overrides: Partial<FrameworkPickerDeps>) {
		const { createFrameworkPickers } = load<typeof import('../ui/pickers/framework')>(require.resolve('../ui/pickers/framework'));
		const unexpected = () => assert.fail('unexpected picker operation');
		return createFrameworkPickers({
			log: () => {},
			media: { path: '/extension/media' } as never,
			locations: {
				snapshot: () => ({ locations: [], folders: ui.workspaceFolders, pending: false }),
				resolve: unexpected, refresh: unexpected,
				onDidChange: unexpected,
				workspaceLocations: unexpected, placeOf: unexpected, locationAt: unexpected, readFolder: unexpected
			},
			// The tests' workspace folders are paths alone: each counts as a folder on the disk unless a test says otherwise
			preferences: { preferences: () => ({}) }, isFolder: async () => true, projectRanks: () => () => undefined, agentFolders: () => [], isSettingsError: () => false, human: { error: unexpected }, settingsProblem: unexpected,
			hostMachineId: () => 'local-id', machines: () => [],
			listClis: unexpected, listResumes: unexpected, start: unexpected, resume: unexpected,
			select: unexpected, notifyError: unexpected, icons: cli => cli, facade: { terminal: unexpected, removeKey: unexpected }, renameMachine: unexpected, removeMachine: unexpected, notifyWarning: unexpected,
			...overrides
		});
	}

	function agentPickers(overrides: Partial<AgentPickerDeps>) {
		const { createAgentPickers } = load<typeof import('../ui/pickers/framework')>(require.resolve('../ui/pickers/framework'));
		const unexpected = () => assert.fail('unexpected picker operation');
		return createAgentPickers({
			log: () => {},
			media: { path: '/extension/media' } as never,
			locations: {
				snapshot: () => ({ folders: ui.workspaceFolders, locations: [], pending: false }),
				placeOf: (machine, path) => ({ machine, path, kind: 'folder', label: path }),
				locationAt: () => undefined, readFolder: unexpected, refresh: async () => {}
			},
			agents: { get: unexpected, list: unexpected, open: unexpected, stop: unexpected, rename: unexpected, setPinned: unexpected },
			hostMachineId: () => 'local-id', machines: () => [], listResumes: unexpected, resume: unexpected, ready: Promise.resolve(),
			select: unexpected, repeated: () => false, notifyError: unexpected, icons: cli => cli, facade: { terminal: unexpected, removeKey: unexpected }, renameMachine: unexpected, removeMachine: unexpected, notifyWarning: unexpected,
			...overrides
		});
	}

	test('PICK-27: an Enter while the check of the same text is under way waits for that check, never asking Git again', async () => {
		const { Flow } = load<typeof import('../ui/pickers/stepping')>(require.resolve('../ui/pickers/stepping'));
		const asked: string[] = [];
		let answer!: () => void;
		const result = new Flow().text({ title: 'New Worktree', value: '', check: value => {
			asked.push(value);
			return new Promise(resolve => { answer = () => resolve({ prompt: `/repo.worktrees/${value}` }); });
		} });
		const input = ui.current!;
		input.type('feat/x');
		await new Promise(resolve => setTimeout(resolve, 200));
		input.accept();
		await settle();
		answer();
		assert.strictEqual(await result, 'feat/x');
		assert.deepStrictEqual(asked, ['feat/x']);
	});

	test('PICK-35: list ages follow VS Code\'s short words - but just now under 30 s - its unit thresholds and rounding, including old conversations', () => {
		const { ago } = load<typeof import('../ui/presentation')>(require.resolve('../ui/presentation'));
		const now = Date.UTC(2026, 10, 1, 12);
		const cases: readonly [number, string][] = [
			[0, 'just now'], [29.499, 'just now'], [29.5, '30 seconds ago'], [59.499, '59 seconds ago'],
			[59.5, '1 minute ago'], [90, '2 minutes ago'], [300, '5 minutes ago'], [3_599, '60 minutes ago'],
			[3_600, '1 hour ago'], [79_200, '22 hours ago'], [86_399, '24 hours ago'],
			[86_400, '1 day ago'], [259_200, '3 days ago'], [604_799, '7 days ago'],
			[604_800, '1 week ago'], [1_209_600, '2 weeks ago'], [2_591_999, '4 weeks ago'],
			[2_592_000, '1 month ago'], [7_776_000, '3 months ago'], [31_535_999, '12 months ago'],
			[31_536_000, '1 year ago'], [63_072_000, '2 years ago']
		];
		for (const [seconds, expected] of cases) {
			assert.strictEqual(ago(now - seconds * 1_000, now, 'en'), expected, `${seconds} seconds`);
		}
		const future = now + 60_000;
		assert.strictEqual(ago(future, now, 'en'), new Intl.DateTimeFormat('en', { dateStyle: 'medium', timeStyle: 'medium' }).format(future));
	});

	test('PICK-35: time phrases use the shipped editor-language translations', () => {
		const translated = vscodeFor(ui);
		const bundle = JSON.parse(fs.readFileSync(path.resolve(__dirname, '../../../l10n/bundle.l10n.zh-cn.json'), 'utf8')) as Record<string, string>;
		translated.l10n.t = (text, ...args) => (bundle[text] ?? text).replace(/\{(\d+)\}/g, (_, n) => String(args[Number(n)]));
		const { ago } = withModules({ vscode: translated })<typeof import('../ui/presentation')>(require.resolve('../ui/presentation'));
		const now = Date.UTC(2026, 10, 1, 12);
		assert.deepStrictEqual([0, 60, 300, 79_200, 86_400, 1_209_600, 7_776_000, 63_072_000].map(seconds => ago(now - seconds * 1_000, now, 'zh-cn')),
			['刚刚', '1 分钟前', '5 分钟前', '22 小时前', '1 天前', '2 周前', '3 个月前', '2 年前']);
	});

	suite('New Agent', () => {
		test('PICK-15, PICK-17 to PICK-22, PICK-25 to PICK-28: New Agent opens busy at the known workspace folder and starts once with the name and remote worktree chosen', async () => {
			const { FrameworkLocations } = load<typeof import('../host/framework/catalog')>(require.resolve('../host/framework/catalog'));
			const calls: unknown[][] = [];
			const starts: StartArgs[] = [];
			const selected: string[] = [];
			const foldersChanged = new TestEmitter<void>();
			ui.workspaceFolders = [SHOP, DOCS];
			const locations = new FrameworkLocations({
				hostMachineId: () => 'local-id',
				folders: () => ui.workspaceFolders,
				onDidChangeFolders: foldersChanged.event,
				list: async args => {
					if (args.scope?.kind === 'machine') {
						calls.push(['remote locations', args]);
						return { locations: [{ location_id: 'loc-entered', path: '/another/work path', label: 'work path', kind: 'main', source_folder: '/another/work path' }] };
					}
					calls.push(['local locations', args]);
					const shared = { location_id: LOGIN.id, path: LOGIN.path, label: LOGIN.label, kind: 'worktree' as const };
					return { locations: [
						{ location_id: MAIN.id, path: SHOP.path, label: MAIN.label, kind: 'main', source_folder: SHOP.path },
						{ ...shared, source_folder: SHOP.path },
						{ location_id: GUIDE.id, path: DOCS.path, label: GUIDE.label, kind: 'folder', source_folder: DOCS.path },
						{ ...shared, source_folder: DOCS.path }
					] };
				},
				log: { event: assert.fail },
				gone: async () => false
			});
			try {
				await locations.refresh();
				calls.length = 0;
				const pickers = frameworkPickers({
					locations,
					machines: () => [
						{ machine_id: 'local-id', short_id: '11111111', name: 'mbp', selector: 'mbp', state: 'online', connections: [] },
						{ machine_id: 'gpu-id', short_id: '1234abcd', name: 'gpu', selector: '1234abcd', state: 'sleeping', connections: [] }
					],
					listClis: async args => {
						calls.push(['clis', args]);
						const overrides = { model: false, effort: false };
						return { clis: args.scope?.kind === 'machine' ? [
							{ cli: 'muse', display_name: 'Muse Code', available: true, overrides },
							{ cli: 'codex', display_name: 'Codex', available: false, not_installed: true, overrides }
						] : [{ cli: 'codex', display_name: 'Codex', available: true, overrides }] };
					},
					start: async args => { starts.push(args); return 'remote-run'; },
					select: run => selected.push(run)
				});
				const done = pickers.newAgent();
				assert.strictEqual(ui.current!.busy, true);
				assert.strictEqual(ui.current!.items.length, 0);
				ui.current!.accept();
				await settle();
				assert.deepStrictEqual([ui.current!.title, ui.current!.placeholder], ['New Agent', 'Select a CLI to start an agent']);
				assert.deepStrictEqual(ui.current!.labels(), ['Codex', 'Options', 'Location', 'Name']);
				assert.deepStrictEqual([ui.current!.item('Location').description, ui.current!.item('Name').description], ['shop · / · mbp', 'Automatic']);
				assert.deepStrictEqual(calls, [['clis', { folder: SHOP.path, scope: undefined }], ['local locations', { folders: [SHOP.path] }]]);
				ui.current!.accept('Name');
				await settle();
				assert.deepStrictEqual([ui.current!.title, ui.current!.placeholder, ui.current!.prompt], ['New Agent · Name', 'Enter a name or leave blank to use a random name', undefined]);
				ui.current!.type('  Chosen Name  ');
				ui.current!.accept();
				await settle();
				ui.current!.accept('Location');
				await settle();
				assert.deepStrictEqual([ui.current!.title, ui.current!.placeholder], ['New Agent · Location', 'Select where the agent will run']);
				assert.deepStrictEqual(ui.current!.labels(), ['mbp · Local', 'docs', 'shop', 'Options', 'New Location...']);
				assert.strictEqual(ui.current!.activeItems[0]?.label, 'shop');
				ui.current!.accept('New Location...');
				await settle();
				assert.deepStrictEqual([ui.current!.title, ui.current!.placeholder], ['New Location · Machine', 'Select the machine where the agent will run']);
				assert.deepStrictEqual(ui.current!.items.map(item => [item.label, item.description]), [['mbp · Local', undefined], ['gpu', '1234abcd · Sleeping']]);
				assert.deepStrictEqual(ui.current!.items.map(themeIconId), ['device-desktop', 'globe']);
				ui.current!.accept('gpu');
				await settle();
				assert.deepStrictEqual([ui.current!.title, ui.current!.placeholder, ui.current!.prompt], ['New Location · Path · gpu', 'Enter an absolute folder path', undefined]);
				ui.current!.type('/another/work path');
				ui.current!.accept();
				await settle();
				assert.deepStrictEqual([ui.current!.title, ui.current!.placeholder], ['New Agent · Worktree', 'Select a worktree for work path']);
				assert.deepStrictEqual(ui.current!.labels(), ['work path', 'Options', 'New Worktree...']);
				assert.strictEqual(ui.current!.item('work path').description, '/another · Main worktree');
				ui.current!.accept('New Worktree...');
				await settle();
				assert.deepStrictEqual([ui.current!.title, ui.current!.placeholder, ui.current!.prompt], ['New Worktree · work path', 'Enter a name for the new branch', undefined]);
				ui.current!.type('  ');
				ui.current!.accept();
				await settle();
				assert.strictEqual(ui.current!.title, 'New Worktree · work path');
				ui.current!.type('feat/ui');
				ui.current!.back();
				await settle();
				assert.strictEqual(ui.current!.activeItems[0]?.label, 'New Worktree...');
				ui.current!.accept('New Worktree...');
				await settle();
				assert.strictEqual(ui.current!.value, 'feat/ui');
				ui.current!.type('feat/ui');
				ui.current!.accept();
				await settle();
				assert.deepStrictEqual(ui.current!.labels(), ['Muse Code', 'Options', 'Location', 'Name']);
				assert.deepStrictEqual([ui.current!.item('Location').description, ui.current!.item('Name').description], ['feat/ui · New worktree from work path · gpu', 'Chosen Name']);
				assert.deepStrictEqual(starts, []);
				ui.current!.accept('Muse Code');
				await done;
				assert.deepStrictEqual(calls.slice(2), [
					['local locations', { folders: [SHOP.path, DOCS.path] }],
					['local locations', { folders: [LOGIN.path] }],
					['remote locations', { scope: { kind: 'machine', machine: 'gpu-id' }, folders: ['/another/work path'] }],
					['clis', { scope: { kind: 'machine', machine: '1234abcd' }, folder: '/another/work path' }]
				]);
				assert.deepStrictEqual(starts, [{
					cli: 'muse', scope: { kind: 'machine', machine: '1234abcd' }, folder: '/another/work path', name: 'Chosen Name', worktree: 'feat/ui', size: { cols: 80, rows: 24 }
				}]);
				assert.deepStrictEqual(selected, ['remote-run']);
			} finally {
				locations.dispose();
			}
		});

		test('PICK-26, PICK-27: New Location lists every other machine with its state, one needing a sign-in or unavailable too, and a path Facade Framework cannot read there says its reason', async () => {
			const { chooseLocation } = load<typeof import('../ui/pickers/launchLocation')>(require.resolve('../ui/pickers/launchLocation'));
			const { Flow } = load<typeof import('../ui/pickers/stepping')>(require.resolve('../ui/pickers/stepping'));
			const here = { machine: 'local-id', path: '/work/shop', kind: 'folder', label: 'shop' } as const;
			const refusal = "SSH needs interaction. Run 'facade machine add me@lab.lab'.";
			const reads: [string, string][] = [];
			const deps: LaunchLocationDeps = {
				projectRanks: () => () => undefined,
				log: () => {},
				hostMachineId: () => 'local-id',
				machines: () => [
					{ machine_id: 'local-id', short_id: '11111111', name: 'mbp', selector: 'mbp', state: 'online', connections: [] },
					{ machine_id: 'lab-id', short_id: '22222222', name: 'lab', selector: 'lab', state: 'ssh_interaction_required', connections: [] },
					{ machine_id: 'edge-id', short_id: '33333333', name: 'edge', selector: 'edge', state: 'unreachable', connections: [] }
				],
				agentFolders: () => [],
				human: { error: () => assert.fail('no notification') },
				locations: {
					snapshot: () => ({ locations: [], folders: [], pending: false }),
					workspaceLocations: () => [here], refresh: async () => undefined, locationAt: () => undefined,
					placeOf: (machine: string, path: string) => ({ machine, path, kind: 'folder', label: path }),
					// Facade Framework's refusal of a read on a machine that needs a sign-in, as errorOf words it
					readFolder: async (machine: string, folder: string) => { reads.push([machine, folder]); throw new Error(refusal); }
				} as never
			};
			const flow = new Flow();
			const choosing = chooseLocation(deps, flow, { location: here });
			await waitFor(() => ui.current?.title === 'New Agent · Location' && !ui.current.busy);
			ui.current!.accept('New Location...');
			await waitFor(() => ui.current?.title === 'New Location · Machine');
			assert.deepStrictEqual(ui.current!.items.map(item => [item.label, item.description]),
				[['mbp · Local', undefined], ['lab', 'Sign-in required'], ['edge', 'Unavailable']]);
			ui.current!.accept('lab');
			await waitFor(() => ui.current?.title === 'New Location · Path · lab');
			ui.current!.type('/srv/work');
			await waitFor(() => !!ui.current?.validationMessage);
			assert.deepStrictEqual([ui.current!.validationMessage, reads], [`Facade Code could not read the selected folder: ${refusal.slice(0, -1)}. Check that the folder exists and that you have access to it.`, [['lab-id', '/srv/work']]]);
			flow.close();
			await choosing;
		});

		test('PICK-26: same-name machines keep their canonical selectors, including a saved sleeping machine', async () => {
			const { FrameworkLocations } = load<typeof import('../host/framework/catalog')>(require.resolve('../host/framework/catalog'));
			const localId = '11111111-0000-4000-8000-000000000000';
			const first: MachineInfo = {
				machine_id: '22222222-0000-4000-8000-000000000000', short_id: '22222222', name: 'buildbox', selector: '22222222', state: 'online', connections: []
			};
			const second: MachineInfo = {
				machine_id: '33333333-0000-4000-8000-000000000000', short_id: '33333333', name: 'buildbox',
				selector: '33333333-0000-4000-8000-000000000000', state: 'sleeping', connections: []
			};
			const local: MachineInfo = { machine_id: localId, short_id: '11111111', name: 'editor', selector: 'editor', state: 'online', route: [], connections: [
				{ machine_id: second.machine_id, initiator_machine_id: localId, kind: 'saved', transport: { kind: 'ssh', ssh_destination: 'buildbox', ssh_args: [] }, state: 'disconnected' }
			] };
			const targets = [{ machine: first, home: '/home/first' }, { machine: second, home: '/home/second' }];
			const queries: [string, LocationListArgs | CliListArgs][] = [];
			const starts: StartArgs[] = [];
			const selected: string[] = [];
			const scope = (machine: string) => ({ kind: 'machine', machine });
			ui.workspaceFolders = [DOCS];
			const locations = new FrameworkLocations({
				hostMachineId: () => local.machine_id,
				folders: () => ui.workspaceFolders,
				onDidChangeFolders: new TestEmitter<void>().event,
				list: async args => {
					if (args.scope?.kind !== 'machine') {
						return { locations: [{ location_id: GUIDE.id, path: DOCS.path, label: 'docs', kind: 'folder', source_folder: DOCS.path }] };
					}
					queries.push(['location.list', args]);
					const selector = args.scope.machine;
					const found = targets.find(({ machine }) => machine.machine_id === selector);
					assert.ok(found);
					// PICK-28: a canonical path on the peer cannot replace the alias that was entered.
					if (found.machine === second) {
						return { locations: [{ location_id: 'loc-other', path: '/resolved/project', label: 'project', kind: 'main' }] };
					}
					return { locations: [{ location_id: 'loc-home', path: found.home, label: 'Login home', kind: 'folder' }] };
				},
				log: { event: assert.fail },
				gone: async () => false
			});
			try {
				const { newAgent } = frameworkPickers({
					locations, hostMachineId: () => local.machine_id, machines: () => [local, first, second],
					listClis: async args => {
						queries.push(['cli.list', args]);
						return { clis: [{ cli: 'claude', display_name: args.scope?.kind === 'machine' ? 'Remote Claude' : 'Claude Code', available: true, overrides: { model: false, effort: false } }] };
					},
					start: async args => { starts.push(args); return 'remote-run'; },
					select: run => selected.push(run)
				});
				for (const [index, { home }] of targets.entries()) {
					const done = newAgent();
					await settle();
					assert.strictEqual(ui.current!.labels()[0], 'Claude Code');
					ui.current!.accept('Location');
					await settle();
					ui.current!.accept('New Location...');
					await settle();
					const picker = ui.current!;
					assert.deepStrictEqual(picker.items.map(item => [item.label, item.description]), [
						['editor · Local', undefined], ['buildbox', `${first.selector} · Online`], ['buildbox', `${second.selector} · Sleeping`]
					]);
					picker.activate(index + 1);
					picker.accept();
					await settle();
					assert.strictEqual(ui.current!.title, 'New Location · Path · buildbox');
					ui.current!.type(home);
					ui.current!.accept();
					await settle();
					assert.deepStrictEqual(ui.current!.labels(), ['Remote Claude', 'Options', 'Location', 'Name']);
					ui.current!.accept('Remote Claude');
					await done;
				}
				assert.deepStrictEqual(queries, [
					['cli.list', { folder: DOCS.path, scope: undefined }],
					['location.list', { scope: scope(first.machine_id), folders: [targets[0].home] }], ['cli.list', { scope: scope(first.selector), folder: targets[0].home }],
					['cli.list', { folder: DOCS.path, scope: undefined }],
					['location.list', { scope: scope(second.machine_id), folders: [targets[1].home] }], ['cli.list', { scope: scope(second.selector), folder: targets[1].home }]
				]);
				assert.deepStrictEqual(starts, targets.map(({ machine, home }) => ({ scope: scope(machine.selector), folder: home, cli: 'claude', size: { cols: 80, rows: 24 } })));
				assert.deepStrictEqual(selected, ['remote-run', 'remote-run']);
			} finally {
				locations.dispose();
			}
		});

		/** A catalog whose workspace folders are already known. */
		function launchCatalog(folders: () => readonly WorkspaceFolderInfo[]): FrameworkPickerDeps['locations'] {
			const unexpected = () => assert.fail('unexpected catalog operation');
			const placeOf = (machine: string, path: string): MachineLocation => ({ machine, path, kind: 'folder', label: path.split('/').pop()! });
			return {
				snapshot: () => ({ locations: [], folders: folders(), pending: false }),
				placeOf,
				readFolder: async (machine, folder) => ({ location: placeOf(machine, folder) }),
				workspaceLocations: () => folders().map(folder => placeOf('local-id', folder.path)),
				refresh: async () => undefined,
				onDidChange: () => ({ dispose: () => undefined }),
				resolve: unexpected, locationAt: placeOf
			};
		}
		const online = (machine_id: string, name: string, state: MachineInfo['state'] = 'online'): MachineInfo => ({ machine_id, short_id: machine_id.slice(0, 8), name, selector: name, state, connections: [] });
		const codex = { cli: 'codex', display_name: 'Codex', available: true, overrides: { model: false, effort: false } };

		test('PICK-58: New Agent Here prefers the originating CLI and exact worktree, with project and unavailable CLI fallbacks', async () => {
			const main: MachineLocation = { machine: 'remote', path: '/code/shop', kind: 'main', label: 'shop' };
			const fix: MachineLocation = { ...main, path: '/code/wt/fix', kind: 'worktree', label: 'fix', mainPath: main.path, repository: 'shop' };
			const starts: StartArgs[] = [];
			const { newAgent } = frameworkPickers({
				machines: () => [{ ...online('remote', 'gpu'), selector: 'gpu.lab' }],
				preferences: { preferences: () => ({ cli: 'codex', localFolder: '/unrelated' }) },
				listClis: async () => ({ clis: [codex, { ...codex, cli: 'claude', display_name: 'Claude Code' }] }),
				start: async args => { starts.push(args); return 'new'; }, select: () => {}
			});
			const first = newAgent({ kind: 'agent', location: fix, cli: 'claude' });
			await settle();
			assert.strictEqual(ui.current!.item('Location').description, 'fix · shop · gpu');
			assert.strictEqual(ui.current!.item('Name').description, 'Automatic');
			assert.strictEqual(ui.current!.activeItems[0]?.label, 'Claude Code');
			assert.strictEqual(starts.length, 0);
			ui.current!.accept();
			await first;
			for (const source of [{ kind: 'agent' as const, location: fix, cli: 'absent' }, { kind: 'project' as const, location: main }]) {
				const done = newAgent(source);
				await settle();
				assert.strictEqual(ui.current!.activeItems[0]?.label, 'Codex');
				ui.current!.accept();
				await done;
			}
			assert.deepStrictEqual(starts.map(each => [each.cli, each.folder, each.scope]), ['claude', 'codex', 'codex'].map((cli, i) =>
				[cli, i === 2 ? main.path : fix.path, { kind: 'machine', machine: 'gpu.lab' }]));
		});

		test('PICK-16 to PICK-18: New Agent checks the saved local folder and each workspace folder on disk, reads only unknown kinds and lists CLIs once per open', async () => {
			const root = fs.mkdtempSync(path.join(os.tmpdir(), 'facade-picker-'));
			/** The workspace folders this test has deleted; every other path is checked on the disk. */
			const deleted = new Set<string>();
			const last = path.join(root, 'last');
			const file = path.join(root, 'file');
			fs.mkdirSync(last);
			fs.writeFileSync(file, '');
			let folders: readonly WorkspaceFolderInfo[] = [SHOP, DOCS];
			let preferences: LaunchPreferences = { cli: 'claude', localFolder: last };
			const legacy = { start: { machine: 'gpu-id', folder: '/gpu/work' } };
			const base = launchCatalog(() => folders);
			const asked: unknown[] = [];
			const { newAgent } = frameworkPickers({
				locations: {
					...base,
					locationAt: (machine, folder) => folder !== last ? base.placeOf(machine, folder) : undefined,
					readFolder: async (machine, folder) => {
						asked.push(['locations', machine, folder]);
						return { location: { ...base.placeOf(machine, folder), kind: 'worktree', repository: 'repo' } };
					}
				},
				preferences: { preferences: () => ({ ...preferences, ...legacy }) },
				isFolder: async folder => [SHOP.path, DOCS.path].includes(folder) ? !deleted.has(folder)
					: fs.promises.stat(folder).then(info => info.isDirectory(), () => false),
				machines: () => [online('local-id', 'mbp'), online('gpu-id', 'gpu')],
				listClis: async args => {
					asked.push(['clis', args.scope, args.folder]);
					return { clis: [codex, { ...codex, cli: 'claude', display_name: 'Claude Code' }] };
				}
			});
			const opensAt = async (folder: string) => {
				const done = newAgent();
				assert.deepStrictEqual([ui.current!.busy, ui.current!.labels()], [true, []]);
				await waitFor(() => !!ui.current && !ui.current.busy);
				const picker = ui.current!;
				assert.deepStrictEqual(picker.labels(), ['Codex', 'Claude Code', 'Options', 'Location', 'Name']);
				assert.strictEqual(picker.activeItems[0]?.label, 'Claude Code');
				assert.strictEqual((picker.item('Location').iconPath as { id: string }).id, 'facade-worktree');
				picker.hide();
				await done;
				assert.deepStrictEqual(asked.splice(0).sort(), [['clis', undefined, folder], ['locations', 'local-id', folder]]);
			};
			try {
				await opensAt(last);
				await opensAt(last);
				preferences = { ...preferences, localFolder: path.join(root, 'missing') };
				await opensAt(SHOP.path);
				preferences = { ...preferences, localFolder: file };
				await opensAt(SHOP.path);
				// A workspace folder deleted since the window opened is passed over for the next one, then the home folder
				deleted.add(SHOP.path);
				await opensAt(DOCS.path);
				deleted.add(DOCS.path);
				await opensAt(os.homedir());
				folders = [];
				await opensAt(os.homedir());
			} finally {
				fs.rmSync(root, { recursive: true, force: true });
			}
		});

		test('PICK-18: New Agent draws the kept CLI list at once, asks again only after drawing, never redraws, and the next New Agent and a facade.json change use the answer', async () => {
			const claude = { ...codex, cli: 'claude', display_name: 'Claude Code' };
			const gemini = { ...codex, cli: 'gemini', display_name: 'Gemini CLI' };
			const answers: ReturnType<typeof Promise.withResolvers<{ clis: (typeof codex)[] }>>[] = [];
			const asked: { folder: string | undefined; drawn: boolean }[] = [];
			const { newAgent, settingsChanged } = frameworkPickers({
				locations: launchCatalog(() => [SHOP]),
				preferences: { preferences: () => ({ cli: 'claude' }) },
				listClis: args => {
					const picker = ui.current;
					asked.push({ folder: args.folder, drawn: !!picker && picker.draws.some(items => items.length > 0) });
					const answer = Promise.withResolvers<{ clis: (typeof codex)[] }>();
					answers.push(answer);
					return answer.promise;
				}
			});
			const opened = async () => {
				const done = newAgent();
				await settle();
				return { picker: ui.current!, done };
			};

			// No list kept yet: busy and empty until the answer, then drawn once
			const first = await opened();
			assert.deepStrictEqual([first.picker.busy, first.picker.labels(), asked.splice(0)], [true, [], [{ folder: SHOP.path, drawn: false }]]);
			answers.shift()!.resolve({ clis: [codex] });
			await settle();
			assert.deepStrictEqual([first.picker.busy, first.picker.labels()], [false, ['Codex', 'Options', 'Location', 'Name']]);
			first.picker.hide();
			await first.done;

			// Kept: drawn before any call, the cursor on the last CLI used where the kept list has it
			const second = await opened();
			assert.deepStrictEqual([second.picker.busy, second.picker.labels(), asked.splice(0)],
				[false, ['Codex', 'Options', 'Location', 'Name'], [{ folder: SHOP.path, drawn: true }]]);
			answers.shift()!.resolve({ clis: [codex, claude] });
			await settle();
			assert.deepStrictEqual([second.picker.labels(), second.picker.draws.filter(items => items.length).length], [['Codex', 'Options', 'Location', 'Name'], 1],
				'the background answer leaves the open picker as it is');
			second.picker.hide();
			await second.done;

			const third = await opened();
			assert.deepStrictEqual([third.picker.labels(), third.picker.activeItems[0]?.label], [['Codex', 'Claude Code', 'Options', 'Location', 'Name'], 'Claude Code']);
			answers.shift()!.resolve({ clis: [codex, claude] });
			third.picker.hide();
			await third.done;
			asked.splice(0);

			settingsChanged();
			assert.deepStrictEqual(asked.splice(0), [{ folder: SHOP.path, drawn: false }]);
			answers.shift()!.resolve({ clis: [gemini] });
			await settle();
			const fourth = await opened();
			assert.deepStrictEqual(fourth.picker.labels(), ['Gemini CLI', 'Options', 'Location', 'Name']);
			answers.shift()!.reject(new Error('settings unreadable'));
			fourth.picker.hide();
			await fourth.done;

			// A failed answer forgets the kept list: the next New Agent waits for its own again
			const fifth = await opened();
			assert.deepStrictEqual([fifth.picker.busy, fifth.picker.labels()], [true, []]);
			answers.shift()!.resolve({ clis: [codex] });
			fifth.picker.hide();
			await fifth.done;
		});

		test('PICK-18: the window\'s prefetch keeps the list of the folder New Agent opens at, so the first New Agent is drawn at once', async () => {
			const asked: string[] = [];
			const { newAgent, prefetch } = frameworkPickers({
				locations: launchCatalog(() => [SHOP, DOCS]),
				listClis: async args => { asked.push(args.folder!); return { clis: [codex] }; }
			});
			await prefetch();
			assert.deepStrictEqual(asked.splice(0), [SHOP.path]);
			const done = newAgent();
			await settle();
			assert.deepStrictEqual([ui.current!.busy, ui.current!.labels(), asked], [false, ['Codex', 'Options', 'Location', 'Name'], [SHOP.path]]);
			ui.current!.hide();
			await done;
		});

		test('PICK-25: Location draws cached local and peer folders, updates their kinds in place, keeps the cursor and logs a failed refresh', async () => {
			ui.native = true;
			let answer = Promise.resolve();
			let workspaceReads = 0;
			let agents = [
				{ machine: 'local-id', folder: '/work/local' },
				{ machine: 'remote', folder: '/work.wt/api' }, { machine: 'remote', folder: '/work.wt/api' },
				{ machine: 'remote', folder: '/work/notes' }
			];
			const changed = new TestEmitter<void>();
			const catalog = launchCatalog(() => [SHOP, DOCS]);
			const shop = { ...catalog.placeOf('local-id', SHOP.path), kind: 'main' as const };
			let workspaceRows = [shop, catalog.placeOf('local-id', DOCS.path)];
			const peerReads: string[][] = [];
			const api = { machine: 'remote', path: '/work.wt/api', kind: 'worktree' as const, label: 'api', repository: 'work', mainPath: '/work' };
			let apiKnown = false;
			const errors: string[] = [];
			const cliFolders: (string | undefined)[] = [];
			const { newAgent } = frameworkPickers({
				locations: {
					...catalog,
					workspaceLocations: () => workspaceRows,
					locationAt: (machine, folder) => folder === api.path && !apiKnown ? undefined : catalog.placeOf(machine, folder),
					placeOf: (machine, folder) => folder === api.path && apiKnown ? api : catalog.placeOf(machine, folder),
					readFolder: async (machine, folder) => ({ location: catalog.placeOf(machine, folder) }),
					onDidChange: changed.event,
					refresh: async (requested = []) => {
						workspaceReads++;
						for (const { machine, folder } of requested) { if (machine === 'remote') { peerReads.push([machine, folder]); } }
						await answer;
						apiKnown = true;
					}
				},
				agentFolders: () => agents,
				listClis: async args => { cliFolders.push(args.folder); return { clis: [codex] }; },
				human: { error: assert.fail }, log: text => errors.push(text)
			});
			const done = newAgent();
			await settle();
			const pending = Promise.withResolvers<void>();
			answer = pending.promise;
			ui.current!.accept('Location');
			await settle();
			const picker = ui.current!;
			assert.strictEqual(picker.title, 'New Agent · Location');
			assert.strictEqual(picker.busy, true);
			assert.deepStrictEqual(picker.labels(), ['This machine · Local', 'docs', 'local', 'shop', 'remote', 'notes', 'Options', 'New Location...']);
			assert.strictEqual(picker.draws.length, 1);
			assert.deepStrictEqual(peerReads.sort(), [['remote', api.path], ['remote', '/work/notes']].sort());
			assert.ok(!picker.item('api'), 'wait for the project before showing a possible worktree');
			picker.activate(2);
			const active = picker.activeItems[0];
			workspaceRows = [
				{ ...shop, kind: 'main' }, catalog.placeOf('local-id', DOCS.path),
				{ machine: 'local-id', path: '/shop.wt/fix', kind: 'worktree', label: 'fix', mainPath: SHOP.path, repository: 'shop' }
			];
			pending.resolve();
			await settle();
			assert.deepStrictEqual(picker.labels(), ['This machine · Local', 'docs', 'local', 'shop', 'remote', 'notes', 'work', 'Options', 'New Location...']);
			assert.strictEqual((picker.item('work').iconPath as { id: string }).id, 'facade-repo');
			assert.strictEqual(picker.item('work').description, '/');
			assert.strictEqual(badgeOf(picker.item('work'))?.tooltip, '2 agents');
			assert.strictEqual(picker.activeItems[0]?.label, active.label);
			assert.strictEqual(picker.keepScrollPosition, true);
			assert.strictEqual(picker.busy, false);
			agents = [{ machine: 'remote', folder: '/work/changed' }];
			changed.fire();
			assert.strictEqual(picker.draws.length, 2);
			picker.back();
			await settle();
			answer = Promise.reject(new Error('workspace unavailable'));
			ui.current!.accept('Location');
			await settle();
			// The step stays up, no longer busy, with what memory has and New Location...; Back returns to New Agent as it was
			const failed = ui.current!;
			assert.deepStrictEqual([failed.title, failed.busy, failed.labels().includes('shop'), failed.labels().slice(-2)],
				['New Agent · Location', false, true, ['Options', 'New Location...']]);
			assert.deepStrictEqual(errors, ['Could not refresh locations: workspace unavailable']);
			failed.back();
			await settle();
			assert.deepStrictEqual(ui.current!.labels(), ['Codex', 'Options', 'Location', 'Name']);
			assert.deepStrictEqual([workspaceReads, cliFolders], [2, [SHOP.path]]);
			ui.current!.hide();
			await done;
		});

		test('PICK-25, PICK-55: Location lists the readable workspace folder when the other folder is missing', async () => {
			const { FrameworkLocations } = load<typeof import('../host/framework/catalog')>(require.resolve('../host/framework/catalog'));
			const calls: LocationListArgs[] = [];
			const errors: string[] = [];
			ui.workspaceFolders = [SHOP, DOCS];
			const locations = new FrameworkLocations({
				hostMachineId: () => 'local-id',
				folders: () => ui.workspaceFolders,
				onDidChangeFolders: new TestEmitter<void>().event,
				list: async args => {
					calls.push(args);
					if (args.folders?.includes(DOCS.path)) { throw new Error('the folder /docs does not exist'); }
					return { locations: [{ location_id: MAIN.id, path: SHOP.path, label: SHOP.name, kind: 'main', source_folder: SHOP.path }] };
				},
				log: { event: () => undefined },
				gone: async folder => folder === DOCS.path
			});
			const { newAgent } = frameworkPickers({ locations, listClis: async () => ({ clis: [codex] }), human: { error: text => errors.push(text) } });
			try {
				await locations.readFolder('local-id', SHOP.path);
				calls.length = 0;
				const done = newAgent();
				try {
					await settle();
					ui.current!.accept('Location');
					await settle();
					assert.deepStrictEqual(errors, []);
					assert.deepStrictEqual(ui.current!.labels(), ['This machine · Local', 'shop', 'Options', 'New Location...']);
					assert.deepStrictEqual(calls, [{ folders: [SHOP.path] }, { folders: [SHOP.path, DOCS.path] }, { folders: [SHOP.path] }, { folders: [DOCS.path] }]);
				} finally {
					ui.current?.hide();
					await done;
				}
			} finally {
				locations.dispose();
			}
		});

		test('PICK-24, DEV-2: with the editor\'s update, the Location step\'s rows end with a badge of the agents running there, where any run, and a click on it chooses the row', async () => {
			ui.native = true;
			const asked: string[] = [];
			const { newAgent } = frameworkPickers({
				locations: launchCatalog(() => [DOCS, SHOP]),
				agentFolders: () => [{ machine: 'local-id', folder: SHOP.path }, { machine: 'local-id', folder: SHOP.path }],
				listClis: async args => { asked.push(args.folder ?? ''); return { clis: [codex] }; }
			});
			const done = newAgent();
			await settle();
			ui.current!.accept('Location');
			await settle();
			const picker = ui.current as NativeInput;
			assert.strictEqual(picker.draws.length, 1, 'PICK-25: unchanged projects keep their original rows');
			const rows = picker.items.map(item => [item.label, item.description, badgeOf(item)?.tooltip]);
			const updates = [...picker.updates];
			picker.press(picker.items.findIndex(item => item.label === 'shop'), picker.item('shop').buttons![0]);
			await settle();
			assert.deepStrictEqual([ui.current!.title, ui.current!.item('Location').description], ['New Agent', 'shop · / · This machine']);
			ui.current!.hide();
			await done;
			assert.deepStrictEqual(updates, [{ hideCheckAll: true }]);
			assert.deepStrictEqual(rows, [
				['This machine · Local', undefined, undefined], ['docs', '/', undefined], ['shop', '/', '2 agents'],
				['Options', undefined, undefined], ['New Location...', undefined, undefined]
			]);
			assert.deepStrictEqual(asked, [DOCS.path, SHOP.path]);
		});

		test('PICK-57: in Devin, New Agent shows no icon on any row, so that its rows line up, and its Location step says its counts in words, its rows keeping their icons', async () => {
			ui.appName = 'Devin';
			ui.native = true;
			const { newAgent } = frameworkPickers({
				locations: launchCatalog(() => [SHOP]),
				agentFolders: () => [{ machine: 'local-id', folder: SHOP.path }],
				listClis: async () => ({ clis: [codex] })
			});
			const done = newAgent();
			await settle();
			const opened = ui.current!.items.filter(item => item.kind !== -1).map(item => [item.label, 'iconPath' in item]);
			ui.current!.accept('Location');
			await settle();
			const picker = ui.current as NativeInput;
			const rows = picker.items.map(item => [item.label, item.description, (item.iconPath as { readonly id?: string } | undefined)?.id, item.buttons?.length ?? 0]);
			picker.hide();
			await done;
			assert.deepStrictEqual(opened, [['Codex', false], ['Location', false], ['Name', false]]);
			assert.deepStrictEqual(rows, [
				['This machine · Local', undefined, undefined, 0], ['shop', '/ · 1 agent', 'facade-folder', 0],
				['Options', undefined, undefined, 0], ['New Location...', undefined, 'add', 0]
			]);
			assert.deepStrictEqual(picker.updates, [{ hideCheckAll: true }]);
		});

		test('PICK-24, PICK-4, PICK-28: the Location step combines worktrees, follows project order and opens the selected checkout', async () => {
			const fix: MachineLocation = { machine: 'local-id', path: '/x/app.wt/fix', kind: 'worktree', label: 'fix', repository: 'app', mainPath: '/x/app' };
			const catalog = launchCatalog(() => [DOCS]);
			const main: MachineLocation = { machine: 'local-id', path: '/x/app', kind: 'main', label: 'app' };
			const idle = { ...fix, path: '/x/app.wt/alpha', label: 'alpha' };
			const loading = Promise.withResolvers<void>();
			let reads = 0;
			const { newAgent } = frameworkPickers({
				locations: {
					...catalog, placeOf: (machine, folder) => folder === fix.path ? fix : catalog.placeOf(machine, folder),
					readFolder: async (machine, folder) => {
						if (folder !== main.path) { return catalog.readFolder(machine, folder); }
						reads++;
						await loading.promise;
						return { location: main, repository: 'app', checkouts: [main, fix, idle] };
					}
				},
				projectRanks: () => location => location.path === DOCS.path ? 0 : location.path === '/x/app' ? 1 : undefined,
				agentFolders: () => [{ machine: 'local-id', folder: os.homedir() }, { machine: 'local-id', folder: fix.path }],
				listClis: async () => ({ clis: [codex] })
			});
			const done = newAgent();
			await settle();
			ui.current!.accept('Location');
			await settle();
			assert.deepStrictEqual(ui.current!.labels(), ['This machine · Local', 'docs', 'app',
				process.platform === 'win32' ? path.basename(os.homedir()) : '~', 'Options', 'New Location...']);
			const location = ui.current!;
			location.accept('app');
			await settle();
			assert.strictEqual(ui.current, location, 'keep Location visible until the whole list is ready');
			assert.strictEqual(location.busy, true);
			location.accept('app');
			loading.resolve();
			await settle();
			assert.strictEqual(ui.current!.draws.length, 1);
			assert.strictEqual(ui.current!.busy, false);
			assert.deepStrictEqual(ui.current!.labels(), ['app', 'alpha', 'fix', 'Options', 'New Worktree...']);
			assert.strictEqual(ui.current!.item('alpha').description, '/x/app.wt');
			assert.strictEqual(ui.current!.item('fix').description, '/x/app.wt · 1 agent');
			ui.current!.back();
			await settle();
			assert.strictEqual(ui.current!.activeItems[0]?.label, 'app');
			ui.current!.accept('app');
			await settle();
			assert.strictEqual(reads, 1, 'Back reuses the full repository report');
			ui.current!.accept('fix');
			await settle();
			assert.strictEqual(ui.current!.item('Location').description, 'fix · app · This machine');
			ui.current!.accept('Location');
			await settle();
			assert.strictEqual(ui.current!.activeItems[0]?.label, 'app');
			ui.current!.accept('app');
			await settle();
			assert.strictEqual(ui.current!.activeItems[0]?.label, 'fix');
			ui.current!.hide();
			await done;
		});

		test('PICK-28: a complete remote report opens at once while other machines load, and Back or Escape cancels a pending choice', async () => {
			const main: MachineLocation = { machine: 'remote', path: '/srv/app', label: 'app', kind: 'main' };
			const idle: MachineLocation = { machine: 'remote', path: '/srv/idle', label: 'idle', kind: 'worktree', mainPath: main.path };
			const catalog = launchCatalog(() => [DOCS]);
			for (const action of ['ready', 'back', 'escape', 'failed']) {
				const other = Promise.withResolvers<void>();
				const pending = Promise.withResolvers<void>();
				const errors: string[] = [];
				let reads = 0;
				const { newAgent } = frameworkPickers({
					locations: {
						...catalog, placeOf: (machine, folder) => machine === main.machine ? main : catalog.placeOf(machine, folder),
						refresh: async (_, report) => {
							if (action === 'ready') { report?.([main, idle]); }
							await other.promise;
						},
						readFolder: async (machine, folder) => {
							if (machine !== main.machine) { return catalog.readFolder(machine, folder); }
							reads++;
							if (action === 'failed') { throw new Error('offline'); }
							await pending.promise;
							return { location: main, checkouts: [main, idle] };
						}
					},
					agentFolders: () => [{ machine: main.machine, folder: main.path }],
					listClis: async () => ({ clis: [codex] }),
					log: message => errors.push(message)
				});
				const done = newAgent();
				await settle();
				ui.current!.accept('Location');
				await settle();
				const location = ui.current!;
				location.accept('app');
				await settle();
				if (action === 'ready' || action === 'failed') {
					assert.strictEqual(reads, action === 'ready' ? 0 : 1);
					assert.strictEqual(ui.current!.draws.length, 1);
					assert.deepStrictEqual(ui.current!.labels(), ['app', ...action === 'ready' ? ['idle'] : [], 'Options', 'New Worktree...']);
					if (action === 'failed') { assert.match(errors[0], /offline/); }
				} else {
					assert.strictEqual(ui.current, location);
					if (action === 'back') { location.back(); } else { location.hide(); }
				}
				other.resolve();
				pending.resolve();
				await settle();
				if (action === 'back') { assert.strictEqual(ui.current?.title, 'New Agent'); }
				if (action === 'escape') { assert.strictEqual(ui.current, undefined); }
				ui.current?.hide();
				await done;
			}
		});

		test('AGENT-5: a start Facade Framework refuses selects no card and says Could not start {0}: {1}., with Edit in facade.json where the settings file caused it', async () => {
			const said: unknown[][] = [];
			const sent: StartArgs[] = [];
			const settingsError = new Error('facade.json line 3: unexpected token.');
			const refusals = [new Error('branch feat/x already exists.'), settingsError];
			const { newAgent } = frameworkPickers({
				locations: launchCatalog(() => [SHOP]),
				listClis: async () => ({ clis: [{ ...codex, display_name: 'Codex CLI' }] }),
				start: async args => { sent.push(args); throw refusals.shift(); },
				isSettingsError: error => error === settingsError,
				human: { error: (text, options) => said.push([text, options]) }
			});
			for (let attempt = 0; attempt < 2; attempt++) {
				const done = newAgent();
				await settle();
				ui.current!.accept('Codex CLI');
				await done;
				assert.strictEqual(ui.current, undefined, 'the picker closed as the start was sent');
			}
			assert.deepStrictEqual(sent.map(args => [args.cli, args.folder]), [['codex', SHOP.path], ['codex', SHOP.path]]);
			assert.deepStrictEqual(said, [
				['Facade Code could not start Codex CLI: branch feat/x already exists. Fix the reported problem and try again.', { settingsFile: false }],
				['Facade Code could not start Codex CLI: facade.json line 3: unexpected token. Select Edit in facade.json to correct the configuration.', { settingsFile: true }]
			]);
		});

		test('PICK-20: an empty local list and a failed local read offer Open Settings and retain both Options', async () => {
			for (const problem of ['empty', 'folder', 'clis']) {
				const log: string[] = [];
				const catalog = launchCatalog(() => [SHOP]);
				const { newAgent } = frameworkPickers({
					locations: { ...catalog, locationAt: () => undefined, readFolder: async (machine, folder) => {
						if (problem === 'folder') { throw new Error('folder unavailable'); }
						return { location: catalog.placeOf(machine, folder) };
					} },
					listClis: async () => { if (problem === 'clis') { throw new Error('CLI list unavailable'); } return { clis: [] }; },
					log: line => log.push(line)
				});
				const done = newAgent();
				await settle();
				assert.deepStrictEqual(ui.current!.labels(), ['Open Settings', 'Options', 'Location', 'Name']);
				assert.strictEqual(ui.current!.placeholder, problem === 'empty' ? 'No CLIs are available on this machine. Install or configure a CLI to start an agent.'
					: problem === 'folder' ? 'Facade Code could not read the selected folder. Select Location to choose another folder.' : 'Facade Code could not load the CLI list on this machine. Run New Agent to try again.');
				assert.strictEqual(log.length, problem === 'empty' ? 0 : 1);
				ui.current!.accept('Open Settings');
				await done;
				assert.strictEqual(ui.commands.at(-1)?.[0], 'facade.openSettings');
			}
		});

		test('PICK-20: a failed remote CLI read names the machine and keeps the Location and Name options', async () => {
			const log: string[] = [];
			const { newAgent } = frameworkPickers({
				locations: launchCatalog(() => [SHOP]), machines: () => [online('remote', 'gpu')],
				agentFolders: () => [{ machine: 'remote', folder: '/srv/remote-project' }],
				listClis: async args => {
					if (args.scope) { throw new Error('remote list unavailable'); }
					return { clis: [codex] };
				}, log: line => log.push(line)
			});
			const done = newAgent();
			await settle();
			ui.current!.accept('Location');
			await settle();
			ui.current!.accept('remote-project');
			await settle();
			assert.strictEqual(ui.current!.placeholder, 'Facade Code could not load the CLI list on gpu. Run New Agent to try again.');
			assert.deepStrictEqual(ui.current!.labels(), ['Options', 'Location', 'Name']);
			assert.ok(log.some(line => line.includes('remote list unavailable')));
			ui.current!.hide();
			await done;
		});

		test('PICK-18, PICK-20, SET-9: New Agent lists only the usable CLIs and says each local entry problem once in this window, in Facade Framework\'s words', async () => {
			const said: string[] = [];
			const invalid = 'clis["Work $(wrench)"].args[2] must be a string; received true';
			const missing = 'clis.Staging.program was not found on PATH';
			const { newAgent } = frameworkPickers({
				locations: launchCatalog(() => [SHOP]),
				listClis: async () => ({
					clis: [
						{ ...codex, available: false, cli: 'Work $(wrench)', display_name: 'Work $(wrench)', problem: invalid },
						codex,
						{ ...codex, available: false, cli: 'claude', display_name: 'Claude Code', problem: 'claude was not found', not_installed: true },
						{ ...codex, cli: 'muse', display_name: 'Muse Code' },
						{ ...codex, available: false, cli: 'Staging', display_name: 'Staging', problem: missing }
					]
				}),
				preferences: { preferences: () => ({ cli: 'muse' }) },
				settingsProblem: problem => said.push(problem)
			});
			// Drawn fresh, then kept: the same rows, and the problems said the first time alone
			for (const drawn of ['fresh', 'kept']) {
				const done = newAgent();
				await settle();
				const picker = ui.current!;
				assert.deepStrictEqual(picker.labels(), ['Codex', 'Muse Code', 'Options', 'Location', 'Name'], drawn);
				assert.strictEqual(picker.activeItems[0]?.label, 'Muse Code', drawn);
				picker.hide();
				await done;
			}
			// A built-in that is not installed is no problem of the file's
			assert.deepStrictEqual([said, ui.commands], [[invalid, missing], []]);
		});

		test('PICK-18: in a window where no CLI was used yet, New Agent\'s cursor stays on the first CLI and Enter starts that CLI - its list drawn fresh or kept', async () => {
			const starts: StartArgs[] = [];
			const { newAgent } = frameworkPickers({
				locations: launchCatalog(() => [SHOP]),
				listClis: async () => ({
					clis: [codex, { ...codex, available: false, cli: 'Staging', display_name: 'Staging', problem: 'clis.Staging.program was not found on PATH' }],
					settings_problem: 'facade.json line 3: unexpected token'
				}),
				preferences: { preferences: () => ({}) },
				start: async args => { starts.push(args); return 'run'; },
				settingsProblem: () => undefined,
				select: () => undefined
			});
			for (const drawn of ['fresh', 'kept']) {
				const done = newAgent();
				await settle();
				const picker = ui.current!;
				assert.deepStrictEqual(picker.labels(), ['Codex', 'Options', 'Location', 'Name'], drawn);
				assert.ok(!picker.activeItems.length || picker.activeItems[0]?.label === 'Codex', `${drawn}: the cursor is on ${picker.activeItems[0]?.label}`);
				picker.accept();
				await done;
				assert.deepStrictEqual([ui.commands, starts.splice(0).map(start => start.cli)], [[], ['codex']], drawn);
			}
		});

		test('PICK-19, PICK-20: New Agent\'s rows show $(…) in a CLI\'s name, a machine\'s, a folder\'s and a typed name as text, never as an icon; a problem of the whole settings file is said in Facade Framework\'s words, not listed', async () => {
			const folder: WorkspaceFolderInfo = { ...SHOP, name: '$(rocket) shop', path: '/$(rocket) shop' };
			const said: string[] = [];
			const { newAgent } = frameworkPickers({
				locations: launchCatalog(() => [folder]),
				machines: () => [online('local-id', '$(zap) mbp')],
				listClis: async () => ({ clis: [{ ...codex, display_name: '$(beaker) Codex' }], settings_problem: 'facade.json line 3: $(error) is no CLI' }),
				settingsProblem: problem => said.push(problem)
			});
			const done = newAgent();
			await settle();
			assert.deepStrictEqual(said, ['facade.json line 3: $(error) is no CLI']);
			assert.deepStrictEqual(ui.current!.items.map(item => [item.label, item.description]), [
				['\\$(beaker) Codex', undefined],
				['Options', undefined],
				['Location', '\\$(rocket) shop · / · \\$(zap) mbp'],
				['Name', 'Automatic']
			]);
			ui.current!.accept('Name');
			await settle();
			ui.current!.type('$(bug) Ada');
			ui.current!.accept();
			await settle();
			assert.strictEqual(ui.current!.item('Name').description, '\\$(bug) Ada');
			ui.current!.accept('Location');
			await settle();
			assert.deepStrictEqual(ui.current!.labels(), ['\\$(zap) mbp · Local', '\\$(rocket) shop', 'Options', 'New Location...']);
			ui.current!.hide();
			await done;
		});
	});

	suite('Resume Agent', () => {
		type Batch = Awaited<ReturnType<AgentPickerDeps['listResumes']>>;
		const host = 'local-id';
		const remote = 'gpu-id';
		const machines = [
			{ machine_id: host, short_id: '11111111', name: 'mbp', selector: 'mbp', state: 'online', status: 'answered' },
			{ machine_id: remote, short_id: '1234abcd', name: 'gpu', selector: 'gpu.lab', state: 'online', status: 'answered' }
		] as const;
		const watched = () => machines.map(machine => ({ ...machine, connections: [] }));
		const batch = (...items: ResumeCandidate[]): Batch => ({ items, machines: [...machines] });
		const ended = (machine_id: string, agent_id: string, session: string, name: string, folder = SHOP.path): ResumeCandidate => ({
			cli: 'claude', folder, machine_id, session, title: 'Agent title', name,
			target: { kind: 'agent', reference: { machine_id, agent_id } }
		});
		const saved = (session: string, title: string): ResumeCandidate => ({
			cli: 'claude', folder: DOCS.path, machine_id: host, session, title,
			target: { kind: 'session', machine_id: host, cli: 'claude', session, folder: DOCS.path }
		});

		test('PICK-59: Resume Agent Here queries only the project machine, combines worktrees once and preserves the original candidate', async () => {
			const main: MachineLocation = { machine: remote, path: '/app', kind: 'main', label: 'app' };
			const fix: MachineLocation = { ...main, path: '/linked/fix', kind: 'worktree', label: 'fix', mainPath: main.path };
			const history: ResumeCandidate = { ...saved('prior', 'Last change'), machine_id: remote, folder: fix.path,
				target: { kind: 'session', machine_id: remote, cli: 'claude', session: 'prior', folder: fix.path } };
			const delayed = Promise.withResolvers<Batch>();
			const queries: ResumeListArgs[] = [];
			const picked: ResumeCandidate[] = [];
			const { resumeAgent } = agentPickers({
				machines: watched,
				locations: {
					snapshot: () => ({ folders: [], locations: [], pending: false }),
					placeOf: (_, folder) => folder === fix.path ? fix : main, locationAt: () => undefined, refresh: assert.fail,
					readFolder: async () => ({ location: main, checkouts: [main, fix] })
				},
				listResumes: async args => {
					queries.push(args);
					return args.folder === fix.path ? delayed.promise : batch(ended(remote, 'a1', 'one', 'Rover', main.path),
						ended(host, 'a2', 'two', 'Other machine', main.path), ended(remote, 'a3', 'three', 'Wrong folder', '/other/app'));
				},
				resume: async row => { picked.push(row); return undefined; }
			});
			const done = resumeAgent({ kind: 'project', location: main });
			await settle();
			const picker = ui.current!;
			assert.strictEqual(picker.title, 'Resume Agent · app · gpu');
			assert.deepStrictEqual(picker.labels(), []);
			assert.deepStrictEqual(queries, [main.path, fix.path].map(folder => ({ folder, folder_scope: 'cwd', scope: { kind: 'machine', machine: remote } })));
			delayed.resolve(batch(history, history));
			await settle();
			assert.strictEqual(picker.draws.filter(items => items.length).length, 1);
			assert.deepStrictEqual(picker.labels(), ['gpu', 'Rover', 'Saved CLI Sessions', 'Last change']);
			picker.accept('Last change');
			await done;
			assert.strictEqual(picked[0], history);
			const card = resumeAgent({ kind: 'agent', location: fix, cli: 'codex' });
			await settle();
			assert.strictEqual(ui.current!.title, 'Resume Agent · fix · gpu');
			assert.deepStrictEqual(ui.current!.labels(), ['Saved CLI Sessions', 'Last change']);
			assert.deepStrictEqual(queries.slice(2), [queries[1]]);
			ui.current!.hide();
			await card;
		});

		test('PICK-59: Resume Agent Here uses a plain local folder and gives an empty state specific to Here', async () => {
			const queries: ResumeListArgs[] = [];
			const { resumeAgent } = agentPickers({ listResumes: async args => { queries.push(args); return batch(); } });
			const done = resumeAgent({ kind: 'project', location: { machine: host, path: '/code/docs', kind: 'folder', label: 'docs' } });
			await settle();
			assert.deepStrictEqual(queries, [{ scope: { kind: 'local' }, folder: '/code/docs', folder_scope: 'cwd' }]);
			assert.deepStrictEqual([ui.current!.title, ui.current!.placeholder], ['Resume Agent · docs', 'No agents or saved sessions to resume here.']);
			ui.current!.hide();
			await done;
		});

		test('PICK-32, PICK-33: a fast peer waits for local history but not a slow peer, and a refresh without changes keeps rows', async () => {
			const local = Promise.withResolvers<Batch>();
			const slow = Promise.withResolvers<Batch>();
			const { resumeAgent } = agentPickers({
				machines: () => [...watched(), { ...watched()[1], machine_id: 'slow', name: 'zzz' }],
				listResumes: async args => args.scope?.kind !== 'machine' ? batch() : args.scope.machine === host ? local.promise
					: args.scope.machine === remote ? batch(ended(remote, 'a1', 'fast', 'Fast')) : slow.promise
			});
			const done = resumeAgent();
			await settle();
			const picker = ui.current!;
			assert.deepStrictEqual(picker.labels(), []);
			local.resolve(batch(ended(host, 'a1', 'local', 'Local')));
			await settle();
			assert.deepStrictEqual(picker.labels(), ['mbp · Local', 'Local', 'gpu', 'Fast']);
			assert.strictEqual(picker.busy, true);
			const draws = picker.draws.length;
			slow.resolve(batch());
			await settle();
			assert.strictEqual(picker.busy, false);
			assert.strictEqual(picker.draws.length, draws);
			picker.hide();
			await done;
		});

		test('PICK-30 to PICK-39: named ended-record reads precede the saved scan and batches preserve rows and cursor', async () => {
			const local = Promise.withResolvers<Batch>();
			const reachable = Promise.withResolvers<Batch>();
			const sessions = Promise.withResolvers<Batch>();
			const folderRead = Promise.withResolvers<void>();
			const worktree = '/worktrees/fix';
			const missing = '/work/missing';
			const older = { ...ended(host, 'a1', 'shared', 'Ada'), at: new Date(0).toISOString() };
			const newer = { ...ended(host, 'a2', 'other', 'Ada'), at: new Date(1000).toISOString() };
			const onGpu = { ...ended(remote, 'a3', 'shared', 'Ada', worktree), session_name: 'Native session name' };
			const couldNotRead = ended(remote, 'a4', 'fallback', 'Hal', missing);
			const nativeName = 'A very long saved CLI session name for this work folder';
			const history = { ...saved('saved', 'Earlier title'), session_name: nativeName };
			const fallback = saved('fallback', 'Native name from the IDE title field');
			const queries: ResumeListArgs[] = [];
			const reads: [string, string][] = [];
			const picked: ResumeCandidate[] = [];
			const selected: string[] = [];
			const plain = (machine: string, path: string): MachineLocation => ({ machine, path, kind: 'folder', label: path });
			let known = false;
			const worktreePlace: MachineLocation = { ...plain(remote, worktree), kind: 'worktree', mainPath: '/work/shop', repository: 'shop' };
			const { resumeAgent } = agentPickers({
				machines: watched,
				locations: {
					snapshot: () => ({ folders: [SHOP, DOCS], locations: [MAIN, LOGIN, GUIDE], pending: false }),
					locationAt: (machine, folder) => folder === worktree ? (known ? worktreePlace : undefined)
						: folder === missing ? undefined : plain(machine, folder),
					placeOf: (machine, folder) => known && folder === worktree ? worktreePlace : plain(machine, folder),
					readFolder: () => assert.fail('Resume reads the displayed batch together'),
					refresh: async (requested = []) => {
						for (const { machine, folder } of requested) { reads.push([machine, folder]); }
						await folderRead.promise;
						known = true;
					}
				},
				listResumes: async args => {
					queries.push(args);
					if (args.scope?.kind === 'machine') { return args.scope.machine === host ? local.promise : reachable.promise; }
					return args.folder === SHOP.path ? sessions.promise : batch(history);
				},
				resume: async entry => { picked.push(entry); return 'resumed'; },
				select: run => selected.push(run)
			});
			const done = resumeAgent();
			const picker = ui.current!;
			assert.deepStrictEqual([picker.title, picker.placeholder, picker.busy, picker.labels()], ['Resume Agent', 'Select an agent or saved session to resume', true, []]);
			await settle();
			assert.deepStrictEqual(queries, [
				{ scope: { kind: 'machine', machine: host } }, { scope: { kind: 'machine', machine: remote } }
			]);
			local.resolve(batch(older, newer));
			await settle();
			const endedLabels = ['mbp · Local', 'Ada · a2', 'Ada · a1'];
			assert.deepStrictEqual(picker.labels(), endedLabels);
			assert.deepStrictEqual(queries.slice(2), [
				...[SHOP.path, DOCS.path].map(folder => ({ folder, scope: { kind: 'local' }, folder_scope: 'cwd' }))
			]);
			sessions.resolve(batch(history, fallback, saved('shared', 'Duplicate ended session')));
			await settle();
			const title = nativeName.slice(0, 36) + '…';
			const savedLabels = ['Saved CLI Sessions', title, fallback.title!];
			assert.deepStrictEqual(picker.labels(), [...endedLabels, ...savedLabels]);
			picker.type('saved claude');
			const original = picker.item(title);
			assert.strictEqual(original.alwaysShow, true);
			picker.activate(picker.items.indexOf(original));
			reachable.resolve(batch(older, newer, onGpu, couldNotRead));
			await settle();
			assert.deepStrictEqual([...new Set(reads.map(([machine, folder]) => `${machine}:${folder}`))], [`${host}:${SHOP.path}`, `${remote}:${worktree}`, `${remote}:${missing}`, `${host}:${DOCS.path}`]);
			assert.deepStrictEqual(picker.labels(), [...endedLabels, 'gpu', 'Ada', 'Hal', ...savedLabels]);
			assert.ok(picker.item('Ada').description?.startsWith('fix'));
			folderRead.resolve();
			await settle();
			assert.deepStrictEqual(picker.labels(), [...endedLabels, 'gpu', 'Ada', 'Hal', ...savedLabels]);
			assert.strictEqual(picker.item('Ada').description, 'fix · shop · Native session name');
			assert.strictEqual(picker.item('Hal').description, 'missing · /work · Agent title');
			assert.strictEqual(picker.activeItems[0]?.label, original.label);
			assert.strictEqual(picker.busy, false);
			assert.strictEqual(picker.keepScrollPosition, true);
			picker.accept();
			await done;
			assert.strictEqual(picked[0], history);
			assert.deepStrictEqual(selected, ['resumed']);
		});

		test('PICK-35: Resume Agent limits session labels to 36 characters and keeps the full session in descriptions', async () => {
			const prefix = '测'.repeat(35) + '🧪';
			const long = prefix + '完整标题';
			const cut = prefix + '…';
			const parent = '/work/clients/north/projects/checkout/services';
			const named = { ...ended(host, 'a1', 'one', 'Ada', `${parent}/shop`), session_name: long };
			const unnamed = { ...ended(host, 'a2', 'two', '', `${parent}/shop`), title: long };
			const folder = (machine: string, path: string): MachineLocation => ({ machine, path, kind: 'folder', label: path });
			const { resumeAgent } = agentPickers({
				machines: watched,
				locations: {
					snapshot: () => ({ folders: [], locations: [], pending: false }),
					locationAt: folder, placeOf: folder, readFolder: () => assert.fail(), refresh: async () => {}
				},
				listResumes: async args => args.scope?.kind === 'machine' && args.scope.machine === host ? batch(named, unnamed) : batch()
			});
			const done = resumeAgent();
			await settle();
			const picker = ui.current!;
			await waitFor(() => !picker.busy);
			assert.deepStrictEqual(picker.labels(), ['mbp · Local', 'Ada', cut]);
			assert.strictEqual(picker.item('Ada').description, `shop · ${parent} · ${long}`);
			assert.strictEqual(picker.item(cut).description, `shop · ${parent} · ${long}`);
			picker.hide();
			await done;
		});

		test('PICK-57: in Devin, Resume Agent rows show no icon and their descriptions start with their CLI\'s name; elsewhere they show its icon and not its name', async () => {
			const folder = (machine: string, path: string): MachineLocation => ({ machine, path, kind: 'folder', label: path });
			const rows = async (appName: string) => {
				ui.appName = appName;
				const { resumeAgent } = agentPickers({
					machines: watched,
					locations: {
						snapshot: () => ({ folders: [], locations: [], pending: false }),
						locationAt: folder, placeOf: folder, readFolder: () => assert.fail(), refresh: async () => {}
					},
					listResumes: async args => args.scope?.kind === 'machine'
						? args.scope.machine === host ? batch(ended(host, 'a1', 's1', 'Ada')) : batch()
						: batch(saved('s2', 'Earlier title'))
				});
				const done = resumeAgent();
				const picker = ui.current!;
				await waitFor(() => !picker.busy);
				const shown = picker.items.filter(item => item.kind !== -1).map(item => [item.label, item.description, 'iconPath' in item]);
				picker.hide();
				await done;
				return shown;
			};
			const elsewhere = await rows('Visual Studio Code');
			assert.deepStrictEqual(await rows('Devin'), elsewhere.map(([label, description]) => [label, `Claude Code · ${description}`, false]));
			assert.deepStrictEqual(elsewhere.map(([label, description, icon]) => [label, String(description).includes('Claude Code'), icon]),
				[['Ada', false, true], ['Earlier title', false, true]]);
		});

		test('PICK-31, PICK-40: saved-session reads use at most eight workspace folders at once and the local batch can be accepted while they load', async () => {
			ui.workspaceFolders = Array.from({ length: 10 }, (_, index) => ({ ...SHOP, index, path: `/folder-${index}` }));
			const reads: ReturnType<typeof Promise.withResolvers<Batch>>[] = [];
			const remoteBatch = Promise.withResolvers<Batch>();
			const candidate = ended(host, 'a1', 'local', 'Ada');
			const picked: ResumeCandidate[] = [];
			const { resumeAgent } = agentPickers({
				machines: watched,
				locations: {
					snapshot: () => ({ folders: ui.workspaceFolders, locations: [], pending: false }),
					locationAt: (machine, path) => ({ machine, path, kind: 'folder', label: path }),
					placeOf: (machine, path) => ({ machine, path, kind: 'folder', label: path }),
					readFolder: () => assert.fail(), refresh: async () => {}
				},
				listResumes: async args => {
					if (args.scope?.kind === 'machine') { return args.scope.machine === host ? batch(candidate) : remoteBatch.promise; }
					const read = Promise.withResolvers<Batch>();
					reads.push(read);
					return read.promise;
				},
				// AGENT-8: the resume was accepted but its tab failed. No card is selected.
				resume: async row => { picked.push(row); return undefined; },
				select: () => assert.fail('a failed tab must leave the card unselected')
			});
			const done = resumeAgent();
			await settle();
			assert.strictEqual(reads.length, 8);
			reads[2].resolve(batch());
			await settle();
			assert.strictEqual(reads.length, 9);
			const picker = ui.current!;
			assert.deepStrictEqual([picker.busy, picker.labels()], [true, ['mbp · Local', 'Ada']]);
			picker.accept('Ada');
			await done;
			assert.deepStrictEqual(picked, [candidate]);
			assert.strictEqual(ui.current, undefined);
			for (const read of reads) { read.resolve(batch()); }
			remoteBatch.resolve(batch());
			await settle();
			reads[9]?.resolve(batch());
		});

		test('PICK-31, PICK-38: home is the only saved-session query with no workspace, and the empty placeholder waits for every batch', async () => {
			const remoteBatch = Promise.withResolvers<Batch>();
			const { resumeAgent } = agentPickers({
				machines: watched,
				listResumes: async args => {
					if (args.scope?.kind === 'machine') {
						if (args.scope.machine === host) { throw new Error('local failure'); }
						return remoteBatch.promise;
					}
					assert.deepStrictEqual(args, { scope: { kind: 'local' }, folder_scope: 'cwd' });
					return batch();
				}
			});
			const done = resumeAgent();
			const picker = ui.current!;
			await settle();
			assert.deepStrictEqual([picker.busy, picker.placeholder, picker.labels()], [true, 'Select an agent or saved session to resume', []]);
			remoteBatch.reject(new Error('remote failure'));
			await settle();
			assert.deepStrictEqual([picker.busy, picker.placeholder, picker.labels()], [false, 'No agents or saved sessions are available to resume. Use New Agent to start one.', []]);
			picker.hide();
			await done;
		});

		test('PICK-35: rows show the native session name where Framework gives it, else the title the CLI set', async () => {
			const named = { ...ended(host, 'a1', 's1', 'Ada'), session_name: 'Fix login' };
			const untitled = ended(host, 'a2', 's2', 'Hal');
			const unnamed = { ...ended(host, 'a3', 's3', ''), session_name: 'Native only' };
			const history = { ...saved('s4', 'Earlier title'), session_name: 'Saved native name' };
			const plain = saved('s5', 'Title from Framework 0.0.2');
			const { resumeAgent } = agentPickers({
				machines: watched,
				locations: {
					snapshot: () => ({ folders: [], locations: [], pending: false }),
					locationAt: (machine, path) => ({ machine, path, kind: 'folder', label: path }),
					placeOf: (machine, path) => ({ machine, path, kind: 'folder', label: path }),
					readFolder: () => assert.fail(), refresh: async () => {}
				},
				listResumes: async args => args.scope?.kind === 'machine'
					? args.scope.machine === host ? batch(named, untitled, unnamed) : batch()
					: batch(history, plain)
			});
			const done = resumeAgent();
			const picker = ui.current!;
			await settle();
			assert.deepStrictEqual(picker.labels(),
				['mbp · Local', 'Ada', 'Hal', 'Native only', 'Saved CLI Sessions', 'Saved native name', 'Title from Framework 0.0.2']);
			assert.deepStrictEqual(['Ada', 'Hal', 'Native only'].map(label => picker.item(label).description?.split(' · ').at(-1)),
				['Fix login', 'Agent title', 'Native only']);
			picker.type('Earlier title');
			assert.strictEqual(picker.item('Saved native name').alwaysShow, true);
			picker.hide();
			await done;
		});

		for (const hasPeer of [true, false]) {
			test(`PICK-38: all failed batches close the picker and report the local ended-agent error ${hasPeer ? 'with a peer' : 'without peers'}`, async () => {
				const errors: string[] = [];
				const { resumeAgent } = agentPickers({
					machines: () => hasPeer ? watched() : watched().slice(0, 1),
					listResumes: async args => {
						throw new Error(args.scope?.kind === 'machine' && args.scope.machine === host ? 'local list unavailable.' : 'another failure.');
					},
					notifyError: text => errors.push(text)
				});
				const done = resumeAgent();
				await settle();
				assert.strictEqual(ui.current, undefined);
				await done;
				assert.deepStrictEqual(errors, ['Facade Code could not load agents or saved sessions: local list unavailable. Use Resume Agent to try again.']);
			});
		}
	});

	suite('Filter Agents', () => {
		type Setting = import('../ui/order').PanelFilterSetting;
		const HERE: MachineLocation = { machine: 'here', path: '/shop', kind: 'main', label: 'main' };
		const API: MachineLocation = { machine: 'devbox', path: '/work/api', kind: 'folder', label: 'api' };
		const NAMES: Record<string, string> = { here: 'm910q', devbox: 'devbox' };

		/** Filter Agents over a model whose numbers and rows are given, and what it set. */
		const open = (filter: Setting, loading = false, numbers = { workspace: 3, all: 7 }, rows: readonly { readonly location: MachineLocation; readonly count: number; readonly rank?: number }[] = [{ location: HERE, count: 2 }, { location: API, count: 1 }], refresh: () => Promise<void> = async () => {}, windowDefault: Setting = { kind: 'workspace' }) => {
			const { pickFilter } = load<typeof import('../ui/pickers/filter')>(require.resolve('../ui/pickers/filter'));
			const set: Setting[] = [];
			const changed = new TestEmitter<{ loading: boolean }>();
			let isLoading = loading;
			const model = {
				count: (each: Setting) => each.kind === 'workspace' ? numbers.workspace : each.kind === 'all' ? numbers.all : 0,
				currentFilter: () => filter,
				defaultFilter: () => windowDefault,
				filterRows: () => rows,
				setFilter: (each: Setting) => void set.push(each),
				state: () => ({ loading: isLoading }),
				onDidChange: changed.event
			};
			const done = pickFilter(model as never, { hostMachineId: () => 'here', machineName: machine => NAMES[machine], refresh });
			const loaded = () => { isLoading = false; changed.fire({ loading: false }); };
			return { input: ui.current!, set, done, loaded };
		};
		const checked = (input: Input) => input.selectedItems.map(item => item.label);

		test('PICK-13: a cached folder becomes a repository without losing a search, highlighted row or uncommitted check', async () => {
			const read = Promise.withResolvers<void>();
			const rows = [
				{ location: { ...HERE, kind: 'folder' } as MachineLocation, count: 1 },
				{ location: { ...HERE, path: '/alpha', kind: 'folder' } as MachineLocation, count: 0 }
			];
			const { input, set, done } = open({ kind: 'workspace' }, false, { workspace: 1, all: 1 }, rows, () => read.promise);
			assert.strictEqual((input.item('shop').iconPath as { id: string }).id, 'facade-folder');
			assert.ok(input.labels().indexOf('alpha') < input.labels().indexOf('shop'));
			input.check('shop');
			input.type('sho');
			input.activate(input.items.indexOf(input.item('shop')));
			rows[0].location = HERE;
			rows[0].count = 7;
			read.resolve();
			await settle();
			assert.ok(input.item('shop').description?.includes('1 agent'));
			assert.ok(input.labels().indexOf('alpha') < input.labels().indexOf('shop'));
			assert.deepStrictEqual([(input.item('shop').iconPath as { id: string }).id, checked(input), input.activeItems[0]?.label, input.value], ['facade-repo', ['shop'], 'shop', 'sho']);
			input.accept();
			await done;
			assert.deepStrictEqual(set, [{ kind: 'locations', places: [{ machine: 'here', folder: '/shop' }] }]);
		});

		test('PICK-7: All and Auto show no zero count with or without badges', async () => {
			for (const native of [false, true]) {
				ui.native = native;
				const { input, done } = open({ kind: 'workspace' }, false, { workspace: 0, all: 0 }, []);
				assert.deepStrictEqual(input.items.map(item => [item.description, badgeOf(item)]), [
					['Agents on all reachable machines', undefined], ['Agents in this workspace’s folders and worktrees', undefined]
				]);
				input.hide();
				await done;
			}
		});

		test('PICK-12: a locally equivalent saved path opens checked', async () => {
			const folder = process.platform === 'win32' || process.platform === 'darwin' ? '/SHOP' : '/shop/';
			const { input, done } = open({ kind: 'locations', places: [{ machine: 'here', folder }] });
			assert.deepStrictEqual(checked(input), ['shop']);
			input.hide();
			await done;
		});

		test('PICK-3, PICK-6, PICK-7, PICK-10: machine names and counts stay as they were when Filter Agents opened', async () => {
			const original = NAMES.here;
			delete NAMES.here;
			const numbers = { workspace: 3, all: 7 };
			const { input, done } = open({ kind: 'workspace' }, false, numbers);
			try {
				assert.strictEqual(input.items[2]?.label, 'This machine · Local');
				NAMES.here = original;
				numbers.workspace = 4;
				input.type('this machine');
				assert.deepStrictEqual(input.items.filter(item => item.alwaysShow).map(item => item.label), ['shop']);
				assert.strictEqual(input.item('Auto').description, 'Agents in this workspace’s folders and worktrees · 3 agents');
			} finally {
				NAMES.here = original;
				input.hide();
				await done;
			}
		});

		test('PICK-1, PICK-2, PICK-8: one multi-select titled Filter Agents - All, then Auto, each saying what it shows and its number, then the locations where agents run by machine, this machine first as Local - opening with the current filter checked; without the editor\'s update, each number is in the row\'s description', async () => {
			const { input, done } = open({ kind: 'locations', places: [{ machine: 'devbox', folder: '/work/api' }] });
			const shown = [input.title, input.placeholder, input.canSelectMany, input.matchOnDescription,
				input.items.map(item => [item.label, item.kind === -1 ? 'separator' : item.description]), checked(input)];
			input.hide();
			await done;
			assert.deepStrictEqual(shown, ['Filter Agents', 'Select All, Auto, or specific folders', true, true, [
				['All', 'Agents on all reachable machines · 7 agents'], ['Auto', 'Agents in this workspace’s folders and worktrees · 3 agents'],
				['m910q · Local', 'separator'], ['shop', '/ · 2 agents'],
				['devbox', 'separator'], ['api', '/work · 1 agent']
			], ['api']]);
			const one = open({ kind: 'workspace' }, false, { workspace: 1, all: 1 });
			const singular = one.input.items.slice(0, 2).map(item => item.description);
			one.input.hide();
			await one.done;
			assert.deepStrictEqual(singular, ['Agents on all reachable machines · 1 agent', 'Agents in this workspace’s folders and worktrees · 1 agent']);
			assert.ok(one.input.items.every(item => !item.buttons?.length), 'no badges without the editor\'s update');
			// An update that throws is as none
			ui.native = 'throws';
			const broken = open({ kind: 'workspace' });
			const fallback = broken.input.items.map(item => [item.description, item.buttons?.length ?? 0]);
			broken.input.hide();
			await broken.done;
			assert.deepStrictEqual(fallback, [['Agents on all reachable machines · 7 agents', 0], ['Agents in this workspace’s folders and worktrees · 3 agents', 0], [undefined, 0], ['/ · 2 agents', 0], [undefined, 0], ['/work · 1 agent', 0]]);
		});

		test('PICK-8: with the editor\'s update, Filter Agents has no select-all box and each number is a round badge ending its row, every row button always visible', async () => {
			ui.native = true;
			const { input, done } = open({ kind: 'workspace' });
			const picker = input as NativeInput;
			const rows = picker.items.map(item => [item.label, item.kind === -1 ? 'separator' : item.description, badgeOf(item)?.tooltip]);
			const all = badgeOf(picker.item('All'))!;
			const shop = badgeOf(picker.item('shop'))!;
			// What the extension host sends through its update afterwards keeps every row button shown
			picker.update({ items: [{ handle: 0, buttons: [{ handle: 0 }] }, { type: 'separator' }], visible: true });
			input.hide();
			await done;
			assert.deepStrictEqual(picker.updates, [
				{ hideCheckAll: true },
				{ items: [{ handle: 0, buttons: [{ handle: 0, alwaysVisible: true }] }, { type: 'separator' }], visible: true }
			]);
			assert.deepStrictEqual(rows, [
				['All', 'Agents on all reachable machines', '7 agents'], ['Auto', 'Agents in this workspace’s folders and worktrees', '3 agents'],
				['m910q · Local', 'separator', undefined], ['shop', '/', '2 agents'],
				['devbox', 'separator', undefined], ['api', '/work', '1 agent']
			]);
			assert.match(all.dark, /<rect [^>]*fill="#616161"\/>.*fill="#FFFFFF">7<\/text>/u);
			assert.match(all.light, /<rect [^>]*fill="#CCCCCC"\/>.*fill="#333333">7<\/text>/u);
			assert.match(shop.dark, />2<\/text>/u);
		});

		test('PICK-57: in Devin, Filter Agents says its counts in words, its rows keeping their icons and the select-all box hidden', async () => {
			ui.appName = 'Devin';
			ui.native = true;
			const { input, done } = open({ kind: 'workspace' });
			const rows = input.items.map(item => [item.label, item.kind === -1 ? 'separator' : item.description, (item.iconPath as { readonly id?: string } | undefined)?.id, badgeOf(item)]);
			input.hide();
			await done;
			assert.deepStrictEqual((input as NativeInput).updates, [{ hideCheckAll: true }]);
			assert.deepStrictEqual(rows, [
				['All', 'Agents on all reachable machines · 7 agents', undefined, undefined], ['Auto', 'Agents in this workspace’s folders and worktrees · 3 agents', undefined, undefined],
				['m910q · Local', 'separator', undefined, undefined], ['shop', '/ · 2 agents', 'facade-repo', undefined],
				['devbox', 'separator', undefined, undefined], ['api', '/work · 1 agent', 'facade-folder', undefined]
			]);
		});

		test('PICK-4, PICK-5, PICK-6: Filter Agents follows project order within each machine and combines worktree counts', async () => {
			ui.native = true;
			const home = os.homedir();
			const at = (...parts: string[]) => path.join(home, ...parts);
			const here = (place: string, kind: MachineLocation['kind'], more: Partial<MachineLocation> = {}): MachineLocation =>
				({ machine: 'here', path: place, kind, label: path.basename(place), ...more });
			const app = { repository: 'app', mainPath: at('code', 'app') };
			const { input, done } = open({ kind: 'workspace' }, false, undefined, [
				{ location: here(at('code', 'zoo'), 'main'), count: 1 },
				{ location: here(at('code', 'app.wt', 'zeta'), 'worktree', app), count: 2 },
				{ location: here(at('code', 'app', 'extension'), 'folder'), count: 1 },
				{ location: here(home, 'folder'), count: 1 },
				{ location: here(at('b', 'notes'), 'folder'), count: 1 },
				{ location: { machine: 'devbox', path: '/work/api', kind: 'folder', label: 'api' }, count: 1 },
				{ location: here(at('a', 'notes'), 'folder'), count: 1 },
				{ location: here(at('code', 'app.wt', 'alpha'), 'worktree', app), count: 1 },
				{ location: here(at('code', 'app'), 'main'), count: 0 }
			]);
			const rows = input.items.slice(2).map(item => [item.label, badgeOf(item)?.tooltip]);
			const notes = input.items.filter(item => item.label === 'notes').map(item => item.description);
			input.hide();
			await done;
			const homeName = process.platform === 'win32' ? path.basename(home) : '~';
			const names = ['app', 'zoo', 'extension', 'notes', 'notes', homeName].sort((a, b) => a.localeCompare(b));
			assert.deepStrictEqual(rows, [
				['m910q · Local', undefined], ...names.map(name => [name, name === 'app' ? '3 agents' : '1 agent']),
				['devbox', undefined], ['api', '1 agent']
			]);
			const custom = open({ kind: 'all' }, false, undefined, [
				{ location: here(at('code', 'app'), 'main'), count: 1, rank: 3 },
				{ location: API, count: 1, rank: 0 },
				{ location: here(at('code', 'zoo'), 'folder'), count: 1, rank: 2 },
				{ location: here(home, 'folder'), count: 1, rank: 1 }
			]);
			assert.deepStrictEqual(custom.input.labels(), ['All', 'Auto', 'm910q · Local', homeName, 'zoo', 'app', 'devbox', 'api']);
			custom.input.hide();
			await custom.done;
			assert.deepStrictEqual(notes, [process.platform === 'win32' ? at('a') : '~/a', process.platform === 'win32' ? at('b') : '~/b']);
		});

		test('PICK-9: a click on a row\'s badge checks or unchecks that row, as a click on its box does', async () => {
			ui.native = true;
			const { input, done, set } = open({ kind: 'workspace' });
			const badge = (label: string) => {
				const at = input.items.findIndex(item => item.label === label);
				input.press(at, input.items[at].buttons![0]);
				return checked(input);
			};
			const steps = [badge('shop'), badge('api'), badge('shop'), badge('api'), badge('All'), badge('Auto'), badge('api')];
			input.accept();
			await done;
			assert.deepStrictEqual(steps, [['shop'], ['shop', 'api'], ['api'], ['Auto'], ['All'], ['Auto'], ['api']]);
			assert.deepStrictEqual(set, [{ kind: 'locations', places: [{ machine: 'devbox', folder: '/work/api' }] }]);
		});

		test('PICK-9: All and Auto uncheck the other rows, locations uncheck All and Auto, Enter applies, and Escape cancels', async () => {
			const first = open({ kind: 'workspace' });
			const { input } = first;
			const steps: string[][] = [checked(input)];
			input.check('Auto', 'shop');
			steps.push(checked(input));
			input.check('shop', 'api');
			steps.push(checked(input));
			input.check('shop', 'api', 'All');
			steps.push(checked(input));
			input.check();
			steps.push(checked(input));
			input.check('shop', 'api');
			input.accept();
			await first.done;
			const second = open({ kind: 'all' });
			second.input.check('shop');
			second.input.hide();
			await second.done;
			assert.deepStrictEqual([steps, first.set, second.set], [
				[['Auto'], ['shop'], ['shop', 'api'], ['All'], ['Auto']],
				[{ kind: 'locations', places: [{ machine: 'here', folder: '/shop' }, { machine: 'devbox', folder: '/work/api' }] }],
				[]
			]);
		});

		test('PICK-9, PICK-12: unchecking every row checks the window\'s default - Auto in a window with a folder, All in one without', async () => {
			const shop: Setting = { kind: 'locations', places: [{ machine: 'here', folder: '/shop' }] };
			const uncheckAll = async (windowDefault: Setting) => {
				const { input, set, done } = open(shop, false, undefined, undefined, undefined, windowDefault);
				input.check();
				const shown = checked(input);
				input.accept();
				await done;
				return [shown, set];
			};
			assert.deepStrictEqual([await uncheckAll({ kind: 'workspace' }), await uncheckAll({ kind: 'all' })], [
				[['Auto'], [{ kind: 'workspace' }]],
				[['All'], [{ kind: 'all' }]]
			]);
		});

		test('PICK-1: while the agent list loads the picker is busy with no rows, then opens with the current filter checked', async () => {
			const { input, loaded, done } = open({ kind: 'all' }, true);
			const loading = [input.busy, input.items.length];
			loaded();
			const ready = [input.busy, input.items.length, checked(input)];
			input.hide();
			await done;
			assert.deepStrictEqual([loading, ready], [[true, 0], [false, 6, ['All']]]);
		});

		test('PICK-10: a search that matches a machine\'s name keeps every location of that machine, whatever it says of them, checked rows staying checked', async () => {
			const { input, done } = open({ kind: 'locations', places: [{ machine: 'here', folder: '/shop' }] });
			input.type('m910');
			const kept = [input.items.filter(item => item.alwaysShow).map(item => item.label), checked(input)];
			input.type('api');
			const other = input.items.filter(item => item.alwaysShow).map(item => item.label);
			input.hide();
			await done;
			assert.deepStrictEqual([kept, other], [[['shop'], ['shop']], []]);
		});
	});
});

suite('Pickers: Go to Agent and Manage Machines (PICK-41, PICK-47)', () => {
	const HOST = 'local-id';
	const GPU = 'gpu-id';
	let ui: Ui;
	let load: <T>(file: string) => T;
	const minutesAgo = (minutes: number) => Date.now() - minutes * 60_000;

	setup(() => {
		ui = new Ui();
		load = withModules({ vscode: vscodeFor(ui) });
	});

	function agentPickers(overrides: Partial<AgentPickerDeps>) {
		const { createAgentPickers } = load<typeof import('../ui/pickers/framework')>(require.resolve('../ui/pickers/framework'));
		const unexpected = () => assert.fail('unexpected picker operation');
		return createAgentPickers({
			log: () => {},
			media: { path: '/extension/media' } as never,
			// Every agent works in a worktree of `shop`: its row says the worktree's folder, then its repository (PICK-5)
			locations: {
				snapshot: () => ({ folders: [], locations: [], pending: false }),
				locationAt: unexpected, readFolder: unexpected,
				placeOf: (machine, folder) => ({ machine, path: folder, kind: 'worktree', label: 'login-fix', repository: 'shop' }),
				refresh: async () => undefined
			},
			agents: { get: unexpected, list: unexpected, open: unexpected, stop: unexpected, rename: unexpected, setPinned: unexpected },
			hostMachineId: () => HOST, machines: () => [], listResumes: unexpected, resume: unexpected, ready: Promise.resolve(),
			select: unexpected, repeated: () => false, notifyError: unexpected, icons: cli => cli, facade: { terminal: unexpected, removeKey: unexpected }, renameMachine: unexpected, removeMachine: unexpected, notifyWarning: unexpected,
			...overrides
		});
	}

	const machine = (machine_id: string, name: string, state: MachineInfo['state'], connections: MachineInfo['connections'] = []): MachineInfo => ({
		machine_id, short_id: machine_id.slice(0, 4), name, selector: `${name}.lab`, state, connections
	});
	/**
	 * This machine's saved SSH connection to `machine_id`, as Facade Framework lists it on this machine's own row: its SSH arguments
	 * whole, the destination among them, and the command that signs in where it needs one.
	 */
	const savedHere = (machine_id: string, name: string, signIn?: readonly string[]): MachineInfo['connections'][number] => ({
		machine_id, initiator_machine_id: HOST, kind: 'saved', state: signIn ? 'ssh_interaction_required' : 'connected',
		transport: { kind: 'ssh', ssh_destination: `me@${name}.lab`, ssh_args: ['-p', '2222', `me@${name}.lab`] },
		...signIn ? { ssh_interaction: { message: 'Host key verification failed.', command: [...signIn] } } : {}
	});
	// gpu's own row holds gpu's saved connections, never this machine's to it
	const MACHINES = [
		machine(GPU, 'gpu', 'online', [{ machine_id: 'lab-id', initiator_machine_id: GPU, kind: 'saved', state: 'connected' }]),
		machine(HOST, 'm910q', 'online', [savedHere(GPU, 'gpu')])
	];

	const running = (id: string, machineId: string, name: string, startedAt: number, title?: string) => ({
		id, name, cli: 'claude', cwd: '/work/shop.worktrees/login-fix', startedAt, title, address: `${id.split('/')[1]}@${machineId === HOST ? 'm910q' : 'gpu'}`,
		framework: { reference: { machine_id: machineId, agent_id: id.split('/')[1] } }
	});

	test('PICK-36, PICK-42, PICK-43, PICK-44, PICK-45: Go to Agent lists every running agent by machine, marks duplicates within each group and limits only title labels', async () => {
		const prefix = '修'.repeat(35) + '🧪';
		const title = prefix + 'Fix flaky test';
		const label = prefix + '…';
		const agents = [
			running(`${HOST}/a1`, HOST, ' Sensor ', minutesAgo(10)),
			running(`${HOST}/a2`, HOST, 'Sensor', minutesAgo(1)),
			running(`${GPU}/a3`, GPU, '', minutesAgo(2), title),
			running(`${GPU}/a4`, GPU, 'Sensor', minutesAgo(3), title),
			running(`${GPU}/a5`, GPU, 'sensor', minutesAgo(4), prefix),
			running(`${GPU}/a6`, GPU, '', minutesAgo(5), prefix)
		];
		const opened: string[] = [];
		const selected: string[] = [];
		const going = agentPickers({
			machines: () => MACHINES,
			agents: { list: () => agents as never, get: () => undefined, open: async (run: string) => { opened.push(run); return true; } } as never,
			select: run => { selected.push(run); }
		}).goToAgent();
		await waitFor(() => !!ui.current && !ui.current.busy && ui.current.items.length > 0);
		const picker = ui.current!;
		assert.deepStrictEqual([picker.title, picker.placeholder], ['Go to Agent', 'Select a running agent to open its terminal']);
		assert.strictEqual(picker.draws.filter(items => items.length).length, 1, 'PICK-41: unchanged locations keep their rows');
		assert.deepStrictEqual(picker.items.map(item => [item.kind === -1 ? 'separator' : 'row', item.label, item.description]), [
			['separator', 'm910q · Local', undefined],
			['row', 'Sensor · a2', '1 minute ago · login-fix · shop'],
			['row', 'Sensor · a1', '10 minutes ago · login-fix · shop'],
			['separator', 'gpu', undefined],
			['row', label, `2 minutes ago · login-fix · shop · ${title}`],
			['row', 'Sensor', `3 minutes ago · login-fix · shop · ${title}`],
			['row', 'sensor', `4 minutes ago · login-fix · shop · ${prefix}`],
			['row', prefix, `5 minutes ago · login-fix · shop · ${prefix}`]
		], 'no row says the machine its group names, or a state');
		picker.type('a3@gpu flaky');
		assert.strictEqual(picker.item(label).alwaysShow, true);
		picker.accept(label);
		await going;
		assert.deepStrictEqual([opened, selected], [[`${GPU}/a3`], [`${GPU}/a3`]]);
	});

	test('PICK-57: in Devin, Go to Agent rows show no icon and their descriptions start with their CLI\'s name', async () => {
		ui.appName = 'Devin';
		const agents = [running(`${HOST}/a1`, HOST, 'Sensor', minutesAgo(1))];
		const going = agentPickers({ machines: () => MACHINES, agents: { list: () => agents as never, get: () => undefined } as never }).goToAgent();
		await waitFor(() => !!ui.current && !ui.current.busy && ui.current.items.length > 0);
		const picker = ui.current!;
		const rows = picker.items.map(item => [item.label, item.description, 'iconPath' in item]);
		picker.hide();
		await going;
		assert.deepStrictEqual(rows, [['m910q · Local', undefined, false], ['Sensor', 'Claude Code · 1 minute ago · login-fix · shop', false]]);
	});

	test('PICK-42: with no agent running, Go to Agent says so in its placeholder; an unnamed local machine separates as This machine · Local', async () => {
		const going = agentPickers({ agents: { list: () => [], get: () => undefined } as never }).goToAgent();
		await waitFor(() => !!ui.current && !ui.current.busy && ui.current.placeholder === 'No agents are running. Start a new agent or resume a previous session.');
		assert.deepStrictEqual(ui.current!.items, []);
		ui.current!.hide();
		await going;

		const unnamed = agentPickers({
			machines: () => [{ machine_id: HOST, name: '', state: 'online', connections: [] } as never],
			agents: {
				list: () => [{
					id: `${HOST}/a4`, alias: 'a4', address: 'a4@here', name: 'Ada', cli: 'claude', displayName: 'Claude Code',
					command: 'claude', location: `${HOST}:/shop`, cwd: '/shop', environment: 'local',
					startedAt: Date.now(), framework: { reference: { machine_id: HOST, agent_id: 'a4' }, state: 'idle', local: true }
				}],
				get: () => undefined
			} as never
		}).goToAgent();
		await waitFor(() => !!ui.current && !ui.current.busy && ui.current.items.length > 0);
		assert.strictEqual(ui.current!.labels()[0], 'This machine · Local');
		ui.current!.hide();
		await unnamed;
	});

	test('PICK-46, EXT-12: where the running agents cannot be read, Go to Agent closes and says why', async () => {
		const errors: string[] = [];
		const ready = Promise.reject(new Error('Facade Code did not respond within 10 seconds'));
		ready.catch(() => undefined);
		await agentPickers({ ready, notifyError: text => { errors.push(text); } }).goToAgent();
		await waitFor(() => errors.length > 0);
		assert.deepStrictEqual(errors, ['Facade Code could not load running agents: Facade Code did not respond within 10 seconds. Reload the window and try again.']);
		assert.ok(!ui.current?.shown, 'the picker is closed');
	});

	test('PICK-47, PICK-48, PICK-51: Manage Machines lists this machine first as Local, saying no state, the others with theirs, then Add Machine...; a machine\'s step renames it through Facade Framework, which alone judges the name', async () => {
		const renames: [string, string][] = [];
		const errors: string[] = [];
		const refusal = 'a machine name begins with a lowercase letter or digit and uses lowercase letters, digits and hyphens';
		const renameMachine = async (machine: string, name: string) => {
			renames.push([machine, name]);
			if (name.startsWith('-')) { throw new Error(refusal); }
		};
		const rename = async (typed: string) => {
			ui.current!.accept('gpu');
			await waitFor(() => ui.current?.title === 'Manage Machines · gpu (Online)');
			ui.current!.accept('Rename...');
			await waitFor(() => ui.current?.title === 'Manage Machines · Rename');
			const step = ui.current!;
			assert.deepStrictEqual([step.value, step.placeholder, step.prompt], ['gpu', 'Enter a new machine name. It appears after @ in agent addresses.', undefined]);
			step.type(typed);
			step.accept();
			await waitFor(() => renames.length > 0 && ui.current?.title === 'Manage Machines');
		};
		const managing = agentPickers({ machines: () => MACHINES, renameMachine, notifyError: text => { errors.push(text); } }).manageMachines();
		await waitFor(() => ui.current?.title === 'Manage Machines');
		const machines = ui.current!;
		assert.strictEqual(machines.placeholder, 'Select a machine to manage');
		assert.deepStrictEqual(machines.items.map(item => [item.label, item.description]),
			[['m910q · Local', undefined], ['gpu', 'Online'], ['Options', undefined], ['Add Machine...', undefined]]);
		assert.deepStrictEqual(machines.items.map(themeIconId), ['device-desktop', 'globe', undefined, 'add']);
		machines.accept('gpu');
		await waitFor(() => ui.current?.title === 'Manage Machines · gpu (Online)');
		assert.deepStrictEqual([ui.current!.placeholder, ui.current!.labels()], ['Select an action', ['Open SSH Terminal', 'Rename...', 'Remove...']]);
		assert.deepStrictEqual(ui.current!.items.map(themeIconId), ['terminal', 'edit', 'trash']);
		ui.current!.back();
		await waitFor(() => ui.current?.title === 'Manage Machines');

		// machine.rename, by its selector
		await rename('gpu-lab');
		assert.deepStrictEqual([renames.splice(0), errors], [[['gpu.lab', 'gpu-lab']], []]);
		// A name SHELL-20 does not allow goes to Facade Framework too, which refuses it and says why
		await rename('-box');
		assert.deepStrictEqual(renames, [['gpu.lab', '-box']]);
		await waitFor(() => errors.length > 0);
		assert.deepStrictEqual(errors, [`Facade Code could not rename gpu: ${refusal}. Fix the reported problem and try again.`]);
		ui.current!.hide();
		await managing;
	});

	const REMOVAL = {
		modal: true, detail: "Remove Connection deletes the saved connection to gpu and tries to remove this machine’s SSH key from gpu. Access from gpu to this machine stays unchanged.\n\nRemove Both Connections also tries to remove the reverse connection and revoke SSH access from gpu to this machine.\n\nAgents on gpu keep running."
	};

	/** Chooses `Remove...` on `gpu` and answers the dialog with `button`, until the machines are back. */
	async function removeGpu(button: 'Remove Connection' | 'Remove Both Connections', overrides: Partial<AgentPickerDeps>): Promise<void> {
		ui.answer = button;
		const managing = agentPickers({ machines: () => MACHINES, ...overrides }).manageMachines();
		await waitFor(() => ui.current?.title === 'Manage Machines');
		ui.current!.accept('gpu');
		await waitFor(() => ui.current?.title === 'Manage Machines · gpu (Online)');
		ui.current!.accept('Remove...');
		await waitFor(() => ui.current?.title === 'Manage Machines');
		ui.current!.hide();
		await managing;
	}

	test('PICK-52: removing a machine asks first, then removes it through Facade Framework; a failure says Facade Framework\'s reason', async () => {
		const removed: string[] = [];
		const errors: string[] = [];
		await removeGpu('Remove Connection', {
			notifyError: text => { errors.push(text); },
			removeMachine: async machine => { removed.push(machine); throw new Error('the machine gpu has running agents of this one.'); }
		});
		assert.deepStrictEqual(ui.dialogs.map(dialog => dialog.args), [['Remove the connection to gpu?', REMOVAL, 'Remove Connection', 'Remove Both Connections']]);
		assert.deepStrictEqual(removed, ['gpu.lab']);
		await waitFor(() => errors.length > 0);
		assert.deepStrictEqual(errors, ['Facade Code could not remove the connection to gpu: the machine gpu has running agents of this one. Fix the reported problem and try again.']);
	});

	test('PICK-52: each button sends its scope, and only what could not be removed is said', async () => {
		const id = '22222222-2222-4222-8222-222222222222';
		const command = `facade machine remove --bidirectional ${id}`;
		const unconfirmed = 'Removed the connection to gpu. Facade Code could not remove this machine’s SSH key from gpu: Connection refused. The key may still work.';
		const refused = 'Removed the connection to gpu. The remote machine rejected this machine’s SSH key, so Facade Code could not verify the remote settings.';
		const needsAdministrator = `gpu can still sign in to this machine. To remove its SSH key, open a terminal as an administrator and run "${command}".`;
		const run = async (button: 'Remove Connection' | 'Remove Both Connections', outcome: Partial<MachineRemoveResult>, permitted = false) => {
			const sent: [string, string][] = [];
			const asked: string[] = [];
			const warnings: string[] = [];
			const errors: string[] = [];
			await removeGpu(button, {
				removeMachine: async (machine, scope) => {
					sent.push([machine, scope]);
					return { machine_id: id, reachable: false, ...outcome };
				},
				facade: { terminal: () => assert.fail('no terminal'), removeKey: async machine => { asked.push(machine); return permitted; } },
				notifyWarning: text => { warnings.push(text); },
				notifyError: text => { errors.push(text); }
			});
			return { sent, asked, warnings, errors };
		};
		const quiet = { sent: [['gpu.lab', 'plain']], asked: [], warnings: [], errors: [] };
		assert.deepStrictEqual(await run('Remove Connection', { there: { status: 'answered', key: { status: 'removed' } } }), quiet);
		assert.deepStrictEqual(await run('Remove Connection', { there: { status: 'answered', key: { status: 'absent' } } }), quiet);
		assert.deepStrictEqual((await run('Remove Connection', { there: { status: 'unconfirmed', reason: 'Connection refused' } })).warnings, [unconfirmed]);
		assert.deepStrictEqual((await run('Remove Connection', { there: { status: 'answered', key: { status: 'failed', reason: 'Connection refused.' } } })).warnings, [unconfirmed]);

		const both = await run('Remove Both Connections', {
			there: { status: 'answered', key: { status: 'removed' }, return_connection: { status: 'removed' } },
			authorization: { status: 'removed' }
		});
		assert.deepStrictEqual(both, { sent: [['gpu.lab', 'bidirectional']], asked: [], warnings: [], errors: [] });
		assert.deepStrictEqual((await run('Remove Both Connections', { there: { status: 'refused' }, authorization: { status: 'absent' } })).warnings, [refused]);
		const stays = await run('Remove Both Connections', {
			there: { status: 'answered', key: { status: 'removed' }, return_connection: { status: 'failed', reason: 'the database is locked.' } },
			authorization: { status: 'removed' }
		});
		assert.deepStrictEqual(stays.warnings, ['Removed the connection to gpu. Facade Code could not remove the connection from gpu to this machine: the database is locked.']);
		// A machine that did not answer left both undone there.
		const unreached = await run('Remove Both Connections', { there: { status: 'unconfirmed', reason: 'Connection refused' }, authorization: { status: 'removed' } });
		assert.deepStrictEqual(unreached.warnings,
			[unconfirmed, 'Removed the connection to gpu. Facade Code could not remove the connection from gpu to this machine: Connection refused.']);

		const asking: Partial<MachineRemoveResult> = { there: { status: 'refused' }, authorization: { status: 'requires_administrator' } };
		const permitted = await run('Remove Both Connections', asking, true);
		assert.deepStrictEqual([permitted.asked, permitted.warnings], [[id], [refused]]);
		const declined = await run('Remove Both Connections', asking, false);
		assert.deepStrictEqual([declined.asked, declined.warnings], [[id], [refused, needsAdministrator]]);

		const failed = await run('Remove Both Connections', { authorization: { status: 'failed', reason: 'the file is locked' } });
		assert.deepStrictEqual([failed.warnings, failed.errors], [[], [`Removed the connection to gpu. Facade Code could not revoke SSH access from gpu to this machine: the file is locked. Run '${command}' in a terminal.`]]);
		const unspecified = await run('Remove Both Connections', { authorization: { status: 'failed' } });
		assert.deepStrictEqual(unspecified.errors, [`Removed the connection to gpu. Facade Code could not revoke SSH access from gpu to this machine: Unknown. Run '${command}' in a terminal.`]);
	});

	test('PICK-47, PICK-49: Add Machine... opens a terminal running Shell\'s own add with what was typed, --bidirectional first wherever it was typed; this machine\'s step offers Rename... alone', async () => {
		const terminals: [string, readonly string[]][] = [];
		const facade = { terminal: (name: string, args: readonly string[]) => { terminals.push([name, args]); }, removeKey: async () => false };
		const adding = agentPickers({ machines: () => MACHINES, facade }).manageMachines();
		await waitFor(() => ui.current?.title === 'Manage Machines');
		ui.current!.accept('Add Machine...');
		await waitFor(() => ui.current?.title === 'Manage Machines · Add');
		const prompt = undefined;
		assert.deepStrictEqual([ui.current!.placeholder, ui.current!.prompt], ['Enter an SSH destination (user@host). Use --bidirectional to let the host connect back.', prompt]);
		ui.current!.type('me@gpu.lab -p 2222');
		// All instructions stay in the placeholder while the person types.
		assert.strictEqual(ui.current!.prompt, prompt);
		ui.current!.accept();
		await adding;
		const bidirectional = agentPickers({ machines: () => MACHINES, facade }).manageMachines();
		await waitFor(() => ui.current?.title === 'Manage Machines');
		ui.current!.accept('Add Machine...');
		await waitFor(() => ui.current?.title === 'Manage Machines · Add');
		ui.current!.type(' me@gpu.lab -p 2222 --bidirectional ');
		ui.current!.accept();
		await bidirectional;
		assert.deepStrictEqual(terminals, [
			['Add Machine', ['add', 'me@gpu.lab', '-p', '2222']],
			['Add Machine', ['add', '--bidirectional', 'me@gpu.lab', '-p', '2222']]
		]);
		terminals.length = 0;

		const local = agentPickers({ machines: () => MACHINES, facade }).manageMachines();
		await waitFor(() => ui.current?.title === 'Manage Machines');
		ui.current!.accept('m910q · Local');
		await waitFor(() => ui.current?.title === 'Manage Machines · m910q (Local)');
		assert.deepStrictEqual([ui.current!.placeholder, ui.current!.labels()], ['Select an action', ['Rename...']]);
		assert.deepStrictEqual(ui.current!.items.map(themeIconId), ['edit']);
		ui.current!.hide();
		await local;

		const unnamed = agentPickers({ machines: () => [machine(HOST, '', 'online')], facade }).manageMachines();
		await waitFor(() => ui.current?.title === 'Manage Machines');
		ui.current!.accept('This machine · Local');
		await waitFor(() => ui.current?.title === 'Manage Machines · This machine (Local)');
		assert.deepStrictEqual([ui.current!.placeholder, ui.current!.labels()], ['Select an action', ['Rename...']]);
		// A machine without a name: its Rename says what the name is for
		ui.current!.accept('Rename...');
		await waitFor(() => ui.current?.title === 'Manage Machines · Rename');
		assert.deepStrictEqual([ui.current!.value, ui.current!.placeholder, ui.current!.prompt], ['', 'Enter a new machine name. It appears after @ in agent addresses.', undefined]);
		ui.current!.hide();
		await unnamed;
	});

	test('PICK-48: a machine this one saved offers its SSH steps - found on this machine\'s own row, as Facade Framework lists it - and one reached through another offers Rename... alone', async () => {
		const LAB = 'lab-id';
		const EDGE = 'edge-id';
		const signIn = ['facade', 'machine', 'add', '--home', '/srv/facade', '-p', '2222', 'me@lab.lab'];
		const machines = [
			machine(HOST, 'm910q', 'online', [savedHere(GPU, 'gpu'), savedHere(LAB, 'lab', signIn)]),
			machine(GPU, 'gpu', 'online', [{ machine_id: EDGE, initiator_machine_id: GPU, kind: 'saved', state: 'connected' }]),
			machine(LAB, 'lab', 'ssh_interaction_required', [savedHere(LAB, 'lab', signIn)]),
			machine(EDGE, 'edge', 'online')
		];
		const terminals: [string, readonly string[]][] = [];
		const facade = { terminal: (name: string, args: readonly string[]) => { terminals.push([name, args]); }, removeKey: async () => false };
		const step = async (name: string, state: string) => {
			const managing = agentPickers({ machines: () => machines, facade }).manageMachines();
			await waitFor(() => ui.current?.title === 'Manage Machines');
			ui.current!.accept(name);
			await waitFor(() => ui.current?.title === `Manage Machines · ${name} (${state})`);
			return { labels: ui.current!.labels(), managing };
		};

		// Saved here, online: its SSH terminal logs in with the saved arguments whole
		const gpu = await step('gpu', 'Online');
		assert.deepStrictEqual(gpu.labels, ['Open SSH Terminal', 'Rename...', 'Remove...']);
		ui.current!.accept('Open SSH Terminal');
		await gpu.managing;
		assert.deepStrictEqual(ui.terminals, [{ name: 'SSH · gpu', shellPath: 'ssh', shellArgs: ['-p', '2222', 'me@gpu.lab'] }]);

		// Saved here, needing sign-in: Sign In... runs the command Facade Framework gives for it
		const lab = await step('lab', 'Sign-in required');
		assert.deepStrictEqual(lab.labels, ['Sign In...', 'Open SSH Terminal', 'Rename...', 'Remove...']);
		assert.deepStrictEqual(ui.current!.items.map(themeIconId), ['sign-in', 'terminal', 'edit', 'trash']);
		ui.current!.accept('Sign In...');
		await lab.managing;
		assert.deepStrictEqual(terminals, [['Sign In to lab', ['add', '--home', '/srv/facade', '-p', '2222', 'me@lab.lab']]]);

		// Reached through gpu, which saved it: nothing of this machine's to sign in to, open or remove
		const edge = await step('edge', 'Online');
		assert.deepStrictEqual(edge.labels, ['Rename...']);
		ui.current!.hide();
		await edge.managing;
	});
});
