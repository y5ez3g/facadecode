/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import * as fs from 'fs';
import * as net from 'net';
import * as path from 'path';
import * as vscode from 'vscode';
import type { Response, DaemonHelloParams, InspectResult, ScreenText } from '../../base/frameworkProtocol';
import { lineReader } from '../../base/lines';
import { unspun } from '../../base/tabSpinner';
import { frameworkCall, frameworkSocket, normalizeDriveLetter } from './editors';
import { BUILT_INS } from './builtinFixtures';
import type { Card, PanelState } from '../../webview/protocol';
import { agentNumber, observeAcceptanceImplementation } from './acceptanceImplementation';
import { RESUME_PICKER_STATE, type ResumePickerState } from './resumePickerFixture';

const RECORD = process.env.FACADE_IT_RECORD!;
const CLI = process.env.FACADE_IT_CLI ?? 'claude';
/** The label of the other editor window of a cross-window run, and its folder: none in a run of one window. */
const PEER = process.env.FACADE_IT_PEER;
const PEER_DIR = process.env.FACADE_IT_PEER_DIR;
/**
 * Whether the other window's agents run on another computer - one window local, the other over SSH: what they record stays there,
 * and what they did is read through the tools alone.
 */

async function state(): Promise<PanelState> {
	return await vscode.commands.executeCommand<PanelState>('facade.state');
}

async function until<T>(what: string, probe: () => Promise<T | undefined> | T | undefined, ms = 30_000): Promise<T> {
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

/**
 * Auto, the filter whose hidden count a journey reads: a journey before it in this window may have left All, which the workspace
 * keeps (PICK-12). In Filter Agents, checking Auto checks it alone, and Enter applies the checked rows (PICK-9).
 */
async function filterAuto(): Promise<void> {
	if ((await state()).filter === 'workspace') { return; }
	const filtering = vscode.commands.executeCommand('facade.filter');
	void filtering.then(undefined, () => undefined);
	let picker: ResumePickerState | undefined;
	await until('Auto active in Filter Agents', async () => {
		picker = await vscode.commands.executeCommand<ResumePickerState>(RESUME_PICKER_STATE).then(value => value, () => undefined);
		if (!picker || picker.title !== 'Filter Agents' || picker.busy) { return undefined; }
		const auto = picker.labels.indexOf('Auto');
		if (auto < 0) { return undefined; }
		if (auto === picker.active) { return true; }
		await vscode.commands.executeCommand(auto < picker.active ? 'workbench.action.quickOpenSelectPrevious' : 'workbench.action.quickOpenSelectNext');
		return undefined;
	}).catch(error => { throw new Error(`${(error as Error).message}; picker: ${JSON.stringify(picker)}`); });
	await vscode.commands.executeCommand('workbench.action.quickPickManyToggle');
	await vscode.commands.executeCommand('workbench.action.acceptSelectedQuickOpenItem');
	await filtering;
	await until('the Auto filter', async () => (await state()).filter === 'workspace' || undefined);
}



/**
 * What the agent's CLI reads after a paste that Facade Framework types: on Windows, the key its rule presses to end the CLI's paste
 * burst, as the console turns that key into terminal input for a CLI that reads bytes (MSG-33).
 */
function burstEnd(): string {
	if (process.platform !== 'win32') { return ''; }
	const file = path.join(__dirname, '..', '..', '..', '..', '..', '..', 'framework', 'crates', 'drivers', 'src', CLI, `${CLI}.json`);
	const rule = JSON.parse(fs.readFileSync(file, 'utf8')) as { typing?: { windows?: { after_paste?: string } } };
	const key = rule.typing?.windows?.after_paste;
	if (key === undefined) { return ''; }
	assert.strictEqual(key, 'right', `the terminal input of the burst end key ${key}`);
	return '\x1b[C';
}

interface Answer {
	readonly result?: { readonly isError?: boolean; readonly structuredContent?: any; readonly serverInfo?: { name: string }; readonly instructions?: string; readonly tools?: { name: string }[]; readonly content?: { text: string }[] };
}

interface Line {
	readonly step: string;
	readonly phase?: number;
	readonly answer?: Answer;
	readonly cancellation?: { readonly requestId: number; readonly relay: string };
}

/** The fake CLI's record of its tool calls: every answer, as a JSON line. */
function linesOf(alias: string): Line[] {
	const file = `${RECORD}.mcp.${alias}`;
	const lines: Line[] = [];
	if (fs.existsSync(file)) {
		// The fake CLI can still be appending the last record while this test reads it.
		const read = lineReader(line => lines.push(JSON.parse(line) as Line), error => { throw error; });
		read(fs.readFileSync(file));
	}
	return lines;
}

/** Raw terminal input recorded by the fake CLI itself. */
function terminalInputOf(alias: string): string {
	const file = `${RECORD}.stdin.${alias}`;
	return fs.existsSync(file) ? fs.readFileSync(file, 'utf8').trim().split('\n').filter(Boolean)
		.map(line => (JSON.parse(line) as { data: string }).data).join('') : '';
}

const phases = new Map<string, number>();

interface Step {
	readonly tool: string;
	readonly arguments: { readonly [key: string]: unknown };
	readonly save?: { readonly [name: string]: string };
	readonly until?: string;
	readonly untilAbsent?: string;
	readonly wait?: number;
	readonly cancelAfterReply?: true;
}

/** Has the agent `alias` run `steps` through its Facade Framework tools, and answers what each step got, by the step's tool and its order. */
async function script(alias: string, steps: readonly Step[], ms = 90_000): Promise<{
	readonly answer: (tool: string, nth?: number) => Answer['result'];
	readonly content: (tool: string, nth?: number) => any;
	readonly recorded: (tool: string, nth?: number) => Line | undefined;
}> {
	const phase = phases.get(alias) ?? 0;
	phases.set(alias, phase + 1);
	fs.writeFileSync(`${RECORD}.mcp-script.${alias}`, JSON.stringify(steps));
	const lines = await until(`${alias} to finish its tool calls of phase ${phase}`, () => {
		const read = linesOf(alias).filter(line => line.phase === phase);
		return read.some(line => line.step === 'done') ? read : undefined;
	}, ms);
	for (const line of lines) {
		const result = line.answer?.result;
		if (result?.structuredContent !== undefined) {
			assert.deepStrictEqual(JSON.parse(result.content![0].text!), result.structuredContent, `${line.step}: both MCP representations agree`);
		}
	}
	const step = (tool: string, nth = 0) => lines.filter(line => line.step === tool)[nth];
	const answer = (tool: string, nth?: number) => step(tool, nth)?.answer?.result;
	return { answer, content: (tool, nth) => answer(tool, nth)?.structuredContent, recorded: step };
}

function fakeAlias(address: string): string {
	assert.match(address, /^a\d+@[^\s]+$/u);
	return `#${address.split('@')[0]}`;
}

/** The person's own agent of this suite: started from New Agent, its card the new one no agent started. */
async function personAgent(): Promise<{ readonly card: Card; readonly alias: string; readonly address: string }> {
	const before = new Set((await state()).cards.map(each => each.runId));
	void vscode.commands.executeCommand('facade.newAgent');
	// The picker shows once its CLIs are found: accepted as soon as it is there, however long that takes
	const card = await until('a new card', async () => {
		const mine = (await state()).cards.find(each => !before.has(each.runId));
		if (mine) {
			return mine;
		}
		await vscode.commands.executeCommand('workbench.action.acceptSelectedQuickOpenItem');
		return undefined;
	});
	const address = await until(`${card.name} in the shared roster`, async () => {
		const { agents } = await frameworkCall(process.env.FACADE_HOME!, 'agent.list', {});
		return agents.find(row => row.type === 'managed' && row.name === card.name && row.reference.agent_id === agentNumber(card))?.address;
	});
	const alias = fakeAlias(address);
	// Its server answered: the agent's Facade Framework tools are there
	await until(`${alias}'s Facade Extension server`, () => linesOf(alias).some(line => line.step === 'tools/list') ? true : undefined)
		.catch(async (error: Error) => {
			if (CLI === 'agy') {
				try { await frameworkAgentRecord(alias, address); }
				catch (diagnostic) { console.error(`Facade Framework agy startup diagnostics unavailable: ${diagnostic}`); }
				throw error;
			}
			throw new Error(`${error.message}\n${startRecord(alias)}`);
		});
	return { card, alias, address };
}

/** Capture the current state of a fixture agent after an MCP failure, through its existing Facade Framework. */
async function frameworkAgentRecord(alias: string, address: string): Promise<void> {
	console.error(`Facade Framework MCP diagnostics ${JSON.stringify({ started_at: new Date().toISOString(), alias, platform: process.platform, arch: process.arch })}`);
	try {
		const configured = process.env.FACADE_HOME;
		if (!configured || !RECORD || !path.isAbsolute(configured) || !path.isAbsolute(RECORD) || fakeAlias(address) !== alias) {
			throw new Error('unavailable: missing run root/record prefix or mismatched card alias');
		}
		// RECORD is a prefix, not a file; run.ts puts this case's root in <run>/home/<case> beside <run>/fake-cli.log.
		const root = fs.realpathSync(path.dirname(RECORD));
		const home = fs.realpathSync(configured);
		const record = path.join(root, path.basename(RECORD));
		if (path.dirname(home) !== path.join(root, 'home') || path.basename(RECORD) !== 'fake-cli.log') {
			throw new Error('unavailable: Facade Extension root and fake record prefix do not belong to the same integration run');
		}
		console.error(`diagnostic root given=${configured}; real=${home}; fake record prefix=${record}`);
		try {
			// A single terminal connection: no startup, takeover, window, reconnect, watch, attach, input or resize.
			const hello: DaemonHelloParams = { api_versions: [1], build: 'integration-test-diagnostics', kind: 'terminal' };
			const requests = [{ method: 'hello', params: hello },
				{ method: 'call', params: { op: 'agent.inspect', args: { target: address } } },
				{ method: 'call', params: { op: 'agent.screen', args: { target: address, lines: 400 } } }];
			const socket = net.createConnection(frameworkSocket(configured));
			const timer = setTimeout(() => socket.destroy(new Error('diagnostic connection exceeded 5 seconds')), 5_000);
			try {
				await new Promise<void>((resolve, reject) => {
					let id = 0;
					const next = () => socket.write(`${JSON.stringify({ jsonrpc: '2.0', id: ++id, ...requests[id - 1] })}\n`);
					socket.once('connect', next);
					socket.once('error', reject);
					socket.once('close', () => reject(new Error('diagnostic connection closed')));
					socket.on('data', lineReader(line => {
						try {
							const response = JSON.parse(line) as Response;
							if (response.id !== id) { return; }
							const label = ['hello', 'agent.inspect', 'agent.screen (current screen captured after wait failure)'][id - 1];
							if ('error' in response) {
								console.error(`${label} unavailable at ${new Date().toISOString()}: ${JSON.stringify(response.error)}`);
								if (id === 1) { reject(new Error('diagnostic hello refused')); return; }
							} else if (id > 1) {
								const inspect = response.result as InspectResult;
								const screen = response.result as ScreenText;
								const returned = id === 2 ? inspect?.agent?.reference.agent_id : screen?.reference.agent_id;
								if (returned?.replace(/^#/, '') !== alias.slice(1)) {
									console.error(`${label} unavailable: returned agent_id does not match ${alias}`);
								} else {
									console.error(`${label} at ${new Date().toISOString()}:\n${JSON.stringify(response.result)}`);
									if (id === 2) { console.error(`dimensions from inspect.agent: cols=${inspect.agent.size?.cols ?? 'unknown'} rows=${inspect.agent.size?.rows ?? 'unknown'}; screen.line_count is not rows`); }
								}
							}
							if (id < requests.length) { next(); } else { resolve(); }
						} catch (error) { reject(error); }
					}, reject));
				});
			} finally { clearTimeout(timer); socket.destroy(); }
		} catch (error) { console.error(`remaining framework diagnostics unavailable: ${error}`); }
		for (const [file, base64] of [[path.join(home, 'framework', 'logs', 'daemon.log'), false], [path.join(home, 'framework', 'logs', 'keeper.log'), false],
			[`${record}.stdin.${alias}`, false], [`${record}.bytes.${alias}`, true], [`${record}.panel.${alias}`, false]] as const) {
			try {
				if (fs.realpathSync(file) !== file) { throw new Error('diagnostic file resolves outside its expected run path'); }
				console.error(`${file}${base64 ? ' (base64)' : ''} at ${new Date().toISOString()}:\n${fs.readFileSync(file).toString(base64 ? 'base64' : 'utf8')}`);
			} catch (error) { console.error(`${file} unavailable: ${error}`); }
		}
	} finally { console.error(`Facade Framework MCP diagnostics ended_at=${new Date().toISOString()}`); }
}

async function expectSent(receipt: { readonly status?: string } | undefined, alias: string, address?: string): Promise<void> {
	if (address && receipt?.status !== 'success') {
		try { await frameworkAgentRecord(alias, address); }
		catch (error) { console.error(`Facade Framework MCP delivery diagnostics unavailable: ${error}`); }
	}
	assert.strictEqual(receipt?.status, 'success', JSON.stringify(receipt));
}

/** What a start that brought no Facade Extension server left: the daemon's lines about the agent, and the fake CLI's records of its MCP panel and its input. */
function startRecord(alias: string): string {
	const last = (file: string, mine: (line: string) => boolean = () => true) => (fs.existsSync(file) ? fs.readFileSync(file, 'utf8').split('\n').filter(line => line && mine(line)).slice(-20).join('\n') : '(none)');
	const named = new RegExp(`${alias}(?!\\d)`);
	return [`daemon.log:\n${last(path.join(process.env.FACADE_HOME ?? '', 'framework', 'logs', 'daemon.log'), line => named.test(line))}`,
		`${alias}.panel:\n${last(`${RECORD}.panel.${alias}`)}`, `${alias}.stdin:\n${last(`${RECORD}.stdin.${alias}`)}`].join('\n');
}

/** The message blocks a fake agent's input box took, as it recorded them. */
function received(alias: string): string[] {
	const file = `${RECORD}.received.${alias}`;
	return fs.existsSync(file) ? fs.readFileSync(file, 'utf8').trim().split('\n').filter(Boolean).map(line => JSON.parse(line) as string) : [];
}

interface InboxMessage {
	readonly id: string;
	readonly from: string;
	readonly text: string;
}

async function expectSubmitted(alias: string, text: string): Promise<void> {
	const submissions = await until(`${alias} to submit ${text}`, () => {
		const matches = received(alias).filter(message => message.includes(text));
		return matches.length ? matches : undefined;
	});
	assert.strictEqual(submissions.length, 1, JSON.stringify(submissions));
}

async function failedDelivery(alias: string, target: string, id: string): Promise<string> {
	const heading = `Message ${id} to ${target} failed.`;
	const read = await script(alias, [{ tool: 'read_messages', arguments: { last: 10 }, until: heading, wait: 35_000 }]);
	const inbox = read.content('read_messages');
	assert.strictEqual(inbox?.status, 'success', JSON.stringify(inbox));
	const notices = (inbox.data.messages as InboxMessage[]).filter(each => each.from === 'facade' && each.text.startsWith(heading));
	assert.strictEqual(notices.length, 1, JSON.stringify(inbox));
	return notices[0].text;
}

function argsOf(alias: string): { readonly cwd: string; readonly args: string[]; readonly env: { readonly [name: string]: string } } {
	return JSON.parse(fs.readFileSync(`${RECORD}.args.${alias}`, 'utf8'));
}

const after = (args: readonly string[], option: string) => args[args.indexOf(option) + 1];

/**
 * Check the Facade Extension server and approval settings the agent received at launch, and the access to the Rust relay.
 * See START-11 and START-20, START-25.
 */
function assertTools(alias: string): void {
	const { args, env } = argsOf(alias);
	if (CLI !== 'claude') {
		// Facade Framework wires each CLI its own way (a hook, a plugin, an extension, per-start overrides): what every one has is framework's relay or a file of
		// the run's own folder in what the CLI was given
		const given = `${args.join('\n')}\n${Object.values(env).join('\n')}\n${[...args.entries()].flatMap(([at, arg]) => ['-e', '--settings'].includes(args[at - 1] ?? '') && fs.existsSync(arg) ? [fs.readFileSync(arg, 'utf8')] : []).join('\n')}`;
		// The run's folder with the system's separator: backslashes on Windows
		assert.ok(/facade-mcp|[\\/]framework[\\/]runs[\\/]/.test(given), `${CLI} is given framework's relay or its run's files: ${args.join(' ')}`);
		return;
	}
	const server = JSON.parse(fs.readFileSync(after(args, '--mcp-config'), 'utf8')).mcpServers.facade;
	assert.deepStrictEqual(Object.keys(server.env), ['FACADE_HOME']);
	assert.strictEqual(server.env.FACADE_HOME, process.env.FACADE_HOME);
	assert.ok(path.isAbsolute(server.command));
	assert.ok(server.args[0] === '--run-credential' && typeof server.args[1] === 'string' && server.args[1].length > 0,
		'framework wrote the actual run credential into the private MCP configuration');
	assert.ok(!args.includes('--plugin-dir'), 'framework launches without the Facade Extension skill plugin');
	assert.strictEqual(after(args, '--allowedTools'), 'mcp__facade', "Facade Extension's own tools never ask for approval (START-20, START-25)");
}

/** How a creation prompt goes in for this CLI: natively, the option before it, or after startup for Antigravity. */
/** The reader of each built-in's input, as the diagnostics report names it. */

/** The Facade Framework address goes back into tool calls. */
const discover = (): Step => ({ tool: 'list_agents', arguments: {} });
const startChild = (name: string, prompt: string): Step => ({ tool: 'start_agent', arguments: { name, cli: CLI, prompt }, save: { child: 'data.id' } });
/** The alias the fake CLI uses for evidence about the child. */
const childOf = (started: { data: { id?: string; agent_id?: string } }): string => fakeAlias(started.data.id!);

const EIGHT = [ 'start_agent', 'list_agents', 'stop_agent', 'send_message', 'read_messages', 'read_screen', 'type_text', 'press_keys'];

// A custom CLI starts exactly as configured and has no MCP injection; its launch is checked by journey.it.ts.
(!PEER && BUILT_INS.some(builtIn => builtIn.id === CLI) ? suite : suite.skip)(`Journey: ${CLI} uses its Facade Framework tools in this window (J10, M02, M03, M07, M15, M17)`, () => {
	suiteSetup(async () => {
		await vscode.extensions.getExtension('facade.facadecode')!.activate();
		await until('the panel state', async () => (await state())?.loading === false ? true : undefined);
	});

	test('two helpers appear in their creator\'s workspace and reply through MCP', async function () {

		this.timeout(120_000);
		const { card, alias, address } = await personAgent();
		observeAcceptanceImplementation(this, card);
		assertTools(alias);
		const lines = linesOf(alias);
		const initialize = lines.find(line => line.step === 'initialize')?.answer?.result;
		assert.strictEqual(initialize?.serverInfo?.name, 'facade');
		assert.deepStrictEqual(lines.find(line => line.step === 'tools/list')?.answer?.result?.tools?.map(tool => tool.name), EIGHT);
		const terminalNames = () => vscode.window.tabGroups.all.flatMap(group => group.tabs)
			.filter(tab => tab.input instanceof vscode.TabInputTerminal).map(tab => unspun(tab.label));
		await until('the creator’s terminal tab', () => terminalNames().includes(card.name) || undefined);
		const helpers = [
			{ name: 'Reviewer', prompt: 'Review the README.', reply: 'I reviewed the README.' },
			{ name: 'Verifier', prompt: 'Verify the test setup.', reply: 'I verified the test setup.' }
		];
		const folder = vscode.workspace.workspaceFolders![0].uri.fsPath;
		const machine = card.runId.split('/')[0];
		const started = await script(alias, [
			...helpers.map(({ name, prompt }) => ({ tool: 'start_agent', arguments: { name, cli: CLI, folder, prompt } })),
			{ tool: 'list_agents', arguments: {} }
		]);
		const publicList = started.content('list_agents');
		assert.ok(publicList?.data.agents.some((agent: { id: string }) => agent.id === address), 'the actual relay reaches its own active Agent');
		const references = helpers.map((helper, index) => {
			const result = started.content('start_agent', index);
			assert.strictEqual(result?.status, 'success', JSON.stringify(result));
			assert.strictEqual(result.data.machine_id, machine);
			assert.strictEqual(normalizeDriveLetter(result.data.folder), normalizeDriveLetter(folder));
			const child = result.data.id as string;
			return { ...helper, address: child, alias: fakeAlias(child) };
		});
		assert.strictEqual(new Set(references.map(helper => helper.address)).size, references.length);
		for (const helper of references) {
			assert.strictEqual(publicList.data.agents.filter((agent: { name: string; id: string }) =>
				agent.name === helper.name && agent.id === helper.address).length, 1);
		}
		await until('both helper cards', async () => {
			const cards = (await state()).cards;
			return references.every(helper => cards.some(each => each.name === helper.name)) || undefined;
		});
		const openTabs = terminalNames();
		assert.ok(openTabs.includes(card.name), 'the creator’s terminal stays open');
		assert.ok(references.every(helper => !openTabs.includes(helper.name)), `helpers add cards without opening terminals: ${openTabs.join(', ')}`);
		for (const child of references) {
			const original = await until(`${child.name} to accept its first task`, () =>
				received(child.alias).find(text => text.endsWith(child.prompt)));
			assert.strictEqual(normalizeDriveLetter(argsOf(child.alias).cwd), normalizeDriveLetter(folder));
			const id = /^📨 Message (m\d+) from /u.exec(original.split('\n')[0])?.[1];
			assert.ok(id && original.includes(address), original);
			const sent = await script(child.alias, [{ tool: 'send_message', arguments: { to: address, text: child.reply, reply_to: id } }]);
			const receipt = sent.content('send_message');
			await expectSent(receipt, alias, address);
			const returned = /^(m\d+)@([^@\s]+)$/u.exec(receipt.data.id);
			assert.ok(returned, JSON.stringify(receipt));
			const [, replyId, machine] = returned;
			assert.strictEqual(machine, address.split('@')[1], JSON.stringify(receipt));
			const reply = await until(`${child.name}'s reply at the parent terminal`, () =>
				received(alias).find(text => text.endsWith(child.reply + ' ')));
			assert.strictEqual(reply, `📨 Message ${replyId} from ${child.name} (${child.address}) · in reply to ${id}\n${child.reply} `);
		}
		const [reviewer, verifier] = references;
		const typed = 'typed by its creator 中文 🚀';
		const ran = await script(alias, [
			{ tool: 'read_screen', arguments: { agent: reviewer.address }, until: reviewer.prompt },
			{ tool: 'read_screen', arguments: { agent: verifier.address }, until: verifier.prompt },
			{ tool: 'type_text', arguments: { agent: reviewer.address, text: typed, enter: false } },
			{ tool: 'read_screen', arguments: { agent: reviewer.address }, until: typed },
			{ tool: 'press_keys', arguments: { agent: reviewer.address, keys: ['Ctrl+U'] } },
			{ tool: 'read_screen', arguments: { agent: reviewer.address }, until: reviewer.prompt, untilAbsent: 'typed by its creator' }
		]);
		for (const [index, helper] of references.entries()) {
			const screen = ran.content('read_screen', index);
			assert.strictEqual(screen?.status, 'success', JSON.stringify(screen));
			assert.deepStrictEqual([screen.data.address, screen.data.agent_id], [helper.address, helper.address.split('@')[0]]);
			assert.ok(screen.data.text.includes(helper.prompt), 'the intended helper\'s prompt is returned inline');
		}
		assert.strictEqual(ran.content('type_text')?.status, 'success', JSON.stringify(ran.content('type_text')));
		assert.ok(ran.content('read_screen', 2)?.data.text.includes(typed), 'direct text is a draft in its box');
		assert.strictEqual(terminalInputOf(reviewer.alias).split(typed).length - 1, 1, 'the intended process received the exact Unicode text once');
		assert.ok(!terminalInputOf(verifier.alias).includes(typed), 'the second helper received none of the typed text');
		assert.ok(!received(reviewer.alias).some(text => text.includes(typed)), 'the typed text was never submitted');
		assert.strictEqual(ran.content('press_keys')?.status, 'success', JSON.stringify(ran.content('press_keys')));
		assert.ok(!JSON.stringify(ran.content('read_screen', 3)).includes('typed by its creator'), 'Ctrl+U cleared it');
		const stopped = await script(alias, references.map(child => ({ tool: 'stop_agent', arguments: { agent: child.address } })));
		references.forEach((_, index) => assert.strictEqual(stopped.content('stop_agent', index)?.status, 'success'));
		const input = terminalInputOf(alias);
		for (const helper of references) {
			assert.strictEqual(input.split(helper.reply).length - 1, 1, 'each reply was pasted once at the creator');
			assert.strictEqual(received(alias).filter(text => text.endsWith(helper.reply + ' ')).length, 1,
				'each matching reply was submitted once to the creator');
		}
		assert.ok(card.runId);
		await vscode.commands.executeCommand('facade.stopAgent', { run_id: card.runId }).then(undefined, () => undefined);
	});

	// MCP-15, PICK-47
	test('keeps an accepted Facade Framework MCP send through late relay cancellation and reads it once', async function () {
		if (CLI !== 'claude') { this.skip(); }
		this.timeout(120_000);
		const sender = await personAgent();
		const agents = [sender];
		try {
			observeAcceptanceImplementation(this, sender.card);
			assertTools(sender.alias);
			const recipient = await personAgent();
			agents.push(recipient);
			assertTools(recipient.alias);
			const inbox = async (args = {}): Promise<InboxMessage[]> => {
				const result = (await script(recipient.alias, [{ tool: 'read_messages', arguments: args }])).content('read_messages');
				assert.strictEqual(result?.status, 'success', JSON.stringify(result));
				return result.data.messages;
			};
			// With no box stored, a message writes its symbol once to find the box and takes it back from beside text; a box stored by
			// a delivery holds a message without a byte while it shows text. A first message stores the box (MSG-29, MSG-33, MSG-35)
			const first = 'Before the draft';
			const stored = (await script(sender.alias, [
				{ tool: 'send_message', arguments: { to: recipient.address, text: first } },
			])).content('send_message');
			await expectSent(stored, recipient.alias, recipient.address);
			await expectSubmitted(recipient.alias, first);
			await until('the first message to be recorded as delivered', async () =>
				(await inbox({ last: 10 })).some(message => message.text === first) || undefined);
			const taken = received(recipient.alias);
			const draft = 'Held Facade Framework MCP draft';
			const pasted = await script(sender.alias, [
				{ tool: 'type_text', arguments: { agent: recipient.address, text: draft, enter: false } },
			]);
			assert.strictEqual(pasted.content('type_text')?.status, 'success');
			const inspect = async () => (await frameworkCall(process.env.FACADE_HOME!, 'agent.inspect', { target: recipient.address })).input;
			await until('the Facade Framework to recognize the recipient draft', async () => (await inspect()).state === 'draft' || undefined, 10_000);
			const rawBytes = () => fs.readFileSync(`${RECORD}.bytes.${recipient.alias}`);
			const before = rawBytes();
			assert.ok(before.includes(draft), 'the recipient CLI received the controlled draft');
			assert.deepStrictEqual(received(recipient.alias), taken, 'the draft has never been submitted');

			const text = 'Take this message from the inbox before clearing the draft';
			const call = (await script(sender.alias, [
				{ tool: 'send_message', arguments: { to: recipient.address, text }, cancelAfterReply: true },
			])).recorded('send_message');
			assert.ok(call?.cancellation, 'the relay answered a ping after cancellation of the completed call');
			const { requestId, relay } = call.cancellation;
			assert.match(relay, /^facade-mcp(?:\.exe)?$/u);
			assert.ok(Number.isSafeInteger(requestId) && requestId > 0);
			const receipt = call.answer?.result?.structuredContent;
			await expectSent(receipt, recipient.alias, recipient.address);
			assert.strictEqual(receipt.data.delivery, 'waiting_in_inbox', JSON.stringify(receipt));
			assert.match(receipt.data.id, /^m\d+@\S+$/u);
			const id = receipt.data.id.split('@')[0];
			assert.deepStrictEqual((await inbox()).map(message => [message.id, message.from, message.text]), [[id, sender.address, text]]);
			assert.deepStrictEqual(await inbox(), [], 'the accepted message was read once');
			assert.deepStrictEqual(rawBytes(), before, 'no bytes reached the recipient during cancellation or the read');
			assert.deepStrictEqual(received(recipient.alias), taken, 'nothing was submitted over the held draft');
			assert.strictEqual((await inspect()).state, 'draft');

			const cleared = await script(sender.alias, [
				{ tool: 'press_keys', arguments: { agent: recipient.address, keys: ['Ctrl+U'] } },
				{ tool: 'read_screen', arguments: { agent: recipient.address }, untilAbsent: draft },
			]);
			assert.strictEqual(cleared.content('press_keys')?.status, 'success');
			const screen = cleared.content('read_screen');
			assert.strictEqual(screen?.status, 'success');
			assert.ok(!screen.data.text.includes(draft), 'the draft cleared');
			assert.deepStrictEqual(rawBytes(), Buffer.concat([before, Buffer.from([0x15])]), 'only the clear key reached the recipient');
			const followUp = 'One delivery after relay cancellation';
			const delivered = (await script(sender.alias, [
				{ tool: 'send_message', arguments: { to: recipient.address, text: followUp } },
			])).content('send_message');
			await expectSent(delivered, recipient.alias, recipient.address);
			// The box shows no text again, so the next message goes in when 2.5 seconds have passed since the clear key (MSG-29, MSG-33, MSG-39)
			await expectSubmitted(recipient.alias, followUp);
			assert.strictEqual(received(recipient.alias).length, taken.length + 1);
			// The CLI has the message at Enter; a frame read after Enter that shows the box without it confirms the delivery (MSG-35)
			await until('the follow-up to be recorded as delivered', async () =>
				(await inbox({ last: 10 })).some(message => message.text === followUp) || undefined);
			assert.ok(!rawBytes().includes(text), 'clearing the draft did not paste the message already read');
			assert.deepStrictEqual((await inbox({ last: 10 })).map(message => message.text), [first, text, followUp]);
			console.log('Facade Framework MCP late cancellation ' + JSON.stringify({ relay, requestId, id,
				recipient: recipient.address, cancelledMessagePastes: 0, inboxReads: 1, followUpSubmissions: 1 }));
		} finally {
			for (const { card } of agents.reverse()) {
				await vscode.commands.executeCommand('facade.stopAgent', { run_id: card.runId });
			}
		}
	});

	test('messages: submits an accepted send once and reports background failures for drafts and unknown input', async function () {
		this.timeout(180_000);
		const { card, alias } = await personAgent();
		observeAcceptanceImplementation(this, card);
		const first = await script(alias, [
			discover(),
			startChild('Listener', 'Wait for my messages.'),
			{ tool: 'read_screen', arguments: { agent: '$child' }, until: 'Wait for my messages.', wait: 30_000 }
		]);
		const started = first.content('start_agent');
		assert.strictEqual(started?.status, 'success', JSON.stringify(started));
		const childAlias = childOf(started);
		const target = started.data.id as string;

		const greeting = 'Hello from your creator.\nTwo lines, one message.';
		const sent = (await script(alias, [
			{ tool: 'send_message', arguments: { to: '$child', text: greeting } },
		])).content('send_message');
		await expectSent(sent, childAlias, target);
		await expectSubmitted(childAlias, greeting);
		const rawBytes = () => fs.readFileSync(`${RECORD}.bytes.${childAlias}`);

		/** How a message to the listener ended: 'delivered', or the failure notice its sender got. */
		const settled = async (id: string, text: string): Promise<string> => {
			const heading = `Message ${id} to ${target} failed.`;
			return await until(`${text} to settle`, async () => {
				const mine = (await script(alias, [{ tool: 'read_messages', arguments: { last: 10 } }])).content('read_messages');
				const failed = (mine?.data.messages as InboxMessage[]).find(message => message.from === 'facade' && message.text.startsWith(heading));
				if (failed) { return failed.text; }
				const theirs = (await script(childAlias, [{ tool: 'read_messages', arguments: { last: 10 } }])).content('read_messages');
				return (theirs?.data.messages as InboxMessage[]).some(message => message.text === text) ? 'delivered' : undefined;
			});
		};
		// The first message finds the box by its symbol, and a frame that shows the box without it confirms it (MSG-33, MSG-35)
		assert.strictEqual(await settled(sent.data.id, greeting), 'delivered');

		// Text in the box holds a message: nothing is typed into it or erased, the text stays, and at the deadline the sender hears of the
		// draft and the message is withdrawn (MSG-29, MSG-54)
		const empty = rawBytes();
		const drafted = await script(alias, [
			{ tool: 'read_screen', arguments: { agent: '$child' }, until: 'Two lines, one message.' },
			{ tool: 'type_text', arguments: { agent: '$child', text: 'half-written' } },
			{ tool: 'read_screen', arguments: { agent: '$child' }, until: 'half-written' },
		]);
		assert.ok(drafted.content('read_screen')?.data.text.includes('Two lines, one message.'));
		assert.strictEqual(drafted.content('type_text')?.status, 'success');
		const inspectInput = async () => (await frameworkCall(process.env.FACADE_HOME!, 'agent.inspect', { target })).input;
		await until('Framework to recognize the listener’s draft', async () => (await inspectInput()).state === 'draft' || undefined, 10_000);
		const before = rawBytes();
		assert.deepStrictEqual(before, Buffer.concat([empty, Buffer.from(`\x1b[200~half-written\x1b[201~${burstEnd()}`)]), 'the listener received only the controlled draft');
		const submitted = received(childAlias);
		const sending = await script(alias, [
			{ tool: 'send_message', arguments: { to: '$child', text: 'Blocked message.' } },
			{ tool: 'send_message', arguments: { to: '#human', text: 'Please look at this.' } },
		]);
		const held = sending.content('send_message');
		await expectSent(held, childAlias, target);
		assert.strictEqual(held.data.delivery, 'waiting_in_inbox', JSON.stringify(held));
		const human = sending.content('send_message', 1);
		assert.strictEqual(human?.status, 'failure', JSON.stringify(human));
		assert.strictEqual(human?.data?.window_delivery, undefined);
		const notice = await failedDelivery(alias, target, held.data.id);
		// The deadline can win before the typist reports the blocking state (MSG-19).
		assert.match(notice, /Facade Framework does not overwrite drafts|the delivery deadline passed before/);
		assert.ok(notice.includes('No message text was entered. The submission key was not pressed. Facade Framework withdrew the message.'), notice);
		assert.deepStrictEqual(rawBytes(), before, 'no terminal bytes reached the listener during the blocked send');
		assert.deepStrictEqual(received(childAlias), submitted, 'neither the text nor the message was submitted');
		const kept = await script(alias, [{ tool: 'read_screen', arguments: { agent: '$child' } }]);
		assert.ok(kept.content('read_screen')?.data.text.includes('half-written'), 'the text stays in the box');
		assert.strictEqual((await inspectInput()).state, 'draft', 'Facade Framework still sees the text');

		const cleared = await script(alias, [
			{ tool: 'press_keys', arguments: { agent: '$child', keys: ['Ctrl+U'] } },
			{ tool: 'read_screen', arguments: { agent: '$child' }, untilAbsent: 'half-written' },
		]);
		assert.strictEqual(cleared.content('press_keys')?.status, 'success');
		const screenAfterClear = cleared.content('read_screen');
		assert.strictEqual(screenAfterClear?.status, 'success', JSON.stringify(screenAfterClear));
		assert.ok(!screenAfterClear.data.text.includes('half-written'), 'the text cleared');

		// Once the box shows no text, the next message goes in when 2.5 seconds have passed since the last key, and a frame read after Enter
		// that shows the box without it confirms the delivery (MSG-29, MSG-33, MSG-35)
		const between = 'Message after the draft.';
		const afterDraft = (await script(alias, [{ tool: 'send_message', arguments: { to: '$child', text: between } }])).content('send_message');
		await expectSent(afterDraft, childAlias, target);
		await expectSubmitted(childAlias, between);
		assert.strictEqual(await settled(afterDraft.data.id, between), 'delivered');
		const alone = received(childAlias);
		assert.strictEqual(alone.length, submitted.length + 1);

		// On a screen without the stored box, the message writes its first symbol once to find the box. One that never shows is not written
		// again or taken back, and the message fails as partly written, without Enter (MSG-33, MSG-34, MSG-37)
		const symbol = Buffer.from('\x1b[200~📨\x1b[201~');
		const afterSymbol = Buffer.concat([rawBytes(), symbol]);
		const quirks = `${RECORD}.quirks.${childAlias}`;
		fs.writeFileSync(quirks, JSON.stringify({ garble: true }));
		try {
			const third = (await script(alias, [
				{ tool: 'read_screen', arguments: { agent: '$child' }, until: 'Still loading the workspace', wait: 10_000 },
				{ tool: 'send_message', arguments: { to: '$child', text: 'Third message.' } },
			])).content('send_message');
			await expectSent(third, childAlias, target);
			const unplaced = await failedDelivery(alias, target, third.data.id);
			assert.ok(unplaced.includes('was not confirmed before the deadline'), unplaced);
			assert.ok(unplaced.includes('Only part of the message was entered. The submission key was not pressed. Check the recipient\'s terminal before resending.'), unplaced);
		} finally {
			fs.rmSync(quirks, { force: true });
		}
		assert.deepStrictEqual(rawBytes(), afterSymbol, 'only one first symbol reached the listener on the unknown screen');
		assert.deepStrictEqual(received(childAlias), alone, 'the third message was never submitted');
		const inbox = (await script(childAlias, [{ tool: 'read_messages', arguments: { last: 10 } }])).content('read_messages');
		assert.strictEqual(inbox?.status, 'success', JSON.stringify(inbox));
		const texts = (inbox.data.messages as InboxMessage[]).map(message => message.text);
		assert.ok(texts.includes(greeting) && texts.includes(between), 'the listener’s history contains the delivered messages');
		assert.ok(!texts.includes('Blocked message.'), 'the withdrawn message is absent from the listener’s history');
		assert.ok(!texts.includes('Third message.'), 'a message that was not delivered is absent from the listener’s history');
		console.log(`      Framework ${CLI} draft and unknown input: linked failure notices, zero bytes behind text in the box, which stays, only the first symbol on an unknown screen`);
		const stopped = await script(alias, [{ tool: 'stop_agent', arguments: { agent: '$child' } }]);
		assert.strictEqual(stopped.content('stop_agent')?.status, 'success');
		await vscode.commands.executeCommand('facade.stopAgent', { run_id: card.runId });
	});

	test('a slow submission is pasted once and a missed Enter is reported, never repeated (MSG-35, MSG-37)', async function () {
		this.timeout(120_000);
		const { card, alias } = await personAgent();
		observeAcceptanceImplementation(this, card);
		const first = await script(alias, [
			discover(),
			startChild('Slow', 'Wait for my messages.'),
			{ tool: 'read_screen', arguments: { agent: '$child' }, until: 'Wait for my messages.', wait: 30_000 }
		]);
		const started = first.content('start_agent');
		const childAlias = childOf(started);
		const quirks = `${RECORD}.quirks.${childAlias}`;
		const input = () => terminalInputOf(childAlias);
		const deliveries = [[{ slowMs: 4_500 }, 'Taken slowly.'], [{ swallow: 1 }, 'Enter missed once.']] as const;
		for (const [quirk, text] of deliveries) {
			const before = input().length;
			fs.writeFileSync(quirks, JSON.stringify(quirk));
			try {
				const sent = (await script(alias, [{ tool: 'send_message', arguments: { to: '$child', text } }])).content('send_message');
				await expectSent(sent, childAlias, started.data.id);
				const missed = 'swallow' in quirk;
				if (missed) {
					const notice = await failedDelivery(alias, started.data.id, sent.data.id);
					assert.ok(notice.includes('The full message was entered. The submission key was pressed.'), notice);
					assert.match(notice, /could not confirm that the message was submitted/);
				} else {
					await expectSubmitted(childAlias, text);
				}
				const writes = input().slice(before);
				assert.strictEqual(writes.split(text).length - 1, 1, 'the message was pasted once');
				const afterText = writes.slice(writes.indexOf(text) + text.length);
				assert.strictEqual((afterText.match(/[\r\n]/gu) ?? []).length, 1, 'the paste got one Enter and no retry');
				if (missed) {
					const screen = (await script(alias, [{ tool: 'read_screen', arguments: { agent: '$child' } }])).content('read_screen');
					// read_screen escapes the bracket that opens the paste's placeholder
					assert.match(String(screen?.data.text), /📨\\?\[paste/iu, `the message stays in the input: ${JSON.stringify(screen)}`);
					assert.strictEqual(JSON.parse(fs.readFileSync(quirks, 'utf8')).swallow, 0, 'the CLI saw and ignored the written Enter');
				}
			} finally {
				fs.rmSync(quirks, { force: true });
			}
		}
		for (const [quirk, text] of deliveries) {
			const times = 'swallow' in quirk ? 0 : 1;
			assert.strictEqual(received(childAlias).filter(each => each.includes(text)).length, times, `${text} was submitted ${times} times`);
		}
		{
			const stopped = await script(alias, [{ tool: 'stop_agent', arguments: { agent: '$child' } }]);
			const receipt = stopped.content('stop_agent');
			if (receipt?.status !== 'success') {
				await frameworkAgentRecord(childAlias, started.data.id).catch(error => console.error(`Facade Framework MCP stop diagnostics unavailable: ${error}`));
			}
			assert.strictEqual(receipt?.status, 'success', JSON.stringify(receipt));
			assert.strictEqual(receipt?.data.outcome, 'accepted', JSON.stringify(receipt));
		}
		await vscode.commands.executeCommand('facade.stopAgent', { run_id: card.runId });
	});
});

(CLI === 'claude' && PEER ? suite : suite.skip)('Journey: an agent works with an agent of another window on this computer (J15, M01, M03, PICK-11, LIFE-29)', () => {
	suiteSetup(async () => {
		await vscode.extensions.getExtension('facade.facadecode')!.activate();
		await until('the panel state', async () => (await state())?.loading === false ? true : undefined);
	});

	test('Facade Framework starts in the other workspace folder; its creator\'s workspace counts the child under Auto as hidden, not shown', async function () {

		this.timeout(120_000);
		const { alias, card } = await personAgent();
		observeAcceptanceImplementation(this, card);
		const folder = PEER_DIR;
		assert.ok(folder && normalizeDriveLetter(folder) !== normalizeDriveLetter(vscode.workspace.workspaceFolders![0].uri.fsPath), 'the peer has a distinct folder');
		await filterAuto();
		const hiddenBefore = (await state()).hidden;
		const ran = await script(alias, [
			{ tool: 'start_agent', arguments: { name: 'Other folder helper', folder, cli: 'claude', prompt: 'Help from afar.' }, save: { child: 'data.id' } },
			{ tool: 'read_screen', arguments: { agent: '$child' }, until: 'Try a task' },
			{ tool: 'send_message', arguments: { to: '$child', text: 'Hello across windows.' } },
			{ tool: 'read_screen', arguments: { agent: '$child' }, until: 'Hello across windows.' },
			{ tool: 'list_agents', arguments: {} }
		], 90_000);
		const started = ran.content('start_agent');
		assert.strictEqual(started?.status, 'success', JSON.stringify(started));
		assert.strictEqual(normalizeDriveLetter(started.data.folder), normalizeDriveLetter(folder));
		const child = started.data.id as string;
		await expectSent(ran.content('send_message'), fakeAlias(child), child);
		await expectSubmitted(fakeAlias(child), 'Hello across windows.');
		assert.ok(JSON.stringify(ran.content('read_screen', 1)).includes('Hello across windows.'), 'its screen shows the message');
		const listed = ran.content('list_agents')?.data.agents as { id: string; name: string; folder: string }[];
		assert.deepStrictEqual(listed.filter(each => each.id === child).map(each => [each.name, normalizeDriveLetter(each.folder)]),
			[['Other folder helper', normalizeDriveLetter(folder)]]);
		const childId = fakeAlias(child).slice(1);
		// Auto shows the agents in the workspace's folders and its Pins: a child working in another folder is not one of them
		let seen: PanelState | undefined;
		const counted = await until('the creator workspace to count the child as hidden', async () => {
			seen = await state();
			return seen.hidden > hiddenBefore ? seen : undefined;
		}).catch(error => { throw new Error(`${(error as Error).message} (${hiddenBefore} before): ${JSON.stringify(seen)}`); });
		assert.ok(!counted.cards.some(each => agentNumber(each) === childId), 'the child in the other folder is not under Auto');
		assert.ok(!vscode.window.terminals.some(terminal => terminal.name === 'Other folder helper'), 'the child has no terminal view before Attach');
		const stopped = await script(alias, [{ tool: 'stop_agent', arguments: { agent: '$child' } }, { tool: 'list_agents', arguments: {} }]);
		assert.strictEqual(stopped.content('stop_agent')?.status, 'success');
		assert.strictEqual(stopped.content('stop_agent')?.data.outcome, 'accepted');
		assert.ok(!(stopped.content('list_agents')?.data.agents as { id: string }[]).some(each => each.id === child), 'the child leaves the active roster when its stop is accepted');
		await vscode.commands.executeCommand('facade.stopAgent', { run_id: card.runId });
		await until('the person\'s card to leave', async () => (await state()).cards.some(each => each.runId === card.runId) ? undefined : true);
	});
});
