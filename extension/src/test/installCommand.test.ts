/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { tempDir, waitFor } from './util';
import { withModules } from './withModules';

const FOLDER = '/opt/facade home/framework/bin';
const WINDOWS_FOLDER = 'C:\\Users\\person\\.facade\\framework\\bin';

/** Runs `run` while this process reports `platform`, as the Install command reads it when it is asked. */
async function asPlatform<T>(platform: NodeJS.Platform, run: () => Promise<T>): Promise<T> {
	const original = Object.getOwnPropertyDescriptor(process, 'platform')!;
	Object.defineProperty(process, 'platform', { ...original, value: platform });
	try {
		return await run();
	} finally {
		Object.defineProperty(process, 'platform', original);
	}
}

interface World {
	readonly platform: NodeJS.Platform;
	/** The PATH the window's terminals start with. */
	readonly terminalPath: string;
	readonly home: string;
	/** The stored user PATH that powershell.exe reads (Windows). */
	userPath?: string;
	/** What the modal answers: the Install button, or nothing as when it is dismissed. */
	answer?: 'Install';
	/** A failure of the PATH writer (Windows). */
	failure?: string;
}

/** The Install command with every effect outside this process faked: the modal, the context key, the PATH writer, the home folder. */
function installCommand(world: World, programFolder: string) {
	const modals: { message: string; detail: string; buttons: string[] }[] = [];
	const contexts: boolean[] = [];
	const notices: string[] = [];
	const writes: { file: string; args: readonly string[]; env: NodeJS.ProcessEnv | undefined }[] = [];
	const vscode = {
		l10n: { t: (text: string, ...args: unknown[]) => text.replace(/\{(\d+)\}/g, (_, index: string) => String(args[Number(index)])) },
		window: {
			showInformationMessage: async (message: string, options: { modal: boolean; detail: string }, ...buttons: string[]) => {
				assert.strictEqual(options.modal, true, 'Install asks in a modal dialog');
				modals.push({ message, detail: options.detail, buttons });
				return world.answer;
			}
		},
		commands: { executeCommand: async (command: string, key: string, value: boolean) => {
			if (command === 'setContext' && key === 'facade.facadeCommandMissing') { contexts.push(value); }
		} }
	};
	const execFile = (file: string, args: readonly string[], options: { env?: NodeJS.ProcessEnv }, done: (error: Error | null, stdout: string, stderr: string) => void) => {
		const script = args[args.length - 1];
		if (/SetValue\("Path"/.test(script)) {
			writes.push({ file, args, env: options.env });
			if (world.failure) { done(new Error(world.failure), '', world.failure); return; }
			world.userPath = `${world.userPath};${options.env?.FACADE_INSTALL_FOLDER}`;
			done(null, '', '');
			return;
		}
		done(null, world.userPath ?? '', '');
	};
	const load = withModules({
		vscode,
		child_process: { execFile },
		os: { ...os, homedir: () => world.home },
		'../notify': { showNotification: async (_kind: string, text: string) => { notices.push(text); return undefined; } },
		'../terminals': { destinationEnvironment: () => ({ host: { PATH: world.terminalPath, PATHEXT: '.COM;.EXE;.BAT;.CMD' }, platform: world.platform }) }
	});
	const { FacadeCommand } = load<typeof import('../host/framework/environment')>(require.resolve('../host/framework/environment'));
	const command = new FacadeCommand(programFolder);
	return { command, modals, contexts, notices, writes };
}

suite("Install 'facade' Command in PATH (TAB-42)", () => {
	test('Linux: offered while the command is missing; asks first, then adds the line to ~/.profile and ~/.bashrc once, and is gone', async () => {
		const temp = tempDir('facade-install-');
		const previousShell = process.env.SHELL;
		process.env.SHELL = '/bin/bash';
		try {
			await asPlatform('linux', async () => {
				const world: World = { platform: 'linux', terminalPath: temp.dir, home: temp.dir };
				const line = `export PATH='/opt/facade home/framework/bin':"$PATH"`;
				const first = installCommand(world, FOLDER);
				await waitFor(() => first.contexts.length > 0);
				assert.deepStrictEqual([first.command.facadeCommandMissing(), first.contexts], [true, [true]], 'offered while facade is not found');

				// Dismissed: nothing changes
				await first.command.installFacadeCommand();
				assert.deepStrictEqual(first.modals, [{
					message: "Install the 'facade' command in PATH?",
					detail: "This will add /opt/facade home/framework/bin to PATH in ~/.profile, ~/.bashrc. Open a new terminal to use 'facade'.",
					buttons: ['Install']
				}]);
				assert.ok(!fs.existsSync(path.join(temp.dir, '.profile')) && first.command.facadeCommandMissing(), 'a dismissed modal changes nothing');

				world.answer = 'Install';
				fs.writeFileSync(path.join(temp.dir, '.bashrc'), '# the person\'s own\nalias ll="ls -l"');
				await first.command.installFacadeCommand();
				assert.strictEqual(fs.readFileSync(path.join(temp.dir, '.profile'), 'utf8'), `${line}\n`);
				assert.strictEqual(fs.readFileSync(path.join(temp.dir, '.bashrc'), 'utf8'), `# the person's own\nalias ll="ls -l"\n${line}\n`, 'appended, the person\'s lines kept');
				assert.deepStrictEqual([first.command.facadeCommandMissing(), first.contexts.at(-1), first.notices], [false, false, []],
					'the entry leaves at once, and a success says nothing');

				// A later window finds it in place and offers nothing
				const later = installCommand(world, FOLDER);
				await waitFor(() => later.contexts.length > 0);
				assert.strictEqual(later.command.facadeCommandMissing(), false);
			});
		} finally {
			if (previousShell === undefined) { delete process.env.SHELL; } else { process.env.SHELL = previousShell; }
			temp.remove();
		}
	});

	test('macOS with zsh: the line goes to ~/.zshrc alone', async () => {
		const temp = tempDir('facade-install-zsh-');
		const previousShell = process.env.SHELL;
		process.env.SHELL = '/bin/zsh';
		try {
			await asPlatform('darwin', async () => {
				const world: World = { platform: 'darwin', terminalPath: '/usr/bin:/bin', home: temp.dir, answer: 'Install' };
				const { command, modals } = installCommand(world, FOLDER);
				await command.installFacadeCommand();
				assert.match(modals[0].detail, /to PATH in ~\/\.zshrc\. Open a new terminal/u);
				assert.deepStrictEqual(fs.readdirSync(temp.dir), ['.zshrc']);
			});
		} finally {
			if (previousShell === undefined) { delete process.env.SHELL; } else { process.env.SHELL = previousShell; }
			temp.remove();
		}
	});

	test('Windows: the folder is appended to the stored user PATH through powershell.exe, never in the script, and the entry goes', async () => {
		await asPlatform('win32', async () => {
			const world: World = { platform: 'win32', terminalPath: 'C:\\Windows\\System32', home: 'C:\\Users\\person', userPath: '%USERPROFILE%\\bin;C:\\Tools', answer: 'Install' };
			const { command, modals, contexts, writes, notices } = installCommand(world, WINDOWS_FOLDER);
			await waitFor(() => contexts.length > 0);
			assert.strictEqual(command.facadeCommandMissing(), true);
			await command.installFacadeCommand();
			assert.deepStrictEqual(modals.map(each => each.detail), [`This will add ${WINDOWS_FOLDER} to your user PATH. Restart VS Code to use 'facade'.`]);
			assert.strictEqual(writes.length, 1);
			const [write] = writes;
			assert.deepStrictEqual([write.file, write.args.slice(0, 3)], ['powershell.exe', ['-NoProfile', '-NonInteractive', '-Command']]);
			assert.strictEqual(write.env?.FACADE_INSTALL_FOLDER, WINDOWS_FOLDER, 'the folder goes in the child\'s environment');
			assert.ok(!write.args.some(arg => arg.includes(WINDOWS_FOLDER)), 'the folder is never part of the script');
			assert.strictEqual(world.userPath, `%USERPROFILE%\\bin;C:\\Tools;${WINDOWS_FOLDER}`, 'the person\'s entries kept, unexpanded');
			assert.deepStrictEqual([command.facadeCommandMissing(), contexts.at(-1), notices], [false, false, []]);
		});
	});

	test('a failure says why and keeps the entry', async () => {
		await asPlatform('win32', async () => {
			const world: World = { platform: 'win32', terminalPath: 'C:\\Windows\\System32', home: 'C:\\Users\\person', userPath: 'C:\\Tools', answer: 'Install', failure: 'Access to the registry key is denied.' };
			const { command, contexts, notices } = installCommand(world, WINDOWS_FOLDER);
			await waitFor(() => contexts.length > 0);
			await command.installFacadeCommand();
			assert.deepStrictEqual(notices, ["Facade Code could not install the 'facade' command in PATH: Access to the registry key is denied. Fix the reported problem and try again."]);
			assert.strictEqual(command.facadeCommandMissing(), true);
		});
	});

	test('not offered where facade is already on the terminals\' PATH', async () => {
		const temp = tempDir('facade-on-path-');
		try {
			fs.writeFileSync(path.join(temp.dir, process.platform === 'win32' ? 'facade.exe' : 'facade'), '');
			const world: World = { platform: process.platform, terminalPath: temp.dir, home: temp.dir, userPath: '' };
			const { command, contexts } = installCommand(world, FOLDER);
			await waitFor(() => contexts.length > 0);
			assert.strictEqual(command.facadeCommandMissing(), false);
		} finally {
			temp.remove();
		}
	});
});
