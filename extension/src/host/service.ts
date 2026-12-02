/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as path from 'path';
import * as vscode from 'vscode';
import { messageOf } from '../base/errors';
import { facadeRoot, RelativeFacadeHome } from '../record/paths';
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

/** The page Windows Security's Learn More opens (ARCHITECTURE-6.5); a placeholder until it exists. */
export const WINDOWS_SECURITY_PAGE = 'https://facadecode.com/windows-security';

/** The `Facade Extension` log: the whole chain of a failed start goes there, and Show Log opens it (ARCHITECTURE-3.3, 6.5). */
export interface StartupLog {
	error(line: string): void;
	show(): void;
}

type StartupAction = 'reload' | 'showLog' | 'learnMore' | 'openSetting';

/** What a failed start says, in the panel and its notification, and the only actions that can resolve it (ARCHITECTURE-6.5). */
interface StartupWords {
	readonly text: string;
	readonly actions: readonly StartupAction[];
	/** The setting Open Settings goes to. */
	readonly setting?: string;
}

function wordsOf(err: unknown): StartupWords {
	if (err instanceof ActivationError) {
		return err.opensSetting !== undefined ? { text: err.message, actions: ['openSetting'], setting: err.opensSetting } : { text: err.message, actions: [] };
	}
	const failure = startupFailureOf(err);
	switch (failure.kind) {
		case 'windowsSecurity':
			return { text: vscode.l10n.t("Windows Security blocked Facade Framework. Click Learn More to see how to allow it in your security settings."), actions: ['learnMore'] };
		case 'version':
			return { text: vscode.l10n.t("Facade Framework on this machine is a different version. Update Facade Extension, then reload the window."), actions: [] };
		case 'missing':
			return { text: vscode.l10n.t("Facade Framework is missing from this extension. Reinstall Facade Extension."), actions: [] };
		case 'otherUser':
			// {0} is the Facade home's folder
			return { text: vscode.l10n.t("Facade Code will not connect: {0} belongs to another user.", failure.folder), actions: [] };
		case 'other':
			// {0} is the innermost reason, without the step that failed. Facade Framework's program itself not run: its name (EXT-12)
			return {
				text: failure.program
					? vscode.l10n.t("Could not start Facade Framework: {0}.", failure.reason)
					: vscode.l10n.t("Could not start Facade Code: {0}.", failure.reason),
				actions: failure.reloadHelps ? ['reload', 'showLog'] : ['showLog']
			};
	}
}

/** Each error of the chain in English, outermost first, for the log (UX-2.4). */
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

/** The panel in place of its progress and cards: the words, and Learn More where Windows Security blocked the program (PANEL-1.2). */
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
 * resolve it; the whole chain goes to the log (ARCHITECTURE-6.5). Each of Facade Extension's commands shows the notification again,
 * rather than that the editor has no such command (ARCHITECTURE-4.3).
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

/** Resolve the execution home before checking for a prior implementation (ARCHITECTURE-1.4). */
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
			throw new ActivationError(vscode.l10n.t("FACADE_HOME must be an absolute path: {0}.", error.value));
		}
		throw error;
	}
	const home = path.join(root, 'extension');
	const predecessor = await legacyPredecessor(context, home);
	const stop = await activateFramework(context, { root, home, output, legacy: { predecessor, pins: owner => legacyPinMigration(home, owner) } });
	// Only New Agent... and Open Settings are in the Command Palette until Facade Framework is ready (UX-3.1)
	await vscode.commands.executeCommand('setContext', 'facade.implementation', 'framework');
	return stop;
}
