/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as path from 'path';
import { isDeepStrictEqual } from 'util';
import * as vscode from 'vscode';
import { messageOf } from '../base/errors';
import { facadeRoot, RelativeFacadeHome } from '../record/paths';
import { WorkspaceUriError } from '../record/workspace';
import { COMMANDS, PANEL_VIEW } from '../ui/catalog';
import { openSettingsLabel } from '../ui/presentation';
import { ActivationError, activateFramework } from './framework/index';
import { startupFailureOf } from './framework/rpc';
import { openFacadeSettings } from './framework/settings';
import { homeReloadText, UnusableHome, unusableHomeText, useFacadeHome } from './home';
import { legacyPredecessor } from './implementation';
import { legacyPinMigration } from './legacyCutover';
import { showNotification } from './notify';

export { ActivationError };

/** The Facade Code troubleshooting guide explains the block and links to Protection History (WIN-17). */
export const WINDOWS_SECURITY_PAGE = 'https://github.com/y5ez3g/facadecode/blob/main/extension/GUIDE.md#windows-security';

/** The `Facade Extension` log: the whole chain of a failed start goes there, and Show Log opens it (WIN-36). */
export interface StartupLog {
	error(line: string): void;
	show(): void;
}

type StartupAction = 'reload' | 'showLog' | 'learnMore' | 'openSetting';

/** What a failed start says, in the panel and its notification, and the only actions that can resolve it (WIN-15). */
interface StartupWords {
	readonly text: string;
	readonly actions: readonly StartupAction[];
	/** The setting Open Settings goes to. */
	readonly setting?: string;
}

function wordsOf(err: unknown): StartupWords {
	for (let cause = err; cause instanceof Error; cause = cause.cause) {
		if (cause instanceof WorkspaceUriError) {
			const reason = cause.changed ? vscode.l10n.t('the saved workspace information changed while Facade Code was opening this workspace')
				: vscode.l10n.t('the saved workspace information is invalid');
			return { text: vscode.l10n.t('Facade Code could not start: {0}. Open the Facade Code log for details.', reason), actions: ['showLog'] };
		}
	}
	if (err instanceof ActivationError) {
		return err.opensSetting !== undefined ? { text: err.message, actions: ['openSetting'], setting: err.opensSetting } : { text: err.message, actions: [] };
	}
	const failure = startupFailureOf(err);
	switch (failure.kind) {
		case 'windowsSecurity':
			return { text: vscode.l10n.t("Windows Security blocked Facade Code from starting. Select Learn More to see why this can happen and how to resolve it."), actions: ['learnMore'] };
		case 'version':
			return { text: vscode.l10n.t("Facade Code cannot connect to its background service because their versions are incompatible. Please update the Facade Code extension, then reload the window."), actions: [] };
		case 'missing':
			return { text: vscode.l10n.t("Facade Code is missing a required program. Please reinstall the Facade Code extension."), actions: [] };
		case 'notFolder':
			return { text: vscode.l10n.t('Facade Code cannot start because "{0}" is not a folder. Please move the item at this path to another location, then reload the window.', failure.folder), actions: [] };
		case 'symbolicLink':
			return { text: vscode.l10n.t('Facade Code cannot start because "{0}" is a symbolic link. Please move the link to another location, then reload the window.', failure.folder), actions: [] };
		case 'otherUser':
			return { text: vscode.l10n.t("Facade Code cannot start because the temporary folder \"{0}\" belongs to another user account. Please change the folder’s owner to the account you use to run VS Code, then reload the window.", failure.folder), actions: [] };
		case 'other':
			// {0} is the innermost reason, without the step that failed. Facade Framework's program itself not run: its name (EXT-12)
			return {
				text: vscode.l10n.t("Facade Code could not start: {0}. Open the Facade Code log for details.", failure.reason),
				actions: failure.reloadHelps ? ['reload', 'showLog'] : ['showLog']
			};
	}
}

/** Each error of the chain in English, outermost first, for the log (WIN-36). */
function chainOf(err: unknown): string {
	const lines: string[] = [];
	for (let error: unknown = err; error !== undefined; error = error instanceof Error ? error.cause : undefined) {
		const english: unknown = error instanceof Error ? Reflect.get(error, 'english') : undefined;
		lines.push(typeof english === 'string' ? english : messageOf(error));
	}
	return lines.join(' <- ');
}

function escaped(text: string): string {
	return text.replace(/[&<>"']/g, char => `&#${char.charCodeAt(0)};`);
}

/** The panel in place of its progress and cards: the words, and Learn More where Windows Security blocked the program (VIEW-8). */
function failurePage(words: StartupWords): string {
	const learnMore = words.actions.includes('learnMore')
		? `<p><a class="button" href="${WINDOWS_SECURITY_PAGE}">${escaped(vscode.l10n.t("Learn More"))}</a></p>` : '';
	return '<!DOCTYPE html><html><head><meta charset="UTF-8">'
		+ `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'"><style>`
		+ 'body { padding: 0 8px; } p { overflow-wrap: anywhere; }'
		+ '.button { display: block; box-sizing: border-box; width: 100%; max-width: 300px; margin: 0 auto; padding: 4px; text-align: center; '
		+ 'text-decoration: none; border-radius: 2px; color: var(--vscode-button-foreground); background: var(--vscode-button-background); }'
		+ '.button:hover { background: var(--vscode-button-hoverBackground); }'
		+ '.button:focus { outline: 1px solid var(--vscode-focusBorder); outline-offset: 2px; }'
		+ `</style></head><body><p>${escaped(words.text)}</p>${learnMore}</body></html>`;
}

/**
 * A window whose Facade Framework could not start says why in one line, in the panel and a notification, with only the actions that can
 * resolve it; the whole chain goes to the log (WIN-15). Each of Facade Extension's commands shows the notification again,
 * rather than that the editor has no such command (WIN-18).
 */
export function sayActivationFailed(context: vscode.ExtensionContext, err: unknown, log: StartupLog): void {
	log.error(`Facade Extension could not start: ${chainOf(err)}`);
	const words = wordsOf(err);
	try {
		context.subscriptions.push(vscode.window.registerWebviewViewProvider(PANEL_VIEW, {
			resolveWebviewView: view => {
				view.webview.options = { enableScripts: false };
				view.webview.html = failurePage(words);
			}
		}));
	} catch {
		// The panel of the part that did start shows itself
	}
	const labels: Record<StartupAction, string> = {
		reload: vscode.l10n.t("Reload Window"),
		showLog: vscode.l10n.t("Show Log"),
		learnMore: vscode.l10n.t("Learn More"),
		openSetting: openSettingsLabel()
	};
	const say = async () => {
		const chosen = await showNotification('error', words.text, ...words.actions.map(action => labels[action]));
		switch (words.actions.find(action => labels[action] === chosen)) {
			case 'reload':
				await vscode.commands.executeCommand('workbench.action.reloadWindow');
				break;
			case 'showLog':
				log.show();
				break;
			case 'learnMore':
				await vscode.env.openExternal(vscode.Uri.parse(WINDOWS_SECURITY_PAGE));
				break;
			case 'openSetting':
				await openFacadeSettings(`@id:${words.setting}`);
				break;
		}
	};
	void say();
	for (const id of Object.values(COMMANDS)) {
		try {
			context.subscriptions.push(vscode.commands.registerCommand(id, say));
		} catch {
			// Registered by the part that did start
		}
	}
}

/** The settings one section of the manifest's `configuration` declares, by key, each with the default it declares, if any. */
interface DeclaredSettings {
	readonly properties?: Readonly<Record<string, { readonly default?: unknown }>>;
}

/** The workspace's record of the version whose update last reloaded its window (WIN-38). */
const RELOADED_FOR_UPDATE = 'facade.reloadedForUpdate';

/**
 * Reloads the window where it holds other defaults for the extension's settings than its manifest declares, and says whether it
 * does (WIN-38). Restart Extensions runs the new version, but the window keeps the icons, views and settings it registered for the
 * earlier one until it reloads; the settings' defaults are the part of that registration the extension can read. The caller starts
 * nothing before, so the reload stops no agent (WIN-21), and the upgrade from 0.1.5 runs once, in the reloaded window. A workspace
 * reloads so once per version: defaults that a reload does not change cannot reload it again and again.
 */
export async function reloadAfterUpdate(context: vscode.ExtensionContext): Promise<boolean> {
	const configuration = vscode.workspace.getConfiguration();
	const manifest = context.extension.packageJSON;
	const sections: readonly DeclaredSettings[] = [manifest.contributes?.configuration ?? []].flat();
	const loaded = sections.every(section => Object.entries(section.properties ?? {}).every(([key, setting]) =>
		!('default' in setting) || isDeepStrictEqual(configuration.inspect(key)?.defaultValue, setting.default)));
	const version = String(manifest.version);
	if (loaded || context.workspaceState.get(RELOADED_FOR_UPDATE) === version) {
		return false;
	}
	await context.workspaceState.update(RELOADED_FOR_UPDATE, version);
	await vscode.commands.executeCommand('workbench.action.reloadWindow');
	return true;
}

/** Resolve the execution home before checking for a prior implementation (WIN-1). */
export async function activateFacade(context: vscode.ExtensionContext, output: vscode.LogOutputChannel): Promise<() => Promise<void>> {
	let root: string;
	try {
		useFacadeHome(context, { terminals: true, offerReload: true, reloadText: homeReloadText });
		root = facadeRoot();
	} catch (error) {
		if (error instanceof UnusableHome) {
			throw new ActivationError(unusableHomeText(error.value), 'facade.home');
		}
		if (error instanceof RelativeFacadeHome) {
			throw new ActivationError(vscode.l10n.t("FACADE_HOME is set to a relative path: \"{0}\". Set it to an absolute path.", error.value));
		}
		throw error;
	}
	const home = path.join(root, 'extension');
	const predecessor = await legacyPredecessor(context, home);
	const stop = await activateFramework(context, { root, home, output, legacy: { predecessor, pins: owner => legacyPinMigration(home, owner) } });
	// Only Open Settings is in the Command Palette until Facade Framework is ready (CMD-6)
	await vscode.commands.executeCommand('setContext', 'facade.implementation', 'framework');
	return stop;
}
