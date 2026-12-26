/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import { clauseOf, GuidedError, messageOf, StopUnconfirmed } from '../base/errors';

type Action = 'start' | 'open' | 'rename' | 'stop' | 'pin' | 'unpin' | 'resume' | 'resumePin' | 'removeMachine' | 'revokeAccess';

/** Join two complete localized sentences in their language's typography (EXT-12). */
export function withNextStep(sentence: string, next: string): string {
	return vscode.l10n.t('{0} {1}', sentence, next);
}

/** Prefer recovery supplied by the cause over a general instruction for the operation. */
export function nextStepOf(error: unknown): string | undefined;
export function nextStepOf(error: unknown, fallback: string): string;
export function nextStepOf(error: unknown, fallback?: string): string | undefined {
	for (let part = error; part instanceof Error; part = part.cause) {
		if (part instanceof GuidedError && part.nextStep) { return part.nextStep; }
	}
	return fallback;
}

export function failureText(action: Action, target: string, error: unknown, settingsFile = false): string {
	for (let part = error; part instanceof Error; part = part.cause) {
		if (part instanceof StopUnconfirmed) {
			return vscode.l10n.t('Facade Code could not confirm whether {0} stopped. Check whether the agent is still running before trying again.', target);
		}
		if ('reason' in part && part.reason === 'ended') {
			return vscode.l10n.t('{0} has ended. Use Resume Agent to continue.', target);
		}
	}
	const reason = clauseOf(messageOf(error));
	let sentence: string;
	switch (action) {
		case 'start': sentence = vscode.l10n.t('Facade Code could not start {0}: {1}.', target, reason); break;
		case 'open': sentence = vscode.l10n.t('Facade Code could not open {0}: {1}.', target, reason); break;
		case 'rename': sentence = vscode.l10n.t('Facade Code could not rename {0}: {1}.', target, reason); break;
		case 'stop': sentence = vscode.l10n.t('Facade Code could not stop {0}: {1}.', target, reason); break;
		case 'pin': sentence = vscode.l10n.t('Facade Code could not pin {0}: {1}.', target, reason); break;
		case 'unpin': sentence = vscode.l10n.t('Facade Code could not unpin {0}: {1}.', target, reason); break;
		case 'resume': sentence = vscode.l10n.t('Facade Code could not resume {0}: {1}.', target, reason); break;
		case 'resumePin': sentence = vscode.l10n.t('Facade Code could not resume pinned agent {0}: {1}.', target, reason); break;
		case 'removeMachine': sentence = vscode.l10n.t('Facade Code could not remove the connection to {0}: {1}.', target, reason); break;
		case 'revokeAccess': sentence = vscode.l10n.t('Removed the connection to {0}. Facade Code could not revoke SSH access from {0} to this machine: {1}.', target, reason); break;
	}
	const fallback = settingsFile ? vscode.l10n.t('Select Edit in facade.json to correct the configuration.')
		: action === 'resumePin' ? vscode.l10n.t('Fix the reported problem or select Unpin to stop this agent from resuming automatically.')
		: vscode.l10n.t('Fix the reported problem and try again.');
	return withNextStep(sentence, nextStepOf(error, fallback));
}
