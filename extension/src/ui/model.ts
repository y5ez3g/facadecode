/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as path from 'path';
import { isEqualPath, isInsideFolder } from '../base/files';
import type { AgentState } from '../base/frameworkProtocol';
import { leadingRepository, repeatedNames } from '../core/names';
import type { Agents, Disposable, Event, LocationCatalog, MachineLocation, RunChange, RunFacts, RunId } from '../core/ports';
import type { DetailFacts, PanelState } from '../webview/protocol';
import { cardOf, CardWords } from './cardView';
import { arranged, atEnd, atStart, FilterPlace, moved, PanelFilterSetting, PanelPrefs, withNew } from './order';

/** Reported text and activity reach the page at most this often; lifecycle changes and errors go at once (PANEL-3.1, UX-5.2). */
export const REPORT_COALESCE_MS = 300;

/** A monotonic clock and timers: real ones, or a test's. */
export interface Timers {
	now(): number;
	setTimeout(run: () => void, ms: number): unknown;
	clearTimeout(handle: unknown): void;
}

const REAL_TIMERS: Timers = {
	now: () => performance.now(),
	setTimeout: (run, ms) => setTimeout(run, ms),
	clearTimeout: handle => clearTimeout(handle as ReturnType<typeof setTimeout>)
};

export interface PanelModelDeps {
	readonly agents: Pick<Agents, 'list' | 'get' | 'onDidChange'> & Partial<Pick<Agents, 'pins' | 'reorderPins'>>;
	readonly locations: Pick<LocationCatalog, 'workspaceLocations' | 'placeOf' | 'resolve' | 'snapshot' | 'onDidChange'>;
	readonly hostMachineId: () => string;
	readonly prefs: PanelPrefs;
	readonly words: CardWords;
	/** Settles once the `agents` watch has loaded: until then the panel is loading (PANEL-1.1). */
	readonly ready: Promise<unknown>;
	/** A card's details as they open: its title and where it works, read again (PANEL-1.5, 4.1). */
	readonly details: (run: RunId) => Promise<DetailFacts | undefined>;
	/** Whether the editor's window has the focus: Done's editor layer asks (PANEL-1.4). */
	readonly focused?: () => boolean;
	/** The icon each CLI shows, by its API ID, from one reading of the settings file (CONFIGURATION-2.4); none: each name's own. */
	readonly icons?: () => (cli: string) => string;
	readonly timers?: Timers;
}

/** The selected agent, as the palette's context keys say it (UX-3.1, 3.2). */
export interface SelectedAgent {
	readonly run: RunId;
	readonly pinned?: boolean;
	readonly pinnable?: boolean;
	readonly canMoveUp?: boolean;
	readonly canMoveDown?: boolean;
}

/** A location of Filter Agents (PANEL-2.3): where agents run now, or one the filter checks, and how many agents run there. */
export interface FilterRow {
	readonly location: MachineLocation;
	readonly count: number;
}

/**
 * The panel's one state (PANEL-3.1): the `agents` watch's running agents in the two queues' order (PANEL-2.1), the filter (PANEL-2.3),
 * the selection, and every card already decided (PANEL-1.3-1.5). Whatever changes in one moment goes out as one state at the end of the
 * microtask; a CLI's reported text and activity at most once per {@link REPORT_COALESCE_MS}. A change to a card the filter hides, or to
 * a field no card shows, sends nothing.
 */
export class PanelModel implements Disposable {
	private readonly timers: Timers;
	private readonly subscriptions: Disposable[] = [];
	private readonly listeners = new Set<(state: PanelState) => void>();
	private order: string[];
	private readonly layoutKeys = new Map<RunId, string>();
	private readonly pinByRun = new Map<RunId, string | undefined>();
	private filter: PanelFilterSetting;
	private selectedRun: RunId | undefined;
	private pendingSelection: string | undefined;
	private loading = true;
	/** Runs removed by a normal exit since the last state: their cards may fade out (UX-2.2). */
	private readonly exited = new Set<RunId>();
	/** Facade Framework's last state of each run, for Done's editor layer (PANEL-1.4). */
	private readonly states = new Map<RunId, AgentState>();
	/** Runs Done's editor layer says are done: a turn ended while its tab was not in front (PANEL-1.4). */
	private readonly done = new Set<RunId>();
	/** The agent whose terminal tab is active, where one is. */
	private active: RunId | undefined;
	/** The title the details last read for a run, which its card's description says from its next draw (PANEL-1.5). */
	private readonly inspected = new Map<RunId, string>();
	private readonly titles = new Map<RunId, string | undefined>();
	private current: PanelState;
	private selection: SelectedAgent | undefined;
	/** The cards the last state showed: a reported change to any other draws nothing (PANEL-3.1). */
	private shown = new Set<RunId>();
	/** What the last state was made of, its revision and the description's titles aside: an equal one is not sent again. */
	private said = '';
	private queued = false;
	private reportTimer: unknown;
	private lastSent = Number.NEGATIVE_INFINITY;
	private disposed = false;

	readonly onDidChange: Event<PanelState> = listener => {
		this.listeners.add(listener);
		return { dispose: () => this.listeners.delete(listener) };
	};

	constructor(private readonly deps: PanelModelDeps) {
		this.timers = deps.timers ?? REAL_TIMERS;
		this.order = deps.prefs.order();
		this.filter = deps.prefs.filter();
		this.pendingSelection = deps.prefs.selection();
		for (const run of [...deps.agents.list()].sort((a, b) => a.createdAt - b.createdAt)) {
			const key = deps.prefs.keyOf(run);
			this.layoutKeys.set(run.id, key);
			this.order = withNew(this.order, key);
			this.pinByRun.set(run.id, run.pin);
			this.remember(run);
		}
		const { state, selection } = this.compute(1);
		this.current = state;
		this.selection = selection;
		this.said = this.fingerprint(state, selection);
		this.subscriptions.push(
			deps.agents.onDidChange(change => this.changed(change)),
			deps.locations.onDidChange(() => this.schedule())
		);
		const settled = () => {
			if (this.disposed) { return; }
			this.loading = false;
			// Runs that ended while the window was closed leave the stack; those found again keep their places.
			const present = new Set(this.deps.agents.list().map(run => this.deps.prefs.keyOf(run)));
			this.setOrder(this.order.filter(run => present.has(run)));
			this.schedule();
		};
		void deps.ready.then(settled, settled);
	}

	dispose(): void {
		this.disposed = true;
		this.timers.clearTimeout(this.reportTimer);
		this.subscriptions.forEach(each => each.dispose());
		this.listeners.clear();
	}

	/** The state sent last. */
	state(): PanelState {
		return this.current;
	}

	/** The cards drawn again: the settings file changed, and with it the icons they show (CONFIGURATION-2.4). */
	refresh(): void {
		this.schedule();
	}

	/** The selected agent, as of the state sent last: what a palette command without a target is about (UX-3.1). */
	selectedAgent(): SelectedAgent | undefined {
		return this.selection;
	}

	/** Selects a card: a click, Go to Agent, a person's own launch (PANEL-2.1). */
	select(run: RunId): RunFacts | undefined {
		const facts = this.deps.agents.get(run);
		if (facts) {
			this.choose(run);
			this.schedule();
		}
		return facts;
	}

	/**
	 * The editor's active terminal changed: selection follows an owned agent's terminal and survives a file or an unrelated terminal in
	 * front (PANEL-2.1), `undefined` being such a one; an agent's tab in front of the person is no longer Done (PANEL-1.4).
	 */
	activated(run: RunId | undefined): void {
		this.active = run;
		if (run !== undefined) {
			this.choose(run);
			if (this.focused()) { this.done.delete(run); }
		}
		this.schedule();
	}

	/** The window gained or lost the focus: the agent whose tab is in front of the person is no longer Done (PANEL-1.4). */
	focusChanged(focused: boolean): void {
		if (focused && this.active !== undefined && this.done.delete(this.active)) {
			this.schedule();
		}
	}

	/** Whether `run`'s name repeats among this window's cards, those the filter hides too (PANEL-1.3). */
	repeated(run: RunId): boolean {
		const name = this.deps.agents.get(run)?.name.trim();
		return !!name && repeatedNames(this.deps.agents.list()).has(name);
	}

	/**
	 * PANEL-2.3's Auto: ① it works in a workspace folder's location or a folder inside one, worktrees included; ② this
	 * workspace's roster lists it, or it descends from one the roster lists; ③ it is pinned in this workspace.
	 */
	shownInThisWorkspace(facts: RunFacts): boolean {
		const machine = facts.framework?.reference.machine_id;
		const local = machine === this.deps.hostMachineId();
		if (this.deps.locations.workspaceLocations().some(location => location.machine === machine
			&& (local ? isEqualPath(facts.cwd, location.path) || isInsideFolder(facts.cwd, location.path) : facts.cwd === location.path))) {
			return true;
		}
		if (facts.pin !== undefined) {
			return true;
		}
		const seen = new Set<RunId>();
		for (let at: RunFacts | undefined = facts; at && !seen.has(at.id); at = at.creator === undefined ? undefined : this.deps.agents.get(at.creator)) {
			if (at.member) { return true; }
			seen.add(at.id);
		}
		return false;
	}

	/** The filter (PANEL-2.3). */
	currentFilter(): PanelFilterSetting {
		return this.filter;
	}

	/** Sets the filter, kept in workspace storage (PANEL-2.3). */
	setFilter(filter: PanelFilterSetting): void {
		this.filter = filter;
		this.deps.prefs.setFilter(filter);
		this.schedule();
	}

	/** How many running agents `filter` shows (PANEL-2.3), from the records already held. */
	count(filter: PanelFilterSetting): number {
		const matches = this.matching(filter);
		return this.deps.agents.list().filter(matches).length;
	}

	/**
	 * The locations Filter Agents lists (PANEL-2.3): each where an agent runs now, with how many run there, and each the filter checks.
	 */
	filterRows(): FilterRow[] {
		const rows = new Map<string, { location: MachineLocation; count: number }>();
		for (const facts of this.deps.agents.list()) {
			const location = this.placeOfRun(facts);
			if (!location) { continue; }
			const key = this.placeKey(location.machine, location.path);
			const row = rows.get(key);
			if (row) { row.count++; } else { rows.set(key, { location, count: 1 }); }
		}
		const filter = this.resolved();
		for (const place of filter.kind === 'locations' ? filter.places : []) {
			const key = this.placeKey(place.machine, place.folder);
			if (!rows.has(key)) {
				rows.set(key, { location: this.deps.locations.placeOf(place.machine, place.folder), count: 0 });
			}
		}
		// Each worktree listed brings its repository's row, which counts the agents of the main folder alone (PANEL-2.3)
		for (const { location } of [...rows.values()]) {
			const main = leadingRepository(location, (machine, folder) => this.deps.locations.placeOf(machine, folder));
			const key = main && this.placeKey(main.machine, main.path);
			if (main && key && !rows.has(key)) {
				rows.set(key, { location: main, count: 0 });
			}
		}
		return [...rows.values()];
	}

	/** Moves a shown card one place up or down within its area, hidden cards keeping theirs (PANEL-2.1). Answers whether it moved. */
	move(run: RunId, by: -1 | 1): boolean {
		const runs = this.deps.agents.list();
		const byId = new Map(runs.map(each => [each.id, each]));
		const matches = this.matching(this.filter);
		const next = moved(this.arrangedIds(runs), run, by, id => matches(byId.get(id)) && !!byId.get(id)?.pin === !!byId.get(run)?.pin);
		if (!next) {
			return false;
		}
		this.deps.agents.reorderPins?.(next.flatMap(id => byId.get(id)?.pin ? [byId.get(id)!.pin!] : []));
		this.setOrder(next.map(id => this.layoutKeys.get(id) ?? id));
		this.schedule();
		return true;
	}

	/**
	 * A card's details as they open (PANEL-1.5): its title and where it works, read again; the title is what its description says from
	 * the card's next draw.
	 */
	async details(run: RunId): Promise<DetailFacts | undefined> {
		const facts = await this.deps.details(run);
		if (facts && this.deps.agents.get(run)) {
			this.inspected.set(run, facts.title === '-' ? '' : facts.title);
		}
		return facts;
	}

	private focused(): boolean {
		return this.deps.focused?.() ?? true;
	}

	private choose(run: RunId | undefined): void {
		if (run === this.selectedRun) { return; }
		this.pendingSelection = undefined;
		this.selectedRun = run;
		this.deps.prefs.setSelection(run === undefined ? undefined : this.layoutKeys.get(run) ?? run);
	}

	/**
	 * What the model keeps of a run's change: Done's editor layer - a turn that ends while its tab is not in front of the person is Done
	 * until its next turn starts (PANEL-1.4) - and the record's title, which drops the details' older answer.
	 */
	private remember(facts: RunFacts): void {
		const state = facts.framework?.state;
		const before = this.states.get(facts.id);
		if (state === 'working') {
			this.done.delete(facts.id);
		} else if (before === 'working' && state === 'idle' && !(this.active === facts.id && this.focused())) {
			this.done.add(facts.id);
		}
		if (state !== undefined) { this.states.set(facts.id, state); }
		if (this.titles.has(facts.id) && this.titles.get(facts.id) !== facts.title) {
			this.inspected.delete(facts.id);
		}
		this.titles.set(facts.id, facts.title);
	}

	private forget(run: RunId): void {
		this.states.delete(run);
		this.done.delete(run);
		this.inspected.delete(run);
		this.titles.delete(run);
	}

	private changed(change: RunChange): void {
		const facts = this.deps.agents.get(change.run);
		const pin = facts?.pin;
		const previous = this.layoutKeys.get(change.run) ?? change.run;
		const key = facts ? this.deps.prefs.keyOf(facts) : previous;
		if (change.kind === 'removed' || !facts) {
			this.layoutKeys.delete(change.run);
			this.pinByRun.delete(change.run);
			this.forget(change.run);
			if (change.cause === 'exit') {
				this.exited.add(change.run);
			}
			this.setOrder(this.order.filter(run => run !== key));
			if (this.selectedRun === change.run) {
				this.choose(undefined);
			}
			this.schedule();
			return;
		}
		this.remember(facts);
		this.layoutKeys.set(change.run, key);
		if (previous !== key) {
			this.setOrder(this.order.map(id => id === previous ? key : id));
			if (this.selectedRun === change.run) { this.deps.prefs.setSelection(key); }
		}
		if (this.pinByRun.get(change.run) !== pin) {
			// Pinned, it goes last among the Pins; unpinned, first among the other cards, just below the Pins it left (PANEL-2.1)
			this.setOrder(pin ? atEnd(this.order, key) : atStart(this.order, key));
		}
		this.pinByRun.set(change.run, pin);
		if (change.kind === 'added') {
			this.setOrder(withNew(this.order, key));
		}
		if (change.kind !== 'reported') {
			this.schedule();
		} else if (this.shown.has(change.run)) {
			// A card the filter hides is kept, not drawn (PANEL-3.1)
			this.scheduleReport();
		}
	}

	private setOrder(order: readonly string[]): void {
		if (!same(order, this.order)) {
			this.order = [...order];
			this.deps.prefs.setOrder(this.order);
		}
	}

	/** A change that goes at the end of this microtask. */
	private schedule(): void {
		if (this.queued || this.disposed) {
			return;
		}
		this.queued = true;
		queueMicrotask(() => this.send());
	}

	/** A reported change: at once after a quiet {@link REPORT_COALESCE_MS}, else at its end - unless a state goes before then. */
	private scheduleReport(): void {
		if (this.queued || this.reportTimer !== undefined || this.disposed) {
			return;
		}
		const wait = this.lastSent + REPORT_COALESCE_MS - this.timers.now();
		if (wait <= 0) {
			this.schedule();
			return;
		}
		this.reportTimer = this.timers.setTimeout(() => {
			this.reportTimer = undefined;
			this.schedule();
		}, wait);
	}

	private send(): void {
		this.queued = false;
		if (this.disposed) {
			return;
		}
		// What was reported meanwhile goes with this state: no state waits for the coalescer's end
		this.timers.clearTimeout(this.reportTimer);
		this.reportTimer = undefined;
		this.lastSent = this.timers.now();
		const { state, selection } = this.compute(this.current.revision + 1);
		const said = this.fingerprint(state, selection);
		if (said === this.said) {
			return;
		}
		this.said = said;
		this.current = state;
		this.selection = selection;
		for (const listener of [...this.listeners]) {
			listener(state);
		}
	}

	/** What a state says: its revision aside, and the titles cards' descriptions say - a title alone draws nothing (PANEL-3.1). */
	private fingerprint(state: PanelState, selection: SelectedAgent | undefined): string {
		return JSON.stringify([{ ...state, revision: 0, cards: state.cards.map(card => ({ ...card, session: undefined })) }, selection]);
	}

	private compute(revision: number): { readonly state: PanelState; readonly selection?: SelectedAgent } {
		const runs = this.deps.agents.list();
		if (this.pendingSelection !== undefined) {
			const restored = runs.find(run => this.deps.prefs.keyOf(run) === this.pendingSelection);
			if (restored) {
				this.selectedRun = restored.id;
			}
			if (restored || !this.loading) {
				this.pendingSelection = undefined;
			}
		}
		const byId = new Map(runs.map(run => [run.id, run]));
		const ids = this.arrangedIds(runs);
		const matches = this.matching(this.filter);
		const shown = ids.filter(id => matches(byId.get(id)));
		const shownSet = new Set(shown);
		// Counted among all of this window's cards, those the filter hides too (PANEL-1.3)
		const repeated = repeatedNames(runs);
		const icon = this.deps.icons?.();
		const menuOf = (id: string) => {
			const pinned = !!byId.get(id)?.pin;
			const withinArea = (other: string) => shownSet.has(other) && !!byId.get(other)?.pin === pinned;
			return { moveUp: moved(ids, id, -1, withinArea) !== undefined, moveDown: moved(ids, id, 1, withinArea) !== undefined };
		};
		const cards = shown.map(id => {
			const facts = byId.get(id)!;
			const session = this.inspected.get(id) ?? facts.title;
			return cardOf(facts, {
				selected: id === this.selectedRun,
				repeated: repeated.has(facts.name.trim()),
				menu: menuOf(id),
				words: this.deps.words,
				editorDone: this.done.has(id),
				...session !== undefined ? { session } : {},
				...icon ? { icon: icon(facts.cli) } : {}
			});
		});
		this.shown = shownSet;
		const exited = [...this.exited];
		this.exited.clear();
		const empty: PanelState['empty'] = this.loading || cards.length ? undefined : runs.length ? 'noMatch' : 'noAgents';
		const selected = this.selectedRun === undefined ? undefined : byId.get(this.selectedRun);
		const selectedMenu = selected && shownSet.has(selected.id) ? menuOf(selected.id) : undefined;
		return {
			state: {
				revision,
				loading: this.loading,
				cards,
				cardCount: runs.length,
				filter: filterKey(this.resolved()),
				...(empty ? { empty } : {}),
				hidden: runs.length - cards.length,
				...(exited.length ? { exited } : {})
			},
			...(selected ? {
				selection: {
					run: selected.id,
					...(selected.pin ? { pinned: true } : {}),
					...(selected.pinnable ? { pinnable: true } : {}),
					...(selectedMenu?.moveUp ? { canMoveUp: true } : {}),
					...(selectedMenu?.moveDown ? { canMoveDown: true } : {})
				}
			} : {})
		};
	}

	/** The run IDs of `runs` as the panel lists them: Pins first in their kept order, then the stack, any it does not know yet last (PANEL-2.1). */
	private arrangedIds(runs: readonly RunFacts[]): string[] {
		const orderedByAge = [...runs].sort((a, b) => a.createdAt - b.createdAt);
		const byKey = new Map(orderedByAge.map(run => [this.deps.prefs.keyOf(run), run.id]));
		const order = arranged(this.order, [...byKey.keys()]).map(key => byKey.get(key)!);
		const byId = new Map(runs.map(run => [run.id, run]));
		const pins = this.deps.agents.pins?.().map(pin => pin.id) ?? [];
		const pinned = order.filter(id => byId.get(id)?.pin);
		pinned.sort((a, b) => pins.indexOf(byId.get(a)!.pin!) - pins.indexOf(byId.get(b)!.pin!));
		return [...pinned, ...order.filter(id => !byId.get(id)?.pin)];
	}

	/**
	 * The filter with an earlier version's location or folder resolved, as the window's catalog names its folder: kept for good once it
	 * is (PANEL-2.3).
	 */
	private resolved(): PanelFilterSetting {
		const filter = this.filter;
		if (filter.kind !== 'locations' || !filter.legacy?.length) {
			return filter;
		}
		const host = this.deps.hostMachineId();
		const catalog = this.deps.locations.snapshot();
		const places: FilterPlace[] = [...filter.places];
		const legacy = filter.legacy.filter(choice => {
			const folder = choice.kind === 'folder' ? catalog.folders.find(each => each.uri === choice.id)?.path : this.deps.locations.resolve(choice.id)?.path;
			if (folder !== undefined) { places.push({ machine: host, folder }); }
			return folder === undefined;
		});
		if (legacy.length !== filter.legacy.length) {
			this.filter = { kind: 'locations', places, ...legacy.length ? { legacy } : {} };
			this.deps.prefs.setFilter(this.filter);
		}
		return this.filter;
	}

	/** Which running agents `filter` shows (PANEL-2.3). */
	private matching(filter: PanelFilterSetting): (facts: RunFacts | undefined) => boolean {
		if (filter === this.filter) { filter = this.resolved(); }
		switch (filter.kind) {
			case 'all': return facts => facts !== undefined;
			case 'workspace': return facts => facts !== undefined && this.shownInThisWorkspace(facts);
			case 'locations': {
				const checked = new Set(filter.places.map(place => this.placeKey(place.machine, place.folder)));
				return facts => {
					const location = facts && this.placeOfRun(facts);
					return !!location && checked.has(this.placeKey(location.machine, location.path));
				};
			}
		}
	}

	/** The location an agent works in, as `location.list` reports it for its folder on its machine (PANEL-4.3). */
	private placeOfRun(facts: RunFacts): MachineLocation | undefined {
		const machine = facts.framework?.reference.machine_id;
		return machine === undefined || !facts.cwd ? undefined : this.deps.locations.placeOf(machine, facts.cwd);
	}

	/** One key for a folder on a machine: this machine's in its file system's letter case. */
	private placeKey(machine: string, folder: string): string {
		const local = machine === this.deps.hostMachineId();
		const key = local ? path.resolve(folder) : folder;
		return JSON.stringify([machine, local && (process.platform === 'win32' || process.platform === 'darwin') ? key.toLowerCase() : key]);
	}
}

/** One key for each filter, whatever order its locations were checked in. */
function filterKey(filter: PanelFilterSetting): string {
	return filter.kind === 'locations'
		? JSON.stringify([...filter.places.map(place => [place.machine, place.folder]).sort(), ...(filter.legacy ?? []).map(each => [each.kind, each.id]).sort()])
		: filter.kind;
}

function same(a: readonly string[], b: readonly string[]): boolean {
	return a.length === b.length && a.every((each, at) => each === b[at]);
}
