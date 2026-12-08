/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import { withModules } from './withModules';

suite('Facade Framework machines: Shell\'s key edit (PICK-53, SEC-47)', () => {
	const id = '22222222-2222-4222-8222-222222222222';
	/** `removeKey` in a window of `remoteName`, whose `facade` ends with `code`. */
	const removeKey = async (code: number | string, remoteName?: string) => {
		const runs: { program: string; args: string[]; home: string | undefined }[] = [];
		const modules = withModules({
			vscode: { env: { remoteName } },
			child_process: {
				execFile: (program: string, args: string[], options: { env: Record<string, string> }, done: (error: { code: number | string } | null) => void) => {
					runs.push({ program, args, home: options.env.FACADE_HOME });
					done(code === 0 ? null : { code });
				}
			}
		});
		const { facadeShell } = modules<typeof import('../host/framework/machines')>(require.resolve('../host/framework/machines'));
		const removed = await facadeShell('/bin/facade', '/home/facade').removeKey(id);
		return { removed, runs };
	};

	test('PICK-53: the permission is asked by the bundled facade with the window\'s Facade home', async () => {
		assert.deepStrictEqual(await removeKey(0), {
			removed: true,
			runs: [{ program: '/bin/facade', args: ['machine', 'authorized-keys', 'remove', id, '--ask'], home: '/home/facade' }]
		});
	});

	test('PICK-53: a file with nothing to remove counts as done, and any other ending does not', async () => {
		for (const [code, removed] of [[3, true], [1, false], ['ENOENT', false]] as const) {
			assert.strictEqual((await removeKey(code)).removed, removed, `${code}`);
		}
	});

	test('PICK-53: a remote window, where nobody would see the prompt, runs nothing', async () => {
		assert.deepStrictEqual(await removeKey(0, 'ssh-remote'), { removed: false, runs: [] });
	});
});
