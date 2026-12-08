/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// New Agent's Location and New Location steps (PICK-24 to PICK-28).

import * as vscode from 'vscode';
import { clauseOf, messageOf } from '../../base/errors';
import { isEqualPath } from '../../base/files';
import type { MachineInfo } from '../../base/frameworkProtocol';
import { leadingRepository } from '../../core/names';
import type { FolderRead, HumanPort, LocationCatalog, MachineLocation } from '../../core/ports';
import { nextStepOf, withNextStep } from '../failures';
import { inDevin, plainText } from '../presentation';
import { byMachine, locationItem, nativeLook } from './location';
import { BACK, Flow, pickLoaded } from './stepping';

/** Where New Agent starts its agent: a location, or a worktree to make from it on `branch` (PICK-28). */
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
	readonly log: (message: string) => void;
	readonly human: Pick<HumanPort, 'error'>;
}

/** A machine's name; this one's `This machine` where Facade Framework reports none. */
export function machineNameOf(deps: Pick<LaunchLocationDeps, 'hostMachineId' | 'machines'>, machine: string): string {
	const name = deps.machines().find(each => each.machine_id === machine)?.name;
	return name || (machine === deps.hostMachineId() ? vscode.l10n.t("This machine") : machine);
}

function stateText(state: MachineInfo['state']): string {
	switch (state) {
		case 'online': return vscode.l10n.t("Online");
		case 'connecting': return vscode.l10n.t("Connecting…");
		case 'disconnected': return vscode.l10n.t("Disconnected");
		case 'unreachable': return vscode.l10n.t("Unavailable");
		case 'ssh_interaction_required': return vscode.l10n.t("Sign-in required");
		default: return vscode.l10n.t("Sleeping");
	}
}

type LocationRow = vscode.QuickPickItem & { readonly location?: MachineLocation; readonly does?: 'new' };
type PlaceRow = LocationRow & { readonly location: MachineLocation };

/** Drafts kept while the person goes back and forth: a path per machine, a branch per folder. */
interface Drafts {
	readonly paths: Map<string, string>;
	readonly branches: Map<string, string>;
}

/**
 * PICK-24, PICK-25, PICK-55: show known locations while the shared workspace read finds new ones.
 */
export async function chooseLocation(deps: LaunchLocationDeps, flow: Flow, current: LaunchTarget): Promise<LaunchTarget | typeof BACK | undefined> {
	const host = deps.hostMachineId();
	const same = (a: MachineLocation, machine: string, folder: string) =>
		a.machine === machine && (machine === host ? isEqualPath(a.path, folder) : a.path === folder);
	const notifyError = (error: unknown) => deps.log(`Could not refresh locations: ${messageOf(error)}`);
	const drafts: Drafts = { paths: new Map(), branches: new Map() };
	let atNewLocation = false;
	for (;;) {
		const agents = deps.agentFolders();
		const machines = deps.machines();
		const places: PlaceRow[] = [];
		const separators = new Map<string, vscode.QuickPickItem>();
		let badges = false;
		const add = (location: MachineLocation) => {
			if (!places.some(each => same(each.location, location.machine, location.path))) {
				const count = agents.filter(agent => same(location, agent.machine, agent.folder)).length;
				places.push({ ...locationItem(location, count, host, badges), location });
			}
		};
		const addRepositories = () => {
			for (const { location } of [...places]) {
				const main = leadingRepository(location, (machine, folder) => deps.locations.placeOf(machine, folder));
				if (main) { add(main); }
			}
		};
		const options: LocationRow[] = [
			{ label: vscode.l10n.t("Options"), kind: vscode.QuickPickItemKind.Separator },
			{ label: vscode.l10n.t("New Location..."), iconPath: new vscode.ThemeIcon('add'), does: 'new' }
		];
		const ordered = (): LocationRow[] => [
			...byMachine(places, host, machine => machines.find(each => each.machine_id === machine)?.name, separators), ...options
		];
		const fill = () => {
			places.length = 0;
			deps.locations.workspaceLocations().forEach(add);
			agents.forEach(({ machine, folder }) => add(deps.locations.placeOf(machine, folder)));
			add(deps.locations.locationAt(current.location.machine, current.location.path) ?? current.location);
			addRepositories();
		};
		const picked = await pickLoaded<LocationRow>(flow, { notifyError }, {
			title: vscode.l10n.t("New Agent · Location"), placeholder: vscode.l10n.t("Select where the agent will run"),
			back: true, accepts: row => row.location !== undefined || row.does !== undefined, staysOnFailure: true,
			initial: picker => {
				// PICK-57: in Devin a row's buttons show only under the pointer, so its counts are words
				badges = nativeLook(picker) && !inDevin();
				fill();
				const active = atNewLocation ? options[1] : places.find(row => same(row.location, current.location.machine, current.location.path));
				return { items: ordered(), active };
			},
			key: row => row.location ? JSON.stringify([row.location.machine, row.location.path]) : row.does,
			load: async () => {
				await deps.locations.refresh(places.map(({ location }) => ({ machine: location.machine, folder: location.path }))).catch(notifyError);
				fill();
				return { items: ordered() };
			}
		});
		if (!picked || picked === BACK) { return picked; }
		if (picked.item.location) { return { location: picked.item.location }; }
		atNewLocation = true;
		const made = await newLocation(deps, flow, current, drafts);
		if (made !== BACK) { return made; }
	}
}

/**
 * New Location's steps: the machine where Facade Framework knows more than this one, the folder, and a branch where it is in Git.
 * Every machine is listed with its state: Facade Framework answers a read it cannot make there, saying why and what to run (NET-4).
 */
async function newLocation(deps: LaunchLocationDeps, flow: Flow, current: LaunchTarget, drafts: Drafts): Promise<LaunchTarget | typeof BACK | undefined> {
	const host = deps.hostMachineId();
	const remotes = deps.machines().filter(machine => machine.machine_id !== host);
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
		title: vscode.l10n.t("New Location · Machine"), placeholder: vscode.l10n.t("Select the machine where the agent will run"), items,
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
			placeholder: vscode.l10n.t("Leave blank to use {0}, or enter a branch name for a new worktree", read.repository),
			validate: value => { drafts.branches.set(key, value); return undefined; }
		});
		if (branch === undefined) { return undefined; }
		if (branch === BACK) { continue; }
		return branch.trim() ? { location: read.location, branch: branch.trim(), repository: read.repository } : { location: read.location };
	}
}

function folderFailure(error: unknown): string {
	return withNextStep(vscode.l10n.t('Facade Code could not read the selected folder: {0}.', clauseOf(messageOf(error))),
		nextStepOf(error, vscode.l10n.t('Check that the folder exists and that you have access to it.')));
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
		deps.human.error(folderFailure(error), {});
		return BACK;
	}
}

/** Another machine's path, typed: Facade Framework reads it on that machine before it goes on. */
async function remoteFolder(deps: LaunchLocationDeps, flow: Flow, machine: string, drafts: Drafts): Promise<FolderRead | typeof BACK | undefined> {
	const reads = new Map<string, FolderRead>();
	const typed = await flow.text({
		title: vscode.l10n.t("{0} · {1}", vscode.l10n.t("New Location · Path"), plainText(machineNameOf(deps, machine))),
		value: drafts.paths.get(machine) ?? '',
		placeholder: vscode.l10n.t("Enter an absolute folder path on {0}", plainText(machineNameOf(deps, machine))),
		back: true, pristine: true,
		validate: value => {
			drafts.paths.set(machine, value);
			if (!value.trim()) { return vscode.l10n.t("Enter a folder path"); }
			return value.startsWith('/') || /^[a-z]:[\\/]|^[\\/]{2}[^\\/]+[\\/][^\\/]/i.test(value) ? undefined : vscode.l10n.t("Enter an absolute folder path");
		},
		// A read that fails says Facade Framework's reason in the box: the folder it cannot read, or the machine it cannot reach
		check: async value => {
			try {
				reads.set(value, await deps.locations.readFolder(machine, value));
			} catch (error) {
				throw new Error(folderFailure(error));
			}
			return {};
		}
	});
	return typeof typed === 'string' ? reads.get(typed)! : typed;
}
