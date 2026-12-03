/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import { createHash } from 'crypto';
import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';
import { messageOf } from '../base/errors';
import type { ResumeCandidate } from '../base/frameworkProtocol';
import { isJsonObject } from '../base/json';
import { isWindowIdentity, WINDOW_IDENTITY_COMMAND } from '../base/windowIdentity';
import { resolveWorkspaceRecord } from '../record/workspace';
import { stopLegacyRuns, type LegacyStop } from './legacyCutover';
import { isLegacyWorkspaceKey, type LegacyPredecessor } from './legacyPins';
import { showNotification } from './notify';

const UPGRADE_PAGE = 'https://github.com/y5ez3g/facadecode/blob/main/extension/GUIDE.md#upgrading-your-workspace';
/** The workspace keys VS Code's storage keeps for a window: the released build's, and the one a window without a folder records. */
const WORKSPACE_KEY = 'facade.workspaceKey';
const EMPTY_WORKSPACE_KEY = 'facade.orchestratorEmptyWorkspaceKey';

/**
 * The released 0.1.5 workspace this window continues, where the URI ledger or the native window verifies one, or, for a window
 * without a folder whose native token is gone after an editor restart, the workspace key VS Code's storage kept (WIN-23).
 */
export async function legacyPredecessor(context: vscode.ExtensionContext, home: string): Promise<LegacyPredecessor | undefined> {
	const folders = (vscode.workspace.workspaceFolders ?? []).map(folder => folder.uri.toString());
	const session = vscode.env.sessionId;
	const workspace = vscode.workspace.workspaceFile ?? vscode.workspace.workspaceFolders?.[0]?.uri;
	const uri = workspace?.toString() ?? `untitled:${session}`;
	let reply: unknown;
	try { reply = await vscode.commands.executeCommand(WINDOW_IDENTITY_COMMAND, session); }
	catch { /* The URI ledger can still verify this workspace. */ }
	const window = isWindowIdentity(reply, session) ? reply : undefined;
	const stored = (key: string) => {
		const value = context.workspaceState.get<unknown>(key);
		return isLegacyWorkspaceKey(value) ? value : undefined;
	};
	const record = resolveWorkspaceRecord(uri, home, undefined, window ? { token: window.token, folders } : undefined);
	const owner = record.handedOver ?? record.binding.key ?? (!folders.length
		? (window ? folderlessOwner(home, window.token, uri) : undefined) ?? stored(WORKSPACE_KEY) ?? stored(EMPTY_WORKSPACE_KEY)
		: undefined);
	return owner ? { owner, window } : undefined;
}

function folderlessOwner(home: string, token: string, uri: string): string | undefined {
	const key = createHash('sha256').update(token).digest('hex').slice(0, 16);
	try {
		const prior: unknown = JSON.parse(fs.readFileSync(path.join(home, 'windows', `${key}.json`), 'utf8'));
		const normalized = uri.replace(/\/+$/, '');
		const expected = process.platform === 'linux' ? normalized : normalized.toLowerCase();
		if (isJsonObject(prior) && isLegacyWorkspaceKey(prior.key) && Array.isArray(prior.folders) && !prior.folders.length
			&& typeof prior.uri === 'string' && (prior.uri === expected
				|| prior.uri.startsWith('untitled:') && expected.startsWith('untitled:'))) {
			return prior.key;
		}
	} catch { /* No verified native predecessor. */ }
	return undefined;
}

/** What resuming the stopped legacy agents needs from the connected window. */
export interface LegacyResume {
	readonly machineId: string;
	/** Resumes a saved session through Facade Framework and shows it in this workspace. */
	resume(candidate: ResumeCandidate): Promise<unknown>;
	/** Whether Facade Framework answered that the saved session is gone. */
	isMissingSession(error: unknown): boolean;
	/** Starts the CLI again on this machine, in the folder, with the name, shows it in this workspace and answers its reference. */
	start(again: { readonly cli: string; readonly folder: string; readonly name?: string }): Promise<string>;
	/** Whether the saved Pin with this ID now holds a Facade Framework agent. */
	pinned(id: string): boolean;
}

export interface LegacyUpgrade {
	/** Resumes the stopped agents that are not pinned and says what the upgrade did. Call it after the Pins were restored. */
	resume(deps: LegacyResume): Promise<void>;
}

/**
 * WIN-26, steps 1 and 2: once Facade Framework is connected, stops this workspace's legacy agents and confirms
 * their exits, before the workspace reads its Pins. Answers nothing where no legacy agent of this workspace ran.
 */
export async function stopLegacyAgents(home: string, predecessor: LegacyPredecessor | undefined,
	log: (text: string) => void): Promise<LegacyUpgrade | undefined> {
	if (!predecessor) { return undefined; }
	let result: LegacyStop;
	try {
		result = await stopLegacyRuns(home, predecessor.owner);
	} catch (error) {
		log(`Could not stop the legacy agents of workspace ${predecessor.owner}: ${messageOf(error)}`);
		return undefined;
	}
	for (const fact of result.facts) { log(fact); }
	if (!result.stopped.length && !result.unconfirmed.length) { return undefined; }
	log(`Stopped ${result.stopped.length} legacy agents of workspace ${predecessor.owner}: ${result.stopped.map(run => run.run).join(', ')}.`);
	for (const run of result.unconfirmed) {
		log(`Could not confirm that legacy agent ${run} exited. Its session stays with it until it does.`);
	}
	return { resume: deps => resumeStopped(result, deps, log) };
}

/** WIN-28, WIN-29, steps 3 and 4, and the one notification. */
async function resumeStopped(stop: LegacyStop, deps: LegacyResume, log: (text: string) => void): Promise<void> {
	let resumed = 0;
	let failed = stop.unconfirmed.length;
	const pins = new Set<string>();
	for (const run of stop.stopped) {
		const { cli, cwd, sessionId } = run;
		if (run.pin !== undefined) {
			// Workspace agents resume a pinned one, or start it again, as they restore the Pins (WIN-28, AGENT-31): once per Pin.
			if (pins.has(run.pin)) { continue; }
			pins.add(run.pin);
			if (deps.pinned(run.pin)) { resumed++; }
			else {
				failed++;
				log(`Could not resume legacy agent ${run.run}: its Pin did not restore.`);
			}
			continue;
		}
		if (sessionId) {
			try {
				await deps.resume({ target: { kind: 'session', machine_id: deps.machineId, cli, session: sessionId, folder: cwd },
					machine_id: deps.machineId, cli, folder: cwd, session: sessionId });
				resumed++;
				log(`Resumed legacy session ${sessionId} of ${cli} in ${cwd}.`);
				continue;
			} catch (error) {
				if (!deps.isMissingSession(error)) {
					failed++;
					log(`Could not resume legacy session ${sessionId} of ${cli} in ${cwd}: ${messageOf(error)}`);
					continue;
				}
			}
		}
		// WIN-28: without a saved session it starts again, with its CLI, in its folder, with its name, and counts as resumed
		try {
			if (!cli || !cwd) { throw new Error('its CLI or folder is unknown'); }
			const reference = await deps.start({ cli, folder: cwd, ...run.name ? { name: run.name } : {} });
			resumed++;
			log(`Started legacy agent ${run.run} again as ${reference}: it had no saved session.`);
		} catch (error) {
			failed++;
			log(`Could not start legacy agent ${run.run} again: ${messageOf(error)}`);
		}
	}
	const text = !failed ? resumed === 1 ? vscode.l10n.t('Facade Extension updated. 1 agent resumed.')
		: vscode.l10n.t('Facade Extension updated. {0} agents resumed.', resumed)
		: resumed === 1 ? vscode.l10n.t('Facade Extension updated. 1 agent resumed, {0} failed to resume.', failed)
			: vscode.l10n.t('Facade Extension updated. {0} agents resumed, {1} failed to resume.', resumed, failed);
	const learnMore = vscode.l10n.t('Learn More');
	void showNotification('information', text, learnMore).then(chosen => {
		if (chosen === learnMore) { void vscode.env.openExternal(vscode.Uri.parse(UPGRADE_PAGE)); }
	});
}
