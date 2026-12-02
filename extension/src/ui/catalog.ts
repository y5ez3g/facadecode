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
	pinAgent: 'facade.pinAgent',
	unpinAgent: 'facade.unpinAgent',
	renameAgent: 'facade.renameAgent',
	stopAgent: 'facade.stopAgent',
	/** The selected card's details, for the keyboard (PANEL-1.5, UX-2.3). */
	showAgentDetails: 'facade.showAgentDetails',
	filter: 'facade.filter',
	/** Open Facade Extension's section in the editor's Settings (CONFIGURATION-1.2). */
	openSettings: 'facade.openSettings',
	manageMachines: 'facade.manageMachines',
	installCommand: 'facade.installCommand',
	/** Registered by the host: the settings file opened, made first where there is none (CONFIGURATION-1.2, 1.3). */
	openSettingsFile: 'facade.openSettingsFile',
	moveUp: 'facade.moveUp',
	moveDown: 'facade.moveDown'
} as const;

/** Commands the integration suite's build alone registers (UX-3.2): never in the manifest or the shipped bundle. */
export const TEST_COMMANDS = {
	state: 'facade.state',
	selectRow: 'facade.selectRow',
	/** Opens the terminal of the agent `{ run_id }` names. */
	openAgent: 'facade.openAgent',
	probe: 'facade.probe'
} as const;

/** Context keys from the panel's state (UX-3.2). */
export const CONTEXT = {
	hasAgents: 'facade.hasAgents',
	agentSelected: 'facade.agentSelected',
	agentSelectedPinned: 'facade.agentSelectedPinned',
	agentSelectedPinnable: 'facade.agentSelectedPinnable',
	/** The selected card can move up, or down, in its area among the shown cards (PANEL-2.1, UX-3.2). */
	agentSelectedCanMoveUp: 'facade.agentSelectedCanMoveUp',
	agentSelectedCanMoveDown: 'facade.agentSelectedCanMoveDown',
	/** The selected agent's card is shown: no filter hides it (PANEL-2.3). */
	agentSelectedVisible: 'facade.agentSelectedVisible',
	/** `facade` is not on the terminals' PATH and Install has not put it there: Install is offered (ARCHITECTURE-6.6). */
	facadeCommandMissing: 'facade.facadeCommandMissing'
} as const;
