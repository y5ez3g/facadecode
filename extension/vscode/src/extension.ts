/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import { activateFacade, reloadAfterUpdate, sayActivationFailed } from './host/service';

let deactivating: (() => Promise<void>) | undefined;

/** Facade Extension: a panel of this window's agents, each CLI in its own editor terminal (EXT-1). */
export async function activate(context: vscode.ExtensionContext): Promise<void> {
	// The log outlives a failed start, for its Show Log (WIN-36)
	const output = vscode.window.createOutputChannel('Facade Code', { log: true });
	context.subscriptions.push(output);
	// Restart Extensions leaves the earlier version's icons and settings in the window: reload it before anything starts (WIN-38)
	if (await reloadAfterUpdate(context)) {
		return;
	}
	try {
		deactivating = await activateFacade(context, output);
	} catch (err) {
		sayActivationFailed(context, err, output);
		throw err;
	}
}

/** WIN-21: apply the window's stop policy before releasing its Framework connection. */
export function deactivate(): Promise<void> | undefined {
	return deactivating?.();
}
