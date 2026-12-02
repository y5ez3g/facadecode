/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import { COMMANDS } from '../catalog';
import { registerPanelUi, type FrameworkUiDeps, type PanelUi } from './panel';

export type { FrameworkUiDeps };

/** The panel's commands (`ui/commands/panel.ts`) and Open Settings; Edit in facade.json and Install are the host's (UX-3.1). */
export function registerFrameworkUi(deps: FrameworkUiDeps): PanelUi {
	const panel = registerPanelUi(deps);
	return {
		disposables: [...panel.disposables, vscode.commands.registerCommand(COMMANDS.openSettings, () => deps.openSettings())],
		shownInThisWorkspace: panel.shownInThisWorkspace
	};
}
