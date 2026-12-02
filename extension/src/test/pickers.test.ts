/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import type { CliListArgs, LocationListArgs, MachineInfo, ResumeCandidate, ResumeListArgs, StartArgs } from '../base/frameworkProtocol';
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
}

type Item = { label: string; description?: string; detail?: string; kind?: number; alwaysShow?: boolean; buttons?: readonly unknown[] } & Record<string, unknown>;

class Input {
	title: string | undefined;
	placeholder: string | undefined;
	prompt: string | undefined;
	value = '';
	valueSelection: unknown;
	validationMessage: string | undefined;
	busy = false;
	buttons: readonly unknown[] = [];
	items: readonly Item[] = [];
	activeItems: readonly Item[] = [];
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

function vscodeFor(ui: Ui) {
	return {
		EventEmitter: TestEmitter,
		window: {
			createQuickPick: () => new Input('pick', ui),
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

suite('Pickers: New Agent, Change Working Location, Change Name, Filter, Stop Agent (LIFECYCLE-1, 2, PANEL-2.3)', () => {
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
			media: { path: '/extension/media' } as never,
			locations: {
				snapshot: () => ({ locations: [], folders: ui.workspaceFolders, pending: false }),
				resolve: unexpected, refresh: unexpected, removalOf: unexpected,
				onDidChange: unexpected, onDidRemove: unexpected,
				workspaceLocations: unexpected, placeOf: unexpected, locationAt: unexpected, readFolder: unexpected
			},
			preferences: { preferences: () => ({}) }, agentFolders: () => [], isSettingsError: () => false, human: { error: unexpected },
			hostMachineId: () => 'local-id', machines: () => [],
			listClis: unexpected, listResumes: unexpected, start: unexpected, resume: unexpected,
			select: unexpected, notifyError: unexpected, icons: cli => cli, facade: { terminal: unexpected }, renameMachine: unexpected, removeMachine: unexpected,
			...overrides
		});
	}

	function agentPickers(overrides: Partial<AgentPickerDeps>) {
		const { createAgentPickers } = load<typeof import('../ui/pickers/framework')>(require.resolve('../ui/pickers/framework'));
		const unexpected = () => assert.fail('unexpected picker operation');
		return createAgentPickers({
			media: { path: '/extension/media' } as never,
			locations: { workspaceLocations: () => [], placeOf: (machine, path) => ({ machine, path, kind: 'folder', label: path }), refresh: async () => undefined },
			agents: { get: unexpected, list: unexpected, open: unexpected, stop: unexpected, rename: unexpected, setPinned: unexpected },
			hostMachineId: () => 'local-id', machines: () => [], listResumes: unexpected, resume: unexpected, ready: Promise.resolve(),
			select: unexpected, repeated: () => false, notifyError: unexpected, icons: cli => cli, facade: { terminal: unexpected }, renameMachine: unexpected, removeMachine: unexpected,
			...overrides
		});
	}

	test('UX-1.1: an Enter while the check of the same text is under way waits for that check, never asking Git again', async () => {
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

	test('UX-2.4: list ages follow VS Code\'s short words - but just now under 30 s - its unit thresholds and rounding, including old conversations', () => {
		const { ago } = load<typeof import('../ui/presentation')>(require.resolve('../ui/presentation'));
		const now = Date.UTC(2026, 10, 1, 12);
		const cases: readonly [number, string][] = [
			[0, 'just now'], [29.499, 'just now'], [29.5, '30 secs ago'], [59.499, '59 secs ago'],
			[59.5, '1 min ago'], [90, '2 mins ago'], [300, '5 mins ago'], [3_599, '60 mins ago'],
			[3_600, '1 hr ago'], [79_200, '22 hrs ago'], [86_399, '24 hrs ago'],
			[86_400, '1 day ago'], [259_200, '3 days ago'], [604_799, '7 days ago'],
			[604_800, '1 wk ago'], [1_209_600, '2 wks ago'], [2_591_999, '4 wks ago'],
			[2_592_000, '1 mo ago'], [7_776_000, '3 mos ago'], [31_535_999, '12 mos ago'],
			[31_536_000, '1 yr ago'], [63_072_000, '2 yrs ago']
		];
		for (const [seconds, expected] of cases) {
			assert.strictEqual(ago(now - seconds * 1_000, now, 'en'), expected, `${seconds} seconds`);
		}
		const future = now + 60_000;
		assert.strictEqual(ago(future, now, 'en'), new Intl.DateTimeFormat('en', { dateStyle: 'medium', timeStyle: 'medium' }).format(future));
	});

	test('UX-2.4: time phrases use the shipped editor-language translations', () => {
		const translated = vscodeFor(ui);
		const bundle = JSON.parse(fs.readFileSync(path.resolve(__dirname, '../../../l10n/bundle.l10n.zh-cn.json'), 'utf8')) as Record<string, string>;
		translated.l10n.t = (text, ...args) => (bundle[text] ?? text).replace(/\{(\d+)\}/g, (_, n) => String(args[Number(n)]));
		const { ago } = withModules({ vscode: translated })<typeof import('../ui/presentation')>(require.resolve('../ui/presentation'));
		const now = Date.UTC(2026, 10, 1, 12);
		assert.deepStrictEqual([0, 60, 300, 79_200, 86_400, 1_209_600, 7_776_000, 63_072_000].map(seconds => ago(now - seconds * 1_000, now, 'zh-cn')),
			['刚刚', '1 分钟前', '5 分钟前', '22 小时前', '1 天前', '2 周前', '3 个月前', '2 年前']);
	});

	suite('New Agent', () => {
		test('LIFECYCLE-1.1-1.3: New Agent starts at the checked location; a name, then New Location on a sleeping machine with a branch, go into one start', async () => {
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
				log: { event: assert.fail }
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
				const done = pickers.newAgent({ machine: 'local-id', folder: LOGIN.path });
				assert.strictEqual(ui.current!.busy, true);
				await settle();
				assert.deepStrictEqual([ui.current!.title, ui.current!.placeholder], ['New Agent', 'Select a CLI']);
				assert.deepStrictEqual(ui.current!.labels(), ['Codex', 'Options', 'Location', 'Name']);
				assert.deepStrictEqual([ui.current!.item('Location').description, ui.current!.item('Name').description], ['login-fix · shop · mbp', 'Auto-assign']);
				assert.deepStrictEqual(calls, [['clis', { folder: LOGIN.path, scope: undefined }]]);
				ui.current!.accept('Name');
				await settle();
				assert.deepStrictEqual([ui.current!.title, ui.current!.placeholder], ['New Agent · Name', 'Enter a name, or leave blank to auto-assign']);
				ui.current!.type('  Chosen Name  ');
				ui.current!.accept();
				await settle();
				ui.current!.accept('Location');
				await settle();
				assert.deepStrictEqual([ui.current!.title, ui.current!.placeholder], ['New Agent · Location', 'Select a location']);
				assert.deepStrictEqual(ui.current!.labels(), ['mbp · Local', 'docs', 'shop', 'login-fix', 'Options', 'New Location...']);
				assert.strictEqual(ui.current!.activeItems[0]?.label, 'login-fix');
				ui.current!.accept('New Location...');
				await settle();
				assert.deepStrictEqual([ui.current!.title, ui.current!.placeholder], ['New Location · Machine', 'Select a machine']);
				assert.deepStrictEqual(ui.current!.items.map(item => [item.label, item.description]), [['mbp · Local', undefined], ['gpu', '1234abcd · Sleeping']]);
				ui.current!.accept('gpu');
				await settle();
				assert.deepStrictEqual([ui.current!.title, ui.current!.placeholder], ['New Location · Path · gpu', 'Enter a path']);
				ui.current!.type('/another/work path');
				ui.current!.accept();
				await settle();
				assert.deepStrictEqual([ui.current!.title, ui.current!.placeholder], ['New Location · Worktree', 'Enter a branch for a new worktree, or leave blank to use work path']);
				ui.current!.type('feat/ui');
				ui.current!.accept();
				await settle();
				assert.deepStrictEqual(ui.current!.labels(), ['Muse Code', 'Options', 'Location', 'Name']);
				assert.deepStrictEqual([ui.current!.item('Location').description, ui.current!.item('Name').description], ['feat/ui · New worktree from work path · gpu', 'Chosen Name']);
				assert.deepStrictEqual(starts, []);
				ui.current!.accept('Muse Code');
				await done;
				assert.deepStrictEqual(calls.slice(1), [
					['local locations', { folders: [SHOP.path, DOCS.path] }],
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
			assert.deepStrictEqual([ui.current!.validationMessage, reads], [refusal, [['lab-id', '/srv/work']]]);
			flow.close();
			await choosing;
		});

		test('RULES-6.5: same-name machines keep their canonical selectors, including a saved sleeping machine', async () => {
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
					return { locations: [{ location_id: 'loc-home', path: found.home, label: 'Login home', kind: 'folder' }] };
				},
				log: { event: assert.fail }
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

		/** A catalog whose folders are read as they are asked, but those in `gone`, as the machine's catalog does. */
		function launchCatalog(folders: () => readonly WorkspaceFolderInfo[], gone: ReadonlySet<string> = new Set()): FrameworkPickerDeps['locations'] {
			const unexpected = () => assert.fail('unexpected catalog operation');
			const placeOf = (machine: string, path: string): MachineLocation => ({ machine, path, kind: 'folder', label: path.split('/').pop()! });
			return {
				snapshot: () => ({ locations: [], folders: folders(), pending: false }),
				placeOf,
				readFolder: async (machine, folder) => {
					if (gone.has(folder)) { throw new Error(`${folder} does not exist.`); }
					return { location: placeOf(machine, folder) };
				},
				workspaceLocations: () => folders().map(folder => placeOf('local-id', folder.path)),
				refresh: async () => undefined,
				onDidChange: () => ({ dispose: () => undefined }),
				resolve: unexpected, removalOf: unexpected, onDidRemove: unexpected, locationAt: unexpected
			};
		}
		const online = (machine_id: string, name: string, state: MachineInfo['state'] = 'online'): MachineInfo => ({ machine_id, short_id: machine_id.slice(0, 8), name, selector: name, state, connections: [] });
		const codex = { cli: 'codex', display_name: 'Codex', available: true, overrides: { model: false, effort: false } };

		test('LIFECYCLE-1.2: New Agent starts at the location checked in the filter; else the last start on another machine, unless that machine cannot be reached; else this machine\'s last folder; else the workspace\'s first folder; else home', async () => {
			let folders: readonly WorkspaceFolderInfo[] = [SHOP, DOCS];
			let preferences: LaunchPreferences = { start: { machine: 'gpu-id', folder: '/gpu/work' }, localFolder: '/shop/sub' };
			const machines = [online('local-id', 'mbp'), online('gpu-id', 'gpu')];
			const gone = new Set<string>();
			const asked: string[] = [];
			const { newAgent } = frameworkPickers({
				locations: launchCatalog(() => folders, gone),
				preferences: { preferences: () => preferences },
				machines: () => machines,
				listClis: async args => {
					asked.push(`${args.scope?.kind === 'machine' ? args.scope.machine : 'here'} ${args.folder}`);
					return { clis: [codex] };
				}
			});
			/** Where New Agent opens: the machine and folder its CLIs are listed for, then the person leaves it. */
			const opensAt = async (checked?: { machine: string; folder: string }) => {
				const done = newAgent(checked);
				await settle();
				assert.deepStrictEqual(ui.current!.labels(), ['Codex', 'Options', 'Location', 'Name']);
				ui.current!.hide();
				await done;
				return asked.splice(0);
			};
			// 1. The location checked in the filter, before every remembered one
			assert.deepStrictEqual(await opensAt({ machine: 'local-id', folder: DOCS.path }), [`here ${DOCS.path}`]);
			// 2. The last start on another machine that can be reached
			assert.deepStrictEqual(await opensAt(), ['gpu /gpu/work']);
			// 3. This machine's last folder: the other machine cannot be reached, or its folder is gone
			machines[1] = online('gpu-id', 'gpu', 'unreachable');
			assert.deepStrictEqual(await opensAt(), ['here /shop/sub']);
			machines.pop();
			assert.deepStrictEqual(await opensAt(), ['here /shop/sub']);
			// A saved machine that is only disconnected can still be reached
			machines.push(online('gpu-id', 'gpu', 'disconnected'));
			assert.deepStrictEqual(await opensAt(), ['gpu /gpu/work']);
			machines[1] = online('gpu-id', 'gpu');
			gone.add('/gpu/work');
			assert.deepStrictEqual(await opensAt(), ['here /shop/sub']);
			// A last start on this machine is this machine's last folder
			preferences = { start: { machine: 'local-id', folder: '/shop/sub' }, localFolder: '/shop/sub' };
			assert.deepStrictEqual(await opensAt(), ['here /shop/sub']);
			// 4. The workspace's first folder, with none remembered or the one remembered gone
			gone.add('/shop/sub');
			assert.deepStrictEqual(await opensAt(), [`here ${SHOP.path}`]);
			preferences = {};
			assert.deepStrictEqual(await opensAt(), [`here ${SHOP.path}`]);
			// 5. Home, with no folder open and none used
			folders = [];
			assert.deepStrictEqual(await opensAt(), [`here ${os.homedir()}`]);
		});

		test('LIFECYCLE-1.5: a start Facade Framework refuses selects no card and says Could not start {0}: {1}., with Edit in facade.json where the settings file caused it', async () => {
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
				['Could not start Codex CLI: branch feat/x already exists.', { settingsFile: false }],
				['Could not start Codex CLI: facade.json line 3: unexpected token.', { settingsFile: true }]
			]);
		});

		test('ARCHITECTURE-3.2: New Agent\'s rows show $(…) in a CLI\'s name, a machine\'s, a folder\'s, a typed name and a settings problem as text, never as an icon', async () => {
			const folder: WorkspaceFolderInfo = { ...SHOP, name: '$(rocket) shop', path: '/$(rocket) shop' };
			const { newAgent } = frameworkPickers({
				locations: launchCatalog(() => [folder]),
				machines: () => [online('local-id', '$(zap) mbp')],
				listClis: async () => ({ clis: [{ ...codex, display_name: '$(beaker) Codex' }], settings_problem: 'facade.json line 3: $(error) is no CLI' })
			});
			const done = newAgent();
			await settle();
			assert.deepStrictEqual(ui.current!.items.map(item => [item.label, item.description]), [
				['\\$(beaker) Codex', undefined],
				['Invalid Configuration', 'facade.json line 3: \\$(error) is no CLI · Edit in facade.json to resolve'],
				['Options', undefined],
				['Location', '\\$(rocket) shop · / · \\$(zap) mbp'],
				['Name', 'Auto-assign']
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

		test('LIFECYCLE-3.2, 5.4: Resume lists ended agents from one reachable call, then one saved-session call per workspace location, one row per machine, CLI and session', async () => {
			const candidate = { cli: 'claude', folder: MAIN.path, machine_id: 'local-id', session: 'shared', title: 'Saved title', name: 'Ada' };
			const firstRef = { machine_id: candidate.machine_id, agent_id: 'a1' };
			const secondRef = { machine_id: candidate.machine_id, agent_id: 'a2' };
			const first: ResumeCandidate = { ...candidate, target: { kind: 'agent', reference: firstRef }, agent: firstRef };
			const second: ResumeCandidate = { ...candidate, session: 'other', target: { kind: 'agent', reference: secondRef }, agent: secondRef };
			const history: ResumeCandidate = {
				...candidate, name: undefined, session: 'session', title: 'CLI history',
				target: { kind: 'session', machine_id: candidate.machine_id, cli: candidate.cli, session: 'session', folder: MAIN.path }
			};
			const queries: ResumeListArgs[] = [];
			const picked: ResumeCandidate[] = [];
			const selected: string[] = [];
			const { resumeAgent } = agentPickers({
				locations: {
					workspaceLocations: () => [SHOP, DOCS].map(folder => ({ machine: 'local-id', path: folder.path, kind: 'folder', label: folder.name })),
					placeOf: (machine, path) => ({ machine, path, kind: 'folder', label: path }), refresh: async () => undefined
				},
				listResumes: async args => {
					queries.push(args);
					return {
						items: args.scope?.kind === 'reachable' ? [first, second, first, history] : args.folder === SHOP.path ? [second, history] : [history],
						machines: [{ machine_id: candidate.machine_id, short_id: '11111111', name: 'mbp', selector: 'mbp', state: 'online', status: 'answered' }]
					};
				},
				resume: async entry => { picked.push(entry); return 'resumed'; },
				select: run => selected.push(run)
			});
			const done = resumeAgent();
			await settle();
			const picker = ui.current!;
			assert.strictEqual(picker.title, 'Resume Agent');
			assert.strictEqual(picker.placeholder, 'Select an agent to resume');
			assert.deepStrictEqual(queries, [
				...[SHOP.path, DOCS.path].map(folder => ({ folder, scope: { kind: 'local' }, folder_scope: 'cwd' })),
				{ scope: { kind: 'reachable' }, folder_scope: 'all' }
			]);
			assert.strictEqual(picker.busy, false);
			assert.deepStrictEqual(picker.labels(), ['mbp · Local', 'Ada · a1@mbp', 'Ada · a2@mbp', 'Saved CLI Sessions', 'CLI history']);
			// Each row says its folder and context; an ended agent adds the title its CLI set
			assert.deepStrictEqual(picker.items.map(item => item.description), [undefined, 'main · / · Saved title', 'main · / · Saved title', undefined, 'main · /']);
			picker.activate(2);
			picker.accept();
			await done;
			assert.deepStrictEqual(picked, [second]);
			assert.strictEqual(picked[0], second);
			assert.deepStrictEqual(selected, ['resumed']);
		});
	});

	suite('Filter Agents', () => {
		type Setting = import('../ui/order').PanelFilterSetting;
		const HERE: MachineLocation = { machine: 'here', path: '/shop', kind: 'main', label: 'main' };
		const API: MachineLocation = { machine: 'devbox', path: '/work/api', kind: 'folder', label: 'api' };
		const NAMES: Record<string, string> = { here: 'm910q', devbox: 'devbox' };

		/** Filter Agents over a model whose numbers and rows are given, and what it set. */
		const open = (filter: Setting, loading = false, numbers = { workspace: 3, all: 7 }) => {
			const { pickFilter } = load<typeof import('../ui/pickers/filter')>(require.resolve('../ui/pickers/filter'));
			const set: Setting[] = [];
			const changed = new TestEmitter<{ loading: boolean }>();
			let isLoading = loading;
			const model = {
				count: (each: Setting) => each.kind === 'workspace' ? numbers.workspace : each.kind === 'all' ? numbers.all : 0,
				currentFilter: () => filter,
				filterRows: () => [{ location: HERE, count: 2 }, { location: API, count: 1 }],
				setFilter: (each: Setting) => void set.push(each),
				state: () => ({ loading: isLoading }),
				onDidChange: changed.event
			};
			const done = pickFilter(model as never, { hostMachineId: () => 'here', machineName: machine => NAMES[machine] });
			const loaded = () => { isLoading = false; changed.fire({ loading: false }); };
			return { input: ui.current!, set, done, loaded };
		};
		const checked = (input: Input) => input.selectedItems.map(item => item.label);

		test('PANEL-2.3: one multi-select titled Filter Agents - All, then Auto, each saying what it shows and its number, then the locations where agents run by machine, this machine first as Local - opening with the current filter checked', async () => {
			const { input, done } = open({ kind: 'locations', places: [{ machine: 'devbox', folder: '/work/api' }] });
			const shown = [input.title, input.placeholder, input.canSelectMany, input.matchOnDescription,
				input.items.map(item => [item.label, item.kind === -1 ? 'separator' : item.description]), checked(input)];
			input.hide();
			await done;
			assert.deepStrictEqual(shown, ['Filter Agents', 'Select locations to show', true, true, [
				['All', 'All machines · 7 agents'], ['Auto', 'This workspace · 3 agents'],
				['m910q · Local', 'separator'], ['shop', '/ · 2 agents'],
				['devbox', 'separator'], ['api', '/work · 1 agent']
			], ['api']]);
			const one = open({ kind: 'workspace' }, false, { workspace: 1, all: 1 });
			const singular = one.input.items.slice(0, 2).map(item => item.description);
			one.input.hide();
			await one.done;
			assert.deepStrictEqual(singular, ['All machines · 1 agent', 'This workspace · 1 agent']);
		});

		test('PANEL-2.3: checking All or Auto unchecks every other row, a location unchecks those two, none checked is Auto, all at once (Ctrl+A) is All; Enter applies, Escape changes nothing', async () => {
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
			input.check('All', 'Auto', 'shop', 'api');
			steps.push(checked(input));
			input.check('shop', 'api');
			input.accept();
			await first.done;
			const second = open({ kind: 'all' });
			second.input.check('shop');
			second.input.hide();
			await second.done;
			assert.deepStrictEqual([steps, first.set, second.set], [
				[['Auto'], ['shop'], ['shop', 'api'], ['All'], ['Auto'], ['All']],
				[{ kind: 'locations', places: [{ machine: 'here', folder: '/shop' }, { machine: 'devbox', folder: '/work/api' }] }],
				[]
			]);
		});

		test('PANEL-2.3: while the agent list loads the picker is busy with no rows, then opens with the current filter checked', async () => {
			const { input, loaded, done } = open({ kind: 'all' }, true);
			const loading = [input.busy, input.items.length];
			loaded();
			const ready = [input.busy, input.items.length, checked(input)];
			input.hide();
			await done;
			assert.deepStrictEqual([loading, ready], [[true, 0], [false, 6, ['All']]]);
		});

		test('PANEL-2.3: a search that matches a machine\'s name keeps every location of that machine, whatever it says of them, checked rows staying checked', async () => {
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

suite('Pickers: Go to Agent and Manage Machines (LIFECYCLE-2.3, COLLABORATION-5.3)', () => {
	const HOST = 'local-id';
	const GPU = 'gpu-id';
	let ui: Ui;
	let load: <T>(file: string) => T;
	const minutesAgo = (minutes: number) => Date.now() - minutes * 60_000;

	setup(() => {
		ui = new Ui();
		load = withModules({ vscode: { ...vscodeFor(ui), env: { language: 'en' } } });
	});

	function agentPickers(overrides: Partial<AgentPickerDeps>) {
		const { createAgentPickers } = load<typeof import('../ui/pickers/framework')>(require.resolve('../ui/pickers/framework'));
		const unexpected = () => assert.fail('unexpected picker operation');
		return createAgentPickers({
			media: { path: '/extension/media' } as never,
			// Every agent works in a worktree of `shop`: its row says the worktree's folder, then its repository (WORKTREES-1.2)
			locations: {
				workspaceLocations: () => [],
				placeOf: (machine, folder) => ({ machine, path: folder, kind: 'worktree', label: 'login-fix', repository: 'shop' }),
				refresh: async () => undefined
			},
			agents: { get: unexpected, list: unexpected, open: unexpected, stop: unexpected, rename: unexpected, setPinned: unexpected },
			hostMachineId: () => HOST, machines: () => [], listResumes: unexpected, resume: unexpected, ready: Promise.resolve(),
			select: unexpected, repeated: () => false, notifyError: unexpected, icons: cli => cli, facade: { terminal: unexpected }, renameMachine: unexpected, removeMachine: unexpected,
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

	test('LIFECYCLE-2.3: Go to Agent lists every running agent by machine - this one first as Local, the newest first - names repeated with their reference, a nameless one by its title; choosing opens and selects it', async () => {
		const agents = [
			running(`${HOST}/a1`, HOST, 'Sensor', minutesAgo(10)),
			running(`${HOST}/a2`, HOST, 'Sensor', minutesAgo(1)),
			running(`${GPU}/a3`, GPU, '', minutesAgo(2), 'Fix flaky test')
		];
		const opened: string[] = [];
		const selected: string[] = [];
		const going = agentPickers({
			machines: () => MACHINES,
			repeated: run => run.endsWith('/a1') || run.endsWith('/a2'),
			agents: { list: () => agents as never, get: () => undefined, open: async (run: string) => { opened.push(run); return true; } } as never,
			select: run => { selected.push(run); }
		}).goToAgent();
		await waitFor(() => !!ui.current && !ui.current.busy && ui.current.items.length > 0);
		const picker = ui.current!;
		assert.deepStrictEqual([picker.title, picker.placeholder], ['Go to Agent', 'Select a running agent']);
		assert.deepStrictEqual(picker.items.map(item => [item.kind === -1 ? 'separator' : 'row', item.label, item.description]), [
			['separator', 'm910q · Local', undefined],
			['row', 'Sensor · a2@m910q', '1 min ago · login-fix · shop'],
			['row', 'Sensor · a1@m910q', '10 mins ago · login-fix · shop'],
			['separator', 'gpu', undefined],
			['row', 'Fix flaky test', '2 mins ago · login-fix · shop · Fix flaky test']
		], 'no row says the machine its group names, or a state');
		picker.accept('Fix flaky test');
		await going;
		assert.deepStrictEqual([opened, selected], [[`${GPU}/a3`], [`${GPU}/a3`]]);
	});

	test('LIFECYCLE-2.3: with no agent running, Go to Agent says so in its placeholder', async () => {
		const going = agentPickers({ agents: { list: () => [], get: () => undefined } as never }).goToAgent();
		await waitFor(() => !!ui.current && !ui.current.busy && ui.current.placeholder === 'No running agents');
		assert.deepStrictEqual(ui.current!.items, []);
		ui.current!.hide();
		await going;
	});

	test('LIFECYCLE-2.3, UX-1.3: where the running agents cannot be read, Go to Agent closes and says why', async () => {
		const errors: string[] = [];
		const ready = Promise.reject(new Error('Facade Code did not respond in 10 seconds'));
		ready.catch(() => undefined);
		await agentPickers({ ready, notifyError: text => { errors.push(text); } }).goToAgent();
		await waitFor(() => errors.length > 0);
		assert.deepStrictEqual(errors, ['Could not list running agents: Facade Code did not respond in 10 seconds.']);
		assert.ok(!ui.current?.shown, 'the picker is closed');
	});

	test('COLLABORATION-5.3, PICK-51: Manage Machines lists this machine first as Local, saying no state, the others with theirs, then Add Machine...; a machine\'s step renames it through Facade Framework, which alone judges the name', async () => {
		const renames: [string, string][] = [];
		const errors: string[] = [];
		const refusal = 'a machine name begins with a lowercase letter or digit and uses lowercase letters, digits and hyphens';
		const renameMachine = async (machine: string, name: string) => {
			renames.push([machine, name]);
			if (name.startsWith('-')) { throw new Error(refusal); }
		};
		const rename = async (typed: string) => {
			ui.current!.accept('gpu');
			await waitFor(() => ui.current?.title === 'Manage Machines · gpu');
			ui.current!.accept('Rename...');
			await waitFor(() => ui.current?.title === 'Manage Machines · Rename');
			const step = ui.current!;
			assert.deepStrictEqual([step.value, step.prompt], ['gpu', 'Agent references use the machine name, such as a3@gpu.']);
			step.type(typed);
			step.accept();
			await waitFor(() => renames.length > 0 && ui.current?.title === 'Manage Machines');
		};
		const managing = agentPickers({ machines: () => MACHINES, renameMachine, notifyError: text => { errors.push(text); } }).manageMachines();
		await waitFor(() => ui.current?.title === 'Manage Machines');
		const machines = ui.current!;
		assert.strictEqual(machines.placeholder, 'Select a machine');
		assert.deepStrictEqual(machines.items.map(item => [item.label, item.description]),
			[['m910q · Local', undefined], ['gpu', 'Online'], ['Options', undefined], ['Add Machine...', undefined]]);
		machines.accept('gpu');
		await waitFor(() => ui.current?.title === 'Manage Machines · gpu');
		assert.deepStrictEqual([ui.current!.placeholder, ui.current!.labels()], ['Online', ['Open SSH Terminal', 'Rename...', 'Remove...']]);
		ui.current!.back();
		await waitFor(() => ui.current?.title === 'Manage Machines');

		// machine.rename, by its selector
		await rename('gpu-lab');
		assert.deepStrictEqual([renames.splice(0), errors], [[['gpu.lab', 'gpu-lab']], []]);
		// A name SHELL-20 does not allow goes to Facade Framework too, which refuses it and says why
		await rename('-box');
		assert.deepStrictEqual(renames, [['gpu.lab', '-box']]);
		await waitFor(() => errors.length > 0);
		assert.deepStrictEqual(errors, [`Could not rename gpu: ${refusal}.`]);
		ui.current!.hide();
		await managing;
	});

	test('COLLABORATION-5.3, PICK-52: removing a machine asks first, then removes it through Facade Framework; a failure says Facade Framework\'s reason', async () => {
		const removed: string[] = [];
		const errors: string[] = [];
		ui.answer = 'Remove';
		const managing = agentPickers({
			machines: () => MACHINES, notifyError: text => { errors.push(text); },
			removeMachine: async machine => { removed.push(machine); throw new Error('the machine gpu has running agents of this one.'); }
		}).manageMachines();
		await waitFor(() => ui.current?.title === 'Manage Machines');
		ui.current!.accept('gpu');
		await waitFor(() => ui.current?.title === 'Manage Machines · gpu');
		ui.current!.accept('Remove...');
		await waitFor(() => removed.length > 0);
		assert.deepStrictEqual(ui.dialogs.map(dialog => dialog.args), [['Remove the connection to gpu?', {
			modal: true, detail: 'This machine will disconnect from gpu and revoke its SSH access here. Active agents on gpu will continue running.'
		}, 'Remove']]);
		assert.deepStrictEqual(removed, ['gpu.lab']);
		await waitFor(() => errors.length > 0);
		assert.deepStrictEqual(errors, ['Could not remove gpu: the machine gpu has running agents of this one.']);
		await waitFor(() => ui.current?.title === 'Manage Machines');
		ui.current!.hide();
		await managing;
	});

	test('COLLABORATION-5.3: Add Machine... opens a terminal running Shell\'s own add with what was typed; this machine\'s step offers Rename... alone', async () => {
		const terminals: [string, readonly string[]][] = [];
		const facade = { terminal: (name: string, args: readonly string[]) => { terminals.push([name, args]); } };
		const adding = agentPickers({ machines: () => MACHINES, facade }).manageMachines();
		await waitFor(() => ui.current?.title === 'Manage Machines');
		ui.current!.accept('Add Machine...');
		await waitFor(() => ui.current?.title === 'Manage Machines · Add');
		assert.strictEqual(ui.current!.placeholder, "Enter SSH destination and options, as after 'ssh'");
		ui.current!.type('me@gpu.lab -p 2222');
		ui.current!.accept();
		await adding;
		assert.deepStrictEqual(terminals, [['Add Machine', ['add', 'me@gpu.lab', '-p', '2222']]]);

		const local = agentPickers({ machines: () => MACHINES, facade }).manageMachines();
		await waitFor(() => ui.current?.title === 'Manage Machines');
		ui.current!.accept('m910q · Local');
		await waitFor(() => ui.current?.title === 'Manage Machines · m910q');
		assert.deepStrictEqual([ui.current!.placeholder, ui.current!.labels()], ['', ['Rename...']], 'this machine is always online: no state');
		ui.current!.hide();
		await local;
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
		const facade = { terminal: (name: string, args: readonly string[]) => { terminals.push([name, args]); } };
		const step = async (name: string) => {
			const managing = agentPickers({ machines: () => machines, facade }).manageMachines();
			await waitFor(() => ui.current?.title === 'Manage Machines');
			ui.current!.accept(name);
			await waitFor(() => ui.current?.title === `Manage Machines · ${name}`);
			return { labels: ui.current!.labels(), managing };
		};

		// Saved here, online: its SSH terminal logs in with the saved arguments whole
		const gpu = await step('gpu');
		assert.deepStrictEqual(gpu.labels, ['Open SSH Terminal', 'Rename...', 'Remove...']);
		ui.current!.accept('Open SSH Terminal');
		await gpu.managing;
		assert.deepStrictEqual(ui.terminals, [{ name: 'SSH · gpu', shellPath: 'ssh', shellArgs: ['-p', '2222', 'me@gpu.lab'] }]);

		// Saved here, needing sign-in: Sign In... runs the command Facade Framework gives for it
		const lab = await step('lab');
		assert.deepStrictEqual(lab.labels, ['Sign In...', 'Open SSH Terminal', 'Rename...', 'Remove...']);
		ui.current!.accept('Sign In...');
		await lab.managing;
		assert.deepStrictEqual(terminals, [['Sign In to lab', ['add', '--home', '/srv/facade', '-p', '2222', 'me@lab.lab']]]);

		// Reached through gpu, which saved it: nothing of this machine's to sign in to, open or remove
		const edge = await step('edge');
		assert.deepStrictEqual(edge.labels, ['Rename...']);
		ui.current!.hide();
		await edge.managing;
	});
});
