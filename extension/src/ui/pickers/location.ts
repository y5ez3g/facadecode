/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as os from 'os';
import * as vscode from 'vscode';
import { isEqualPath } from '../../base/files';
import { placeText, type PlaceText } from '../../core/names';
import type { MachineLocation } from '../../core/ports';
import { agentCountText, plainText } from '../presentation';

type Placed = MachineLocation;

/** Names a location using its own machine's path conventions (PICK-5). */
export function placeTextOf(location: Placed, hostMachineId: string): PlaceText {
	if (location.machine === hostMachineId) {
		return placeText(location, os.homedir(), process.platform === 'win32');
	}
	return placeText(location, '', /^(?:[a-z]:[\\/]|[\\/]{2})/i.test(location.path));
}

/**
 * A location's icon, name, context, and where agents work in it, their number (PICK-5, PICK-24) - a repository's of its main
 * folder alone, as its row stands for that folder. The number is a badge at the row's end where the picker has `nativeLook`, else
 * ` · {0} agents` after the context.
 */
export function locationItem(location: Placed, agents: number, hostMachineId: string, badges = false): vscode.QuickPickItem & { readonly iconPath: vscode.ThemeIcon } {
	const { icon, name, context } = placeTextOf(location, hostMachineId);
	const label = plainText(name);
	// Facade Extension's own copy of the codicon, which every editor draws (PICK-5)
	const iconPath = new vscode.ThemeIcon(`facade-${icon}`);
	if (agents === 0) {
		return { label, description: plainText(context), iconPath };
	}
	if (badges) {
		return { label, description: plainText(context), iconPath, buttons: [badgeButton(agents)] };
	}
	return { label, description: [plainText(context), agentCountText(agents)].filter(Boolean).join(' · '), iconPath };
}

/** VS Code's default badge colors, of its dark themes and its light ones. */
const BADGE_COLORS = { dark: { fill: '#616161', text: '#FFFFFF' }, light: { fill: '#CCCCCC', text: '#333333' } } as const;

/** A round badge holding `count`, as an SVG image for a dark theme or a light one. */
function badgeImage(count: number, dark: boolean): vscode.Uri {
	const { fill, text: color } = dark ? BADGE_COLORS.dark : BADGE_COLORS.light;
	const text = count > 99 ? '99+' : String(count);
	const width = text.length === 1 ? 16 : 20;
	const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><rect x="${(20 - width) / 2}" y="2" width="${width}" height="16" rx="8" fill="${fill}"/>`
		+ `<text x="10" y="13.6" text-anchor="middle" font-family="system-ui, -apple-system, 'Segoe UI', Ubuntu, sans-serif" font-size="${text.length > 2 ? 8.5 : 10.5}" font-weight="600" fill="${color}">${text}</text></svg>`;
	return vscode.Uri.parse(`data:image/svg+xml;base64,${Buffer.from(svg).toString('base64')}`);
}

/** A row's agent count as a badge button at its right end, its tooltip the count in words (PICK-8). */
export function badgeButton(count: number): vscode.QuickInputButton {
	return { iconPath: { light: badgeImage(count, false), dark: badgeImage(count, true) }, tooltip: agentCountText(count) };
}

/** The update with each row button it sends marked always visible, as the workbench's own badges and pins are. */
function withVisibleButtons(properties: unknown): unknown {
	const items: unknown = (properties as { readonly items?: unknown } | null | undefined)?.items;
	if (!Array.isArray(items)) {
		return properties;
	}
	return {
		...properties as object,
		items: items.map((item: { readonly buttons?: unknown }) => Array.isArray(item?.buttons)
			? { ...item, buttons: item.buttons.map((button: object) => ({ ...button, alwaysVisible: true })) }
			: item)
	};
}

/**
 * Asks the workbench for the look of Source Control Graph's reference picker (PICK-8): no select-all box beside the
 * search, and every row button shown without a hover, so that a row's count can be its badge. The extension API has neither option.
 * This is the extension's one use of VS Code internals (PICK-8): the extension host sends the workbench what its Quick Pick's
 * internal `update` is given, and the workbench sets each property as it is. Call it before the picker's items are set. Answers whether
 * it could ask; where it could not, the counts stay in the rows' descriptions.
 */
export function nativeLook<T extends vscode.QuickPickItem>(picker: vscode.QuickPick<T>): boolean {
	const update: unknown = Reflect.get(picker, 'update');
	if (typeof update !== 'function') {
		return false;
	}
	try {
		update.call(picker, { hideCheckAll: true });
		return Reflect.set(picker, 'update', function (this: unknown, properties: unknown) {
			return update.call(this, withVisibleButtons(properties));
		});
	} catch {
		return false;
	}
}

/** Whether two paths of `machine` are one folder: this machine's in its file system's letter case. */
function samePlace(machine: string, a: string, b: string, hostMachineId: string): boolean {
	return machine === hostMachineId ? isEqualPath(a, b) : a === b;
}

/**
 * One machine's locations in the pickers' order (PICK-4): the repositories by name, each followed at once by its own
 * worktrees by name; then the plain folders by name; the home folder last. A worktree whose repository is not listed goes by its
 * repository's name among the repositories.
 */
function inPickerOrder<T extends { readonly location: Placed }>(rows: readonly T[], hostMachineId: string): T[] {
	const named = rows.map(row => ({ row, name: placeTextOf(row.location, hostMachineId).name, path: row.location.path }));
	type Named = typeof named[number];
	// By name; equal names by their path, so by their parent folders
	const byName = (a: { readonly name: string; readonly path: string }, b: { readonly name: string; readonly path: string }) =>
		a.name.localeCompare(b.name) || a.path.localeCompare(b.path);
	const leads = (main: Named, worktree: Named) => worktree.row.location.mainPath !== undefined
		&& samePlace(main.row.location.machine, main.path, worktree.row.location.mainPath, hostMachineId);
	const worktrees = named.filter(each => each.row.location.kind === 'worktree');
	const leaders = named.filter(each => each.row.location.kind === 'main' || worktrees.some(worktree => leads(each, worktree)));
	const groups = leaders.map(leader => ({
		name: leader.name, path: leader.path, rows: [leader, ...worktrees.filter(worktree => leads(leader, worktree)).sort(byName)]
	}));
	const led = new Set(groups.flatMap(group => group.rows));
	const unled = new Map<string, Named[]>();
	for (const worktree of worktrees.filter(each => !led.has(each))) {
		const key = worktree.row.location.mainPath ?? worktree.row.location.repository ?? worktree.name;
		unled.set(key, [...unled.get(key) ?? [], worktree]);
	}
	groups.push(...[...unled.values()].map(rows => ({
		name: rows[0].row.location.repository ?? rows[0].name, path: rows[0].row.location.mainPath ?? rows[0].path, rows: rows.sort(byName)
	})));
	groups.sort(byName);
	const rest = named.filter(each => !led.has(each) && each.row.location.kind !== 'worktree');
	const home = rest.filter(each => each.row.location.kind === 'folder' && each.row.location.machine === hostMachineId && isEqualPath(each.path, os.homedir()));
	const folders = rest.filter(each => !home.includes(each)).sort(byName);
	return [...groups.flatMap(group => group.rows), ...folders, ...home].map(each => each.row);
}

/** Groups by machine, with this machine first, each machine's locations in the pickers' order. */
export function byMachine<T extends { readonly location: Placed }>(rows: readonly T[], hostMachineId: string,
	machineName: (machine: string) => string | undefined, separators?: Map<string, vscode.QuickPickItem>): (T | vscode.QuickPickItem)[] {
	const grouped = new Map<string, T[]>();
	for (const row of rows) {
		const group = grouped.get(row.location.machine) ?? [];
		group.push(row);
		grouped.set(row.location.machine, group);
	}
	const groups = [...grouped].map(([machine, locations]) => ({
		machine, locations,
		name: machineName(machine) || (machine === hostMachineId ? '' : machine)
	}));
	groups.sort((a, b) => Number(b.machine === hostMachineId) - Number(a.machine === hostMachineId) || a.name.localeCompare(b.name));
	return groups.flatMap(({ machine, name, locations }): (T | vscode.QuickPickItem)[] => {
		const separator: vscode.QuickPickItem = separators?.get(machine) ?? {
			kind: vscode.QuickPickItemKind.Separator,
			label: machine === hostMachineId
				? vscode.l10n.t("{0} · Local", plainText(name) || vscode.l10n.t("This machine"))
				: plainText(name)
		};
		separators?.set(machine, separator);
		return [separator, ...inPickerOrder(locations, hostMachineId)];
	});
}
