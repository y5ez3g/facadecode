/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as os from 'os';
import * as path from 'path';
import * as vscode from 'vscode';
import { homeRelative } from '../../base/files';
import { isJsonObject } from '../../base/json';
import { placeKindOf } from '../../core/locations/catalog';
import { placeText, type PlaceText } from '../../core/names';
import type { Catalog, Location, LocationPort, MachineLocation, WorkspaceFolderInfo } from '../../core/ports';
import { agentCountText, plainText } from '../presentation';
import { BACK, Flow } from './stepping';

type Placed = MachineLocation;

/** Names a location using its own machine's path conventions (WORKTREES-1.2). */
export function placeTextOf(location: Placed, hostMachineId: string): PlaceText {
	if (location.machine === hostMachineId) {
		return placeText(location, os.homedir(), process.platform === 'win32');
	}
	return placeText(location, '', /^(?:[a-z]:[\\/]|[\\/]{2})/i.test(location.path));
}

/**
 * A location's icon, name, context, and agent count where there are agents (PANEL-2.3, LIFECYCLE-1.3): a badge at the row's end where
 * the picker has `nativeLook`, else ` · {0} agents` after the context.
 */
export function locationItem(location: Placed, agents: number, hostMachineId: string, badges = false): vscode.QuickPickItem & { readonly iconPath: vscode.ThemeIcon } {
	const { icon, name, context } = placeTextOf(location, hostMachineId);
	const label = plainText(name);
	const iconPath = new vscode.ThemeIcon(icon);
	if (agents > 0 && badges) {
		return { label, description: plainText(context), iconPath, buttons: [badgeButton(agents)] };
	}
	const description = agents > 0 ? [plainText(context), agentCountText(agents)].filter(Boolean).join(' · ') : plainText(context);
	return { label, description, iconPath };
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

/** A row's agent count as a badge button at its right end, its tooltip the count in words (PANEL-2.3, LIFECYCLE-1.3). */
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
 * Asks the workbench for the look of Source Control Graph's reference picker (PANEL-2.3, LIFECYCLE-1.3): no select-all box beside the
 * search, and every row button shown without a hover, so that a row's count can be its badge. The extension API has neither option.
 * This is the extension's one use of VS Code internals (ARCHITECTURE-1.2): the extension host sends the workbench what its Quick Pick's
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

/** Groups by machine, with this machine first, and orders each repository before its worktrees. */
export function byMachine<T extends { readonly location: Placed }>(rows: readonly T[], hostMachineId: string,
	machineName: (machine: string) => string | undefined): (T | vscode.QuickPickItem)[] {
	const grouped = new Map<string, T[]>();
	for (const row of rows) {
		const group = grouped.get(row.location.machine) ?? [];
		group.push(row);
		grouped.set(row.location.machine, group);
	}
	const groups = [...grouped].map(([machine, locations]) => ({
		machine, locations,
		name: machineName(machine) || (machine === hostMachineId ? vscode.l10n.t("This machine") : machine)
	}));
	groups.sort((a, b) => Number(b.machine === hostMachineId) - Number(a.machine === hostMachineId) || a.name.localeCompare(b.name));
	return groups.flatMap(({ machine, name, locations }): (T | vscode.QuickPickItem)[] => {
		const separator: vscode.QuickPickItem = {
			kind: vscode.QuickPickItemKind.Separator,
			label: machine === hostMachineId ? vscode.l10n.t("{0} · Local", plainText(name)) : plainText(name)
		};
		const ordered = locations.map(row => {
			const { name } = placeTextOf(row.location, hostMachineId);
			const { kind, repository } = row.location;
			return { row, name, group: repository ?? name, order: kind === 'main' ? 0 : kind === 'worktree' ? 1 : 2 };
		});
		ordered.sort((a, b) => a.group.localeCompare(b.group) || a.order - b.order || a.name.localeCompare(b.name));
		return [separator, ...ordered.map(({ row }) => row)];
	});
}

/**
 * The environment a location runs in, as the New Agent picker and a card's details say it beside the location (LIFECYCLE-1.1):
 * as VS Code's remote indicator names it. `authority` is the window's remote authority, which only the local window component
 * sees: the workspace extension host has its folders as `file:` URIs.
 */
export function environmentLabel(environment: string, authority?: string): string {
	if (environment === 'local') {
		return vscode.l10n.t("Local");
	}
	const [kind, ...rest] = (authority || environment).split('+');
	const name = hostOf(rest.join('+'));
	switch (kind) {
		// {0} is the remote host's name
		case 'ssh-remote': return name ? vscode.l10n.t("SSH: {0}", name) : 'SSH';
		// {0} is the WSL distribution's name
		case 'wsl': return name ? vscode.l10n.t("WSL: {0}", name) : 'WSL';
		case 'dev-container':
		case 'attached-container': return vscode.l10n.t("Dev Container");
		default: return kind;
	}
}

/** The host a remote authority names: plain, or hex-encoded JSON with its `hostName`, as Remote - SSH writes one it cannot spell. */
function hostOf(encoded: string): string {
	if (encoded.length % 2 === 0 && /^[0-9a-f]+$/i.test(encoded)) {
		try {
			const value: unknown = JSON.parse(Buffer.from(encoded, 'hex').toString('utf8'));
			if (isJsonObject(value) && typeof value.hostName === 'string' && value.hostName) {
				return value.hostName;
			}
		} catch {
			// A plain name made of hex digits
		}
	}
	try {
		return decodeURIComponent(encoded);
	} catch {
		return encoded;
	}
}

/** A location's icon: a folder - a plain one, or one opened inside a checkout - a repository's main checkout, or another worktree. */
export function locationIcon(location: Location): vscode.ThemeIcon {
	return new vscode.ThemeIcon(placeKindOf(location));
}

export function addFolderItem(): vscode.QuickPickItem & { readonly add: true } {
	return { label: vscode.l10n.t("Add Folder to Workspace..."), iconPath: new vscode.ThemeIcon('add'), add: true };
}

export function removeFolderButton(): vscode.QuickInputButton {
	return { iconPath: new vscode.ThemeIcon('close'), tooltip: vscode.l10n.t("Remove Folder from Workspace") };
}

/** The locations of a workspace folder, in the catalog's order (WORKTREES-1.2): every one associated with it. */
export function locationsIn(catalog: Catalog, folder: WorkspaceFolderInfo): Location[] {
	// A folder inside one of them is none of their own (WORKTREES-1.2)
	return catalog.locations.filter(location => !location.within && location.folders.some(each => each.uri === folder.uri));
}

/** A workspace folder's icon: that of the location it opened - a plain folder, a repository's main checkout or another worktree. */
export function folderIconOf(catalog: Catalog, folder: WorkspaceFolderInfo): vscode.ThemeIcon {
	const opened = locationsIn(catalog, folder).find(location => location.opened && location.uri === folder.uri);
	return opened ? locationIcon(opened) : new vscode.ThemeIcon('folder');
}

/**
 * `locations` of `folder` in the order its steps list them: the main checkout first, then the folder's opened location; the
 * catalog's order and launch defaults stay intact (WORKTREES-1.2).
 */
export function inStepOrder(locations: readonly Location[], folder: WorkspaceFolderInfo): Location[] {
	const rank = (location: Location) => location.isMain ? 0 : location.uri === folder.uri ? 1 : 2;
	return [...locations].sort((a, b) => rank(a) - rank(b));
}

/** A location's row in a step: its label, its path from the home folder beside it - searched too - and its icon. */
export function locationRow(location: Location): vscode.QuickPickItem & { readonly location: Location } {
	return { label: plainText(location.label), description: plainText(homeRelative(location.path)), iconPath: locationIcon(location), location };
}

/** A workspace folder's row, as VS Code lists recent folders: its name, then the folder that holds it, the home folder as ~. */
export function folderRow(catalog: Catalog, folder: WorkspaceFolderInfo): vscode.QuickPickItem & { readonly folder: WorkspaceFolderInfo } {
	return { label: plainText(folder.name), description: plainText(homeRelative(path.dirname(folder.path))), iconPath: folderIconOf(catalog, folder), folder };
}

/** What a step that follows the catalog shows and where it starts, by the key `keyOf` gives each item. */
export interface CatalogStepOptions<T extends vscode.QuickPickItem> {
	readonly title: string;
	readonly placeholderOf: (catalog: Catalog) => string;
	readonly itemsOf: (catalog: Catalog) => T[];
	readonly keyOf: (item: T) => string | undefined;
	/** Where the step opens. */
	readonly at?: string;
	/** Where it is once the item under the cursor is gone: none keeps the editor's own choice. */
	readonly atOf?: (catalog: Catalog) => string;
	readonly back: boolean;
	readonly matchOnDescription?: boolean;
}

/**
 * One step that follows the catalog (WORKTREES-1.3): busy while the locations are first read, its items and hint read again as they
 * change - the item under the cursor staying under it where it still is, else at `atOf`'s.
 */
export async function catalogStep<T extends vscode.QuickPickItem>(flow: Flow, locations: Pick<LocationPort, 'snapshot' | 'onDidChange'>, options: CatalogStepOptions<T>): Promise<T | typeof BACK | undefined> {
	const catalog = locations.snapshot();
	const items = options.itemsOf(catalog);
	const picked = await flow.pick<T>({
		title: options.title,
		placeholder: options.placeholderOf(catalog),
		items,
		active: items.find(item => options.at !== undefined && options.keyOf(item) === options.at),
		back: options.back,
		busy: catalog.pending,
		matchOnDescription: options.matchOnDescription ?? false,
		live: picker => locations.onDidChange(() => {
			const active = picker.activeItems.at(0);
			const now = locations.snapshot();
			const next = options.itemsOf(now);
			const still = active && next.find(item => options.keyOf(item) === options.keyOf(active));
			picker.items = next;
			picker.placeholder = options.placeholderOf(now);
			picker.busy = now.pending;
			if (options.atOf) {
				const at = still ? options.keyOf(still) : options.atOf(now);
				picker.activeItems = next.filter(item => options.keyOf(item) === at);
			} else if (still) {
				picker.activeItems = [still];
			}
		})
	});
	return picked === undefined || picked === BACK ? picked : picked.item;
}

/** How long a change of the workspace folders is waited for: the editor makes it after it is asked to. */
const FOLDERS_CHANGE_MS = 10_000;

/** Whether the person confirmed `message` with `action`, asked in a modal warning: anything else is no (LIFECYCLE-1.3). */
async function confirmed(message: string, action: string, detail?: string): Promise<boolean> {
	return await vscode.window.showWarningMessage(message, { modal: true, ...(detail ? { detail } : {}) }, action) === action;
}

/** The editor's own Add Folder to Workspace... (LIFECYCLE-1.3): its folder dialog, and the folders chosen appended to the workspace. */
const ADD_FOLDER_COMMAND = 'workbench.action.addRootFolder';

/**
 * Add Folder to Workspace... (LIFECYCLE-1.3): the editor's own command, whose dialog and title are the editor's. Answers the first folder it
 * added, once the catalog has what it added; none where it added none - the dialog cancelled, or only folders open already chosen.
 */
export async function addFolder(locations: Pick<LocationPort, 'snapshot' | 'onDidChange'>): Promise<WorkspaceFolderInfo | undefined> {
	const open = () => (vscode.workspace.workspaceFolders ?? []).map(each => each.uri.toString());
	const before = new Set(open());
	await vscode.commands.executeCommand(ADD_FOLDER_COMMAND);
	const added = open().filter(uri => !before.has(uri));
	if (!added.length) {
		return undefined;
	}
	await foldersSettled(locations, folders => added.every(uri => folders.some(each => each.uri === uri)));
	return locations.snapshot().folders.find(each => each.uri === added[0]);
}

/** Asks to remove the editor's folder entry and waits for the editor to apply it (RULES-6.5). */
export async function removeWorkspaceFolder(locations: Pick<LocationPort, 'snapshot' | 'onDidChange'>, folder: WorkspaceFolderInfo, detail?: string): Promise<void> {
	// {0} is the workspace folder's name
	if (!await confirmed(vscode.l10n.t("Remove \"{0}\" from this workspace? Files stay on disk.", folder.name), vscode.l10n.t("Remove"), detail)) {
		return;
	}
	// Where it is now: the folders may have changed while the person was asked
	const folders = locations.snapshot().folders;
	const at = folders.find(each => each.uri === folder.uri);
	if (!at || folders.length < 2) {
		return;
	}
	if (!vscode.workspace.updateWorkspaceFolders(at.index, 1)) {
		throw new Error(`The editor did not remove ${folder.path} from the workspace`);
	}
	await foldersSettled(locations, left => !left.some(each => each.uri === folder.uri));
}

/** Resolves once the catalog's workspace folders are as `settled` says, or after {@link FOLDERS_CHANGE_MS}. */
function foldersSettled(locations: Pick<LocationPort, 'snapshot' | 'onDidChange'>, settled: (folders: readonly WorkspaceFolderInfo[]) => boolean): Promise<void> {
	return new Promise(resolve => {
		if (settled(locations.snapshot().folders)) {
			resolve();
			return;
		}
		const done = () => {
			clearTimeout(timer);
			listening.dispose();
			resolve();
		};
		const timer = setTimeout(done, FOLDERS_CHANGE_MS);
		const listening = locations.onDidChange(() => {
			if (settled(locations.snapshot().folders)) {
				done();
			}
		});
	});
}
