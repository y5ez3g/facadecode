/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import { isEqualPath } from '../../base/files';
import type { MachineLocation } from '../../core/ports';
import type { FilterRow, PanelModel } from '../model';
import type { FilterPlace, PanelFilterSetting } from '../order';
import { agentCountText, inDevin } from '../presentation';
import { badgeButton, byMachine, locationItem, nativeLook, projectRows } from './location';

type Model = Pick<PanelModel, 'count' | 'currentFilter' | 'defaultFilter' | 'filterRows' | 'setFilter' | 'state' | 'onDidChange'>;

/** A row: All, Auto, or a location; or a machine's separator. */
type Item = vscode.QuickPickItem & { readonly does?: 'workspace' | 'all' | FilterPlace; readonly machineName?: string };

export interface FilterDeps {
	readonly refresh: (places: readonly FilterPlace[]) => Promise<void>;
	readonly hostMachineId: () => string;
	/** A machine's name by its ID, for its separator and for searching its locations. */
	readonly machineName: (machine: string) => string | undefined;
}

function isPlace(does: Item['does']): does is FilterPlace {
	return typeof does === 'object';
}

/** What All or Auto shows, and its number: as a badge where `badges`, else after the words (PICK-7). */
function counted(words: string, count: number, badges: boolean): Pick<Item, 'description' | 'buttons'> {
	if (count === 0) { return { description: words }; }
	return badges ? { description: words, buttons: [badgeButton(count)] } : { description: `${words} · ${agentCountText(count)}` };
}

/** The rows of Filter Agents (PICK-2), with their numbers as the picker opens. */
function countItems(model: Model, badges: boolean): Item[] {
	return [
		{ label: vscode.l10n.t("All"), ...counted(vscode.l10n.t("Agents on all reachable machines"), model.count({ kind: 'all' }), badges), does: 'all' },
		{ label: vscode.l10n.t("Auto"), ...counted(vscode.l10n.t("Agents in this workspace’s folders and worktrees"), model.count({ kind: 'workspace' }), badges), does: 'workspace' }
	];
}

function locationItems(rows: readonly FilterRow[], host: string, nameOf: FilterDeps['machineName'], badges: boolean): Item[] {
	return byMachine(rows, host, nameOf).map((row): Item => {
		if (!('location' in row)) { return row; }
		const location: MachineLocation = row.location;
		return {
			...locationItem(location, row.count, host, badges),
			does: { machine: location.machine, folder: location.path },
			machineName: nameOf(location.machine) || (location.machine === host ? vscode.l10n.t("This machine") : location.machine)
		};
	});
}

function keyOf(does: Item['does']): string {
	return isPlace(does) ? JSON.stringify([does.machine, does.folder]) : does ?? '';
}

/** The rows a filter checks. */
function checkedOf(items: readonly Item[], filter: PanelFilterSetting, host: string): Item[] {
	if (filter.kind !== 'locations') {
		return items.filter(item => item.does === filter.kind);
	}
	return items.filter(({ does }) => isPlace(does) && filter.places.some(({ machine, folder }) =>
		does.machine === machine && (machine === host ? isEqualPath(does.folder, folder) : does.folder === folder)));
}

/** The filter the checked rows apply: All or Auto alone, else the checked locations; none checked is the window's default, `unchecked`. */
function filterOf(checked: readonly Item[], unchecked: PanelFilterSetting): PanelFilterSetting {
	const places = checked.flatMap(item => isPlace(item.does) ? [item.does] : []);
	if (places.length) { return { kind: 'locations', places }; }
	return checked.some(item => item.does === 'all') ? { kind: 'all' } : checked.some(item => item.does === 'workspace') ? { kind: 'workspace' } : unchecked;
}

/**
 * Filter Agents (PICK-1): one native multi-select of All (every running agent), Auto (this workspace's agents) and the locations
 * where agents run, grouped by machine, each with its number; busy, with no rows, while the agent list loads. Checking All or Auto
 * unchecks every other row, a location unchecks those two, and none checked is the window's default (PICK-12). A search keeps
 * every location of a machine whose name it matches. Enter applies the checked rows, Escape changes nothing. Where the editor allows
 * `nativeLook`, it has no select-all box and each number is a badge at its row's end, a click on which checks or unchecks the row.
 */
export async function pickFilter(model: Model, deps: FilterDeps): Promise<void> {
	const picker = vscode.window.createQuickPick<Item>();
	// PICK-57: in Devin a row's buttons show only under the pointer, so its counts are words
	const badges = nativeLook(picker) && !inDevin();
	picker.title = vscode.l10n.t("Filter Agents");
	picker.placeholder = vscode.l10n.t("Select All, Auto, or specific folders");
	picker.canSelectMany = true;
	picker.matchOnDescription = true;
	let items: Item[] = [];
	let checked: readonly Item[] = [];
	let setting = false;
	const select = (next: readonly Item[]) => {
		checked = next;
		setting = true;
		picker.selectedItems = next;
		setting = false;
	};
	const fill = (next: Item[], selectedFilter: PanelFilterSetting, active: Item['does']) => {
		items = next;
		picker.items = items;
		select(checkedOf(items, selectedFilter, deps.hostMachineId()));
		search(picker.value ?? '');
		const restored = active && items.find(item => keyOf(item.does) === keyOf(active));
		if (restored) { picker.activeItems = [restored]; }
		picker.busy = false;
	};
	/** The rows of machines whose names the search matches are kept whatever it says of them. */
	const search = (value: string) => {
		const query = value.trim().toLowerCase();
		const next = items.map(item => {
			const keep = !!query && !!item.machineName?.toLowerCase().includes(query);
			return keep === !!item.alwaysShow ? item : { ...item, alwaysShow: keep };
		});
		if (next.some((item, at) => item !== items[at])) {
			const keys = new Set(checked.map(item => keyOf(item.does)));
			items = next;
			picker.items = items;
			select(items.filter(item => item.does !== undefined && keys.has(keyOf(item.does))));
		}
	};
	/** PICK-9: All or Auto alone, else the locations. An empty selection checks the window's default (PICK-12). */
	const selected = (selection: readonly Item[]) => {
		if (setting) { return; }
		const before = new Set(checked);
		const added = selection.filter(item => !before.has(item));
		let next: readonly Item[];
		if (!selection.length) {
			next = checkedOf(items, model.defaultFilter(), deps.hostMachineId());
		} else {
			const whole = added.find(item => !isPlace(item.does));
			next = whole ? [whole] : added.length ? selection.filter(item => isPlace(item.does)) : selection;
		}
		select(next);
	};
	let open = true;
	const load = () => {
		const host = deps.hostMachineId();
		const opening = model.filterRows().map(row => ({ ...row }));
		const names = new Map(opening.map(({ location }) => [location.machine, deps.machineName(location.machine)]));
		const counts = countItems(model, badges);
		// PICK-6, PICK-13: retain the per-folder snapshot for refresh, but show one check and count per project.
		const show = (rows: readonly FilterRow[], filter: PanelFilterSetting) => {
			const same = (location: MachineLocation, place: FilterPlace) => location.machine === place.machine
				&& (place.machine === host ? isEqualPath(location.path, place.folder) : location.path === place.folder);
			const project = (place: FilterPlace): FilterPlace => {
				const main = rows.find(row => same(row.location, place))?.location.mainPath;
				return main ? { machine: place.machine, folder: main } : place;
			};
			const projects = projectRows(rows, host);
			const active = picker.activeItems[0]?.does;
			fill([...counts, ...locationItems(projects, host, machine => names.get(machine), badges)],
				filter.kind === 'locations' ? { ...filter, places: filter.places.map(project) } : filter,
				isPlace(active) ? project(active) : active);
		};
		show(opening, model.currentFilter());
		const places = opening.map(({ location }) => ({ machine: location.machine, folder: location.path }));
		void deps.refresh(places).then(() => {
			if (!open) { return; }
			const key = (machine: string, path: string) => keyOf({ machine, folder: path });
			const fresh = new Map(model.filterRows().map(row => [key(row.location.machine, row.location.path), row]));
			const updated = opening.map(row => {
				const old = row.location;
				const current = fresh.get(key(old.machine, old.path));
				const next = current?.location;
				return next && (next.kind !== old.kind || next.repository !== old.repository || next.mainPath !== old.mainPath)
					? { ...row, location: next, rank: current?.rank } : row;
			});
			if (updated.every((row, index) => row === opening[index])) { return; }
			show(updated, filterOf(checked, model.defaultFilter()));
		});
	};
	const listeners: vscode.Disposable[] = [];
	try {
		await new Promise<void>(resolve => {
			listeners.push(
				picker.onDidChangeSelection(selected),
				// A row's badge checks or unchecks its row, as a click on its box does
				picker.onDidTriggerItemButton(({ item }) => selected(checked.includes(item) ? checked.filter(each => each !== item) : [...checked, item])),
				picker.onDidChangeValue(search),
				picker.onDidAccept(() => {
					if (!picker.busy) {
						model.setFilter(filterOf(checked, model.defaultFilter()));
					}
					resolve();
				}),
				picker.onDidHide(() => resolve())
			);
			if (model.state().loading) {
				picker.busy = true;
				const loaded = model.onDidChange(state => {
					if (!state.loading) {
						loaded.dispose();
						load();
					}
				});
				listeners.push(loaded);
			} else {
				load();
			}
			picker.show();
		});
	} finally {
		open = false;
		listeners.forEach(listener => listener.dispose());
		picker.dispose();
	}
}

