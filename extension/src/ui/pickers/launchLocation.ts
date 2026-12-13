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
import { byMachine, locationItem, machineIcon, nativeLook, placeTextOf, projectRows } from './location';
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
	readonly projectRanks: () => (location: MachineLocation) => number | undefined;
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

function samePlace(a: MachineLocation, machine: string, folder: string, host: string): boolean {
	return a.machine === machine && (machine === host ? isEqualPath(a.path, folder) : a.path === folder);
}

/** PICK-24, PICK-25: show projects immediately, then refresh their folders on their own machines. */
export async function chooseLocation(deps: LaunchLocationDeps, flow: Flow, current: LaunchTarget): Promise<LaunchTarget | typeof BACK | undefined> {
	const host = deps.hostMachineId();
	const notifyError = (error: unknown) => deps.log(`Could not refresh locations: ${messageOf(error)}`);
	const drafts: Drafts = { paths: new Map(), branches: new Map() };
	// PICK-28: a project list can omit idle worktrees. Only full folder reports can supply the next step.
	const reports = new Map<string, readonly MachineLocation[]>();
	const keyOf = (place: MachineLocation) => JSON.stringify([place.machine, place.path]);
	const remember = (checkouts: readonly MachineLocation[]) => {
		for (const place of checkouts) {
			if (place.kind === 'main') { reports.set(keyOf(place), checkouts); }
		}
	};
	let focus: MachineLocation | undefined = current.location;
	for (;;) {
		const agents = deps.agentFolders();
		const machines = deps.machines();
		const rank = deps.projectRanks();
		const separators = new Map<string, vscode.QuickPickItem>();
		const places: MachineLocation[] = [];
		const add = (location: MachineLocation) => {
			if (!places.some(each => samePlace(each, location.machine, location.path, host))) { places.push(location); }
		};
		const options: LocationRow[] = [
			{ label: vscode.l10n.t("Options"), kind: vscode.QuickPickItemKind.Separator },
			{ label: vscode.l10n.t("New Location..."), iconPath: new vscode.ThemeIcon('add'), does: 'new' }
		];
		let badges = false;
		// PICK-25: do not briefly list an unknown worktree as a separate project.
		const unresolved = new Map<string, { machine: string; folder: string }>();
		let displayed: string | undefined;
		const draw = (refreshed = false) => {
			places.length = 0;
			deps.locations.workspaceLocations().forEach(add);
			for (const { machine, folder } of agents) {
				if (!refreshed && !deps.locations.locationAt(machine, folder)) {
					unresolved.set(JSON.stringify([machine, folder]), { machine, folder });
				} else {
					add(deps.locations.placeOf(machine, folder));
				}
			}
			add(deps.locations.locationAt(current.location.machine, current.location.path) ?? current.location);
			for (const location of [...places]) {
				const main = leadingRepository(location, (machine, folder) => deps.locations.placeOf(machine, folder));
				if (main) { add(main); }
			}
			const rows = places.map(location => ({
				location, rank: rank(location), count: agents.filter(agent => samePlace(location, agent.machine, agent.folder, host)).length
			}));
			const projects = byMachine(projectRows(rows, host), host, machine => machines.find(each => each.machine_id === machine)?.name, separators);
			const signature = JSON.stringify(projects.map(row => 'location' in row
				? [keyOf(row.location), row.location.kind, row.count] : row.label));
			if (signature === displayed) { return; }
			displayed = signature;
			const items: LocationRow[] = projects.map(row => 'location' in row
				? { ...locationItem(row.location, row.count, host, badges), location: row.location } : row);
			const selected = focus;
			const at = selected && (places.find(place => samePlace(place, selected.machine, selected.path, host)) ?? selected);
			const active = at ? items.find(row => row.location && samePlace(row.location, at.machine, at.mainPath ?? at.path, host)) : options[1];
			return { items: [...items, ...options], active };
		};
		const picked = await pickLoaded<LocationRow>(flow, { notifyError }, {
			title: vscode.l10n.t("New Agent · Location"), placeholder: vscode.l10n.t("Select where the agent will run"),
			back: true, accepts: row => !!row.location || !!row.does, staysOnFailure: true,
			initial: picker => {
				badges = nativeLook(picker) && !inDevin();
				return draw()!;
			},
			key: row => row.location ? keyOf(row.location) : row.does,
			prepare: ({ location }) => {
				if (location?.kind !== 'main' || reports.has(keyOf(location))) { return; }
				return deps.locations.readFolder(location.machine, location.path).then(read => {
					if (read.checkouts) { reports.set(keyOf(location), read.checkouts); }
				}, error => deps.log(`Could not refresh worktrees: ${messageOf(error)}`));
			},
			load: async () => {
				const requested = places.map(({ machine, path }) => ({ machine, folder: path }));
				await deps.locations.refresh([...requested, ...unresolved.values()], remember).catch(notifyError);
				return draw(true);
			}
		});
		if (!picked || picked === BACK) { return picked; }
		focus = picked.item.location;
		if (focus && focus.kind !== 'main') { return { location: focus }; }
		const target = focus
			? await chooseWorktree(deps, flow, focus, current.location, drafts, reports.get(keyOf(focus)) ?? places)
			: await newLocation(deps, flow, current, drafts);
		if (target !== BACK) { return target; }
	}
}

/** PICK-28: the chosen machine supplies the checkouts. A new branch stays a draft until agent.start. */
async function chooseWorktree(deps: LaunchLocationDeps, flow: Flow, root: MachineLocation, current: MachineLocation,
	drafts: Drafts, checkouts: readonly MachineLocation[]): Promise<LaunchTarget | typeof BACK | undefined> {
	const host = deps.hostMachineId();
	const { machine, path } = root;
	const key = JSON.stringify([machine, path]);
	const repository = placeTextOf(root, host).name;
	const agents = deps.agentFolders().filter(agent => agent.machine === machine);
	const create: LocationRow = { label: vscode.l10n.t("New Worktree..."), iconPath: new vscode.ThemeIcon('add'), does: 'new' };
	let atNew = false;
	let badges = false;
	const row = (location: MachineLocation): PlaceRow => {
		const count = agents.filter(agent => samePlace(location, machine, agent.folder, host)).length;
		return { ...locationItem(location, count, host, badges, true), location };
	};
	const draw = () => {
		const linked = checkouts.filter(place => place.kind === 'worktree' && place.mainPath && samePlace(root, place.machine, place.mainPath, host))
			.map(row).sort((a, b) => a.label.localeCompare(b.label) || a.location.path.localeCompare(b.location.path));
		const main = row(root);
		const active = atNew ? create : linked.find(item => samePlace(item.location, current.machine, current.path, host)) ?? main;
		return { items: [main, ...linked, { label: vscode.l10n.t("Options"), kind: vscode.QuickPickItemKind.Separator }, create], active };
	};
	for (;;) {
		const picked = await flow.pick<LocationRow>({
			title: vscode.l10n.t("New Agent · Worktree"), placeholder: vscode.l10n.t("Select a worktree for {0}", plainText(repository)),
			back: true, matchOnDescription: true, accepts: row => !!row.location || !!row.does,
			items: picker => {
				badges = nativeLook(picker) && !inDevin();
				return draw();
			}
		});
		if (!picked || picked === BACK) { return picked; }
		if (picked.item.location) { return { location: picked.item.location }; }
		atNew = true;
		const branch = await flow.text({
			title: vscode.l10n.t("New Worktree · {0}", plainText(repository)), value: drafts.branches.get(key) ?? '', back: true, pristine: true,
			placeholder: vscode.l10n.t("Enter a name for the new branch"),
			validate: value => {
				drafts.branches.set(key, value);
				return value.trim() ? undefined : vscode.l10n.t("Enter a name for the new branch");
			}
		});
		if (branch === undefined) { return undefined; }
		if (branch !== BACK) { return { location: root, branch: branch.trim(), repository }; }
	}
}

/**
 * New Location's steps: the machine where Facade Framework knows more than this one, the folder, and its worktrees for a repository.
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
		{ label: vscode.l10n.t("{0} · Local", plainText(machineNameOf(deps, host))), iconPath: machineIcon('local'), machine: host },
		...remotes.map(machine => ({
			label: plainText(machine.name), iconPath: machineIcon('remote'), machine: machine.machine_id,
			description: [...machine.selector === machine.name ? [] : [plainText(machine.selector)], stateText(machine.state)].join(' · ')
		}))
	];
	return flow.pick({
		title: vscode.l10n.t("New Location · Machine"), placeholder: vscode.l10n.t("Select the machine where the agent will run"), items,
		active: items.find(item => item.machine === at), back: true, matchOnDescription: true
	}).then(picked => picked && picked !== BACK ? picked.item.machine : picked);
}

/** The folder on `machine`, read by Facade Framework, then its worktrees for a repository. */
async function folderOn(deps: LaunchLocationDeps, flow: Flow, machine: string, current: LaunchTarget, drafts: Drafts): Promise<LaunchTarget | typeof BACK | undefined> {
	for (;;) {
		const read = machine === deps.hostMachineId() ? await localFolder(deps, flow, current) : await remoteFolder(deps, flow, machine, drafts);
		if (!read || read === BACK) { return read; }
		if (!read.checkouts) { return { location: read.location }; }
		const root = read.checkouts.find(place => place.kind !== 'worktree') ?? read.location;
		const target = await chooseWorktree(deps, flow, root, read.location, drafts, read.checkouts);
		if (target !== BACK) { return target; }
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
		placeholder: vscode.l10n.t("Enter an absolute folder path"),
		back: true, pristine: true,
		validate: value => {
			drafts.paths.set(machine, value);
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
