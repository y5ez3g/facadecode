/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// The panel's identifiers (VIEW-1, CMD-1): every command has one `facade.` ID; `package.json` contributes the same set.

/** The panel's one webview view, in the activity-bar container `facade` (VIEW-1). */
export const PANEL_VIEW = 'facade.agents';

/** The public commands of CMD-1 and the context-only ones of CMD-1. */
export const COMMANDS = {
	newAgent: 'facade.newAgent',
	resumeAgent: 'facade.resumeAgent',
	goToAgent: 'facade.goToAgent',
	pinAgent: 'facade.pinAgent',
	unpinAgent: 'facade.unpinAgent',
	renameAgent: 'facade.renameAgent',
	stopAgent: 'facade.stopAgent',
	/** The selected card's details, for the keyboard (VIEW-37). */
	showAgentDetails: 'facade.showAgentDetails',
	filter: 'facade.filter',
	/** Open Facade Extension's section in the editor's Settings (CMD-10). */
	openSettings: 'facade.openSettings',
	manageMachines: 'facade.manageMachines',
	installCommand: 'facade.installCommand',
	/** Registered by the host: the settings file opened, made first where there is none (CMD-11, CMD-12). */
	openSettingsFile: 'facade.openSettingsFile',
	moveUp: 'facade.moveUp',
	moveDown: 'facade.moveDown',
	moveProjectUp: 'facade.moveProjectUp',
	moveProjectDown: 'facade.moveProjectDown',
	stopProjectAgents: 'facade.stopProjectAgents',
	stopPinnedAgents: 'facade.stopPinnedAgents',
	newAgentHere: 'facade.newAgentHere',
	resumeAgentHere: 'facade.resumeAgentHere'
} as const;

/** Commands the integration suite's build alone registers (CMD-4): never in the manifest or the shipped bundle. */
export const TEST_COMMANDS = {
	state: 'facade.state',
	selectRow: 'facade.selectRow',
	/** Opens the terminal of the agent `{ run_id }` names. */
	openAgent: 'facade.openAgent',
	probe: 'facade.probe'
} as const;

/** Context keys from the panel's state (CMD-9). */
export const CONTEXT = {
	hasAgents: 'facade.hasAgents',
	agentSelected: 'facade.agentSelected',
	agentSelectedPinned: 'facade.agentSelectedPinned',
	agentSelectedPinnable: 'facade.agentSelectedPinnable',
	/** The selected card can move up, or down, in its area among the shown cards (VIEW-42, CMD-9). */
	agentSelectedCanMoveUp: 'facade.agentSelectedCanMoveUp',
	agentSelectedCanMoveDown: 'facade.agentSelectedCanMoveDown',
	/** The selected agent's card is shown: no filter hides it (CMD-7). */
	agentSelectedVisible: 'facade.agentSelectedVisible',
	/** `facade` is not on the terminals' PATH and Install has not put it there: Install is offered (CMD-9). */
	facadeCommandMissing: 'facade.facadeCommandMissing'
} as const;
