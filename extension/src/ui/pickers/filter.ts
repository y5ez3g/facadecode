/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import { isEqualPath } from '../../base/files';
import type { MachineLocation } from '../../core/ports';
import type { FilterRow, PanelModel } from '../model';
import type { FilterPlace, PanelFilterSetting } from '../order';
import { agentCountText } from '../presentation';
import { badgeButton, byMachine, locationItem, nativeLook } from './location';

type Model = Pick<PanelModel, 'count' | 'currentFilter' | 'filterRows' | 'setFilter' | 'state' | 'onDidChange'>;

/** A row: All, Auto, or a location; or a machine's separator. */
type Item = vscode.QuickPickItem & { readonly does?: 'workspace' | 'all' | FilterPlace; readonly machineName?: string };

export interface FilterDeps {
	readonly hostMachineId: () => string;
	/** A machine's name by its ID, for its separator and for searching its locations. */
	readonly machineName: (machine: string) => string | undefined;
}

function isPlace(does: Item['does']): does is FilterPlace {
	return typeof does === 'object';
}

/** What All or Auto shows, and its number: as a badge where `badges`, else after the words (PANEL-2.3). */
function counted(words: string, count: number, badges: boolean): Pick<Item, 'description' | 'buttons'> {
	if (count === 0) { return { description: words }; }
	return badges ? { description: words, buttons: [badgeButton(count)] } : { description: `${words} · ${agentCountText(count)}` };
}

/** The rows of Filter Agents (PANEL-2.3), with their numbers as the picker opens. */
function itemsOf(model: Model, deps: FilterDeps, badges: boolean): Item[] {
	const host = deps.hostMachineId();
	const first: Item[] = [
		{ label: vscode.l10n.t("All"), ...counted(vscode.l10n.t("Agents on every machine"), model.count({ kind: 'all' }), badges), does: 'all' },
		{ label: vscode.l10n.t("Auto"), ...counted(vscode.l10n.t("Agents in this workspace, started from it or pinned in it"), model.count({ kind: 'workspace' }), badges), does: 'workspace' }
	];
	const rows = byMachine<FilterRow>(model.filterRows(), host, deps.machineName);
	const locations = rows.map((row): Item => {
		if (!('location' in row)) { return row; }
		const location: MachineLocation = row.location;
		return {
			...locationItem(location, row.count, host, badges),
			does: { machine: location.machine, folder: location.path },
			machineName: deps.machineName(location.machine) || (location.machine === host ? vscode.l10n.t("This machine") : location.machine)
		};
	});
	return [...first, ...locations];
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

/** The filter the checked rows apply: All or Auto alone, else the checked locations; none checked is Auto. */
function filterOf(checked: readonly Item[]): PanelFilterSetting {
	const places = checked.flatMap(item => isPlace(item.does) ? [item.does] : []);
	if (places.length) { return { kind: 'locations', places }; }
	return checked.some(item => item.does === 'all') ? { kind: 'all' } : { kind: 'workspace' };
}

/**
 * Filter Agents (PANEL-2.3): one native multi-select of All (every running agent), Auto (this workspace's agents) and the locations
 * where agents run, grouped by machine, each with its number; busy, with no rows, while the agent list loads. Checking All or Auto
 * unchecks every other row, a location unchecks those two, and none checked is Auto. A search keeps
 * every location of a machine whose name it matches. Enter applies the checked rows, Escape changes nothing. Where the editor allows
 * `nativeLook`, it has no select-all box and each number is a badge at its row's end, a click on which checks or unchecks the row.
 */
export async function pickFilter(model: Model, deps: FilterDeps): Promise<void> {
	const picker = vscode.window.createQuickPick<Item>();
	const badges = nativeLook(picker);
	picker.title = vscode.l10n.t("Filter Agents");
	picker.placeholder = vscode.l10n.t("Select locations to show in the panel, type to filter");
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
		items = itemsOf(model, deps, badges);
		picker.items = items;
		select(checkedOf(items, model.currentFilter(), deps.hostMachineId()));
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
	/** PICK-9: All or Auto alone, else the locations. An empty selection checks Auto. */
	const selected = (selection: readonly Item[]) => {
		if (setting) { return; }
		const before = new Set(checked);
		const added = selection.filter(item => !before.has(item));
		let next: readonly Item[];
		if (!selection.length) {
			next = items.filter(item => item.does === 'workspace');
		} else {
			const whole = added.find(item => !isPlace(item.does));
			next = whole ? [whole] : added.length ? selection.filter(item => isPlace(item.does)) : selection;
		}
		select(next);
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

