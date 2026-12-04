/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// The environment of the Facade Framework: what a start's `env` carries to framework (TAB-39's layers, less the entry's own `env`, which framework
// applies), what the window's own terminals are given, and the command that puts `facade` on the person's PATH (TAB-39).

import { execFile } from 'child_process';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import * as vscode from 'vscode';
import { clauseOf, messageOf } from '../../base/errors';
import { composeEnvironment, setVariable, variableOf } from '../../base/terminalEnvironment';
import type { Location } from '../../core/ports';
import { FACADE_HOME_VARIABLE } from '../../record/paths';
import { CONTEXT } from '../../ui/catalog';
import { showNotification } from '../notify';
import { destinationEnvironment } from '../terminals';

/** The switch that keeps Claude Code from installing its VS Code extension and showing a welcome no message goes past (TAB-40). */
const AUTO_INSTALL_SWITCH = 'CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL';

/**
 * The environment a start or resume at `location` sends framework in its `env`: TAB-40's host, `terminal.integrated.env` and default
 * profile layers for the location, without ELECTRON_RUN_AS_NODE, with `TERM_PROGRAM=vscode` and `COLORTERM=truecolor`, the switch
 * against Claude Code's extension install where no layer sets it, and `FACADE_HOME=<home>`. The entry's own `env` is framework's.
 */
export function startEnvironment(location: Pick<Location, 'uri'> | undefined, home: string): Record<string, string> {
	const { host, terminal, profile, platform } = destinationEnvironment(location && vscode.Uri.parse(location.uri));
	const env = composeEnvironment({ host, terminal, profile }, platform);
	if (variableOf(env, AUTO_INSTALL_SWITCH, platform) === undefined) {
		setVariable(env, AUTO_INSTALL_SWITCH, '1', platform);
	}
	setVariable(env, FACADE_HOME_VARIABLE, home, platform);
	return env;
}

/**
 * Gives the window's terminals the switch against Claude Code's extension install, and no PATH (TAB-41): the PATH an earlier
 * version prepended in this persistent collection goes. Without a `home` (a legacy implementation window) the switch goes too. No other
 * variable is touched: `FACADE_HOME` stays `useFacadeHome`'s.
 */
export function facadeInTerminals(collection: vscode.EnvironmentVariableCollection, home: string | undefined): void {
	collection.delete('PATH');
	if (home === undefined) {
		collection.delete(AUTO_INSTALL_SWITCH);
		return;
	}
	collection.replace(AUTO_INSTALL_SWITCH, '1');
}

/** The stored user PATH, as Windows keeps it: unexpanded, read as UTF-8 whatever the console's code page. */
const READ_USER_PATH = [
	'$ErrorActionPreference = "Stop"',
	'[Console]::OutputEncoding = [Text.Encoding]::UTF8',
	'$key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Environment")',
	'[Console]::Out.Write($key.GetValue("Path", "", [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames))'
].join('; ');

/**
 * Appends FACADE_INSTALL_FOLDER to the stored user PATH, the person's entries kept unexpanded, written as ExpandString; then tells the
 * running programs that the environment changed, so that VS Code started again gets it. The folder is never part of the script.
 */
const ADD_TO_USER_PATH = [
	'$ErrorActionPreference = "Stop"',
	'$key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Environment", $true)',
	'$old = $key.GetValue("Path", "", [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)',
	'$new = if ($old -and -not $old.EndsWith(";")) { $old + ";" + $env:FACADE_INSTALL_FOLDER } else { $old + $env:FACADE_INSTALL_FOLDER }',
	'$key.SetValue("Path", $new, [Microsoft.Win32.RegistryValueKind]::ExpandString)',
	'$key.Close()',
	'Add-Type -Namespace Facade -Name Settings -MemberDefinition \'[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessageTimeout(IntPtr hWnd, uint msg, UIntPtr wParam, string lParam, uint flags, uint timeout, out UIntPtr result);\'',
	'$result = [UIntPtr]::Zero',
	'[void][Facade.Settings]::SendMessageTimeout([IntPtr]0xffff, 0x1a, [UIntPtr]::Zero, "Environment", 2, 5000, [ref]$result)'
].join('; ');

function powershell(script: string, env?: NodeJS.ProcessEnv): Promise<string> {
	return new Promise((resolve, reject) => {
		execFile('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script], { windowsHide: true, encoding: 'utf8', ...env ? { env } : {} },
			(error, stdout, stderr) => error ? reject(new Error(stderr.trim() || messageOf(error))) : resolve(stdout));
	});
}

/** A folder as a single-quoted sh word. */
function shQuoted(folder: string): string {
	return `'${folder.replace(/'/g, `'\\''`)}'`;
}

/** The same folder, whatever its case or trailing separator (Windows). */
function sameFolder(a: string, b: string): boolean {
	const key = (folder: string) => folder.trim().replace(/[\\/]+$/, '').toLowerCase();
	return key(a) === key(b);
}

/**
 * `Install 'facade' Command in PATH` (TAB-42): offered while `facade` is not on the PATH the window's terminals start with and
 * what Install writes is not in place - the line in a startup file, or on Windows the folder in the stored user PATH.
 */
export class FacadeCommand implements vscode.Disposable {
	private missing = false;
	private disposed = false;

	/** `programFolder`: `<Facade home root>/framework/bin`. */
	constructor(private readonly programFolder: string) {
		void this.check();
	}

	/** Whether Install is offered; also what CONTEXT.facadeCommandMissing says. */
	facadeCommandMissing(): boolean {
		return this.missing;
	}

	/** The modal of TAB-43, then the change; a failure: `Could not install the 'facade' command in PATH: {0}.` */
	async installFacadeCommand(): Promise<void> {
		const windows = process.platform === 'win32';
		const files = windows ? [] : this.startupFiles();
		const detail = windows
			? vscode.l10n.t("This will add {0} to your user PATH. Restart VS Code to use 'facade'.", this.programFolder)
			: vscode.l10n.t("This will add {0} to PATH in {1}. Open a new terminal to use 'facade'.", this.programFolder,
				files.map(file => `~/${path.basename(file)}`).join(', '));
		const install = vscode.l10n.t("Install");
		const choice = await vscode.window.showInformationMessage(vscode.l10n.t("Install the 'facade' command in PATH?"), { modal: true, detail }, install);
		if (choice !== install) {
			return;
		}
		try {
			if (windows) {
				await powershell(ADD_TO_USER_PATH, { ...process.env, FACADE_INSTALL_FOLDER: this.programFolder });
			} else {
				const line = this.exportLine();
				for (const file of files) {
					const text = await fs.promises.readFile(file, 'utf8').catch(() => '');
					if (!text.split(/\r?\n/).includes(line)) {
						await fs.promises.appendFile(file, `${text && !text.endsWith('\n') ? '\n' : ''}${line}\n`);
					}
				}
			}
		} catch (error) {
			void showNotification('error', vscode.l10n.t("Facade Code could not install the 'facade' command in PATH: {0}. Please resolve the issue and try again.", clauseOf(messageOf(error))));
			return;
		}
		this.publish(false);
	}

	dispose(): void {
		this.disposed = true;
	}

	/** zsh reads `~/.zshrc`; other shells `~/.profile`, and bash's interactive terminals `~/.bashrc`. */
	private startupFiles(): string[] {
		const home = os.homedir();
		return path.basename(process.env.SHELL ?? '') === 'zsh'
			? [path.join(home, '.zshrc')]
			: [path.join(home, '.profile'), path.join(home, '.bashrc')];
	}

	private exportLine(): string {
		return `export PATH=${shQuoted(this.programFolder)}:"$PATH"`;
	}

	private async check(): Promise<void> {
		try {
			this.publish(!this.onTerminalPath() && !await this.installed());
		} catch (error) {
			console.error(`Could not read where the facade command is installed: ${messageOf(error)}`);
		}
	}

	/** Whether a `facade` - with `PATHEXT`'s extensions on Windows - is in a folder of the PATH the window's terminals start with. */
	private onTerminalPath(): boolean {
		const { host, terminal, profile, platform } = destinationEnvironment(undefined);
		const env = composeEnvironment({ host, terminal, profile }, platform);
		const extensions = platform === 'win32' ? (variableOf(env, 'PATHEXT', platform) ?? '.COM;.EXE;.BAT;.CMD').split(';').filter(Boolean) : [''];
		const folders = (variableOf(env, 'PATH', platform) ?? '').split(path.delimiter).filter(Boolean);
		return folders.some(folder => extensions.some(extension => fs.existsSync(path.join(folder, `facade${extension}`))));
	}

	/** Whether what Install writes is in place: the line in one of its startup files, or the folder among the stored user PATH's. */
	private async installed(): Promise<boolean> {
		if (process.platform === 'win32') {
			return (await powershell(READ_USER_PATH)).split(';').some(entry => sameFolder(entry, this.programFolder));
		}
		const line = this.exportLine();
		const texts = await Promise.all(this.startupFiles().map(file => fs.promises.readFile(file, 'utf8').catch(() => '')));
		return texts.some(text => text.split(/\r?\n/).includes(line));
	}

	private publish(missing: boolean): void {
		if (this.disposed) {
			return;
		}
		this.missing = missing;
		void vscode.commands.executeCommand('setContext', CONTEXT.facadeCommandMissing, missing);
	}
}
