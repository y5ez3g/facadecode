/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import * as fs from 'fs';
import * as path from 'path';
import type { CliListArgs, LocationListArgs, MachineInfo, ResumeCandidate, ResumeListArgs, StartArgs } from '../base/frameworkProtocol';
import type { Catalog, Location, MachineLocation, WorkspaceFolderInfo } from '../core/ports';
import type { AgentPickerDeps, FrameworkPickerDeps } from '../ui/pickers/framework';
import { TestEmitter, withModules } from './withModules';

const BACK_BUTTON = { id: 'back' };

/** The editor's quick inputs as the pickers drive them: one shown at a time, the next hiding the one before, as VS Code does. */
class Ui {
	current: Input | undefined;
	readonly commands: unknown[][] = [];
	/** The editor's dialogs as they were asked, with the step up at the time: none, as a dialog hides it. */
	readonly dialogs: { readonly kind: 'warning' | 'addFolder'; readonly args: unknown[]; readonly over: string | undefined }[] = [];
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
			showWarningMessage: async (...args: unknown[]) => { ui.dialogs.push({ kind: 'warning', args, over: ui.current?.placeholder }); return ui.answer; }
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

	test('a remote environment is named as VS Code\'s remote indicator names it, from the authority the local window sees (LIFECYCLE-1.1)', () => {
		const { environmentLabel } = load<typeof import('../ui/pickers/location')>(require.resolve('../ui/pickers/location'));
		const hex = Buffer.from(JSON.stringify({ hostName: 'build.example.com', user: 'me' })).toString('hex');
		assert.deepStrictEqual([
			environmentLabel('ssh-remote', 'ssh-remote+fxl527night'), environmentLabel('ssh-remote', `ssh-remote+${hex}`), environmentLabel('ssh-remote', 'ssh-remote+deadbeef'),
			environmentLabel('ssh-remote'), environmentLabel('wsl', 'wsl+Ubuntu'), environmentLabel('dev-container', 'dev-container+7b7d'), environmentLabel('codespaces')
		], ['SSH: fxl527night', 'SSH: build.example.com', 'SSH: deadbeef', 'SSH', 'WSL: Ubuntu', 'Dev Container', 'codespaces']);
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
				const done = pickers.newAgent(LOGIN.id);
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
	});

	suite('Resume cwds within a location (WORKTREES-1.2)', () => {
		const NESTED = place('loc-main-api', 'api', SHOP, { path: '/main/api', uri: 'file:///main/api', kind: 'folder', git: 'none', within: MAIN.id });

		test('no picker offers a Resume cwd within a location: a folder\'s locations leave it out', () => {
			const { locationsIn } = load<typeof import('../ui/pickers/location')>(require.resolve('../ui/pickers/location'));
			const catalog: Catalog = { locations: [NESTED, MAIN, LOGIN], folders: [SHOP], pending: false };
			assert.deepStrictEqual([
				locationsIn(catalog, SHOP).map(each => each.id),
			], [[MAIN.id, LOGIN.id]]);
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

	suite('Location icons', () => {
		test('PANEL-1.5, WORKTREES-1.2: a location picker\'s icon is repo for a main checkout\'s root, worktree for a linked root, folder for a workspace folder opened inside a checkout and for a plain folder', () => {
			const { locationIcon } = load<typeof import('../ui/pickers/location')>(require.resolve('../ui/pickers/location'));
			const at = (more: Partial<Location>) => (locationIcon({ ...MAIN, ...more } as Location) as unknown as { id: string }).id;
			assert.deepStrictEqual([at({ kind: 'checkout', isMain: true }), at({ kind: 'checkout', isMain: false }), at({ kind: 'checkout', isMain: false, subfolder: true }), at({ kind: 'folder' })],
				['repo', 'worktree', 'folder', 'folder']);
		});
	});
});

