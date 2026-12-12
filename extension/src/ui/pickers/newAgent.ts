/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// New Agent (PICK-15, PICK-16, PICK-24, AGENT-4, PICK-18): the usable CLIs of the location's machine, then where and as whom the agent will work; choosing a
// CLI sends one `agent.start`.

import * as os from 'os';
import * as vscode from 'vscode';
import { failureText } from '../failures';
import { messageOf } from '../../base/errors';
import type { DaemonOperations } from '../../base/frameworkProtocol';
import { normalizeName } from '../../core/names';
import type { LaunchPreferences, MenuLocation, RunId } from '../../core/ports';
import { COMMANDS } from '../catalog';
import { cliIcon, inDevin, plainText } from '../presentation';
import { chooseLocation, machineNameOf, type LaunchLocationDeps, type LaunchTarget } from './launchLocation';
import { placeTextOf } from './location';
import { BACK, Flow, pickLoaded, type LoadedRows } from './stepping';

type CliListArgs = DaemonOperations['cli.list']['args'];
type CliListResult = DaemonOperations['cli.list']['result'];
type CliInfo = CliListResult['clis'][number];
type StartArgs = DaemonOperations['agent.start']['args'];

export interface LaunchPickerDeps extends LaunchLocationDeps {
	readonly media: vscode.Uri;
	/** LaunchLocationHistory's: the root's start receipt writes them (PICK-23); New Agent only reads them. */
	readonly preferences: { preferences(): LaunchPreferences };
	/** Whether a path is a folder on this machine's disk now (PICK-16). */
	readonly isFolder: (folder: string) => Promise<boolean>;
	readonly listClis: (args: CliListArgs) => Promise<CliListResult>;
	/** The run whose tab opened, or undefined after reporting an open failure for an accepted start. */
	readonly start: (args: StartArgs) => Promise<RunId | undefined>;
	/** Whether a failure is this machine's settings file's (configuration_invalid). */
	readonly isSettingsError: (error: unknown) => boolean;
	/** Says a problem of this machine's settings file in Facade Framework's words, with Edit in facade.json (PICK-20). */
	readonly settingsProblem: (problem: string) => void;
	readonly icons: (cli: string) => string;
	readonly notifyError: (error: unknown) => void;
	readonly select: (run: RunId) => void;
}

type CliRow = vscode.QuickPickItem & { readonly does?: 'start' | 'location' | 'name' | 'settings'; readonly cli?: CliInfo };

/** The machine a call goes to: none for this one, else the machine's selector as Facade Framework gave it. */
function scopeOf(deps: Pick<LaunchPickerDeps, 'hostMachineId' | 'machines'>, machine: string): CliListArgs['scope'] {
	if (machine === deps.hostMachineId()) { return undefined; }
	return { kind: 'machine', machine: deps.machines().find(each => each.machine_id === machine)?.selector ?? machine };
}

/**
 * PICK-18: this window's last `cli.list` answer for each machine and start folder, in memory alone. A New Agent that finds one
 * draws it at once and asks again in the background; the answer only replaces the kept one, for the next New Agent. A failed
 * answer forgets it, so the next New Agent waits for its own.
 */
export class CliLists {
	private readonly kept = new Map<string, { readonly machine: string; readonly folder: string; readonly result: CliListResult }>();
	private readonly latest = new Map<string, number>();
	/** The settings problems this window has said: each is said once (PICK-20). */
	private readonly said = new Set<string>();
	private asks = 0;

	constructor(private readonly deps: Pick<LaunchPickerDeps, 'listClis' | 'hostMachineId' | 'machines'>) {}

	get(machine: string, folder: string): CliListResult | undefined {
		return this.kept.get(JSON.stringify([machine, folder]))?.result;
	}

	/** One `cli.list`; the answer of the latest ask for a machine and folder is the one kept. */
	async ask(machine: string, folder: string): Promise<CliListResult> {
		const key = JSON.stringify([machine, folder]);
		const ask = ++this.asks;
		this.latest.set(key, ask);
		try {
			const result = await this.deps.listClis({ folder, scope: scopeOf(this.deps, machine) });
			if (this.latest.get(key) === ask) { this.kept.set(key, { machine, folder, result }); }
			return result;
		} catch (error) {
			if (this.latest.get(key) === ask) { this.kept.delete(key); }
			throw error;
		}
	}

	/** The problems of `problems` this window has not said yet, now counted as said. */
	unsaid(problems: readonly string[]): string[] {
		const fresh = [...new Set(problems)].filter(problem => !this.said.has(problem));
		fresh.forEach(problem => this.said.add(problem));
		return fresh;
	}

	/** Asks again, in the background, for every list kept for `machine`. */
	refresh(machine: string): void {
		for (const each of [...this.kept.values()].filter(each => each.machine === machine)) {
			this.ask(each.machine, each.folder).catch(() => undefined);
		}
	}
}

/** PICK-18: once, at a window's start, keep the CLI list of the folder New Agent would open at, so its first opening is drawn at once. */
export async function prefetchClis(deps: LaunchPickerDeps, lists: CliLists): Promise<void> {
	const { target, failed } = await initialTarget(deps);
	if (!failed && !lists.get(target.location.machine, target.location.path)) {
		await lists.ask(target.location.machine, target.location.path).catch(() => undefined);
	}
}

/** PICK-16, PICK-17: choose a local folder on disk, then read its kind if memory cannot answer. */
async function initialTarget(deps: LaunchPickerDeps): Promise<{ readonly target: LaunchTarget; readonly failed?: boolean; readonly cached?: boolean }> {
	const host = deps.hostMachineId();
	const { localFolder } = deps.preferences.preferences();
	let folder = localFolder && await deps.isFolder(localFolder) ? localFolder : undefined;
	// A workspace folder deleted since the window opened is passed over, as the last folder is (PICK-16)
	for (const each of deps.locations.snapshot().folders) {
		if (folder) { break; }
		if (await deps.isFolder(each.path)) { folder = each.path; }
	}
	folder ??= os.homedir();
	const known = deps.locations.locationAt(host, folder);
	if (known) { return { target: { location: known }, cached: true }; }
	try {
		return { target: { location: (await deps.locations.readFolder(host, folder)).location } };
	} catch (error) {
		deps.log(`Could not read folder ${folder}: ${messageOf(error)}`);
		return { target: { location: deps.locations.placeOf(host, folder) }, failed: true };
	}
}

/** `{0} · {1} · {2}`: the folder's name, its context and the machine's name; or the worktree to make (PICK-19). */
function whereText(deps: LaunchPickerDeps, target: LaunchTarget): string {
	const machine = machineNameOf(deps, target.location.machine);
	if (target.branch !== undefined) {
		return [target.branch, vscode.l10n.t("New worktree from {0}", target.repository ?? target.location.label), machine].join(' · ');
	}
	const { name, context } = placeTextOf(target.location, deps.hostMachineId());
	return [name, context, machine].filter(Boolean).join(' · ');
}

/**
 * The usable CLIs, then Options (PICK-18, PICK-20): each row with its icon, `Location` with its location's (PICK-19); in Devin none,
 * so that every row lines up where the CLIs' images leave their places empty (PICK-57).
 */
function cliRows(deps: LaunchPickerDeps, target: LaunchTarget, name: string, result: CliListResult | undefined, failed?: 'folder' | 'list', preferred?: string): LoadedRows<CliRow> {
	const devin = inDevin();
	const icon = (iconPath: () => vscode.IconPath): Pick<CliRow, 'iconPath'> => devin ? {} : { iconPath: iconPath() };
	const options: CliRow[] = [
		{ label: vscode.l10n.t("Options"), kind: vscode.QuickPickItemKind.Separator },
		{ label: vscode.l10n.t("Location"), description: plainText(whereText(deps, target)), ...icon(() => new vscode.ThemeIcon(`facade-${target.branch ? 'worktree' : placeTextOf(target.location, deps.hostMachineId()).icon}`)), alwaysShow: true, does: 'location' },
		{ label: vscode.l10n.t("Name"), description: name ? plainText(name) : vscode.l10n.t("Automatic"), ...icon(() => new vscode.ThemeIcon('edit')), alwaysShow: true, does: 'name' }
	];
	const local = target.location.machine === deps.hostMachineId();
	const usable = result?.clis.filter(cli => cli.available) ?? [];
	if (!usable.length) {
		// PICK-20: only an answered list tells us whether a CLI is available.
		if (!local) {
			const machine = machineNameOf(deps, target.location.machine);
			const placeholder = failed
				? vscode.l10n.t("Facade Code could not load the CLI list on {0}. Run New Agent to try again.", machine)
				: vscode.l10n.t("No CLIs are available on {0}. Install or configure a CLI on that machine.", machine);
			return { items: options, placeholder };
		}
		const settings: CliRow = { label: vscode.l10n.t("Open Settings"), ...icon(() => new vscode.ThemeIcon('gear')), does: 'settings' };
		const placeholder = failed === 'folder' ? vscode.l10n.t("Facade Code could not read the selected folder. Select Location to choose another folder.")
			: failed === 'list' ? vscode.l10n.t("Facade Code could not load the CLI list on this machine. Run New Agent to try again.")
				: vscode.l10n.t("No CLIs are available on this machine. Install or configure a CLI to start an agent.");
		return { items: [settings, ...options], placeholder };
	}
	const rows: CliRow[] = usable.map(cli => ({ label: plainText(cli.display_name), ...icon(() => cliIcon(deps.media, deps.icons(cli.cli))), does: 'start', cli }));
	// PICK-18, PICK-58: prefer the originating CLI if usable, then the last CLI, then the editor's first row.
	const last = deps.preferences.preferences().cli;
	const active = rows.find(row => row.cli?.cli === preferred) ?? rows.find(row => row.cli?.cli === last);
	return { items: [...rows, ...options], active };
}

/**
 * The problems of this machine's settings file a list reports: each entry's own, but a built-in's that is not installed, and the
 * file's as a whole (PICK-20, SET-5, SET-9). Another machine's are its own file's, which Edit in facade.json cannot open (CMD-11).
 */
function settingsProblemsOf(deps: LaunchPickerDeps, target: LaunchTarget, result: CliListResult): string[] {
	if (target.location.machine !== deps.hostMachineId()) { return []; }
	const problems = result.clis.filter(cli => !cli.available && !cli.not_installed).map(cli => cli.problem ?? '');
	return [...problems, result.settings_problem ?? ''].filter(problem => problem.trim() !== '');
}

export async function newAgent(deps: LaunchPickerDeps, flow: Flow, lists: CliLists, here?: MenuLocation): Promise<void> {
	let target: LaunchTarget | undefined = here && { location: here.location };
	const preferred = here?.kind === 'agent' ? here.cli : undefined;
	let failed: 'folder' | 'list' | undefined;
	let name = '';
	let clis: CliListResult | undefined;
	for (;;) {
		const choice = await pickLoaded<CliRow>(flow, deps, {
			title: vscode.l10n.t("New Agent"), placeholder: vscode.l10n.t("Select a CLI to start an agent"), accepts: row => row.does !== undefined,
			key: row => row.cli?.cli ?? row.does,
			load: async draw => {
				let cached = false;
				if (!target) {
					const initial = await initialTarget(deps);
					target = initial.target;
					failed = initial.failed ? 'folder' : undefined;
					cached = initial.cached === true;
				}
				const opened = target;
				const { machine, path } = opened.location;
				const render = () => cliRows(deps, target ?? opened, name, clis, failed, preferred);
				if (failed) { return render(); }
				const kept = !clis && lists.get(machine, path);
				if (kept) {
					clis = kept;
					draw(render());
					void lists.ask(machine, path).catch(error => deps.log(`Could not refresh CLI list: ${messageOf(error)}`));
				}
				if (cached) {
					void deps.locations.readFolder(machine, path).then(({ location }) => {
						if (target !== opened) { return; }
						if (location.kind !== opened.location.kind || location.repository !== opened.location.repository) {
							target = { location };
							if (clis) { draw(render()); }
						}
					}).catch(error => deps.log(`Could not refresh folder ${path}: ${messageOf(error)}`));
				}
				if (!clis) {
					try { clis = await lists.ask(machine, path); }
					catch (error) {
						failed = 'list';
						deps.log(`Could not read CLI list: ${messageOf(error)}`);
					}
				}
				if (clis) { lists.unsaid(settingsProblemsOf(deps, opened, clis)).forEach(deps.settingsProblem); }
				return kept ? undefined : render();
			}
		});
		if (!choice || choice === BACK || !target) { return; }
		const picked = choice.item;
		if (picked.does === 'start' && picked.cli) {
			const { cli } = picked;
			const { location, branch } = target;
			const scope = scopeOf(deps, location.machine);
			flow.close();
			try {
				const run = await deps.start({
					cli: cli.cli, folder: location.path, size: { cols: 80, rows: 24 },
					...scope ? { scope } : {}, ...name ? { name } : {}, ...branch ? { worktree: branch } : {}
				});
				if (run !== undefined) { deps.select(run); }
			} catch (error) {
				const settingsFile = deps.isSettingsError(error);
				deps.human.error(failureText('start', cli.display_name, error, settingsFile), { settingsFile });
			}
			return;
		}
		if (picked.does === 'settings') {
			flow.close();
			await vscode.commands.executeCommand(COMMANDS.openSettings);
			return;
		}
		if (picked.does === 'location') {
			const chosen = await chooseLocation(deps, flow, target);
			if (chosen === undefined) { return; }
			if (chosen !== BACK) {
				target = chosen;
				failed = undefined;
				clis = undefined;
			}
		} else if (picked.does === 'name') {
			let draft = name;
			const typed = await flow.text({
				title: vscode.l10n.t("New Agent · Name"), value: name,
				placeholder: vscode.l10n.t("Enter a name or leave blank to use a random name"),
				back: true,
				validate: value => { draft = value; return undefined; }
			});
			if (typed === undefined) { return; }
			name = normalizeName(typed === BACK ? draft : typed);
		}
	}
}
