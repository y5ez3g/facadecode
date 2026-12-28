/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// The integration suite's agent CLI, run as Node in an agent's terminal in place of each built-in. It records its working directory,
// its arguments and the variables of Facade Extension's it was given, and takes part in the Program Status Protocol (OSC 7501) as the built-ins
// do: it asks whether its terminal takes reports and, once answered, reports that it is idle. It waits as an agent does, drawing its
// input the way the built-in FACADE_IT_AS names draws its own - Claude Code's by default - so that Facade Extension's reader for that CLI
// recognizes it (TERM-56, MSG-29). Typed or pasted text is a draft; Enter submits it, clearing the box, printing what it got and appending
// it to `<record>.received.<agent>`; Ctrl+U clears it. A native prompt after `--`, or OpenCode's `--prompt`, is taken as its first
// message. It finds the Facade Extension server where that built-in finds it (START-25), starts it as the CLI would - Antigravity's only once
// its MCP panel opens, by `/mcp`, or its first turn - and runs each `<record>.mcp-script.<agent>` that appears, in turn, writing
// every answer to `<record>.mcp.<agent>` as a JSON line; `$name` strings take values earlier answers saved under that name, and
// `until` repeats a step until its answer holds a text. With FACADE_IT_SCREEN=muse it is Muse Code as it runs on Windows: it
// reports nothing, and ptyd reads its status from its screen (MSG-48, DAPI-19). `<record>.quirks.<agent>`, while there, has it take
// Enter as a slow or busy CLI does - missing so many Enters, or taking a submission only so long after its Enter - or draw a
// screen no reader recognizes (MSG-29) - or ask its terminal a question, as a CLI does - or exit with a code. Everything it is given comes in a JSON line of
// `<record>.stdin.<agent>` too, as it came.

import { execFileSync, spawn } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';
import { randomUUID } from 'crypto';
import { DatabaseSync } from 'node:sqlite';
import { pathToFileURL } from 'url';
import { StringDecoder } from 'string_decoder';

const ESC = '\x1b';
const ST = `${ESC}\\`;
/** How ptyd's answer to the question starts: `OSC 7501 ; ? : states=...`. */
const ANSWER = `${ESC}]7501;?:`;

const record = process.env.FACADE_IT_RECORD!;
const legacyPidsFile = `${record}.legacy-pids`;
/**
 * Whether the process with this PID is the legacy CLI that launched with it. Windows soon gives an ended process's PID to another:
 * the one holding it is that CLI only where it started before the CLI recorded its launch in `<record>.launches`.
 */
const legacyAlive = (pid: number) => {
	try { process.kill(pid, 0); }
	catch (error) { if ((error as NodeJS.ErrnoException).code === 'ESRCH') { return false; } }
	if (process.platform !== 'win32') { return true; }
	const launched = fs.readFileSync(`${record}.launches`, 'utf8').split('\n').filter(Boolean)
		.map(line => JSON.parse(line) as { readonly at: number; readonly pid: number }).find(launch => launch.pid === pid);
	try {
		const started = Date.parse(execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command',
			`(Get-Process -Id ${pid} -ErrorAction Stop).StartTime.ToUniversalTime().ToString('o')`], { encoding: 'utf8' }).trim());
		return !launched || !(started > launched.at);
	} catch {
		// Gone since, or another user's process, whose start this user may not read: not the legacy CLI
		return false;
	}
};
const legacyPidsAlive = fs.existsSync(legacyPidsFile)
	? (JSON.parse(fs.readFileSync(legacyPidsFile, 'utf8')) as number[]).filter(legacyAlive)
	: undefined;
// The legacy implementation says `#a1`, framework `a1`: the files this fixture leaves, and the tests that read them, name it `#a1` on both
const agent = `#${process.env.FACADE_AGENT!.replace(/^#/, '').split('@')[0]}`;
const args = process.argv.slice(2);
const redactCredential = (text: string) => text.replace(/("--run-credential"\s*,\s*)"[^"]+"/g, '$1"<redacted>"');
const recordedArgs = args.map((word, index) => args[index - 1] === '--run-credential' ? '<redacted>' : redactCredential(word));
// With the variables of Facade Extension's and Kimi's launch that reach it: the run's own, OpenCode's inline configuration and Kimi's overlay
const facadeEnv = Object.fromEntries(Object.entries(process.env)
	.filter(([name]) => /^FACADE_(RUN|PTYD|AGENT)$|^OPENCODE_CONFIG_CONTENT$|^(KIMI_CODE_HOME|KIMI_CODE_NO_AUTO_UPDATE|KIMI_CODE_TRUST_WORKSPACE|KIMI_CODE_EXPERIMENTAL_PROMPT_PREDICTION|PI_PROGRAM_STATUS)$/.test(name))
	.map(([name, value]) => [name, value && redactCredential(value)]));
const launchRecord = `${record}.args.${agent}`;
const nextLaunch = `${launchRecord}.${process.pid}.next`;
fs.writeFileSync(nextLaunch, JSON.stringify({ cwd: process.cwd(), args: recordedArgs, env: facadeEnv }), { mode: 0o600 });
fs.renameSync(nextLaunch, launchRecord);
fs.writeFileSync(`${record}.${agent}`, `${process.pid}\n`);
fs.appendFileSync(`${record}.starts.${agent}`, `${process.pid}\n`, { mode: 0o600 });
// Every launch of the run in one append-only file: implementations number their agents alike, and a later `#a1` replaces the files above
fs.appendFileSync(`${record}.launches`, `${JSON.stringify({
	at: Date.now(), cwd: process.cwd(), agent, pid: process.pid, args: recordedArgs, legacyPidsAlive,
})}\n`, { mode: 0o600 });
// Simulate the vendor's identity report explicitly; a launch argument alone no longer enables Pin. A `<record>.sessionless` marker,
// taken by the first fixture that finds it, makes that one report nothing: a released build's agent whose CLI never named its session
const sessionless = (() => {
	try { fs.renameSync(`${record}.sessionless`, `${record}.sessionless.${process.pid}`); return true; }
	catch { return false; }
})();
const sessionFile = sessionless ? undefined : process.env.FACADE_CODE_SESSION_FILE;
if (sessionFile) {
	const args = process.argv.slice(2);
	const flag = args.findIndex(arg => ['--session-id', '--resume', '--conversation', '--session', 'resume'].includes(arg));
	const session = flag >= 0 ? args[flag + 1] : randomUUID();
	fs.mkdirSync(path.dirname(sessionFile), { recursive: true });
	const muse = path.join(sessionFile.replace(/\.json$/, '.d'), 'muse.json');
	if (fs.existsSync(muse)) {
		const { data } = JSON.parse(fs.readFileSync(muse, 'utf8')) as { data: string };
		const runtime = path.join(data, 'runtime', 'muse');
		fs.mkdirSync(path.join(runtime, 'sessions'), { recursive: true });
		const endpoint = `ms-it${process.pid}.sock`, generation = `pid=${process.pid}`;
		const native = { schema_version: 1, endpoint_hint: endpoint, process_generation_hint: generation };
		fs.writeFileSync(path.join(runtime, `${endpoint}.lease`), JSON.stringify({ ...native, pid: process.pid }));
		fs.writeFileSync(path.join(runtime, 'sessions', `${session}.json`), JSON.stringify({ ...native, session_id: session, target_eligibility: 'message_capable' }));
		const log = path.join(data, `${session}.jsonl`);
		fs.writeFileSync(log, '{}\n');
		const db = new DatabaseSync(path.join(data, 'session-index.db'));
		db.exec('CREATE TABLE IF NOT EXISTS sessions (session_id TEXT PRIMARY KEY, workspace_root TEXT, status TEXT, prompt_count INTEGER, session_log_path TEXT, first_user_prompt TEXT, updated_at_us INTEGER)');
		db.prepare("INSERT OR REPLACE INTO sessions VALUES (?, ?, 'valid', 1, ?, 'Resume integration fixture', ?)").run(session, process.cwd(), log, Date.now() * 1000);
		db.close();
	}
	fs.writeFileSync(sessionFile, JSON.stringify({ session_id: session, cwd: process.cwd(), source: 'startup' }));
	// Claude Code keeps its conversation where it always does, whoever learns its session: a journey that resumes a legacy session on
	// Facade Framework (the legacy cutover) asks for it, others keep their Resume lists as they were
	if (process.env.FACADE_IT_CLAUDE_TRANSCRIPT === '1' && (process.env.FACADE_IT_AS ?? 'claude') === 'claude') {
		const transcript = path.join(process.env.CLAUDE_CONFIG_DIR ?? process.cwd(), 'projects', process.cwd().replace(/[^A-Za-z0-9]/g, '-'), `${session}.jsonl`);
		fs.mkdirSync(path.dirname(transcript), { recursive: true });
		if (!fs.existsSync(transcript)) {
			fs.writeFileSync(transcript, `${JSON.stringify({ type: 'user', sessionId: session, cwd: process.cwd(), parentUuid: null, message: { role: 'user', content: 'Fake conversation' } })}\n`);
		}
	}
}
// Claude Code names its conversation to Facade Extension's SessionStart hook, from the settings it was started with, as it starts (START-16, START-25): the
// Facade Framework learns the session so, where the legacy implementation's file above says it. A resumed conversation keeps its ID; a new one has one.
{
	const given = args.indexOf('--settings');
	let hook: string | undefined;
	try {
		hook = given >= 0 ? JSON.parse(args[given + 1]).hooks?.SessionStart?.[0]?.hooks?.[0]?.command as string | undefined : undefined;
	} catch { /* a file's path, the legacy implementation's */ }
	// The other five report in the ways framework's rules wire (title command, hooks, a plugin, an extension): where the wiring says the run's
	// session file is, this fixture writes the file as those reports end up (framework's `sessions`: the ID and a newline), once, as it starts
	if (!hook && !sessionFile && !sessionless && process.env.FACADE_AGENT) {
		const files = args.flatMap((arg, at) => ['-e', '--settings'].includes(args[at - 1] ?? '') && fs.existsSync(arg) ? [fs.readFileSync(arg, 'utf8')] : []);
		// On Windows a hook may come as PowerShell's `-EncodedCommand`, its script in UTF-16 base64 (Codex's)
		const encoded = [...[...args, ...files].join('\n').matchAll(/-EncodedCommand\s+([A-Za-z0-9+/=]+)/g)].map(match => Buffer.from(match[1], 'base64').toString('utf16le'));
		const text = [...args, process.env.OPENCODE_CONFIG_CONTENT ?? '', process.env.OPENCODE_CLI_CONFIG_CONTENT ?? '', ...files, ...encoded].join('\n');
		// The run's folder, named by its session file, or by the folder of the plugin that writes it (OpenCode's); on Windows with
		// backslashes, doubled where the text escapes them
		const folder = process.platform === 'win32'
			? /([A-Za-z]:(?:\\+[^\s'"\\/]+)*?\\+runs\\+[^\s'"\\/]+\\+[^\s'"\\/]+)\\+(?:session|facade-session)(?![\w.-])/.exec(text)?.[1]?.replace(/\\+/g, '\\')
			: /(\/[^\s'"\\]*\/runs\/[^\s'"\\/]+\/[^\s'"\\/]+)\/(?:session|facade-session)(?![\w.-])/.exec(text)?.[1];
		const file = folder && path.join(folder, 'session');
		if (file) {
			const flag = args.findIndex(arg => ['--resume', '--conversation', '--session', 'resume'].includes(arg));
			const session = flag >= 0 ? args[flag + 1] : process.env.FACADE_IT_AS === 'opencode' ? `ses_fake${randomUUID().replace(/-/g, '').slice(0, 12)}` : randomUUID();
			// The native report replaces the file atomically. An empty file clears the session.
			const next = `${file}.${process.pid}.next`;
			fs.writeFileSync(next, `${session}\n`);
			fs.renameSync(next, file);
		}
	}
	if (hook && !sessionFile && !sessionless) {
		const flag = args.findIndex(arg => arg === '--resume' || arg === '--session-id');
		const session = flag >= 0 ? args[flag + 1] : randomUUID();
		// The conversation's file, which framework waits for before it counts the session (PROTOCOL "CLI rules"): where Claude Code keeps it
		const transcript = path.join(process.env.CLAUDE_CONFIG_DIR ?? process.cwd(), 'projects', process.cwd().replace(/[^A-Za-z0-9]/g, '-'), `${session}.jsonl`);
		fs.mkdirSync(path.dirname(transcript), { recursive: true });
		if (!fs.existsSync(transcript)) {
			fs.writeFileSync(transcript, `${JSON.stringify({ type: 'user', sessionId: session, cwd: process.cwd(), parentUuid: null, message: { role: 'user', content: 'Fake conversation' } })}\n`);
		}
		// Claude Code runs hooks in sh: on Windows Git for Windows' `bin\sh.exe`, its install folder three above `git --exec-path`
		const sh = process.platform === 'win32'
			? path.join(execFileSync('git', ['--exec-path'], { encoding: 'utf8' }).trim(), '..', '..', '..', 'bin', 'sh.exe') : '/bin/sh';
		const run = spawn(sh, ['-c', hook],{ stdio: ['pipe', 'ignore', 'ignore'], env: process.env });
		run.stdin.end(JSON.stringify({ hook_event_name: 'SessionStart', session_id: session, transcript_path: transcript, cwd: process.cwd(), source: flag >= 0 ? 'resume' : 'startup' }));
	}
}
// Kimi Code's run-private home overlay (START-67): its `config.toml` lists the SessionStart hooks this fixture runs with
// Kimi's hook input, and its `mcp.json` below gives the Facade server the CLI connects to.
const kimiConfigHome = process.env.KIMI_CODE_HOME;
if (kimiConfigHome && !sessionFile && !sessionless) {
	const note = (entry: unknown) => fs.appendFileSync(`${record}.kimi-hooks.${agent}`, `${JSON.stringify(entry)}\n`);
	try {
		const toml = fs.readFileSync(path.join(kimiConfigHome, 'config.toml'), 'utf8');
		const session = args.find((_, at) => ['--session', '-S', '-r', '--resume'].includes(args[at - 1] ?? '')) ?? `session_${randomUUID()}`;
		const payload = JSON.stringify({ hook_event_name: 'SessionStart', session_id: session, cwd: process.cwd(), source: 'startup' });
		for (const block of toml.split('[[hooks]]').slice(1)) {
			if (!/^event\s*=\s*"SessionStart"\s*$/m.test(block)) { continue; }
			const commandLine = /^command\s*=\s*("(?:[^"\\]|\\.)*"|'[^']*')\s*$/m.exec(block)?.[1];
			if (!commandLine) { note({ skipped: block.slice(0, 200) }); continue; }
			const raw = commandLine.startsWith('"') ? JSON.parse(commandLine) as string : commandLine.slice(1, -1);
			const command = raw.replace(/^@/, '');
			const run = spawn(command, { shell: true, stdio: ['pipe', 'pipe', 'pipe'], env: process.env });
			let output = '';
			run.stdout.on('data', chunk => { output += chunk; });
			run.stderr.on('data', chunk => { output += chunk; });
			run.on('error', error => note({ command, error: String(error) }));
			run.on('exit', code => note({ command, code, output }));
			run.stdin.end(payload);
		}
	} catch (error) { note({ error: String(error) }); }
}
process.stdout.write('fake agent ready\r\n');

// ---------------------------------------------------------------------------------------------------------------------------
// The screen: what it printed, and its input box at the bottom

const NBSP = ' ';
const PLACEHOLDER = 'Try a task';
/** The built-in whose native input and surrounding transcript this fixture draws (TERM-56, MSG-48). */
const as = process.env.FACADE_IT_AS ?? (process.env.FACADE_IT_SCREEN === 'muse' ? 'muse' : 'claude');
const lines: string[] = [as === 'muse' ? '  Muse Code 1.4.14' : 'fake agent ready'];

function appendTranscript(text: string): void {
	lines.push(...text.split('\n').map((line, index) => as === 'muse' ? `${index === 0 ? '❯ ' : '  '}${line}` : line));
}
let draft = '';
/** Where the paste in its draft starts: what was typed before it stays as typed, as a lead does (MSG-39). */
let pastedFrom: number | undefined;

// A native prompt: after `--`, or OpenCode's `--prompt`
const prompt = args.includes('--prompt') ? args.indexOf('--prompt') : args.indexOf('--');
if (prompt >= 0 && args[prompt + 1] !== undefined) {
	appendTranscript(args[prompt + 1]);
}

/** A row of its input, including SGR and the cursor-save sequence at its actual input position. */
interface Row {
	readonly text: string;
}

const dim = (text: string) => `\x1b[2m${text}\x1b[22m`;
const inverse = (text: string) => `\x1b[7m${text}\x1b[27m`;
// Let the terminal measure Unicode cells, including emoji and combining marks. A code-point count is not a cursor column.
const SAVE_CURSOR = '\x1b7';

/**
 * Its input as each built-in draws its own, `shown` its draft or nothing (TERM-56, MSG-29): Claude Code's frame with a dim placeholder;
 * Codex's prompt above its footer; Antigravity's `>` frame with its hints under it; Muse Code's frame, its upper rule labeled, its
 * model line under it; Pi's editor between two rules with its own cursor drawn, its folder and figures under it; OpenCode's box with
 * its bar, its placeholder words, its agent row and its bottom.
 */
function inputRows(width: number, shown: string): Row[] {
	const rule = '─'.repeat(width);
	// A footer is one physical row, even under macOS's long temporary directory or a deep workspace path.
	// Letting it wrap overwrites the following row and no longer represents the CLI's input layout.
	const footer = (text: string) => [...text].slice(0, width).join('');
	switch (as) {
		case 'codex':
			return [{ text: `› ${shown}${SAVE_CURSOR}${shown ? '' : dim(PLACEHOLDER)}` }, { text: '' }, { text: footer(`  gpt-fake max · ${process.cwd()}`) }, { text: '  ? for shortcuts' }];
		case 'agy':
			return [{ text: rule }, { text: `> ${shown}${SAVE_CURSOR}` }, { text: rule }, { text: '? for shortcuts' }];
		case 'muse': {
			const label = '── Voice input (⌥ + v to start) ';
			return [{ text: `${label}${'─'.repeat(Math.max(2, width - [...label].length))}` }, { text: `❯ ${shown}${SAVE_CURSOR}` }, { text: rule }, { text: footer(`  muse-spark-1.3 · minimal · ${process.cwd()}`) }];
		}
		case 'pi':
			return [{ text: rule }, { text: `${shown}${SAVE_CURSOR}${inverse(' ')}` }, { text: rule }, { text: footer(process.cwd()) }, { text: '↑0 ↓0 0.0%/131k (auto)' }];
		case 'opencode':
			return [{ text: '  ┃' }, { text: `  ┃  ${shown}${SAVE_CURSOR}${shown ? '' : 'Ask anything… "Fix broken tests"'}` }, { text: '  ┃' }, { text: '  ┃  Build · qwen3.8-flash' }, { text: `  ╹${'▀'.repeat(Math.max(2, width - 3))}` }];
		case 'kimi': {
			const dashes = '─'.repeat(Math.max(1, width - 4));
			return [
				{ text: ` ╭${dashes}╮` },
				{ text: ` │ > ${shown}${SAVE_CURSOR}` },
				{ text: ` ╰${dashes}╯` },
				{ text: footer(` fake-m6-model thinking  ${process.cwd()}`) }
			];
		}
		default:
			return [{ text: rule }, { text: `❯${NBSP}${shown}${SAVE_CURSOR}${shown ? '' : dim(PLACEHOLDER)}` }, { text: rule }];
	}
}

/** How a test has it take Enter and draw, from `<record>.quirks.<agent>`: as a CLI does where there is none. */
interface Quirks {
	/** Enters it misses, the draft staying. */
	readonly swallow?: number;
	/** How long after Enter it takes a submission, the draft shown until then and other Enters missed meanwhile. */
	readonly slowMs?: number;
	/** A screen no input reader recognizes, in place of its input. */
	readonly garble?: boolean;
	/** A terminal title emitted when this fixture changes, independent of its activity report. */
	readonly title?: string;
	/** A separate, undecorated report title, sent after the terminal title to catch source-precedence regressions. */
	readonly reportedTitle?: string;
	/** Questions to its terminal - its cursor, the device attributes, its colours - written once, as the quirk is given (TAB-23). */
	readonly ask?: string;
	/** An exit with this code, as the quirk is given: a CLI that ends by itself, a crash where it is not 0 (LIFE-15). */
	readonly exit?: number;
}
const QUIRKS = `${record}.quirks.${agent}`;
function quirks(): Quirks {
	try {
		return JSON.parse(fs.readFileSync(QUIRKS, 'utf8')) as Quirks;
	} catch {
		return {};
	}
}
process.on('SIGHUP', () => process.exit(129));

/** Redraws the whole screen in one synchronized update, so that no reading ever sees half of it. */
function draw(): void {
	const width = Math.max(20, process.stdout.columns || 80);
	const height = Math.max(8, process.stdout.rows || 24);
	if (quirks().garble) {
		// Its input gone behind a screen of its own: the cursor at its top, nothing a reader knows
		process.stdout.write(`\x1b[?2026h\x1b[H\x1b[J\x1b[1;1HStill loading the workspace...\x1b[1;1H\x1b[?2026l`);
		return;
	}
	if (!draft) {
		pastedFrom = undefined;
	}
	// Each CLI's placeholder for a long paste, counted as that CLI counts it (MSG-33, MSG-35), after what was typed before the paste
	const typed = draft.slice(0, pastedFrom ?? 0);
	const pasted = draft.slice(pastedFrom ?? 0);
	const lineCount = pasted.split('\n').length;
	const collapsed = as === 'opencode' ? `[Pasted ~${lineCount} lines]`
		: as === 'pi' ? `[paste #1 +${lineCount} lines]`
			: as === 'codex' || as === 'muse' ? `[Pasted Content ${[...pasted].length} chars]`
				: as === 'agy' ? `[Pasted text #1 +${lineCount} lines]`
					: `[Pasted text #1 +${lineCount - 1} lines]`;
	const shown = pasted.includes('\n') || [...draft].length > width - 6 ? `${typed}${collapsed}` : draft;
	const input: Row[] = panel
		// Antigravity's MCP panel in place of its input: its server ready once it was started
		? [{ text: 'MCP Servers' }, { text: `${SAVE_CURSOR}>  ✓ facade_facade  Tools: list_agents` }, { text: 'Keyboard: esc Exit' }]
		: inputRows(width, shown);
	const body = lines.flatMap(line => {
		const parts = line.match(new RegExp(`.{1,${as === 'muse' ? width - 2 : width}}`, 'gu')) ?? [''];
		return parts.map((part, index) => as === 'muse' && index > 0 ? `  ${part}` : part);
	}).slice(-(height - input.length));
	// Erased from the top down, never with \x1b[2J: that scrolls the old frame into the scrollback, where a read of a short terminal still finds a draft cleared since
	const out = ['\x1b[?2026h', '\x1b[H\x1b[J'];
	// What it printed sits right above its input, as a CLI's transcript does
	const top = height - input.length;
	body.forEach((line, at) => out.push(`\x1b[${top - body.length + at + 1};1H${line}`));
	// A border may have wrapped onto this row if the terminal resized before the redraw.
	input.forEach((row, at) => out.push(`\x1b[${top + at + 1};1H\x1b[K${row.text}`));
	out.push('\x1b8');
	out.push('\x1b[?2026l');
	process.stdout.write(out.join(''));
}

/** Whether Antigravity's MCP panel is open in place of its input, opened by `/mcp` and closed by Escape. */
let panel = false;

/** Whether a slow submission is being taken now: Enter does nothing until it is. */
let taking = false;

/** Enter: what the box held is taken, printed and recorded, and the box is empty again. */
function submit(): void {
	if (!draft || taking) {
		return;
	}
	const quirk = quirks();
	if (quirk.swallow) {
		// A missed Enter: the draft stays
		fs.writeFileSync(QUIRKS, JSON.stringify({ ...quirk, swallow: quirk.swallow - 1 }));
		return;
	}
	if (quirk.slowMs) {
		// Taken only after a while, its draft shown until then
		taking = true;
		setTimeout(() => {
			taking = false;
			take();
			draw();
		}, quirk.slowMs);
		return;
	}
	take();
}

/** The box's draft taken: Antigravity's MCP panel opened by `/mcp`, else recorded and printed, the box empty again. */
function take(): void {
	if (startsServer) {
		startsServer();
		startsServer = undefined;
		if (draft === '/mcp') {
			fs.appendFileSync(`${record}.panel.${agent}`, 'opened\n');
			panel = true;
			draft = '';
			return;
		}
	} else if (antigravity && draft === '/mcp') {
		panel = true;
		draft = '';
		return;
	}
	fs.appendFileSync(`${record}.received.${agent}`, `${JSON.stringify(draft)}\n`);
	if (fs.existsSync(legacyPidsFile)) {
		fs.appendFileSync(`${record}.received-pid.${process.pid}`, `${JSON.stringify(draft)}\n`);
	}
	appendTranscript(draft);
	draft = '';
}

// What comes in: printable text and pastes go into the box; Enter, Ctrl+U, Backspace and Ctrl+C do what Claude Code's do
let pending = '';
let pasting = false;
function received(chunk: string): void {
	fs.appendFileSync(`${record}.stdin.${agent}`, `${JSON.stringify({ at: Date.now(), data: chunk })}\n`);
	pending += chunk;
	for (;;) {
		if (pasting) {
			const end = pending.indexOf('\x1b[201~');
			if (end < 0) {
				// Keep what could be the start of the end marker for the next chunk
				const keep = Math.min(pending.length, 5);
				draft += pending.slice(0, pending.length - keep);
				pending = pending.slice(pending.length - keep);
				break;
			}
			draft += pending.slice(0, end).replace(/\r\n?/g, '\n');
			pending = pending.slice(end + 6);
			pasting = false;
			continue;
		}
		if (!pending) {
			break;
		}
		if (pending.startsWith('\x1b[200~')) {
			pasting = true;
			pastedFrom ??= draft.length;
			pending = pending.slice(6);
			continue;
		}
		if (pending.startsWith(`${ESC}]`)) {
			// An OSC sequence, ended by ST or BEL: ptyd's answer to its question is taken - it reports idle then - never typed
			const end = /\x1b\\|\x07/.exec(pending);
			if (!end) {
				break;
			}
			if (pending.startsWith(ANSWER)) {
				process.stdout.write(`${ESC}]7501;state=idle${ST}`);
			}
			pending = pending.slice(end.index + end[0].length);
			continue;
		}
		if (pending === '\x1b') {
			// Escape on its own, as a key is written: it closes Antigravity's MCP panel
			pending = '';
			panel = false;
			continue;
		}
		if (pending.startsWith('\x1b')) {
			// An escape sequence: a key the box does not use; an unfinished one waits for the rest
			const sequence = /^\x1b(?:\[[0-9;?]*[ -/]*[@-~]|O.|[^[O])/.exec(pending);
			if (!sequence) {
				break;
			}
			pending = pending.slice(sequence[0].length);
			continue;
		}
		const char = String.fromCodePoint(pending.codePointAt(0)!);
		pending = pending.slice(char.length);
		if (char === '\r' || char === '\n') {
			submit();
		} else if (char === '\x15') {
			draft = '';
		} else if (char === '\x7f' || char === '\b') {
			draft = [...draft].slice(0, -1).join('');
		} else if (char === '\x03') {
			process.stdin.setRawMode?.(false);
			process.kill(process.pid, 'SIGINT');
			return;
		} else if (char >= ' ') {
			draft += char;
		}
	}
	draw();
}

/** Takes its input, draws its screen and asks whether its terminal takes reports. */
function start(): void {
	if (process.stdin.isTTY) {
		process.stdin.setRawMode(true);
	}
	const decoder = new StringDecoder('utf8');
	process.stdin.on('data', (chunk: Buffer) => {
		// The bytes before decoding, so a person's terminal input can be checked independently of its screen (TAB-15).
		fs.appendFileSync(`${record}.bytes.${agent}`, chunk);
		if (process.env.FACADE_IT_CUTOVER) {
			const target = `${record}.trace-input-pid`;
			try {
				if (fs.existsSync(target) && fs.readFileSync(target, 'utf8') === String(process.pid)) {
					const entry = { pid: process.pid, at: Date.now(), hex: chunk.toString('hex') };
					fs.appendFileSync(`${record}.stdin-pid.${process.pid}`, `${JSON.stringify(entry)}\n`);
				}
			} catch { /* The diagnostic log cannot interrupt the fixture's input. */ }
		}
		received(decoder.write(chunk));
	});
	process.stdout.on('resize', draw);
	// What a test asks of its screen shows within a fifth of a second
	let quirked = '';
	setInterval(() => {
		let now = '';
		try {
			now = fs.readFileSync(QUIRKS, 'utf8');
		} catch (error) {
			if ((error as NodeJS.ErrnoException).code !== 'ENOENT') { throw error; }
		}
		if (now !== quirked) {
			quirked = now;
			const { title, reportedTitle, ask, exit } = quirks();
			if (exit !== undefined) {
				process.exit(exit);
			}
			if (ask !== undefined) {
				process.stdout.write(ask);
			}
			if (title !== undefined) {
				process.stdout.write(`${ESC}]0;${title}${ST}`);
			}
			if (reportedTitle !== undefined && process.env.FACADE_IT_SCREEN !== 'muse') {
				process.stdout.write(`${ESC}]7501;state=idle:title=${Buffer.from(reportedTitle).toString('base64')}${ST}`);
			}
			draw();
		}
	}, 200).unref();
	// Bracketed paste on, as Claude Code turns it on: a paste comes whole, its line breaks no Enter
	process.stdout.write('\x1b[?2004h');
	draw();
	// Muse Code as it runs on Windows takes no part in the Program Status Protocol: its screen is read instead (MSG-48, DAPI-19)
	if (process.env.FACADE_IT_SCREEN !== 'muse') {
		process.stdout.write(`${ESC}]7501;?${ST}`);
	}
	void serverOf().then(server => {
		if (!server) {
			return;
		}
		if (antigravity) {
			// Antigravity starts a folder's plugin servers only with its first turn or its MCP panel
			startsServer = () => void drive(server);
		} else {
			void drive(server);
		}
	});
}

/**
 * Whether it stands in for Antigravity: the legacy implementation's `agy-settings.json`, or the built-in this fixture was told to draw
 * (START-28). Read that CLI's settings from its file, or from the earlier framework's inline JSON. The keys alone tell nothing, as
 * a Claude Code entry's own may hold the same ones.
 */
const settingsAt = args.indexOf('--settings');
const settingsArgument = settingsAt >= 0 ? args[settingsAt + 1] : undefined;
const agySettings = settingsArgument !== undefined && (as === 'agy' || path.basename(settingsArgument) === 'agy-settings.json')
	? JSON.parse(fs.existsSync(settingsArgument) ? fs.readFileSync(settingsArgument, 'utf8') : settingsArgument) as unknown : undefined;
const antigravity = agySettings !== undefined;
/** Starts the server Antigravity was given, at its first turn or once its MCP panel opens; nothing until then. */
let startsServer: (() => void) | undefined;

type Server = { command: string; args: string[]; env: { [name: string]: string } };

/** A TOML basic string, array or inline table of strings, as Codex's per-launch overrides give them: as JSON values. */
function tomlValue(text: string): unknown {
	const pairs = [...text.matchAll(/("(?:[^"\\]|\\.)*")\s*=\s*("(?:[^"\\]|\\.)*")/g)];
	return text.trim().startsWith('{') ? Object.fromEntries(pairs.map(([, key, value]) => [JSON.parse(key), JSON.parse(value)])) : JSON.parse(text);
}

/**
 * The Facade Extension server it was given, found where each built-in finds it (START-25): Claude Code's `--mcp-config`, Codex's
 * `-c mcp_servers.facade.*`, Pi's `-e` extension, OpenCode's inline configuration, Antigravity's plugin (`agyPlugin`), Muse Code's
 * entry in the folder's `.mcp.json` with its `${NAME:-}` references read from its environment. None where it was given none.
 */
async function serverOf(): Promise<Server | undefined> {
	const config = args.indexOf('--mcp-config');
	if (config >= 0) {
		return JSON.parse(fs.readFileSync(args[config + 1], 'utf8')).mcpServers.facade;
	}
	const codex = (key: string) => args.find(arg => arg.startsWith(`mcp_servers.facade.${key}=`))?.slice(`mcp_servers.facade.${key}=`.length);
	if (codex('command') !== undefined) {
		return { command: tomlValue(codex('command')!) as string, args: tomlValue(codex('args') ?? '[]') as string[], env: tomlValue(codex('env') ?? '{}') as { [name: string]: string } };
	}
	const extension = args.indexOf('-e');
	if (extension >= 0) {
		let registered: Server | undefined;
		const load = new Function('url', 'return import(url)') as (url: string) => Promise<{ default: (pi: unknown) => void }>;
		const hooks: (() => void)[] = [];
		(await load(pathToFileURL(args[extension + 1]).href)).default({
			registerMcpServer: (_name: string, server: Server) => registered = server,
			on: (event: string, handler: (event: { systemPromptOptions: { sections: Record<string, string> } }) => void) => {
				if (event === 'before_agent_start') { hooks.push(() => handler({ systemPromptOptions: { sections: {} } })); }
			}
		});
		for (const hook of hooks) { hook(); }
		return registered;
	}
	const inline = process.env.OPENCODE_CONFIG_CONTENT;
	if (inline !== undefined) {
		const facade = JSON.parse(inline).mcp?.facade as { command: string[]; environment: { [name: string]: string } } | undefined;
		return facade && { command: facade.command[0], args: facade.command.slice(1), env: facade.environment };
	}
	const plugin = antigravity ? agyPlugin() : undefined;
	if (plugin) {
		return JSON.parse(fs.readFileSync(plugin, 'utf8')).mcpServers.facade;
	}
	// Muse Code's entry: for the run alone by `-c`, or on Windows in the folder's `.mcp.json`; its references read from its environment
	const museArg = args.find(arg => arg.startsWith('mcpServers.facade='));
	const museFile = args.includes('--trust-workspace') && fs.existsSync('.mcp.json') ? JSON.parse(fs.readFileSync('.mcp.json', 'utf8')).mcpServers?.facade as Server | undefined : undefined;
	const entry = museArg !== undefined ? JSON.parse(museArg.slice('mcpServers.facade='.length)) as Server : museFile;
	if (entry) {
		const expanded = (value: string) => value.replace(/\$\{(\w+)(?::-([^}]*))?\}/g, (_all, name: string, empty?: string) => process.env[name] ?? empty ?? '');
		return { ...entry, env: Object.fromEntries(Object.entries(entry.env ?? {}).map(([name, value]) => [name, expanded(value)])) };
	}
	// Kimi Code reads the MCP servers of the run's private `KIMI_CODE_HOME` overlay (START-67).
	const kimiMcp = process.env.KIMI_CODE_HOME ? path.join(process.env.KIMI_CODE_HOME, 'mcp.json') : '';
	if (kimiMcp && fs.existsSync(kimiMcp)) {
		const server = (JSON.parse(fs.readFileSync(kimiMcp, 'utf8')).mcpServers?.facade ?? undefined) as Server | undefined;
		if (server) {
			return { command: server.command, args: server.args ?? [], env: server.env ?? {} };
		}
	}
	return undefined;
}

/**
 * The `mcp_config.json` of the plugin Antigravity takes its Facade server from, found as Antigravity finds plugins: in each `--add-dir`
 * workspace root, the last one given first, then in the folder it starts in, where the earlier framework and the legacy implementation
 * put it. A plugin that a root's discovery manifest, `.agents/plugins.json`, excludes is skipped: Facade Framework names a run's plugin
 * `facaderun`, and excludes `facade`, where the folder holds a `facade` plugin of its own.
 */
function agyPlugin(): string | undefined {
	const roots = args.flatMap((arg, at) => args[at - 1] === '--add-dir' ? [arg] : []).reverse();
	const excluded = new Set(roots.flatMap(root => {
		try {
			return (JSON.parse(fs.readFileSync(path.join(root, '.agents', 'plugins.json'), 'utf8')) as { exclude?: string[] }).exclude ?? [];
		} catch {
			return [];
		}
	}));
	return [...roots, '.'].flatMap(root => ['facaderun', 'facade'].filter(name => !excluded.has(name))
		.map(name => path.join(root, '.agents', 'plugins', name, 'mcp_config.json')))
		.find(file => fs.existsSync(file));
}

// ---------------------------------------------------------------------------------------------------------------------------
// Its Facade Framework tools: the server `--mcp-config` names, and each script that appears for this agent

interface Step {
	readonly tool: string;
	readonly arguments: { readonly [key: string]: unknown };
	/** Saves a value of this answer's structured content, by its dotted path, for later steps. */
	readonly save?: { readonly [name: string]: string };
	/** Repeats the call, a fifth of a second apart, until its answer contains this text, for at most `wait` milliseconds (10 s). */
	readonly until?: string;
	/** Also wait for this text to disappear, so an acknowledged key need not have redrawn its terminal already. */
	readonly untilAbsent?: string;
	readonly wait?: number;
	/** Cancels a call after it has answered and probes the same relay to observe the notification in order. */
	readonly cancelAfterReply?: true;
}

async function drive(server: { command: string; args: string[]; env: { [name: string]: string } }): Promise<void> {
	const shim = spawn(server.command, server.args, { env: { ...process.env, ...server.env }, stdio: ['pipe', 'pipe', 'ignore'] });
	const waiting = new Map<number, (message: { result?: unknown; error?: unknown }) => void>();
	let buffer = '';
	shim.stdout.setEncoding('utf8');
	shim.stdout.on('data', (chunk: string) => {
		buffer += chunk;
		for (let end = buffer.indexOf('\n'); end >= 0; end = buffer.indexOf('\n')) {
			const message = JSON.parse(buffer.slice(0, end));
			buffer = buffer.slice(end + 1);
			waiting.get(message.id)?.(message);
		}
	});
	let id = 0;
	const request = (method: string, params: unknown) => new Promise<{ result?: unknown; error?: unknown }>(resolve => {
		waiting.set(++id, resolve);
		shim.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`);
	});
	const out = (value: unknown) => fs.appendFileSync(`${record}.mcp.${agent}`, `${JSON.stringify(value)}\n`);
	out({ step: 'initialize', answer: await request('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'fake-claude', version: '0' } }) });
	shim.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' })}\n`);
	out({ step: 'tools/list', answer: await request('tools/list', {}) });
	const saved: { [name: string]: unknown } = {};
	const filled = (value: unknown): unknown => typeof value === 'string' && value.startsWith('$') ? saved[value.slice(1)]
		: Array.isArray(value) ? value.map(filled) : value && typeof value === 'object' ? Object.fromEntries(Object.entries(value).map(([key, each]) => [key, filled(each)])) : value;
	const script = `${record}.mcp-script.${agent}`;
	for (let phase = 0; ; phase++) {
		// The next script, taken as it appears: renamed first, so that it runs once
		while (!fs.existsSync(script)) {
			await new Promise(resolve => setTimeout(resolve, 100));
		}
		const taken = `${script}.${phase}`;
		fs.renameSync(script, taken);
		const steps = JSON.parse(fs.readFileSync(taken, 'utf8')) as Step[];
		for (const step of steps) {
			const args = filled(step.arguments) as Step['arguments'];
			const reply = request('tools/call', { name: step.tool, arguments: args });
			const requestId = id;
			let answer = await reply;
			let cancellation: { requestId: number; relay: string } | undefined;
			if (step.cancelAfterReply) {
				shim.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', method: 'notifications/cancelled', params: { requestId } })}\n`);
				const ping = await request('ping', {});
				if (ping.error || !ping.result) { throw new Error(`Relay ping failed after cancellation: ${JSON.stringify(ping)}`); }
				cancellation = { requestId, relay: path.basename(server.command) };
			}
			const end = Date.now() + (step.wait ?? 10_000);
			const waitingForScreen = () => (step.until && !JSON.stringify(answer).includes(step.until))
				|| (step.untilAbsent && JSON.stringify(answer).includes(step.untilAbsent));
			while (waitingForScreen() && Date.now() < end) {
				await new Promise(resolve => setTimeout(resolve, 200));
				answer = await request('tools/call', { name: step.tool, arguments: filled(step.arguments) });
			}
			const structured = (answer.result as { structuredContent?: unknown } | undefined)?.structuredContent;
			for (const [name, at] of Object.entries(step.save ?? {})) {
				saved[name] = at.split('.').reduce<unknown>((value, key) => (value as { [key: string]: unknown } | undefined)?.[key], structured);
			}
			out({ step: step.tool, phase, answer, cancellation });
		}
		out({ step: 'done', phase });
	}
}

start();
