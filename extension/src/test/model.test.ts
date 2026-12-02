/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import type { Catalog, Location, MachineLocation, Pin, RunChange, RunFacts, WorkspaceFolderInfo } from '../core/ports';
import type * as CardViewModule from '../ui/cardView';
import type * as ModelModule from '../ui/model';
import type { PanelModel, Timers } from '../ui/model';
import { PanelPrefs, Storage } from '../ui/order';
import type { DetailFacts, PanelState } from '../webview/protocol';
import { TestEmitter, withModules } from './withModules';

const l10n = { t: (text: string, ...args: unknown[]) => text.replace(/\{(\d+)\}/g, (_, n: string) => String(args[Number(n)])) };
const load = withModules({ vscode: { l10n } });
const { PanelModel: Model, REPORT_COALESCE_MS } = load<typeof ModelModule>(require.resolve('../ui/model'));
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

/** A clock and timers the test moves on. */
class Clock implements Timers {
	at = 1_000;
	private next = 1;
	private readonly due = new Map<number, { readonly at: number; readonly run: () => void }>();
	now(): number { return this.at; }
	setTimeout(run: () => void, ms: number): unknown { const handle = this.next++; this.due.set(handle, { at: this.at + ms, run }); return handle; }
	clearTimeout(handle: unknown): void { this.due.delete(handle as number); }
	advance(ms: number): void {
		this.at += ms;
		for (const [handle, timer] of [...this.due].sort((a, b) => a[1].at - b[1].at)) {
			if (timer.at <= this.at) {
				this.due.delete(handle);
				timer.run();
			}
		}
	}
}

const tick = () => new Promise(resolve => setImmediate(resolve));

suite('The panel model: one coherent state (PANEL-1, 2, 3.1)', () => {
	let agents: Agents;
	let locations: Locations;
	let storage: Memory;
	let clock: Clock;
	let models: PanelModel[];
	let states: PanelState[];
	let focused: boolean;
	let details: (run: string) => Promise<DetailFacts | undefined>;

	const make = (ready: Promise<unknown> = Promise.resolve()) => {
		const model = new Model({ agents, locations, hostMachineId: () => HERE, prefs: new PanelPrefs(storage), words: WORDS, ready, timers: clock,
			details: run => details(run), focused: () => focused });
		model.onDidChange(state => states.push(state));
		models.push(model);
		return model;
	};
	const names = (state: PanelState) => state.cards.map(card => card.name);

	setup(() => {
		agents = new Agents();
		locations = new Locations();
		storage = new Memory();
		clock = new Clock();
		models = [];
		states = [];
		focused = true;
		details = async run => ({ runId: run, title: 'Fix login', place: { icon: 'repo', name: 'main', context: '~' } });
	});

	teardown(() => models.forEach(model => model.dispose()));

	test('PANEL-1.1, 1.2: until the agents watch loads it is loading and says no empty state; then why it is empty - none running anywhere, or how many the filter hides', async () => {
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

	test('PANEL-3.1: what was reported reaches the page at most once per 300 ms, a lifecycle change at once; a report of a hidden card, or of its title alone, sends nothing', async () => {
		const model = make();
		agents.add(run(1));
		agents.add(run(2, { cwd: ELSEWHERE.path }));
		await tick();
		const sent = () => states.length;
		const first = sent();
		clock.advance(REPORT_COALESCE_MS + 100);
		agents.update(key(1), { said: 'One', saidSource: { kind: 'person' } }, 'reported');
		await tick();
		const leading = sent() - first;
		clock.advance(50);
		agents.update(key(1), { said: 'Two' }, 'reported');
		clock.advance(50);
		agents.update(key(1), { said: 'Three' }, 'reported');
		await tick();
		const held = sent() - first;
		clock.advance(REPORT_COALESCE_MS - 100);
		await tick();
		const trailing = [sent() - first, model.state().cards[0].line];
		clock.advance(REPORT_COALESCE_MS);
		agents.update(key(2), { said: 'Hidden' }, 'reported');
		agents.update(key(1), { title: 'Fix login' }, 'reported');
		clock.advance(REPORT_COALESCE_MS);
		await tick();
		const quiet = [sent() - first, model.state().cards[0].session];
		agents.update(key(1), state(1, 'error'), 'lifecycle');
		await tick();
		assert.deepStrictEqual([leading, held, trailing, quiet, sent() - first, model.state().cards[0].dot, model.state().cards[0].session],
			[1, 1, [2, '🧑‍💻 Three'], [2, undefined], 3, 'error', 'Fix login']);
	});

	test('PANEL-1.5: the details read the title and where it works as they open; the title they read is the description\'s from the card\'s next draw, until the record\'s changes', async () => {
		const model = make();
		agents.add(run(1, { title: 'Old' }));
		await tick();
		const answer = await model.details(key(1));
		agents.update(key(1), state(1, 'idle'), 'lifecycle');
		await tick();
		const drawn = model.state().cards[0].session;
		agents.update(key(1), { title: 'Newer' }, 'reported');
		agents.update(key(1), state(1, 'working'), 'lifecycle');
		await tick();
		details = async () => ({ runId: key(1), title: '-' });
		await model.details(key(1));
		agents.update(key(1), state(1, 'idle'), 'lifecycle');
		await tick();
		assert.deepStrictEqual([answer, drawn, model.state().cards[0].session], [
			{ runId: key(1), title: 'Fix login', place: { icon: 'repo', name: 'main', context: '~' } }, 'Fix login', undefined
		]);
	});

	test('PANEL-2.3: Auto shows ① an agent in a workspace location or a folder inside one, worktrees included, ② one this workspace\'s roster lists or its descendants, ③ a Pin; not one only opened elsewhere', async () => {
		const model = make();
		agents.add(run(1));
		agents.add(run(2, { cwd: '/shop/src/api' }));
		agents.add(run(3, { cwd: LOGIN.path }));
		agents.add(run(4, { cwd: ELSEWHERE.path, member: true }));
		agents.add(run(5, { cwd: ELSEWHERE.path, creator: key(4), origin: 'agent' }));
		agents.add(run(6, { cwd: ELSEWHERE.path, creator: key(5), origin: 'agent' }));
		agents.add(run(7, { cwd: ELSEWHERE.path, pin: 'pin-7' }));
		agents.add(run(8, { cwd: ELSEWHERE.path }));
		agents.add(run(9, { cwd: MAIN.path, framework: { reference: { machine_id: 'devbox', agent_id: 'a9' }, state: 'idle', local: false } }));
		await tick();
		const shown = names(model.state());
		// Pins first (PANEL-2.1). A window without a folder keeps ② and ③
		locations.workspace = [];
		agents.update(key(1), state(1, 'idle'), 'lifecycle');
		await tick();
		assert.deepStrictEqual([shown, names(model.state()), model.count({ kind: 'all' }), model.count({ kind: 'workspace' })], [
			['Agent 7', 'Agent 1', 'Agent 2', 'Agent 3', 'Agent 4', 'Agent 5', 'Agent 6'], ['Agent 7', 'Agent 4', 'Agent 5', 'Agent 6'], 9, 4
		]);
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

	test('PANEL-2.3, ARCHITECTURE-3.1: the filter persists per workspace - nothing for Auto, no choice for All; an earlier version\'s one-folder filter is that location checked once the catalog names it; machine, CLI, State and Pin choices are dropped', async () => {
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
			{ kind: 'agents', choices: [] }, undefined,
			[['Agent 1'], { kind: 'locations', places: [{ machine: HERE, folder: MAIN.path }] }],
			['Agent 1'],
			{ kind: 'agents', choices: [{ kind: 'cli', id: 'claude', label: 'Claude Code' }] },
			{ kind: 'workspace' }
		]);
	});

	test('PANEL-1.4: a turn that ends while its tab is not in front of the person is Done until its tab comes to the front or its next turn starts', async () => {
		const model = make();
		agents.add(run(1));
		agents.add(run(2));
		await tick();
		const done = () => model.state().cards.map(card => card.stateText);
		model.activated(key(2));
		agents.update(key(1), state(1, 'idle'), 'reported');
		agents.update(key(2), state(2, 'idle'), 'reported');
		clock.advance(REPORT_COALESCE_MS);
		await tick();
		const ended = done();
		model.activated(key(1));
		await tick();
		const fronted = done();
		focused = false;
		agents.update(key(1), state(1, 'working'), 'reported');
		agents.update(key(2), state(2, 'working'), 'reported');
		clock.advance(REPORT_COALESCE_MS);
		await tick();
		agents.update(key(1), state(1, 'idle'), 'reported');
		agents.update(key(2), state(2, 'idle'), 'reported');
		clock.advance(REPORT_COALESCE_MS);
		await tick();
		const unfocused = done();
		focused = true;
		model.focusChanged(true);
		await tick();
		const regained = done();
		agents.update(key(2), state(2, 'working'), 'reported');
		clock.advance(REPORT_COALESCE_MS);
		await tick();
		assert.deepStrictEqual([ended, fronted, unfocused, regained, done()], [
			['Done', 'Idle'], ['Idle', 'Idle'], ['Done', 'Done'], ['Idle', 'Done'], ['Idle', 'Working']
		]);
	});

	test('PANEL-1.3: equal names among all of this window\'s cards each show their full reference, those the filter hides counted; a duplicate going removes it; empty names are no duplicates', async () => {
		const model = make();
		agents.add(run(1, { name: 'Ada' }));
		agents.add(run(2, { name: ' Ada ', cwd: ELSEWHERE.path }));
		agents.add(run(3, { name: '' }));
		agents.add(run(4, { name: '' }));
		await tick();
		const repeated = model.state().cards.map(card => [card.name || card.reference, card.repeated === true]);
		const asked = [model.repeated(key(1)), model.repeated(key(3))];
		agents.remove(key(2));
		await tick();
		assert.deepStrictEqual([repeated, asked, model.state().cards.map(card => card.repeated === true)], [
			[['Ada', true], ['a3@here', false], ['a4@here', false]], [true, false], [false, false, false]
		]);
	});

	test('PANEL-2.1: selection follows the last active agent terminal, survives a file in front and goes with its card', async () => {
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

	test('PANEL-2.3: a worktree listed in Filter Agents brings its repository\'s row, which counts the main folder\'s agents alone; checking it shows those agents, not its worktrees\'', async () => {
		const fix: MachineLocation = { ...LOGIN, path: '/shop.worktrees/fix', label: 'fix', mainPath: MAIN.path };
		locations.known.push(fix);
		agents.add(run(1, { cwd: fix.path }));
		const model = make();
		await tick();
		const listed = model.filterRows().map(row => [row.location.path, row.location.kind, row.count]);
		agents.add(run(2));
		model.setFilter({ kind: 'locations', places: [{ machine: HERE, folder: MAIN.path }] });
		await tick();
		assert.deepStrictEqual([listed, names(model.state()), model.filterRows().map(row => [row.location.path, row.count])], [
			[[fix.path, 'worktree', 1], [MAIN.path, 'main', 0]],
			['Agent 2'],
			[[fix.path, 1], [MAIN.path, 1]]
		]);
	});

	test('PANEL-2.1: a reload keeps the selected card by its agent reference, telling apart the same agent number on two machines', async () => {
		const on = (machine: string, n: number, id: string): RunFacts => ({ ...run(n), id, member: true, framework: { reference: { machine_id: machine, agent_id: `a${n}` }, state: 'idle', local: machine === HERE } });
		agents.add(on(HERE, 1, 'first-here'));
		agents.add(on('gpu', 1, 'first-gpu'));
		let model = make();
		await tick();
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

	test('U05, PANEL-2.1: Pins come first in their kept order; a new Pin goes last among the Pins, an Unpin first below them; Move Up/Down stays within its area; the order survives a new model', async () => {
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

	test('PANEL-2.1: with a filter, Move Up/Down passes the next shown card, a hidden Pin keeping its slot; the selected card\'s moves are the palette\'s', async () => {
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
			[['Agent 3', 'Agent 1'], { run: key(1), pinned: true, pinnable: true, canMoveUp: true }],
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
});
