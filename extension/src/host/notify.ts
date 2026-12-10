/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';

/** The most a notification shows, ellipsis included (EXT-10). */
export const NOTIFICATION_LIMIT = 300;

/**
 * A documentation page of facadecode.com, such as `extension/upgrade`, in the language of the extension's own words: the
 * editor's where the extension carries a translation into it, as the site does for each of them, and English otherwise (EXT-21).
 */
export function sitePage(page: string): string {
	const language = vscode.l10n.bundle ? `${vscode.env.language.toLowerCase()}/` : '';
	return `https://facadecode.com/${language}docs/${page}/`;
}

/**
 * A notification's text: one line, at most 300 code points with an ellipsis, with Markdown links and command URIs neutralized
 * so user or CLI text cannot become an action (EXT-10).
 */
export function notificationText(text: string): string {
	const line = text.replace(/[\r\n\t]+/g, ' ').replace(/\s{2,}/g, ' ').trim();
	const neutral = line.replace(/\]\(/g, ']​(').replace(/\b(command|vscode|vscode-insiders):/gi, '$1​:');
	const points = [...neutral];
	if (points.length <= NOTIFICATION_LIMIT) { return neutral; }
	// Keep the final instruction visible when a name, file path or external error consumes the first sentence.
	const sentences = [...new Intl.Segmenter(undefined, { granularity: 'sentence' }).segment(neutral)];
	const last = sentences.at(-1);
	if (last && last.index > 0) {
		const separator = neutral.slice(0, last.index).match(/\s+$/u)?.[0] ?? '';
		const tail = [...last.segment];
		const keep = Math.min(tail.length, NOTIFICATION_LIMIT - 40);
		const ending = keep === tail.length ? last.segment : tail.slice(0, keep - 1).join('') + '…';
		return points.slice(0, NOTIFICATION_LIMIT - keep - separator.length - 1).join('') + '…' + separator + ending;
	}
	return points.slice(0, NOTIFICATION_LIMIT - 1).join('') + '…';
}

/** Shows one notification with the given actions and resolves to the chosen action (EXT-10). */
export function showNotification(kind: 'error' | 'warning' | 'information', text: string, ...actions: string[]): Thenable<string | undefined> {
	const message = notificationText(text);
	return kind === 'error' ? vscode.window.showErrorMessage(message, ...actions)
		: kind === 'warning' ? vscode.window.showWarningMessage(message, ...actions)
			: vscode.window.showInformationMessage(message, ...actions);
}
