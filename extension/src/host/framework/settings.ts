/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import { randomUUID } from 'crypto';
import * as fs from 'fs';
import * as os from 'os';
import { parse } from 'jsonc-parser';
import * as path from 'path';
import * as vscode from 'vscode';
import { clauseOf, messageOf } from '../../base/errors';
import type { LogPort } from '../../core/ports';
import { COMMANDS } from '../../ui/catalog';
import { showNotification } from '../notify';

/** `file` as the person reads it: from their home folder as `~` where it is there. */
export function shownFile(file: string, home: string = os.homedir()): string {
	const relative = path.relative(home, file);
	return relative && !relative.startsWith('..') && !path.isAbsolute(relative) ? `~${path.sep}${relative}` : file;
}

/**
 * Creates `file` holding `text`, readable and writable by its user alone, in one step: a whole file or none, never over one that is
 * there (CONFIGURATION-1.3). False where another window or the person made it first, which then stays as it is. The file is written
 * beside it first and then linked into place, which is atomic and never replaces a file; a file system without hard links is said
 * as a failure, never given a file another window could read half written.
 */
export function createExclusively(file: string, text: string): boolean {
	fs.mkdirSync(path.dirname(file), { recursive: true, mode: 0o700 });
	const temporary = path.join(path.dirname(file), `.${path.basename(file)}.${process.pid}.${randomUUID()}.tmp`);
	try {
		fs.writeFileSync(temporary, text, { mode: 0o600, flag: 'wx' });
		try {
			fs.linkSync(temporary, file);
			return true;
		} catch (err) {
			if ((err as NodeJS.ErrnoException).code === 'EEXIST') {
				return false;
			}
			throw err;
		}
	} finally {
		try {
			fs.unlinkSync(temporary);
		} catch {
			// Never made, or gone already
		}
	}
}

/**
 * The icon the CLI `cli` shows (CONFIGURATION-2.4), read from the settings file `file` now: its entry's `icon`, else its entry's
 * `type`, else - no entry, or no file - the ID itself. Cards, tabs and pickers draw a value they know no image for as `facade-pearl`,
 * as they do `custom`.
 */
export function entryIcon(file: string, cli: string): string {
	let text: string;
	try {
		text = fs.readFileSync(file, 'utf8');
	} catch {
		return cli;
	}
	const settings: unknown = parse(text);
	const clis: unknown = typeof settings === 'object' && settings !== null ? Reflect.get(settings, 'clis') : undefined;
	const entry: unknown = typeof clis === 'object' && clis !== null && Object.hasOwn(clis, cli) ? Reflect.get(clis, cli) : undefined;
	if (typeof entry !== 'object' || entry === null) {
		return cli;
	}
	const { icon, type } = entry as Record<string, unknown>;
	return typeof icon === 'string' ? icon : typeof type === 'string' ? type : cli;
}

/** Open VS Code's Facade Framework section or the configured setting itself (CONFIGURATION-1.2). */
export function openFacadeSettings(query: string): Thenable<unknown> {
	return vscode.env.remoteName !== undefined
		? vscode.commands.executeCommand('workbench.action.openRemoteSettings', { query })
		: vscode.commands.executeCommand('workbench.action.openSettings2', { query });
}

export async function openSettingsOf(extensionId: string): Promise<void> {
	if (vscode.env.remoteName !== undefined && vscode.workspace.getConfiguration('workbench.settings').get('editor') === 'json') {
		await vscode.commands.executeCommand(COMMANDS.openSettingsFile);
		return;
	}
	await openFacadeSettings(`@ext:${extensionId}`);
}

/**
 * Open the execution host's actual settings file on demand (CONFIGURATION-7.1, UX-6.2). A failure is one sentence (UX-1.3):
 * `open` rejects with it and the command shows it.
 */
export function frameworkSettings(options: { readonly status: () => Promise<{ readonly settings_file: string }>; readonly log: LogPort }): {
	readonly open: () => Promise<void>;
	register(): vscode.Disposable;
} {
	const open = async (): Promise<void> => {
		let file: string;
		try {
			({ settings_file: file } = await options.status());
		} catch (error) {
			throw new Error(vscode.l10n.t("Could not open facade.json: {0}.", clauseOf(messageOf(error))));
		}
		if (!path.isAbsolute(file)) {
			throw new Error(vscode.l10n.t("Could not open facade.json: Facade Code did not provide its path."));
		}
		const shown = shownFile(file);
		try {
			// An empty object uses Facade Framework's defaults. A concurrent creator keeps its file.
			if (!fs.existsSync(file) && createExclusively(file, '{}\n')) {
				options.log.event(`Created ${shown}`);
			}
		} catch (error) {
			throw new Error(vscode.l10n.t("Could not create {0}: {1}.", shown, clauseOf(messageOf(error))));
		}
		try {
			await vscode.window.showTextDocument(vscode.Uri.file(file), { preview: false });
		} catch (error) {
			throw new Error(vscode.l10n.t("Could not open {0}: {1}.", shown, clauseOf(messageOf(error))));
		}
	};
	return {
		open,
		register: () => vscode.commands.registerCommand(COMMANDS.openSettingsFile, async () => {
			try {
				await open();
			} catch (error) {
				void showNotification('error', messageOf(error));
			}
		})
	};
}
