/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// What the integration runners share (DEV-24): the official VS Code they run, the environment they leave it, the flags of
// the editors they start themselves, the repositories they open and how they see another editor's window join the Facade Extension windows.

import * as assert from 'assert';
import { ChildProcess, execFileSync, spawnSync } from 'child_process';
import { createHash } from 'crypto';
import * as fs from 'fs';
import { createConnection } from 'net';
import * as path from 'path';
import { createInterface } from 'readline';
import type { DaemonHelloParams, DaemonHelloResult, DaemonOperations, Response } from '../../base/frameworkProtocol';

/** VS Code's fsPath lowercases the drive letter. Compare it like a path from Node or framework. */
/** The agent number of a card's full reference, `a3` of `a3@devbox` (VIEW-12): what Facade Framework and the fake CLI's records name it by. */
export function agentNumber(card: { readonly reference: string }): string {
	const [id] = card.reference.split('@');
	assert.match(id, /^a\d+$/u, `a card's reference names its agent: ${card.reference}`);
	return id;
}

export function normalizeDriveLetter(file: string): string {
	return process.platform === 'win32' ? file.replace(/^[A-Z]:/u, drive => drive.toLowerCase()) : file;
}

/** Compare an existing folder on this host by its filesystem path, independent of URI or process drive-letter spelling. */
export function localFolderIdentity(file: unknown): string | undefined {
	if (typeof file !== 'string' || !path.isAbsolute(file)) { return undefined; }
	try {
		const canonical = fs.realpathSync.native(file);
		return fs.statSync(canonical).isDirectory() ? normalizeDriveLetter(canonical) : undefined;
	} catch {
		return undefined;
	}
}

/** The official VS Code `VSCODE_EXECUTABLE` names, else macOS's standard installation where there is one. */
export function officialEditor(): string {
	const standard = '/Applications/Visual Studio Code.app/Contents/MacOS/Code';
	const executable = process.env.VSCODE_EXECUTABLE || (process.platform === 'darwin' && fs.existsSync(standard) ? standard : undefined);
	if (!executable || !path.isAbsolute(executable) || !fs.statSync(executable, { throwIfNoEntry: false })?.isFile()) {
		throw new Error('Set VSCODE_EXECUTABLE to the absolute path of an official VS Code executable, for example "/Applications/Visual Studio Code.app/Contents/MacOS/Code".');
	}
	officialProducts(executable);
	return executable;
}

/** The official VS Code only: a derived editor can load its own agent extension and share a data folder with a person's live state. */
export function officialProducts(executable: string) {
	const dir = path.dirname(executable);
	const candidates = [
		path.join(dir, '..', 'Resources', 'app', 'product.json'),
		path.join(dir, 'resources', 'app', 'product.json'),
		path.join(dir, '..', 'resources', 'app', 'product.json'),
		// Windows keeps each version in a folder of its own beside Code.exe, its archive and the installation that updates alike
		...fs.readdirSync(dir, { withFileTypes: true }).filter(entry => entry.isDirectory()).map(entry => path.join(dir, entry.name, 'resources', 'app', 'product.json'))
	];
	const files = candidates.filter(each => fs.existsSync(each));
	if (!files.length) {
		throw new Error(`Cannot find product.json beside ${executable}; refusing to run the suite in an unknown editor.`);
	}
	return files.map(file => {
		const product = JSON.parse(fs.readFileSync(file, 'utf8')) as {
			nameShort?: string; dataFolderName?: string; applicationName?: string; commit?: string
		};
		if (product.dataFolderName !== '.vscode' || product.applicationName !== 'code') {
			throw new Error(`${executable} is ${product.nameShort ?? 'not VS Code'} (data folder ${product.dataFolderName}); the suite runs only in official VS Code.`);
		}
		return { file, commit: product.commit };
	});
}

export function editorBuildCommit(executable: string, expectedVersion: string): string {
	const commits = new Set<string>();
	for (const { file, commit } of officialProducts(executable)) {
		const pkg = JSON.parse(fs.readFileSync(path.join(path.dirname(file), 'package.json'), 'utf8')) as { version?: string };
		if (pkg.version !== expectedVersion || typeof commit !== 'string' || !/^[a-f0-9]{40}$/u.test(commit)) {
			throw new Error(`Expected official VS Code ${expectedVersion}, got ${pkg.version} (${commit}).`);
		}
		commits.add(commit);
	}
	assert.strictEqual(commits.size, 1, `Conflicting VS Code build commits beside ${executable}.`);
	return [...commits][0];
}

/**
 * What test-electron gives the suite's editor, for the editors a runner starts itself: no Chromium sandbox among them, as Linux
 * refuses one to an editor unpacked outside the system (microsoft/vscode#84238), and the window then never opens.
 */
export const EDITOR_FLAGS = ['--no-sandbox', '--disable-gpu-sandbox', '--disable-updates', '--skip-welcome', '--skip-release-notes', '--disable-workspace-trust'];

/**
 * Every test editor's settings turn VS Code's built-in AI off - its chat, its agent host's Claude and Codex providers, the sessions
 * it prepares in advance and MCP - as that agent host otherwise reads the person's homes and runs the MCP servers configured there
 * (DEV-25). There is no one switch for the agent host, so the editor also gets homes of its own (editorProfile).
 */
export const NO_EDITOR_AI = {
	'chat.disableAIFeatures': true,
	'chat.agentHost.claudeAgent.enabled': false,
	'chat.agentHost.codexAgent.enabled': false,
	'chat.agentHost.experimental.prewarmSessions': false,
	'chat.agentHost.githubMcpServer.enabled': false,
	'chat.mcp.access': 'none',
	'chat.mcp.enabled': false,
	'chat.mcp.discovery.enabled': false
} as const;

/**
 * The portable root keeps VS Code's argv.json inside the test as well as the three directory arguments, and the homes VS Code's
 * built-in agent host reads - Copilot's, its cache, Codex's and Claude's - whatever the profile, so that the person's MCP servers
 * and session state never meet a test (DEV-25). HOME and USERPROFILE stay the person's: Remote-SSH reads `~/.ssh`. A
 * runner that sets one of these variables itself spreads it after this environment.
 */
export function editorProfile(root: string, name: string, extensions?: string) {
	const portable = path.join(root, name);
	const user = path.join(portable, 'user-data');
	const homes = {
		COPILOT_HOME: path.join(portable, 'copilot-home'),
		COPILOT_CACHE_HOME: path.join(portable, 'copilot-cache'),
		CODEX_HOME: path.join(portable, 'codex-home'),
		CLAUDE_CONFIG_DIR: path.join(portable, 'claude-config')
	};
	for (const folder of Object.values(homes)) {
		fs.mkdirSync(folder, { recursive: true });
	}
	return {
		user,
		args: ['--user-data-dir', user, '--extensions-dir', extensions ?? path.join(portable, 'extensions'), '--shared-data-dir', path.join(portable, 'shared-data')],
		env: { VSCODE_PORTABLE: portable, ...homes }
	};
}

/** Variables an editor, Git or a CLI session could pass on: none of them may reach the test editor. */
export function sanitizedEnvironment(): void {
	for (const name of Object.keys(process.env)) {
		if (/^(VSCODE_|CLAUDE_|CODEX_|COPILOT_|GEMINI_|ANTIGRAVITY_|MUSE_|OPENCODE_|PI_|ANTHROPIC_|OPENAI_|QWEN_|FACADE_|ELECTRON_RUN_AS_NODE$|GIT_ASKPASS$|SSH_ASKPASS$)/i.test(name) && name.toUpperCase() !== 'VSCODE_EXECUTABLE') {
			delete process.env[name];
		}
	}
}

/** A new Git repository at `folder`, with one empty commit, as a person's project is. */
export function newRepository(folder: string): void {
	fs.mkdirSync(folder, { recursive: true });
	const git = (...args: string[]) => execFileSync('git', ['-C', folder, ...args], { stdio: 'pipe' });
	git('init', '-q', '-b', 'main');
	git('-c', 'user.email=t@t', '-c', 'user.name=t', 'commit', '-q', '--allow-empty', '-m', 'first');
}

/**
 * The label of another editor's window once its window component registered it in the Facade Extension root `facade` on this computer: the
 * first that `matches`. None within `ms`.
 */
export async function registeredWindow(facade: string, matches: (label: string) => boolean, ms = 90_000): Promise<string | undefined> {
	const registry = path.join(facade, 'extension', 'network');
	const labels = () => {
		try {
			return fs.readdirSync(registry).flatMap(file => {
				try {
					const label = (JSON.parse(fs.readFileSync(path.join(registry, file), 'utf8')) as { label?: unknown }).label;
					return typeof label === 'string' ? [label] : [];
				} catch {
					return [];
				}
			});
		} catch {
			return [];
		}
	};
	const end = Date.now() + ms;
	for (;;) {
		const label = labels().find(matches);
		if (label !== undefined || Date.now() > end) {
			return label;
		}
		await new Promise(resolve => setTimeout(resolve, 500));
	}
}

/**
 * Prepare cleanup for a run's own editors, ptyds and CLIs. Build the Windows helper before starting any editor.
 */
export function testProcessCleanup(root: string): (text: string) => void {
	if (process.platform !== 'win32') {
		return text => { spawnSync('pkill', ['-TERM', '-f', text]); };
	}
	const compiler = path.join(process.env.SystemRoot ?? 'C:\\Windows', 'Microsoft.NET', 'Framework64', 'v4.0.30319', 'csc.exe');
	const source = path.resolve(__dirname, '..', '..', '..', '..', 'scripts', 'stop-test-processes.cs');
	const program = path.join(root, 'stop-test-processes.exe');
	execFileSync(compiler, ['/nologo', '/target:exe', `/out:${program}`, source], {
		stdio: ['ignore', 'inherit', 'inherit'], timeout: 30_000, windowsHide: true
	});
	return text => {
		const relative = path.relative(root, text);
		if (!path.isAbsolute(text) || path.isAbsolute(relative) || relative.split(path.sep)[0] === '..') {
			throw new Error(`Expected a cleanup path in ${root}, got ${text}.`);
		}
		// A child that inherits a pipe can keep spawnSync waiting after the helper has exited.
		const diagnostics = path.join(root, 'process-cleanup.log');
		const file = fs.openSync(diagnostics, 'w');
		try {
			const stopped = spawnSync(program, [text, String(process.pid)], { stdio: ['ignore', 'ignore', file], timeout: 20_000, windowsHide: true });
			if (stopped.status !== 0) {
				const reason = stopped.error?.message || fs.readFileSync(diagnostics, 'utf8').trim() || `Helper exited with status ${stopped.status}`;
				throw new Error(`Could not stop test processes for ${text}. ${reason}`);
			}
		} finally { fs.closeSync(file); }
	};
}

/**
 * Reap every editor this journey launched, including the application macOS keeps after its last window closes.
 * A second launch can exit after forwarding to that original process; retaining only its handle loses the application.
 * Only these owned handles receive signals. Release captured pipes too, so helpers cannot keep the test runner alive.
 */
export async function endEditors(editors: readonly ChildProcess[]): Promise<void> {
	await Promise.all(editors.map(editor => new Promise<void>((resolve, reject) => {
		const release = () => { editor.stdout?.destroy(); editor.stderr?.destroy(); };
		if (!editor.pid || editor.exitCode !== null || editor.signalCode !== null) {
			release();
			resolve();
			return;
		}
		const cleanup = () => {
			clearTimeout(force);
			clearTimeout(deadline);
			editor.removeListener('exit', exited);
			release();
		};
		const exited = () => { cleanup(); resolve(); };
		const force = setTimeout(() => editor.kill('SIGKILL'), 2_000);
		const deadline = setTimeout(() => {
			cleanup();
			reject(new Error(`The test editor process ${editor.pid} did not exit after termination.`));
		}, 4_000);
		editor.once('exit', exited);
		editor.kill('SIGTERM');
	})));
}

/** Where the suite's agent CLI is, in `root`: the program each built-in's path names, and the launchers some are installed with. */
export interface FakeClis {
	readonly fake: string;
	/** Built-ins whose path names a launcher of their own, by CLI ID. */
	readonly launchers: { readonly [cli: string]: string };
}

/**
 * The suite's agent CLI (`fakeCli.js` beside this file, run by this Node) in `root`, as each built-in is installed: elsewhere a
 * script; on Windows a `.cmd` as npm writes one for a package's script, which Facade Extension starts as that script with the Node beside it
 * (TAB-39), and Pi's installer launcher. Muse uses the same Node-backed fake; its official native `.exe` selection and
 * unknown batch-wrapper fallback are covered separately by adapter tests, without pretending a `.cmd` preserves native JSON.
 */
export function fakeClis(root: string): FakeClis {
	const script = path.join(__dirname, 'fakeCli.js');
	if (process.platform !== 'win32') {
		const fake = path.join(root, 'fake-cli');
		fs.writeFileSync(fake, `#!/bin/sh\nexec ${JSON.stringify(process.execPath)} ${JSON.stringify(script)} "$@"\n`, { mode: 0o755 });
		return { fake, launchers: {} };
	}
	const fake = path.join(root, 'fake-cli.cmd');
	fs.copyFileSync(script, path.join(root, 'fakeCli.js'));
	try {
		fs.linkSync(process.execPath, path.join(root, 'node.exe'));
	} catch {
		fs.copyFileSync(process.execPath, path.join(root, 'node.exe'));
	}
	// npm 11's shim, byte for byte but for the script's name
	fs.writeFileSync(fake, [
		'@ECHO off', 'GOTO start', ':find_dp0', 'SET dp0=%~dp0', 'EXIT /b', ':start', 'SETLOCAL', 'CALL :find_dp0', '',
		'IF EXIST "%dp0%\\node.exe" (', '  SET "_prog=%dp0%\\node.exe"', ') ELSE (', '  SET "_prog=node"', '  SET PATHEXT=%PATHEXT:;.JS;=;%', ')', '',
		'endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & "%_prog%"  "%dp0%\\fakeCli.js" %*', ''
	].join('\r\n'));
	// The `pi.cmd` of Pi's installer, started as its `pi-launcher.js` with Node.
	const piBin = path.join(root, 'pi-bin');
	fs.mkdirSync(piBin);
	const pi = path.join(piBin, 'pi.cmd');
	fs.copyFileSync(script, path.join(piBin, 'pi-launcher.js'));
	fs.writeFileSync(pi, [
		'@ECHO off', 'SETLOCAL', 'SET "node=node"', '"%node%" "%~dp0pi-launcher.js" %*', 'SET "pi_exit_code=%ERRORLEVEL%"', 'IF "%pi_exit_code%"=="9009" (',
		'  IF "%node%"=="node" (', '    "%SystemRoot%\\System32\\where.exe" /Q node', '    IF ERRORLEVEL 1 GOTO node_missing', '  ) ELSE IF NOT EXIST "%node%" GOTO node_missing', ')',
		'EXIT /B %pi_exit_code%', ':node_missing', 'ECHO Pi could not find Node.js. Install Node.js 22.19.0 or newer, or rerun the installer at https://pi.dev. 1>&2', 'EXIT /B %pi_exit_code%', ''
	].join('\r\n'));
	return { fake, launchers: { pi } };
}

/**
 * The daemon socket of Facade Framework for `home`, by the rule framework and the extension share (`host/framework/rpc.ts`'s `daemonSocketPath`):
 * on Windows a named pipe.
 */
export function frameworkSocket(home: string): string {
	const key = createHash('sha256').update(Buffer.from(home, 'utf8')).digest('hex').slice(0, 10);
	return process.platform === 'win32' ? `\\\\.\\pipe\\facade-framework-daemon-${key}`
		: path.join('/tmp', `facade-framework-${process.getuid?.() ?? 0}`, `daemon-${key}.sock`);
}

/** Whether a daemon of `home` listens: its socket is there, or on Windows its pipe is among the pipes, which listing does not connect to. */
export function frameworkListens(home: string): boolean {
	const socket = frameworkSocket(home);
	return process.platform === 'win32' ? fs.readdirSync('\\\\.\\pipe\\').includes(path.win32.basename(socket)) : fs.existsSync(socket);
}

/** Facade Framework's `facade` program in the folder `bin`, as the package carries it. */
export function frameworkProgram(bin: string): string {
	return path.join(bin, process.platform === 'win32' ? 'facade.exe' : 'facade');
}

export function detachedStartReference(stdout: string, name: string): string {
	const line = stdout.trimEnd();
	const reference = /^Started .+ \((a\d+@[^\s]+)\) in the background\.$/u.exec(line)?.[1];
	assert.ok(reference, stdout);
	assert.strictEqual(line, `Started ${name} (${reference}) in the background.`);
	return reference;
}

/** Reads the daemon's hello result as a terminal client. */
export async function helloInFramework(home: string): Promise<Response> {
	return await readFramework(home, { build: 'facade-editor-test', api_versions: [1], kind: 'terminal' });
}

export async function callInFramework(home: string, op: string, args: object): Promise<Response> {
	return await readFramework(home, { build: 'facade-editor-test', api_versions: [1], kind: 'terminal' }, { method: 'call', params: { op, args } }, 45_000);
}

export async function frameworkCall<O extends keyof DaemonOperations>(home: string, op: O, args: DaemonOperations[O]['args']): Promise<DaemonOperations[O]['result']> {
	const reply = await callInFramework(home, op, args);
	if ('error' in reply) { throw new Error(`${op}: ${JSON.stringify(reply.error)}`); }
	return reply.result as DaemonOperations[O]['result'];
}

/**
 * Every CLI Facade Framework's `program` knows, by name: what `cli.list` lists in the empty scratch home `home`, which is each of its
 * built-ins, installed on this machine or not. A test home's settings turn off every one it does not point at a fake, so no CLI
 * installed on the machine can start in a test (WIN-4). With only the six fakes' built-ins off, Framework 0.0.1 started
 * this machine's own Devin in a test. `deferIdle` takes the wait for the scratch daemon's idle exit.
 */
export async function frameworkClis(program: string, home: string, deferIdle?: (waiting: Promise<void>) => void): Promise<readonly string[]> {
	fs.mkdirSync(home, { recursive: true });
	execFileSync(program, ['daemon', '--detach'], { env: { ...process.env, FACADE_HOME: home }, encoding: 'utf8', timeout: 60_000, windowsHide: true });
	try {
		// `daemon --detach` can return before the daemon's pipe is there
		await until(`the scratch daemon of ${home} to listen`, () => frameworkListens(home) || undefined, 30_000);
		const { clis, settings_problem: problem } = await frameworkCall(home, 'cli.list', {});
		assert.ok(clis.length > 0 && problem === undefined, `Facade Framework lists its CLIs: ${JSON.stringify({ clis, problem })}`);
		return clis.map(each => each.cli);
	} finally {
		await endFramework(home, 60_000, deferIdle);
	}
}

export class FrameworkConnectionClosed extends Error {
	constructor() {
		super('The test driver connection closed before it received a response');
	}
}

async function readFramework(home: string, hello: DaemonHelloParams, next?: { readonly method: string; readonly params: object }, timeout = 5_000): Promise<Response> {
	const socket = createConnection(frameworkSocket(home));
	const lines = createInterface({ input: socket });
	const timer = setTimeout(() => socket.destroy(new Error(`The test driver could not read framework within ${timeout} ms`)), timeout);
	const send = (id: number, method: string, params: object) => socket.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`);
	try {
		return await new Promise<Response>((resolve, reject) => {
			socket.once('connect', () => send(1, 'hello', hello));
			socket.once('error', reject);
			socket.once('close', () => reject(new FrameworkConnectionClosed()));
			lines.on('line', line => {
				try {
					const response = JSON.parse(line) as Response;
					if (response.id === 1 && next && 'result' in response) {
						const accepted = response.result as DaemonHelloResult;
						assert.ok(hello.api_versions.includes(accepted.api_version), JSON.stringify(response));
						send(2, next.method, next.params);
					}
					else if (response.id === 1 || response.id === 2) { resolve(response); }
				} catch (error) { reject(error); }
			});
		});
	} finally {
		clearTimeout(timer);
		lines.close();
		socket.destroy();
	}
}

/** Waits for the named observation, returning as soon as the test can proceed. */
export async function until<T>(what: string, probe: () => Promise<T | undefined> | T | undefined, ms = 30_000): Promise<T> {
	const end = Date.now() + ms;
	for (;;) {
		const value = await probe();
		if (value !== undefined) { return value; }
		if (Date.now() > end) { throw new Error(`Timed out waiting for ${what}`); }
		await new Promise(resolve => setTimeout(resolve, 200));
	}
}

/**
 * Removes the active managed agents of the run's own Facade home, then waits for its idle daemon to take its socket away.
 * The client only connects to an existing daemon, identifies agents by exact reference, and closes before the idle wait.
 * The owned-scope runner can retain a strict idle wait for the daemon and Keeper before removing its temporary roots.
 */
export async function endFramework(home: string, ms = 30_000, deferIdle?: (waiting: Promise<void>) => void): Promise<void> {
	if (frameworkListens(home)) {
		try {
			const hello = await helloInFramework(home);
			if ('error' in hello) { throw new Error(`cleanup hello: ${JSON.stringify(hello.error)}`); }
			const { machine_id: machine } = hello.result as DaemonHelloResult;
			const { agents } = await frameworkCall(home, 'agent.list', { scope: { kind: 'local' } });
			for (const agent of agents) {
				if (agent.type === 'managed' && agent.reference.machine_id === machine) {
					const removed = await frameworkCall(home, 'agent.remove', { target: agent.reference });
					assert.deepStrictEqual(removed.reference, agent.reference);
				}
			}
		} catch (error) {
			const code = (error as NodeJS.ErrnoException).code;
			if ((code !== 'ENOENT' && code !== 'ECONNREFUSED') || frameworkListens(home)) { throw error; }
		}
	}
	if (deferIdle) {
		deferIdle(waitForFrameworkIdle(home, ms, true));
	} else {
		await waitForFrameworkIdle(home, ms, false);
	}
}

async function waitForFrameworkIdle(home: string, ms: number, strict: boolean): Promise<void> {
	const daemon = frameworkSocket(home);
	const keeper = path.join(path.dirname(daemon), path.basename(daemon).replace(/^daemon-/u, 'keeper-'));
	const waiting = () => frameworkListens(home) || (strict && fs.existsSync(keeper));
	const end = Date.now() + ms;
	while (waiting() && Date.now() < end) {
		await new Promise(resolve => setTimeout(resolve, 200));
	}
	if (waiting()) {
		const message = `Facade Framework of ${home} still runs after ${ms} ms.`;
		if (strict) { throw new Error(message); }
		console.warn(message);
	}
}
