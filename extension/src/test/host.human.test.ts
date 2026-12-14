/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import { withModules } from './withModules';

suite('Host: the person in this window (WIN-19, EXT-11)', () => {
	function human() {
		const shown: { readonly text: string; readonly actions: readonly string[] }[] = [];
		const executed: string[] = [];
		let choose: string | undefined;
		const api = {
			l10n: { t: (text: string, ...args: unknown[]) => text.replace(/\{(\d+)\}/g, (_, i: string) => String(args[Number(i)])) },
			window: { showErrorMessage: (text: string, ...actions: string[]) => { shown.push({ text, actions }); return Promise.resolve(choose); } },
			commands: { executeCommand: async (id: string) => { executed.push(id); } }
		};
		const load = withModules({ vscode: api });
		const { WindowHuman } = load<typeof import('../host/human')>(require.resolve('../host/human'));
		return { human: new WindowHuman(), shown, executed, choose: (action: string | undefined) => { choose = action; } };
	}

	test('EXT-10: shortening a long reason preserves the final instruction and neutralizes links', () => {
		const { human: person, shown } = human();
		person.error('Facade Code could not open [agent](command:example): ' + '🚀'.repeat(350) + '. Try again.');
		const { text } = shown[0];
		assert.strictEqual([...text].length, 300);
		assert.ok(text.endsWith('… Try again.'));
		assert.ok(!text.includes('](') && !text.includes('command:'));
	});

	test('EXT-10, EXT-11: an error is one line with no Show, and Edit in facade.json only where the settings file caused it', async () => {
		const { human: person, shown, executed, choose } = human();
		person.error('Facade Code could not pin Ada: disk full. Fix the reported problem and try again.');
		person.error('Facade Code could not stop Ada:\nunable to reach devbox. Fix the reported problem and try again.', {});
		choose('Edit in facade.json');
		person.error('Facade Code could not resume Ada: facade.json line 3: unexpected token. Select Edit in facade.json to correct the configuration.', { settingsFile: true });
		await new Promise(resolve => setImmediate(resolve));
		assert.deepStrictEqual(shown, [
			{ text: 'Facade Code could not pin Ada: disk full. Fix the reported problem and try again.', actions: [] },
			{ text: 'Facade Code could not stop Ada: unable to reach devbox. Fix the reported problem and try again.', actions: [] },
			{ text: 'Facade Code could not resume Ada: facade.json line 3: unexpected token. Select Edit in facade.json to correct the configuration.', actions: ['Edit in facade.json'] }
		]);
		assert.deepStrictEqual(executed, ['facade.openSettingsFile']);
	});
});
