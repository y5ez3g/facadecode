/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import { execFile } from 'child_process';
import * as vscode from 'vscode';
import type { FacadeShell } from '../../core/ports';
import { FACADE_HOME_VARIABLE } from '../../record/paths';

/** `facade machine authorized-keys`'s exit code where the file had nothing to remove. */
const NO_KEY = 3;

/**
 * Shell's own `facade machine` commands (PICK-53): `program` the installed `facade`, run with `home` as
 * its FACADE_HOME. Add Machine and Sign In run in a terminal, where SSH's questions are answered and Shell's and ssh's own
 * errors appear.
 */
export function facadeShell(program: string, home: string): FacadeShell {
	return {
		removeKey: machineId => new Promise(resolve => {
			if (vscode.env.remoteName !== undefined) {
				resolve(false);
				return;
			}
			execFile(program, ['machine', 'authorized-keys', 'remove', machineId, '--ask'],
				{ env: { ...process.env, [FACADE_HOME_VARIABLE]: home }, windowsHide: true },
				error => resolve(!error || error.code === NO_KEY));
		}),
		terminal: (name, args) => {
			vscode.window.createTerminal({ name, shellPath: program, shellArgs: ['machine', ...args], env: { [FACADE_HOME_VARIABLE]: home } }).show();
		}
	};
}
