/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// New Agent (LIFECYCLE-1.1-1.5, 5.1): the usable CLIs of the location's machine, then where and as whom the agent will work; choosing a
// CLI sends one `agent.start`.

import * as os from 'os';
import * as vscode from 'vscode';
import { clauseOf, messageOf } from '../../base/errors';
import type { DaemonOperations, MachineInfo } from '../../base/frameworkProtocol';
import { normalizeName } from '../../core/names';
import type { HumanPort, LaunchPreferences, LocationCatalog, LocationId, RunId } from '../../core/ports';
import { COMMANDS } from '../catalog';
import { cliIcon, plainText } from '../presentation';
import { chooseLocation, isReachable, machineNameOf, type LaunchTarget } from './launchLocation';
import { placeTextOf } from './location';
import { BACK, Flow, pickLoaded, type LoadedRows } from './stepping';

type CliListArgs = DaemonOperations['cli.list']['args'];
type CliListResult = DaemonOperations['cli.list']['result'];
type CliInfo = CliListResult['clis'][number];
type StartArgs = DaemonOperations['agent.start']['args'];

/** PANEL-1.2's one checked location: its machine ID and path. The two other forms are earlier callers', read as the first. */
export type LaunchStart = { readonly machine: string; readonly folder: string } | LocationId | { readonly machineId: string; readonly folder: string };

export interface LaunchPickerDeps {
	readonly media: vscode.Uri;
	readonly locations: LocationCatalog;
	/** LaunchLocationHistory's: the root's start receipt writes them (LIFECYCLE-1.2); New Agent only reads them. */
	readonly preferences: { preferences(): LaunchPreferences };
	readonly hostMachineId: () => string;
	readonly machines: () => readonly MachineInfo[];
	/** One per running agent. */
	readonly agentFolders: () => readonly { readonly machine: string; readonly folder: string }[];
	readonly listClis: (args: CliListArgs) => Promise<CliListResult>;
	/** Selects the card and opens its terminal once Facade Framework accepts the start. */
	readonly start: (args: StartArgs) => Promise<RunId>;
	/** Whether a failure is this machine's settings file's (configuration_invalid). */
	readonly isSettingsError: (error: unknown) => boolean;
	readonly human: Pick<HumanPort, 'error'>;
	readonly icons: (cli: string) => string;
	readonly notifyError: (error: unknown) => void;
	readonly select: (run: RunId) => void;
}

type CliRow = vscode.QuickPickItem & { readonly does?: 'start' | 'location' | 'name' | 'settings' | 'settingsFile'; readonly cli?: CliInfo };

/** The machine a call goes to: none for this one, else the machine's selector as Facade Framework gave it. */
function scopeOf(deps: LaunchPickerDeps, machine: string): CliListArgs['scope'] {
	if (machine === deps.hostMachineId()) { return undefined; }
	return { kind: 'machine', machine: deps.machines().find(each => each.machine_id === machine)?.selector ?? machine };
}

/** The checked location `startAt` names, whatever its form. */
function startOf(deps: LaunchPickerDeps, startAt: LaunchStart | undefined): { readonly machine: string; readonly folder: string } | undefined {
	if (startAt === undefined) { return undefined; }
	if (typeof startAt === 'string') {
		const location = deps.locations.resolve(startAt);
		return location && { machine: deps.hostMachineId(), folder: location.path };
	}
	return 'machineId' in startAt ? { machine: startAt.machineId, folder: startAt.folder } : startAt;
}

/**
 * Where New Agent starts (LIFECYCLE-1.2), the first that applies: the checked location; the last start on another machine that can be
 * reached; this machine's last folder; the workspace's first folder; the home folder. A remembered folder that cannot be read gives way
 * to the next. The problem, where there is one, is the placeholder.
 */
async function initialTarget(deps: LaunchPickerDeps, startAt: LaunchStart | undefined): Promise<{ readonly target: LaunchTarget; readonly problem?: string }> {
	const host = deps.hostMachineId();
	const checked = startOf(deps, startAt);
	if (checked) {
		const target = { location: deps.locations.placeOf(checked.machine, checked.folder) };
		return isReachable(deps, checked.machine) ? { target } : { target, problem: vscode.l10n.t("The machine for location {0} is disconnected", checked.folder) };
	}
	const { start, localFolder } = deps.preferences.preferences();
	const remembered = [
		...start && start.machine !== host && isReachable(deps, start.machine) ? [start] : [],
		...localFolder !== undefined ? [{ machine: host, folder: localFolder }] : []
	];
	for (const { machine, folder } of remembered) {
		try {
			return { target: { location: (await deps.locations.readFolder(machine, folder)).location } };
		} catch {
			// A remembered folder that is gone gives way to the next (LIFECYCLE-1.2)
		}
	}
	const folder = deps.locations.snapshot().folders[0]?.path ?? os.homedir();
	try {
		return { target: { location: (await deps.locations.readFolder(host, folder)).location } };
	} catch (error) {
		return { target: { location: deps.locations.placeOf(host, folder) }, problem: unavailable(error) };
	}
}

function unavailable(error: unknown): string {
	return vscode.l10n.t("Unavailable: {0}", clauseOf(messageOf(error)));
}

/** `{0} · {1} · {2}`: the folder's name, its context and the machine's name; or the worktree to make (LIFECYCLE-1.1). */
function whereText(deps: LaunchPickerDeps, target: LaunchTarget): string {
	const machine = machineNameOf(deps, target.location.machine);
	if (target.branch !== undefined) {
		return [target.branch, vscode.l10n.t("New worktree from {0}", target.repository ?? target.location.label), machine].join(' · ');
	}
	const { name, context } = placeTextOf(target.location, deps.hostMachineId());
	return [name, context, machine].filter(Boolean).join(' · ');
}

/** The usable CLIs, a problem's one row, then Options; or a placeholder problem with Options alone (LIFECYCLE-1.1). */
function cliRows(deps: LaunchPickerDeps, target: LaunchTarget, name: string, problem: string | undefined, result: CliListResult | undefined): LoadedRows<CliRow> {
	const options: CliRow[] = [
		{ label: vscode.l10n.t("Options"), kind: vscode.QuickPickItemKind.Separator },
		{ label: vscode.l10n.t("Location"), description: plainText(whereText(deps, target)), iconPath: new vscode.ThemeIcon('folder'), alwaysShow: true, does: 'location' },
		{ label: vscode.l10n.t("Name"), description: name ? plainText(name) : vscode.l10n.t("Auto-assign"), iconPath: new vscode.ThemeIcon('edit'), alwaysShow: true, does: 'name' }
	];
	if (problem !== undefined || !result) {
		return { items: options, placeholder: problem };
	}
	const local = target.location.machine === deps.hostMachineId();
	const usable = result.clis.filter(cli => cli.available);
	if (!local && !usable.length) {
		return { items: options, placeholder: vscode.l10n.t("No usable CLI found on {0}. Install or configure a CLI on the machine", machineNameOf(deps, target.location.machine)) };
	}
	const rows: CliRow[] = usable.map(cli => ({ label: plainText(cli.display_name), iconPath: cliIcon(deps.media, deps.icons(cli.cli)), does: 'start', cli }));
	if (local && !usable.length) {
		rows.push({ label: vscode.l10n.t("No Usable CLI"), description: vscode.l10n.t("Open Settings to add a CLI"), iconPath: new vscode.ThemeIcon('gear'), does: 'settings' });
	}
	if (local && result.settings_problem) {
		rows.push({
			label: vscode.l10n.t("Invalid Configuration"), iconPath: new vscode.ThemeIcon('warning'), does: 'settingsFile',
			description: vscode.l10n.t("{0} · Edit in facade.json to resolve", plainText(result.settings_problem))
		});
	}
	const last = deps.preferences.preferences().cli;
	return { items: [...rows, ...options], active: rows.find(row => row.cli?.cli === last) };
}

export async function newAgent(deps: LaunchPickerDeps, flow: Flow, startAt?: LaunchStart): Promise<void> {
	let target: LaunchTarget | undefined;
	let problem: string | undefined;
	let name = '';
	let clis: { readonly key: string; readonly result: CliListResult } | undefined;
	for (;;) {
		const choice = await pickLoaded<CliRow>(flow, deps, {
			title: vscode.l10n.t("New Agent"), placeholder: vscode.l10n.t("Select a CLI"), accepts: row => row.does !== undefined,
			load: async () => {
				if (!target) {
					({ target, problem } = await initialTarget(deps, startAt));
				}
				const { location } = target;
				const key = JSON.stringify([location.machine, location.path]);
				if (problem !== undefined || clis?.key === key) {
					return cliRows(deps, target, name, problem, clis?.result);
				}
				try {
					clis = { key, result: await deps.listClis({ folder: location.path, scope: scopeOf(deps, location.machine) }) };
				} catch (error) {
					return cliRows(deps, target, name, unavailable(error), undefined);
				}
				return cliRows(deps, target, name, undefined, clis.result);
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
				deps.select(await deps.start({
					cli: cli.cli, folder: location.path, size: { cols: 80, rows: 24 },
					...scope ? { scope } : {}, ...name ? { name } : {}, ...branch ? { worktree: branch } : {}
				}));
			} catch (error) {
				deps.human.error(vscode.l10n.t("Could not start {0}: {1}.", cli.display_name, clauseOf(messageOf(error))), { settingsFile: deps.isSettingsError(error) });
			}
			return;
		}
		if (picked.does === 'settings' || picked.does === 'settingsFile') {
			flow.close();
			await vscode.commands.executeCommand(picked.does === 'settings' ? COMMANDS.openSettings : COMMANDS.openSettingsFile);
			return;
		}
		if (picked.does === 'location') {
			const chosen = await chooseLocation(deps, flow, target);
			if (chosen === undefined) { return; }
			if (chosen !== BACK) {
				target = chosen;
				problem = undefined;
			}
		} else if (picked.does === 'name') {
			let draft = name;
			const typed = await flow.text({
				title: vscode.l10n.t("New Agent · Name"), value: name, placeholder: vscode.l10n.t("Enter a name, or leave blank to auto-assign"), back: true,
				validate: value => { draft = value; return undefined; }
			});
			if (typed === undefined) { return; }
			name = normalizeName(typed === BACK ? draft : typed);
		}
	}
}
