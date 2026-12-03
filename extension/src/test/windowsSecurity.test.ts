/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import * as path from 'path';
import { EventEmitter } from 'events';
import { PassThrough } from 'stream';
import { FACADE_PROGRAM } from '../host/framework/daemonTypes';
import type { StartupFailure } from '../host/framework/rpc';
import { tempDir } from './util';
import { withModules } from './withModules';

const vscode = {
	l10n: { t: (text: string, ...args: unknown[]) => text.replace(/\{(\d+)\}/g, (_, index: string) => String(args[Number(index)])) },
};

/** Runs `run` while this process reports `platform`, as the classification reads it when it is asked. */
async function asPlatform<T>(platform: NodeJS.Platform, run: () => Promise<T>): Promise<T> {
	const original = Object.getOwnPropertyDescriptor(process, 'platform')!;
	Object.defineProperty(process, 'platform', { ...original, value: platform });
	try {
		return await run();
	} finally {
		Object.defineProperty(process, 'platform', original);
	}
}

/** How a start of Facade Framework's program that the system refuses with `error` is classified, as the window's connection reports it. */
async function failedStart(error: NodeJS.ErrnoException): Promise<StartupFailure> {
	const home = tempDir('facade-windows-security-');
	try {
		const child = Object.assign(new EventEmitter(), { stdout: new PassThrough(), stderr: new PassThrough() });
		const load = withModules({ vscode, child_process: { spawn: () => child } });
		const { startDaemon, startupFailureOf } = load<typeof import('../host/framework/rpc')>(require.resolve('../host/framework/rpc'));
		const started = startDaemon({ home: home.dir, program: path.join(home.dir, FACADE_PROGRAM), log: () => undefined }, '--detach');
		child.emit('error', error);
		const failure: unknown = await started.then(() => assert.fail('the start succeeded'), (reason: unknown) => reason);
		return startupFailureOf(new Error('Connecting failed', { cause: failure }));
	} finally {
		home.remove();
	}
}

const refusal = (code: string, errno: number, message: string): NodeJS.ErrnoException => Object.assign(new Error(message), { code, errno });

suite('Windows Security blocking Facade Framework (WIN-17)', () => {
	const blocked: readonly (readonly [string, NodeJS.ErrnoException])[] = [
		['a start refused because the file holds a virus', refusal('UNKNOWN', 225, 'spawn UNKNOWN')],
		['a start refused because the file was deleted as a virus', refusal('UNKNOWN', 226, 'spawn UNKNOWN')],
	];
	for (const [what, error] of blocked) {
		test(`on Windows, ${what} reads as Windows Security's block`, async () => {
			assert.deepStrictEqual(await asPlatform('win32', () => failedStart(error)), { kind: 'windowsSecurity' });
		});
	}

	test('on Windows, a missing program uses the missing-program diagnosis', async () => {
		assert.deepStrictEqual(await asPlatform('win32', () => failedStart(refusal('ENOENT', -4058, 'spawn facade.exe ENOENT'))),
			{ kind: 'missing' });
	});

	test('on Windows, ordinary access errors retain their own reason', async () => {
		await asPlatform('win32', async () => {
			for (const [code, errno] of [['EACCES', -4092], ['EPERM', -4048], ['UNKNOWN', 5]] as const) {
				const reason = `spawn ${code}`;
				assert.deepStrictEqual(await failedStart(refusal(code, errno, reason)),
					{ kind: 'other', reason, program: true, reloadHelps: false });
			}
		});
	});

	test('off Windows, a missing program is the missing program, and a refused start an ordinary failure of Facade Framework\'s program, which the window names (WIN-15, EXT-12)', async () => {
		assert.deepStrictEqual(await asPlatform('linux', () => failedStart(refusal('ENOENT', -2, 'spawn facade ENOENT'))), { kind: 'missing' });
		const refused = await asPlatform('darwin', () => failedStart(refusal('EACCES', -13, 'spawn facade EACCES')));
		assert.deepStrictEqual([refused.kind, refused.kind === 'other' && refused.program], ['other', true]);
	});
});
