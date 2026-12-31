/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import { failureText } from '../failures';
import { clauseOf, GuidedError, messageOf } from '../../base/errors';
import type { DaemonOperations, MachineInfo, MachineState } from '../../base/frameworkProtocol';
import { isEqualPath } from '../../base/files';
import { repeatedNames } from '../../core/names';
import type { Agents, FacadeShell, HumanPort, LocationCatalog, MenuLocation, RunFacts, RunId } from '../../core/ports';
import { agentActions, type FrameworkCardActions } from '../commands/agent';
import { agentTarget, agoWords, cliDisplayName, cliIcon, inDevin, plainText } from '../presentation';
import { machineIcon, placeTextOf } from './location';
import { CliLists, newAgent, prefetchClis, type LaunchPickerDeps } from './newAgent';
import { matchesCliSearch } from './search';
import { BACK, Flow, pickLoaded } from './stepping';
import { ago } from '../../webview/protocol';

type Removal = DaemonOperations['machine.remove']['result'];
type RemovalScope = NonNullable<DaemonOperations['machine.remove']['args']['scope']>;

type ResumeListArgs = DaemonOperations['agent.resume_list']['args'];
type ResumeListResult = DaemonOperations['agent.resume_list']['result'];
type ResumeCandidate = ResumeListResult['items'][number];

export interface AgentPickerDeps {
	/** `agent.resume_list`, as root passes it. */
	readonly listResumes: (args: ResumeListArgs) => Promise<ResumeListResult>;
	/** Shell's own machine commands. */
	readonly facade: FacadeShell;
	/** Facade Framework's `machine.rename` and `machine.remove` of the machine `machine` selects. */
	readonly renameMachine: (machine: string, name: string) => Promise<unknown>;
	readonly removeMachine: (machine: string, scope: RemovalScope) => Promise<Removal>;
	/** A change that was made but left something behind (PICK-52). */
	readonly notifyWarning: (text: string) => void;
	readonly hostMachineId: () => string;
	/** Root's machines watch. */
	readonly machines: () => readonly MachineInfo[];
	readonly locations: Pick<LocationCatalog, 'snapshot' | 'placeOf' | 'locationAt' | 'readFolder' | 'refresh'>;
	readonly agents: Pick<Agents, 'get' | 'list'> & Pick<FrameworkCardActions, 'open' | 'stop' | 'rename' | 'setPinned'>;
	/** The watch's first load; its rejection is why Go to Agent cannot list. */
	readonly ready: Promise<unknown>;
	readonly resume: (candidate: ResumeCandidate) => Promise<RunId | undefined>;
	readonly select: (run: RunId) => void;
	readonly repeated: (run: RunId) => boolean;
	readonly icons: (cli: string) => string;
	readonly media: vscode.Uri;
	/** The one way the UI notifies (EXT-10). */
	readonly notifyError: HumanPort['error'];
	readonly log: (message: string) => void;
}

export interface AgentPickers {
	resumeAgent(here?: MenuLocation): Promise<void>;
	goToAgent(): Promise<void>;
	manageMachines(): Promise<void>;
	renameAgent(run: RunId): Promise<void>;
	stopAgent(run: RunId): Promise<void>;
	setPinned(run: RunId, pinned: boolean): Promise<void>;
}

/** The agent pickers and the commands on one agent (AGENT-10, PICK-41, AGENT-12, PICK-30, AGENT-17, PICK-47). */
export function createAgentPickers(deps: AgentPickerDeps): AgentPickers {
	const run = async (command: (flow: Flow) => Promise<void>) => {
		const flow = new Flow();
		try {
			await command(flow);
		} catch (error) {
			deps.notifyError(messageOf(error));
		} finally {
			flow.close();
		}
	};
	return {
		resumeAgent: here => run(flow => resumeAgent(deps, flow, here)),
		goToAgent: () => run(flow => goToAgent(deps, flow)),
		manageMachines: () => run(flow => manageMachines(deps, flow)),
		...agentActions(deps)
	};
}

export interface FrameworkPickerDeps extends LaunchPickerDeps {
	readonly listResumes: (args: ResumeListArgs) => Promise<ResumeListResult>;
	readonly resume: (candidate: ResumeCandidate) => Promise<RunId | undefined>;
	readonly facade: FacadeShell;
	readonly renameMachine: (machine: string, name: string) => Promise<unknown>;
	readonly removeMachine: (machine: string, scope: RemovalScope) => Promise<Removal>;
	/** A change that was made but left something behind (PICK-52). */
	readonly notifyWarning: (text: string) => void;
}

export interface FrameworkPickers {
	readonly newAgent: (here?: MenuLocation) => Promise<void>;
	/** PICK-18: keep the CLI list New Agent would open with, once, at the window's start. */
	readonly prefetch: () => Promise<void>;
	/** PICK-18: this machine's facade.json was saved, created or removed: ask again for the CLI lists kept for this machine. */
	readonly settingsChanged: () => void;
}

/** New Agent, Launch's flow, as the panel opens it, with this window's kept CLI lists. */
export function createFrameworkPickers(deps: FrameworkPickerDeps): FrameworkPickers {
	const lists = new CliLists(deps);
	return {
		newAgent: async here => {
			const flow = new Flow();
			try {
				await newAgent(deps, flow, lists, here);
			} catch (error) {
				deps.notifyError(error);
			} finally {
				flow.close();
			}
		},
		prefetch: () => prefetchClis(deps, lists).catch(() => undefined),
		settingsChanged: () => lists.refresh(deps.hostMachineId())
	};
}

interface AgentRow extends vscode.QuickPickItem {
	readonly cli: string;
	/** What search matches that the row does not show (PICK-44, PICK-37). */
	readonly searchText: string;
}

/** Native pickers report a failure through the one way the UI notifies, worded where it was thrown. */
function notifier(deps: Pick<AgentPickerDeps, 'notifyError'>): { readonly notifyError: (error: unknown) => void } {
	return { notifyError: error => deps.notifyError(messageOf(error)) };
}

function rowText(...parts: readonly (string | undefined)[]): string {
	return plainText(parts.filter(Boolean).join(' · ').replace(/\r?\n/g, ' '));
}

function matchesAgentRow(row: AgentRow, query: string): boolean {
	return matchesCliSearch(query, row.cli, cliDisplayName(row.cli), row, row.searchText);
}

function agoText(time: number | undefined): string | undefined {
	return time !== undefined && Number.isFinite(time) ? ago(time, Date.now(), vscode.env.language, agoWords()) : undefined;
}

/**
 * An agent's or a session's when and where: how long ago, its folder and context with no icon (PICK-5), and its title; in Devin its
 * CLI's name first, as no icon shows it there (PICK-57). Names, titles and paths are plain text.
 */
function agentDescription(deps: Pick<AgentPickerDeps, 'locations' | 'hostMachineId'>, cli: string, machine: string, folder: string, at: number | undefined, title?: string): string {
	const place = placeTextOf(deps.locations.placeOf(machine, folder), deps.hostMachineId());
	return [inDevin() ? rowText(cliDisplayName(cli)) : '', agoText(at), rowText(place.name), rowText(place.context), rowText(title)].filter(Boolean).join(' · ');
}

/** A row's CLI icon, but in Devin, whose pickers leave an image icon's place empty (PICK-57). */
function cliIconOf(deps: Pick<AgentPickerDeps, 'media' | 'icons'>, cli: string): Pick<vscode.QuickPickItem, 'iconPath'> {
	return inDevin() ? {} : { iconPath: cliIcon(deps.media, deps.icons(cli)) };
}

async function refreshPlaces(deps: Pick<AgentPickerDeps, 'locations' | 'log'>, places: readonly { readonly machine: string; readonly folder: string }[]): Promise<void> {
	if (places.length) {
		await deps.locations.refresh(places).catch(error => deps.log(`Could not refresh locations: ${messageOf(error)}`));
	}
}

/** Rows grouped by machine: this machine first as `{0} · Local`, the others by name; the newest first within each (PICK-42, PICK-33). */
function byMachineNewest<T>(rows: readonly { readonly machine: string; readonly at: number; readonly row: T }[], hostMachineId: string,
	nameOf: (machine: string) => string): (T | vscode.QuickPickItem)[] {
	const groups = new Map<string, { readonly machine: string; readonly at: number; readonly row: T }[]>();
	for (const each of rows) {
		groups.set(each.machine, [...groups.get(each.machine) ?? [], each]);
	}
	return [...groups].map(([machine, members]) => ({ machine, members, name: nameOf(machine) }))
		.sort((a, b) => Number(b.machine === hostMachineId) - Number(a.machine === hostMachineId) || a.name.localeCompare(b.name))
		.flatMap(({ machine, members, name }): (T | vscode.QuickPickItem)[] => [
			{ kind: vscode.QuickPickItemKind.Separator, label: machine === hostMachineId ? vscode.l10n.t("{0} · Local", plainText(name)) : plainText(name) },
			...[...members].sort((a, b) => b.at - a.at).map(({ row }) => row)
		]);
}

/** A machine's name: as Facade Framework lists it, else `otherwise`; this one's `This machine` where neither names it, another's its ID's start. */
function machineNameOf(deps: Pick<AgentPickerDeps, 'machines' | 'hostMachineId'>, machine: string, otherwise?: string): string {
	return deps.machines().find(each => each.machine_id === machine)?.name?.trim() || otherwise?.trim()
		|| (machine === deps.hostMachineId() ? vscode.l10n.t("This machine") : machine.slice(0, 8));
}

/** Whether root's settings check caused it: a local start's settings problem, which Edit in facade.json resolves (AGENT-7). */
function settingsFileCaused(error: unknown): boolean {
	const cause: unknown = error instanceof Error ? error.cause : undefined;
	return typeof cause === 'object' && cause !== null && Reflect.get(cause, 'reason') === 'configuration_invalid';
}

/** Settles every item's work, at most eight at a time (PICK-31). */
async function eightAtATime<T, R>(items: readonly T[], work: (item: T) => Promise<R>): Promise<PromiseSettledResult<R>[]> {
	const results: PromiseSettledResult<R>[] = [];
	let next = 0;
	const worker = async () => {
		while (next < items.length) {
			const index = next++;
			try {
				results[index] = { status: 'fulfilled', value: await work(items[index]) };
			} catch (reason) {
				results[index] = { status: 'rejected', reason };
			}
		}
	};
	await Promise.all(Array.from({ length: Math.min(8, items.length) }, worker));
	return results;
}

/** A batch leaves failed reads out unless every request failed. */
function answered<T>(results: readonly PromiseSettledResult<T>[]): T[] {
	const values = results.flatMap(result => result.status === 'fulfilled' ? [result.value] : []);
	if (values.length === 0 && results[0]?.status === 'rejected') { throw results[0].reason; }
	return values;
}

interface ResumeRow extends AgentRow {
	readonly candidate: ResumeCandidate;
	/** How a failure names it (AGENT-7). */
	readonly target: string;
}

const SESSION_TITLE_LIMIT = 36;

/** Only a leading session name or title needs a limit. VS Code clips the description to fit (PICK-35, PICK-43). */
function sessionLabel(text: string | undefined): string {
	if (!text) { return '-'; }
	const characters = [...text];
	return characters.length > SESSION_TITLE_LIMIT ? `${characters.slice(0, SESSION_TITLE_LIMIT).join('')}…` : text;
}

/** The picker already identifies the machine in its group heading (PICK-36, PICK-43). */
function repeatedOnMachine(agents: readonly { machine: string; name: string }[]): (machine: string, name: string) => boolean {
	const names = new Map<string, ReadonlySet<string>>();
	for (const [machine, group] of Map.groupBy(agents, agent => agent.machine)) {
		names.set(machine, repeatedNames(group));
	}
	return (machine, name) => names.get(machine)?.has(name) ?? false;
}

/** PICK-32, PICK-41: refreshing the same candidates only changes their location descriptions. */
function descriptionsChanged(before: readonly vscode.QuickPickItem[], after: readonly vscode.QuickPickItem[]): boolean {
	return before.length !== after.length || after.some((row, i) => row.description !== before[i].description || row.label !== before[i].label);
}

/** PICK-59: the clicked folder, or a project and its linked checkouts, on one machine only. */
async function resumeHere(deps: AgentPickerDeps, here: MenuLocation): Promise<ResumeListResult> {
	const { machine, path } = here.location;
	const local = machine === deps.hostMachineId();
	const folders = new Set([path]);
	// PICK-59: a heading can predate its repository report. Resolve it on the target machine.
	if (here.kind === 'project') {
		const read = await deps.locations.readFolder(machine, path);
		for (const place of read.checkouts ?? []) {
			if (place.machine === machine) { folders.add(place.path); }
		}
	}
	const results = await eightAtATime([...folders], async folder => {
		const result = await deps.listResumes({
			scope: local ? { kind: 'local' } : { kind: 'machine', machine }, folder, folder_scope: 'cwd'
		});
		const items = result.items.filter(candidate => candidate.machine_id === machine &&
			(local ? isEqualPath(candidate.folder, folder) : candidate.folder === folder));
		return { ...result, items };
	});
	const batches = answered(results);
	return { items: batches.flatMap(batch => batch.items), machines: batches.flatMap(batch => batch.machines) };
}

/** PICK-30 to PICK-40, PICK-59: the same rows and targets for the global picker and Here. */
async function resumeAgent(deps: AgentPickerDeps, flow: Flow, here?: MenuLocation): Promise<void> {
	const host = deps.hostMachineId();
	const keyOf = (candidate: ResumeCandidate) => JSON.stringify([candidate.machine_id, candidate.cli, candidate.session]);
	const timeOf = (candidate: ResumeCandidate) => candidate.at === undefined ? -Infinity : Date.parse(candidate.at);
	const machineNames = new Map<string, string>();
	const nameOf = (machine: string) => machineNames.get(machine) ?? machineNameOf(deps, machine);
	const seen = new Set<string>();

	const endedRows = ({ items, machines }: ResumeListResult): ResumeRow[] => {
		const ended = items.flatMap(candidate => candidate.target.kind === 'agent' ? [{ candidate, ref: candidate.target.reference }] : []);
		const isRepeated = repeatedOnMachine(ended.map(({ candidate }) => ({ machine: candidate.machine_id, name: candidate.name ?? '' })));
		return ended.map(({ candidate, ref }) => {
			const name = candidate.name?.trim() ?? '';
			// PICK-35: the native session name, as the Shell's resume list shows it; a Framework that gives IDE callers
			// none (0.0.2) leaves the title the CLI set.
			const session = candidate.session_name?.trim() || candidate.title?.trim();
			const machine = candidate.machine_id;
			const info = machines.find(each => each.machine_id === machine);
			if (!machineNames.has(machine)) { machineNames.set(machine, machineNameOf(deps, machine, info?.name)); }
			const selector = info?.selector ?? deps.machines().find(each => each.machine_id === machine)?.selector ?? nameOf(machine);
			const reference = `${ref.agent_id}@${selector}`;
			const repeated = isRepeated(machine, name);
			return {
				label: rowText(name || sessionLabel(session), repeated ? ref.agent_id : undefined),
				get description() { return agentDescription(deps, candidate.cli, machine, candidate.folder, timeOf(candidate), session); },
				...cliIconOf(deps, candidate.cli),
				cli: candidate.cli,
				searchText: [candidate.folder, reference, candidate.session, candidate.session_name, candidate.title, nameOf(machine)].join(' '),
				candidate,
				target: agentTarget({ name, cli: candidate.cli, reference, repeated })
			};
		});
	};

	const sessionRows = async (): Promise<ResumeRow[]> => {
		const folders = deps.locations.snapshot().folders;
		// When no folder is open, the local daemon defaults to its login home.
		const queries: ResumeListArgs[] = folders.length ? folders.map(({ path }) => ({ folder: path })) : [{}];
		const results = await eightAtATime(queries, query => deps.listResumes({ ...query, scope: { kind: 'local' }, folder_scope: 'cwd' }));
		return savedRowsOf(answered(results).flatMap(result => result.items));
	};
	const savedRowsOf = (items: readonly ResumeCandidate[]): ResumeRow[] => {
		const sessions = items.filter(candidate => candidate.target.kind === 'session');
		return sessions.sort((a, b) => timeOf(b) - timeOf(a)).map(candidate => {
			// PICK-35: the native session name where Framework gives it; Framework 0.0.2 puts it in title for an IDE caller (DAPI-22).
			const title = candidate.session_name?.trim() || candidate.title?.trim();
			return {
				label: rowText(sessionLabel(title)),
				get description() { return agentDescription(deps, candidate.cli, candidate.machine_id, candidate.folder, timeOf(candidate)); },
				...cliIconOf(deps, candidate.cli),
				cli: candidate.cli,
				searchText: [candidate.folder, candidate.session, candidate.session_name, candidate.title, nameOf(candidate.machine_id)].join(' '),
				candidate,
				target: title || cliDisplayName(candidate.cli)
			};
		});
	};

	const title = [vscode.l10n.t("Resume Agent")];
	if (here) {
		title.push(plainText(placeTextOf(here.location, host).name));
		if (here.location.machine !== host) { title.push(plainText(nameOf(here.location.machine))); }
	}
	const picked = await pickLoaded<ResumeRow | vscode.QuickPickItem>(flow, notifier(deps), {
		title: title.join(' · '),
		placeholder: vscode.l10n.t("Select an agent or saved session to resume"),
		key: row => 'candidate' in row ? keyOf(row.candidate as ResumeCandidate) : undefined,
		accepts: row => 'candidate' in row,
		matchesHidden: (row, query) => 'candidate' in row && matchesAgentRow(row as ResumeRow, query),
		load: async draw => {
			const ended: ResumeRow[] = [];
			const saved: ResumeRow[] = [];
			const items = () => {
				const groups = byMachineNewest(ended.map(row => ({ machine: row.candidate.machine_id, at: timeOf(row.candidate), row: { ...row } })), host, nameOf);
				return [...groups, ...saved.length ? [{ kind: vscode.QuickPickItemKind.Separator, label: vscode.l10n.t("Saved CLI Sessions") }, ...saved.map(row => ({ ...row }))] : []];
			};
			let shown: readonly vscode.QuickPickItem[] = [];
			const add = (group: ResumeRow[]) => (rows: ResumeRow[]) => {
				const count = group.length;
				for (const row of rows) {
					const key = keyOf(row.candidate);
					if (!seen.has(key)) {
						seen.add(key);
						group.push(row);
					}
				}
				if (!here && group.length !== count) {
					const next = items();
					shown = next;
					draw({ items: next });
				}
			};
			if (here) {
				try {
					const batch = await resumeHere(deps, here);
					add(ended)(endedRows(batch));
					add(saved)(savedRowsOf(batch.items));
					return seen.size ? { items: items() } : { items: [], placeholder: vscode.l10n.t("No agents or saved sessions to resume here.") };
				} catch (error) {
					throw new Error(vscode.l10n.t("Facade Code could not load agents or saved sessions: {0}. Use Resume Agent Here to try again.", clauseOf(messageOf(error))));
				}
			}
			// A named machine with no folder lists records alone, even when the selector is this machine's ID.
			const records = (machine: string) => deps.listResumes({ scope: { kind: 'machine', machine } }).then(endedRows);
			const localRows = records(host).then(add(ended));
			const peers = deps.machines().filter(machine => machine.machine_id !== host
				&& machine.state !== 'unreachable' && machine.state !== 'ssh_interaction_required');
			// PICK-33: start requests together but never insert local history above an already visible peer.
			const localSettled = localRows.catch(() => undefined);
			const peerRows = Promise.allSettled(peers.map(async machine => {
				const rows = await records(machine.machine_id);
				await localSettled;
				add(ended)(rows);
			})).then(answered);
			// Let this machine's ended records draw before its CLI history scan starts.
			const savedRows = localSettled.then(sessionRows).then(add(saved));
			const [local, reachable, sessions] = await Promise.allSettled([localRows, peerRows, savedRows]);
			// PICK-38: a batch with no peer to ask supplied no successful answer.
			if (local.status === 'rejected' && (!peers.length || reachable.status === 'rejected') && sessions.status === 'rejected') {
				throw new Error(vscode.l10n.t("Facade Code could not load agents or saved sessions: {0}. Use Resume Agent to try again.", clauseOf(messageOf(local.reason))));
			}
			if (!seen.size) {
				return { items: [], placeholder: vscode.l10n.t("No agents or saved sessions are available to resume. Use New Agent to start one.") };
			}
			await refreshPlaces(deps, [...ended, ...saved].map(({ candidate }) => ({ machine: candidate.machine_id, folder: candidate.folder })));
			const refreshed = items();
			return descriptionsChanged(shown, refreshed) ? { items: refreshed } : undefined;
		}
	});
	if (picked && picked !== BACK && 'candidate' in picked.item) {
		const row = picked.item as ResumeRow;
		flow.close();
		try {
			const run = await deps.resume(row.candidate);
			if (run !== undefined) { deps.select(run); }
		} catch (error) {
			const settingsFile = settingsFileCaused(error);
			deps.notifyError(failureText('resume', row.target, error, settingsFile), { settingsFile });
		}
	}
}

interface RunningRow extends AgentRow {
	readonly run: RunId;
}

/**
 * Go to Agent (PICK-41, PICK-42): the `agents` watch's running agents of every reachable machine, grouped by machine, the newest
 * first; choosing one opens its terminal and selects its card.
 */
async function goToAgent(deps: AgentPickerDeps, flow: Flow): Promise<void> {
	const picked = await pickLoaded<RunningRow | vscode.QuickPickItem>(flow, notifier(deps), {
		title: vscode.l10n.t("Go to Agent"),
		placeholder: vscode.l10n.t("Select a running agent to open its terminal"),
		matchesHidden: (row, query) => 'run' in row && matchesAgentRow(row as RunningRow, query),
		key: row => 'run' in row ? String(row.run) : undefined,
		load: async draw => {
			try {
				await deps.ready;
			} catch (error) {
				throw new Error(vscode.l10n.t("Facade Code could not load running agents: {0}. Reload the window and try again.", clauseOf(messageOf(error))));
			}
			const running = deps.agents.list().filter((facts): facts is RunFacts & Required<Pick<RunFacts, 'framework'>> =>
				facts.framework !== undefined);
			const nameOf = (machine: string) => machineNameOf(deps, machine);
			const isRepeated = repeatedOnMachine(running.map(facts => ({ machine: facts.framework.reference.machine_id, name: facts.name })));
			const rows = () => byMachineNewest(running.map(facts => {
				const machine = facts.framework.reference.machine_id;
				const name = facts.name.trim();
				const title = facts.title?.trim();
				const reference = facts.address ?? '';
				const row: RunningRow = {
					label: rowText(name || sessionLabel(title), isRepeated(machine, name) ? facts.framework.reference.agent_id : undefined),
					description: agentDescription(deps, facts.cli, machine, facts.cwd, facts.startedAt, title),
					...cliIconOf(deps, facts.cli),
					cli: facts.cli,
					searchText: [facts.cwd, reference, title, nameOf(machine)].join(' '),
					run: facts.id
				};
				return { machine, at: facts.startedAt ?? -Infinity, row };
			}), deps.hostMachineId(), nameOf);
			if (!running.length) { return { items: [], placeholder: vscode.l10n.t("No agents are running. Start a new agent or resume a previous session.") }; }
			const shown = rows();
			draw({ items: shown });
			await refreshPlaces(deps, running.map(facts => ({ machine: facts.framework.reference.machine_id, folder: facts.cwd })));
			const refreshed = rows();
			return descriptionsChanged(shown, refreshed) ? { items: refreshed } : undefined;
		}
	});
	if (picked && picked !== BACK && 'run' in picked.item) {
		const { run } = picked.item as RunningRow;
		flow.close();
		try {
			if (await deps.agents.open(run)) { deps.select(run); }
		} catch (error) {
			deps.notifyError(messageOf(error));
		}
	}
}

/** A machine's state as Manage Machines says it; none for this machine, always online (PICK-47). */
function machineStateText(state: MachineState): string {
	switch (state) {
		case 'online': return vscode.l10n.t("Online");
		case 'connecting': return vscode.l10n.t("Connecting…");
		case 'disconnected': return vscode.l10n.t("Disconnected");
		case 'sleeping': return vscode.l10n.t("Sleeping");
		case 'unreachable': return vscode.l10n.t("Unavailable");
		case 'ssh_interaction_required': return vscode.l10n.t("Sign-in required");
	}
}

type MachineRow = vscode.QuickPickItem & ({ readonly machine: MachineInfo } | { readonly add: true });

/**
 * `facade machine add`'s words from what was typed (PICK-49). Shell takes its own options before the SSH target and options and
 * passes everything after them to ssh, so `--bidirectional`, which is Shell's, goes first wherever it was typed.
 */
export function addMachineArguments(typed: string): string[] {
	const words = typed.trim().split(/\s+/u);
	const bidirectional = words.includes('--bidirectional') ? ['--bidirectional'] : [];
	return ['add', ...bidirectional, ...words.filter(word => word !== '--bidirectional')];
}
type MachineAction = vscode.QuickPickItem & { readonly does: 'signIn' | 'ssh' | 'rename' | 'remove' };

/**
 * Manage Machines (PICK-47): this computer's machines, managed through Shell's own `facade machine` commands;
 * the editor only opens their terminals and draws their pickers.
 */
async function manageMachines(deps: AgentPickerDeps, flow: Flow): Promise<void> {
	const title = vscode.l10n.t("Manage Machines");
	let last: string | undefined;
	for (;;) {
		const host = deps.hostMachineId();
		const machines = [...deps.machines()].sort((a, b) =>
			Number(b.machine_id === host) - Number(a.machine_id === host) || a.name.localeCompare(b.name));
		const rows: MachineRow[] = machines.map(machine => machine.machine_id === host
			? { label: vscode.l10n.t("{0} · Local", plainText(machineNameOf(deps, machine.machine_id))), iconPath: machineIcon('local'), machine }
			: { label: plainText(machine.name), description: machineStateText(machine.state), iconPath: machineIcon('remote'), machine });
		const add: MachineRow = { label: vscode.l10n.t("Add Machine..."), iconPath: new vscode.ThemeIcon('add'), add: true };
		const items: (MachineRow | vscode.QuickPickItem)[] = [...rows, { kind: vscode.QuickPickItemKind.Separator, label: vscode.l10n.t("Options") }, add];
		const picked = await flow.pick<MachineRow | vscode.QuickPickItem>({
			title, placeholder: vscode.l10n.t("Select a machine to manage"), items,
			active: rows.find(row => 'machine' in row && row.machine.machine_id === last) ?? rows[0]
		});
		if (!picked || picked === BACK) { return; }
		const row = picked.item as MachineRow;
		if ('add' in row) {
			const typed = await flow.text({
				title: vscode.l10n.t("Manage Machines · Add"), value: '', back: true,
				placeholder: vscode.l10n.t("Enter an SSH destination (user@host). Use --bidirectional to let the host connect back."),
				validate: value => value.trim() ? undefined : vscode.l10n.t("Enter an SSH destination")
			});
			if (typed === undefined) { return; }
			if (typed === BACK) { continue; }
			flow.close();
			deps.facade.terminal(vscode.l10n.t("Add Machine"), addMachineArguments(typed));
			return;
		}
		last = row.machine.machine_id;
		const done = await manageMachine(deps, flow, row.machine, row.machine.machine_id === host);
		if (done) { return; }
	}
}

/** One machine's step; true where it ended the flow, false to return to the machines. */
async function manageMachine(deps: AgentPickerDeps, flow: Flow, machine: MachineInfo, local: boolean): Promise<boolean> {
	const host = deps.hostMachineId();
	const name = machine.name;
	const displayName = plainText(machineNameOf(deps, machine.machine_id));
	// This machine's saved SSH connection to it, which Facade Framework lists on this machine's own row, as Shell's `machine list`
	// reads it: another machine's row holds that machine's own connections
	const connection = local ? undefined : deps.machines().find(each => each.machine_id === host)?.connections.find(each =>
		each.kind === 'saved' && each.initiator_machine_id === host && each.machine_id === machine.machine_id && each.transport);
	const saved = connection?.transport;
	// The command Facade Framework gives where it needs a sign-in: `facade machine add` with its home and SSH arguments
	const signIn = connection?.ssh_interaction?.command;
	for (;;) {
		const actions: MachineAction[] = [
			...signIn ? [{ label: vscode.l10n.t("Sign In..."), iconPath: new vscode.ThemeIcon('sign-in'), does: 'signIn' as const }] : [],
			...saved ? [{ label: vscode.l10n.t("Open SSH Terminal"), iconPath: new vscode.ThemeIcon('terminal'), does: 'ssh' as const }] : [],
			{ label: vscode.l10n.t("Rename..."), iconPath: new vscode.ThemeIcon('edit'), does: 'rename' as const },
			...saved ? [{ label: vscode.l10n.t("Remove..."), iconPath: new vscode.ThemeIcon('trash'), does: 'remove' as const }] : []
		];
		const picked = await flow.pick({
			title: local
				? vscode.l10n.t("Manage Machines · {0} (Local)", displayName)
				: vscode.l10n.t("Manage Machines · {0} ({1})", plainText(name), machineStateText(machine.state)),
			placeholder: local || !machine.ssh_error ? vscode.l10n.t("Select an action") : machine.ssh_error,
			items: actions,
			back: true
		});
		if (!picked) { return true; }
		if (picked === BACK) { return false; }
		switch (picked.item.does) {
			case 'signIn':
				flow.close();
				// Its words after `facade machine`
				deps.facade.terminal(vscode.l10n.t("Sign In to {0}", name), signIn!.slice(2));
				return true;
			case 'ssh':
				flow.close();
				// The saved SSH arguments are whole, the destination among them; none where it needs none (DAPI-37)
				vscode.window.createTerminal({
					name: vscode.l10n.t("SSH · {0}", name), shellPath: 'ssh', shellArgs: saved!.ssh_args.length ? [...saved!.ssh_args] : [saved!.ssh_destination]
				}).show();
				return true;
			case 'rename': {
				const typed = await flow.text({
					title: vscode.l10n.t("Manage Machines · Rename"), value: name, back: true,
					placeholder: vscode.l10n.t("Enter a new machine name. It appears after @ in agent addresses.")
				});
				if (typed === undefined) { return true; }
				if (typed === BACK) { continue; }
				const renamed = typed.trim();
				if (renamed !== name) {
					// Facade Framework's `machine.rename`, which refuses a name SHELL-20 does not allow and says why (rule 1)
					await step(deps, flow, () => deps.renameMachine(machine.selector, renamed), error => failureText('rename', name, error));
				}
				return false;
			}
			case 'remove': {
				const remove = vscode.l10n.t("Remove Connection");
				const both = vscode.l10n.t("Remove Both Connections");
				const chosen = await flow.aside(() => vscode.window.showWarningMessage(vscode.l10n.t("Remove the connection to {0}?", name), {
					modal: true,
					detail: vscode.l10n.t("Remove Connection deletes the saved connection to {0} and tries to remove this machine’s SSH key from {0}. Access from {0} to this machine stays unchanged.\n\nRemove Both Connections also tries to remove the reverse connection and revoke SSH access from {0} to this machine.\n\nAgents on {0} keep running.", name)
				}, remove, both));
				if (chosen === remove || chosen === both) {
					await removeMachine(deps, flow, machine.selector, name, chosen === both ? 'bidirectional' : 'plain');
				}
				return false;
			}
		}
	}
}

/**
 * Removes a machine through Facade Framework, which does what `facade machine remove` does (SEC-36, SEC-37), asks for
 * administrator permission where this machine's key file needs it, and says what could not be removed (PICK-52).
 */
async function removeMachine(deps: AgentPickerDeps, flow: Flow, selector: string, name: string, scope: RemovalScope): Promise<void> {
	let removed: Removal | undefined;
	let keyStays = false;
	await step(deps, flow, async () => {
		removed = await deps.removeMachine(selector, scope);
		keyStays = removed.authorization?.status === 'requires_administrator' && !await deps.facade.removeKey(removed.machine_id);
	}, error => failureText('removeMachine', name, error));
	if (!removed) {
		return;
	}
	const there = removed.there;
	if (there?.status === 'refused') {
		deps.notifyWarning(vscode.l10n.t("Removed the connection to {0}. The remote machine rejected this machine’s SSH key, so Facade Code could not verify the remote settings.", name));
	} else if (there && (there.status !== 'answered' || there.key?.status === 'failed')) {
		deps.notifyWarning(vscode.l10n.t("Removed the connection to {0}. Facade Code could not remove this machine’s SSH key from {0}: {1}. The key may still work.",
			name, clauseOf(there.reason ?? there.key?.reason ?? '')));
	}
	// A machine that did not answer removed nothing, its connection back to this machine included.
	const unanswered = scope === 'bidirectional' && there && there.status !== 'answered' && there.status !== 'refused';
	if (unanswered || there?.return_connection?.status === 'failed') {
		deps.notifyWarning(vscode.l10n.t("Removed the connection to {0}. Facade Code could not remove the connection from {0} to this machine: {1}.",
			name, clauseOf((unanswered ? there?.reason : there?.return_connection?.reason) ?? '')));
	}
	const retry = `facade machine remove --bidirectional ${removed.machine_id}`;
	if (keyStays) {
		deps.notifyWarning(vscode.l10n.t('{0} can still sign in to this machine. To remove its SSH key, open a terminal as an administrator and run "{1}".',
			name, retry));
	} else if (removed.authorization?.status === 'failed') {
		// PICK-52: the saved connection is gone, so the picker can no longer offer Remove.
		const next = vscode.l10n.t("Run '{0}' in a terminal.", retry);
		const reason = removed.authorization.reason?.trim() || vscode.l10n.t("Unknown");
		deps.notifyError(failureText('revokeAccess', name, new GuidedError(reason, next)));
	}
}

/** Changes a machine through Facade Framework with the step up busy; its failure says Facade Framework's own message (T234, T235). */
async function step(deps: AgentPickerDeps, flow: Flow, change: () => Promise<unknown>, words: (error: unknown) => string): Promise<void> {
	const failed = await flow.checking(() => change().then(() => undefined, (error: unknown) => error));
	if (failed !== undefined) {
		deps.notifyError(words(failed));
	}
}
