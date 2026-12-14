/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import { messageOf } from '../base/errors';
import type { LogPort, RunFacts } from '../core/ports';

/** What the panel keeps in workspace storage (DATA-7): `vscode.Memento`'s shape. */
export interface Storage {
	get<T>(key: string): T | undefined;
	update(key: string, value: unknown): Thenable<void>;
}

const ORDER = 'facade.panel.order';
const PROJECTS = 'facade.panel.projects';
const FILTER = 'facade.panel.filter';
const SELECTION = 'facade.panel.selection';

/** A location the filter checks (PICK-11): a folder on a machine, as `location.list` reports where agents work. */
export interface FilterPlace {
	readonly machine: string;
	readonly folder: string;
}

/** An earlier version's checked location (PICK-12): by its environment-qualified location ID, or a workspace folder by its URI. */
interface PanelFilter {
	readonly kind: 'location' | 'folder';
	readonly id: string;
	readonly label: string;
}

/** A checked location as workspace storage keeps it (PICK-12): a folder on a machine, its label the folder. */
interface DirectoryFilter {
	readonly kind: 'directory';
	readonly machineId: string;
	readonly folder: string;
	readonly label: string;
}

/** A stored choice: a checked location, or an earlier version's location, folder, machine, CLI, State or Pin choice. */
type FilterChoice = PanelFilter | DirectoryFilter | {
	readonly kind: 'machine' | 'cli' | 'state' | 'pin';
	readonly id: string;
	readonly label: string;
};

/** The stored filter's checked choices: none for All. */
interface AgentFilter {
	readonly kind: 'agents';
	readonly choices: readonly FilterChoice[];
}

/** Auto, as the person chose it (PICK-12): a window without a folder applies All where none was chosen. */
interface AutoFilter {
	readonly kind: 'auto';
}

/** What workspace storage keeps as the filter (DATA-7): Auto, its choices, or an earlier version's one location or folder. */
type StoredFilter = AutoFilter | PanelFilter | AgentFilter;

/**
 * The panel's filter (PICK-11): Auto; All; or checked locations - one an earlier version saved by its location ID or its workspace
 * folder's URI kept, as `legacy`, until the window's catalog names its folder.
 */
export type PanelFilterSetting = { readonly kind: 'workspace' } | { readonly kind: 'all' }
	| { readonly kind: 'locations'; readonly places: readonly FilterPlace[]; readonly legacy?: readonly PanelFilter[] };

export const THIS_WORKSPACE: PanelFilterSetting = { kind: 'workspace' };
const ALL_AGENTS: PanelFilterSetting = { kind: 'all' };

/** A stored choice, validated: an earlier version's machine, CLI, State and Pin choices are read, to be dropped (PICK-12). */
function readChoice(value: unknown): FilterChoice | undefined {
	if (typeof value !== 'object' || value === null) {
		return undefined;
	}
	const { kind, id, label, machineId, folder } = value as Record<string, unknown>;
	if (typeof label !== 'string') {
		return undefined;
	}
	if (kind === 'directory' && typeof machineId === 'string' && machineId && typeof folder === 'string' && folder) {
		return { kind, machineId, folder, label };
	}
	if (typeof id !== 'string' || !id) {
		return undefined;
	}
	return kind === 'location' || kind === 'folder' || kind === 'machine' || kind === 'cli' || kind === 'state' || kind === 'pin'
		? { kind, id, label } : undefined;
}

/**
 * The checked locations of `choices`: a directory as it is, an earlier version's location or folder kept to be resolved; none else.
 * Where none is left, `unchosen`.
 */
function locationsOf(choices: readonly FilterChoice[], unchosen: PanelFilterSetting): PanelFilterSetting {
	const places = choices.flatMap(choice => choice.kind === 'directory' ? [{ machine: choice.machineId, folder: choice.folder }] : []);
	const legacy = choices.filter((choice): choice is PanelFilter => choice.kind === 'location' || choice.kind === 'folder');
	return places.length || legacy.length ? { kind: 'locations', places, ...legacy.length ? { legacy } : {} } : unchosen;
}

/** The filter as workspace storage keeps it (DATA-7): `auto` for Auto, no choice for All. */
function storedOf(filter: PanelFilterSetting): StoredFilter {
	switch (filter.kind) {
		case 'workspace': return { kind: 'auto' };
		case 'all': return { kind: 'agents', choices: [] };
		case 'locations': return {
			kind: 'agents',
			choices: [
				...filter.places.map((place): DirectoryFilter => ({ kind: 'directory', machineId: place.machine, folder: place.folder, label: place.folder })),
				...filter.legacy ?? []
			]
		};
	}
}

/** Agent references as Facade Framework makes them: `machine/aN`, or an earlier build's `aN`. */
const AGENT_ID = /^a\d+$/;
const AGENT_REF = /^[^/]+\/a\d+$/;

function agentKey(run: string): boolean {
	return AGENT_REF.test(run) || AGENT_ID.test(run);
}

/**
 * The panel's workspace preferences: card order and selection by AgentRef, and the filter (VIEW-42, VIEW-43, PICK-11). An unsupported shape is
 * ignored with one line in the agents log (DATA-12).
 */
export class PanelPrefs {
	/** The keys whose stored value was ignored already: each is logged once. */
	private readonly ignored = new Set<string>();

	/** `folderless` says whether the window has no folder now (PICK-12). */
	constructor(private readonly storage: Storage, private readonly log?: LogPort, private readonly folderless: () => boolean = () => false) { }

	/**
	 * The window's default filter (PICK-12), until the person chooses one and where they uncheck every row of Filter Agents (PICK-9):
	 * All while the window has no folder, else Auto. Asked each time, as a window can
	 * gain or lose its folders with its extensions running on.
	 */
	defaultFilter(): PanelFilterSetting {
		return this.folderless() ? ALL_AGENTS : THIS_WORKSPACE;
	}

	/** A workspace AgentRef survives reopening and distinguishes equal numbers on different machines (DATA-7). */
	keyOf(run: RunFacts): string {
		const reference = run.framework?.reference;
		return reference ? `${reference.machine_id}/${reference.agent_id}` : run.id;
	}

	order(): string[] {
		const value = this.storage.get<unknown>(ORDER);
		if (value === undefined) {
			return [];
		}
		const runs = Array.isArray(value) ? value.filter((run): run is string => typeof run === 'string' && agentKey(run)) : [];
		if (!Array.isArray(value) || runs.length !== value.length) {
			this.ignore(ORDER, 'card order');
		}
		return runs;
	}

	setOrder(order: readonly string[]): void {
		// The current panel order remains usable when workspace storage cannot persist it.
		this.save(ORDER, order.filter(agentKey), 'card order');
	}

	/** Project order is independent of both the agent queues and the Filter selection (VIEW-42, DATA-7). */
	projects(): string[] {
		const value = this.storage.get<unknown>(PROJECTS);
		if (value === undefined) { return []; }
		if (Array.isArray(value) && value.every(key => typeof key === 'string')) {
			return [...new Set<string>(value)];
		}
		this.ignore(PROJECTS, 'project order');
		return [];
	}

	setProjects(keys: readonly string[]): void {
		this.save(PROJECTS, keys, 'project order');
	}

	selection(): string | undefined {
		const value = this.storage.get<unknown>(SELECTION);
		return typeof value === 'string' && agentKey(value) ? value : undefined;
	}

	setSelection(run: string | undefined): void {
		this.save(SELECTION, run && agentKey(run) ? run : undefined, 'card selection');
	}

	/** The stored filter (PICK-12); the window's default where none is stored or it cannot be read. */
	filter(): PanelFilterSetting {
		const value = this.storage.get<unknown>(FILTER);
		if (value === undefined) {
			return this.defaultFilter();
		}
		if (typeof value === 'object' && value !== null && 'kind' in value && value.kind === 'auto') {
			return THIS_WORKSPACE;
		}
		if (typeof value === 'object' && value !== null && 'kind' in value && value.kind === 'agents' && 'choices' in value && Array.isArray(value.choices)) {
			if (!value.choices.length) {
				return ALL_AGENTS;
			}
			const choices = value.choices.map(readChoice).filter((choice): choice is FilterChoice => choice !== undefined);
			if (choices.length !== value.choices.length) { this.ignore(FILTER, 'filter'); }
			return locationsOf(choices, this.defaultFilter());
		}
		// An earlier version's filter for one folder or location: that one location checked (PICK-12)
		const choice = readChoice(value);
		if (choice?.kind === 'location' || choice?.kind === 'folder') {
			return locationsOf([choice], this.defaultFilter());
		}
		this.ignore(FILTER, 'filter');
		return this.defaultFilter();
	}

	setFilter(filter: PanelFilterSetting): void {
		// The filter shown remains in effect when workspace storage cannot persist it.
		this.save(FILTER, storedOf(filter), 'filter');
	}

	private save(key: string, value: unknown, what: string): void {
		const failed = (err: unknown) => this.log?.event(`Could not save the ${what}: ${messageOf(err)}`);
		try {
			void Promise.resolve(this.storage.update(key, value)).catch(failed);
		} catch (err) {
			failed(err);
		}
	}

	private ignore(key: string, what: string): void {
		if (!this.ignored.has(key)) {
			this.ignored.add(key);
			this.log?.event(`Ignored a stored panel ${what} (${key}) this build does not read, as from an earlier build`);
		}
	}
}

// The panel's two queues, Pins first (VIEW-41): state changes never move a card; a new card goes last among the others,
// a new Pin last among the Pins, an unpinned card first among the others - just below the Pins it left, as an editor tab unpinned goes
// right after the pinned tabs - and Move Up/Down moves it.

/** The stack with `run` last, where a new card goes (VIEW-41); one already in it stays where it is. */
export function withNew(order: readonly string[], run: string): string[] {
	return order.includes(run) ? [...order] : [...order, run];
}

/** The stack with `run` moved last: where a card goes as it enters the Pins (VIEW-41). */
export function atEnd(order: readonly string[], run: string): string[] {
	return [...order.filter(each => each !== run), run];
}

/** The stack with `run` moved first: where a card goes as it leaves the Pins, first below them (VIEW-41). */
export function atStart(order: readonly string[], run: string): string[] {
	return [run, ...order.filter(each => each !== run)];
}

/** The runs of `present` in the stack's order; any the stack does not know yet go last, oldest first as `present` lists them. */
export function arranged(order: readonly string[], present: readonly string[]): string[] {
	const known = new Set(present);
	const placed = order.filter(run => known.has(run));
	const listed = new Set(placed);
	return [...placed, ...present.filter(run => !listed.has(run))];
}

/**
 * The stack with `run` moved one place among the cards `visible` says are shown - every card unless a filter hides some (VIEW-42,
 * 2.3): it trades places with the next shown card up (`-1`) or down (`1`), and every hidden card keeps its slot. None where it
 * cannot move: not shown, or already at that end.
 */
export function moved(order: readonly string[], run: string, by: -1 | 1, visible: (run: string) => boolean = () => true): string[] | undefined {
	const at = order.indexOf(run);
	if (at < 0 || !visible(run)) {
		return undefined;
	}
	for (let other = at + by; other >= 0 && other < order.length; other += by) {
		if (visible(order[other])) {
			const next = [...order];
			[next[at], next[other]] = [next[other], next[at]];
			return next;
		}
	}
	return undefined;
}
