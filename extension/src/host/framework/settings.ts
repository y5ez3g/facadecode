/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as fs from 'fs';
import * as os from 'os';
import { parse } from 'jsonc-parser';
import * as path from 'path';
import * as vscode from 'vscode';
import { clauseOf, messageOf } from '../../base/errors';
import { COMMANDS } from '../../ui/catalog';
import { failureText, nextStepOf } from '../../ui/failures';
import { showNotification } from '../notify';

/** `file` as the person reads it: from their home folder as `~` where it is there. */
export function shownFile(file: string, home: string = os.homedir()): string {
	const relative = path.relative(home, file);
	return relative && !relative.startsWith('..') && !path.isAbsolute(relative) ? `~${path.sep}${relative}` : file;
}

/**
 * The icon the CLI `cli` shows (VIEW-16), read from the settings file `file` now: its entry's `icon`, else its entry's
 * `type`, else - no entry, or no file - the ID itself. Cards, tabs and pickers draw a value they know no image for as `facade-pearl`,
 * as they do `custom`.
 */
export function entryIcon(file: string, cli: string): string {
	return entryIcons(file)(cli);
}

/**
 * The icon each CLI shows, as `entryIcon` says it, from one reading of the settings file `file` now: the panel's cards are drawn
 * from one reading each time, however many there are (VIEW-16).
 */
export function entryIcons(file: string): (cli: string) => string {
	let text: string;
	try {
		text = fs.readFileSync(file, 'utf8');
	} catch {
		return cli => cli;
	}
	const settings: unknown = parse(text);
	const clis: unknown = typeof settings === 'object' && settings !== null ? Reflect.get(settings, 'clis') : undefined;
	return cli => {
		const entry: unknown = typeof clis === 'object' && clis !== null && Object.hasOwn(clis, cli) ? Reflect.get(clis, cli) : undefined;
		if (typeof entry !== 'object' || entry === null) {
			return cli;
		}
		const { icon, type } = entry as Record<string, unknown>;
		return typeof icon === 'string' ? icon : typeof type === 'string' ? type : cli;
	};
}

/** Open VS Code's Facade Framework section or the configured setting itself (CMD-10). */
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
 * Open the execution host's actual settings file on demand (CMD-11). An error describes the failure and its next step (EXT-13):
 * `open` rejects with it and the command shows it.
 */
export function frameworkSettings(options: { readonly status: () => Promise<{ readonly settings_file: string }>; readonly listClis: () => Promise<unknown> }): {
	readonly open: () => Promise<void>;
	register(): vscode.Disposable;
} {
	const open = async (): Promise<void> => {
		let file: string;
		try {
			({ settings_file: file } = await options.status());
		} catch (error) {
			throw new Error(nextStepOf(error) ? failureText('open', 'facade.json', error)
				: vscode.l10n.t("Facade Code could not open facade.json: {0}. Please resolve the issue and try again.", clauseOf(messageOf(error))), { cause: error });
		}
		if (!path.isAbsolute(file)) {
			throw new Error(vscode.l10n.t("Facade Code could not find the path to facade.json. Open the file manually from your Facade Code data folder."));
		}
		const shown = shownFile(file);
		try {
			// SET-2: a Framework settings read creates its commented template if needed.
			if (!fs.existsSync(file)) { await options.listClis(); }
			await vscode.window.showTextDocument(vscode.Uri.file(file), { preview: false });
		} catch (error) {
			throw new Error(nextStepOf(error) ? failureText('open', shown, error)
				: vscode.l10n.t('Facade Code could not open "{0}": {1}. Please resolve the issue and try again.', shown, clauseOf(messageOf(error))), { cause: error });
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
