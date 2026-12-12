/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import { execFile, execFileSync, type ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as net from 'net';
import * as path from 'path';
import { createInterface } from 'readline';
import { isDeepStrictEqual } from 'util';
import type { AgentInfo, DaemonHelloResult, HelloParams, HelloResult, InspectResult } from '../../base/frameworkProtocol';
import { isProcessRunning } from '../../base/system';
import type { FrameworkPin } from '../../core/ports';
import { freePort, Workbench } from './cdpInput';
import { callInFramework, frameworkCall, frameworkListens, frameworkSocket, detachedStartReference, endEditors, helloInFramework, normalizeDriveLetter, until } from './editors';
import type { AttachView, SavedPin, WindowAction, WindowAnswer, WindowReady, WindowView } from './frameworkMultiWindowDriver';
import type { RunningAgent } from './frameworkWindowDriver';

/** The workspace driver and its helpers beside the extension. */
export function multiWindowDriverFiles(): Readonly<Record<string, string>> {
	const source = (file: string) => fs.readFileSync(path.join(__dirname, file), 'utf8');
	return {
		'package.json': JSON.stringify({
			name: 'framework-multi-window-driver', publisher: 'facade-it', version: '0.0.0',
			engines: { vscode: '^1.105.0' }, activationEvents: ['onStartupFinished'], extensionKind: ['workspace'], main: './extension.js'
		}),
		'extension.js': source('frameworkMultiWindowDriver.js'),
		'frameworkWindowDriver.js': source('frameworkWindowDriver.js'),
		'resumePickerFixture.js': source('resumePickerFixture.js'),
		'editors.js': source('editors.js')
	};
}

interface WindowFiles {
	/** A path under the run's root, also writable by the workspace driver. */
	readonly prefix: string;
	read(file: string): string;
	write(file: string, text: string): void;
}

interface DrivenWindow {
	readonly ready: WindowReady;
	act<Result>(action: WindowAction): Promise<Result>;
	close(options?: { readonly waitForExit: boolean }): Promise<void>;
	workbench(): Promise<Workbench>;
}

type OpenWindow = (folder: string, profile: string, traceStartup?: boolean) => Promise<DrivenWindow>;
type StartEditor = (folder: string, profile: string, control: string, port: number) => ChildProcess;

/** Keep the host's phases even if it never publishes ready or another window fails first. */
function traceWindowStartup(files: WindowFiles, control: string, profile: string) {
	let collected = 0;
	const emit = (line: string) => console.log(`  Window startup [${profile}] ${control} ${line}`);
	const record = (phase: string, detail: object = {}): void => {
		try { emit(JSON.stringify({ at: Date.now(), phase, ...detail })); }
		catch { /* The original test outcome takes precedence over diagnostics. */ }
	};
	try { files.write(`${control}.startup-enabled`, '1'); }
	catch (error) { record('trace setup failed', { error: String(error) }); }
	return {
		record,
		collect: () => {
			try {
				const lines = files.read(`${control}.startup.jsonl`).split('\n');
				lines.pop(); // Leave an in-progress append for the next collection.
				for (const line of lines.slice(collected)) {
					emit(line);
					collected++;
				}
			} catch (error) { record('trace collection failed', { error: String(error) }); }
		}
	};
}

/** Start each window with its own profile and mailbox and reap exactly the editors the journey started. */
export async function withFrameworkWindows(files: WindowFiles, start: StartEditor, journey: (open: OpenWindow) => Promise<void>): Promise<void> {
	const editors: ChildProcess[] = [];
	const startupCollectors: (() => void)[] = [];
	let opened = 0;
	const open: OpenWindow = async (folder, profile, traceStartup) => {
		const control = `${files.prefix}-${++opened}`;
		const readyFile = `${control}.ready`;
		const trace = traceStartup ? traceWindowStartup(files, control, profile) : undefined;
		if (trace) { startupCollectors.push(trace.collect); }
		trace?.record('launch requested', { folder });
		const port = await freePort();
		const editor = start(folder, profile, control, port);
		editors.push(editor);
		let output = '';
		const capture = (chunk: unknown) => { output = (output + String(chunk)).slice(-16_000); };
		editor.stdout?.on('data', capture);
		editor.stderr?.on('data', capture);
		editor.on('error', capture);
		if (trace) {
			const args = editor.spawnargs ?? [];
			const userData = args.indexOf('--user-data-dir');
			trace.record('editor launch returned', { pid: editor.pid, port,
				userDataDirArgument: userData < 0 ? undefined : args[userData + 1] });
			editor.once('spawn', () => trace.record('editor spawned', { pid: editor.pid }));
			editor.on('error', error => trace.record('editor error', { pid: editor.pid, error: error.message }));
			editor.once('exit', (exitCode, signal) => trace.record('editor exited', { pid: editor.pid, exitCode, signal }));
		}
		const receive = async <Result>(file: string, acceptCleanExit = false): Promise<Result> => {
			try {
				const answer = await until(file, () => {
					const exited = acceptCleanExit && (editor.exitCode !== null || editor.signalCode !== null);
					const text = files.read(file);
					if (text) { return JSON.parse(text) as WindowAnswer; }
					// Remote-SSH can disconnect the workspace host before deactivate writes the close answer.
					if (exited) {
						assert.strictEqual(editor.exitCode, 0, `VS Code ${profile} did not exit cleanly`);
						return { result: true };
					}
					return undefined;
				}, 120_000);
				if (file === readyFile && trace) {
					if ('error' in answer) { trace.record('ready error received'); }
					else {
						const result = answer.result as WindowReady | undefined;
						trace.record('ready received', { hostPid: result?.hostPid, machineId: result?.machineId });
					}
				}
				if ('error' in answer) { throw new Error(answer.error); }
				return answer.result as Result;
			} catch (error) {
				try {
					console.error(`Editor output for ${profile}:\n${output}`);
					const pinRestore = files.read(`${control}.pin-restore.log`);
					if (pinRestore) { console.error(`Pin restore for ${profile}:\n${pinRestore}`); }
				} catch { /* Preserve the receive error if diagnostics cannot be read. */ }
				throw error;
			}
		};
		let ready: WindowReady;
		try {
			ready = await receive<WindowReady>(readyFile);
		} catch (error) {
			trace?.record('ready wait failed', { pid: editor.pid, exitCode: editor.exitCode, signal: editor.signalCode });
			throw error;
		} finally {
			trace?.collect();
		}
		let sent = 0;
		const act = <Result>(action: WindowAction) => {
			const request = `${control}.${++sent}`;
			const acceptCleanExit = action.kind === 'close' && editor.exitCode === null && editor.signalCode === null;
			files.write(`${request}.request`, JSON.stringify(action));
			return receive<Result>(`${request}.answer`, acceptCleanExit);
		};
		return {
			ready, act,
			workbench: () => Workbench.connect(port, path.basename(folder)),
			close: async (options) => {
				await act<boolean>({ kind: 'close', quit: options?.waitForExit });
				if (process.platform !== 'win32' && !options?.waitForExit) {
					await endEditors([editor]);
					return;
				}
				// The driver's reply comes during shutdown. Wait for VS Code to flush its profile before reopening.
				try {
					await until(`the VS Code process for ${profile} to exit`, () =>
						editor.exitCode !== null || editor.signalCode !== null || undefined, 20_000);
				} finally {
					console.log(`  VS Code ${profile} after shutdown has exit code ${editor.exitCode} and signal ${editor.signalCode ?? 'none'}`);
				}
				assert.strictEqual(editor.exitCode, 0, `VS Code ${profile} did not exit cleanly`);
			}
		};
	};
	try {
		await journey(open);
	} finally {
		for (const collect of startupCollectors) { collect(); }
		try { await endEditors(editors); }
		finally {
			for (const collect of startupCollectors) { collect(); }
		}
	}
}

async function expectListed(window: DrivenWindow, id: string): Promise<void> {
	await until(`${id}'s running card with no terminal in ${window.ready.folder}`, async () => {
		const { cards, terminals } = await window.act<WindowView>({ kind: 'snapshot' });
		return terminals === 0 && cards.some(card => card.id === id && !card.pinned && card.column === null) || undefined;
	});
}

/** A running agent of another workspace: no card under Auto, counted as hidden, with `terminals` tabs open (PICK-11). */
async function expectHidden(window: DrivenWindow, id: string, terminals: number): Promise<void> {
	let last: WindowView | undefined;
	await until(`${id} hidden in ${window.ready.folder} with ${terminals} terminal tabs`, async () => {
		last = await window.act<WindowView>({ kind: 'snapshot' });
		return !last.cards.some(card => card.id === id) && last.hidden >= 1 && last.terminals === terminals || undefined;
	}).catch(error => { throw new Error(`${(error as Error).message}: ${JSON.stringify(last)}`); });
}

async function expectAgent(window: DrivenWindow, id: string, pinned: boolean): Promise<void> {
	let last: WindowView | undefined;
	try {
		await until(`${id}'s ${pinned ? 'pinned ' : ''}card and terminal in ${window.ready.folder}`, async () => {
			last = await window.act<WindowView>({ kind: 'snapshot' });
			const { cards, terminals } = last;
			return cards.length === 1 && cards[0].id === id && cards[0].pinned === pinned && cards[0].column !== null
				&& terminals === 1 || undefined;
		});
	} catch (error) {
		console.error(`Last window state in ${window.ready.folder}:`, JSON.stringify(last));
		throw error;
	}
}

/** An expired agent with a missing session, stopped from the command line with its Pin kept, and an agent whose Pin the person's Stop removed, on the same real reopen. */
export async function missingSessionUnpin(open: OpenWindow, folder: string, env: NodeJS.ProcessEnv): Promise<void> {
	const home = env.FACADE_HOME!;
	const first = await open(folder, 'pins');
	assert.strictEqual(normalizeDriveLetter(first.ready.home), normalizeDriveLetter(home));
	assert.ok(first.ready.machineId && first.ready.remote === null, 'the local window observed the real Facade Framework machine');
	const missing = await first.act<RunningAgent>({ kind: 'start' });
	const unpinned = await first.act<RunningAgent>({ kind: 'start' });
	assert.notStrictEqual(missing.session, unpinned.session);
	const transcript = (agent: RunningAgent) =>
		path.join(env.CLAUDE_CONFIG_DIR!, 'projects', agent.cwd.replace(/[^A-Za-z0-9]/g, '-'), `${agent.session}.jsonl`);
	const validSession = fs.readFileSync(transcript(unpinned), 'utf8');
	assert.ok(fs.existsSync(transcript(missing)));
	await first.act({ kind: 'pin', agent: missing.id });
	await first.act({ kind: 'pin', agent: unpinned.id });
	const { file, pin } = await first.act<SavedPin>({ kind: 'saved-pin', agent: missing.id });
	assert.deepStrictEqual([pin.machine_id, pin.conversation.sessionId], [first.ready.machineId, missing.session]);
	const pins = () => (JSON.parse(fs.readFileSync(file, 'utf8')) as { pins: FrameworkPin[] }).pins.map(each => each.agent).sort();
	assert.deepStrictEqual(pins(), [missing.id, unpinned.id].sort());
	// A stop from the command line keeps the Pin; the person's Stop removes it (AGENT-13, AGENT-21)
	await first.act({ kind: 'shell-stop', agent: missing.id });
	await first.act({ kind: 'stop', agent: unpinned.id });
	assert.deepStrictEqual(pins(), [missing.id], 'only the Pin of the agent stopped from the command line remains on disk before reopening');
	await first.close();
	await until('the isolated Facade Framework daemon to idle out before aging the fixture', () => !frameworkListens(home) || undefined, 45_000);

	// Change only the stopped fixture's timestamp while its own daemon is down. Facade Framework writes the expiry record on startup.
	const { DatabaseSync } = await import('node:sqlite');
	const db = new DatabaseSync(path.join(home, 'framework', 'facade.db'));
	try {
		const aged = db.prepare('UPDATE agents SET exit_at = ? WHERE agent_id = ? AND session = ? AND pid = ? AND exit_at IS NOT NULL')
			.run(new Date(Date.now() - 31 * 24 * 60 * 60 * 1000).toISOString(), missing.id, missing.session, missing.pid);
		assert.strictEqual(aged.changes, 1);
	} finally {
		db.close();
	}
	fs.unlinkSync(transcript(missing));

	const recordDir = path.dirname(env.FACADE_IT_RECORD!);
	const prefix = path.basename(env.FACADE_IT_RECORD!) + '.starts.#';
	const launches = () => Object.fromEntries(fs.readdirSync(recordDir).filter(name => name.startsWith(prefix)).map(name => {
		const pidList = fs.readFileSync(path.join(recordDir, name), 'utf8').trim();
		return [name.slice(prefix.length), pidList.split(/\r?\n/u).map(Number)];
	}));
	const original = { [missing.id]: [missing.pid], [unpinned.id]: [unpinned.pid] };
	assert.deepStrictEqual(launches(), original);

	const reopened = await open(folder, 'pins');
	assert.strictEqual(reopened.ready.machineId, first.ready.machineId);
	const removed = await callInFramework(home, 'agent.inspect', { target: { machine_id: pin.machine_id, agent_id: missing.id } });
	assert.ok('error' in removed, JSON.stringify(removed));
	assert.deepStrictEqual([removed.error.data.reason, removed.error.data.details?.record_removal], ['not_found', 'expired']);
	const notice = `Facade Code unpinned ${pin.name} because its saved session is no longer available. Start a new agent.`;
	const workbench = await reopened.workbench();
	try {
		await reopened.act({ kind: 'show-notifications' });
		const containsNotice = `Array.from(document.querySelectorAll('.notification-list-item-message'))
			.some(node => node.textContent?.trim() === ${JSON.stringify(notice)})`;
		await until('the missing-session notice in the real workbench', async () =>
			await workbench.cdp.evaluate<boolean>(containsNotice) || undefined);
	} finally {
		workbench.cdp.close();
	}
	assert.deepStrictEqual(pins(), [], 'the confirmed-missing session clears its Pin');
	const view = await reopened.act<WindowView>({ kind: 'snapshot' });
	assert.deepStrictEqual(view.cards, [], 'an ended agent has no card');
	assert.strictEqual(view.terminals, 0);
	const { agent } = await reopened.act<InspectResult>({ kind: 'inspect', agent: unpinned.id });
	assert.deepStrictEqual([agent.process, agent.session], ['ended', unpinned.session]);
	assert.strictEqual(fs.readFileSync(transcript(unpinned), 'utf8'), validSession, 'the session whose Pin the person\'s Stop removed remains available');
	assert.deepStrictEqual((await frameworkCall(home, 'agent.list', {})).agents, []);
	await reopened.close();
	assert.deepStrictEqual(launches(), original, 'neither the missing session nor the one the person stopped launched');
	console.log('  ✔ Missing session removed its Pin and showed the workbench notice. The person\'s Stop prevented a second launch. ' +
		JSON.stringify({ home, expired: missing.id, unpinned: unpinned.id, notice, launches: original }));
}

/** A Facade Framework startup refusal reports the cause and leaves every launch unavailable. */
export async function activationFailure(open: OpenWindow, folder: string, env: NodeJS.ProcessEnv, faultProgram: string): Promise<void> {
	const home = env.FACADE_HOME!;
	const record = env.FACADE_IT_RECORD!;
	const window = await open(folder, 'fault');
	assert.strictEqual(normalizeDriveLetter(window.ready.home), normalizeDriveLetter(home));
	assert.deepStrictEqual([window.ready.remote, window.ready.machineId], [null, null]);
	assert.ok(!frameworkListens(home));
	const workbench = await window.workbench();
	try {
		await window.act({ kind: 'show-notifications' });
		// WIN-17: the fixture's program path points to a folder. Depending on the OS, the spawn can report
		// a missing executable or an ordinary program failure.
		const missing = 'Facade Code is missing a required program. Please reinstall the Facade Code extension.';
		const notice = await until('the startup failure notification', async () => workbench.cdp.evaluate<{ message: string; buttons: string[] } | undefined>(
			`Array.from(document.querySelectorAll('.notification-list-item')).map(item => ({
				message: (item.querySelector('.notification-list-item-message')?.textContent ?? '').trim(),
				buttons: Array.from(item.querySelectorAll('.monaco-button')).map(button => (button.textContent ?? '').trim()).filter(Boolean)
			})).find(each => each.message === ${JSON.stringify(missing)} || each.message.startsWith('Facade Code could not start: '))`));
		if (notice.message === missing) {
			assert.deepStrictEqual(notice.buttons, []);
		} else {
			assert.match(notice.message, /^Facade Code could not start: .+\. Open the Facade Code log for details\.$/u);
			assert.ok(!notice.message.includes('Could not run'), `the failed step stays in the log: ${notice.message}`);
			assert.ok(notice.buttons.includes('Show Log'), JSON.stringify(notice));
		}
		assert.ok(faultProgram, 'the extension\'s program was replaced by a folder');
	} finally {
		workbench.cdp.close();
	}
	assert.deepStrictEqual(fs.readdirSync(path.dirname(record)).filter(file => file.startsWith(`${path.basename(record)}.starts.`)), []);
	await window.close();
	console.log('  ✔ Facade Framework startup failed visibly and started no agent.');
}

/** An incompatible hello refuses activation, including the actual Facade Extension webview and commands. */
export async function incompatibleActivation(open: OpenWindow, folder: string, env: NodeJS.ProcessEnv): Promise<void> {
	const home = env.FACADE_HOME!;
	const endpoint = frameworkSocket(home);
	if (process.platform !== 'win32') { fs.mkdirSync(path.dirname(endpoint), { mode: 0o700, recursive: true }); }
	assert.ok(!frameworkListens(home), 'the fixture home has no daemon');
	const incompatible: HelloResult = {
		api_version: 999, build: 'incompatible-editor-fixture', machine_id: '98367538-470c-4f4e-8503-f2bd9b9339ba',
		pid: process.pid, agent_count: 0, ops: [], topics: []
	};
	const requests: { id: number; method: string; params: HelloParams }[] = [];
	const connections = new Set<net.Socket>();
	const failures: Error[] = [];
	const server = net.createServer(socket => {
		connections.add(socket);
		socket.on('close', () => connections.delete(socket));
		socket.on('error', error => failures.push(error));
		createInterface({ input: socket }).on('line', line => {
			try {
				const request = JSON.parse(line) as (typeof requests)[number];
				requests.push(request);
				if (request.method === 'hello') {
					socket.write(JSON.stringify({ jsonrpc: '2.0', id: request.id, result: incompatible }) + '\n');
				}
			} catch (error) {
				failures.push(error as Error);
			}
		});
	});
	const closeServer = () => {
		for (const connection of connections) { connection.destroy(); }
		return new Promise<void>((resolve, reject) => server.close(error => error ? reject(error) : resolve()));
	};
	const terminate = () => void closeServer().then(
		() => process.exit(143),
		error => { console.error(error); process.exit(1); },
	);
	process.once('SIGTERM', terminate);
	// WIN-16: Facade Framework of another version has its own words and no action
	const reason = 'Facade Code cannot connect to its background service because their versions are incompatible. Please update the Facade Code extension, then reload the window.';
	try {
		await new Promise<void>((resolve, reject) => {
			server.once('error', reject);
			server.listen(endpoint, resolve);
		});
		const window = await open(folder, 'reject');
		assert.deepStrictEqual([normalizeDriveLetter(window.ready.home), window.ready.remote, window.ready.machineId],
			[normalizeDriveLetter(home), null, null]);
		await window.act({ kind: 'show-failure-panel' });
		const workbench = await window.workbench();
		try {
			const facadeFrame = `Array.from(document.querySelectorAll('iframe.webview')).find(frame => frame.getClientRects().length
				&& getComputedStyle(frame).visibility === 'visible' && new URL(frame.src).searchParams.get('extensionId') === 'facade.facadecode')?.src`;
			const viewUrl = await until('the visible Facade Extension webview frame', () => workbench.cdp.evaluate<string | undefined>(facadeFrame));
			const target = await until('the Facade Extension webview target in this isolated workbench', async () => {
				const listed = await workbench.cdp.send<{ targetInfos: { targetId: string; type: string; url: string }[] }>('Target.getTargets');
				return listed.targetInfos.find(each => each.type === 'iframe' && each.url === viewUrl);
			});
			const { sessionId } = await workbench.cdp.send<{ sessionId: string }>('Target.attachToTarget', { targetId: target.targetId, flatten: true });
			try {
				await until('the exact activation error rendered inside the Facade Extension panel', async () => {
					const body = await workbench.cdp.evaluate<string | undefined>(
						"document.querySelector('#active-frame')?.contentDocument?.body?.innerText.trim()", sessionId);
					return body === reason ? body : undefined;
				});
			} finally {
				await workbench.cdp.send('Target.detachFromTarget', { sessionId });
			}
			await window.act({ kind: 'request-refused-agent' });
			await window.act({ kind: 'show-notifications' });
			await until('the activation error notification after New Agent', async () => {
				const notices = await workbench.cdp.evaluate<string[]>(
					"Array.from(document.querySelectorAll('.notification-list-item-message')).map(node => node.textContent?.trim() ?? '')");
				assert.ok(!notices.some(text => text.startsWith('The legacy implementation is active on ')));
				return notices.includes(reason) || undefined;
			});
		} finally {
			workbench.cdp.close();
		}
		await window.close();
		assert.deepStrictEqual(failures, []);
		assert.deepStrictEqual(requests.map(request => request.method), ['hello']);
		const offered = requests[0].params;
		assert.deepStrictEqual([offered.kind, offered.api_versions], ['ide', [1]]);
		assert.ok(fs.existsSync(path.join(home, 'framework', 'bin', process.platform === 'win32' ? 'facade.exe' : 'facade')),
			'the startup selects the launcher before the editor sends hello');
		assert.ok(!fs.existsSync(path.join(home, 'framework', 'facade.db')) && !fs.existsSync(path.join(home, 'extension', 'ptyd')));
		const record = env.FACADE_IT_RECORD!;
		assert.deepStrictEqual(fs.readdirSync(path.dirname(record)).filter(file => file.startsWith(`${path.basename(record)}.starts.`)), []);
		console.log('  ✔ The incompatible hello was refused by the real Facade Extension panel and New Agent. ' +
			JSON.stringify({ home, endpoint, offered: offered.api_versions, selected: incompatible.api_version, panel: reason,
				newAgent: 'refused', fallback: false, launches: 0 }));
	} finally {
		process.removeListener('SIGTERM', terminate);
		if (server.listening) { await closeServer(); }
	}
	assert.ok(!frameworkListens(home), 'the private endpoint was removed');
}

/** A Shell run appears in the open VS Code window and survives closing it. */
export async function shellHandoff(open: OpenWindow, folder: string, facade: string, env: NodeJS.ProcessEnv): Promise<void> {
	const run = (...args: string[]) => execFileSync(facade, args, { cwd: folder, env, encoding: 'utf8', timeout: 20_000 });
	const openHandoffWindow = (profile: string) => open(folder, profile, true);
	const home = env.FACADE_HOME!;
	const name = 'shell-ada';
	const prompt = 'Review the isolated Shell handoff';
	const branch = 'shell-handoff-worktree';
	const worktree = path.join(`${folder}.worktrees`, branch);
	const window = await openHandoffWindow('sh');
	assert.deepStrictEqual((await window.act<WindowView>({ kind: 'snapshot' })).cards, []);
	const [started, location, ...extra] = run('start', '-d', '--name', name, '--worktree', branch, 'codex', '--', prompt).trimEnd().split(/\r?\n/u);
	const address = detachedStartReference(started, name);
	assert.ok(location?.startsWith('Worktree: '));
	assert.deepStrictEqual([normalizeDriveLetter(location.slice('Worktree: '.length)), extra], [normalizeDriveLetter(worktree), []]);
	const inspect = async () => (await frameworkCall(home, 'agent.inspect', { target: address })).agent;
	const before = await inspect();
	assert.ok(before.pid && before.process === 'running');
	assert.strictEqual(before.address, address);
	assert.strictEqual(normalizeDriveLetter(fs.realpathSync(before.cwd)), normalizeDriveLetter(fs.realpathSync(worktree)));
	assert.strictEqual(execFileSync('git', ['branch', '--show-current'], { cwd: worktree, encoding: 'utf8' }).trim(), branch);
	const launchFile = `${env.FACADE_IT_RECORD}.args.#${before.reference.agent_id}`;
	const launch = await until('the Shell start argv at the fake CLI', () => fs.existsSync(launchFile)
		? JSON.parse(fs.readFileSync(launchFile, 'utf8')) as { readonly args: string[]; readonly cwd: string }
		: undefined);
	assert.strictEqual(normalizeDriveLetter(fs.realpathSync(launch.cwd)), normalizeDriveLetter(fs.realpathSync(worktree)));
	assert.deepStrictEqual(launch.args.filter(arg => arg === '--' || arg === prompt), ['--', prompt], 'the two Shell arguments each arrive once');
	assert.deepStrictEqual(launch.args.slice(-2), ['--', prompt], 'the prompt follows its separator at the end of argv');
	await expectListed(window, before.reference.agent_id);
	assert.strictEqual(await window.act<boolean>({ kind: 'window-component' }), false);
	const status = run('status');
	const settingsFile = /^Settings {2,}([^\r\n]+)$/mu.exec(status)?.[1];
	assert.ok(settingsFile, status);
	assert.strictEqual(settingsFile, (await frameworkCall(home, 'daemon.status', {})).settings_file);
	assert.ok(path.isAbsolute(settingsFile ?? ''), 'status gives the absolute settings file');
	assert.strictEqual(normalizeDriveLetter(settingsFile), normalizeDriveLetter(path.join(home, 'facade.json')));
	await window.act({ kind: 'settings-path', file: settingsFile });
	const marker = 'typed in the isolated editor';
	await window.act({ kind: 'open-shell-agent', name, address, text: marker });
	await window.close();
	const after = await inspect();
	assert.strictEqual(after.address, address);
	assert.strictEqual(after.pid, before.pid);
	assert.strictEqual(after.cwd, before.cwd);
	assert.strictEqual(after.process, 'running');

	execFileSync(process.execPath, [path.join(__dirname, 'shellAttachFixture.js'), facade, address, marker], { cwd: folder, env, timeout: 65_000 });
	assert.strictEqual((await inspect()).pid, before.pid);
	console.log('  ✔ Shell start appeared automatically and the card and Shell opened the same live terminal');

	const session = await until('the fake CLI to report its session', async () => (await inspect()).session);
	const startLog = `${env.FACADE_IT_RECORD}.starts.#${before.reference.agent_id}`;
	const starts = () => fs.readFileSync(startLog, 'utf8').trim().split(/\r?\n/u).map(Number);
	const launchPids = starts();
	const priorStarts = launchPids.length;
	// The fresh profile has never had this run's native tab.
	const pinWindow = await openHandoffWindow('sh2');
	// WIN-21: Shell owns the next stop while the pinned agent is shared by two windows.
	assert.strictEqual(await pinWindow.act({ kind: 'close-policy', value: 'none' }), 'none');
	const peerWindow = await openHandoffWindow('sh');
	const cardIn = async (window: DrivenWindow) =>
		(await window.act<WindowView>({ kind: 'snapshot' })).cards.find(card => card.name === name);
	await until('the other window to see the same workspace card', () => cardIn(peerWindow));
	await pinWindow.act({ kind: 'shell-pin', name, set: true, verifyOpen: address });
	assert.deepStrictEqual(starts(), launchPids, 'Open Terminal did not launch a second fake CLI');
	console.log('  ✔ Open Terminal attached the exact Facade Framework run with a new native tab and the original PID');
	await until('Pin to be visible in the other window', async () => (await cardIn(peerWindow))?.pinned || undefined);
	await Promise.all([pinWindow.close(), peerWindow.close()]);
	// Pin recovery groups live extension hosts. Let both hosts exit before the next opening.
	await until('both closed windows to release their extension hosts', () =>
		[pinWindow, peerWindow].every(window => !isProcessRunning(window.ready.hostPid)) || undefined);
	const livePin = await inspect();
	assert.deepStrictEqual([livePin.process, livePin.pid], ['running', before.pid], 'the pinned shell process survives both closed windows');
	run('stop', address);
	await until('the pinned agent to stop', async () => (await inspect()).process === 'ended' || undefined);
	const [restoredWindow, restoredPeer] = await Promise.all([openHandoffWindow('sh'), openHandoffWindow('sh2')]);
	const workspaces = path.join(env.FACADE_HOME!, 'extension', 'workspaces');
	const files = fs.readdirSync(workspaces).map(key => path.join(workspaces, key, 'orchestrator-workspace.json'))
		.filter(file => fs.existsSync(file));
	assert.strictEqual(files.length, 1, 'two windows use one workspace roster');
	const restoredPins = await Promise.allSettled([restoredWindow, restoredPeer].map(window => window.act({ kind: 'shell-pin', name })));
	const failure = restoredPins.find(each => each.status === 'rejected');
	if (failure) {
		const framework = await callInFramework(env.FACADE_HOME!, 'agent.inspect', { target: address }).catch(error => String(error));
		const directory = path.dirname(files[0]);
		const recovery = fs.readdirSync(directory).filter(file => file.startsWith('orchestrator-pin-restore')).map(file => {
			try { return [file, fs.readFileSync(path.join(directory, file), 'utf8')]; }
			catch (error) { return [file, String(error)]; }
		});
		console.error('Shell Pin recovery', JSON.stringify({ framework, recovery, windows: restoredPins.map(each => each.status === 'rejected' ? String(each.reason) : 'opened') }));
		throw failure.reason;
	}
	const roster = () => JSON.parse(fs.readFileSync(files[0], 'utf8')) as {
		members: readonly { machine_id: string; agent_id: string }[];
		pins: readonly { machine_id: string; agent: string }[];
	};
	const checkSavedPin = () => {
		const saved = roster();
		assert.deepStrictEqual(saved.members, [before.reference]);
		assert.strictEqual(saved.pins.length, 1, 'the workspace saves one Pin');
		assert.strictEqual(saved.pins[0].machine_id, before.reference.machine_id);
		assert.strictEqual(saved.pins[0].agent, before.reference.agent_id);
	};
	checkSavedPin();
	const restored = await inspect();
	assert.strictEqual(restored.address, address);
	assert.strictEqual(restored.process, 'running');
	assert.strictEqual(restored.session, session);
	assert.notStrictEqual(restored.pid, before.pid);
	// The fake CLI records its start once it runs, a moment after Facade Framework reports its process
	await until('the restored fake CLI to record its start', () => starts().includes(restored.pid!) || undefined);
	assert.deepStrictEqual(starts().slice(priorStarts), [restored.pid], 'reopening started the saved Pin once');
	await restoredPeer.act({ kind: 'close-shell-view', name });
	// TAB-28: closing a tab that shows its Pin mark Unpins the agent; the card stays while the agent runs.
	await until('closing the marked tab to keep the card and Unpin it', async () => {
		const peer = await restoredPeer.act<WindowView>({ kind: 'snapshot' });
		return peer.terminals === 0 && peer.cards.some(card => card.name === name && !card.pinned) || undefined;
	});
	await until('the Unpin to leave the saved roster', () => {
		const saved = roster();
		return saved.pins.length === 0 && saved.members.length === 1 || undefined;
	});
	assert.deepStrictEqual(roster().members, [before.reference]);
	assert.strictEqual((await inspect()).pid, restored.pid, 'closing the view leaves the resumed agent running');
	await restoredPeer.act({ kind: 'open-shell-agent', name, address, text: 'reopened before removal' });
	await Promise.all([restoredWindow.close(), restoredPeer.close()]);
	console.log('  ✔ Both windows shared the Pin, reopened one original session, and closing its marked tab kept the card and Unpinned it');

	const reference = before.reference;
	assert.deepStrictEqual(await frameworkCall(home, 'agent.remove', { target: reference }), { reference, address });
	const afterRemove = await openHandoffWindow('sh');
	await until('explicit removal to clear the saved workspace member and Pin', () => {
		const saved = roster();
		return saved.members.length === 0 && saved.pins.length === 0 || undefined;
	});
	assert.strictEqual(await cardIn(afterRemove), undefined);
	assert.deepStrictEqual(starts().slice(priorStarts), [restored.pid], 'an explicit removal cannot reopen the saved session');
	await afterRemove.close();
	console.log('  ✔ Explicit removal cleared the saved member and Pin on reopen');
}

/** Exercise simultaneous product viewers on the same native fake CLI. */
export async function sharedAttachJourney(open: OpenWindow, folder: string, facade: string, env: NodeJS.ProcessEnv, replacement?: string,
	expectedSession?: string): Promise<void> {
	const run = (program: string, ...args: string[]) =>
		execFileSync(program, args, { cwd: folder, env, encoding: 'utf8', timeout: 30_000 });
	const home = env.FACADE_HOME!;
	const name = 'shell-attach';
	const address = detachedStartReference(run(facade, 'start', '-d', '--name', name, 'qa-fake'), name);
	const inspect = async () => (await frameworkCall(home, 'agent.inspect', { target: address })).agent;
	const before = expectedSession ? await until('the original Facade Framework to report the exact CLI session', async () => {
		const agent = await inspect();
		return agent.session === expectedSession ? agent : undefined;
	}) : await inspect();
	assert.ok(before.pid && before.process === 'running', JSON.stringify(before));
	const window = await open(folder, 'attach');
	const marker = 'typed in the editor';
	await window.act({ kind: 'open-shell-agent', name, address, text: marker });
	if (replacement) {
		const version = (program: string) => /^facade (\d+\.\d+\.\d+(?:\+\d+\.[a-f0-9]{40})?)$/u.exec(run(program, '--version').trim())?.[1];
		const old = version(facade);
		const next = version(replacement);
		assert.ok(old && next && old !== next, 'Select two distinct Facade Framework builds.');
		const lock = (service: 'daemon' | 'keeper') =>
			JSON.parse(fs.readFileSync(path.join(home, 'framework', `${service}.lock`), 'utf8')) as { pid: number; birth: string };
		const accepted = async () => {
			const hello = await helloInFramework(home);
			assert.ok('result' in hello, JSON.stringify(hello));
			const ready = hello.result as DaemonHelloResult;
			assert.ok(ready.api_version === 1 && ready.topics.includes('attach') && ready.ops.includes('attach.resize'), JSON.stringify(hello));
			return ready;
		};
		const daemon = lock('daemon');
		const keeper = lock('keeper');
		assert.strictEqual((await accepted()).build, old);
		const retained = 'input after v1 daemon takeover';
		run(replacement, 'type', address, retained, '--enter');
		assert.strictEqual((await accepted()).build, next);
		const changed = lock('daemon');
		assert.notStrictEqual(changed.pid, daemon.pid);
		assert.notStrictEqual(changed.birth, daemon.birth);
		assert.deepStrictEqual(lock('keeper'), keeper);
		const resumed = await inspect();
		assert.deepStrictEqual([resumed.reference, resumed.session, resumed.pid], [before.reference, before.session, before.pid]);
		await window.act<AttachView>({ kind: 'shell-attach-view', text: retained });
		console.log(`  ✔ The existing VS Code Attach recovered across v1 builds ${old} → ${next}. Daemon ${JSON.stringify(daemon)} → ${JSON.stringify(changed)}, keeper ${JSON.stringify(keeper)}, CLI PID ${before.pid}, session ${before.session ?? 'unreported'}`);
	}
	await sharedShellAttach(window, folder, replacement ?? facade, env, address, marker);
	await window.close();
	const after = await inspect();
	assert.strictEqual(after.pid, before.pid);
	assert.strictEqual(after.process, 'running');
	run(replacement ?? facade, 'stop', address);
}

/** TAB-21. Real Shell and VS Code views apply a shared grid and keep their own capacity. */
async function sharedShellAttach(window: DrivenWindow, folder: string, facade: string, env: NodeJS.ProcessEnv, address: string, editorText: string): Promise<void> {
	const initial = await window.act<AttachView>({ kind: 'shell-attach-view' });
	assert.deepStrictEqual(initial.grid, initial.capacity);
	const small = { columns: Math.floor(initial.capacity.columns / 2), rows: Math.floor(initial.capacity.rows / 2) };
	assert.ok(small.columns >= 10 && small.rows >= 6, JSON.stringify(initial));
	const control = `${env.FACADE_IT_RECORD}.attach`;
	const shellText = 'typed in the Shell';
	const shell = new Promise<Error | undefined>(resolve => {
		execFile(process.execPath, [
			path.join(__dirname, 'shellAttachFixture.js'), facade, address, editorText,
			control, String(small.columns), String(small.rows), shellText
		], { cwd: folder, env, timeout: 120_000 }, (error, _out, stderr) =>
			resolve(error ? new Error(`${error.message}\n${stderr}`) : undefined));
	});
	let resized: AttachView;
	try {
		await until('the smaller Shell Attach to echo its input', () => fs.existsSync(`${control}.ready`) || undefined);
		const shared = await window.act<AttachView>({ kind: 'shell-attach-view', grid: small, text: shellText });
		assert.deepStrictEqual(shared.capacity, initial.capacity);
		resized = await window.act<AttachView>({ kind: 'shell-attach-view', grid: small, resize: true });
		assert.ok(resized.capacity.columns > small.columns && resized.capacity.rows > small.rows, JSON.stringify(resized));
	} finally {
		fs.writeFileSync(`${control}.detach`, '1');
		const failure = await shell;
		if (failure) { throw failure; }
	}
	const grown = await window.act<AttachView>({ kind: 'shell-attach-view', grid: resized.capacity });
	assert.deepStrictEqual(grown.grid, grown.capacity);
	console.log('  ✔ Shell and VS Code shared a grid, echoed live input and grew after detach');
}

interface WindowJourney {
	readonly home: string;
	readonly remote: string | null;
	readonly folder: string;
	readonly peer: string;
	readonly shared: string;
	readonly files: WindowFiles;
}

function assertSameRun(actual: RunningAgent, expected: RunningAgent, message?: string): void {
	assert.deepStrictEqual(
		{ ...actual, cwd: normalizeDriveLetter(actual.cwd) },
		{ ...expected, cwd: normalizeDriveLetter(expected.cwd) },
		message
	);
}

async function expectViews(window: DrivenWindow, agent: string, count: number): Promise<void> {
	await until(`${agent} to have ${count} terminal views`, async () =>
		(await window.act<InspectResult>({ kind: 'inspect', agent })).viewers.length === count || undefined);
}

/** Both workspaces reach the same run, open their own views and restore one process from their Pins. */
export async function frameworkMultiWindow(open: OpenWindow, journey: WindowJourney): Promise<void> {
	const { folder, peer, home, remote } = journey;
	let machineId: string | undefined;
	const start = async (place: string, profile: string) => {
		const window = await open(place, profile);
		await window.act({ kind: 'close-policy', value: 'none' });
		assert.ok(window.ready.machineId);
		machineId ??= window.ready.machineId;
		assert.deepStrictEqual({
			folder: normalizeDriveLetter(window.ready.folder), home: normalizeDriveLetter(window.ready.home),
			remote: window.ready.remote, machineId: window.ready.machineId
		}, { folder: normalizeDriveLetter(place), remote, home: normalizeDriveLetter(home), machineId });
		return window;
	};

	const first = await start(folder, 'a');
	if (journey.remote === null) {
		assert.ok(await first.act<boolean>({ kind: 'terminal-owner' }), 'the local Window Component owns this VS Code session');
	}
	const screen = 'Shared agent screen';
	const before = await first.act<RunningAgent>({ kind: 'start', screen });
	await expectAgent(first, before.id, false);
	// The other workspace's Auto leaves out an agent of this one; opening it there adds nothing (PICK-11, PICK-45)
	const other = await start(peer, 'b');
	await expectHidden(other, before.id, 0);
	assertSameRun(await other.act<RunningAgent>({ kind: 'adopt', agent: before.id }), before);
	await expectHidden(other, before.id, 1);
	await expectViews(first, before.id, 2);

	const sender = await other.act<RunningAgent>({ kind: 'start' });
	await other.act({ kind: 'send', to: before.id, text: 'Message from the other workspace' });
	await other.act({ kind: 'stop', agent: sender.id });
	// A Pin adds the agent to its workspace (PICK-11 ③)
	await first.act({ kind: 'pin', agent: before.id });
	await other.act({ kind: 'pin', agent: before.id });
	await first.close();
	await expectViews(other, before.id, 1);
	await expectAgent(other, before.id, true);
	assertSameRun(await other.act<RunningAgent>({ kind: 'running', agent: before.id, screen }), before);
	const firstBack = await start(folder, 'a');
	await expectAgent(firstBack, before.id, true);
	await expectViews(other, before.id, 2);
	assertSameRun(await firstBack.act<RunningAgent>({ kind: 'running', agent: before.id, screen }), before);
	console.log('  ✔ Both windows reach the same agent and open their own views of its process and screen');

	// A stop from the command line keeps both workspaces' Pins; the card leaves each window (AGENT-14)
	await firstBack.act({ kind: 'shell-stop', agent: before.id });
	await other.act({ kind: 'wait-for-exit', pid: before.pid });
	await until('both workspaces to drop the stopped agent\'s card and tab', async () => {
		const views = await Promise.all([firstBack, other].map(window => window.act<WindowView>({ kind: 'snapshot' })));
		return views.every(view => view.terminals === 0 && view.cards.length === 0) || undefined;
	});
	await Promise.all([firstBack.close(), other.close()]);
	const restored = await Promise.all([start(folder, 'a'), start(peer, 'b')]);
	await Promise.all(restored.map(window => expectAgent(window, before.id, true)));
	const [left, right] = await Promise.all(restored.map(window => window.act<RunningAgent>({ kind: 'running', agent: before.id })));
	assertSameRun(left, right, 'both workspaces restore the same process');
	assertSameRun({ ...left, pid: before.pid }, before, 'the resume kept the number, session and cwd');
	assert.notStrictEqual(left.pid, before.pid, 'the original process ended before the resume');
	console.log('  ✔ Both Pins restore the same stopped agent with its original session');

	if (remote === null) {
		await personStop(restored, home, left);
	} else {
		await restored[0].act({ kind: 'stop', agent: before.id });
	}
	await worktreeLifetime(restored[0], restored[1]);
	await Promise.all(restored.map(window => window.close()));
	await sameWorkspace(start, journey);
	if (remote === null) { await checkClosePolicies(open, journey); }
}

/** Close a separate editor for each policy and inspect the resulting processes through the daemon (WIN-21). */
async function checkClosePolicies(open: OpenWindow, journey: WindowJourney): Promise<void> {
	const policies = [undefined, 'workspace', 'auto', 'none'] as const;
	for (const [index, policy] of policies.entries()) {
		const scope = policy ?? 'workspaceanddescendants';
		const folder = path.join(journey.folder, 'close-' + scope);
		fs.mkdirSync(folder, { recursive: true });
		// VS Code puts its IPC socket under the profile directory, which has little room on macOS.
		const window = await open(folder, `p${index}`);
		assert.strictEqual(await window.act({ kind: 'close-policy', value: policy }), scope);
		const member = await window.act<RunningAgent>({ kind: 'start' });
		const local = await window.act<string>({ kind: 'start-for-terminal', folder, name: 'Shell in workspace' });
		const outside = await window.act<string>({ kind: 'start-for-terminal', folder: journey.peer, name: 'Shell outside workspace' });
		await window.close();
		const targets = [member.id, local, outside];
		const expected = [scope === 'none' ? 'running' : 'ended', scope === 'auto' ? 'ended' : 'running', 'running'];
		await until(`the window close policy ${scope} to stop its selected set`, async () => {
			const records = await Promise.all(targets.map(target => frameworkCall(journey.home, 'agent.inspect', { target })));
			return isDeepStrictEqual(records.map(result => result.agent.process), expected) || undefined;
		});
		await frameworkCall(journey.home, 'agent.stop', { selection: { kind: 'targets', targets: targets.filter((_, i) => expected[i] === 'running') } });
	}
}

/** Stop Agent ends a pinned agent and removes its Pin from the workspace (AGENT-13). */
async function personStop(windows: readonly DrivenWindow[], home: string, live: RunningAgent): Promise<void> {
	const source = windows[0];
	const machine = source.ready.machineId;
	assert.ok(machine);
	const workspaces = path.join(home, 'extension', 'workspaces');
	const savedPins = (id: string) => fs.readdirSync(workspaces).filter(key => {
		const file = path.join(workspaces, key, 'orchestrator-workspace.json');
		if (!fs.existsSync(file)) { return false; }
		const { pins } = JSON.parse(fs.readFileSync(file, 'utf8')) as { readonly pins: readonly FrameworkPin[] };
		return pins.some(pin => pin.machine_id === machine && pin.agent === id);
	});

	await until('both running-agent Pins to be saved', () => savedPins(live.id).length === 2 || undefined);
	await source.act({ kind: 'stop', agent: live.id });
	await source.act({ kind: 'wait-for-exit', pid: live.pid });
	await until(`${live.id}'s cards and native tabs to clear`, async () => {
		const views = await Promise.all(windows.map(window => window.act<WindowView>({ kind: 'snapshot' })));
		return views.every(view => view.cards.length === 0 && view.terminals === 0) || undefined;
	});
	// Both workspaces pinned it: the person's Stop removes the Pin of the workspace it was asked in
	await until('the person\'s Stop to remove its workspace\'s Pin', () => savedPins(live.id).length < 2 || undefined);
	const { agent } = await source.act<InspectResult>({ kind: 'inspect', agent: live.id });
	assert.deepStrictEqual([agent.process, agent.session], ['ended', live.session], 'the stopped agent keeps its record and session for Resume Agent');
	console.log('  ✔ The person\'s Stop cleared the cards, native tabs and its workspace\'s Pin, keeping the record');
}

async function worktreeLifetime(source: DrivenWindow, peer: DrivenWindow): Promise<void> {
	const branch = 'agent-in-worktree';
	const agent = await source.act<AgentInfo>({ kind: 'worktree', branch });
	const parts = agent.cwd.split(/[\\/]/u);
	assert.deepStrictEqual(parts.slice(-2), [source.ready.folder.split(/[\\/]/u).at(-1) + '.worktrees', branch]);
	await expectListed(source, agent.reference.agent_id);

	const adopted = await peer.act<RunningAgent>({ kind: 'adopt', agent: agent.reference.agent_id });
	assert.strictEqual(adopted.pid, agent.pid);
	assert.strictEqual(normalizeDriveLetter(adopted.cwd), normalizeDriveLetter(agent.cwd));
	// Windows holds the worktree directory open until the process using it exits.
	const cwdLocksWorktree = source.ready.platform === 'win32';
	if (!cwdLocksWorktree) { await source.act({ kind: 'delete-worktree', folder: agent.cwd }); }
	const kept = await peer.act<RunningAgent>({ kind: 'running', agent: agent.reference.agent_id });
	assertSameRun(kept, adopted, 'the peer holds the original worktree agent');
	await peer.act({ kind: 'stop', agent: agent.reference.agent_id });
	await peer.act({ kind: 'wait-for-exit', pid: adopted.pid });
	if (cwdLocksWorktree) { await source.act({ kind: 'delete-worktree', folder: agent.cwd }); }
	console.log('  ✔ The peer attaches to the original worktree process, and Git removes its directory');
}

async function sameWorkspace(open: OpenWindow, journey: WindowJourney): Promise<void> {
	const folder = journey.shared;
	const left = await open(folder, 'c');
	const right = await open(folder, 'd');
	// The first terminal opens in a split whose narrow grid can wrap a longer marker.
	const agentLeft = await left.act<RunningAgent>({ kind: 'start', screen: 'First window', secondGroup: true });
	const agentRight = await right.act<RunningAgent>({ kind: 'start', screen: 'Second window' });
	const pinned = [agentLeft.id, agentRight.id].sort();
	for (const [window, local] of [[left, agentLeft], [right, agentRight]] as const) {
		await until('both cards with one local terminal in each window', async () => {
			const { cards, terminals } = await window.act<WindowView>({ kind: 'snapshot' });
			return isDeepStrictEqual(cards.map(card => card.id).sort(), pinned) && terminals === 1 &&
				cards.find(card => card.id === local.id)?.column !== null || undefined;
		});
	}
	await left.act({ kind: 'pin', agent: agentLeft.id });
	await right.act({ kind: 'pin', agent: agentRight.id });
	const { file } = await right.act<SavedPin>({ kind: 'saved-pin', agent: agentRight.id });
	const saved = JSON.parse(journey.files.read(file)) as { readonly pins: FrameworkPin[] };
	const pinOrder = saved.pins.map(pin => pin.agent);
	assert.deepStrictEqual([...pinOrder].sort(), pinned, 'both Pin changes are saved in the same workspace');
	assert.ok(saved.pins.every(pin => pin.machine_id === left.ready.machineId));
	await left.act({ kind: 'filter' });

	const presentation = async (window: DrivenWindow, id: string) => {
		const snapshot = await window.act<WindowView>({ kind: 'snapshot' });
		return { column: snapshot.cards.find(each => each.id === id)?.column, filter: snapshot.filter };
	};
	const before = await Promise.all([presentation(left, agentLeft.id), presentation(right, agentRight.id)]);
	assert.deepStrictEqual(before.map(each => each.filter), ['all', 'workspace'], 'each window has its own filter');
	assert.deepStrictEqual(before.map(each => each.column), [2, 1]);

	await Promise.all([left.close({ waitForExit: true }), right.close({ waitForExit: true })]);
	const firstBack = await open(folder, 'c');
	const secondBack = await open(folder, 'd');
	for (const window of [firstBack, secondBack]) {
		await until('both Pins in the reopened workspace', async () => {
			const snapshot = await window.act<WindowView>({ kind: 'snapshot' });
			const shown = snapshot.cards.filter(card => card.pinned && card.column !== null).map(card => card.id).sort();
			return isDeepStrictEqual(shown, pinned) || undefined;
		});
	}
	const filters = await Promise.all([presentation(firstBack, agentLeft.id), presentation(secondBack, agentRight.id)]);
	assert.deepStrictEqual(filters.map(each => each.filter), before.map(each => each.filter), 'each window kept its own filter');
	await expectViews(firstBack, agentLeft.id, 2);
	await expectViews(secondBack, agentRight.id, 2);
	console.log('  ✔ Two windows persist both Pins and keep their filters separate');
}
