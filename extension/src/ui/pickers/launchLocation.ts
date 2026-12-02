/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// New Agent's Location step and New Location's steps (LIFECYCLE-1.3): every location shown is one Facade Framework read.

import * as vscode from 'vscode';
import { clauseOf, messageOf } from '../../base/errors';
import { isEqualPath } from '../../base/files';
import type { MachineInfo } from '../../base/frameworkProtocol';
import type { FolderRead, HumanPort, LocationCatalog, MachineLocation } from '../../core/ports';
import { plainText } from '../presentation';
import { byMachine, locationItem } from './location';
import { BACK, Flow } from './stepping';

/** Where New Agent starts its agent: a location, or a worktree to make from it on `branch` (WORKTREES-5.1). */
export interface LaunchTarget {
	readonly location: MachineLocation;
	readonly branch?: string;
	/** The repository's name, which a worktree to make is said to come from. */
	readonly repository?: string;
}

export interface LaunchLocationDeps {
	readonly locations: LocationCatalog;
	readonly hostMachineId: () => string;
	readonly machines: () => readonly MachineInfo[];
	readonly agentFolders: () => readonly { readonly machine: string; readonly folder: string }[];
	readonly human: Pick<HumanPort, 'error'>;
}

/** The states of a remote machine Facade Framework can connect to or wake (LIFECYCLE-1.3). */
const REACHABLE: readonly MachineInfo['state'][] = ['online', 'connecting', 'disconnected', 'sleeping'];

/** Whether a start can reach `machine`: this one, or one Facade Framework can connect to or wake. */
export function isReachable(deps: Pick<LaunchLocationDeps, 'hostMachineId' | 'machines'>, machine: string): boolean {
	return machine === deps.hostMachineId() || deps.machines().some(each => each.machine_id === machine && REACHABLE.includes(each.state));
}

/** A machine's name; this one's `This machine` where Facade Framework reports none. */
export function machineNameOf(deps: Pick<LaunchLocationDeps, 'hostMachineId' | 'machines'>, machine: string): string {
	const name = deps.machines().find(each => each.machine_id === machine)?.name;
	return name || (machine === deps.hostMachineId() ? vscode.l10n.t("This machine") : machine);
}

function stateText(state: MachineInfo['state']): string {
	switch (state) {
		case 'online': return vscode.l10n.t("Online");
		case 'connecting': return vscode.l10n.t("Connecting");
		case 'disconnected': return vscode.l10n.t("Disconnected");
		default: return vscode.l10n.t("Sleeping");
	}
}

type LocationRow = vscode.QuickPickItem & { readonly location?: MachineLocation; readonly does?: 'new' };

/** Drafts kept while the person goes back and forth: a path per machine, a branch per folder. */
interface Drafts {
	readonly paths: Map<string, string>;
	readonly branches: Map<string, string>;
}

/**
 * `New Agent · Location` (LIFECYCLE-1.3), after the workspace's folders and the agents' folders have been read again: a failed read says
 * so and leaves New Agent as it was. Answers the location chosen, `BACK`, or none where the person ended the flow.
 */
export async function chooseLocation(deps: LaunchLocationDeps, flow: Flow, current: LaunchTarget): Promise<LaunchTarget | typeof BACK | undefined> {
	try {
		const read = await flow.checking(async () => {
			await deps.locations.refresh(deps.agentFolders());
			return true;
		});
		if (!read) { return undefined; }
	} catch (error) {
		deps.human.error(vscode.l10n.t("Could not read locations: {0}.", clauseOf(messageOf(error))), {});
		return BACK;
	}
	const host = deps.hostMachineId();
	const same = (a: MachineLocation, machine: string, folder: string) =>
		a.machine === machine && (machine === host ? isEqualPath(a.path, folder) : a.path === folder);
	const rows = (): LocationRow[] => {
		const agents = deps.agentFolders();
		const listed: MachineLocation[] = [];
		const add = (location: MachineLocation) => {
			if (!listed.some(each => same(each, location.machine, location.path))) { listed.push(location); }
		};
		deps.locations.workspaceLocations().forEach(add);
		agents.forEach(({ machine, folder }) => add(deps.locations.placeOf(machine, folder)));
		add(current.location);
		const items = listed.map(location => ({
			...locationItem(location, agents.filter(agent => same(location, agent.machine, agent.folder)).length, host), location
		}));
		return [
			...byMachine(items, host, machine => deps.machines().find(each => each.machine_id === machine)?.name),
			{ label: vscode.l10n.t("Options"), kind: vscode.QuickPickItemKind.Separator },
			{ label: vscode.l10n.t("New Location..."), iconPath: new vscode.ThemeIcon('add'), does: 'new' }
		];
	};
	const drafts: Drafts = { paths: new Map(), branches: new Map() };
	let at: MachineLocation | 'new' = current.location;
	const activeOf = (items: readonly LocationRow[]) => at === 'new'
		? items.find(item => item.does === 'new')
		: items.find(item => item.location && same(item.location, (at as MachineLocation).machine, (at as MachineLocation).path));
	for (;;) {
		const items = rows();
		const picked = await flow.pick<LocationRow>({
			title: vscode.l10n.t("New Agent · Location"), placeholder: vscode.l10n.t("Select a location"), items, active: activeOf(items),
			back: true, matchOnDescription: true, accepts: row => row.location !== undefined || row.does !== undefined,
			// The rows follow the catalog as it is read again, the cursor staying on its row (LIFECYCLE-1.3)
			live: picker => deps.locations.onDidChange(() => {
				const focused = picker.activeItems[0];
				if (focused) { at = focused.location ?? 'new'; }
				const next = rows();
				picker.items = next;
				const active = activeOf(next);
				if (active) { picker.activeItems = [active]; }
			})
		});
		if (!picked || picked === BACK) { return picked; }
		if (picked.item.location) { return { location: picked.item.location }; }
		at = 'new';
		const made = await newLocation(deps, flow, current, drafts);
		if (made !== BACK) { return made; }
	}
}

/** New Location's steps: the machine where more than this one can be reached, the folder, and a branch where it is in Git. */
async function newLocation(deps: LaunchLocationDeps, flow: Flow, current: LaunchTarget, drafts: Drafts): Promise<LaunchTarget | typeof BACK | undefined> {
	const host = deps.hostMachineId();
	const remotes = deps.machines().filter(machine => machine.machine_id !== host && REACHABLE.includes(machine.state));
	let machine = current.location.machine;
	for (;;) {
		if (remotes.length) {
			const picked = await pickMachine(deps, flow, remotes, machine);
			if (picked === undefined || picked === BACK) { return picked; }
			machine = picked;
		} else {
			machine = host;
		}
		const target = await folderOn(deps, flow, machine, current, drafts);
		if (target !== BACK || !remotes.length) { return target; }
	}
}

function pickMachine(deps: LaunchLocationDeps, flow: Flow, remotes: readonly MachineInfo[], at: string): Promise<string | typeof BACK | undefined> {
	const host = deps.hostMachineId();
	const items = [
		{ label: vscode.l10n.t("{0} · Local", plainText(machineNameOf(deps, host))), iconPath: new vscode.ThemeIcon('device-desktop'), machine: host },
		...remotes.map(machine => ({
			label: plainText(machine.name), iconPath: new vscode.ThemeIcon('globe'), machine: machine.machine_id,
			description: [...machine.selector === machine.name ? [] : [plainText(machine.selector)], stateText(machine.state)].join(' · ')
		}))
	];
	return flow.pick({
		title: vscode.l10n.t("New Location · Machine"), placeholder: vscode.l10n.t("Select a machine"), items,
		active: items.find(item => item.machine === at), back: true, matchOnDescription: true
	}).then(picked => picked && picked !== BACK ? picked.item.machine : picked);
}

/** The folder on `machine`, read by Facade Framework, then its branch where it is in a Git repository. */
async function folderOn(deps: LaunchLocationDeps, flow: Flow, machine: string, current: LaunchTarget, drafts: Drafts): Promise<LaunchTarget | typeof BACK | undefined> {
	for (;;) {
		const read = machine === deps.hostMachineId() ? await localFolder(deps, flow, current) : await remoteFolder(deps, flow, machine, drafts);
		if (!read || read === BACK) { return read; }
		if (read.repository === undefined) { return { location: read.location }; }
		const key = JSON.stringify([machine, read.location.path]);
		const branch = await flow.text({
			title: vscode.l10n.t("New Location · Worktree"), value: drafts.branches.get(key) ?? '', back: true,
			placeholder: vscode.l10n.t("Enter a branch for a new worktree, or leave blank to use {0}", read.repository),
			validate: value => { drafts.branches.set(key, value); return undefined; }
		});
		if (branch === undefined) { return undefined; }
		if (branch === BACK) { continue; }
		return branch.trim() ? { location: read.location, branch: branch.trim(), repository: read.repository } : { location: read.location };
	}
}

/** This machine's folder dialog, at the current location's folder; the picker hidden while it shows. Cancel goes back. */
async function localFolder(deps: LaunchLocationDeps, flow: Flow, current: LaunchTarget): Promise<FolderRead | typeof BACK> {
	const host = deps.hostMachineId();
	const chosen = await flow.aside(() => vscode.window.showOpenDialog({
		title: vscode.l10n.t("New Location"), openLabel: vscode.l10n.t("Select Folder"),
		canSelectFiles: false, canSelectFolders: true, canSelectMany: false,
		...current.location.machine === host ? { defaultUri: vscode.Uri.file(current.location.path) } : {}
	}));
	const folder = chosen?.[0]?.fsPath;
	if (folder === undefined) { return BACK; }
	try {
		return await deps.locations.readFolder(host, folder);
	} catch (error) {
		deps.human.error(vscode.l10n.t("Could not read locations: {0}.", clauseOf(messageOf(error))), {});
		return BACK;
	}
}

/** Another machine's path, typed: Facade Framework reads it on that machine before it goes on. */
async function remoteFolder(deps: LaunchLocationDeps, flow: Flow, machine: string, drafts: Drafts): Promise<FolderRead | typeof BACK | undefined> {
	const reads = new Map<string, FolderRead>();
	const typed = await flow.text({
		title: vscode.l10n.t("{0} · {1}", vscode.l10n.t("New Location · Path"), plainText(machineNameOf(deps, machine))),
		value: drafts.paths.get(machine) ?? '', placeholder: vscode.l10n.t("Enter a path"), back: true, pristine: true,
		validate: value => {
			drafts.paths.set(machine, value);
			if (!value.trim()) { return vscode.l10n.t("Enter a path"); }
			return value.startsWith('/') || /^[a-z]:[\\/]|^[\\/]{2}[^\\/]+[\\/][^\\/]/i.test(value) ? undefined : vscode.l10n.t("Enter an absolute path");
		},
		check: async value => {
			try {
				reads.set(value, await deps.locations.readFolder(machine, value));
				return {};
			} catch {
				return { problem: vscode.l10n.t("Could not read folder {0}", value) };
			}
		}
	});
	return typeof typed === 'string' ? reads.get(typed)! : typed;
}
