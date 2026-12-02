/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import { WINDOW_TERMINAL_OWNER_COMMAND, WINDOW_TERMINALS_COMMAND } from '../base/windowIdentity';
import { tempDir } from './util';
import { withModules } from './withModules';

const SESSION = 'session-1';
const IDENTITY = { version: 1, token: '11111111-1111-4111-8111-111111111111', session: SESSION };

type Command = (...args: unknown[]) => unknown;

/** The editor as the workspace extension asks its window component in it: its commands, scripted. */
function fakeEditor() {
	const handlers = new Map<string, Command>();
	const executed: string[] = [];
	const vscode = {
		env: { sessionId: SESSION },
		commands: {
			executeCommand: async (id: string, ...args: unknown[]) => {
				executed.push(id);
				const handler = handlers.get(id);
				if (!handler) {
					throw new Error(`command '${id}' not found`);
				}
				return handler(...args);
			}
		}
	};
	const component = withModules({ vscode })<typeof import('../host/windowComponent')>(require.resolve('../host/windowComponent'));
	return { component, handlers, executed };
}

suite('The window component as the workspace extension asks it for its terminal tabs (ARCHITECTURE-6.3)', () => {

	test('a component that answers for this window owns its terminal tabs; one that answers for another window is none', async () => {
		const editor = fakeEditor();
		const home = tempDir('fd-terminal-owner-');
		try {
			editor.handlers.set(WINDOW_TERMINAL_OWNER_COMMAND, () => IDENTITY);
			editor.handlers.set(WINDOW_TERMINALS_COMMAND, request => {
				assert.deepStrictEqual(request && Object.assign({}, request, { claim: undefined }), {
					session: SESSION, remote: false, kind: 'activate', handedOver: true, claim: undefined,
				});
				return true;
			});
			const owner = await editor.component.optionalTerminalOwner({} as never, home.dir, { event: assert.fail });
			assert.strictEqual(owner?.claim.owner, `framework-terminal:${IDENTITY.token}`);
			assert.deepStrictEqual(editor.executed, [WINDOW_TERMINAL_OWNER_COMMAND, WINDOW_TERMINALS_COMMAND]);
			editor.handlers.set(WINDOW_TERMINAL_OWNER_COMMAND, () => ({ ...IDENTITY, session: 'session-0' }));
			assert.strictEqual(await editor.component.optionalTerminalOwner({} as never, home.dir, { event: assert.fail }), undefined);
		} finally {
			home.remove();
		}
	});

	test('without a component, no terminal tabs are owned, and it is asked once', async () => {
		const editor = fakeEditor();
		assert.strictEqual(await editor.component.optionalTerminalOwner({} as never, 'unused', { event: assert.fail }), undefined);
		assert.deepStrictEqual(editor.executed, [WINDOW_TERMINAL_OWNER_COMMAND]);
	});
});
