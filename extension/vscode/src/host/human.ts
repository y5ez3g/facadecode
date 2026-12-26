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
 * The person in this window (WIN-19, EXT-11): one error notification for a human operation's error, offering only Edit in
 * facade.json where the settings file caused it - the file opened as the link of that name on Facade Extension's Settings
 * section opens it. Dismissal changes nothing.
 */
export class WindowHuman implements HumanPort, vscode.Disposable {
	dispose(): void { }

	error(text: string, options: { readonly settingsFile?: boolean } = {}): void {
		this.say('error', text, options);
	}

	/** A problem that stops nothing, such as one of the settings file's that New Agent found (PICK-20). */
	warning(text: string, options: { readonly settingsFile?: boolean } = {}): void {
		this.say('warning', text, options);
	}

	private say(severity: 'error' | 'warning', text: string, options: { readonly settingsFile?: boolean }): void {
		const edit = editSettingsFileLabel();
		void showNotification(severity, text, ...options.settingsFile ? [edit] : []).then(choice => {
			// What the action opens failing to open is no unhandled failure of the window's
			if (choice === edit) {
				Promise.resolve(vscode.commands.executeCommand(COMMANDS.openSettingsFile)).catch(err => console.error(`Could not open facade.json: ${messageOf(err)}`));
			}
		});
	}
}
