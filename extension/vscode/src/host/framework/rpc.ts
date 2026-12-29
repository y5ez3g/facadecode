/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import { spawn } from 'child_process';
import * as crypto from 'crypto';
import * as fs from 'fs';
import type * as net from 'net';
import * as os from 'os';
import * as path from 'path';
import * as vscode from 'vscode';
import { connectWithin, type Reached } from '../../base/connect';
import type { AgentRef, BatchStopAccepted, BatchStopResult, ChangedParams, ErrorBody, StartQueuedParams, WatchEndedParams } from '../../base/frameworkProtocol';
import { clauseOf, messageOf } from '../../base/errors';
import { isJsonObject } from '../../base/json';
import { lineReader } from '../../base/lines';
import { DaemonError } from './daemonTypes';
import type { StartupNotice, WindowStopArgs } from './types';

export interface DaemonOptions {
	readonly home: string;
	readonly program: string;
	readonly startupObserverProgram?: string;
	readonly build: string;
	log(line: string): void;
}

/** How a window's start failed (WIN-15 to WIN-17). `program`: Facade Framework's program itself could not be run. */
export type StartupFailure = { kind: 'windowsSecurity' } | { kind: 'version' }
	| { kind: 'missing' } | { kind: 'otherUser' | 'notFolder' | 'symbolicLink'; folder: string } | { kind: 'other'; reason: string; reloadHelps: boolean; program: boolean };

class SocketFolderError extends Error {
	constructor(readonly kind: 'otherUser' | 'notFolder' | 'symbolicLink', readonly folder: string) {
		super(`Facade Framework refused the socket folder ${folder}: ${kind}.`);
	}
}

class ProgramStartError extends Error {
	constructor(program: string, cause: Error) {
		super(`Could not run ${program}: ${messageOf(cause)}`, { cause });
	}
}

class ConnectionError extends DaemonError {
	constructor(message: string, english: string, readonly reloadHelps = true) {
		super(message, 'unavailable', { reason: 'unavailable' }, undefined, undefined, english);
	}
}

/** Classifies the startup failure for the editor. The exception retains the context for its log. */
export function startupFailureOf(error: unknown): StartupFailure {
	let program = false;
	while (error instanceof Error) {
		if (error instanceof SocketFolderError) {
			return { kind: error.kind, folder: error.folder };
		}
		if (error instanceof DaemonError && error.reason === 'protocol_incompatible') { return { kind: 'version' }; }
		if (error instanceof ProgramStartError) {
			program = true;
			const cause = error.cause as NodeJS.ErrnoException;
			const { code, errno } = cause;
			if (process.platform === 'win32' &&
				[code, errno].some(value => String(value) === '225' || String(value) === '226')) {
				return { kind: 'windowsSecurity' };
			}
			if (code === 'ENOENT') { return { kind: 'missing' }; }
		}
		if (error.cause === undefined) { break; }
		error = error.cause;
	}
	return { kind: 'other', reason: clauseOf(messageOf(error).trim()), reloadHelps: error instanceof ConnectionError && error.reloadHelps, program };
}

/** The daemon's socket for `home` (PROTOCOL "Connect to the daemon"): the home's path exactly as the program was started with it. */
export function daemonSocketPath(home: string): string {
	const key = crypto.createHash('sha256').update(Buffer.from(home, 'utf8')).digest('hex').slice(0, 10);
	if (process.platform === 'win32') {
		return `\\\\.\\pipe\\facade-framework-daemon-${key}`;
	}
	return path.join('/tmp', `facade-framework-${process.getuid?.() ?? os.userInfo().uid}`, `daemon-${key}.sock`);
}

/**
 * Facade Framework's `socket_dir` check, made before connecting: a socket folder that exists must be a folder (not a link) owned by this user,
 * or another user could listen there and receive the window's environment and every key typed. False where it is missing: there is no
 * socket to connect to, and the daemon makes the folder.
 */
function socketFolderIsOurs(dir: string): boolean {
	let stat: fs.Stats;
	try {
		stat = fs.lstatSync(dir);
	} catch (err) {
		if ((err as NodeJS.ErrnoException).code === 'ENOENT') {
			return false;
		}
		throw err;
	}
	if (stat.isSymbolicLink()) { throw new SocketFolderError('symbolicLink', dir); }
	if (!stat.isDirectory()) { throw new SocketFolderError('notFolder', dir); }
	if (stat.uid !== (process.getuid?.() ?? os.userInfo().uid)) {
		throw new SocketFolderError('otherUser', dir);
	}
	return true;
}

/** Opens one socket to this user's framework, before hello. */
export async function connectDaemonSocket(home: string, waitMs: number): Promise<Reached> {
	const socket = daemonSocketPath(home);
	// On Windows the extension relies on the daemon pipe's DACL (CALL-1,
	// PROTOCOL "Connect to the daemon"). The folder check is Unix's.
	if (process.platform !== 'win32' && !socketFolderIsOurs(path.dirname(socket))) {
		return { absent: true, reason: 'the socket folder does not exist yet' };
	}
	return connectWithin(socket, waitMs);
}

export function unavailable(message: string): DaemonError {
	return new DaemonError(message, 'unavailable', { reason: 'unavailable' });
}

export function connectionClosed(): DaemonError {
	return new ConnectionError(vscode.l10n.t('the connection to Facade Code closed'), 'the connection to Facade Code closed');
}

/** Whether a call failed in the connection itself: it closed, or no answer came in time. The call may or may not have run. */
export function isConnectionError(error: unknown): boolean {
	return error instanceof ConnectionError;
}

export function responseTimeout(ms: number, reloadHelps = true): DaemonError {
	const seconds = Math.max(1, Math.ceil(ms / 1_000));
	const reason = seconds === 1 ? vscode.l10n.t('Facade Code did not respond within {0} second', seconds)
		: vscode.l10n.t('Facade Code did not respond within {0} seconds', seconds);
	return new ConnectionError(reason,
		`Facade Code did not respond within ${seconds} ${seconds === 1 ? 'second' : 'seconds'}`, reloadHelps);
}

/**
 * Facade Framework's refusal in its own words, with the command that repairs it where it gave one - a sign-in's
 * `facade machine add` (`ssh_interaction_required`, DAPI-38) - so that the person knows what to run (rule 1).
 */
export function errorOf(body: ErrorBody | undefined): DaemonError {
	const data = body?.data && typeof body.data.reason === 'string' ? body.data : { reason: 'internal' as const };
	const message = body?.message?.trim();
	const command = data.details?.command;
	const shown = Array.isArray(command) && command.length && command.every(word => typeof word === 'string')
		? command.map(word => /[\s'"]/u.test(word) ? JSON.stringify(word) : word).join(' ') : undefined;
	const next = shown ? vscode.l10n.t("Run '{0}' in a terminal.", shown) : !message ? vscode.l10n.t('Try again.') : undefined;
	return new DaemonError(message || vscode.l10n.t('no error details were provided'), data.reason, data, body?.code,
		undefined, [message || 'no error details were provided', shown && `Run '${shown}' in a terminal.`].filter(Boolean).join(' '), next);
}

function startupRefusal(stdout: string): DaemonError | undefined {
	const prefix = 'facade-editor-daemon-error ';
	const report = stdout.split(/\r?\n/).find(line => line.startsWith(prefix));
	if (!report) { return undefined; }
	try {
		const body = JSON.parse(report.slice(prefix.length)) as ErrorBody | null;
		const reason = body?.data?.reason;
		if ((reason === 'refused' || reason === 'protocol_incompatible') &&
			typeof body?.message === 'string' && Number.isInteger(body.code)) {
			return errorOf(body);
		}
	} catch {
		// Keep the ordinary startup error when the child did not send a usable report.
	}
	return undefined;
}

export interface StartupTicket {
	readonly generation: string;
	readonly pid: number;
	readonly birth: string;
}

export interface StartupReady {
	readonly pid: number;
	readonly deadlineNs: bigint;
}

function startupLine<T>(stdout: string, prefix: string): T | undefined {
	const line = stdout.split(/\r?\n/).find(item => item.startsWith(prefix));
	if (!line) { return undefined; }
	try {
		return JSON.parse(line.slice(prefix.length)) ?? undefined;
	} catch {
		return undefined;
	}
}

/** Selects the bundled programs or starts the home launcher for the given home. */
export async function startDaemon(
	options: Pick<DaemonOptions, 'home' | 'program' | 'startupObserverProgram' | 'log'>,
	mode: '--takeover' | '--detach',
	signal?: AbortSignal
): Promise<StartupTicket | undefined> {
	const report = mode === '--detach' && options.startupObserverProgram !== undefined;
	const stdout = await startupCommand(options, options.program, [mode], signal, report);
	const ticket = startupLine<StartupTicket>(stdout, 'facade-startup-locked ');
	if (ticket && typeof ticket.generation === 'string' && /^[0-9a-f]{16}$/i.test(ticket.generation)
		&& Number.isSafeInteger(ticket.pid) && ticket.pid > 0 && typeof ticket.birth === 'string'
		&& /^[a-z0-9_.:-]{1,128}$/i.test(ticket.birth)) {
		return ticket;
	}
	return undefined;
}

/** Observes precisely the startup accepted by --detach through the native startup policy. */
export async function waitForStartup(options: DaemonOptions, ticket: StartupTicket | undefined, signal: AbortSignal): Promise<StartupReady> {
	const program = options.startupObserverProgram ?? options.program;
	const words = ['--await-startup'];
	if (ticket) { words.push(ticket.generation, String(ticket.pid), ticket.birth); }
	const began = process.hrtime.bigint();
	const stdout = await startupCommand(options, program, words, signal, true);
	const elapsedMs = Number(process.hrtime.bigint() - began) / 1_000_000;
	const ready = startupLine<{ pid: number; deadlineNs: string }>(stdout, 'facade-startup-ready ');
	if (!ready) {
		throw responseTimeout(elapsedMs);
	}
	if (!Number.isSafeInteger(ready.pid) || ready.pid <= 0
		|| typeof ready.deadlineNs !== 'string' || !/^[0-9]{1,20}$/.test(ready.deadlineNs)) {
		options.log('Facade Framework did not identify the daemon that completed startup.');
		throw responseTimeout(elapsedMs, false);
	}
	return { pid: ready.pid, deadlineNs: BigInt(ready.deadlineNs) };
}

function launcherFailure(stdout: string, stderr: string, code: number | null, elapsedMs: number): Error {
	// The native launcher prints its error chain as "facade: step: reason; see log".
	const diagnostic = stderr.trim().split(/\r?\n/).findLast(line => line.startsWith('facade: '));
	const reason = diagnostic?.split('; see ', 1)[0].split(': ').at(-1);
	const deadline = reason?.match(/^(?:the (\d+)-second startup limit elapsed|startup made no progress for (\d+) seconds|Facade startup deadline elapsed before editor hello)(?: \(|$)/);
	if (deadline) {
		const seconds = deadline[1] ?? deadline[2];
		return responseTimeout(seconds === undefined ? elapsedMs : Number(seconds) * 1_000);
	}
	return new Error(reason || stdout.trim() || stderr.trim() || `the program exited with code ${code}`);
}

function startupCommand(
	options: Pick<DaemonOptions, 'home' | 'log'>, program: string, words: string[], signal: AbortSignal | undefined,
	report: boolean
): Promise<string> {
	const began = process.hrtime.bigint();
	return new Promise((resolve, reject) => {
		const child = spawn(program, ['daemon', ...words], {
			env: { ...process.env, FACADE_HOME: options.home, FACADE_EDITOR_STARTUP_REPORT: '1',
				...(report ? { FACADE_STARTUP_REPORT: '1' } : {}) },
			stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true, signal
		});
		let stdout = '';
		let stderr = '';
		child.stdout.setEncoding('utf8').on('data', (chunk: string) => { stdout += chunk; });
		child.stderr.setEncoding('utf8').on('data', (chunk: string) => {
			stderr += chunk;
			if (report) { options.log(chunk.trimEnd()); }
		});
		child.once('error', err => reject(new ProgramStartError(program, err)));
		child.once('close', code => {
			const detail = [stdout.trim(), stderr.trim()].filter(Boolean).join('\n');
			if (code === 0) {
				const diagnostic = stdout.split(/\r?\n/).filter(line => !/^facade-startup-(locked|ready) /.test(line)).join('\n').trim();
				const notice = [diagnostic, report ? '' : stderr.trim()].filter(Boolean).join('\n');
				if (notice) { options.log(notice); }
				resolve(stdout);
			} else {
				reject(startupRefusal(stdout) ??
					new Error(`${program} daemon ${words[0]} exited with code ${code}${detail ? `\n${detail}` : ''}`,
						{ cause: launcherFailure(stdout, stderr, code, Number(process.hrtime.bigint() - began) / 1_000_000) }));
			}
		});
	});
}
/** What a response settles a request with. */
type Outcome = { readonly result: unknown; readonly error?: undefined } | { readonly error: DaemonError };
interface Progress {
	queued?: StartupNotice;
	readonly closeTargets?: readonly AgentRef[];
}
interface PendingCall extends Progress {
	readonly settle: (outcome: Outcome) => void;
}

function sameTarget(value: unknown, target: AgentRef): boolean {
	return isJsonObject(value) && value.machine_id === target.machine_id && value.agent_id === target.agent_id;
}

function isStopError(value: unknown): value is ErrorBody {
	return isJsonObject(value) && Number.isSafeInteger(value.code) && typeof value.message === 'string' &&
		isJsonObject(value.data) && typeof value.data.reason === 'string' &&
		(value.data.details === undefined || isJsonObject(value.data.details));
}

function isStopExit(value: unknown): boolean {
	if (!isJsonObject(value) || typeof value.at !== 'string') { return false; }
	const { code, signal, reason } = value;
	const validCode = code === undefined ||
		(typeof code === 'number' && Number.isInteger(code) && code >= -2_147_483_648 && code <= 2_147_483_647);
	return validCode && (signal === undefined || typeof signal === 'string') && (reason === undefined || typeof reason === 'string');
}

/** DAPI-21: explicit targets are returned in request order, including those the holder refused. */
function completeStop(value: unknown, targets: readonly AgentRef[], admission: boolean): boolean {
	if (!isJsonObject(value) || !Array.isArray(value.items) || value.items.length !== targets.length) { return false; }
	return value.items.every((item: unknown, index: number) => {
		const target = targets[index];
		if (!isJsonObject(item) || !sameTarget(item.target, target)) { return false; }
		if (item.agent !== undefined && (!isJsonObject(item.agent) || !sameTarget(item.agent.reference, target))) { return false; }
		switch (item.status) {
			case 'accepted': return admission;
			case 'skipped': return true;
			case 'failed': return isStopError(item.error);
			case 'ended':
			case 'stopped':
				return item.status === (admission ? 'ended' : 'stopped') && isStopExit(item.exit);
			default: return false;
		}
	});
}

/** One socket to the daemon, with the requests waiting on it. It ends them all with an error once the socket closes. */
export class Connection {
	private readonly pending = new Map<number, PendingCall>();
	private nextId = 1;

	constructor(private readonly socket: net.Socket, private readonly on: {
		changed(params: ChangedParams): void;
		watchEnded(params: WatchEndedParams): void;
		closing(): void;
		closed(): void;
		log(line: string): void;
	}) {
		socket.on('data', lineReader(line => this.line(line), err => {
			this.on.log(`Facade Framework sent a line that is too long: ${err.message}`);
			this.close();
		}));
		socket.on('error', err => this.on.log(`The connection to Facade Framework failed: ${err.message}`));
		socket.on('close', () => {
			this.on.closed();
			const waiting = [...this.pending.values()];
			this.pending.clear();
			for (const { settle } of waiting) {
				settle({ error: connectionClosed() });
			}
		});
	}

	get active(): boolean {
		return !this.socket.destroyed && !this.socket.readableEnded && this.socket.writable;
	}

	/** Sends a request and answers with its response: `settle` runs as the response is read, before any later line is. */
	send(method: string, params: object, settle: (outcome: Outcome) => void, progress?: Progress): void {
		if (!this.active) {
			settle({ error: connectionClosed() });
			return;
		}
		const id = this.nextId++;
		this.pending.set(id, { settle, ...progress });
		const written = progress?.closeTargets && ((error?: Error | null) => {
			if (error && this.pending.delete(id)) { settle({ error: new ConnectionError(error.message, error.message) }); }
		});
		this.write({ jsonrpc: '2.0', id, method, params }, written);
	}

	/** WIN-21: admit only the close batch. An explicit Stop Agent call still waits for exit. */
	stopOnClose(args: WindowStopArgs): Promise<void> {
		return new Promise((resolve, reject) => this.send('call', { op: 'agent.stop', args }, outcome => {
			if (outcome.error) { reject(outcome.error); return; }
			const { items } = outcome.result as BatchStopAccepted | BatchStopResult;
			for (const item of items) {
				if (item.status === 'failed') { this.on.log(item.error.message); }
			}
			resolve();
		}, { closeTargets: args.selection.targets }));
	}

	ask(method: string, params: object, waitMs?: number, queued?: StartupNotice): Promise<unknown> {
		const answer = new Promise((resolve, reject) =>
			this.send(method, params, outcome => outcome.error ? reject(outcome.error) : resolve(outcome.result), { queued }));
		if (waitMs === undefined) {
			return answer;
		}
		const timer = setTimeout(() => this.close(), waitMs);
		return answer.finally(() => clearTimeout(timer));
	}

	/** Sends a notification: no response comes. */
	notify(method: string, params?: object): boolean {
		if (!this.active) {
			return false;
		}
		this.write({ jsonrpc: '2.0', method, params });
		return true;
	}

	close(): void {
		this.socket.destroy();
	}

	private write(message: object, written?: (error?: Error | null) => void): void {
		this.socket.write(JSON.stringify(message) + '\n', written);
	}

	private line(line: string): void {
		if (!this.active) {
			return;
		}
		let message: { jsonrpc?: string; id?: number | null; method?: string; params?: unknown; result?: unknown; error?: ErrorBody } | null;
		try {
			message = JSON.parse(line);
		} catch {
			this.on.log(`Facade Framework sent a line that is not JSON: ${line.slice(0, 200)}`);
			return;
		}
		if (message?.jsonrpc !== '2.0') {
			this.on.log('Facade Framework sent an invalid JSON-RPC message.');
			return;
		}
		if (message.method === 'changed') {
			this.on.changed(message.params as ChangedParams);
		} else if (message.method === 'watch_ended') {
			this.on.watchEnded(message.params as WatchEndedParams);
		} else if (message.method === 'closing') {
			this.on.closing();
		} else if (message.method === 'start_queued') {
			// CALL-15: progress belongs to the request on this connection.
			const params = message.params as StartQueuedParams | undefined;
			if (params && Number.isSafeInteger(params.id) && Number.isSafeInteger(params.limit) && params.limit > 0) {
				const waiting = this.pending.get(params.id);
				if (waiting?.queued) {
					const queued = waiting.queued;
					waiting.queued = undefined;
					queued(params.limit);
				}
			}
		} else if (message.method === 'stop_accepted') {
			if ('id' in message || 'result' in message || 'error' in message || !isJsonObject(message.params)) { return; }
			const { id, result } = message.params;
			if (typeof id !== 'number' || !Number.isSafeInteger(id)) { return; }
			const waiting = this.pending.get(id);
			if (waiting?.closeTargets && completeStop(result, waiting.closeTargets, true)) {
				this.pending.delete(id);
				waiting.settle({ result });
			}
		} else if (message.method === undefined && typeof message.id === 'number' && Number.isSafeInteger(message.id)) {
			const waiting = this.pending.get(message.id);
			if (!waiting) { return; }
			if (waiting.closeTargets) {
				if ('params' in message) { return; }
				const valid = 'error' in message
					? !('result' in message) && isStopError(message.error)
					: completeStop(message.result, waiting.closeTargets, false);
				if (!valid) { return; }
			}
			this.pending.delete(message.id);
			waiting.settle(message.error ? { error: errorOf(message.error) } : { result: message.result });
		} else if (message.error) {
			this.on.log(`Facade Framework refused a request without an ID: ${message.error.message}`);
		}
	}
}
