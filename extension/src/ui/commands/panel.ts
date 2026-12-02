/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import type { Agents, Event, HumanPort, LocationCatalog, LogPort, RunFacts, RunId } from '../../core/ports';
import type { Act, DetailFacts, Outcome } from '../../webview/protocol';
import { cardWords } from '../cardView';
import { COMMANDS, PANEL_VIEW, TEST_COMMANDS } from '../catalog';
import { PanelModel } from '../model';
import { PanelPrefs } from '../order';
import { PanelView } from '../panel';
import { pickFilter } from '../pickers/filter';
import { createFrameworkPickers, type FrameworkPickerDeps } from '../pickers/framework';
import { placeTextOf } from '../pickers/location';
import { registerFrameworkAgentCommands, targetOf, type FrameworkCardActions } from './agent';

/** Defined by the build: true only in the integration suite's build, whose test commands the shipped one has none of (UX-3.2). */
declare const FACADE_TEST_MODE: boolean;

export interface FrameworkUiDeps {
	readonly agents: Pick<Agents, 'list' | 'get' | 'onDidChange' | 'pins' | 'reorderPins'> & FrameworkCardActions & {
		/** The title its CLI set, as `agent.inspect` gives it (PANEL-1.5). */
		title(run: RunId): Promise<string | undefined>;
	};
	readonly pickers: Omit<FrameworkPickerDeps, 'select' | 'locations' | 'media'>;
	readonly locations: LocationCatalog;
	readonly workspaceState: ConstructorParameters<typeof PanelPrefs>[0];
	readonly onDidActivate: Event<RunId | undefined>;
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
		details: run => detailsOf(deps, run),
		focused: () => vscode.window.state.focused,
		icons: () => deps.pickers.icons
	});
	const pickers = createFrameworkPickers({
		...deps.pickers, locations,
		media: vscode.Uri.joinPath(deps.extensionUri, 'media'),
		select: run => model.select(run)
	});
	const actions: FrameworkCardActions = {
		open: async run => {
			const opened = await agents.open(run);
			if (opened) { model.select(run); }
			return opened;
		},
		stop: run => agents.stop(run),
		remove: run => agents.remove(run),
		setPinned: (run, pinned) => agents.setPinned(run, pinned),
		rename: (run, name) => agents.rename(run, name)
	};
	const act = async (what: Act, run: string | undefined): Promise<Outcome['reason'] | undefined> => {
		try {
			switch (what) {
				case 'open':
					if (run === undefined || !agents.get(run)) { return 'gone'; }
					return await actions.open(run) ? undefined : 'failed';
				case 'new':
					// At the filter's location where it checks exactly one (PANEL-1.2)
					await pickers.newAgent(model.startOfFilter());
					return undefined;
				case 'resume':
					await pickers.resumeAgent();
					return undefined;
				case 'showAll':
					model.setFilter({ kind: 'all' });
					return undefined;
				case 'rename':
					if (run === undefined || !agents.get(run)) { return 'gone'; }
					await vscode.commands.executeCommand(COMMANDS.renameAgent, { webview: PANEL_VIEW, webviewSection: 'agent', run_id: run, preventDefaultContextMenuItems: true });
					void vscode.commands.executeCommand(`${PANEL_VIEW}.focus`);
					return undefined;
				case 'pin':
				case 'unpin':
					if (run === undefined || !agents.get(run)) { return 'gone'; }
					await actions.setPinned(run, what === 'pin');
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
			vscode.window.onDidChangeWindowState(state => model.focusChanged(state.focused)),
			vscode.commands.registerCommand(COMMANDS.newAgent, () => pickers.newAgent()),
			vscode.commands.registerCommand(COMMANDS.resumeAgent, () => pickers.resumeAgent()),
			vscode.commands.registerCommand(COMMANDS.filter, () => pickFilter(model, { hostMachineId, machineName })),
			vscode.commands.registerCommand(COMMANDS.showAgentDetails, (arg?: unknown) => {
				const run = targetOf(arg, model, agents, true);
				return run === undefined ? undefined : view.showDetails(run);
			}),
			...registerFrameworkAgentCommands({
				model, agents, actions, notifyError: deps.notifyError, stopAgent: pickers.stopAgent
			}),
			...registerTestUi(model, view, agents)
		],
		shownInThisWorkspace: facts => model.shownInThisWorkspace(facts)
	};
}

/**
 * A card's details as they open (PANEL-1.5, 4.1): the title `agent.inspect` gives, `-` without one or where it cannot be read, and the
 * agent's folder read again on its machine, named as WORKTREES-1.2 names a location for the details - ` · {machine}` after the context
 * for an agent on another machine.
 */
async function detailsOf(deps: FrameworkUiDeps, run: RunId): Promise<DetailFacts | undefined> {
	const facts = deps.agents.get(run);
	const framework = facts?.framework;
	if (!facts || !framework) { return undefined; }
	const machine = framework.reference.machine_id;
	const [title] = await Promise.all([
		deps.agents.title(run).catch(() => undefined),
		deps.locations.refresh([{ machine, folder: facts.cwd }]).catch((error: unknown) => {
			deps.log.event(`Could not read the location of ${facts.address ?? run}: ${error instanceof Error ? error.message : String(error)}`);
		})
	]);
	const place = placeTextOf(deps.locations.placeOf(machine, facts.cwd), deps.pickers.hostMachineId());
	const elsewhere = framework.local === false ? framework.machine ?? machine : '';
	return {
		runId: run,
		title: title?.trim() || '-',
		place: { icon: place.icon, name: place.detailName, context: [place.context, elsewhere].filter(Boolean).join(' · ') }
	};
}

function registerTestUi(model: PanelModel, view: PanelView, agents: Pick<Agents, 'get'>): vscode.Disposable[] {
	return typeof FACADE_TEST_MODE !== 'undefined' && FACADE_TEST_MODE ? [
		vscode.commands.registerCommand(TEST_COMMANDS.state, () => model.state()),
		vscode.commands.registerCommand(TEST_COMMANDS.selectRow, (arg?: unknown) => {
			const run = targetOf(arg, model, agents, false);
			if (run !== undefined) { model.select(run); }
		}),
		vscode.commands.registerCommand(TEST_COMMANDS.probe, (args: { readonly op: string; readonly selector: string; readonly index?: number }) => view.probe(args))
	] : [];
}
