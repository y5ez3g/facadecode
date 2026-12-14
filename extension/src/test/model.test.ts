/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import type { Catalog, Location, MachineLocation, Pin, RunChange, RunFacts, WorkspaceFolderInfo } from '../core/ports';
import type * as CardViewModule from '../ui/cardView';
import type * as ModelModule from '../ui/model';
import type { PanelModel } from '../ui/model';
import { PanelPrefs, Storage } from '../ui/order';
import type { DetailFacts, DetailPlace, PanelState } from '../webview/protocol';
import { TestEmitter, withModules } from './withModules';

const l10n = { t: (text: string, ...args: unknown[]) => text.replace(/\{(\d+)\}/g, (_, n: string) => String(args[Number(n)])) };
const load = withModules({ vscode: { l10n } });
const { PanelModel: Model } = load<typeof ModelModule>(require.resolve('../ui/model'));
const WORDS = load<typeof CardViewModule>(require.resolve('../ui/cardView')).cardWords();

const HERE = 'here';
const SHOP: WorkspaceFolderInfo = { index: 0, name: 'shop', uri: 'file:///shop', path: '/shop' };
/** This workspace's locations as `location.list` reported them: the repository and a worktree of it outside the folder. */
const MAIN: MachineLocation = { machine: HERE, path: '/shop', kind: 'main', label: 'main' };
const LOGIN: MachineLocation = { machine: HERE, path: '/worktrees/login-fix', kind: 'worktree', label: 'login-fix', repository: 'shop' };
const ELSEWHERE: MachineLocation = { machine: HERE, path: '/elsewhere', kind: 'folder', label: 'elsewhere' };
/** An earlier version's location of the window's catalog, by its ID. */
const MAIN_ID = 'loc-main';

const key = (n: number) => `${HERE}/a${n}`;

function run(n: number, more: Partial<RunFacts> = {}): RunFacts {
	return {
		id: key(n), alias: `a${n}`, address: `a${n}@${HERE}`, name: `Agent ${n}`, cli: 'claude', displayName: 'Claude Code', command: 'claude',
		location: `${HERE}:${MAIN.path}`, cwd: MAIN.path, environment: `machine:${HERE}`, yolo: true, createdAt: n,
		activity: 'working', reporting: true, root: key(n), origin: 'human', tools: 'available', pinnable: true,
		framework: { reference: { machine_id: HERE, agent_id: `a${n}` }, state: 'working', local: true }, ...more
	};
}

/** The facts with Facade Framework's state `state`. */
function state(n: number, value: NonNullable<RunFacts['framework']>['state']): Partial<RunFacts> {
	return { framework: { reference: { machine_id: HERE, agent_id: `a${n}` }, state: value, local: true } };
}

class Agents {
	readonly runs = new Map<string, RunFacts>();
	readonly changes = new TestEmitter<RunChange>();
	readonly onDidChange = this.changes.event;
	list(): readonly RunFacts[] { return [...this.runs.values()]; }
	get(run: string): RunFacts | undefined { return this.runs.get(run); }
	/** The saved Pins' IDs, in their saved order. */
	saved: string[] = [];
	pins(): readonly Pin[] { return this.saved.map(id => ({ id, conversation: { environment: 'local', cli: 'claude', sessionId: id }, location: MAIN_ID, cwd: MAIN.path, name: id })); }
	reorderPins(ids: readonly string[]): void { this.saved = [...ids]; }
	add(facts: RunFacts): void { this.runs.set(facts.id, facts); this.changes.fire({ run: facts.id, kind: 'added' }); }
	update(run: string, more: Partial<RunFacts>, kind: RunChange['kind']): void { this.runs.set(run, { ...this.runs.get(run)!, ...more }); this.changes.fire({ run, kind }); }
	remove(run: string): void { this.runs.delete(run); this.changes.fire({ run, kind: 'removed', cause: 'exit' }); }
}

class Locations {
	workspace: MachineLocation[] = [MAIN, LOGIN];
	readonly known: MachineLocation[] = [MAIN, LOGIN, ELSEWHERE];
	catalog: Catalog = { locations: [{ id: MAIN_ID, path: MAIN.path, uri: 'file:///shop', environment: 'local', label: 'main', folders: [SHOP], kind: 'checkout', opened: true, git: 'ok' } as Location], folders: [SHOP], pending: false };
	readonly changed = new TestEmitter<void>();
	readonly onDidChange = this.changed.event;
	workspaceLocations(): readonly MachineLocation[] { return this.workspace; }
	placeOf(machine: string, folder: string): MachineLocation {
		return this.known.find(each => each.machine === machine && each.path === folder) ?? { machine, path: folder, kind: 'folder', label: folder.split('/').pop()! };
	}
	snapshot(): Catalog { return this.catalog; }
	resolve(id: string): Location | undefined { return this.catalog.locations.find(each => each.id === id); }
}

class Memory implements Storage {
	readonly values = new Map<string, unknown>();
	get<T>(key: string): T | undefined { return this.values.get(key) as T | undefined; }
	update(key: string, value: unknown): Thenable<void> { this.values.set(key, value === undefined ? undefined : JSON.parse(JSON.stringify(value))); return Promise.resolve(); }
}

const tick = () => new Promise(resolve => setImmediate(resolve));

suite('The panel model: one coherent state (VIEW-9, VIEW-41, VIEW-57)', () => {
	let agents: Agents;
	let locations: Locations;
	let storage: Memory;
	let models: PanelModel[];
	let states: PanelState[];
	let focused: boolean;
	let grouped: boolean;
	let details: (run: string) => Promise<DetailFacts | undefined>;
	/** Where each run works, as memory knows it for its details. */
	let places: Map<string, DetailPlace>;

	const make = (ready: Promise<unknown> = Promise.resolve(), machineName?: ModelModule.PanelModelDeps['machineName']) => {
		const model = new Model({ agents, locations, hostMachineId: () => HERE, machineName, prefs: new PanelPrefs(storage), words: WORDS, ready, groupByFolder: () => grouped,
			place: run => places.get(run), details: run => details(run), focused: () => focused });
		model.onDidChange(state => states.push(state));
		models.push(model);
		return model;
	};
	const names = (state: PanelState) => state.cards.map(card => card.name);

	setup(() => {
		agents = new Agents();
		locations = new Locations();
		storage = new Memory();
		models = [];
		states = [];
		focused = true;
		grouped = true;
		places = new Map();
		details = async run => ({ runId: run, place: { icon: 'repo', name: 'main', context: '~' } });
	});

	teardown(() => models.forEach(model => model.dispose()));

	test('VIEW-4, VIEW-6: until the agents watch loads it is loading and says no empty state; then why it is empty - none running anywhere, or how many the filter hides', async () => {
		let loaded!: () => void;
		const model = make(new Promise<void>(resolve => loaded = resolve));
		await tick();
		const loading = [model.state().loading, model.state().empty];
		loaded();
		await tick();
		const none = [model.state().empty, model.state().hidden];
		agents.add(run(1, { cwd: ELSEWHERE.path }));
		agents.add(run(2, { cwd: ELSEWHERE.path }));
		await tick();
		const hidden = [model.state().empty, model.state().hidden, model.state().cardCount, model.state().filter];
		model.setFilter({ kind: 'all' });
		await tick();
		assert.deepStrictEqual([loading, none, hidden, [model.state().empty, model.state().hidden, names(model.state()), model.state().filter]], [
			[true, undefined], ['noAgents', 0], ['noMatch', 2, 2, 'workspace'], [undefined, 0, ['Agent 1', 'Agent 2'], 'all']
		]);
	});

	test('U02: whatever changes in one moment goes out as one state, each a new revision', async () => {
		const model = make();
		await tick();
		const before = states.length;
		agents.add(run(1));
		agents.add(run(2));
		model.select(key(1));
		await tick();
		assert.deepStrictEqual([states.length - before, names(model.state()), model.state().revision > states[before - 1].revision], [1, ['Agent 1', 'Agent 2'], true]);
	});

	test('VIEW-57: reported changes publish in the same turn, while hidden and session-name-only changes send nothing', async () => {
		const model = make();
		agents.add(run(1));
		agents.add(run(2, { cwd: ELSEWHERE.path }));
		await tick();
		const sent = () => states.length;
		const first = sent();
		agents.update(key(1), { said: 'One', saidSource: { kind: 'person' } }, 'reported');
		await tick();
		const leading = sent() - first;
		agents.update(key(1), { said: 'Two' }, 'reported');
		agents.update(key(1), { said: 'Three' }, 'reported');
		await tick();
		const trailing = [sent() - first, model.state().cards[0].line];
		agents.update(key(2), { said: 'Hidden' }, 'reported');
		agents.update(key(1), { sessionName: 'Fix login' }, 'reported');
		await tick();
		const quiet = [sent() - first, model.state().cards[0].session];
		agents.update(key(1), state(1, 'error'), 'reported');
		await tick();
		assert.deepStrictEqual([leading, trailing, quiet, sent() - first, model.state().cards[0].dot, model.state().cards[0].session],
			[1, [2, 'Three'], [2, undefined], 3, 'error', 'Fix login']);
	});

	test('VIEW-33: a card carries all its details say, from memory - its CLI\'s name for its session and never its title, and where it works where memory knows it - so that they draw at once; only a card without a place has it read', async () => {
		const model = make();
		const worktree: DetailPlace = { icon: 'worktree', name: 'login-fix', context: 'shop' };
		places.set(key(1), worktree);
		agents.add(run(1, { title: 'Fix login', sessionName: '  Login redirect loop  ' }));
		agents.add(run(2, { title: 'Fix login' }));
		agents.add(run(3, { sessionName: ' ' }));
		await tick();
		const cards = model.state().cards.map(card => [card.name, card.session, card.place]);
		let reads = 0;
		details = async run => { reads++; return { runId: run, place: { icon: 'folder', name: 'elsewhere', context: '/tmp' } }; };
		const read = await model.details(key(2));
		assert.deepStrictEqual([cards, read, reads], [[
			['Agent 1', 'Login redirect loop', worktree], ['Agent 2', undefined, undefined], ['Agent 3', undefined, undefined]
		], { runId: key(2), place: { icon: 'folder', name: 'elsewhere', context: '/tmp' } }, 1]);
	});

	test('PICK-11: Auto shows agents in workspace folders and their worktrees plus workspace Pins', async () => {
		const model = make();
		agents.add(run(1));
		agents.add(run(2, { cwd: '/shop/src/api' }));
		agents.add(run(3, { cwd: LOGIN.path }));
		// Started by this workspace's person, then its agents: shown only where they work in the workspace
		agents.add(run(4, { cwd: ELSEWHERE.path }));
		agents.add(run(5, { cwd: ELSEWHERE.path, creator: key(4), origin: 'agent' }));
		agents.add(run(6, { cwd: MAIN.path, creator: key(5), origin: 'agent' }));
		agents.add(run(7, { cwd: ELSEWHERE.path, pin: 'pin-7' }));
		agents.add(run(8, { cwd: ELSEWHERE.path }));
		agents.add(run(9, { cwd: MAIN.path, framework: { reference: { machine_id: 'devbox', agent_id: 'a9' }, state: 'idle', local: false } }));
		await tick();
		const shown = names(model.state());
		// No workspace folder matches an explicitly selected Auto filter.
		locations.workspace = [];
		agents.update(key(1), state(1, 'idle'), 'lifecycle');
		await tick();
		assert.deepStrictEqual([shown, names(model.state()), model.count({ kind: 'all' }), model.count({ kind: 'workspace' })], [
			['Agent 7', 'Agent 2', 'Agent 3', 'Agent 1', 'Agent 6'], ['Agent 7'], 9, 1
		]);
	});

	test('PICK-11, AGENT-15, WIN-21: Auto includes remote and outside Pins for crash notifications and stopping on close', () => {
		const model = make();
		const remote = run(1, { framework: { reference: { machine_id: 'devbox', agent_id: 'a1' }, state: 'idle', local: false } });
		for (const facts of [remote, run(2, { cwd: ELSEWHERE.path })]) {
			assert.strictEqual(model.shownInThisWorkspace(facts), false);
			assert.strictEqual(model.shownInThisWorkspace({ ...facts, pin: 'pin' }), true);
		}
	});

	test('PICK-2, PICK-6, PICK-11, PICK-12: checked locations show their agents and stay listed with their opening counts', async () => {
		const model = make();
		agents.add(run(1));
		agents.add(run(2, { cwd: LOGIN.path }));
		agents.add(run(3, { cwd: LOGIN.path }));
		await tick();
		model.setFilter({ kind: 'locations', places: [{ machine: HERE, folder: `${LOGIN.path}/` }] });
		await tick();
		const one = names(model.state());
		model.setFilter({ kind: 'locations', places: [{ machine: HERE, folder: LOGIN.path }, { machine: HERE, folder: '/gone' }] });
		await tick();
		assert.deepStrictEqual([one, model.filterRows().map(row => [row.location.path, row.count])], [
			['Agent 2', 'Agent 3'],
			[[MAIN.path, 1], [LOGIN.path, 2], ['/gone', 0]]
		]);
	});

	test('PICK-12, DATA-7: the filter persists per workspace - auto for Auto, no choice for All; an earlier version\'s one-folder filter is that location checked once the catalog names it; machine, CLI, State and Pin choices are dropped', async () => {
		const model = make();
		model.setFilter({ kind: 'all' });
		const all = storage.values.get('facade.panel.filter');
		model.setFilter({ kind: 'workspace' });
		const workspace = storage.values.get('facade.panel.filter');
		model.dispose();
		storage.values.set('facade.panel.filter', { kind: 'folder', id: SHOP.uri, label: 'shop' });
		const folder = make();
		agents.add(run(1));
		agents.add(run(2, { cwd: LOGIN.path }));
		await tick();
		const fromFolder = [names(folder.state()), folder.currentFilter()];
		folder.dispose();
		storage.values.set('facade.panel.filter', { kind: 'agents', choices: [{ kind: 'location', id: MAIN_ID, label: 'main' }, { kind: 'machine', id: HERE, label: 'here' }] });
		const location = make();
		await tick();
		storage.values.set('facade.panel.filter', { kind: 'agents', choices: [{ kind: 'cli', id: 'claude', label: 'Claude Code' }] });
		assert.deepStrictEqual([all, workspace, fromFolder, names(location.state()), storage.values.get('facade.panel.filter'), new PanelPrefs(storage).filter()], [
			{ kind: 'agents', choices: [] }, { kind: 'auto' },
			[['Agent 1'], { kind: 'locations', places: [{ machine: HERE, folder: MAIN.path }] }],
			['Agent 1'],
			{ kind: 'agents', choices: [{ kind: 'cli', id: 'claude', label: 'Claude Code' }] },
			{ kind: 'workspace' }
		]);
	});

	test('PICK-12: until the person chooses a filter, it is Auto in a window with a folder and All in one without; a chosen Auto is kept in either, and an earlier version\'s dropped choices leave the window\'s default', () => {
		const folderless = (memory: Memory) => new PanelPrefs(memory, undefined, () => true);
		const chosen = new Memory();
		folderless(chosen).setFilter({ kind: 'workspace' });
		const dropped = new Memory();
		dropped.values.set('facade.panel.filter', { kind: 'agents', choices: [{ kind: 'cli', id: 'claude', label: 'Claude Code' }] });
		assert.deepStrictEqual([
			new PanelPrefs(new Memory()).filter(), folderless(new Memory()).filter(),
			chosen.values.get('facade.panel.filter'), folderless(chosen).filter(), new PanelPrefs(chosen).filter(), folderless(dropped).filter()
		], [{ kind: 'workspace' }, { kind: 'all' }, { kind: 'auto' }, { kind: 'workspace' }, { kind: 'workspace' }, { kind: 'all' }]);
	});

	test('PICK-12: a window that gains its first folder with its extensions running on, as a Devin agent workspace does, turns from All to Auto, and back as it loses it, until the person chooses a filter', async () => {
		let folders = 0;
		const model = new Model({ agents, locations, hostMachineId: () => HERE, prefs: new PanelPrefs(storage, undefined, () => folders === 0), words: WORDS,
			ready: Promise.resolve(), place: run => places.get(run), details: run => details(run), focused: () => focused });
		models.push(model);
		const seen = [model.currentFilter()];
		const change = (count: number) => { folders = count; model.foldersChanged(); seen.push(model.currentFilter()); };
		change(1);
		change(0);
		model.setFilter({ kind: 'all' });
		change(1);
		model.setFilter({ kind: 'workspace' });
		change(0);
		await tick();
		assert.deepStrictEqual(seen, [{ kind: 'all' }, { kind: 'workspace' }, { kind: 'all' }, { kind: 'all' }, { kind: 'workspace' }]);
	});

	test('VIEW-24: a turn that ends while its tab is not in front of the person is Done until its tab comes to the front or its next turn starts', async () => {
		const model = make();
		agents.add(run(1));
		agents.add(run(2));
		await tick();
		const done = () => model.state().cards.map(card => card.stateText);
		model.activated(key(2));
		agents.update(key(1), state(1, 'idle'), 'reported');
		agents.update(key(2), state(2, 'idle'), 'reported');
		await tick();
		const ended = done();
		model.activated(key(1));
		await tick();
		const fronted = done();
		focused = false;
		agents.update(key(1), state(1, 'working'), 'reported');
		agents.update(key(2), state(2, 'working'), 'reported');
		await tick();
		agents.update(key(1), state(1, 'idle'), 'reported');
		agents.update(key(2), state(2, 'idle'), 'reported');
		await tick();
		const unfocused = done();
		focused = true;
		model.focusChanged(true);
		await tick();
		const regained = done();
		agents.update(key(2), state(2, 'working'), 'reported');
		await tick();
		assert.deepStrictEqual([ended, fronted, unfocused, regained, done()], [
			['New response', 'Idle'], ['Idle', 'Idle'], ['New response', 'New response'], ['Idle', 'New response'], ['Idle', 'Working']
		]);
	});

	test('VIEW-13: equal names among all of this window\'s cards each show their short ID, those the filter hides counted; a duplicate going removes it; empty names are no duplicates', async () => {
		const model = make();
		agents.add(run(1, { name: 'Ada' }));
		agents.add(run(2, { name: ' Ada ', cwd: ELSEWHERE.path }));
		agents.add(run(3, { name: '' }));
		agents.add(run(4, { name: '' }));
		await tick();
		const repeated = model.state().cards.map(card => [card.name || card.reference, card.nameTag]);
		const asked = [model.repeated(key(1)), model.repeated(key(3))];
		agents.remove(key(2));
		await tick();
		assert.deepStrictEqual([repeated, asked, model.state().cards.map(card => card.nameTag)], [
			[['Ada', 'a1'], ['a3@here', undefined], ['a4@here', undefined]], [true, false], [undefined, undefined, undefined]
		]);
	});

	test('VIEW-13: visible collisions in Pinned and flat lists get full addresses, and details keep them in every group', async () => {
		const add = (n: number, machine: string, agent: string, name: string, pinned = true) => {
			agents.add(run(n, {
				name, alias: agent, address: agent + '@' + machine, id: machine + '/' + agent,
				cwd: '/shop', ...(pinned ? { pin: 'p' + n } : {}),
				framework: { reference: { machine_id: machine, agent_id: agent }, state: 'idle', local: machine === HERE }
			}));
		};
		add(1, HERE, 'a1', 'Stylus');
		add(2, 'work', 'a1', ' Stylus ');
		add(3, 'work', 'a2', 'Stylus');
		add(4, 'other', 'a1', 'Glide');
		add(5, 'extra', 'a1', 'Stylus', false);
		const model = make();
		model.setFilter({ kind: 'all' });
		await tick();
		const tags = () => Object.fromEntries(model.state().cards.map(c => [c.reference, c.nameTag]));
		grouped = false;
		model.refresh();
		await tick();
		assert.strictEqual(tags()['a1@extra'], 'a1@extra');
		grouped = true;
		model.refresh();
		await tick();
		assert.deepStrictEqual(tags(), {
			'a1@here': 'a1@here', 'a1@work': 'a1@work', 'a2@work': 'a2', 'a1@other': undefined, 'a1@extra': 'a1'
		});
		model.setFilter({ kind: 'locations', places: [{ machine: 'work', folder: '/shop' }] });
		await tick();
		assert.deepStrictEqual(tags(), {
			'a1@here': 'a1@here', 'a1@work': 'a1@work', 'a2@work': 'a2', 'a1@other': undefined
		});
		assert.ok(model.state().cards.every(card => card.label.includes(card.reference)));
		model.setFilter({ kind: 'all' });
		agents.update(key(1), { pin: undefined }, 'lifecycle');
		await tick();
		assert.deepStrictEqual(tags(), {
			'a1@here': 'a1', 'a1@work': 'a1', 'a2@work': 'a2', 'a1@other': undefined, 'a1@extra': 'a1'
		});
	});

	test('VIEW-43: selection follows the last active agent terminal, survives a file in front and goes with its card', async () => {
		const model = make();
		agents.add(run(1));
		agents.add(run(2));
		await tick();
		model.activated(key(2));
		model.activated(undefined);
		await tick();
		const kept = model.selectedAgent()?.run;
		agents.remove(key(2));
		await tick();
		assert.deepStrictEqual([kept, model.selectedAgent(), model.state().exited], [key(2), undefined, [key(2)]]);
	});

	test('VIEW-41, VIEW-42, VIEW-44: Pinned stays above filtered projects and each Stop All targets its own group', async () => {
		agents.saved = ['second', 'first'];
		agents.add(run(1, { pin: 'first', cwd: '/alpha' }));
		agents.add(run(2, { pin: 'second', cwd: '/beta' }));
		agents.add(run(3, { cwd: '/alpha' }));
		const model = make();
		model.setFilter({ kind: 'all' });
		await tick();
		const read = () => model.state().cards.map(card => [card.project?.name, card.name]);
		assert.deepStrictEqual(read(), [['Pinned', 'Agent 2'], ['Pinned', 'Agent 1'], ['alpha', 'Agent 3']]);
		const [pin, , alpha] = model.state().cards;
		assert.deepStrictEqual(model.projectMembers(alpha.project!.key), [key(3)]);
		assert.deepStrictEqual(model.projectMembers(pin.project!.key), [key(2), key(1)]);
		assert.strictEqual(model.moveProject(pin.project!.key, 1), false);
		assert.strictEqual(model.moveProject(alpha.project!.key, -1), false);
		assert.ok(model.move(key(1), -1));
		await tick();
		assert.deepStrictEqual(agents.saved, ['first', 'second']);
		model.setFilter({ kind: 'locations', places: [{ machine: HERE, folder: '/alpha' }] });
		await tick();
		assert.deepStrictEqual(read(), [['Pinned', 'Agent 1'], ['Pinned', 'Agent 2'], ['alpha', 'Agent 3']]);
		agents.update(key(1), { pin: undefined }, 'lifecycle');
		assert.deepStrictEqual(model.projectMembers('pinned'), [key(2)]);
		assert.deepStrictEqual(model.projectMembers(alpha.project!.key), [key(3)]);
		await tick();
		assert.deepStrictEqual(read(), [['Pinned', 'Agent 2'], ['alpha', 'Agent 1'], ['alpha', 'Agent 3']]);
		agents.update(key(3), { pin: 'third' }, 'lifecycle');
		assert.deepStrictEqual(model.projectMembers(alpha.project!.key), [key(1)]);
		assert.deepStrictEqual(model.projectMembers('pinned'), [key(2)]);
	});

	test('VIEW-41: short project labels use only necessary parents, always identify remote machines and retain the main path', async () => {
		const add = (n: number, cwd: string, machine = HERE) => agents.add(run(n, { cwd, framework: {
			reference: { machine_id: machine, agent_id: 'a' + n }, state: 'idle', local: machine === HERE
		} }));
		add(1, '/home/me/Desktop/shop');
		add(2, '/work/apps/shop');
		add(3, '/other/apps/shop');
		add(4, '/remote/apps/shop', 'host1');
		add(5, '/remote/unique', 'host2');
		add(6, 'C:\\work\\site', 'host1');
		add(7, 'D:\\work\\site', 'host1');
		add(8, '/remote/unique');
		const model = make(undefined, machine => machine === 'host1' ? 'devbox' : undefined);
		model.setFilter({ kind: 'all' });
		await tick();
		const group = (n: number) => model.state().cards.find(card => card.runId === key(n))!.project!;
		assert.deepStrictEqual([1, 2, 3, 4, 5, 6, 7, 8].map(n => group(n).name), [
			'shop · Desktop', 'shop · work/apps', 'shop · other/apps', 'shop · devbox', 'unique · host2',
			'site · C:\\work · devbox', 'site · D:\\work · devbox', 'unique'
		]);
		const original = group(1).key;
		assert.strictEqual(model.menuLocation({ projectKey: original })?.location.path, '/home/me/Desktop/shop');
		model.setFilter({ kind: 'locations', places: [{ machine: HERE, folder: '/home/me/Desktop/shop' }] });
		await tick();
		assert.strictEqual(group(1).name, 'shop');
		assert.strictEqual(group(1).key, original);
	});

	test('VIEW-41, VIEW-42, VIEW-44: turning grouping off preserves filters and Pins, allows moves across folders and restores folder order', async () => {
		agents.saved = ['keep'];
		agents.add(run(1, { cwd: '/alpha' }));
		agents.add(run(2, { cwd: '/beta' }));
		agents.add(run(3, { cwd: '/other', pin: 'keep' }));
		agents.add(run(4, { cwd: '/alpha' }));
		agents.add(run(5, { cwd: '/other' }));
		const model = make();
		model.setFilter({ kind: 'locations', places: ['/alpha', '/beta'].map(folder => ({ machine: HERE, folder })) });
		await tick();
		const alpha = model.state().cards[1].project!.key;
		assert.ok(model.moveProject(alpha, 1));
		await tick();
		const read = () => model.state().cards.map(c => c.runId);
		assert.deepStrictEqual(read(), [3, 2, 1, 4].map(key));
		grouped = false;
		model.refresh();
		await tick();
		assert.deepStrictEqual(read(), [3, 1, 2, 4].map(key));
		assert.ok(model.state().cards.every(card => !card.project));
		assert.deepStrictEqual(model.state().cards.map(c => [c.menu.moveUp, c.menu.moveDown]),
			[[false, false], [false, true], [true, true], [true, false]]);
		assert.deepStrictEqual([model.projectMembers('pinned'), model.projectMembers(alpha)], [[], []]);
		assert.strictEqual(model.moveProject(alpha, -1), false);
		assert.strictEqual(model.move(key(3), 1), false);
		assert.strictEqual(model.move(key(1), -1), false);
		assert.ok(model.move(key(4), -1));
		await tick();
		assert.deepStrictEqual(read(), [3, 1, 4, 2].map(key));
		grouped = true;
		model.refresh();
		await tick();
		assert.deepStrictEqual(read(), [3, 2, 1, 4].map(key));
		assert.deepStrictEqual(model.state().cards.map(c => c.project?.name), ['Pinned', 'beta', 'alpha', 'alpha']);
	});

	test('VIEW-42, DATA-7: project moves skip hidden groups and persist without moving their cards', async () => {
		agents.add(run(1, { cwd: '/alpha' }));
		agents.add(run(2, { cwd: '/beta' }));
		agents.add(run(3, { cwd: '/gamma' }));
		agents.add(run(4, { cwd: '/alpha' }));
		const model = make();
		model.setFilter({ kind: 'locations', places: ['/alpha', '/gamma'].map(folder => ({ machine: HERE, folder })) });
		await tick();
		const alpha = model.state().cards[0].project!.key;
		assert.strictEqual(model.moveProject(alpha, -1), false);
		assert.strictEqual(model.moveProject('stale', 1), false);
		assert.strictEqual(model.moveProject(alpha, 1), true);
		await tick();
		assert.deepStrictEqual(names(model.state()), ['Agent 3', 'Agent 1', 'Agent 4']);
		model.setFilter({ kind: 'all' });
		await tick();
		const restored = make();
		await tick();
		assert.deepStrictEqual(names(restored.state()), ['Agent 3', 'Agent 2', 'Agent 1', 'Agent 4']);
		assert.strictEqual(restored.moveProject(alpha, -1), true);
		await tick();
		assert.deepStrictEqual(names(restored.state()), ['Agent 3', 'Agent 1', 'Agent 4', 'Agent 2']);
		model.dispose();
		agents.remove(key(1));
		agents.remove(key(4));
		await tick();
		assert.ok(restored.moveProject(restored.state().cards[0].project!.key, 1));
		await tick();
		agents.add(run(5, { cwd: '/zoo' }));
		await tick();
		agents.add(run(6, { cwd: '/apple' }));
		agents.add(run(7, { cwd: '/alpha' }));
		await tick();
		restored.dispose();
		const reopened = make();
		await tick();
		assert.deepStrictEqual(reopened.state().cards.map(card => card.project?.name), ['beta', 'alpha', 'gamma', 'zoo', 'apple']);
		assert.deepStrictEqual(reopened.filterRows().sort((a, b) => a.rank! - b.rank!).map(row => row.location.path),
			['/beta', '/alpha', '/gamma', '/zoo', '/apple']);
	});

	test('VIEW-44, PICK-58, PICK-59: project targets include linked worktrees but never other projects, hidden groups or stale runs', async () => {
		const fix = { ...LOGIN, mainPath: MAIN.path };
		locations.known.splice(1, 1, fix);
		agents.add(run(1));
		agents.add(run(2, { cwd: fix.path }));
		agents.add(run(3, { cwd: ELSEWHERE.path }));
		const model = make();
		await tick();
		const shop = model.state().cards[0].project!.key;
		assert.deepStrictEqual(model.projectMembers(shop), [key(1), key(2)]);
		assert.deepStrictEqual(model.menuLocation({ run_id: key(2) }), { kind: 'agent', location: fix });
		assert.strictEqual(model.menuLocation({ projectKey: 'pinned' }), undefined);
		assert.strictEqual(model.menuLocation({}), undefined);
		agents.remove(key(1));
		assert.deepStrictEqual(model.projectMembers(shop), [key(2)]);
		assert.strictEqual(model.menuLocation({ run_id: key(1) }), undefined);
		assert.deepStrictEqual(model.menuLocation({ projectKey: shop }), { kind: 'project', location: MAIN });
		model.setFilter({ kind: 'locations', places: [{ machine: HERE, folder: ELSEWHERE.path }] });
		assert.deepStrictEqual(model.projectMembers(shop), []);
		assert.strictEqual(model.menuLocation({ projectKey: shop }), undefined);
	});

	test('PICK-11, PICK-54: a remote worktree joins the filtered group as soon as its folder report arrives', async () => {
		const machine = 'gpu-id';
		const folder = '/home/ada/app';
		const checkout = '/home/ada/app.wt/ui';
		const model = make(undefined, () => 'gpu');
		model.setFilter({ kind: 'locations', places: [{ machine, folder }] });
		agents.add(run(1, { cwd: checkout, framework: {
			reference: { machine_id: machine, agent_id: 'a1' }, state: 'idle', local: false
		} }));
		await tick();
		assert.deepStrictEqual(names(model.state()), []);
		locations.known.push({ machine, kind: 'worktree', path: checkout, mainPath: folder, repository: 'app', label: 'ui' });
		locations.changed.fire();
		await tick();
		const [card] = model.state().cards;
		assert.deepStrictEqual([card.name, card.project?.name], ['Agent 1', 'app · gpu']);
		assert.strictEqual(model.menuLocation({ projectKey: card.project?.key })?.location.path, folder);
	});

	test('PICK-11: a worktree and its main folder share a project, selection and ordering', async () => {
		const fix: MachineLocation = { ...LOGIN, path: '/shop.worktrees/fix', label: 'fix', mainPath: MAIN.path };
		locations.known.push(fix);
		agents.add(run(1, { cwd: fix.path }));
		const model = make();
		await tick();
		const listed = model.state().cards.map(card => card.project?.name);
		agents.add(run(2));
		model.setFilter({ kind: 'locations', places: [{ machine: HERE, folder: MAIN.path }] });
		await tick();
		assert.deepStrictEqual([listed, names(model.state())], [['shop'], ['Agent 1', 'Agent 2']]);
		model.setFilter({ kind: 'locations', places: [{ machine: HERE, folder: fix.path }] });
		await tick();
		assert.deepStrictEqual(names(model.state()), ['Agent 1', 'Agent 2']);
		agents.add(run(3, { cwd: ELSEWHERE.path }));
		model.setFilter({ kind: 'all' });
		await tick();
		assert.strictEqual(model.move(key(1), -1), false);
		assert.strictEqual(model.move(key(2), -1), true);
		await tick();
		assert.deepStrictEqual(names(model.state()), ['Agent 3', 'Agent 2', 'Agent 1']);
	});

	test('VIEW-43: a reload keeps the selected card by its agent reference, telling apart the same agent number on two machines', async () => {
		const on = (machine: string, n: number, id: string): RunFacts => ({ ...run(n), id, pin: `pin-${machine}`, framework: { reference: { machine_id: machine, agent_id: `a${n}` }, state: 'idle', local: machine === HERE } });
		agents.add(on(HERE, 1, 'first-here'));
		agents.add(on('gpu', 1, 'first-gpu'));
		let model = make();
		await tick();
		model.setFilter({ kind: 'all' });
		model.select('first-here');
		await tick();
		assert.strictEqual(storage.values.get('facade.panel.selection'), `${HERE}/a1`);
		model.dispose();
		// The reloaded window's runs have new IDs: the same agents, listed in the other order
		agents = new Agents();
		agents.add(on('gpu', 1, 'second-gpu'));
		agents.add(on(HERE, 1, 'second-here'));
		model = make();
		await tick();
		assert.deepStrictEqual(model.state().cards.map(card => [card.runId, card.selected]), [['second-gpu', false], ['second-here', true]]);
		assert.strictEqual(model.selectedAgent()?.run, 'second-here');
	});

	test('U05, VIEW-41, VIEW-42: Pins come first in their kept order; a new Pin goes last among the Pins, an Unpin first below them; Move Up/Down stays within its area; the order survives a new model', async () => {
		agents.saved = ['pin-a'];
		agents.add(run(1, { pin: 'pin-a' }));
		agents.add(run(2));
		agents.add(run(3, { pinnable: false }));
		let model = make();
		await tick();
		const restored = names(model.state());
		const flags = model.state().cards.map(card => [card.name, !!card.pinned, !!card.pinnable, card.menu]);
		agents.saved = ['pin-a', 'pin-b'];
		agents.update(key(2), { pin: 'pin-b' }, 'lifecycle');
		await tick();
		const pinned = [names(model.state()), model.state().cards[1].pinned, model.state().cards[1].label.includes('Pinned')];
		const moves = [model.move(key(2), -1), model.move(key(2), -1), model.move(key(1), 1), model.move(key(3), -1)];
		await tick();
		const moved = names(model.state());
		agents.saved = ['pin-b'];
		agents.update(key(1), { pin: undefined }, 'lifecycle');
		await tick();
		const unpinned = names(model.state());
		model.activated(key(2));
		await tick();
		const front = model.selectedAgent();
		model.dispose();
		model = make();
		await tick();
		assert.deepStrictEqual([restored, flags, pinned, moves, moved, unpinned, front, names(model.state()), agents.saved], [
			['Agent 1', 'Agent 2', 'Agent 3'],
			[['Agent 1', true, false, { moveUp: false, moveDown: false }], ['Agent 2', false, true, { moveUp: false, moveDown: true }], ['Agent 3', false, false, { moveUp: true, moveDown: false }]],
			[['Agent 1', 'Agent 2', 'Agent 3'], true, true],
			[true, false, false, false],
			['Agent 2', 'Agent 1', 'Agent 3'],
			['Agent 2', 'Agent 1', 'Agent 3'],
			{ run: key(2), pinned: true, pinnable: true },
			['Agent 2', 'Agent 1', 'Agent 3'],
			['pin-b']
		]);
	});

	test('VIEW-42: Pinned moves use the same order across filters and match the palette', async () => {
		agents.saved = ['pin-a', 'pin-b', 'pin-c'];
		agents.add(run(1, { pin: 'pin-c' }));
		agents.add(run(2, { pin: 'pin-a', cwd: ELSEWHERE.path }));
		agents.add(run(3, { pin: 'pin-b' }));
		const model = make();
		model.setFilter({ kind: 'locations', places: [{ machine: HERE, folder: MAIN.path }] });
		model.select(key(1));
		await tick();
		const saved = [names(model.state()), model.selectedAgent()];
		assert.ok(model.move(key(1), -1));
		model.setFilter({ kind: 'all' });
		await tick();
		assert.deepStrictEqual([saved, names(model.state())], [
			[['Agent 2', 'Agent 3', 'Agent 1'], { run: key(1), pinned: true, pinnable: true, canMoveUp: true }],
			['Agent 2', 'Agent 1', 'Agent 3']
		]);
	});

	test('J14: 100 cards are drawn in their order and counted', async () => {
		const model = make();
		for (let n = 1; n <= 100; n++) {
			agents.add(run(n));
		}
		await tick();
		assert.deepStrictEqual([model.state().cards.length, model.state().cardCount, model.state().cards[99].name], [100, 100, 'Agent 100']);
	});

	test('VIEW-16, VIEW-57: 100 cards are drawn from one reading of the settings file, and a report that leaves its card as drawn reads it not at all', async () => {
		let readings = 0;
		const model = new Model({ agents, locations, hostMachineId: () => HERE, prefs: new PanelPrefs(storage), words: WORDS, ready: Promise.resolve(),
			place: run => places.get(run), details: run => details(run), focused: () => focused,
			icons: () => { readings++; return cli => cli === 'claude' ? 'facade-blue' : cli; } });
		models.push(model);
		for (let n = 1; n <= 100; n++) {
			agents.add(run(n));
		}
		await tick();
		readings = 0;
		agents.update(key(7), { title: 'OC | Step 2' }, 'reported');
		await tick();
		const quiet = readings;
		agents.update(key(7), state(7, 'idle'), 'reported');
		await tick();
		assert.deepStrictEqual([quiet, readings, new Set(model.state().cards.map(card => card.avatar?.file)).size, model.state().cards[6].dot], [0, 1, 1, 'none']);
	});

	test('VIEW-57: of 100 cards, a report that leaves its card as drawn makes that card alone again and sends nothing; one that changes it sends the whole state', async () => {
		const model = make();
		for (let n = 1; n <= 100; n++) {
			agents.add(run(n));
		}
		await tick();
		// Each card made asks where its agent works: what that asks counts the cards made
		let made = 0;
		places = new class extends Map<string, DetailPlace> { override get(run: string) { made++; return super.get(run); } }();
		const sent = states.length;
		agents.update(key(50), { title: 'OC | Step 2' }, 'reported');
		agents.update(key(51), { sessionName: 'Fix login' }, 'reported');
		await tick();
		const quiet = [made, states.length - sent];
		agents.update(key(50), state(50, 'idle'), 'reported');
		await tick();
		assert.deepStrictEqual([quiet, states.length - sent, model.state().cards.length, model.state().cards[49].dot], [[2, 0], 1, 100, 'none']);
	});
});
