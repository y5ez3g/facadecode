/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import type { MachineLocation } from '../../core/ports';
import type { FilterRow, PanelModel } from '../model';
import type { FilterPlace, PanelFilterSetting } from '../order';
import { agentCountText } from '../presentation';
import { byMachine, locationItem } from './location';

type Model = Pick<PanelModel, 'count' | 'currentFilter' | 'filterRows' | 'setFilter' | 'state' | 'onDidChange'>;

/** A row: All, Auto, or a location; or a machine's separator. */
type Item = vscode.QuickPickItem & { readonly does?: 'workspace' | 'all' | FilterPlace; readonly machine?: string };

export interface FilterDeps {
	readonly hostMachineId: () => string;
	/** A machine's name by its ID, for its separator and for searching its locations. */
	readonly machineName: (machine: string) => string | undefined;
}

function isPlace(does: Item['does']): does is FilterPlace {
	return typeof does === 'object';
}

/** The rows of Filter Agents (PANEL-2.3), with their numbers as the picker opens. */
function itemsOf(model: Model, deps: FilterDeps): Item[] {
	const host = deps.hostMachineId();
	const first: Item[] = [
		{ label: vscode.l10n.t("All"), description: vscode.l10n.t("All machines · {0}", agentCountText(model.count({ kind: 'all' }))), does: 'all' },
		{ label: vscode.l10n.t("Auto"), description: vscode.l10n.t("This workspace · {0}", agentCountText(model.count({ kind: 'workspace' }))), does: 'workspace' }
	];
	const rows = byMachine<FilterRow>(model.filterRows(), host, deps.machineName);
	const locations = rows.map((row): Item => {
		if (!('location' in row)) { return row; }
		const location: MachineLocation = row.location;
		return { ...locationItem(location, row.count, host), does: { machine: location.machine, folder: location.path }, machine: location.machine };
	});
	return [...first, ...locations];
}

function keyOf(does: Item['does']): string {
	return isPlace(does) ? JSON.stringify([does.machine, does.folder]) : does ?? '';
}

/** The rows a filter checks. */
function checkedOf(items: readonly Item[], filter: PanelFilterSetting): Item[] {
	if (filter.kind !== 'locations') {
		return items.filter(item => item.does === filter.kind);
	}
	const keys = new Set(filter.places.map(place => keyOf(place)));
	return items.filter(item => isPlace(item.does) && keys.has(keyOf(item.does)));
}

/** The filter the checked rows apply: All or Auto alone, else the checked locations; none checked is Auto. */
function filterOf(checked: readonly Item[]): PanelFilterSetting {
	const places = checked.flatMap(item => isPlace(item.does) ? [item.does] : []);
	if (places.length) { return { kind: 'locations', places }; }
	return checked.some(item => item.does === 'all') ? { kind: 'all' } : { kind: 'workspace' };
}

/**
 * Filter Agents (PANEL-2.3): one native multi-select of All (every running agent), Auto (this workspace's agents) and the locations
 * where agents run, grouped by machine, each with its number; busy, with no rows, while the agent list loads. Checking All or Auto
 * unchecks every other row, a location unchecks those two, all rows checked at once (Ctrl+A) is All and none Auto. A search keeps
 * every location of a machine whose name it matches. Enter applies the checked rows, Escape changes nothing.
 */
export async function pickFilter(model: Model, deps: FilterDeps): Promise<void> {
	const picker = vscode.window.createQuickPick<Item>();
	picker.title = vscode.l10n.t("Filter Agents");
	picker.placeholder = vscode.l10n.t("Select locations to show");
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
	const fill = () => {
		items = itemsOf(model, deps);
		picker.items = items;
		select(checkedOf(items, model.currentFilter()));
		picker.busy = false;
	};
	/** The rows of machines whose names the search matches are kept whatever it says of them. */
	const search = (value: string) => {
		const query = value.trim().toLowerCase();
		const kept = (item: Item) => !!query && item.machine !== undefined && (deps.machineName(item.machine) ?? item.machine).toLowerCase().includes(query);
		const next = items.map(item => item.machine !== undefined && !!item.alwaysShow !== kept(item) ? { ...item, alwaysShow: kept(item) } : item);
		if (next.some((item, at) => item !== items[at])) {
			const keys = new Set(checked.map(item => keyOf(item.does)));
			items = next;
			picker.items = items;
			select(items.filter(item => item.does !== undefined && keys.has(keyOf(item.does))));
		}
	};
	const listeners: vscode.Disposable[] = [];
	try {
		await new Promise<void>(resolve => {
			listeners.push(
				picker.onDidChangeSelection(selection => {
					if (setting) { return; }
					const before = new Set(checked);
					const added = selection.filter(item => !before.has(item));
					const rows = items.filter(item => item.does !== undefined);
					let next: readonly Item[];
					if (added.length > 1 && selection.length === rows.length) {
						next = rows.filter(item => item.does === 'all');
					} else if (!selection.length) {
						next = rows.filter(item => item.does === 'workspace');
					} else {
						const whole = added.find(item => !isPlace(item.does));
						next = whole ? [whole] : added.length ? selection.filter(item => isPlace(item.does)) : selection;
					}
					select(next);
				}),
				picker.onDidChangeValue(search),
				picker.onDidAccept(() => {
					if (!picker.busy) {
						model.setFilter(filterOf(checked));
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
						fill();
					}
				});
				listeners.push(loaded);
			} else {
				fill();
			}
			picker.show();
		});
	} finally {
		listeners.forEach(listener => listener.dispose());
		picker.dispose();
	}
}

