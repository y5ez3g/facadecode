/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// The panel's identifiers (PANEL-1.1, UX-3): every command has one `facade.` ID; `package.json` contributes the same set.

/** The panel's one webview view, in the activity-bar container `facade` (PANEL-1.1). */
export const PANEL_VIEW = 'facade.agents';

/** The public commands of UX-3.1 and the context-only ones of UX-3.2. */
export const COMMANDS = {
	newAgent: 'facade.newAgent',
	resumeAgent: 'facade.resumeAgent',
	goToAgent: 'facade.goToAgent',
	continueSession: 'facade.continueSession',
	pinAgent: 'facade.pinAgent',
	unpinAgent: 'facade.unpinAgent',
	openTerminal: 'facade.openTerminal',
	renameAgent: 'facade.renameAgent',
	stopAgent: 'facade.stopAgent',
	deleteAgent: 'facade.deleteAgent',
	copyAgentReference: 'facade.copyAgentReference',
	dismissAgent: 'facade.dismissAgent',
	/** The selected card's details, for the keyboard (PANEL-1.5, UX-2.3). */
	showAgentDetails: 'facade.showAgentDetails',
	filter: 'facade.filter',
	/** Open Facade Extension's section in the editor's Settings (CONFIGURATION-1.2). */
	openSettings: 'facade.openSettings',
	manageMachines: 'facade.manageMachines',
	installCommand: 'facade.installCommand',
	/** Registered by the host: the settings file opened, made first where there is none (CONFIGURATION-1.2, 1.3). */
	openSettingsFile: 'facade.openSettingsFile',
	/** Registered by the host, which has the CLIs' launch and the agents log (CLIS-4.1, ARCHITECTURE-3.3). */
	showAgentLaunch: 'facade.showAgentLaunch',
	showAgentsLog: 'facade.showAgentsLog',
	newWorktree: 'facade.newWorktree',
	moveUp: 'facade.moveUp',
	moveDown: 'facade.moveDown',
	/** Filter by Working Location as its title button shows it while a filter is on: filled (UX-3.2). */
	filterOn: 'facade.filterOn',
	revealAgent: 'facade.revealAgent'
} as const;

/** Commands the integration suite's build alone registers (UX-3.2): never in the manifest or the shipped bundle. */
export const TEST_COMMANDS = {
	state: 'facade.state',
	selectRow: 'facade.selectRow',
	probe: 'facade.probe'
} as const;

/** Context keys from the panel's state (UX-3.2). */
export const CONTEXT = {
	hasAgents: 'facade.hasAgents',
	agentSelected: 'facade.agentSelected',
	agentSelectedRunning: 'facade.agentSelectedRunning',
	agentSelectedPinned: 'facade.agentSelectedPinned',
	agentSelectedPinnable: 'facade.agentSelectedPinnable',
	/** The selected card can move up, or down, in its area among the shown cards (PANEL-2.1, UX-3.2). */
	agentSelectedCanMoveUp: 'facade.agentSelectedCanMoveUp',
	agentSelectedCanMoveDown: 'facade.agentSelectedCanMoveDown',
	/** The selected agent's card is shown: no filter hides it (PANEL-2.3). */
	agentSelectedVisible: 'facade.agentSelectedVisible',
	filtered: 'facade.filtered',
	/** The window's one place to work holds every agent: there is no location to filter by (PANEL-2.3). */
	onePlace: 'facade.onePlace',
	/** `facade` is not on the terminals' PATH and Install has not put it there: Install is offered (ARCHITECTURE-6.6). */
	facadeCommandMissing: 'facade.facadeCommandMissing'
} as const;
