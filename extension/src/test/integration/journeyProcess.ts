/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as fs from 'fs';
import { codeOf } from '../../base/errors';

/** The whole newline-terminated PID that this run's fake CLI published. */
export function fixturePid(file: string): number | undefined {
	try {
		const text = fs.readFileSync(file, 'utf8');
		const pid = /^[1-9]\d*\r?\n$/.test(text) ? Number(text) : NaN;
		return Number.isSafeInteger(pid) ? pid : undefined;
	} catch (error) {
		const code = codeOf(error);
		if (code !== 'ENOENT' && code !== 'EBUSY') { throw error; }
		return undefined;
	}
}
