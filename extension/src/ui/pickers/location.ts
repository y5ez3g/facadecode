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

/** PICK-26, PICK-47: the glyph identifies the machine's role, the description gives its state. */
export function machineIcon(role: 'local' | 'remote'): vscode.ThemeIcon {
	return new vscode.ThemeIcon(role === 'local' ? 'device-desktop' : 'globe');
}

/** Names a location using its own machine's path conventions (PICK-5). */
export function placeTextOf(location: Placed, hostMachineId: string): PlaceText {
	if (location.machine === hostMachineId) {
		return placeText(location, os.homedir(), process.platform === 'win32');
	}
	return placeText(location, '', /^(?:[a-z]:[\\/]|[\\/]{2})/i.test(location.path));
}

/** PICK-5, PICK-6, PICK-28: a project total or an individual checkout's count, as a badge or in the description. */
export function locationItem(location: Placed, agents: number, hostMachineId: string, badges = false, worktreeList = false): vscode.QuickPickItem & { readonly iconPath: vscode.ThemeIcon } {
	const { icon, name, context } = placeTextOf(location, hostMachineId);
	const description = plainText(worktreeList && location.kind === 'worktree'
		? placeTextOf({ ...location, kind: 'folder' }, hostMachineId).context
		: worktreeList && location.kind === 'main' ? [context, vscode.l10n.t("Main worktree")].filter(Boolean).join(' · ') : context);
	const label = plainText(name);
	// Facade Extension's own copy of the codicon, which every editor draws (PICK-5)
	const iconPath = new vscode.ThemeIcon(`facade-${icon}`);
	if (agents === 0) {
		return { label, description, iconPath };
	}
	if (badges) {
		return { label, description, iconPath, buttons: [badgeButton(agents)] };
	}
	return { label, description: [description, agentCountText(agents)].filter(Boolean).join(' · '), iconPath };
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

interface ProjectRow {
	readonly location: Placed;
	readonly count: number;
	readonly rank?: number;
}

/** PICK-4, PICK-6, PICK-24: one project and one count per machine and main folder in both pickers. */
export function projectRows(rows: readonly ProjectRow[], host: string): ProjectRow[] {
	const projects = rows.filter(row => !row.location.mainPath).map(row => ({ ...row }));
	for (const { location, count, rank } of rows) {
		const { machine, mainPath } = location;
		if (!mainPath) { continue; }
		const main = projects.find(row => row.location.machine === machine && samePlace(machine, row.location.path, mainPath, host));
		if (main) {
			main.count += count;
			if (main.location.kind === 'folder') { main.location = { ...main.location, kind: 'main' }; }
		} else {
			projects.push({ location: { machine, path: mainPath, label: mainPath, kind: 'main' }, count, rank });
		}
	}
	return projects;
}

/** PICK-4: a saved slot first, then folder name and path, independent of folder kind. */
function inPickerOrder<T extends ProjectRow>(rows: readonly T[], host: string): T[] {
	const named = rows.map(row => ({ row, name: placeTextOf(row.location, host).name, path: row.location.path }));
	const rank = (row: T) => row.rank ?? Number.MAX_SAFE_INTEGER;
	return named.sort((a, b) => rank(a.row) - rank(b.row) || a.name.localeCompare(b.name) || a.path.localeCompare(b.path))
		.map(each => each.row);
}

/** Groups by machine, with this machine first, each machine's projects in panel order. */
export function byMachine<T extends ProjectRow>(rows: readonly T[], hostMachineId: string,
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
