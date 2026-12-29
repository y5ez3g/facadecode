/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import type { Agents, Event, HumanPort, LocationCatalog, LogPort, RunFacts, RunId } from '../../core/ports';
import type { Act, DetailFacts, DetailPlace, Outcome } from '../../webview/protocol';
import { cardWords } from '../cardView';
import { COMMANDS, PANEL_VIEW, TEST_COMMANDS } from '../catalog';
import { PanelModel } from '../model';
import { PanelPrefs } from '../order';
import { PanelView } from '../panel';
import { pickFilter } from '../pickers/filter';
import { createAgentPickers, createFrameworkPickers, type FrameworkPickerDeps } from '../pickers/framework';
import { placeTextOf } from '../pickers/location';
import { targetOf, type FrameworkCardActions } from './agent';

/** Defined by the build: true only in the integration suite's build, whose test commands the shipped one has none of (DEV-8). */
declare const FACADE_TEST_MODE: boolean;

export interface FrameworkUiDeps {
	readonly agents: Pick<Agents, 'list' | 'get' | 'onDidChange' | 'pins' | 'reorderPins'> & FrameworkCardActions;
	readonly pickers: Omit<FrameworkPickerDeps, 'select' | 'locations' | 'media' | 'log' | 'projectRanks'>;
	readonly locations: LocationCatalog;
	readonly workspaceState: ConstructorParameters<typeof PanelPrefs>[0];
	readonly onDidActivate: Event<RunId | undefined>;
	/** facade.json was saved, created or removed: the cards' icons and New Agent's kept CLI lists may have changed (VIEW-16, PICK-18). */
	readonly onDidChangeSettings: Event<void>;
	/** The icon each CLI shows, from one reading of facade.json now: the cards are drawn from one reading each time (VIEW-16). */
	readonly icons: () => (cli: string) => string;
	readonly openSettings: () => Promise<void>;
	readonly extensionUri: vscode.Uri;
	readonly log: LogPort;
	readonly notifyError: HumanPort['error'];
	readonly ready: Promise<unknown>;
	readonly motion: (reduced: boolean) => void;
}

export interface PanelUi {
	readonly disposables: vscode.Disposable[];
	/** PICK-11's Auto for any running agent's facts. */
	readonly shownInThisWorkspace: (facts: RunFacts) => boolean;
}

/**
 * The panel and its commands (PANEL, CMD-1): the model, the view and the agent pickers, the island's commands, and what the page's
 * actions do - each on its card's own run, revalidated (VIEW-60).
 */
export function registerPanelUi(deps: FrameworkUiDeps): PanelUi {
	const { agents, locations } = deps;
	const hostMachineId = deps.pickers.hostMachineId;
	const machineName = (machine: string) => deps.pickers.machines().find(row => row.machine_id === machine)?.name;
	const model = new PanelModel({
		agents, locations, hostMachineId,
		style: () => vscode.workspace.getConfiguration().get('facade.agentListStyle') === 'contact' ? 'contact' : 'session',
		groupByFolder: () => vscode.workspace.getConfiguration().get('facade.groupAgentsByFolder', true),
		projectName: location => placeTextOf(location, hostMachineId()).name,
		machineName,
		// PICK-12: until the person chooses a filter, Auto in a window with a folder and All in one without
		prefs: new PanelPrefs(deps.workspaceState, deps.log, () => !vscode.workspace.workspaceFolders?.length),
		words: cardWords(),
		ready: deps.ready,
		place: run => placeOfRun(deps, run),
		details: run => detailsOf(deps, run),
		focused: () => vscode.window.state.focused,
		icons: deps.icons
	});
	const media = vscode.Uri.joinPath(deps.extensionUri, 'media');
	// New Agent stays Launch's flow; the agent pickers and the commands on one agent are createAgentPickers' (VIEW-44)
	const launch = createFrameworkPickers({
		...deps.pickers, locations, media, projectRanks: () => model.projectRanks(),
		log: line => deps.log.event(line), select: run => model.select(run)
	});
	// PICK-18: once the workspace is loaded, keep the CLI list the first New Agent opens with.
	void deps.ready.then(() => launch.prefetch(), () => undefined);
	const pickers = createAgentPickers({
		listResumes: deps.pickers.listResumes,
		facade: deps.pickers.facade,
		renameMachine: deps.pickers.renameMachine,
		removeMachine: deps.pickers.removeMachine,
		notifyWarning: deps.pickers.notifyWarning,
		hostMachineId,
		machines: deps.pickers.machines,
		locations,
		agents,
		ready: deps.ready,
		resume: deps.pickers.resume,
		select: run => model.select(run),
		repeated: run => model.repeated(run),
		icons: deps.pickers.icons,
		media,
		log: line => deps.log.event(line),
		notifyError: deps.notifyError
	});
	/** A palette command on one agent: the run its card's menu names, else the selected card's; never another (CMD-7). */
	const onAgent = (id: string, does: (run: RunId) => unknown) => vscode.commands.registerCommand(id, (arg?: unknown) => {
		const run = targetOf(arg, model, agents, true);
		return run === undefined ? undefined : does(run);
	});
	// A project menu is never a command on the selected card, even if the heading is gone (CMD-4).
	const onProject = (does: (key: string) => unknown) => (arg?: unknown) => {
		if (arg && typeof arg === 'object' && 'projectKey' in arg && typeof arg.projectKey === 'string') {
			return does(arg.projectKey);
		}
		return undefined;
	};
	const act = async (what: Act, run: string | undefined): Promise<Outcome['reason'] | undefined> => {
		try {
			switch (what) {
				case 'open': {
					if (run === undefined || !agents.get(run)) { return 'gone'; }
					const opened = await agents.open(run);
					if (opened) { model.select(run); }
					return opened ? undefined : 'failed';
				}
				case 'new':
					await launch.newAgent();
					return undefined;
				case 'resume':
					await pickers.resumeAgent();
					return undefined;
				case 'showAll':
					model.setFilter({ kind: 'all' });
					return undefined;
				case 'rename':
					if (run === undefined || !agents.get(run)) { return 'gone'; }
					await pickers.renameAgent(run);
					void vscode.commands.executeCommand(`${PANEL_VIEW}.focus`);
					return undefined;
				case 'pin':
				case 'unpin':
					if (run === undefined || !agents.get(run)) { return 'gone'; }
					await pickers.setPinned(run, what === 'pin');
					return undefined;
			}
		} catch (error) {
			deps.pickers.notifyError(error);
			return 'failed';
		}
	};
	const view = new PanelView(deps.extensionUri, model, act, deps.log, deps.motion);
	return {
		disposables: [
			model, view,
			vscode.workspace.onDidChangeConfiguration(change => {
				if (change.affectsConfiguration('facade.agentListStyle') || change.affectsConfiguration('facade.groupAgentsByFolder')) { model.refresh(); }
			}),
			// VIEW-62: switching sidebar views keeps the list ready to paint.
			vscode.window.registerWebviewViewProvider(PANEL_VIEW, view, { webviewOptions: { retainContextWhenHidden: true } }),
			deps.onDidActivate(run => model.activated(run)),
			deps.onDidChangeSettings(() => { model.refresh(); launch.settingsChanged(); }),
			vscode.window.onDidChangeWindowState(state => model.focusChanged(state.focused)),
			// PICK-12: a window can gain or lose its folders with its extensions running on, as Devin's agent workspaces do
			vscode.workspace.onDidChangeWorkspaceFolders(() => model.foldersChanged()),
			vscode.commands.registerCommand(COMMANDS.newAgent, () => launch.newAgent()),
			vscode.commands.registerCommand(COMMANDS.resumeAgent, () => pickers.resumeAgent()),
			vscode.commands.registerCommand(COMMANDS.newAgentHere, (arg: unknown) => {
				const here = model.menuLocation(arg);
				return here && launch.newAgent(here);
			}),
			vscode.commands.registerCommand(COMMANDS.resumeAgentHere, (arg: unknown) => {
				const here = model.menuLocation(arg);
				return here && pickers.resumeAgent(here);
			}),
			vscode.commands.registerCommand(COMMANDS.goToAgent, () => pickers.goToAgent()),
			vscode.commands.registerCommand(COMMANDS.manageMachines, () => pickers.manageMachines()),
			vscode.commands.registerCommand(COMMANDS.filter, () => pickFilter(model, { hostMachineId, machineName, refresh: places => locations.refresh(places).catch(error => deps.log.event(`Could not refresh filter locations: ${String(error)}`)) })),
			onAgent(COMMANDS.showAgentDetails, run => view.showDetails(run)),
			onAgent(COMMANDS.renameAgent, run => pickers.renameAgent(run)),
			onAgent(COMMANDS.stopAgent, run => pickers.stopAgent(run)),
			onAgent(COMMANDS.pinAgent, run => pickers.setPinned(run, true)),
			onAgent(COMMANDS.unpinAgent, run => pickers.setPinned(run, false)),
			onAgent(COMMANDS.moveUp, run => model.move(run, -1)),
			onAgent(COMMANDS.moveDown, run => model.move(run, 1)),
			vscode.commands.registerCommand(COMMANDS.moveProjectUp, onProject(key => model.moveProject(key, -1))),
			vscode.commands.registerCommand(COMMANDS.moveProjectDown, onProject(key => model.moveProject(key, 1))),
			vscode.commands.registerCommand(COMMANDS.stopProjectAgents, onProject(key => key === 'pinned' ? undefined : stopProjectAgents(model, key, run => pickers.stopAgent(run)))),
			vscode.commands.registerCommand(COMMANDS.stopPinnedAgents, onProject(key => key === 'pinned' ? stopProjectAgents(model, key, run => pickers.stopAgent(run)) : undefined)),
			...registerTestUi(model, view, agents)
		],
		shownInThisWorkspace: facts => model.shownInThisWorkspace(facts)
	};
}

/** VIEW-44: the group is resolved once at invocation, before any stop changes the list. */
export async function stopProjectAgents(model: Pick<PanelModel, 'projectMembers'>, key: string, stop: (run: RunId) => Promise<void>): Promise<void> {
	await Promise.all(model.projectMembers(key).map(stop));
}

/**
 * Where a card's agent works, as its details say it (VIEW-33): its folder's location as `location.list` reported it on its machine,
 * from memory, with the folder itself as a fallback. Another machine follows the context.
 */
function placeOfRun(deps: FrameworkUiDeps, run: RunId): DetailPlace | undefined {
	const facts = deps.agents.get(run);
	const framework = facts?.framework;
	if (!facts || !framework || !facts.cwd) { return undefined; }
	const machine = framework.reference.machine_id;
	const location = deps.locations.placeOf(machine, facts.cwd);
	const place = placeTextOf(location, deps.pickers.hostMachineId());
	const elsewhere = framework.local === false ? framework.machine ?? machine : '';
	return { icon: place.icon, name: place.name, context: [place.context, elsewhere].filter(Boolean).join(' · ') };
}

/**
 * Refresh the location each time the details open. The card already carries a location for the first draw (VIEW-33).
 */
async function detailsOf(deps: FrameworkUiDeps, run: RunId): Promise<DetailFacts | undefined> {
	const facts = deps.agents.get(run);
	const machine = facts?.framework?.reference.machine_id;
	if (!facts || machine === undefined) { return undefined; }
	await deps.locations.refresh([{ machine, folder: facts.cwd }]).catch((error: unknown) => {
		deps.log.event(`Could not read the location of ${facts.address ?? run}: ${error instanceof Error ? error.message : String(error)}`);
	});
	const place = placeOfRun(deps, run);
	return { runId: run, ...place ? { place } : {} };
}

function registerTestUi(model: PanelModel, view: PanelView, agents: Pick<Agents, 'get'> & Pick<FrameworkCardActions, 'open'>): vscode.Disposable[] {
	return typeof FACADE_TEST_MODE !== 'undefined' && FACADE_TEST_MODE ? [
		vscode.commands.registerCommand(TEST_COMMANDS.state, () => model.state()),
		vscode.commands.registerCommand(TEST_COMMANDS.selectRow, (arg?: unknown) => {
			const run = targetOf(arg, model, agents, false);
			if (run !== undefined) { model.select(run); }
		}),
		// `{ run_id }`: true where its terminal opened, its card selected as a click on it does
		vscode.commands.registerCommand(TEST_COMMANDS.openAgent, async (arg?: unknown) => {
			const run = targetOf(arg, model, agents, false);
			const opened = run !== undefined && await agents.open(run);
			if (opened) { model.select(run); }
			return opened;
		}),
		vscode.commands.registerCommand(TEST_COMMANDS.probe, (args: { readonly op: string; readonly selector: string; readonly index?: number }) => view.probe(args))
	] : [];
}
