/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { tempDir } from './util';
import { withModules } from './withModules';

const displayed = (file: string) => {
	const rel = path.relative(os.homedir(), file);
	return rel && !rel.startsWith('..') && !path.isAbsolute(rel) ? `~${path.sep}${rel}` : file;
};

suite('Opening the execution host settings (CMD-11)', () => {
	const l10n = { t: (text: string, ...args: unknown[]) => text.replace(/\{(\d+)\}/g, (_, index: string) => String(args[Number(index)])) };
	let temp: ReturnType<typeof tempDir>;
	let previousHome: string | undefined;
	let legacyRoot: string;
	let file: string;

	setup(() => {
		temp = tempDir('fd-framework-settings-');
		previousHome = process.env.FACADE_HOME;
		legacyRoot = path.join(temp.dir, 'legacy');
		file = path.join(temp.dir, 'status', 'facade.json');
		process.env.FACADE_HOME = legacyRoot;
	});

	teardown(() => {
		if (previousHome === undefined) { delete process.env.FACADE_HOME; } else { process.env.FACADE_HOME = previousHome; }
		temp.remove();
	});

	function settingsFor(listClis: () => Promise<void>) {
		const opened: { file: string; preview: boolean; text: string }[] = [];
		const errors: string[] = [];
		let requests = 0;
		let edit: (() => Promise<void>) | undefined;
		const vscode = {
			l10n,
			Uri: { file: (fsPath: string) => ({ fsPath }) },
			commands: {
				registerCommand: (id: string, run: () => Promise<void>) => {
					assert.strictEqual(id, 'facade.openSettingsFile');
					edit = run;
					return { dispose: () => { edit = undefined; } };
				}
			},
			window: {
				showTextDocument: async (uri: { fsPath: string }, options: { preview: boolean }) => {
					opened.push({ file: uri.fsPath, preview: options.preview, text: fs.readFileSync(uri.fsPath, 'utf8') });
				},
				showErrorMessage: async (text: string) => { errors.push(text); }
			}
		};
		const { frameworkSettings } = withModules({ vscode })<typeof import('../host/framework/settings')>(require.resolve('../host/framework/settings'));
		const settings = frameworkSettings({
			status: async () => { requests++; return { settings_file: file }; },
			listClis
		});
		return { settings, opened, errors, requests: () => requests, edit: () => (edit ?? assert.fail('Edit command was not registered'))() };
	}

	test('SET-2: editing a missing settings file uses Framework’s commented template and preserves saved edits', async () => {
		const template = '{\n\t// Framework defaults\n}\n';
		let reads = 0;
		const result = settingsFor(async () => {
			reads++;
			fs.mkdirSync(path.dirname(file), { recursive: true });
			fs.writeFileSync(file, template, { flag: 'wx' });
		});
		const command = result.settings.register();
		try {
			assert.strictEqual(result.requests(), 0);
			assert.strictEqual(fs.existsSync(file), false);
			await result.settings.open();
			const edited = '{ // keep this comment\n\t"yolo": false\n}\n';
			fs.writeFileSync(file, edited);
			await result.edit();
			assert.deepStrictEqual(result.opened, [
				{ file, preview: false, text: template },
				{ file, preview: false, text: edited }
			]);
			assert.deepStrictEqual([result.requests(), reads, fs.existsSync(legacyRoot), result.errors], [2, 1, false, []]);
		} finally {
			command.dispose();
		}
	});

	test('CMD-11, CALL-13: opening settings shows the repair command supplied by the service', async () => {
		const load = withModules({ vscode: { l10n } });
		const { GuidedError } = load<typeof import('../base/errors')>(require.resolve('../base/errors'));
		const { frameworkSettings } = load<typeof import('../host/framework/settings')>(require.resolve('../host/framework/settings'));
		const settings = frameworkSettings({
			status: async () => { throw new GuidedError('sign-in required', "Run 'facade machine add devbox' in a terminal."); },
			listClis: () => assert.fail('a status failure has no settings path')
		});
		await assert.rejects(settings.open(), { message: "Facade Code could not open facade.json: sign-in required. Run 'facade machine add devbox' in a terminal." });
	});

	test('SET-2: a failed Framework read reports the error without creating an empty settings file', async () => {
		const denied = async () => { throw new Error('Login environment unavailable'); };
		const result = settingsFor(denied);
		const command = result.settings.register();
		try {
			await assert.rejects(result.settings.open(), /Facade Code could not open ".*facade\.json": Login environment unavailable\. Please resolve the issue and try again\.$/);
			await result.edit();
			assert.deepStrictEqual(result.errors, [`Facade Code could not open "${displayed(file)}": Login environment unavailable. Please resolve the issue and try again.`]);
			assert.strictEqual(fs.existsSync(file), false);
			assert.deepStrictEqual(result.opened, []);
		} finally {
			command.dispose();
		}
	});
});
