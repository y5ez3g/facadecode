/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import * as fs from 'fs';
import * as path from 'path';
import { nextOwnerClaim } from '../record/ownership';
import { tempDir } from './util';

suite('Workspace ownership: durable activation fencing', () => {
	test('activation generations are durable, monotonic and workspace-qualified; damaged state never resets the fence', () => {
		const temp = tempDir('fc-ownership-');
		try {
			const first = nextOwnerClaim('a', temp.dir);
			const second = nextOwnerClaim('a', temp.dir);
			const other = nextOwnerClaim('b', temp.dir);
			assert.deepStrictEqual([first.generation, second.generation, other.generation], [1, 2, 1]);
			for (const file of fs.readdirSync(path.join(temp.dir, 'claims'))) {
				fs.writeFileSync(path.join(temp.dir, 'claims', file), '{}');
			}
			assert.throws(() => nextOwnerClaim('a', temp.dir), /Invalid workspace ownership generation/);
		} finally {
			temp.remove();
		}
	});
});
