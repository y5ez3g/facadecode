/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as path from 'path';
import { isEqualPath, isInsideFolder } from '../base/files';
import type { AgentState } from '../base/frameworkProtocol';
import { leadingRepository, repeatedNames } from '../core/names';
import type { Agents, Disposable, Event, LocationCatalog, MachineLocation, MenuLocation, RunChange, RunFacts, RunId } from '../core/ports';
import type { Card, DetailFacts, DetailPlace, PanelState } from '../webview/protocol';
import { cardOf, CardWords } from './cardView';
import { arranged, atEnd, atStart, FilterPlace, moved, PanelFilterSetting, PanelPrefs, withNew } from './order';

export interface PanelModelDeps {
	readonly agents: Pick<Agents, 'list' | 'get' | 'onDidChange'> & Partial<Pick<Agents, 'pins' | 'reorderPins'>>;
	readonly locations: Pick<LocationCatalog, 'workspaceLocations' | 'placeOf' | 'resolve' | 'snapshot' | 'onDidChange'>;
	readonly hostMachineId: () => string;
	readonly style?: () => 'session' | 'contact';
	readonly groupByFolder?: () => boolean;
	readonly projectName?: (location: MachineLocation) => string;
	readonly machineName?: (machine: string) => string | undefined;
	readonly prefs: PanelPrefs;
	readonly words: CardWords;
	/** Settles once the `agents` watch has loaded: until then the panel is loading (VIEW-4). */
	readonly ready: Promise<unknown>;
	/** Where a card's agent works, as its details say it, from memory: none where memory has no report for its folder (VIEW-33). */
	readonly place: (run: RunId) => DetailPlace | undefined;
	/** Where a card's agent works, read first for details that found none in memory (VIEW-33). */
	readonly details: (run: RunId) => Promise<DetailFacts | undefined>;
	/** Whether the editor's window has the focus: Done's editor layer asks (VIEW-24). */
	readonly focused?: () => boolean;
	/** The icon each CLI shows, by its API ID, from one reading of the settings file (VIEW-16); none: each name's own. */
	readonly icons?: () => (cli: string) => string;
}

/** The selected agent, as the palette's context keys say it (CMD-9, CMD-4). */
export interface SelectedAgent {
	readonly run: RunId;
	readonly pinned?: boolean;
	readonly pinnable?: boolean;
	readonly canMoveUp?: boolean;
	readonly canMoveDown?: boolean;
}

/** Where a card stands among the others: selected, its name repeated, and which way it can move (VIEW-43, VIEW-13, VIEW-42). */
interface CardPlace {
	readonly style: NonNullable<PanelState['style']>;
	readonly project?: Card['project'];
	readonly qualifyId: boolean;
	readonly selected: boolean;
	readonly repeated: boolean;
	readonly menu: Card['menu'];
}

/** A location of Filter Agents (PICK-2): where agents run now, or one the filter checks, and how many agents run there. */
export interface FilterRow {
	readonly location: MachineLocation;
	readonly count: number;
	/** VIEW-42: a manual slot in this workspace, including for a temporarily empty project. */
	readonly rank?: number;
}

/**
 * The panel's one state (VIEW-57): the `agents` watch's running agents in the two queues' order (VIEW-41), the filter (PICK-11),
 * the selection, and every card already decided (VIEW-12, VIEW-25, VIEW-33). Whatever changes in one moment goes out as one state at the end of the
 * microtask (VIEW-57). Facade Framework already coalesces its reports (MSG-50). A change to a card the filter hides,
 * or to a field no card shows, sends nothing.
 */
export class PanelModel implements Disposable {
	private readonly subscriptions: Disposable[] = [];
	private readonly listeners = new Set<(state: PanelState) => void>();
	private order: string[];
	private projectOrder: string[];
	private projectKeys: string[] = [];
	private readonly layoutKeys = new Map<RunId, string>();
	private readonly pinByRun = new Map<RunId, string | undefined>();
	private filter: PanelFilterSetting;
	private selectedRun: RunId | undefined;
	private pendingSelection: string | undefined;
	private loading = true;
	/** Runs removed by a normal exit since the last state: their cards may fade out (VIEW-51). */
	private readonly exited = new Set<RunId>();
	/** Facade Framework's last state of each run, for Done's editor layer (VIEW-24). */
	private readonly states = new Map<RunId, AgentState>();
	/** Runs Done's editor layer says are done: a turn ended while its tab was not in front (VIEW-24). */
	private readonly done = new Set<RunId>();
	/** The agent whose terminal tab is active, where one is. */
	private active: RunId | undefined;
	private current: PanelState;
	private selection: SelectedAgent | undefined;
	/** The cards the last state showed: a reported change to any other draws nothing (VIEW-57). */
	private shown = new Set<RunId>();
	/** The cards the last state was made of, by run, and the icons they were drawn with: one reading of the settings file (VIEW-16). */
	private drawn = new Map<RunId, Card>();
	private icon: ((cli: string) => string) | undefined;
	/** What the last state was made of, its revision and the description's titles aside: an equal one is not sent again. */
	private said = '';
	private queued = false;
	private disposed = false;

	readonly onDidChange: Event<PanelState> = listener => {
		this.listeners.add(listener);
		return { dispose: () => this.listeners.delete(listener) };
	};

	constructor(private readonly deps: PanelModelDeps) {
		this.order = deps.prefs.order();
		this.projectOrder = deps.prefs.projects();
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
		this.subscriptions.forEach(each => each.dispose());
		this.listeners.clear();
	}

	/** The state sent last. */
	state(): PanelState {
		return this.current;
	}

	/** The cards drawn again: the settings file changed, and with it the icons they show (VIEW-16). */
	refresh(): void {
		this.schedule();
	}

	/** The selected agent, as of the state sent last: what a palette command without a target is about (CMD-7). */
	selectedAgent(): SelectedAgent | undefined {
		return this.selection;
	}

	/** Selects a card: a click, Go to Agent, a person's own launch (VIEW-43). */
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
	 * front (VIEW-43), `undefined` being such a one; an agent's tab in front of the person is no longer Done (VIEW-24).
	 */
	activated(run: RunId | undefined): void {
		this.active = run;
		if (run !== undefined) {
			this.choose(run);
			if (this.focused()) { this.done.delete(run); }
		}
		this.schedule();
	}

	/** The window gained or lost the focus: the agent whose tab is in front of the person is no longer Done (VIEW-24). */
	focusChanged(focused: boolean): void {
		if (focused && this.active !== undefined && this.done.delete(this.active)) {
			this.schedule();
		}
	}

	/** Whether `run`'s name repeats among this window's cards, those the filter hides too (VIEW-13). */
	repeated(run: RunId): boolean {
		const name = this.deps.agents.get(run)?.name.trim();
		return !!name && repeatedNames(this.deps.agents.list()).has(name);
	}

	/** PICK-11: Auto follows the workspace locations, including its worktrees, regardless of Pin. */
	shownInThisWorkspace(facts: RunFacts): boolean {
		const machine = facts.framework?.reference.machine_id;
		const local = machine === this.deps.hostMachineId();
		const main = this.placeOfRun(facts)?.mainPath;
		return this.deps.locations.workspaceLocations().some(location => {
			if (location.machine !== machine) { return false; }
			const inside = (folder: string) => local ? isEqualPath(folder, location.path) || isInsideFolder(folder, location.path) : folder === location.path;
			return inside(facts.cwd) || (main !== undefined && inside(main));
		});
	}

	/** The filter (PICK-11). */
	currentFilter(): PanelFilterSetting {
		return this.filter;
	}

	/** The window's default filter: Auto with a folder, All without (PICK-12). */
	defaultFilter(): PanelFilterSetting {
		return this.deps.prefs.defaultFilter();
	}

	/** The window's folders changed: the filter is read again, as the default follows them until the person chooses one (PICK-12). */
	foldersChanged(): void {
		this.filter = this.deps.prefs.filter();
		this.schedule();
	}

	/** Sets the filter, kept in workspace storage (PICK-12). */
	setFilter(filter: PanelFilterSetting): void {
		this.filter = filter;
		this.deps.prefs.setFilter(filter);
		this.schedule();
	}

	/** How many running agents `filter` shows (PICK-7), from the records already held. */
	count(filter: PanelFilterSetting): number {
		const matches = this.matching(filter);
		return this.deps.agents.list().filter(matches).length;
	}

	/**
	 * The locations Filter Agents lists (PICK-2): each where an agent runs now, with how many run there, and each the filter checks.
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
		// Supply the main folder even for a project with only worktrees. The picker combines the opening counts (PICK-6).
		for (const { location } of [...rows.values()]) {
			const main = leadingRepository(location, (machine, folder) => this.deps.locations.placeOf(machine, folder));
			const key = main && this.placeKey(main.machine, main.path);
			if (main && key && !rows.has(key)) {
				rows.set(key, { location: main, count: 0 });
			}
		}
		const rank = this.projectRanks();
		return [...rows.values()].map(row => ({ ...row, rank: rank(row.location) }));
	}

	/** PICK-4: both project pickers use the workspace order that existed when opened. */
	projectRanks(): (location: MachineLocation) => number | undefined {
		const ranks = new Map(this.projectOrder.map((key, i) => [key, i]));
		return ({ machine, path, mainPath }) => ranks.get(this.placeKey(machine, mainPath ?? path));
	}

	/** Move only whole groups, skipping projects the filter hides (VIEW-42). */
	moveProject(key: string, by: -1 | 1): boolean {
		const visible = new Set(this.current.cards.map(card => card.project?.key));
		const next = moved(this.projectKeys, key, by, id => visible.has(id));
		if (!next) { return false; }
		this.saveProjects(next);
		this.schedule();
		return true;
	}

	private saveProjects(order: string[]): void {
		this.projectOrder = order;
		this.deps.prefs.setProjects(order);
	}

	/** CMD-4, PICK-58, PICK-59: resolve only the live menu target. Pinned has no common folder. */
	menuLocation(arg: unknown): MenuLocation | undefined {
		if (!arg || typeof arg !== 'object') { return; }
		if ('projectKey' in arg) {
			if (typeof arg.projectKey !== 'string' || arg.projectKey === 'pinned' || 'run_id' in arg) { return; }
			const run = this.projectMembers(arg.projectKey)[0];
			const facts = run && this.deps.agents.get(run);
			if (facts) { return { kind: 'project', location: this.projectOf(facts) }; }
			return;
		}
		if (!('run_id' in arg) || typeof arg.run_id !== 'string') { return; }
		const facts = this.deps.agents.get(arg.run_id);
		const location = facts && this.placeOfRun(facts);
		return facts && location ? { kind: 'agent', location, cli: facts.cli } : undefined;
	}

	/** Recheck the displayed group against live runs and the current filter before stopping anything (VIEW-44). */
	projectMembers(key: string): RunId[] {
		const matches = this.matching(this.filter);
		return this.current.cards.flatMap(card => {
			if (card.project?.key !== key) { return []; }
			const facts = this.deps.agents.get(card.runId);
			if (!facts || !matches(facts)) { return []; }
			return (facts.pin ? 'pinned' : this.projectKey(facts)) === key ? [card.runId] : [];
		});
	}

	/** Moves a shown card one place up or down within its area, hidden cards keeping theirs (VIEW-42). Answers whether it moved. */
	move(run: RunId, by: -1 | 1): boolean {
		const runs = this.deps.agents.list();
		const byId = new Map(runs.map(each => [each.id, each]));
		const matches = this.matching(this.filter);
		const target = byId.get(run);
		if (!target || !matches(target)) { return false; }
		const project = this.deps.groupByFolder?.() === false ? undefined : this.projectKey(target);
		const next = moved(this.arrangedIds(runs), run, by, id => {
			const other = byId.get(id)!;
			return matches(other) && (target.pin ? !!other.pin : !other.pin && (project === undefined || this.projectKey(other) === project));
		});
		if (!next) {
			return false;
		}
		this.deps.agents.reorderPins?.(next.flatMap(id => byId.get(id)?.pin ? [byId.get(id)!.pin!] : []));
		this.setOrder(next.map(id => this.layoutKeys.get(id) ?? id));
		this.schedule();
		return true;
	}

	/** Where a card's agent works, for its details where its card had no place: read first, its details then shown whole (VIEW-33). */
	details(run: RunId): Promise<DetailFacts | undefined> {
		return this.deps.details(run);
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
	 * until its next turn starts (VIEW-24).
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
	}

	private forget(run: RunId): void {
		this.states.delete(run);
		this.done.delete(run);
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
			// Pinned, it goes last among the Pins; unpinned, first among the other cards, just below the Pins it left (VIEW-41)
			this.setOrder(pin ? atEnd(this.order, key) : atStart(this.order, key));
		}
		this.pinByRun.set(change.run, pin);
		if (change.kind === 'added') {
			this.setOrder(withNew(this.order, key));
		}
		// A report of a hidden card, or one that leaves its card as drawn, sends nothing (VIEW-57); one already queued goes as it is
		if (change.kind !== 'reported' || this.queued || (this.shown.has(change.run) && !this.sameCard(change.run, facts))) {
			this.schedule();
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

	private send(): void {
		this.queued = false;
		if (this.disposed) {
			return;
		}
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

	/** What a state says: its revision aside, and the titles cards' descriptions say - a title alone draws nothing (VIEW-57). */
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
		const style = this.deps.style?.() ?? 'session';
		const grouped = this.deps.groupByFolder?.() !== false;
		// VIEW-41: Pins have their own move boundary in both layouts. Keep the folder order for the pickers.
		const flat: string[] = [];
		const pins: string[] = [];
		const projects = new Map<string, { key: string; name: string; location: MachineLocation; ids: string[] }>();
		for (const id of ids) {
			const facts = byId.get(id)!;
			const location = this.projectOf(facts);
			const key = this.placeKey(location.machine, location.path);
			let project = projects.get(key);
			if (!project) {
				const name = this.deps.projectName?.(location) ?? (path.win32.basename(location.path) || location.path);
				project = { key, name, location, ids: [] };
				projects.set(key, project);
			}
			if (!matches(facts)) { continue; }
			if (facts.pin) { pins.push(id); }
			else if (grouped) { project.ids.push(id); }
			else { flat.push(id); }
		}
		const alphabetical = [...projects.values()].sort((a, b) => a.name.localeCompare(b.name)
			|| a.location.path.localeCompare(b.location.path) || a.key.localeCompare(b.key));
		// VIEW-42: preserve empty slots too. Only a manual move starts a persistent order.
		const saved = new Set(this.projectOrder);
		const added = alphabetical.filter(project => !saved.has(project.key)).map(project => project.key);
		this.projectKeys = [...this.projectOrder, ...added];
		if (saved.size && added.length) { this.saveProjects(this.projectKeys); }
		const groups = this.projectKeys.flatMap(key => {
			const group = projects.get(key);
			return group?.ids.length ? [group] : [];
		});
		const repeated = repeatedNames(runs);
		// VIEW-13: Pinned and the flat list can mix machines without a heading to distinguish them.
		const firstByNameAndId = new Map<string, RunId>();
		const qualified = new Set<RunId>();
		for (const id of grouped ? pins : [...pins, ...flat]) {
			const facts = byId.get(id)!;
			const key = JSON.stringify([facts.name.trim(), facts.alias]);
			const first = firstByNameAndId.get(key);
			if (first === undefined) {
				firstByNameAndId.set(key, id);
			} else {
				qualified.add(first);
				qualified.add(id);
			}
		}
		const icon = this.deps.icons?.();
		const suffixes = distinctParents(groups);
		const sections: { project?: Card['project']; ids: string[] }[] = groups.map(({ key, name, location, ids }) => {
			const suffix = suffixes.get(key);
			if (suffix) { name += ' · ' + suffix; }
			if (location.machine !== this.deps.hostMachineId()) {
				name += ' · ' + (this.deps.machineName?.(location.machine)?.trim() || location.machine);
			}
			const project: NonNullable<Card['project']> = { key, name, path: location.path };
			return { project, ids };
		});
		if (!grouped) { sections.push({ ids: flat }); }
		if (pins.length) {
			sections.unshift(grouped ? { project: { key: 'pinned', name: this.deps.words.pinned }, ids: pins } : { ids: pins });
		}
		const cards = sections.flatMap(({ project, ids }) => ids.map((id, index) => {
			const facts = byId.get(id)!;
			return this.cardFor(facts, {
				style, project,
				selected: id === this.selectedRun,
				repeated: repeated.has(facts.name.trim()),
				qualifyId: qualified.has(id),
				menu: { moveUp: index > 0, moveDown: index < ids.length - 1 }
			}, icon);
		}));
		const shownSet = new Set(cards.map(card => card.runId));
		this.shown = shownSet;
		this.drawn = new Map(cards.map(card => [card.runId, card]));
		this.icon = icon;
		const exited = [...this.exited];
		this.exited.clear();
		const empty: PanelState['empty'] = this.loading || cards.length ? undefined : runs.length ? 'noMatch' : 'noAgents';
		const selected = this.selectedRun === undefined ? undefined : byId.get(this.selectedRun);
		const selectedMenu = cards.find(card => card.selected)?.menu;
		return {
			state: {
				revision,
				style,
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

	/** A shown card of `facts`, where it stands among the others as `place` says. */
	private cardFor(facts: RunFacts, place: CardPlace, icon: ((cli: string) => string) | undefined): Card {
		// What the details name its session by: its CLI's name for it alone, never its terminal title, which names no session (VIEW-33)
		const session = facts.sessionName?.trim() || undefined;
		const where = this.deps.place(facts.id);
		const card = cardOf(facts, {
			style: place.style,
			qualifyId: place.qualifyId,
			selected: place.selected,
			repeated: place.repeated,
			menu: place.menu,
			words: this.deps.words,
			editorDone: this.done.has(facts.id),
			...session !== undefined ? { session } : {},
			...where ? { place: where } : {},
			...icon ? { icon: icon(facts.cli) } : {}
		});
		return place.project ? { ...card, project: place.project } : card;
	}

	/**
	 * Whether a report of `run` leaves its card as the last state drew it: its place among the others and its icon stay (VIEW-57,
	 * VIEW-16), so the card is made again alone and compared, its session's title aside.
	 */
	private sameCard(run: RunId, facts: RunFacts): boolean {
		const before = this.drawn.get(run);
		if (!before) { return false; }
		return said(this.cardFor(facts, {
			style: before.tabIcon ? 'session' : 'contact',
			project: before.project,
			selected: before.selected,
			repeated: !!before.nameTag,
			qualifyId: !!before.nameTag && before.nameTag !== facts.alias,
			menu: before.menu
		}, this.icon)) === said(before);
	}

	/** The run IDs of `runs` as the panel lists them: Pins first in their kept order, then the stack, any it does not know yet last (VIEW-41). */
	private arrangedIds(runs: readonly RunFacts[]): string[] {
		const orderedByAge = [...runs].sort((a, b) => a.createdAt - b.createdAt);
		const byKey = new Map(orderedByAge.map(run => [this.deps.prefs.keyOf(run), run.id]));
		const order = arranged(this.order, [...byKey.keys()]).map(key => byKey.get(key)!);
		const byId = new Map(runs.map(run => [run.id, run]));
		const pins = new Map(this.deps.agents.pins?.().map((pin, index) => [pin.id, index]));
		const pinned = order.filter(id => byId.get(id)?.pin);
		const rank = (id: RunId) => pins.get(byId.get(id)!.pin!) ?? -1;
		pinned.sort((a, b) => rank(a) - rank(b));
		return [...pinned, ...order.filter(id => !byId.get(id)?.pin)];
	}

	/**
	 * The filter with an earlier version's location or folder resolved, as the window's catalog names its folder: kept for good once it
	 * is (PICK-12).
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

	/** Which running agents `filter` shows (PICK-11). */
	private matching(filter: PanelFilterSetting): (facts: RunFacts | undefined) => boolean {
		if (filter === this.filter) { filter = this.resolved(); }
		switch (filter.kind) {
			case 'all': return facts => facts !== undefined;
			case 'workspace': return facts => !!facts && (!!facts.pin || this.shownInThisWorkspace(facts));
			case 'locations': {
				const checked = new Set(filter.places.map(place => {
					const location = this.deps.locations.placeOf(place.machine, place.folder);
					return this.placeKey(place.machine, location.mainPath ?? place.folder);
				}));
				return facts => !!facts && (!!facts.pin || checked.has(this.projectKey(facts)));
			}
		}
	}

	/** PICK-11: one project per machine and main folder. Keep the original path on the card for details. */
	private projectOf(facts: RunFacts): MachineLocation {
		const location = this.placeOfRun(facts);
		if (!location) {
			return { machine: this.deps.hostMachineId(), path: facts.cwd, label: facts.cwd, kind: 'folder' };
		}
		return leadingRepository(location, (machine, folder) => this.deps.locations.placeOf(machine, folder)) ?? location;
	}

	private projectKey(facts: RunFacts): string {
		const location = this.projectOf(facts);
		return this.placeKey(location.machine, location.path);
	}

	/** The location an agent works in, as `location.list` reports it for its folder on its machine (PICK-11). */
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

/** VIEW-41, VIEW-57: count suffixes only for name collisions on one machine, without comparing every pair of folders. */
function distinctParents(groups: readonly { key: string; name: string; location: MachineLocation }[]): Map<string, string> {
	const byName = new Map<string, (typeof groups[number])[]>();
	for (const group of groups) {
		const name = JSON.stringify([group.location.machine, group.name]);
		const peers = byName.get(name);
		if (peers) { peers.push(group); }
		else { byName.set(name, [group]); }
	}
	const result = new Map<string, string>();
	for (const peers of byName.values()) {
		if (peers.length < 2) { continue; }
		const counts = new Map<string, number>();
		const candidates = peers.map(({ key, location }) => {
			const paths = /^(?:[a-z]:[\\/]|[\\/]{2})/i.test(location.path) ? path.win32 : path.posix;
			const parent = paths.dirname(paths.normalize(location.path));
			const parts = parent.slice(paths.parse(parent).root.length).split(paths.sep).filter(Boolean);
			const suffixes = parts.map((_, i) => parts.slice(i).join(paths.sep)).reverse();
			for (const suffix of suffixes) { counts.set(suffix, (counts.get(suffix) ?? 0) + 1); }
			return { key, parent, suffixes };
		});
		for (const { key, parent, suffixes } of candidates) {
			result.set(key, suffixes.find(suffix => counts.get(suffix) === 1) ?? parent);
		}
	}
	return result;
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

/** What a card says, its session's title aside: a title alone draws nothing (VIEW-57). */
function said(card: Card): string {
	return JSON.stringify({ ...card, session: undefined });
}
