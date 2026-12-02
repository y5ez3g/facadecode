/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import { activateFacade, sayActivationFailed } from './host/service';

let deactivating: (() => Promise<void>) | undefined;

/** Facade Extension: a panel of this window's agents, each CLI in its own editor terminal (EXT-1). */
export async function activate(context: vscode.ExtensionContext): Promise<void> {
	// The log outlives a failed start, for its Show Log (WIN-36)
	const output = vscode.window.createOutputChannel('Facade Code', { log: true });
	context.subscriptions.push(output);
	try {
		deactivating = await activateFacade(context, output);
	} catch (err) {
		sayActivationFailed(context, err, output);
		throw err;
	}
}

/** Detaches from the agents' processes: they keep running in Facade Framework and can reconnect on reload (WIN-21). */
export function deactivate(): Promise<void> | undefined {
	return deactivating?.();
}
