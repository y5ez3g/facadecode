/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// A workspace extension beside Facade Extension exercises real close and reload (TAB-35).
// The runner keeps this workspace's profile and starts the next window when this one deactivates.

import * as assert from 'assert';
import { execFileSync } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';
import type { AgentInfo, AgentListEntry, DaemonHelloResult, InspectResult } from '../../base/frameworkProtocol';
import type { FrameworkPin } from '../../core/ports';
import type { PanelState } from '../../webview/protocol';
import { agentNumber, FrameworkConnectionClosed, frameworkCall, helloInFramework, normalizeDriveLetter, until } from './editors';

type Card = PanelState['cards'][number];

export interface RunningAgent {
	readonly id: string;
	readonly pid: number;
	readonly session: string;
	readonly cwd: string;
}

type Closing =
	| { readonly after: 'reload'; readonly before: RunningAgent; readonly screenText: string }
	| { readonly after: 'pins'; readonly before: RunningAgent; readonly unpinned: RunningAgent; readonly removed: string };

export type Step = { readonly phase: 'started'; readonly agent: RunningAgent }
	| ({ readonly phase: 'closed' } & Closing)
	| { readonly phase: 'reloaded' | 'reopened' | 'replaced' | 'done' | 'error'; readonly detail?: unknown }
	| { readonly phase: 'updates'; readonly detail: { readonly agent: string; readonly followed: boolean } }
	| { readonly phase: 'updates-reloaded'; readonly detail: { readonly agent: string; readonly restored: boolean } };

// Kept on the screen by the fake CLI after Enter, even if the terminal is resized on reopening.
const WINDOW_TEXT = 'Window lifetime screen';

const HOME = process.env.FACADE_HOME!;
const OUT = process.env.FACADE_IT_WINDOW_LIFETIME!;
let closing: Closing | undefined;

export async function state(): Promise<PanelState> {
	return await vscode.commands.executeCommand<PanelState>('facade.state');
}

export async function pickCard(command: string, resumeId?: string): Promise<Card> {
	const before = new Set((await state()).cards.map(card => card.runId));
	const picker = vscode.commands.executeCommand(command);
	void picker.then(undefined, () => undefined);
	const card = await until(`a card from ${command}`, async () => {
		const added = (await state()).cards.find(card => resumeId === undefined ? !before.has(card.runId) : agentNumber(card) === resumeId);
		if (added) { return added; }
		await vscode.commands.executeCommand('workbench.action.acceptSelectedQuickOpenItem');
		return undefined;
	});
	await picker;
	return card;
}

export const newCard = () => pickCard('facade.newAgent');
export const resumeCard = (id?: string) => pickCard('facade.resumeAgent', id);

/** The fake CLI's records name an agent `#aN` (fakeCli.ts). */
export function aliasOf(card: Card): string {
	return `#${agentNumber(card)}`;
}

export function agentTab(card: Pick<Card, 'name'>): vscode.Tab | undefined {
	return vscode.window.tabGroups.all.flatMap(group => group.tabs).find(tab => {
		const label = tab.label.replace(/^[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏] /u, '');
		return tab.input instanceof vscode.TabInputTerminal && (label === card.name || label.startsWith(`${card.name} `));
	});
}

export const hasAgentTab = (card: Pick<Card, 'name'>) => agentTab(card) !== undefined;

export function facade(...args: string[]): string {
	const program = path.join(vscode.extensions.getExtension('facade.facadecode')!.extensionPath, 'bin', process.platform === 'win32' ? 'facade.exe' : 'facade');
	const { FACADE_AGENT: _agent, ...env } = process.env;
	return execFileSync(program, args, { env, encoding: 'utf8', timeout: 20_000 });
}

export async function listed(): Promise<AgentListEntry[]> {
	return (await frameworkCall(HOME, 'agent.list', {})).agents;
}

export async function inspect(id: string): Promise<InspectResult> {
	return await frameworkCall(HOME, 'agent.inspect', { target: id });
}

export async function recordOf(id: string): Promise<AgentInfo> {
	return (await inspect(id)).agent;
}

/** Daemon and keeper PIDs from a passive hello while the daemon is available. */
async function servicePids(): Promise<{ readonly daemon: number; readonly keeper: number } | undefined> {
	let hello;
	try {
		hello = await helloInFramework(HOME);
	} catch (error) {
		const code = (error as NodeJS.ErrnoException).code;
		if (error instanceof FrameworkConnectionClosed || code === 'ENOENT' || code === 'ECONNREFUSED' || code === 'ECONNRESET') {
			return undefined;
		}
		throw error;
	}
	assert.ok('result' in hello, JSON.stringify(hello));
	const { pid, keeper } = hello.result as DaemonHelloResult;
	if (keeper === undefined) { return undefined; }
	assert.ok(Number.isSafeInteger(pid) && Number.isSafeInteger(keeper.pid), JSON.stringify(hello.result));
	return { daemon: pid, keeper: keeper.pid };
}

/** The fake CLI reports the session to framework. Give its transcript a title and an activity time for the Resume picker. */
export function keepConversation(cwd: string, session: string, title: string): void {
	const store = path.join(process.env.CLAUDE_CONFIG_DIR!, 'projects', cwd.replace(/[^A-Za-z0-9]/g, '-'));
	fs.mkdirSync(store, { recursive: true });
	fs.writeFileSync(path.join(store, `${session}.jsonl`), [
		{ type: 'user', sessionId: session, cwd, parentUuid: null, message: { role: 'user', content: title } },
		{ type: 'assistant', sessionId: session, timestamp: new Date().toISOString(), message: { role: 'assistant', content: [] } },
		{ type: 'ai-title', sessionId: session, aiTitle: title }
	].map(value => JSON.stringify(value)).join('\n') + '\n');
}

function write(step: Step): void {
	fs.appendFileSync(OUT, `${JSON.stringify(step)}\n`);
}

function closeWindow(step: Closing): void {
	closing = step;
	void vscode.commands.executeCommand('workbench.action.closeWindow').then(undefined, () => undefined);
}

export async function running(id: string): Promise<RunningAgent> {
	return until(`${id} to run with its session`, async () => {
		const agent = await recordOf(id);
		if (!agent.pid || !agent.session || agent.process !== 'running') { return undefined; }
		process.kill(agent.pid, 0);
		return { id, pid: agent.pid, session: agent.session, cwd: agent.cwd };
	});
}

async function pinnedCard(id: string): Promise<Card> {
	return until(`#${id}'s card and pinned terminal tab`, async () => {
		const card = (await state()).cards.find(each => agentNumber(each) === id);
		return card?.pinned && agentTab(card) ? card : undefined;
	});
}

export async function pin(card: Card): Promise<void> {
	await until('Pin to be offered', async () => (await state()).cards.find(each => each.runId === card.runId)?.pinnable || undefined);
	await vscode.commands.executeCommand('facade.pinAgent', { run_id: card.runId });
	await pinnedCard(agentNumber(card));
}

function verifyScreen(id: string): void {
	assert.ok(facade('screen', id, '--lines', '120').includes(WINDOW_TEXT), `#${id}'s original screen text`);
}

async function checkLive(before: RunningAgent): Promise<void> {
	await pinnedCard(before.id);
	const restored = await running(before.id);
	assert.deepStrictEqual({ ...restored, cwd: normalizeDriveLetter(restored.cwd) },
		{ ...before, cwd: normalizeDriveLetter(before.cwd) }, 'the original number, PID, session and working folder');
	verifyScreen(before.id);
	assert.deepStrictEqual((await listed()).map(each => each.reference.agent_id), [before.id]);
}

/** The person's Stop Agent: the agent ends, its card and tab leave once the end is confirmed, and its Pin goes (AGENT-13). */
export async function stop(card: Card): Promise<void> {
	await vscode.commands.executeCommand('facade.stopAgent', { run_id: card.runId });
	await ended(card);
}

/** A stop from the command line: the agent ends and its card leaves, its Pin kept (AGENT-14). */
export async function stopFromShell(card: Card): Promise<void> {
	facade('stop', agentNumber(card));
	await ended(card);
}

async function ended(card: Card): Promise<void> {
	const id = agentNumber(card);
	await until(`${id} to stop and its card to leave`, async () => {
		const agent = await recordOf(id);
		return agent.process === 'ended' && !(await state()).cards.some(each => each.runId === card.runId) && !hasAgentTab(card) || undefined;
	});
}

function workspaceFile(): string {
	const dir = path.join(HOME, 'extension', 'workspaces');
	const stores = fs.readdirSync(dir).map(key => path.join(dir, key, 'orchestrator-workspace.json')).filter(file => fs.existsSync(file));
	assert.strictEqual(stores.length, 1, 'one isolated workspace state');
	return stores[0];
}

/** The workspace's saved Pins, as Roster and Pins writes them. */
export function pins(): readonly FrameworkPin[] {
	return (JSON.parse(fs.readFileSync(workspaceFile(), 'utf8')) as { readonly pins: FrameworkPin[] }).pins;
}

/** The saved Pins of every workspace of this Facade home, each workspace's in its order: windows of other workspaces may share it. */
export function everyWorkspacePins(): readonly FrameworkPin[] {
	const dir = path.join(HOME, 'extension', 'workspaces');
	return fs.readdirSync(dir).map(key => path.join(dir, key, 'orchestrator-workspace.json')).filter(file => fs.existsSync(file))
		.flatMap(file => (JSON.parse(fs.readFileSync(file, 'utf8')) as { readonly pins: FrameworkPin[] }).pins);
}

async function restored(before: RunningAgent): Promise<RunningAgent> {
	await pinnedCard(before.id);
	const after = await running(before.id);
	assert.strictEqual(after.session, before.session);
	assert.strictEqual(normalizeDriveLetter(after.cwd), normalizeDriveLetter(before.cwd));
	assert.notStrictEqual(after.pid, before.pid, 'the stopped agent resumes in a new process');
	return after;
}

/** An agent Facade Framework starts for a terminal in `folder`, not for this window: its full reference. */
export async function startForTerminal(folder: string, name: string): Promise<string> {
	const user = path.join(path.dirname(process.env.FACADE_IT_RECORD!), 'terminal-agent-home');
	fs.mkdirSync(user, { recursive: true });
	// The Windows Node fixture needs SystemRoot to initialize its random number generator
	const systemRoot = process.platform === 'win32' ? process.env.SystemRoot : undefined;
	const { agent } = await frameworkCall(HOME, 'agent.start', {
		cli: 'claude', name, folder, size: { cols: 80, rows: 24 },
		env: {
			...(systemRoot ? { SystemRoot: systemRoot } : {}),
			PATH: process.env.PATH ?? '', HOME: user, USERPROFILE: user, FACADE_HOME: HOME,
			CLAUDE_CONFIG_DIR: process.env.CLAUDE_CONFIG_DIR!, FACADE_IT_RECORD: process.env.FACADE_IT_RECORD!
		}
	});
	return agent.address;
}

const cardOf = async (reference: string) => (await state()).cards.find(card => card.reference === reference);

/** Ends an agent started for a terminal, and waits for its card to leave. */
async function stopForTerminal(reference: string): Promise<void> {
	await frameworkCall(HOME, 'agent.stop', { selection: { kind: 'targets', targets: [reference] } });
	await until(`${reference}'s card to leave`, async () => !await cardOf(reference) || undefined);
}

/** The person's and the command line's stops before the window closes, and the Pins they leave (AGENT-13, AGENT-21). */
async function closeAfterStops(began: RunningAgent): Promise<void> {
	const unpinned = await newCard();
	const unpinnedAgent = await running(aliasOf(unpinned).slice(1));
	const removed = await newCard();
	const removedAgent = await running(aliasOf(removed).slice(1));
	await pin(removed);
	await stop(unpinned);
	await stopFromShell(await pinnedCard(began.id));
	assert.deepStrictEqual(pins().map(pin => pin.agent).sort(), [began.id, removedAgent.id].sort());
	closeWindow({ after: 'pins', before: began, unpinned: unpinnedAgent, removed: removedAgent.id });
}

export async function activate(): Promise<void> {
	try {
		assert.ok(HOME.startsWith(`${path.dirname(OUT)}${path.sep}`), 'this editor uses the journey’s own Facade home');
		const remote = vscode.env.remoteName;
		assert.strictEqual(remote, process.env.FACADE_IT_WINDOW_LIFETIME_SSH ? 'ssh-remote' : undefined);
		await vscode.extensions.getExtension('facade.facadecode')!.activate();
		await until('the panel snapshot', async () => (await state())?.loading === false || undefined, 90_000);
		const steps: Step[] = fs.existsSync(OUT) ? fs.readFileSync(OUT, 'utf8').trim().split('\n').map(line => JSON.parse(line) as Step) : [];
		const began = steps.find(step => step.phase === 'started');
		if (!began) {
			// WIN-21: this journey exercises the window-independent session using the explicit keep-running option.
			await vscode.workspace.getConfiguration('facade').update('stopAgentsOnWindowClose', 'none', vscode.ConfigurationTarget.Workspace);
			const card = await newCard();
			const agent = await running(aliasOf(card).slice(1));
			await pin(card);
			facade('type', agent.id, WINDOW_TEXT, '--enter');
			await until('the fake CLI to show the screen text', () => facade('screen', agent.id, '--lines', '120').includes(WINDOW_TEXT) || undefined);
			write({ phase: 'started', agent });
			void vscode.commands.executeCommand('workbench.action.reloadWindow').then(undefined, () => undefined);
			return;
		}
		const previous = steps.findLast(step => step.phase === 'closed');
		const updates = steps.findLast(step => step.phase === 'updates');
		if (previous?.after === 'reload' && updates?.phase === 'updates' && !steps.some(step => step.phase === 'updates-reloaded')) {
			// WIN-20: the reload after the agents watch lost its updates - whether it brings them back decides Reload Window
			const { agent } = updates.detail;
			const restored = await until(`${agent}'s card after the reload`, async () => !!await cardOf(agent) || undefined, 30_000).then(() => true, () => false);
			write({ phase: 'updates-reloaded', detail: { agent, restored } });
			await stopForTerminal(agent);
			await closeAfterStops(began.agent);
			return;
		}
		if (!previous) {
			await checkLive(began.agent);
			write({ phase: 'reloaded', detail: began.agent });
			closeWindow({ after: 'reload', before: began.agent, screenText: WINDOW_TEXT });
			return;
		}
		if (previous.after === 'reload') {
			await checkLive(began.agent);
			write({ phase: 'reopened', detail: began.agent });
			const before = await servicePids();
			assert.ok(before && Number.isSafeInteger(before.daemon) && before.daemon > 1, 'Facade Extension runs with this window');
			process.kill(before.daemon, 'SIGKILL');
			// Until the keeper starts the replacement, no Facade Extension responds
			const replacement = await until('the replacement daemon', async () => {
				const next = await servicePids();
				return next && next.daemon !== before.daemon ? next : undefined;
			});
			assert.strictEqual(replacement.keeper, before.keeper, 'the same keeper starts the replacement daemon');
			await until('the editor terminal to reattach to the replacement daemon', async () =>
				(await inspect(began.agent.id)).viewers.length === 1 || undefined);
			await checkLive(began.agent);
			write({ phase: 'replaced', detail: { daemon: before.daemon, replacement: replacement.daemon, keeper: before.keeper, agent: began.agent } });
			if (remote) { write({ phase: 'done' }); return; }

			// WIN-12, WIN-20: an agent started after the daemon was replaced - whether the window's agents watch
			// still brings its card, or only a reload does (then the next activation looks)
			const watched = await startForTerminal(began.agent.cwd, 'Started after the replacement');
			const followed = await until(`${watched}'s card`, async () => !!await cardOf(watched) || undefined, 20_000).then(() => true, () => false);
			write({ phase: 'updates', detail: { agent: watched, followed } });
			if (!followed) {
				void vscode.commands.executeCommand('workbench.action.reloadWindow').then(undefined, () => undefined);
				return;
			}
			await stopForTerminal(watched);
			await closeAfterStops(began.agent);
			return;
		}
		const again = await restored(previous.before);
		await until('the removed agent’s Pin to clear', () => pins().every(pin => pin.agent !== previous.removed) || undefined);
		const ended = await recordOf(previous.unpinned.id);
		assert.deepStrictEqual([ended.process, ended.session], ['ended', previous.unpinned.session]);
		assert.deepStrictEqual((await listed()).map(each => each.reference.agent_id), [again.id], 'only the pinned agent resumed');
		assert.deepStrictEqual((await state()).cards.map(agentNumber), [again.id], 'an ended agent has no card');
		assert.strictEqual(vscode.window.tabGroups.all.flatMap(group => group.tabs).filter(tab => tab.input instanceof vscode.TabInputTerminal).length, 1);
		write({ phase: 'done', detail: { ...again, stopped: previous.unpinned.id, removed: previous.removed } });
	} catch (error) {
		write({ phase: 'error', detail: error instanceof Error ? error.stack : String(error) });
	}
}

export function deactivate(): void {
	if (closing) { write({ phase: 'closed', ...closing }); }
}
