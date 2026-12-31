/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import * as fs from 'fs';
import * as path from 'path';
import { pathToFileURL } from 'url';
import { DatabaseSync } from 'node:sqlite';
import * as vscode from 'vscode';
import type { PanelState } from '../../webview/protocol';
import { unspun } from '../../base/tabSpinner';
import { agentNumber, observeAcceptanceImplementation } from './acceptanceImplementation';
import { frameworkCall } from './editors';
import { everyWorkspacePins } from './frameworkWindowDriver';
import { fixturePid } from './journeyProcess';
import { RESUME_PICKER_STATE, type ResumePickerState } from './resumePickerFixture';

const RECORD = process.env.FACADE_IT_RECORD!;
/** The run's Facade home: its Facade Framework, and the workspace's saved Pins. */
const HOME = process.env.FACADE_HOME!;
const CLI = process.env.FACADE_IT_CLI ?? 'claude';
/** The home folder the suite's settings give agents' terminals (`terminal.integrated.env.*`). */
const AGENTS_HOME = process.env.FACADE_IT_AGENTS_HOME;

/**
 * The arguments each built-in is started with in a folder with YOLO on, the default (START-11, START-12), after its Facade Framework tools' own,
 * which the tools' journey checks (START-7); Claude Code's and Codex's are checked apart.
 * The suite's program starts with exactly its args (START-24).
 */
const ARGUMENTS: { readonly [cli: string]: readonly string[] } = {
	agy: ['--mode', 'accept-edits', '--dangerously-skip-permissions'],
	muse: ['--disable-approval', '--disable-sandbox'],
	opencode: ['--auto'],
	pi: [],
	'my-cli': ['--from-custom', 'two words']
};
// Session fixture layout read by the Rust Pi integration.
function piSessionFolderName(cwd: string): string {
	return `--${path.resolve(cwd).replace(/^[/\\]/, '').replace(/[/\\:]/g, '-')}--`;
}

/** Whether this run's CLI is the suite's program rather than a built-in. */
const CUSTOM = CLI === 'my-cli';
const WAIT_MS = 20_000;

/** Native store fixtures: actual vendor interoperability is verified separately with isolated native CLIs. */
function resumeFixture(cwd: string): { title: string; args: string[] } {
	const id = '86da4482-2bae-4a45-b193-a5664c19826a', title = `Resume integration fixture for ${CLI}`;
	const write = (file: string, content: string) => { fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, content); };
	const sqlite = (file: string, sql: string, insert: string, values: (string | number)[]) => {
		fs.mkdirSync(path.dirname(file), { recursive: true });
		const db = new DatabaseSync(file); try { db.exec(sql); db.prepare(insert).run(...values); } finally { db.close(); }
	};
	if (CLI === 'claude') {
		const dir = path.join(process.env.CLAUDE_CONFIG_DIR!, 'projects', cwd.replace(/[^A-Za-z0-9]/g, '-'));
		write(path.join(dir, `${id}.jsonl`), [
			{ type: 'user', sessionId: id, cwd, parentUuid: null, message: { role: 'user', content: 'Initial prompt before native naming' } },
			{ type: 'attachment', padding: 'x'.repeat(80_000) },
			{ type: 'assistant', sessionId: id, timestamp: new Date().toISOString(), message: { role: 'assistant', content: [] } },
			{ type: 'ai-title', sessionId: id, aiTitle: title }
		].map(value => JSON.stringify(value)).join('\n') + '\n');
	} else if (CLI === 'codex') {
		write(path.join(AGENTS_HOME!, '.codex', 'sessions', '2026', '10', '31', `rollout-it-${id}.jsonl`), [
			{ type: 'session_meta', payload: { id, cwd } },
			{ type: 'response_item', payload: { role: 'user', content: [{ type: 'input_text', text: title }] } }
		].map(value => JSON.stringify(value)).join('\n'));
	} else if (CLI === 'pi') {
		// In the folder Pi 1.4 keeps the sessions of `cwd` in, named for it, where its history reader looks
		write(path.join(AGENTS_HOME!, '.pi', 'agent', 'sessions', piSessionFolderName(cwd), `${id}.jsonl`), [
			{ type: 'session', version: 3, id, cwd }, { type: 'message', message: { role: 'user', content: title } }
		].map(value => JSON.stringify(value)).join('\n'));
	} else if (CLI === 'agy') {
		const dir = path.join(AGENTS_HOME!, '.gemini', 'antigravity-cli');
		write(path.join(dir, 'conversations', `${id}.db`), 'fixture');
		sqlite(path.join(dir, 'conversation_summaries.db'), 'CREATE TABLE IF NOT EXISTS conversation_summaries (conversation_id TEXT, title TEXT, preview TEXT, last_modified_time TEXT, workspace_uris TEXT, parent_conversation_id TEXT)',
			'INSERT INTO conversation_summaries VALUES (?, ?, ?, ?, ?, ?)', [id, title, title, new Date().toISOString(), JSON.stringify([pathToFileURL(cwd).href]), '']);
	} else if (CLI === 'opencode') {
		const session = 'ses_integration';
		sqlite(path.join(AGENTS_HOME!, '.local', 'share', 'opencode', 'opencode.db'), 'CREATE TABLE IF NOT EXISTS session_v2 (id TEXT, directory TEXT, title TEXT, time_updated INTEGER, parent_id TEXT)',
			'INSERT INTO session_v2 VALUES (?, ?, ?, ?, NULL)', [session, cwd, title, Date.now()]);
		return { title, args: ['--session', session] };
	} else if (CLI === 'muse') {
		const dir = path.join(AGENTS_HOME!, '.local', 'share', 'muse'), log = path.join(dir, `${id}.jsonl`);
		write(log, '{}\n');
		sqlite(path.join(dir, 'session-index.db'), 'CREATE TABLE IF NOT EXISTS sessions (session_id TEXT PRIMARY KEY, workspace_root TEXT, status TEXT, prompt_count INTEGER, session_log_path TEXT, first_user_prompt TEXT, updated_at_us INTEGER)',
			"INSERT OR REPLACE INTO sessions VALUES (?, ?, 'valid', 1, ?, ?, ?)", [id, cwd, log, title, Date.now() * 1000]);
	}
	return { title, args: [({ codex: 'resume', muse: 'resume', agy: '--conversation', pi: '--session' } as Record<string, string>)[CLI] ?? '--resume', id] };
}

/** Whether two paths name one folder as this system names them: Windows ignores case, and VS Code writes its drive in lower case. */
function sameFolder(a: string, b: string): boolean {
	return process.platform === 'win32' ? path.resolve(a).toLowerCase() === path.resolve(b).toLowerCase() : path.resolve(a) === path.resolve(b);
}

async function state(): Promise<PanelState> {
	return await vscode.commands.executeCommand<PanelState>('facade.state');
}

/** The fake CLI's records name an agent `#aN` (fakeCli.ts), from the number of its card's full reference. */
function fixtureAlias(card: PanelState['cards'][number]): string {
	return `#${agentNumber(card)}`;
}

async function until<T>(what: string, probe: () => Promise<T | undefined>, ms = WAIT_MS): Promise<T> {
	const end = Date.now() + ms;
	for (;;) {
		const value = await probe();
		if (value !== undefined) {
			return value;
		}
		if (Date.now() > end) {
			throw new Error(`Timed out waiting for ${what}`);
		}
		await new Promise(resolve => setTimeout(resolve, 200));
	}
}

/** New Agent with the preselected CLI, accepted as soon as its picker shows: the card it creates. */
async function newCard(): Promise<PanelState['cards'][number]> {
	const before = new Set((await state()).cards.map(card => card.runId));
	const launch = vscode.commands.executeCommand('facade.newAgent');
	// The picker shows once its CLIs are found: accepted as soon as it is there, however long that takes. A new card goes last
	// (VIEW-41): it is the one not there before.
	const card = until('a new card', async () => {
		const now = await state();
		const added = now.cards.find(card => !before.has(card.runId));
		if (added) {
			return added;
		}
		await vscode.commands.executeCommand('workbench.action.acceptSelectedQuickOpenItem');
		return undefined;
	});
	// The watch can show a managed card before the launch command finishes opening its terminal.
	const [added] = await Promise.all([card, launch]);
	return added;
}

/** A card leaves once its agent's end is confirmed (AGENT-14, VIEW-9). */
async function cardLeft(runId: string): Promise<void> {
	await until('the stopped card to leave', async () =>
		(await state()).cards.every(card => card.runId !== runId) ? true : undefined);
}

async function stopAndRemove(runId: string): Promise<void> {
	await vscode.commands.executeCommand('facade.stopAgent', { run_id: runId });
	await cardLeft(runId);
}

/** An agent Facade Framework starts for a terminal in `folder`, not for this window (PICK-11 ②): its full reference. */
async function startForTerminal(folder: string, name: string): Promise<string> {
	fs.mkdirSync(folder, { recursive: true });
	const user = path.join(path.dirname(RECORD), 'terminal-agent-home');
	fs.mkdirSync(user, { recursive: true });
	// The Windows Node fixture needs SystemRoot to initialize its random number generator
	const systemRoot = process.platform === 'win32' ? process.env.SystemRoot : undefined;
	const { agent } = await frameworkCall(HOME, 'agent.start', {
		cli: CLI, name, folder, size: { cols: 80, rows: 24 },
		env: {
			...(systemRoot ? { SystemRoot: systemRoot } : {}),
			PATH: process.env.PATH ?? '', HOME: user, USERPROFILE: user, FACADE_HOME: HOME,
			CLAUDE_CONFIG_DIR: process.env.CLAUDE_CONFIG_DIR!, FACADE_IT_RECORD: RECORD
		}
	});
	return agent.address;
}

function alive(pid: number): boolean {
	try {
		process.kill(pid, 0);
		return true;
	} catch {
		return false;
	}
}

suite(`Journey: a person starts and closes ${CLI} (J07)`, () => {
	let firstRun: string | undefined;

	suiteSetup(async () => {
		await vscode.extensions.getExtension('facade.facadecode')!.activate();
		await until('the panel state', async () => (await state())?.loading === false ? true : undefined);
	});

	teardown(async () => {
		if (firstRun !== undefined) {
			try {
				await stopAndRemove(firstRun);
			} finally {
				firstRun = undefined;
			}
		}
	});

	test('New Agent with the preselected CLI creates the card and terminal at once, and its CLI runs in the folder', async function () {
		const card = await newCard();
		firstRun = card.runId;
		observeAcceptanceImplementation(this, card);
		const terminal = await until('the editor terminal to show only the agent name', async () =>
			vscode.window.terminals.find(each => unspun(each.name) === card.name), 10_000);
		const alias = fixtureAlias(card);
		assert.ok(alias, 'the card shows its short ID');
		const pidFile = `${RECORD}.${alias}`;
		const pid = await until('the fake CLI to start', async () => fixturePid(pidFile));
		assert.ok(alive(pid));
		// The Session row uses the exact glyph registered for this terminal tab (VIEW-15, TAB-13, VIEW-16).
		const tab = ((terminal.creationOptions as vscode.TerminalOptions).iconPath as vscode.ThemeIcon).id;
		assert.strictEqual(tab, CUSTOM ? 'facade-robot-pearl' : `facade-cli-${CLI}`);
		const glyph = vscode.extensions.getExtension('facade.facadecode')!.packageJSON.contributes.icons[tab].default.fontCharacter;
		assert.strictEqual(card.tabIcon, String.fromCodePoint(parseInt(glyph.slice(1), 16)));
		const launch = JSON.parse(fs.readFileSync(`${RECORD}.args.${alias}`, 'utf8')) as { cwd: string; args: string[] };
		assert.ok(sameFolder(launch.cwd, vscode.workspace.workspaceFolders![0].uri.fsPath), `${launch.cwd} is the workspace folder`);
		if (CUSTOM) {
			assert.deepStrictEqual(launch.args, ARGUMENTS[CLI], 'no injected MCP or built-in arguments');
			assert.strictEqual(fs.existsSync(`${RECORD}.mcp.${alias}`), false, 'no MCP server is started for a program');
		} else if (CLI === 'codex') {
			assert.ok(launch.args.includes('--dangerously-bypass-approvals-and-sandbox'), launch.args.join(' '));
			const folderTrusted = launch.args.some(arg => arg.startsWith('projects={ ') && arg.includes('trust_level = "trusted"'));
			assert.strictEqual(folderTrusted, false, 'folder trust for a person starting Codex');
		} else if (CLI === 'claude') {
			// Facade Framework's own wiring: its tools and its SessionStart hook come inline, in one `--settings`, and its plugin and MCP files are its run's
			const settingsAt = launch.args.indexOf('--settings');
			assert.ok(settingsAt >= 0 && launch.args.filter(arg => arg === '--settings').length === 1, 'one --settings carries the native session hook');
			const settings = JSON.parse(launch.args[settingsAt + 1]);
			assert.match(settings.hooks.SessionStart[0].hooks[0].command, /hook session-start/);
			assert.ok(launch.args.includes('--mcp-config'));
			assert.ok(launch.args.includes('--dangerously-skip-permissions'));
		} else if (CUSTOM) {
			assert.deepStrictEqual(launch.args, ARGUMENTS[CLI]);
		} else {
			for (const arg of ARGUMENTS[CLI]) { assert.ok(launch.args.includes(arg), `missing native argument ${arg}`); }
		}
		if (CLI === 'muse') {
			assert.strictEqual(launch.args.includes('--trust-workspace'), false, 'folder trust for a person starting Muse');
		} else if (CLI === 'pi') {
			assert.strictEqual(launch.args.includes('--approve'), false, 'startup approvals for a person starting Pi');
		}
		// Check the folder trust in Antigravity's isolated settings (START-12).
		if (CLI === 'agy') {
			// Facade Framework gives the run's settings by file, or inline in earlier builds
			const argument = launch.args[launch.args.indexOf('--settings') + 1];
			const text = fs.existsSync(argument) ? fs.readFileSync(argument, 'utf8') : argument;
			const settings = JSON.parse(text) as { trustedWorkspaces?: string[] };
			const folderTrusted = settings.trustedWorkspaces?.some(folder => sameFolder(folder, launch.cwd)) ?? false;
			assert.strictEqual(folderTrusted, false, 'folder trust for a person starting Antigravity');
		}
		// The CLI asked whether its terminal takes reports, was answered by ptyd and reported idle - or, Muse Code reporting nothing,
		// its screen showed its empty input: the card says not working, without a dot (VIEW-23). Until then it was
		// starting, never red (VIEW-23)
		const dots = new Set([card.dot]);
		const reported = await until('its idle report', async () => {
			const now = (await state()).cards.find(each => each.runId === card.runId);
			if (now) {
				dots.add(now.dot);
			}
			return now?.stateText === 'Ready for input' ? now : undefined;
		});
		assert.strictEqual(reported.dot, 'none');
		assert.ok(!dots.has('error'), `never red as it started: ${[...dots].join(', ')}`);
		for (const title of ['✳ Checking responsive layout', '⠐ Checking responsive layout', '● 检查标题更新 | workspace']) {
			fs.writeFileSync(`${RECORD}.quirks.${alias}`, JSON.stringify({ title, reportedTitle: 'Plain activity title' }));
			await new Promise(resolve => setTimeout(resolve, 1_000));
			const shown = (await state()).cards.find(each => each.runId === card.runId);
			assert.ok(shown);
			// The card's lines and accessible label never say a title (VIEW-25); the details' title line is the CLI's own (VIEW-33)
			const said = [shown.name, shown.line, shown.label];
			assert.deepStrictEqual(said.filter(line => /Checking responsive layout|检查标题更新|Plain activity title/.test(line)), [], JSON.stringify(shown));
			assert.strictEqual(unspun(terminal.name), card.name, 'CLI titles never change the native terminal name');
			await until('the name-only editor tab', async () => vscode.window.tabGroups.all.flatMap(group => group.tabs)
				.some(tab => tab.input instanceof vscode.TabInputTerminal && unspun(tab.label) === card.name) ? true : undefined);
		}

		await vscode.commands.executeCommand('facade.stopAgent', { run_id: card.runId });
		try {
			await until('the process to end in the background', async () => alive(pid) ? undefined : true);
		} catch (error) {
			throw new Error(`${error.message}. Run ${card.runId}, fixture PID ${pid}.`, { cause: error });
		}
		// Its card leaves once the end is confirmed, as every ended agent's does (AGENT-14)
		await cardLeft(card.runId);
		firstRun = undefined;
	});

	test('Stop Agent ends the targeted process and leaves a second editor agent running', async function () {
		const target = await newCard();
		firstRun = target.runId;
		observeAcceptanceImplementation(this, target);
		const survivor = await newCard();
		const pidOf = (card: PanelState['cards'][number]) => {
			const pidFile = `${RECORD}.${fixtureAlias(card)}`;
			return until('the fake CLI PID', async () => fs.existsSync(pidFile) ? Number(fs.readFileSync(pidFile, 'utf8').trim()) : undefined);
		};
		try {
			const [ended, kept] = await Promise.all([pidOf(target), pidOf(survivor)]);
			assert.notStrictEqual(ended, kept);
			assert.ok(alive(ended) && alive(kept), 'both fixture agents were running');
			await vscode.commands.executeCommand('facade.stopAgent', { run_id: target.runId });
			await until('the target process to end', async () => alive(ended) ? undefined : true);
			const cards = (await state()).cards;
			assert.ok(alive(kept) && cards.some(card => card.runId === survivor.runId));
		} finally {
			await stopAndRemove(survivor.runId);
		}
	});

	test('TAB-15: a person types English, Chinese and emoji in an agent terminal, unchanged and without submitting', async function () {
		if (CUSTOM) { this.skip(); }
		const card = await newCard();
		let watching: vscode.Disposable | undefined;
		try {
			observeAcceptanceImplementation(this, card);
			const alias = fixtureAlias(card);
			assert.ok(alias);
			const terminal = vscode.window.terminals.find(each => unspun(each.name) === card.name);
			assert.ok(terminal, 'the agent has its editor terminal');
			await until('its editor tab in front', async () => {
				const tab = vscode.window.tabGroups.activeTabGroup.activeTab;
				return tab?.input instanceof vscode.TabInputTerminal && unspun(tab.label) === card.name ? true : undefined;
			});
			await until('the fake CLI ready', async () => (await state()).cards.find(each => each.runId === card.runId)?.stateText === 'Ready for input' ? true : undefined);
			if (CLI === 'agy') {
				// Idle can precede the Enter and Escape for /mcp (START-47). Count every byte after the panel closes.
				const panel = `${RECORD}.panel.${alias}`;
				await until('Antigravity to close the MCP panel', async () =>
					fs.existsSync(panel) && fs.readFileSync(panel, 'utf8').endsWith('closed\n') ? true : undefined);
			}
			const pty = (terminal.creationOptions as vscode.ExtensionTerminalOptions).pty;
			assert.ok(pty, 'the terminal uses the product Pseudoterminal');
			let screen = '';
			// Read the same output that draws this terminal, on either implementation.
			watching = pty.onDidWrite(data => { screen += data; });
			const file = `${RECORD}.bytes.${alias}`;
			const offset = fs.existsSync(file) ? fs.statSync(file).size : 0;
			const received = () => fs.existsSync(file) ? fs.readFileSync(file).subarray(offset) : Buffer.alloc(0);
			const text = 'hello 中文 🚀';
			const expected = Buffer.from(text, 'utf8');
			// VS Code sends this through the Pseudoterminal's handleInput, as it does a person's typing; no tool types for them.
			terminal.sendText(text, false);
			const bytes = await until('the fake CLI to receive all typed bytes', async () => received().length >= expected.length ? received() : undefined)
				.catch(error => { throw new Error(`${(error as Error).message}; expected UTF-8 ${expected.toString('hex')}, received ${received().toString('hex')}`); });
			assert.deepStrictEqual(bytes, expected, 'the CLI receives exactly the typed UTF-8 bytes, with no Enter');
			await until('the same text drawn in its input box', async () => screen.includes(text) ? true : undefined);
			assert.strictEqual(fs.existsSync(`${RECORD}.received.${alias}`), false, 'the draft was never submitted');
		} finally {
			watching?.dispose();
			await stopAndRemove(card.runId);
		}
	});

	test('TAB-10: a split of an agent\'s tab becomes, in the new group, an ordinary terminal in the agent\'s folder; the agent stays in its group, no agent starts, and no empty tab is left', async function () {
		if (CLI !== 'claude') { this.skip(); }
		this.timeout(90_000);
		const seen = () => JSON.stringify({
			groups: vscode.window.tabGroups.all.map(group => ({ column: group.viewColumn, active: group.isActive, tabs: group.tabs.map(tab => [tab.input instanceof vscode.TabInputTerminal ? 'terminal' : 'other', unspun(tab.label), tab.isActive]) })),
			// What the editor says of each terminal's start: a copy has neither a shell nor a pseudoterminal of its own (TAB-10)
			terminals: vscode.window.terminals.map(each => [each.name, Object.fromEntries(Object.entries(each.creationOptions).map(([key, value]) => [key, key === 'env' ? (value ? 'set' : value) : key === 'pty' ? 'pty' : value]))])
		});
		const cards: string[] = [];
		try {
			const first = await newCard();
			cards.push(first.runId);
			observeAcceptanceImplementation(this, first);
			await until('its tab active', async () => vscode.window.tabGroups.activeTabGroup.activeTab?.input instanceof vscode.TabInputTerminal ? true : undefined);
			const before = seen();
			// What terminals the editor opens for the split: VS Code 1.105 opens none - its split of a terminal tab is an empty group
			const opened: vscode.Terminal[] = [];
			const listening = vscode.window.onDidOpenTerminal(terminal => opened.push(terminal));
			await vscode.commands.executeCommand('workbench.action.splitEditorRight');
			const copied = await until('a copy, or none', async () => opened.length ? true : undefined, 5_000).catch(() => false);
			if (!copied) {
				listening.dispose();
				// No copy reported, so none to put a terminal in place of: the agent stays as it was, alone (TAB-10). Only an editor
				// before 1.144 may make none - 1.105 opens an empty group - so that a later one making none is a regression seen
				const [major, minor] = vscode.version.split('.').map(Number);
				assert.ok(major === 1 && minor < 144, `VS Code ${vscode.version} copies a terminal tab it splits, and no copy was seen: ${seen()}`);
				console.log(`  split: VS Code ${vscode.version} makes no copy of a terminal tab it splits: ${seen()}`);
				assert.deepStrictEqual([(await state()).cards.map(card => card.runId), vscode.window.terminals.length], [[first.runId], 1]);
				return;
			}
			// The ordinary terminal in the copy's place, in the agent's folder, and the copy gone
			// New Agent starts in the window's folder: the terminal starts there too
			const agentFolder = vscode.workspace.workspaceFolders![0].uri.fsPath;
			let last = '';
			const shell = await until('an ordinary terminal in the copy\'s place, the copy gone', async () => {
				last = seen();
				const ordinary = opened.find(each => !('pty' in each.creationOptions) && (each.creationOptions as vscode.TerminalOptions).cwd !== undefined && each.exitStatus === undefined);
				const groups = vscode.window.tabGroups.all.map(group => group.tabs.filter(tab => tab.input instanceof vscode.TabInputTerminal).length);
				return ordinary && groups.length === 2 && groups.every(count => count === 1) ? ordinary : undefined;
			}, 20_000).catch(err => { throw new Error(`${(err as Error).message}: before ${before}, after ${last}`); });
			listening.dispose();
			const cwd = (shell.creationOptions as vscode.TerminalOptions).cwd;
			const shellFolder = typeof cwd === 'string' ? cwd : cwd?.fsPath ?? '';
			assert.deepStrictEqual([(await state()).cards.map(card => card.runId), vscode.window.tabGroups.all[0].tabs.some(tab => unspun(tab.label) === first.name)],
				[[first.runId], true], `the agent stays, alone, in its group: ${seen()}`);
			assert.ok(sameFolder(fs.realpathSync(shellFolder), fs.realpathSync(agentFolder)), `the terminal starts in the agent's folder: ${shellFolder}, ${agentFolder}: ${seen()}`);
			shell.dispose();
		} finally {
			for (const run of cards) {
				await stopAndRemove(run).then(undefined, () => undefined);
			}
			await vscode.commands.executeCommand('workbench.action.closeAllGroups');
		}
	});

	test('VIEW-62: switching sidebar views keeps the same agent list page', async function () {
		if (CLI !== 'claude') { this.skip(); }
		const generation = async () => {
			const { page } = await vscode.commands.executeCommand<{ page: string }>('facade.probe', { op: 'generation-fixture', selector: '[]' });
			assert.match(page, /^[0-9a-f]{32}$/u);
			return page;
		};
		await vscode.commands.executeCommand('facade.agents.focus');
		const initial = await generation();
		await vscode.commands.executeCommand('workbench.view.explorer');
		await vscode.commands.executeCommand('facade.agents.focus');
		assert.strictEqual(await generation(), initial);
	});

	test('VIEW-67: native Modern UI settings reach the webview initially and on live changes, with a traditional fallback on older editors', async function () {
		if (CLI !== 'claude') { this.skip(); }
		const setting = 'workbench.experimental.modernUI';
		const configuration = vscode.workspace.getConfiguration();
		const original = configuration.inspect<boolean>(setting);
		const check = async (modern: boolean) => {
			const wanted = modern ? ['8px', '4px', '2px'] : ['10px', '0px', '0px'];
			return until(`scrollbar style ${wanted}`, async () => {
				const styles = await vscode.commands.executeCommand<{ width: string; top: string; bottom: string; clipBottom: string; borderRadius: string }[]>('facade.probe', { op: 'style', selector: '.facade-scrollbar, .facade-scrollbar-thumb' });
				return styles?.length === 2 && styles[0].width === wanted[0] && styles[1].borderRadius === wanted[1]
					&& styles[0].top === wanted[2] && Math.abs(parseFloat(styles[0].bottom) - parseFloat(styles[0].clipBottom) - (modern ? 2 : 0)) < 0.001 ? true : undefined;
			});
		};
		await check(configuration.get(setting) === true);
		if (original?.defaultValue === undefined) {
			assert.notStrictEqual(configuration.get(setting), true, 'an editor without Modern UI uses traditional lists');
			return;
		}
		try {
			for (const modern of [false, true, false]) {
				await configuration.update(setting, modern, vscode.ConfigurationTarget.Global);
				await check(modern);
			}
		} finally {
			await configuration.update(setting, original.globalValue, vscode.ConfigurationTarget.Global);
		}
	});

	test('AGENT-6, TAB-27: Resuming opens the saved cwd and exact session ID, and its Pin and the native tab\'s follow each other both ways', async function () {
		if (CUSTOM) { this.skip(); }
		const folder = vscode.workspace.workspaceFolders![0].uri.fsPath;
		// Facade Framework matches the exact queried folder
		const cwd = folder;
		fs.mkdirSync(cwd, { recursive: true });
		const fixture = resumeFixture(cwd);
		// PICK-35: a Resume row shows a session's title cut after 36 characters, with `…`
		const characters = [...fixture.title];
		const label = characters.length > 36 ? `${characters.slice(0, 36).join('')}…` : fixture.title;
		const before = new Set((await state()).cards.map(each => each.runId));
		const started = async () => (await state()).cards.filter(each => !before.has(each.runId));
		const history = vscode.commands.executeCommand('facade.resumeAgent');
		void history.then(undefined, () => undefined);
		try {
			let lastPicker: ResumePickerState | undefined;
			await until('the Resume fixture ' + label + ' to be selected', async () => {
				const picker = await vscode.commands.executeCommand<ResumePickerState>(RESUME_PICKER_STATE).then(value => value, () => undefined);
				lastPicker = picker;
				if (!picker || picker.busy || picker.active < 0) { return undefined; }
				const target = picker.labels.indexOf(label);
				if (target < 0) { return undefined; }
				assert.strictEqual(picker.labels.lastIndexOf(label), target, 'the Resume fixture title identifies one row');
				if (target === picker.active) { return true; }
				await vscode.commands.executeCommand(target < picker.active ? 'workbench.action.quickOpenSelectPrevious' : 'workbench.action.quickOpenSelectNext');
				return undefined;
			}).catch(error => { throw new Error(`${(error as Error).message}; picker: ${JSON.stringify(lastPicker)}`); });
			// The CLI's own saved session is listed under its separator (PICK-33)
			assert.strictEqual(lastPicker?.title, 'Resume Agent');
			const savedAt = lastPicker!.labels.indexOf('Saved CLI Sessions');
			assert.ok(savedAt >= 0 && savedAt < lastPicker!.labels.indexOf(label), `the saved session under Saved CLI Sessions: ${JSON.stringify(lastPicker)}`);
			await vscode.commands.executeCommand('workbench.action.acceptSelectedQuickOpenItem');
			await history;
			// A saved session's new agent is named by Facade Framework (AGENT-6)
			const card = await until('the resumed card', async () => (await started())[0]);
			assert.ok(/^[A-Z][a-z]{2,7}$/.test(card.name) && card.name !== fixture.title, `Resume assigns a short name, not the history title: ${card.name}`);
			const alias = fixtureAlias(card);
			assert.ok(alias);
			observeAcceptanceImplementation(this, card);
			const launch = await until('the resumed process', async () => fs.existsSync(`${RECORD}.args.${alias}`) ? JSON.parse(fs.readFileSync(`${RECORD}.args.${alias}`, 'utf8')) as { cwd: string; args: string[] } : undefined);
			assert.ok(sameFolder(launch.cwd, cwd));
			const resumeAt = launch.args.indexOf(fixture.args[0]);
			assert.ok(resumeAt >= 0, 'the native resume option accompanies the MCP configuration');
			assert.deepStrictEqual(launch.args.slice(resumeAt, resumeAt + 2), fixture.args);
			const pinnable = await until('the native session identity', async () => (await state()).cards.find(each => each.runId === card.runId && each.pinnable));
			await vscode.commands.executeCommand('facade.pinAgent', { run_id: card.runId });
			await until('the pinned card', async () => (await state()).cards.find(each => each.runId === card.runId && each.pinned)).catch(async error => {
				console.error('Resumed Pin state', JSON.stringify({ before: pinnable, after: (await state()).cards.find(each => each.runId === card.runId) ?? null }));
				throw error;
			});
			const agentTab = (pinned: boolean) => vscode.window.tabGroups.all.flatMap(group => group.tabs)
				.some(tab => tab.input instanceof vscode.TabInputTerminal && unspun(tab.label) === card.name && tab.isPinned === pinned);
			const tabs = () => JSON.stringify(vscode.window.tabGroups.all.flatMap(group => group.tabs).map(tab => ({ label: tab.label, pinned: tab.isPinned, active: tab.isActive, groupActive: tab.group.isActive })));
			// TAB-27: a Pin from either surface saves the same intent and updates the other; Unpin synchronizes too
			await until('the Pin to mark its native tab', async () => agentTab(true) || undefined).catch(error => {
				throw new Error(`${(error as Error).message}: ${tabs()}`);
			});
			await vscode.commands.executeCommand('facade.unpinAgent', { run_id: card.runId });
			// The tab-change event can come before Facade Extension's own mark command ends: the unpinned state is seen twice before a native action
			let unpinned = 0;
			await until('the unpinned card and tab to settle', async () => {
				const agreed = !(await state()).cards.find(each => each.runId === card.runId)?.pinned && agentTab(false);
				unpinned = agreed ? unpinned + 1 : 0;
				return unpinned >= 2 ? true : undefined;
			}).catch(error => { throw new Error(`${(error as Error).message}: ${tabs()}`); });
			// A native pin acts on the active group's front tab alone
			await vscode.commands.executeCommand('facade.openAgent', { run_id: card.runId });
			await until('the resumed terminal in front for a native pin', async () => {
				const tab = vscode.window.tabGroups.activeTabGroup.activeTab;
				return tab?.input instanceof vscode.TabInputTerminal && unspun(tab.label) === card.name && !tab.isPinned ? true : undefined;
			});
			await vscode.commands.executeCommand('workbench.action.pinEditor');
			await until('the card to follow the native pin', async () => (await state()).cards.find(each => each.runId === card.runId)?.pinned && agentTab(true) ? true : undefined)
				.catch(async error => {
					throw new Error(`${(error as Error).message}: ${JSON.stringify((await state()).cards.map(each => ({ runId: each.runId, name: each.name, pinned: each.pinned })))} ${tabs()}`);
				});
			await vscode.commands.executeCommand('workbench.action.unpinEditor');
			await until('the card to follow the native unpin', async () => !(await state()).cards.find(each => each.runId === card.runId)?.pinned && agentTab(false) ? true : undefined)
				.catch(error => { throw new Error(`${(error as Error).message}: ${tabs()}`); });
		} finally {
			await vscode.commands.executeCommand('workbench.action.closeQuickOpen');
			await history.then(undefined, () => undefined);
			await Promise.all((await started()).map(card => stopAndRemove(card.runId)));
			await until('the resumed cards to close', async () => (await started()).length === 0 || undefined);
		}
	});

	test('PICK-47, PICK-48: Manage Machines keeps native icons on the machine and action steps', async function () {
		if (CLI !== 'claude') { this.skip(); }
		const read = (title: string) => until(title, async () => {
			const picker = await vscode.commands.executeCommand<ResumePickerState>(RESUME_PICKER_STATE).then(value => value, () => undefined);
			return picker?.title?.startsWith(title) && picker.active >= 0 ? picker : undefined;
		});
		const managing = vscode.commands.executeCommand('facade.manageMachines');
		try {
			const list = await read('Manage Machines');
			assert.match(list.labels[list.active], / · Local$/u);
			assert.strictEqual(list.themeIcons[list.active], 'device-desktop');
			assert.strictEqual(list.themeIcons[list.labels.indexOf('Add Machine...')], 'add');
			await vscode.commands.executeCommand('workbench.action.acceptSelectedQuickOpenItem');
			const local = await read('Manage Machines · ');
			assert.deepStrictEqual(local.labels, ['Rename...']);
			assert.deepStrictEqual(local.themeIcons, ['edit']);
		} finally {
			await vscode.commands.executeCommand('workbench.action.closeQuickOpen');
			await managing;
		}
	});

	test('VIEW-11, VIEW-21, VIEW-41, VIEW-44: switching layout and grouping preserves Pins, folder Stop excludes Pins and Pinned Stop removes the saved Pin', async function () {
		// Once, with the first built-in: the menu is the panel's, whatever the CLI
		if (CLI !== 'claude') {
			this.skip();
		}
		const cards: PanelState['cards'][number][] = [];
		/** The two agents' sessions: their Pins, in whichever workspace of this home saves them (a cross run has two). */
		const sessions: string[] = [];
		const config = vscode.workspace.getConfiguration('facade');
		const original = config.inspect('agentListStyle')?.globalValue;
		const originalGrouping = config.inspect('groupAgentsByFolder')?.globalValue;
		const count = async (selector: string) => (await vscode.commands.executeCommand<string[]>('facade.probe', { op: 'read', selector }))?.length;
		const rendered = async (run: string, pinned: boolean) =>
			(await vscode.commands.executeCommand<string[]>('facade.probe', {
				op: 'read', selector: '.agent[data-run=' + JSON.stringify(run) + ']' + (pinned ? '.pinned' : ':not(.pinned)')
			}))?.length === 1;
		const changePin = async (run: string, wasPinned: boolean, wanted: readonly string[], direct = true) => {
			const before = await state();
			await until('the exact card', async () => await rendered(run, wasPinned) || undefined);
			if (direct) {
				const selector = '.agent[data-run=' + JSON.stringify(run) + '] .pin-button';
				assert.strictEqual(await vscode.commands.executeCommand('facade.probe', { op: 'click', selector }), true);
			} else {
				await vscode.commands.executeCommand(wasPinned ? 'facade.unpinAgent' : 'facade.pinAgent', { run_id: run });
			}
			return until('the new state and saved Pins for the expected sessions', async () => {
				const now = await state();
				const saved = everyWorkspacePins().map(pin => pin.conversation.sessionId).filter(session => session !== undefined && sessions.includes(session));
				const card = now.cards.find(each => each.runId === run);
				return now.revision > before.revision && card && !!card.pinned !== wasPinned && await rendered(run, !wasPinned)
					&& JSON.stringify(saved) === JSON.stringify(wanted) ? saved : undefined;
			});
		};
		try {
			await config.update('agentListStyle', 'contact', vscode.ConfigurationTarget.Global);
			cards.push(await newCard());
			cards.push(await newCard());
			const [first, second] = cards;
			observeAcceptanceImplementation(this, first);
			const [firstSession, secondSession] = await Promise.all(cards.map(card => until('its exact native conversation can be pinned', async () => {
				const session = (await frameworkCall(HOME, 'agent.inspect', { target: card.reference })).agent.session;
				return session && (await state()).cards.some(each => each.runId === card.runId && each.pinnable) ? session : undefined;
			})));
			assert.notStrictEqual(firstSession, secondSession);
			sessions.push(firstSession, secondSession);
			assert.deepStrictEqual(everyWorkspacePins().filter(pin => sessions.includes(pin.conversation.sessionId ?? '')), []);
			await changePin(first.runId, false, [firstSession]);
			assert.deepStrictEqual(await vscode.commands.executeCommand('facade.probe', { op: 'read', selector: '.pinned-heading' }), ['Pinned']);
			assert.strictEqual(await count('.agent.pinned .pin'), 1);
			assert.strictEqual(await count('.agent .pin-button'), 2);
			await config.update('groupAgentsByFolder', false, vscode.ConfigurationTarget.Global);
			await until('the flat two-line list', async () => await count('#list[role="listbox"] .agent .pin-button') === 2 || undefined);
			assert.strictEqual(await count('.project-heading'), 0);
			assert.strictEqual(await count('#list > .agent:first-child.pinned .pin'), 1);
			await config.update('agentListStyle', 'session', vscode.ConfigurationTarget.Global);
			await until('a flat single-line Pin', async () => await count('#list.session .agent.pinned .pin') === 1 || undefined);
			assert.strictEqual(await count('.agent .pin-button'), 0);
			assert.ok(await rendered(second.runId, false), 'the neighboring card remains unpinned');
			await changePin(second.runId, false, [firstSession, secondSession], false);
			await config.update('groupAgentsByFolder', originalGrouping, vscode.ConfigurationTarget.Global);
			await until('the grouped single-line list', async () => await count('#list.session .pinned-heading') === 1 || undefined);
			assert.strictEqual(await count('.agent .pin, .agent .pin-button'), 0);
			await config.update('agentListStyle', 'contact', vscode.ConfigurationTarget.Global);
			await until('the original two-line controls', async () => await count('.agent.pinned .pin-button') === 2 || undefined);
			await changePin(first.runId, true, [secondSession]);
			assert.ok(await rendered(second.runId, true), 'the neighboring card keeps its Pin');

			// VIEW-44: the two Stop All commands share a handler but have disjoint targets.
			const stopGroup = async (run: string, pinned: boolean) => {
				const current = (await state()).cards;
				const projectKey = current.find(card => card.runId === run)?.project?.key;
				assert.ok(projectKey);
				assert.strictEqual(projectKey === 'pinned', pinned);
				assert.deepStrictEqual(current.filter(card => card.project?.key === projectKey).map(card => card.runId), [run]);
				await vscode.commands.executeCommand(pinned ? 'facade.stopProjectAgents' : 'facade.stopPinnedAgents', { projectKey });
				assert.ok((await state()).cards.some(card => card.runId === run), 'the other group command cannot stop this agent');
				await vscode.commands.executeCommand(pinned ? 'facade.stopPinnedAgents' : 'facade.stopProjectAgents', { projectKey });
				await cardLeft(run);
			};
			await stopGroup(first.runId, false);
			assert.ok(await rendered(second.runId, true), 'project Stop All leaves the Pin running');
			await stopGroup(second.runId, true);
			assert.deepStrictEqual(everyWorkspacePins().filter(pin => sessions.includes(pin.conversation.sessionId ?? '')), []);
		} finally {
			await config.update('groupAgentsByFolder', originalGrouping, vscode.ConfigurationTarget.Global);
			await config.update('agentListStyle', original, vscode.ConfigurationTarget.Global);
			await Promise.all(cards.map(card => stopAndRemove(card.runId)));
		}
	});

	// Last in the suite, as it leaves the filter at All
	test('VIEW-6, VIEW-7, PICK-11, PICK-45: Auto shows an agent in a workspace subfolder and not one elsewhere, Go to Agent opening it changing nothing; the filtered empty page counts the others and Show All Agents shows them; with none left, No running agents', async function () {
		// Once, with the first built-in: the filter is the panel's, whatever the CLI
		if (CLI !== 'claude') {
			this.skip();
		}
		this.timeout(120_000);
		const workspace = vscode.workspace.workspaceFolders![0].uri.fsPath;
		const subfolder = path.join(workspace, 'subfolder-agent');
		const elsewhere = path.join(path.dirname(RECORD), 'elsewhere-agent');
		const started: string[] = [];
		const page = async () => (await vscode.commands.executeCommand<string[]>('facade.probe', { op: 'read', selector: '#empty p' })) ?? [];
		try {
			const inSubfolder = await startForTerminal(subfolder, 'Subfolder agent');
			started.push(inSubfolder);
			const outside = await startForTerminal(elsewhere, 'Elsewhere agent');
			started.push(outside);
			// ① counts the workspace's folders and every folder inside them, whoever started the agent; the other agent holds none of ①-③
			const shown = await until('Auto with the subfolder\'s agent', async () => {
				const now = await state();
				return now.cards.some(card => card.reference === inSubfolder) && now.hidden === 1 ? now : undefined;
			});
			assert.ok(!shown.cards.some(card => card.reference === outside), 'the agent elsewhere is not under Auto');
			assert.strictEqual(shown.filter, 'workspace', 'Auto, the default');
			const card = shown.cards.find(each => each.reference === inSubfolder)!;
			observeAcceptanceImplementation(this, card);

			// Go to Agent lists every running agent, grouped by machine, this machine first, and opens the one chosen
			const going = vscode.commands.executeCommand('facade.goToAgent');
			void going.then(undefined, () => undefined);
			let picker: ResumePickerState | undefined;
			await until('Go to Agent on the agent elsewhere', async () => {
				picker = await vscode.commands.executeCommand<ResumePickerState>(RESUME_PICKER_STATE).then(value => value, () => undefined);
				if (!picker || picker.title !== 'Go to Agent' || picker.busy || picker.active < 0) { return undefined; }
				const target = picker.labels.indexOf('Elsewhere agent');
				if (target < 0) { return undefined; }
				if (target === picker.active) { return true; }
				await vscode.commands.executeCommand(target < picker.active ? 'workbench.action.quickOpenSelectPrevious' : 'workbench.action.quickOpenSelectNext');
				return undefined;
			}).catch(error => { throw new Error(`${(error as Error).message}; picker: ${JSON.stringify(picker)}`); });
			assert.match(picker!.labels[0], / · Local$/u, `this machine's group first: ${JSON.stringify(picker)}`);
			assert.ok(picker!.labels.includes('Subfolder agent'), 'every running agent is listed');
			await vscode.commands.executeCommand('workbench.action.acceptSelectedQuickOpenItem');
			await going;
			await until('the agent elsewhere\'s tab in front', async () => {
				const tab = vscode.window.tabGroups.activeTabGroup.activeTab;
				return tab?.input instanceof vscode.TabInputTerminal && unspun(tab.label) === 'Elsewhere agent' ? true : undefined;
			});
			const opened = await state();
			assert.deepStrictEqual([opened.cards.some(each => each.reference === outside), opened.hidden], [false, 1], 'Go to Agent adds nothing to Auto');

			// The filtered empty page: no card here while an agent runs elsewhere
			await stopAndRemove(card.runId);
			started.shift();
			const filtered = await until('the filtered empty panel', async () => { const now = await state(); return now.empty === 'noMatch' ? now : undefined; });
			assert.deepStrictEqual([filtered.cards.length, filtered.hidden], [0, 1]);
			const saidFiltered = await until('the page to say so', async () => { const text = await page(); return text.length ? text.join('\n') : undefined; });
			assert.ok(saidFiltered.includes('The current filter hides the only running agent.'), saidFiltered);
			// Show All Agents, the primary button, sets All
			assert.strictEqual(await vscode.commands.executeCommand('facade.probe', { op: 'click', selector: '#empty button', index: 0 }), true);
			const all = await until('All', async () => { const now = await state(); return now.cards.some(each => each.reference === outside) ? now : undefined; });
			assert.deepStrictEqual([all.filter, all.empty], ['all', undefined], 'Show All Agents sets All');

			// With no agent anywhere, the other empty page
			const last = all.cards.find(each => each.reference === outside)!;
			await stopAndRemove(last.runId);
			started.shift();
			const none = await until('the empty panel', async () => { const now = await state(); return now.empty === 'noAgents' ? now : undefined; });
			assert.strictEqual(none.hidden, 0);
			const saidNone = await until('the page to say so', async () => { const text = await page(); return text.join('\n').includes('No agents are running.') ? text : undefined; });
			assert.ok(saidNone.length);
		} finally {
			await vscode.commands.executeCommand('workbench.action.closeQuickOpen');
			for (const reference of started) {
				await frameworkCall(HOME, 'agent.stop', { selection: { kind: 'targets', targets: [reference] } }).then(undefined, () => undefined);
			}
		}
	});
});
