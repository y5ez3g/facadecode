/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as crypto from 'crypto';
import * as fs from 'fs';
import * as path from 'path';
import { replaceFile } from '../base/files';
import { withFileLock } from '../base/lock';
import type { OwnerClaim } from '../base/ownership';

function claimFile(owner: string, home: string): string {
	return path.join(home, 'claims', `${crypto.createHash('sha256').update(owner).digest('hex')}.json`);
}

/** Orders activations at their start, never at reconnection: an older remote host cannot take its successor's runs back. */
export function nextOwnerClaim(owner: string, home: string): OwnerClaim {
	const file = claimFile(owner, home);
	return withFileLock(file, () => {
		let generation = 0;
		try {
			const previous = JSON.parse(fs.readFileSync(file, 'utf8')) as Partial<OwnerClaim>;
			if (!Number.isSafeInteger(previous.generation) || previous.generation! < 1) {
				throw new Error('Invalid workspace ownership generation.');
			}
			generation = previous.generation!;
		} catch (err) {
			if ((err as NodeJS.ErrnoException).code !== 'ENOENT') {
				throw err;
			}
		}
		const claim = { owner, generation: generation + 1, token: crypto.randomBytes(16).toString('hex') };
		replaceFile(file, `${JSON.stringify(claim)}\n`);
		return claim;
	}, { keepLive: true });
}
