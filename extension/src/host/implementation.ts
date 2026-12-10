/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import { createHash } from 'crypto';
import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';
import { messageOf } from '../base/errors';
import type { AgentRef, ResumeCandidate } from '../base/frameworkProtocol';
import { isJsonObject } from '../base/json';
import { isWindowIdentity, WINDOW_IDENTITY_COMMAND } from '../base/windowIdentity';
import { resolveWorkspaceRecord } from '../record/workspace';
import { stopLegacyRuns, type LegacyStop } from './legacyCutover';
import { isLegacyWorkspaceKey, type LegacyPredecessor } from './legacyPins';
import { showNotification, sitePage } from './notify';

/** The site's guide to the upgrade from 0.1.5: what changed and what happens to the workspace's agents (WIN-29). */
const UPGRADE_PAGE = 'extension/upgrade';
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
	resume(candidate: ResumeCandidate): Promise<{ readonly reference: AgentRef; readonly name: string }>;
	restoreName(agent: { readonly reference: AgentRef; readonly name: string }, name: string): Promise<unknown>;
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
		// WIN-29: a verified predecessor with a Framework roster already uses the compatible engine.
		const roster = path.join(home, 'workspaces', predecessor.owner, 'orchestrator-workspace.json');
		result = await stopLegacyRuns(home, predecessor.owner, !fs.existsSync(roster));
	} catch (error) {
		log(`Could not stop the legacy agents of workspace ${predecessor.owner}: ${messageOf(error)}`);
		return undefined;
	}
	for (const fact of result.facts) { log(fact); }
	if (result.announce) {
		const learnMore = vscode.l10n.t('Learn More');
		void showNotification('information', vscode.l10n.t('Facade Code’s engine has been rewritten in Rust as Facade Framework, built for high performance. Select Learn More to see what’s new in 0.1.6.'), learnMore).then(chosen => {
			if (chosen === learnMore) { void vscode.env.openExternal(vscode.Uri.parse(sitePage(UPGRADE_PAGE))); }
		});
	}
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
				const agent = await deps.resume({ target: { kind: 'session', machine_id: deps.machineId, cli, session: sessionId, folder: cwd },
					machine_id: deps.machineId, cli, folder: cwd, session: sessionId });
				if (run.name) { await deps.restoreName(agent, run.name); }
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
	if (failed) {
		const text = resumed === 1
			? vscode.l10n.t('After the update, 1 agent was resumed and {0} could not be resumed. Open Output and select Facade Code for details.', failed)
			: vscode.l10n.t('After the update, {0} agents were resumed and {1} could not be resumed. Open Output and select Facade Code for details.', resumed, failed);
		void showNotification('information', text);
	}
}
