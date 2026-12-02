/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import { messageOf } from '../base/errors';
import type { HumanPort } from '../core/ports';
import { COMMANDS } from '../ui/catalog';
import { editSettingsFileLabel } from '../ui/presentation';
import { showNotification } from './notify';

/**
 * The person in this window (RULES-1.8, UX-1.2): one error notification for a human operation's error, offering only Edit in
 * facade.json where the settings file caused it - the file opened as the link of that name on Facade Extension's Settings
 * section opens it. Dismissal changes nothing.
 */
export class WindowHuman implements HumanPort, vscode.Disposable {
	dispose(): void { }

	error(text: string, options: { readonly settingsFile?: boolean } = {}): void {
		const edit = editSettingsFileLabel();
		void showNotification('error', text, ...options.settingsFile ? [edit] : []).then(choice => {
			// What the action opens failing to open is no unhandled failure of the window's
			if (choice === edit) {
				Promise.resolve(vscode.commands.executeCommand(COMMANDS.openSettingsFile)).catch(err => console.error(`Could not open facade.json: ${messageOf(err)}`));
			}
		});
	}
}
