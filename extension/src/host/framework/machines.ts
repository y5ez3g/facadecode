/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import type { FacadeShell } from '../../core/ports';
import { FACADE_HOME_VARIABLE } from '../../record/paths';

/**
 * Shell's own `facade machine` commands (RULES-6.7, COLLABORATION-5.3): `program` the installed `facade`, run with `home` as
 * its FACADE_HOME. Add Machine and Sign In run in a terminal, where SSH's questions are answered and Shell's and ssh's own
 * errors appear.
 */
export function facadeShell(program: string, home: string): FacadeShell {
	return {
		terminal: (name, args) => {
			vscode.window.createTerminal({ name, shellPath: program, shellArgs: ['machine', ...args], env: { [FACADE_HOME_VARIABLE]: home } }).show();
		}
	};
}
