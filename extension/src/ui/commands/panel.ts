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

/** Defined by the build: true only in the integration suite's build, whose test commands the shipped one has none of (UX-3.2). */
declare const FACADE_TEST_MODE: boolean;

export interface FrameworkUiDeps {
	readonly agents: Pick<Agents, 'list' | 'get' | 'onDidChange' | 'pins' | 'reorderPins'> & FrameworkCardActions;
	readonly pickers: Omit<FrameworkPickerDeps, 'select' | 'locations' | 'media'>;
	readonly locations: LocationCatalog;
	readonly workspaceState: ConstructorParameters<typeof PanelPrefs>[0];
	readonly onDidActivate: Event<RunId | undefined>;
	/** facade.json was saved, created or removed: the cards' icons and New Agent's kept CLI lists may have changed (CONFIGURATION-2.4, PICK-18). */
	readonly onDidChangeSettings: Event<void>;
	readonly openSettings: () => Promise<void>;
	readonly extensionUri: vscode.Uri;
	readonly log: LogPort;
	readonly notifyError: HumanPort['error'];
	readonly ready: Promise<unknown>;
	readonly motion: (reduced: boolean) => void;
}

export interface PanelUi {
	readonly disposables: vscode.Disposable[];
	/** PANEL-2.3's Auto for any running agent's facts. */
	readonly shownInThisWorkspace: (facts: RunFacts) => boolean;
}

/**
 * The panel and its commands (PANEL, UX-3.1): the model, the view and the agent pickers, the island's commands, and what the page's
 * actions do - each on its card's own run, revalidated (PANEL-3.1).
 */
export function registerPanelUi(deps: FrameworkUiDeps): PanelUi {
	const { agents, locations } = deps;
	const hostMachineId = deps.pickers.hostMachineId;
	const machineName = (machine: string) => deps.pickers.machines().find(row => row.machine_id === machine)?.name;
	const model = new PanelModel({
		agents, locations, hostMachineId,
		prefs: new PanelPrefs(deps.workspaceState, deps.log),
		words: cardWords(),
		ready: deps.ready,
		place: run => placeOfRun(deps, run, false),
		details: run => detailsOf(deps, run),
		focused: () => vscode.window.state.focused,
		icons: () => deps.pickers.icons
	});
	const media = vscode.Uri.joinPath(deps.extensionUri, 'media');
	// New Agent stays Launch's flow; the agent pickers and the commands on one agent are createAgentPickers' (PANEL-4.2)
	const launch = createFrameworkPickers({ ...deps.pickers, locations, media, select: run => model.select(run) });
	// PICK-18: once the workspace is loaded, keep the CLI list the first New Agent opens with.
	void deps.ready.then(() => launch.prefetch(), () => undefined);
	const pickers = createAgentPickers({
		listResumes: deps.pickers.listResumes,
		facade: deps.pickers.facade,
		renameMachine: deps.pickers.renameMachine,
		removeMachine: deps.pickers.removeMachine,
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
		notifyError: deps.notifyError
	});
	/** A palette command on one agent: the run its card's menu names, else the selected card's; never another (UX-3.1). */
	const onAgent = (id: string, does: (run: RunId) => unknown) => vscode.commands.registerCommand(id, (arg?: unknown) => {
		const run = targetOf(arg, model, agents, true);
		return run === undefined ? undefined : does(run);
	});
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
			vscode.window.registerWebviewViewProvider(PANEL_VIEW, view),
			deps.onDidActivate(run => model.activated(run)),
			deps.onDidChangeSettings(() => { model.refresh(); launch.settingsChanged(); }),
			vscode.window.onDidChangeWindowState(state => model.focusChanged(state.focused)),
			vscode.commands.registerCommand(COMMANDS.newAgent, () => launch.newAgent()),
			vscode.commands.registerCommand(COMMANDS.resumeAgent, () => pickers.resumeAgent()),
			vscode.commands.registerCommand(COMMANDS.goToAgent, () => pickers.goToAgent()),
			vscode.commands.registerCommand(COMMANDS.manageMachines, () => pickers.manageMachines()),
			vscode.commands.registerCommand(COMMANDS.filter, () => pickFilter(model, { hostMachineId, machineName })),
			onAgent(COMMANDS.showAgentDetails, run => view.showDetails(run)),
			onAgent(COMMANDS.renameAgent, run => pickers.renameAgent(run)),
			onAgent(COMMANDS.stopAgent, run => pickers.stopAgent(run)),
			onAgent(COMMANDS.pinAgent, run => pickers.setPinned(run, true)),
			onAgent(COMMANDS.unpinAgent, run => pickers.setPinned(run, false)),
			onAgent(COMMANDS.moveUp, run => model.move(run, -1)),
			onAgent(COMMANDS.moveDown, run => model.move(run, 1)),
			...registerTestUi(model, view, agents)
		],
		shownInThisWorkspace: facts => model.shownInThisWorkspace(facts)
	};
}

/**
 * Where a card's agent works, as its details say it (PANEL-1.5): its folder's location as `location.list` reported it on its machine,
 * from memory, named as WORKTREES-1.2 names a location for the details - ` · {machine}` after the context for an agent on another
 * machine. None where memory has no report for the folder, unless `orFolder`: then the folder itself.
 */
function placeOfRun(deps: FrameworkUiDeps, run: RunId, orFolder: boolean): DetailPlace | undefined {
	const facts = deps.agents.get(run);
	const framework = facts?.framework;
	if (!facts || !framework || !facts.cwd) { return undefined; }
	const machine = framework.reference.machine_id;
	const location = deps.locations.locationAt(machine, facts.cwd) ?? (orFolder ? deps.locations.placeOf(machine, facts.cwd) : undefined);
	if (!location) { return undefined; }
	const place = placeTextOf(location, deps.pickers.hostMachineId());
	const elsewhere = framework.local === false ? framework.machine ?? machine : '';
	return { icon: place.icon, name: place.detailName, context: [place.context, elsewhere].filter(Boolean).join(' · ') };
}

/**
 * Where a card's agent works, for details that wait for it (PANEL-1.5): memory had no report for its folder, so it is read on its
 * machine first; where that read fails, the details name the folder itself, so that they still show.
 */
async function detailsOf(deps: FrameworkUiDeps, run: RunId): Promise<DetailFacts | undefined> {
	const facts = deps.agents.get(run);
	const machine = facts?.framework?.reference.machine_id;
	if (!facts || machine === undefined) { return undefined; }
	if (!placeOfRun(deps, run, false)) {
		await deps.locations.refresh([{ machine, folder: facts.cwd }]).catch((error: unknown) => {
			deps.log.event(`Could not read the location of ${facts.address ?? run}: ${error instanceof Error ? error.message : String(error)}`);
		});
	}
	const place = placeOfRun(deps, run, true);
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
