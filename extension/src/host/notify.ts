/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';

/** The most a notification shows, ellipsis included (EXT-10). */
export const NOTIFICATION_LIMIT = 300;

/**
 * A notification's text: one line, at most 300 code points with an ellipsis, with Markdown links and command URIs neutralized
 * so user or CLI text cannot become an action (EXT-10).
 */
export function notificationText(text: string): string {
	const line = text.replace(/[\r\n\t]+/g, ' ').replace(/\s{2,}/g, ' ').trim();
	const neutral = line.replace(/\]\(/g, ']​(').replace(/\b(command|vscode|vscode-insiders):/gi, '$1​:');
	const points = [...neutral];
	return points.length <= NOTIFICATION_LIMIT ? neutral : `${points.slice(0, NOTIFICATION_LIMIT - 1).join('')}…`;
}

/** Shows one notification with the given actions and resolves to the chosen action (EXT-10). */
export function showNotification(kind: 'error' | 'warning' | 'information', text: string, ...actions: string[]): Thenable<string | undefined> {
	const message = notificationText(text);
	return kind === 'error' ? vscode.window.showErrorMessage(message, ...actions)
		: kind === 'warning' ? vscode.window.showWarningMessage(message, ...actions)
			: vscode.window.showInformationMessage(message, ...actions);
}
