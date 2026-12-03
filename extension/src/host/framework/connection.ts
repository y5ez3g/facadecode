/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import { timeout } from '../../base/async';
import {
	DAEMON_API_VERSIONS, type ChangedParams, type DaemonHelloParams, type DaemonHelloResult,
	type DaemonTopics, type WatchEndedParams, type WatchResult
} from '../../base/frameworkProtocol';
import { messageOf } from '../../base/errors';
import type { Disposable, Event } from '../../core/ports';
import {
	Connection, connectDaemonSocket, connectionClosed, errorOf, responseTimeout, startDaemon,
	unavailable, waitForStartup, type DaemonOptions, type StartupTicket
} from './rpc';
import {
	DaemonError, type AttachListener, type AttachWatchArgs, type EditorCalls, type EditorTopic,
	type FrameworkLink, type RawInputArgs, type ResizeAttach, type StartupNotice, type WatchListener
} from './types';

/** How long one connection to the socket may take. */
const CONNECT_WAIT_MS = 2_000;
/** How long a `hello` may stay unanswered: a daemon takes connections only once it has recovered its agents. */
const HELLO_WAIT_MS = 10_000;
/** How long the first connection retries after Facade Framework was started (PROTOCOL "Connect to the daemon"). */
const START_WAIT_MS = 10_000;
/** How long between two attempts to connect. */
const RETRY_MS = 500;
/** How long a call waits for the connection to come back, or for the new daemon after an `upgrading` refusal. */
const RECONNECT_WAIT_MS = 30_000;

const monotonicMs = () => Number(process.hrtime.bigint()) / 1_000_000;

function incompatible(message: string, cause?: DaemonError): DaemonError {
	return new DaemonError(message, 'protocol_incompatible', { reason: 'protocol_incompatible' }, cause?.code, { cause });
}

function verifyHello(result: unknown, offered: readonly number[]): DaemonHelloResult {
	const hello = result as DaemonHelloResult | null | undefined;
	if (!hello || !offered.includes(hello.api_version)) {
		throw incompatible('Facade Framework did not select an offered daemon API version.');
	}
	return hello;
}

function unsupported(): DaemonError {
	return new DaemonError(vscode.l10n.t('this action is not supported by the installed version of Facade Framework'),
		'unsupported', { reason: 'unsupported' }, undefined, undefined,
		'this action is not supported by the installed version of Facade Framework', vscode.l10n.t('Please update the Facade Code extension, then reload the window.'));
}

type Attempt =
	| { readonly kind: 'ready'; readonly connection: Connection; readonly hello: DaemonHelloResult }
	| { readonly kind: 'wait'; readonly absent?: boolean; readonly reason: string };

interface WatchBinding {
	readonly connection: Connection;
	readonly number: number;
}

/** A watch the window holds: it is asked again after each reconnection, until its disposable is disposed. */
interface Watching {
	readonly request: () => { topic: keyof DaemonTopics; args: object };
	readonly on: Omit<WatchListener<never, never>, 'snapshot'> & {
		snapshot(snapshot: never, resize?: ResizeAttach): void;
	};
	binding?: WatchBinding;
	disposed: boolean;
}

/**
 * Starts Facade Framework if its socket is absent. Callers and watches use a verified daemon API v1 connection.
 */
export async function connectFramework(options: DaemonOptions): Promise<FrameworkLink> {
	const link = new Link(options);
	try {
		await link.open();
	} catch (err) {
		link.dispose();
		throw err;
	}
	return link;
}

class Link implements FrameworkLink {
	private machine!: string;
	private connection: Connection | undefined;
	private hello?: DaemonHelloResult;
	/** Counts installed connections: a call refused as `upgrading` waits for a later one. */
	private generation = 0;
	private publishingConnection = false;
	private reconnecting = false;
	/** Why the link is over: disposed, or framework refused it for good. */
	private lost: DaemonError | undefined;
	private readonly connectListeners = new Set<(machineId: string) => void>();
	private readonly watching = new Set<Watching>();
	private readonly byNumber = new Map<number, Watching>();
	private readonly waiters = new Set<() => void>();
	private readonly stop = new AbortController();

	readonly onDidConnect: Event<string> = listener => {
		this.connectListeners.add(listener);
		return { dispose: () => this.connectListeners.delete(listener) };
	};

	constructor(private readonly options: DaemonOptions) { }

	get machineId(): string {
		return this.machine;
	}

	get connected(): boolean {
		return this.connection?.active === true;
	}

	async open(): Promise<void> {
		await this.reach(START_WAIT_MS);
	}

	async call<Op extends keyof EditorCalls>(op: Op, args: EditorCalls[Op]['args'], queued?: StartupNotice): Promise<EditorCalls[Op]['result']> {
		const machine = this.machine;
		let afterGeneration = 0;
		for (; ;) {
			await this.until(() => this.connected && this.generation > afterGeneration);
			if (this.machine !== machine) {
				throw new DaemonError(vscode.l10n.t('Facade Code restarted'),
					'unavailable', { reason: 'unavailable' }, undefined, undefined, 'Facade Code restarted', vscode.l10n.t('Try again.'));
			}
			const connection = this.connection;
			if (!connection?.active) {
				continue;
			}
			if (!this.hello?.ops.includes(op)) { throw unsupported(); }
			const generation = this.generation;
			try {
				return await connection.ask('call', { op, args }, undefined, queued) as EditorCalls[Op]['result'];
			} catch (err) {
				if (!(err instanceof DaemonError && err.reason === 'upgrading')) {
					throw err;
				}
				// Nothing ran. Wait for a later connection to the same machine before sending again.
				afterGeneration = generation;
			}
		}
	}

	notify(op: 'agent.type', args: RawInputArgs): boolean {
		if (!this.hello?.ops.includes(op)) { return false; }
		return this.connection?.notify('call', { op, args }) ?? false;
	}

	/** WIN-21: dispatch one request on the current connection before closing its socket. */
	async stopOnClose(args: EditorCalls['agent.stop']['args']): Promise<void> {
		const connection = this.connection;
		if (!connection?.active) { throw connectionClosed(); }
		if (!this.hello?.ops.includes('agent.stop')) { throw unsupported(); }
		await new Promise<void>((resolve, reject) => connection.send('call', { op: 'agent.stop', args }, outcome => {
			if (outcome.error) {
				if (!this.stop.signal.aborted) { this.options.log(outcome.error.english); }
				return;
			}
			const { items } = outcome.result as EditorCalls['agent.stop']['result'];
			for (const item of items) {
				if (item.status === 'failed') { this.options.log(item.error.message); }
			}
		}, error => error ? reject(error) : resolve()));
	}

	watch<Topic extends EditorTopic>(topic: Topic, args: DaemonTopics[Topic]['args'],
		on: WatchListener<DaemonTopics[Topic]['snapshot'], DaemonTopics[Topic]['change']>): Disposable {
		return this.addWatch(() => ({ topic, args }), on as Watching['on']);
	}

	watchAttach(args: () => AttachWatchArgs, on: AttachListener): Disposable {
		return this.addWatch(() => ({ topic: 'attach', args: args() }), on);
	}

	private addWatch(request: Watching['request'], on: Watching['on']): Disposable {
		const watching: Watching = { request, on, disposed: false };
		this.watching.add(watching);
		if (this.connection && !this.publishingConnection) {
			this.startWatch(this.connection, watching);
		}
		return {
			dispose: () => {
				if (watching.disposed) { return; }
				const binding = watching.binding;
				const live = binding && this.currentWatch(binding.connection, binding.number) === watching;
				watching.disposed = true;
				this.watching.delete(watching);
				watching.binding = undefined;
				if (binding && live) {
					this.byNumber.delete(binding.number);
					binding.connection.send('unwatch', { watch: binding.number }, () => undefined);
				}
			},
		};
	}

	dispose(): void {
		this.lost ??= connectionClosed();
		this.stop.abort();
		this.connection?.close();
		this.connection = undefined;
		this.hello = undefined;
		this.byNumber.clear();
		this.watching.clear();
		this.connectListeners.clear();
		this.wake();
	}

	private async reach(waitMs = Infinity): Promise<void> {
		let started = false;
		let ticket: StartupTicket | undefined;
		let expectedPid: number | undefined;
		let startedAt = monotonicMs();
		let deadline = startedAt + waitMs;
		const noResponse = () => responseTimeout(deadline - startedAt);
		const follow = async (startup: StartupTicket | undefined) => {
			const found = await waitForStartup(this.options, startup, this.stop.signal);
			deadline = Number(found.deadlineNs) / 1_000_000;
			return found.pid;
		};
		while (!this.lost) {
			if (expectedPid !== undefined && monotonicMs() >= deadline) {
				throw noResponse();
			}
			const attempt = await this.attempt(deadline, expectedPid !== undefined);
			if (this.lost) {
				if (attempt.kind === 'ready') { attempt.connection.close(); }
				break;
			}
			if (attempt.kind === 'ready') {
				if (attempt.connection.active) {
					if (expectedPid !== undefined && monotonicMs() >= deadline) {
						attempt.connection.close();
						throw noResponse();
					}
					if (expectedPid !== undefined && attempt.hello.pid !== expectedPid) {
						attempt.connection.close();
						expectedPid = await follow(ticket);
						continue;
					}
					this.install(attempt.connection, attempt.hello);
					return;
				}
				attempt.connection.close();
			} else if (!started && attempt.absent) {
				// The launcher waits for a live keeper and starts one if it exited without CLIs.
				started = true;
				ticket = await startDaemon(this.options, '--detach', this.stop.signal);
				startedAt = monotonicMs();
				if (this.options.startupObserverProgram) {
					expectedPid = await follow(ticket);
					continue;
				}
				deadline = startedAt + waitMs;
			} else if (expectedPid !== undefined && attempt.absent) {
				expectedPid = await follow(ticket);
				continue;
			}
			const remaining = deadline - monotonicMs();
			if (remaining <= 0) {
				const reason = attempt.kind === 'wait' ? attempt.reason : 'the socket closed during hello';
				this.options.log(`Facade Framework connection attempt failed: ${reason}`);
				throw noResponse();
			}
			await timeout(Math.min(RETRY_MS, remaining), this.stop.signal).catch(() => undefined);
		}
		throw this.lost;
	}

	private async attempt(deadline: number, starting: boolean): Promise<Attempt> {
		const reached = await connectDaemonSocket(this.options.home, Math.min(CONNECT_WAIT_MS, Math.max(0, deadline - monotonicMs())));
		if (!reached.socket) {
			return { kind: 'wait', ...reached };
		}
		const connection = new Connection(reached.socket, {
			changed: params => this.changed(connection, params),
			watchEnded: params => this.watchEnded(connection, params),
			closing: () => this.closing(connection),
			closed: () => this.closed(connection),
			log: line => this.options.log(line),
		});
		const abort = () => connection.close();
		this.stop.signal.addEventListener('abort', abort, { once: true });
		let accepted = false;
		try {
			if (this.lost) { throw this.lost; }
			const params: DaemonHelloParams = { api_versions: [...DAEMON_API_VERSIONS], build: this.options.build, kind: 'ide' };
			const remaining = Math.max(0, deadline - monotonicMs());
			const result = await connection.ask('hello', params, starting ? remaining : Math.min(HELLO_WAIT_MS, remaining));
			const hello = verifyHello(result, params.api_versions);
			accepted = true;
			return { kind: 'ready', connection, hello };
		} catch (error) {
			if (error instanceof DaemonError && (error.reason === 'unavailable' || error.reason === 'upgrading')) {
				return { kind: 'wait', reason: error.english };
			}
			if (error instanceof DaemonError && error.reason === 'invalid_argument' && error.code === -32602) {
				throw incompatible('The running Facade Framework did not accept daemon API v1. Use compatible Facade Framework builds for the editor, Shell and participating SSH endpoints. ' + error.english, error);
			}
			throw error;
		} finally {
			this.stop.signal.removeEventListener('abort', abort);
			if (!accepted) { connection.close(); }
		}
	}

	private install(connection: Connection, hello: DaemonHelloResult): void {
		this.connection = connection;
		this.hello = hello;
		this.generation++;
		this.machine = hello.machine_id;
		this.options.log(`Connected to Facade Framework ${hello.build}.`);
		this.publishingConnection = true;
		for (const listener of [...this.connectListeners]) {
			this.tell(() => listener(this.machine));
		}
		this.publishingConnection = false;
		for (const watching of this.watching) {
			this.startWatch(connection, watching);
		}
		this.wake();
	}

	private startWatch(connection: Connection, watching: Watching): void {
		if (!this.installed(connection) || watching.disposed) { return; }
		const request = watching.request();
		if (!this.hello?.topics.includes(request.topic)) {
			this.watchRefused(watching, request.topic, unsupported());
			return;
		}
		if (request.topic === 'attach' && !this.hello.ops.includes('attach.resize')) {
			this.watchRefused(watching, request.topic, unsupported());
			return;
		}
		connection.send('watch', request, outcome => {
			if (!this.installed(connection)) { return; }
			if (outcome.error) {
				this.watchRefused(watching, request.topic, outcome.error);
				return;
			}
			const result = outcome.result as WatchResult | undefined;
			if (!result || !Number.isSafeInteger(result.watch) || result.watch < 0 || this.byNumber.has(result.watch)) {
				this.watchRefused(watching, request.topic, new DaemonError(vscode.l10n.t('the background service returned an invalid response'), 'internal', { reason: 'internal' }, undefined, undefined, 'Facade Framework returned an invalid watch ID.'));
				return;
			}
			const { watch, snapshot } = result;
			if (watching.disposed || !this.watching.has(watching)) {
				connection.send('unwatch', { watch }, () => undefined);
				return;
			}
			watching.binding = { connection, number: watch };
			this.byNumber.set(watch, watching);
			const resize: ResizeAttach | undefined = request.topic === 'attach' ? capacity => {
				if (this.currentWatch(connection, watch) === watching) {
					connection.notify('call', { op: 'attach.resize', args: { ...capacity, watch } });
				}
			} : undefined;
			this.tell(() => watching.on.snapshot(snapshot as never, resize));
		});
	}

	private watchRefused(watching: Watching, topic: keyof DaemonTopics, err: DaemonError): void {
		if (!this.watching.has(watching) || err.reason === 'upgrading') {
			// The next connection asks again
			return;
		}
		this.options.log(`Facade Framework refused to watch ${topic}: ${err.english}`);
		this.watching.delete(watching);
		this.tell(() => watching.on.ended?.(err));
	}

	private installed(connection: Connection): boolean {
		return connection === this.connection && connection.active;
	}

	private currentWatch(connection: Connection, number: number): Watching | undefined {
		if (!this.installed(connection)) { return undefined; }
		const watching = this.byNumber.get(number);
		if (watching?.binding?.connection === connection && watching.binding.number === number && !watching.disposed) {
			return watching;
		}
		return undefined;
	}

	private changed(connection: Connection, params: ChangedParams): void {
		const watching = this.currentWatch(connection, params.watch);
		if (watching) {
			this.tell(() => watching.on.change(params.change as never));
		}
	}

	private watchEnded(connection: Connection, params: WatchEndedParams): void {
		const watching = this.currentWatch(connection, params.watch);
		if (!watching) { return; }
		this.byNumber.delete(params.watch);
		this.watching.delete(watching);
		watching.binding = undefined;
		this.tell(() => watching.on.ended?.(errorOf(params.error)));
	}

	/** A newer Facade Framework takes over: answers, sends nothing more, and connects again once the new daemon answers. */
	private closing(connection: Connection): void {
		if (!this.installed(connection)) { return; }
		this.options.log('A newer Facade Framework is taking over.');
		connection.notify('closing', {});
		connection.close();
		this.lose(connection);
	}

	private closed(connection: Connection): void {
		if (connection === this.connection) {
			this.options.log('The connection to Facade Framework closed.');
			this.lose(connection);
		}
	}

	private lose(connection: Connection): void {
		if (connection !== this.connection) {
			return;
		}
		this.connection = undefined;
		this.hello = undefined;
		this.byNumber.clear();
		for (const watching of this.watching) {
			watching.binding = undefined;
			this.tell(() => watching.on.disconnected?.());
		}
		void this.reconnect();
	}

	/** Connects again for as long as the link lasts. */
	private async reconnect(): Promise<void> {
		if (this.reconnecting || this.lost) {
			return;
		}
		this.reconnecting = true;
		try {
			await this.reach();
		} catch (err) {
			if (!this.lost) {
				this.options.log(`Facade Framework cannot be reached again: ${err instanceof DaemonError ? err.english : messageOf(err)}`);
				this.lost = err instanceof DaemonError ? err : unavailable(messageOf(err));
				this.wake();
			}
		} finally {
			this.reconnecting = false;
			if (!this.connected && !this.lost) {
				void this.reconnect();
			}
		}
	}

	private tell(listener: () => void): void {
		try {
			listener();
		} catch (err) {
			this.options.log(`A listener of Facade Framework failed: ${messageOf(err)}`);
		}
	}

	/** Waits until `ready`, which the connection coming back can make true; rejects once the link is over or `ms` have passed. */
	private until(ready: () => boolean, ms = RECONNECT_WAIT_MS): Promise<void> {
		if (this.lost) {
			return Promise.reject(this.lost);
		}
		if (ready()) {
			return Promise.resolve();
		}
		return new Promise((resolve, reject) => {
			const check = () => {
				if (this.lost) {
					done();
					reject(this.lost);
				} else if (ready()) {
					done();
					resolve();
				}
			};
			const timer = setTimeout(() => {
				done();
				reject(responseTimeout(ms));
			}, ms);
			const done = () => {
				clearTimeout(timer);
				this.waiters.delete(check);
			};
			this.waiters.add(check);
		});
	}

	private wake(): void {
		for (const check of [...this.waiters]) {
			check();
		}
	}
}
