/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// Each test window runs this workspace extension beside Facade Extension. Files in the isolated test
// directory let the runner interleave actions in two editor windows of the same Facade home.

import * as assert from 'assert';
import { execFileSync } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';
import type { HelloResult, StartArgs } from '../../base/frameworkProtocol';
import type { FrameworkPin } from '../../core/ports';
import { agentNumber, frameworkCall, helloInFramework, normalizeDriveLetter, until } from './editors';
import { agentTab, facade, hasAgentTab, inspect, keepConversation, newCard, pin, resumeCard, running, startForTerminal, state } from './frameworkWindowDriver';
import type { WindowTerminalIdentity } from '../../base/windowIdentity';

type Action =
	| { readonly kind: 'snapshot' | 'filter' | 'window-component' | 'terminal-owner' | 'show-notifications' | 'show-failure-panel' | 'request-refused-agent' }
	| { readonly kind: 'pin-owned'; readonly run: string }
	| { readonly kind: 'panel-generation' }
	| { readonly kind: 'open-shell-agent'; readonly name: string; readonly address: string; readonly text: string }
	| { readonly kind: 'shell-attach-view'; readonly grid?: vscode.TerminalDimensions; readonly text?: string; readonly resize?: boolean }
	| { readonly kind: 'settings-path'; readonly file: string }
	| { readonly kind: 'shell-pin'; readonly name: string; readonly set?: boolean; readonly verifyOpen?: string }
	| { readonly kind: 'close-shell-view'; readonly name: string }
	| { readonly kind: 'close-policy'; readonly value?: 'workspace' | 'auto' | 'none' }
	| { readonly kind: 'start-for-terminal'; readonly folder: string; readonly name: string }
	| { readonly kind: 'start'; readonly screen?: string; readonly secondGroup?: boolean }
	| { readonly kind: 'adopt' | 'resume' | 'pin' | 'unpin' | 'stop' | 'shell-stop' | 'inspect' | 'saved-pin'; readonly agent: string }
	| { readonly kind: 'remote-card'; readonly agent: string }
	| { readonly kind: 'running'; readonly agent: string; readonly screen?: string }
	| { readonly kind: 'send'; readonly to: string; readonly text: string }
	| { readonly kind: 'wait-for-exit'; readonly pid: number }
	| { readonly kind: 'worktree'; readonly branch: string }
	| { readonly kind: 'delete-worktree'; readonly folder: string };

export type WindowAction = Action | { readonly kind: 'close'; readonly quit?: boolean };

export interface WindowReady {
	readonly folder: string;
	readonly remote: string | null;
	readonly home: string;
	readonly machineId: string | null;
	readonly platform: NodeJS.Platform;
	readonly hostPid: number;
}

export interface SavedPin {
	readonly file: string;
	readonly pin: FrameworkPin;
}

/** The panel's cards - running agents its filter shows - with the running agents it hides, and the window's agent tabs. */
export interface WindowView {
	readonly cards: readonly { readonly id: string; readonly name: string; readonly pinned: boolean; readonly column: number | null }[];
	readonly hidden: number;
	readonly terminals: number;
	/** The panel's filter key: `workspace`, `all` or its locations' (PICK-11). */
	readonly filter: string;
}

export interface AttachView {
	readonly capacity: vscode.TerminalDimensions;
	readonly grid: vscode.TerminalDimensions;
}

export type WindowAnswer = { readonly result: unknown } | { readonly error: string };

const control = process.env.FACADE_IT_WINDOW_CONTROL!;
let closing: string | undefined;
let attached: {
	readonly terminal: vscode.Terminal;
	readonly pty: vscode.Pseudoterminal & { readonly dimensions?: vscode.TerminalDimensions };
	readonly watching: vscode.Disposable;
	override?: vscode.TerminalDimensions;
	text: string;
} | undefined;

function recordStartup(phase: string, detail: object = {}): void {
	try {
		if (fs.existsSync(`${control}.startup-enabled`)) {
			fs.appendFileSync(`${control}.startup.jsonl`,
				JSON.stringify({ at: Date.now(), phase, hostPid: process.pid, ...detail }) + '\n');
		}
	} catch { /* Diagnostics never interrupt activation or ready publication. */ }
}

function answer(file: string, value: WindowAnswer): void {
	const temporary = `${file}.new`;
	fs.writeFileSync(temporary, JSON.stringify(value));
	fs.renameSync(temporary, file);
}

async function view(): Promise<WindowView> {
	const panel = await state();
	return {
		cards: panel.cards.map(card => ({
			id: agentNumber(card), name: card.name, pinned: card.pinned === true, column: agentTab(card)?.group.viewColumn ?? null
		})),
		hidden: panel.hidden,
		filter: panel.filter,
		terminals: vscode.window.tabGroups.all.flatMap(group => group.tabs).filter(tab => tab.input instanceof vscode.TabInputTerminal).length
	};
}

/** Opens a running agent's terminal, as Go to Agent and a card do; opening adds it to no workspace (PICK-45, PICK-11). */
async function openCard(reference: string): Promise<{ readonly runId: string; readonly name: string }> {
	const { agent } = await inspect(reference);
	assert.strictEqual(agent.process, 'running', `${agent.address} is running`);
	const opened = { runId: runOf(agent.reference), name: agent.name };
	await vscode.commands.executeCommand('facade.openAgent', { run_id: opened.runId });
	await until(`${agent.address}'s terminal tab`, () => hasAgentTab(opened) || undefined);
	return opened;
}

/**
 * Filter Agents set to All: a filter of this window's own, saved with its workspace state (PICK-12). All is one of
 * the picker's first two rows; each try checks the next of them and keeps the one whose check sets the panel's filter to all.
 */
async function filterAllAgents(): Promise<void> {
	let row = 0;
	await until('the All filter', async () => {
		if ((await state()).filter === 'all') { return true; }
		row = row % 2 + 1;
		void vscode.commands.executeCommand('facade.filter');
		// The rows come once the locations are read: a key before that would act on an empty picker
		await new Promise(resolve => setTimeout(resolve, 2_500));
		// A multi-select picker opens with no row focused, so the first Select Next focuses its first row
		for (let at = 0; at < row; at++) {
			await vscode.commands.executeCommand('workbench.action.quickOpenSelectNext');
		}
		await vscode.commands.executeCommand('workbench.action.quickPickManyToggle');
		await vscode.commands.executeCommand('workbench.action.acceptSelectedQuickOpenItem');
		return (await state()).filter === 'all' || undefined;
	}, 60_000);
}

/** A card's agent identity: its machine and agent number. */
function runOf(reference: { readonly machine_id: string; readonly agent_id: string }): string {
	return `${reference.machine_id}/${reference.agent_id}`;
}

async function openSecondGroup(): Promise<void> {
	const folder = vscode.workspace.workspaceFolders![0].uri.fsPath;
	for (const column of [vscode.ViewColumn.One, vscode.ViewColumn.Two]) {
		const file = path.join(folder, `view-${column}.md`);
		fs.writeFileSync(file, `Editor group ${column}\n`);
		await vscode.window.showTextDocument(vscode.Uri.file(file), { viewColumn: column, preview: false });
	}
}

function savedPin(id: string): SavedPin {
	const workspaces = path.join(process.env.FACADE_HOME!, 'extension', 'workspaces');
	const found = fs.readdirSync(workspaces).flatMap(key => {
		const file = path.join(workspaces, key, 'orchestrator-workspace.json');
		if (!fs.existsSync(file)) { return []; }
		const state = JSON.parse(fs.readFileSync(file, 'utf8')) as { readonly pins: FrameworkPin[] };
		return state.pins.filter(pin => pin.agent === id).map(pin => ({ file, pin }));
	});
	assert.strictEqual(found.length, 1, `one workspace saved a Pin for #${id}: ${JSON.stringify(found)}`);
	return found[0];
}

interface GenerationAction {
	readonly page: string;
	readonly action: string;
	readonly what: 'unpin';
	readonly target: string;
}

async function panelGeneration(actions: readonly GenerationAction[] = []): Promise<{ page: string; outcomes: readonly { action: string; page: string; ok: boolean }[] }> {
	const found = await vscode.commands.executeCommand<{ page: string; outcomes: readonly { action: string; page: string; ok: boolean }[] }>(
		'facade.probe', { op: 'generation-fixture', selector: JSON.stringify(actions) });
	assert.match(found.page, /^[0-9a-f]{32}$/u);
	return found;
}

async function perform(action: Action): Promise<unknown> {
	switch (action.kind) {
		case 'snapshot':
			return view();
		case 'show-notifications':
			await vscode.commands.executeCommand('notifications.showList');
			return true;
		case 'show-failure-panel':
			await vscode.commands.executeCommand('facade.agents.focus');
			return true;
		case 'request-refused-agent':
			await vscode.commands.executeCommand('notifications.clearAll');
			// New Agent shows the startup failure again (WIN-18) and resolves only once the person answers it: it is not
			// waited for, and the runner reads the notification
			void vscode.commands.executeCommand('facade.newAgent').then(undefined, () => undefined);
			await new Promise(resolve => setTimeout(resolve, 1_000));
			assert.strictEqual(vscode.window.terminals.length, 0, 'a refused New Agent opens no terminal');
			return true;
		case 'pin-owned': {
			const card = (await state()).cards.find(each => each.runId === action.run);
			assert.ok(card);
			await pin(card);
			return true;
		}
		case 'panel-generation':
			return (await panelGeneration()).page;
		case 'window-component':
			return vscode.extensions.getExtension('facade.facadecode-window') !== undefined;
		case 'terminal-owner': {
			assert.ok(vscode.extensions.getExtension('facade.facadecode-window')?.isActive);
			const session = vscode.env.sessionId;
			const command = 'facade.window.terminalOwner';
			const owner = await vscode.commands.executeCommand<WindowTerminalIdentity>(command, session);
			assert.strictEqual(owner?.version, 1);
			assert.strictEqual(owner.session, session);
			assert.match(owner.token, /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/u);
			assert.deepStrictEqual(await vscode.commands.executeCommand(command, session), owner,
				'the local terminal handover identity is stable');
			assert.strictEqual(await vscode.commands.executeCommand(command, `${session}-stale`), undefined);
			return true;
		}
		case 'settings-path': {
			const editor = vscode.workspace.getConfiguration('workbench.settings');
			const previous = editor.inspect<string>('editor')?.globalValue;
			try {
				await editor.update('editor', 'json', vscode.ConfigurationTarget.Global);
				await vscode.commands.executeCommand('facade.openSettings');
				await until('Open Settings to display the local Settings UI', () =>
					vscode.window.tabGroups.activeTabGroup.activeTab?.label === 'Settings' || undefined);
				await vscode.commands.executeCommand('workbench.action.closeActiveEditor');
				await vscode.commands.executeCommand('facade.openSettingsFile');
				await until('Edit in facade.json to open the Facade Framework settings file', () => {
					const file = vscode.window.activeTextEditor?.document.uri.fsPath;
					return file && normalizeDriveLetter(file) === normalizeDriveLetter(action.file) || undefined;
				});
				await vscode.commands.executeCommand('workbench.action.closeActiveEditor');
			} finally {
				await editor.update('editor', previous, vscode.ConfigurationTarget.Global);
			}
			return true;
		}
		case 'open-shell-agent': {
			const card = await openCard(action.address);
			assert.strictEqual(card.name, action.name);
			const terminal = await until('the card to open its terminal', () => {
				const tab = agentTab(card);
				if (!tab?.isActive || !tab.group.isActive) { return undefined; }
				return vscode.window.terminals.find(each =>
					'pty' in each.creationOptions && each.creationOptions.name === card.name);
			});
			const pty = (terminal.creationOptions as vscode.ExtensionTerminalOptions).pty as NonNullable<typeof attached>['pty'];
			attached?.watching.dispose();
			const output = pty.onDidWrite(text => { if (attached?.terminal === terminal) { attached.text += text; } });
			const grid = pty.onDidOverrideDimensions?.(dimensions => {
				if (attached?.terminal === terminal) { attached.override = dimensions; }
			});
			attached = {
				terminal, pty, text: '', watching: vscode.Disposable.from(output, ...(grid ? [grid] : []))
			};
			terminal.sendText(action.text, true);
			await until('the editor input on the agent screen', () =>
				facade('screen', action.address, '--lines', '120').includes(action.text) || undefined);
			return action.address;
		}
		case 'shell-attach-view': {
			const view = attached;
			assert.ok(view, 'Go to Agent opened a terminal');
			const previous = view.pty.dimensions;
			if (action.resize) {
				await vscode.commands.executeCommand('workbench.action.toggleAuxiliaryBar');
			}
			return await until('the terminal capacity and shared grid', () => {
				const capacity = view.pty.dimensions;
				const grid = view.override ?? capacity;
				if (!capacity || !grid) { return undefined; }
				if (action.resize && capacity.columns === previous?.columns && capacity.rows === previous?.rows) { return undefined; }
				if (action.grid && (grid.columns !== action.grid.columns || grid.rows !== action.grid.rows)) { return undefined; }
				if (action.text && !view.text.includes(action.text)) { return undefined; }
				return { capacity, grid } satisfies AttachView;
			});
		}
		case 'shell-pin': {
			const find = async () => (await state()).cards.find(card => card.name === action.name);
			const card = await until(`${action.name}'s card`, find);
			if (action.set) {
				const address = action.verifyOpen;
				const before = address ? await until('the earlier window to release its Attach viewer', async () => {
					const { agent, viewers } = await inspect(address);
					return viewers.length === 0 ? agent : undefined;
				}) : undefined;
				if (before) {
					assert.strictEqual(card.runId, `${before.reference.machine_id}/${before.reference.agent_id}`);
					assert.ok(before.pid && before.process === 'running', 'the exact Facade Framework agent is already running');
					assert.strictEqual((await view()).terminals, 0, 'the fresh window has no terminal tab before Open Terminal');
				}
				await vscode.commands.executeCommand('facade.openAgent', { run_id: card.runId });
				if (address && before) {
					await until('Open Terminal to create the native tab for the exact existing run', async () =>
						hasAgentTab(card) && (await view()).terminals === 1 || undefined);
					const after = await until('the exact Facade Framework agent to gain one Attach viewer', async () => {
						const { agent, viewers } = await inspect(address);
						return viewers.length === 1 ? agent : undefined;
					});
					assert.deepStrictEqual([after.reference, after.pid, after.process], [before.reference, before.pid, 'running']);
				}
				await vscode.commands.executeCommand('facade.pinAgent', { run_id: card.runId });
			}
			await until(`${action.name}'s card Pin and native tab mark`, async () => {
				const current = await find();
				return current?.pinned && agentTab(current)?.isPinned || undefined;
			}).catch(async error => {
				const snapshot = await state();
				const tabs = vscode.window.tabGroups.all.flatMap(group => group.tabs.map(tab => ({
					label: tab.label, terminal: tab.input instanceof vscode.TabInputTerminal, column: group.viewColumn, pinned: tab.isPinned
				})));
				const terminals = vscode.window.terminals.map(terminal => ({ name: terminal.name, exit: terminal.exitStatus }));
				throw new Error(`${(error as Error).message}\n${JSON.stringify({ cards: snapshot.cards, tabs, terminals })}`);
			});
			return true;
		}
		case 'close-shell-view': {
			const card = await until(`${action.name}'s card`, async () =>
				(await state()).cards.find(each => each.name === action.name));
			const tab = agentTab(card);
			assert.ok(tab);
			assert.strictEqual(await vscode.window.tabGroups.close(tab, true), true);
			return true;
		}
		case 'close-policy': {
			const setting = vscode.workspace.getConfiguration('facade');
			await setting.update('stopAgentsOnWindowClose', action.value, vscode.ConfigurationTarget.Workspace);
			return vscode.workspace.getConfiguration('facade').get('stopAgentsOnWindowClose');
		}
		case 'start-for-terminal': {
			const address = await startForTerminal(action.folder, action.name);
			await until('the agent to appear in the watch', async () => (await state()).cards.some(card => card.reference === address) || (await state()).hidden > 0 || undefined);
			return address;
		}
		case 'start': {
			if (action.secondGroup) { await openSecondGroup(); }
			const card = await newCard();
			const agent = await running(agentNumber(card));
			const screen = action.screen;
			keepConversation(agent.cwd, agent.session, screen ?? 'A session opened in this window');
			if (screen !== undefined) {
				facade('type', agent.id, screen, '--enter');
				let read = '';
				await until(`#${agent.id}'s screen text`, () => {
					read = facade('screen', agent.id, '--lines', '120');
					return read.includes(screen) || undefined;
				}).catch(error => { throw new Error(`${(error as Error).message}\n${read}`); });
			}
			return agent;
		}
		case 'filter':
			await filterAllAgents();
			return true;
		case 'inspect':
			return inspect(action.agent);
		case 'saved-pin':
			return savedPin(action.agent);
		case 'adopt':
		case 'resume': {
			const card = await (action.kind === 'resume' ? resumeCard(action.agent) : openCard(action.agent));
			assert.strictEqual(card.runId.split('/').at(-1), action.agent, 'the requested agent opens by its original number');
			await until(`#${action.agent}'s terminal tab`, () => hasAgentTab(card) || undefined);
			return running(action.agent);
		}
		case 'remote-card': {
			// Another machine's agent that this workspace did not start has its card under All, not Auto (PICK-11)
			await filterAllAgents();
			const { agent } = await inspect(action.agent);
			const card = await until(`${agent.address}'s card and details`, async () => (await state()).cards.find(card =>
				card.runId === `${agent.reference.machine_id}/${agent.reference.agent_id}`));
			assert.strictEqual(card.reference, agent.address);
			assert.ok(!card.pinned, JSON.stringify(card));
			await until(`${card.reference}'s terminal tab`, () => hasAgentTab(card) || undefined);
			return agent.address;
		}
		case 'pin':
		case 'unpin':
		case 'stop':
		case 'shell-stop': {
			// By the agent's identity: an agent this window's filter hides has no card until a Pin adds it to Auto (PICK-11 ③)
			const { agent } = await inspect(action.agent);
			const run = runOf(agent.reference);
			const listed = async () => (await state()).cards.find(each => each.runId === run);
			if (action.kind === 'pin') {
				await until(`#${action.agent}'s session`, async () => (await inspect(action.agent)).agent.session || undefined);
				await vscode.commands.executeCommand('facade.pinAgent', { run_id: run });
				await until(`#${action.agent}'s pinned card`, async () => (await listed())?.pinned || undefined);
			} else if (action.kind === 'unpin') {
				await vscode.commands.executeCommand('facade.unpinAgent', { run_id: run });
				await until('the same card without its Pin', async () => { const card = await listed(); return card && !card.pinned ? card : undefined; });
			} else {
				// The person's Stop Agent removes the Pin; a stop from the command line keeps it (AGENT-13, AGENT-21)
				if (action.kind === 'stop') { await vscode.commands.executeCommand('facade.stopAgent', { run_id: run }); }
				else { facade('stop', action.agent); }
				await until(`#${action.agent} to end and its card to leave`, async () =>
					(await inspect(action.agent)).agent.process === 'ended' && !await listed() && !hasAgentTab(agent) || undefined);
			}
			return true;
		}
		case 'running': {
			const agent = await running(action.agent);
			if (action.screen !== undefined) {
				assert.ok(facade('screen', agent.id, '--lines', '120').includes(action.screen), `#${agent.id} keeps its screen text`);
			}
			return agent;
		}
		case 'send': {
			const { agent } = await inspect(action.to);
			const sent = facade('send', '-w', action.to, action.text).trimEnd();
			const message = /^Delivered (m\d+@[^\s]+) to /u.exec(sent)?.[1];
			assert.ok(message, sent);
			assert.strictEqual(sent, `Delivered ${message} to ${agent.name} (${agent.address}).`);
			await until('the message to appear on the recipient terminal', () =>
				facade('screen', action.to, '--lines', '120').includes(action.text) || undefined);
			const received = fs.readFileSync(`${process.env.FACADE_IT_RECORD}.received.#${agent.reference.agent_id}`, 'utf8')
				.trimEnd().split(/\r?\n/u).map(line => JSON.parse(line) as string);
			const expected = `📨 Message ${message.split('@')[0]} from command line\n${action.text} `;
			assert.strictEqual(received.filter(text => text === expected).length, 1, `exactly one terminal delivery of ${message}`);
			return true;
		}
		case 'wait-for-exit':
			await until(`PID ${action.pid} to exit`, () => {
				try {
					process.kill(action.pid, 0);
					return undefined;
				} catch (error) {
					assert.strictEqual((error as NodeJS.ErrnoException).code, 'ESRCH');
					return true;
				}
			});
			return true;
		case 'worktree': {
			const cwd = vscode.workspace.workspaceFolders![0].uri.fsPath;
			const home = process.env.FACADE_HOME!;
			const user = path.join(path.dirname(control), 'worktree-agent-home');
			// The Windows Node fixture needs SystemRoot to initialize its random number generator.
			const systemRoot = process.platform === 'win32' ? process.env.SystemRoot : undefined;
			fs.mkdirSync(user, { recursive: true });
			const args: StartArgs = {
				cli: 'claude', name: 'Worktree agent', folder: cwd, worktree: action.branch,
				env: {
					...(systemRoot ? { SystemRoot: systemRoot } : {}),
					PATH: process.env.PATH ?? '', HOME: user, USERPROFILE: user, FACADE_HOME: home,
					CLAUDE_CONFIG_DIR: process.env.CLAUDE_CONFIG_DIR!, FACADE_IT_RECORD: process.env.FACADE_IT_RECORD!
				},
				size: { cols: 80, rows: 24 }
			};
			const { agent: started } = await frameworkCall(home, 'agent.start', args);
			assert.ok(started.pid && fs.existsSync(started.cwd), JSON.stringify(started));
			return started;
		}
		case 'delete-worktree': {
			const cwd = vscode.workspace.workspaceFolders![0].uri.fsPath;
			execFileSync('git', ['-C', cwd, 'worktree', 'remove', action.folder], { timeout: 20_000 });
			assert.ok(!fs.existsSync(action.folder), 'Git removed the fixture worktree');
			return true;
		}
	}
}

async function actions(): Promise<void> {
	for (let number = 1; ; number++) {
		const request = `${control}.${number}.request`;
		const response = `${control}.${number}.answer`;
		try {
			const action = await until(`the runner's window action ${number}`, () =>
				fs.existsSync(request) ? JSON.parse(fs.readFileSync(request, 'utf8')) as WindowAction : undefined, 120_000);
			if (action.kind === 'close') {
				closing = response;
				const command = action.quit ? 'workbench.action.quit' : 'workbench.action.closeWindow';
				void vscode.commands.executeCommand(command).then(undefined, error => {
					answer(response, { error: String(error) });
				});
				return;
			}
			answer(response, { result: await perform(action) });
		} catch (error) {
			answer(response, { error: error instanceof Error ? error.stack ?? error.message : String(error) });
			return;
		}
	}
}

export async function activate(): Promise<void> {
	try {
		recordStartup('driver entered', { portableProfile: process.env.VSCODE_PORTABLE });
		const home = process.env.FACADE_HOME;
		assert.ok(home && normalizeDriveLetter(home).startsWith(normalizeDriveLetter(`${path.dirname(control)}${path.sep}`)),
			'the window and driver use the test Facade home');
		const folder = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
		assert.ok(folder, 'the test window has a workspace folder');
		recordStartup('workspace and home checked', { folder, home });
		const extension = vscode.extensions.getExtension('facade.facadecode')!;
		const incompatible = process.env.FACADE_IT_WINDOW_INCOMPATIBLE === '1';
		const failedStart = process.env.FACADE_IT_WINDOW_STARTUP_FAILURE === '1';
		// A refused start: activation names only the step that failed, its reason going to the log; the person's words are the panel's
		// and the notification's, which the runner reads (WIN-15)
		const refused = incompatible || failedStart;
		let machineId: string | null = null;
		if (refused) {
			assert.ok(vscode.extensions.getExtension('facade.facadecode-window'), 'the Window Component is available during the failure');
			await assert.rejects(async () => extension.activate(), /^Error: .*Could not \w/u);
		} else {
			recordStartup('extension activation started');
			await extension.activate();
			recordStartup('extension activated');
			recordStartup('panel snapshot wait started');
			await until('the panel snapshot', async () => (await state())?.loading === false || undefined, 90_000);
			recordStartup('panel snapshot loaded');
			recordStartup('Framework hello started');
			const hello = await helloInFramework(home);
			assert.ok('result' in hello, JSON.stringify(hello));
			const framework = hello.result as HelloResult;
			assert.ok(framework.api_version === 1 && framework.machine_id, JSON.stringify(hello));
			machineId = framework.machine_id;
			recordStartup('Framework hello received', { machineId, apiVersion: framework.api_version, build: framework.build });
		}
		if (process.env.FACADE_IT_WINDOW_NO_COMPONENT === '1') {
			assert.strictEqual(vscode.extensions.getExtension('facade.facadecode-window'), undefined);
		}
		recordStartup('ready publication started');
		answer(`${control}.ready`, { result: {
			folder, remote: vscode.env.remoteName ?? null, home, machineId, platform: process.platform, hostPid: process.pid
		} satisfies WindowReady });
		recordStartup('ready published');
		void actions();
	} catch (error) {
		const message = error instanceof Error ? error.stack ?? error.message : String(error);
		recordStartup('ready error publication started', { error: message });
		answer(`${control}.ready`, { error: message });
		recordStartup('ready error published');
	}
}

export function deactivate(): void {
	recordStartup('driver deactivated');
	if (closing) {
		answer(closing, { result: true });
	}
}
