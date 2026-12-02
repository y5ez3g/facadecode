/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import { COMMANDS } from '../catalog';
import { registerPanelUi, type FrameworkUiDeps } from './panel';

export type { FrameworkUiDeps };

export function registerFrameworkUi(deps: FrameworkUiDeps): vscode.Disposable[] {
	return [
		...registerPanelUi(deps).disposables,
		vscode.commands.registerCommand(COMMANDS.openSettings, () => deps.openSettings())
	];
}
