/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import * as fs from 'fs';
import * as net from 'net';
import * as os from 'os';
import * as path from 'path';
import { EventEmitter, once } from 'events';
import { PassThrough } from 'stream';
import type { ScreenChange, ScreenSnapshot, WatchParams } from '../base/frameworkProtocol';
import { connectWithin } from '../base/connect';
import { lineReader } from '../base/lines';
import type { ResizeAttach } from '../host/framework/types';
import { FACADE_PROGRAM } from '../host/framework/daemonTypes';
import { ptydPlace } from './ptydPlace';
import { tempDir, waitFor } from './util';
import { withModules } from './withModules';

const build = '0.1.7';
const machine = '00000000-0000-4000-8000-000000000001';
const vscode = {
	l10n: {
		t: (text: string, ...args: unknown[]) => {
			const translated = text === 'Facade Code did not respond within {0} second' ? 'No response in {0} second (localized)'
				: text === 'Facade Code did not respond within {0} seconds' ? 'No response in {0} seconds (localized)' : text;
			return translated.replace(/\{(\d+)\}/g, (_, index: string) => String(args[Number(index)]));
		},
	},
};
type Connect = typeof import('../host/framework/connection').connectFramework;
type TestRequest = { readonly id?: number; readonly method: string; readonly params: unknown };

/** Drive the actual editor connection over private sockets, numbering each connection in arrival order. */
async function withDaemon(
	receive: (request: TestRequest, send: (...messages: object[]) => void, connection: number, disconnect: () => void) => void,
	check: (connect: (log?: (line: string) => void) => ReturnType<Connect>, home: string) => Promise<void>,
	localSocket = false
): Promise<void> {
	const home = tempDir('facade-daemon-fixture-');
	const place = localSocket ? ptydPlace('fd-framework-') : undefined;
	const endpoint = place?.pipe('daemon');
	const sockets = new Set<net.Socket>();
	let next = 0;
	const server = net.createServer(socket => {
		const connection = next++;
		sockets.add(socket);
		socket.once('close', () => sockets.delete(socket));
		socket.on('data', lineReader(line => {
			const request: TestRequest = JSON.parse(line);
			receive(request, (...messages) => {
				socket.write(messages.map(message => JSON.stringify({ jsonrpc: '2.0', ...message }) + '\n').join(''));
			}, connection, () => socket.destroy());
		}, assert.fail));
	});
	try {
		if (endpoint) { server.listen(endpoint); } else { server.listen(0, '127.0.0.1'); }
		await once(server, 'listening');
		const port = (server.address() as net.AddressInfo).port;
		const modules: Record<string, unknown> = { vscode };
		const load = withModules(modules);
		const rpc = load<typeof import('../host/framework/rpc')>(require.resolve('../host/framework/rpc'));
		modules['./rpc'] = {
			...rpc,
			connectDaemonSocket: async (_home: string, waitMs: number) => {
				if (endpoint) { return connectWithin(endpoint, waitMs); }
				const socket = net.connect(port, '127.0.0.1');
				await once(socket, 'connect');
				return { socket };
			},
			startDaemon: () => assert.fail('The isolated hello fixture already answers.'),
		};
		const { connectFramework } = load<typeof import('../host/framework/connection')>(require.resolve('../host/framework/connection'));
		await check((log = () => {}) => connectFramework({ home: home.dir, program: path.join(home.dir, FACADE_PROGRAM), build, log }), home.dir);
	} finally {
		for (const socket of sockets) { socket.destroy(); }
		await new Promise<void>(resolve => server.close(() => resolve()));
		if (place) { fs.rmSync(place.dir, { recursive: true, force: true }); }
		home.remove();
	}
}

async function withHello(reply: object, check: (connect: () => ReturnType<Connect>) => Promise<void>): Promise<void> {
	const requests: TestRequest[] = [];
	await withDaemon((request, send) => {
		requests.push(request);
		send({ id: request.id, ...reply });
	}, check);
	assert.deepStrictEqual(requests.map(({ method, params }) => [method, params]), [
		['hello', { api_versions: [1], build, kind: 'ide' }],
	]);
}

const welcome = {
	api_version: 1, build: '0.1.6', machine_id: machine, pid: 4321, agent_count: 0,
	ops: ['agent.inspect', 'future.operation'], topics: ['agents', 'attach', 'machines', 'future.topic'],
};

suite('Facade Framework connection (WIN-10)', () => {
	test('WIN-21, DAPI-21: a window waits for every exact target on its own stop request and connection', async () => {
		const targets = ['a1', 'a2', 'a3', 'a4'].map(agent_id => ({ machine_id: machine, agent_id }));
		const args = { selection: { kind: 'targets' as const, targets } };
		const requests: Array<{ id: number; send: (...messages: object[]) => void }> = [];
		const logs: string[] = [];
		await withDaemon((request, send) => {
			if (request.method === 'hello') {
				send({ id: request.id, result: { ...welcome, ops: ['agent.stop', 'daemon.status'] } });
			} else if ((request.params as { op: string }).op === 'agent.stop') {
				assert.deepStrictEqual(request.params, { op: 'agent.stop', args });
				requests.push({ id: request.id!, send });
			} else {
				send({ id: request.id, result: {} });
			}
		}, async connect => {
			const left = await connect(line => logs.push(line));
			const right = await connect();
			try {
				let leftDone = false;
				const leftStop = left.stopOnClose(args).then(() => { leftDone = true; });
				await waitFor(() => requests.length === 1);
				const rightStop = right.stopOnClose(args);
				await waitFor(() => requests.length === 2);
				const [first, second] = requests;
				assert.equal(first.id, second.id);
				const exit = { at: '2026-12-04T17:00:00Z', code: -1073741510 };
				const refusal = { code: -32000, message: 'lab is unavailable', data: { reason: 'unavailable' } };
				const items = [{ target: targets[0], status: 'accepted' }, { target: targets[1], status: 'ended', exit },
					{ target: targets[2], status: 'failed', error: refusal }, { target: targets[3], status: 'skipped' }];
				const admission = (id: number, values: unknown[]) => ({ method: 'stop_accepted', params: { id, result: { items: values } } });
				first.send(admission(first.id + 10, items), admission(first.id, items.slice(0, 3)),
					admission(first.id, [items[0], items[0], ...items.slice(2)]),
					admission(first.id, [items[0], { target: targets[1], status: 'ended' }, ...items.slice(2)]),
					{ id: first.id, result: { items: [] } }, { id: 5, ...admission(first.id, items) });
				const ended = (fields: object) => admission(first.id, [items[0], { ...items[1], exit: { ...exit, ...fields } }, ...items.slice(2)]);
				first.send(ended({ code: '129' }), ended({ code: 2_147_483_648 }), ended({ code: 0.5 }),
					ended({ signal: 9 }), ended({ reason: {} }),
					{ ...admission(first.id, items), result: {} }, { ...admission(first.id, items), error: refusal });
				second.send(admission(second.id, items));
				await rightStop;
				await left.call('daemon.status', {}); // All earlier lines on the left connection have been read.
				assert.equal(leftDone, false);
				first.send(admission(first.id, items));
				await leftStop;
				first.send(admission(first.id, items), { id: first.id, result: { items } });
				await left.call('daemon.status', {});
				assert.equal(logs.filter(line => line === refusal.message).length, 1);
				assert.equal(requests.length, 2);
			} finally {
				left.dispose();
				right.dispose();
			}
		});
	});

	test('WIN-21, DAPI-21: final-only stops, a whole-batch refusal, and loss before admission settle once', async () => {
		const target = { machine_id: machine, agent_id: 'a1' };
		const args = { selection: { kind: 'targets' as const, targets: [target] } };
		const requests: Array<{ id: number; send: (...messages: object[]) => void; disconnect: () => void }> = [];
		await withDaemon((request, send, _connection, disconnect) => {
			if (request.method === 'hello') {
				send({ id: request.id, result: { ...welcome, ops: ['agent.stop', 'daemon.status'] } });
			} else if ((request.params as { op: string }).op === 'agent.stop') {
				requests.push({ id: request.id!, send, disconnect });
			} else {
				send({ id: request.id, result: {} });
			}
		}, async connect => {
			const link = await connect();
			try {
				const result = { items: [{ target, status: 'stopped', exit: { code: 0, at: '2026-12-04T17:00:00Z' } }] };
				let oldDone = false;
				const old = link.stopOnClose(args).then(() => { oldDone = true; });
				await waitFor(() => requests.length === 1);
				const first = requests[0];
				const final = (exit: object) => ({ id: first.id, result: { items: [{ target, status: 'stopped', exit }] } });
				const at = '2026-12-04T17:00:00Z';
				first.send(final({ at, code: '129' }), final({ at, code: -2_147_483_649 }), final({ at, signal: false }),
					{ ...final({ at }), params: { id: first.id } });
				await link.call('daemon.status', {});
				assert.equal(oldDone, false);
				first.send(final({ at }));
				await old;
				const refused = link.stopOnClose(args);
				await waitFor(() => requests.length === 2);
				requests[1].send({ id: requests[1].id, error: { code: -32000, message: 'The daemon is upgrading.', data: { reason: 'upgrading' } } });
				await assert.rejects(refused, /The daemon is upgrading/);

				let explicitDone = false;
				const explicit = link.call('agent.stop', args).then(value => { explicitDone = true; return value; });
				await waitFor(() => requests.length === 3);
				const cmd = requests[2];
				cmd.send({ method: 'stop_accepted', params: { id: cmd.id, result: { items: [{ target, status: 'accepted' }] } } });
				await link.call('daemon.status', {});
				assert.equal(explicitDone, false);
				cmd.send({ id: cmd.id, result });
				assert.deepStrictEqual(await explicit, result);

				const lost = link.stopOnClose(args);
				await waitFor(() => requests.length === 4);
				requests[3].disconnect();
				await assert.rejects(lost, /connection to Facade Code closed/);
				assert.equal(requests.length, 4);
			} finally { link.dispose(); }
		});
	});

	test('WIN-21: the shutdown deadline bounds Pin recovery and the pending receipt together', async () => {
		const { stopWithinDeactivation } = withModules({ vscode })<typeof import('../host/framework/index')>(require.resolve('../host/framework/index'));
		const pin = Promise.withResolvers<void>();
		let writes = 0;
		await assert.rejects(stopWithinDeactivation(performance.now() + 25, pin.promise, async () => { writes++; }), /5 seconds/);
		pin.resolve();
		await Promise.resolve();
		assert.equal(writes, 0);

		const receipt = Promise.withResolvers<void>();
		await assert.rejects(stopWithinDeactivation(performance.now() + 25, undefined, () => { writes++; return receipt.promise; }), /5 seconds/);
		receipt.resolve();
		assert.equal(writes, 1);
	});

	test('CALL-15, START-63 notifies only the pending call named by the daemon', async () => {
		const replies = new Map<string, { id: number; send: (...messages: object[]) => void }>();
		await withDaemon((request, send) => {
			if (request.method === 'hello') {
				send({ id: request.id, result: { ...welcome, ops: ['agent.start', 'agent.resume'] } });
			} else if (request.method === 'call' && request.id !== undefined) {
				replies.set((request.params as { op: string }).op, { id: request.id, send });
			}
		}, async connect => {
			const link = await connect();
			const progress: Array<[string, number]> = [];
			try {
				const size = { cols: 80, rows: 24 };
				const start = link.call('agent.start', { cli: 'codex', size }, limit => progress.push(['start', limit]));
				const resume = link.call('agent.resume', { target: { kind: 'selector', selector: 'a1' }, size },
					limit => progress.push(['resume', limit]));
				await waitFor(() => replies.size === 2);
				const first = replies.get('agent.start')!;
				const second = replies.get('agent.resume')!;
				const queued = (id: number, limit: number) => ({ method: 'start_queued', params: { id, limit } });
				first.send(
					queued(first.id + second.id, 50),
					queued(first.id, 0),
					queued(first.id, 32),
					queued(first.id, 50),
					{ id: first.id, result: { agent: { name: 'started' } } },
					queued(first.id, 50),
					{ id: second.id, result: { agent: { name: 'resumed' } } }
				);
				assert.equal((await start).agent.name, 'started');
				assert.equal((await resume).agent.name, 'resumed');
				assert.deepStrictEqual(progress, [['start', 32]]);
			} finally {
				link.dispose();
			}
		});
	});

	test('DAPI-38, NET-4: a refusal that gives the command to repair it says that command, quoted where a word needs it; others say Facade Framework\'s message alone', () => {
		const { errorOf } = withModules({ vscode })<typeof import('../host/framework/rpc')>(require.resolve('../host/framework/rpc'));
		const signIn = errorOf({ code: -32000, message: 'SSH needs interaction.', data: { reason: 'ssh_interaction_required', details: {
			message: 'Host key verification failed.', command: ['facade', 'machine', 'add', '--home', '/srv/my facade', 'me@lab']
		} } });
		const unreached = errorOf({ code: -32000, message: 'lab is not reachable.', data: { reason: 'unavailable', details: { unreached: ['lab-id'] } } });
		assert.deepStrictEqual([signIn.message, signIn.nextStep, signIn.reason], [
			'SSH needs interaction.', `Run 'facade machine add --home "/srv/my facade" me@lab' in a terminal.`, 'ssh_interaction_required'
		]);
		assert.strictEqual(signIn.english, signIn.message + ' ' + signIn.nextStep);
		assert.deepStrictEqual([unreached.message, unreached.reason], ['lab is not reachable.', 'unavailable']);
	});

	test('carries typed startup refusal and planned restart details through the editor adapter', async () => {
		const home = tempDir('facade-startup-report-');
		try {
			const program = path.join(home.dir, FACADE_PROGRAM);
			for (const reason of ['refused', 'protocol_incompatible'] as const) {
				const child = Object.assign(new EventEmitter(), { stdout: new PassThrough(), stderr: new PassThrough() });
				const load = withModules({ vscode, child_process: { spawn: (file: string, args: string[], options: { env: NodeJS.ProcessEnv }) => {
					assert.deepStrictEqual([file, args], [program, ['daemon', '--takeover']]);
					assert.deepStrictEqual([options.env.FACADE_HOME, options.env.FACADE_EDITOR_STARTUP_REPORT], [home.dir, '1']);
					return child;
				} } });
				const { startDaemon, startupFailureOf } = load<typeof import('../host/framework/rpc')>(require.resolve('../host/framework/rpc'));
				const { DaemonError } = load<typeof import('../host/framework/daemonTypes')>(require.resolve('../host/framework/daemonTypes'));
				const data = { reason, details: { next: 'Plan a restart before retrying.' } };
				const body = { code: -32000, message: 'Plan a restart before retrying.', data };
				const result = startDaemon({ home: home.dir, program, log: assert.fail }, '--takeover');
				child.stdout.end(`facade-editor-daemon-error ${JSON.stringify(body)}\n`);
				child.stderr.end('Startup diagnostics\n');
				child.emit('close', 1);
				await assert.rejects(result, (error: unknown) => {
					assert.ok(error instanceof DaemonError);
					assert.deepStrictEqual([error.code, error.message, error.english, error.reason, error.data],
						[body.code, body.message, body.message, reason, data]);
					assert.deepStrictEqual(startupFailureOf(new Error('Connecting failed', { cause: error })),
						reason === 'protocol_incompatible' ? { kind: 'version' } :
							{ kind: 'other', reason: 'Plan a restart before retrying', reloadHelps: false, program: false });
					return true;
				});
			}
		} finally { home.remove(); }
	});

	test('keeps startup failures without a typed stdout report as ordinary errors', async () => {
		const home = tempDir('facade-startup-error-');
		try {
			const program = path.join(home.dir, FACADE_PROGRAM);
			for (const [event, detail] of [['error', 'ENOENT'], ['close', 'ordinary startup failure']] as const) {
				const child = Object.assign(new EventEmitter(), { stdout: new PassThrough(), stderr: new PassThrough() });
				const load = withModules({ vscode, child_process: { spawn: () => child } });
				const { startDaemon, startupFailureOf } = load<typeof import('../host/framework/rpc')>(require.resolve('../host/framework/rpc'));
				const { DaemonError } = load<typeof import('../host/framework/daemonTypes')>(require.resolve('../host/framework/daemonTypes'));
				const result = startDaemon({ home: home.dir, program, log: assert.fail }, '--detach');
				if (event === 'error') {
					child.emit('error', Object.assign(new Error(detail), { code: 'ENOENT' }));
				} else {
					child.stdout.end();
					child.stderr.end(`facade: opening the store: ${detail}; see startup.log\n` +
						'facade-editor-daemon-error {"code":-32000,"message":"wrong stream","data":{"reason":"refused"}}\n');
					child.emit('close', 1);
				}
				await assert.rejects(result, (error: unknown) => {
					assert.ok(error instanceof Error && !(error instanceof DaemonError));
					assert.ok(error.message.includes(detail), error.message);
					assert.deepStrictEqual(startupFailureOf(error), event === 'error'
						? { kind: 'missing' }
						: { kind: 'other', reason: detail, reloadHelps: false, program: false });
					return true;
				});
			}
		} finally { home.remove(); }
	});

	test('picks up the native startup window after detach returns at the lock (WIN-3)', async () => {
		const previousNow = process.hrtime.bigint;
		const ticket = { generation: '0000000000001020', pid: welcome.pid + 1, birth: 'original-daemon' };
		let now = 0;
		let observed = 0;
		const hellos: number[] = [];
		const closed: number[] = [];
		const modules: Record<string, unknown> = {
			vscode,
			'../../base/async': { timeout: async (milliseconds: number) => { now += milliseconds; } },
		};
		const load = withModules(modules);
		const rpc = load<typeof import('../host/framework/rpc')>(require.resolve('../host/framework/rpc'));
		modules['./rpc'] = {
			...rpc,
			startDaemon: async (_options: unknown, mode: string) => {
				assert.strictEqual(mode, '--detach');
				now = 2000;
				return ticket;
			},
			waitForStartup: async (_options: unknown, handed: typeof ticket) => {
				assert.deepStrictEqual(handed, ticket);
				observed++;
				now = 15000;
				return { pid: observed === 1 ? ticket.pid : welcome.pid, deadlineNs: 180_000_000_000n };
			},
			connectDaemonSocket: async () => now < 15000
				? { absent: true, reason: 'still opening the store' }
				: { socket: {} },
			Connection: class {
				active = true;
				async ask(method: string, _params: unknown, remaining: number) {
					assert.strictEqual(method, 'hello');
					hellos.push(remaining);
					return welcome;
				}
				close() { this.active = false; closed.push(observed); }
			},
		};
		const { connectFramework } = load<typeof import('../host/framework/connection')>(require.resolve('../host/framework/connection'));
		const options = { home: 'isolated', program: 'selected', startupObserverProgram: 'bundled', build, log: () => {} };
		process.hrtime.bigint = () => BigInt(now) * 1_000_000n;
		try {
			const link = await connectFramework(options);
			try {
				assert.strictEqual(observed, 2, 'the successor needs a fresh native check');
				assert.deepStrictEqual(hellos, [165000, 165000]);
				assert.deepStrictEqual(closed, [1], 'the socket opened for the previous candidate is discarded');
				assert.strictEqual(now, 15000);
			} finally {
				link.dispose();
			}
		} finally {
			process.hrtime.bigint = previousNow;
		}
	});

	test('reports the failed accepted startup from the native observer', async () => {
		const ticket = { generation: '0000000000001020', pid: welcome.pid, birth: 'original-daemon' };
		const modules: Record<string, unknown> = { vscode };
		const load = withModules(modules);
		const rpc = load<typeof import('../host/framework/rpc')>(require.resolve('../host/framework/rpc'));
		const failure = new Error('opening the store: file is not a database');
		modules['./rpc'] = {
			...rpc,
			startDaemon: async () => ticket,
			waitForStartup: async (_opts: unknown, original: typeof ticket) => {
				assert.deepStrictEqual(original, ticket);
				throw failure;
			},
			connectDaemonSocket: async () => ({ absent: true, reason: 'recovering' })
		};
		const { connectFramework } = load<typeof import('../host/framework/connection')>(require.resolve('../host/framework/connection'));
		await assert.rejects(connectFramework({
			home: 'isolated', program: 'selected', startupObserverProgram: 'bundled', build, log: () => {}
		}), (error: unknown) => error === failure);
	});

	test('uses the same monotonic deadline for editor hello across wall-clock changes', async () => {
		const previousWall = Date.now;
		const previousTick = process.hrtime.bigint;
		const ticket = { generation: '0000000000001020', pid: welcome.pid, birth: 'candidate' };
		for (const { delta, elapsed } of [
			{ delta: 3_600_000, elapsed: 500 },
			{ delta: -3_600_000, elapsed: 1_500 },
		]) {
			const modules: Record<string, unknown> = { vscode };
			const load = withModules(modules);
			const rpc = load<typeof import('../host/framework/rpc')>(require.resolve('../host/framework/rpc'));
			let wall = 10_000_000;
			let monotonic = 20_000;
			let observing = false;
			Date.now = () => wall;
			process.hrtime.bigint = () => BigInt(monotonic) * 1_000_000n;
			modules['./rpc'] = {
				...rpc,
				startDaemon: async () => ticket,
				waitForStartup: async () => {
					observing = true;
					return { pid: welcome.pid, remainingMs: 1_000, expiresAt: wall + 1_000,
						deadlineNs: BigInt(monotonic + 1_000) * 1_000_000n };
				},
				connectDaemonSocket: async () => observing
					? { socket: {} }
					: { absent: true, reason: 'opening the store' },
				Connection: class {
					active = true;
					async ask() {
						wall += delta;
						monotonic += elapsed;
						return welcome;
					}
					close() { this.active = false; }
				},
			};
			const { connectFramework } = load<typeof import('../host/framework/connection')>(require.resolve('../host/framework/connection'));
			try {
				const connection = connectFramework({
					home: 'isolated', program: 'selected', startupObserverProgram: 'bundled', build, log: () => {}
				});
				if (elapsed < 1_000) {
					(await connection).dispose();
				} else {
					await assert.rejects(connection, {
						message: 'No response in 1 second (localized)',
						english: 'Facade Code did not respond within 1 second',
					});
				}
			} finally {
				Date.now = previousWall;
				process.hrtime.bigint = previousTick;
			}
		}
	});

	test('uses the bundled observer when the installed launcher cannot return a ticket', async () => {
		const modules: Record<string, unknown> = { vscode };
		const load = withModules(modules);
		const rpc = load<typeof import('../host/framework/rpc')>(require.resolve('../host/framework/rpc'));
		let observed = false;
		modules['./rpc'] = {
			...rpc,
			startDaemon: async () => undefined,
			waitForStartup: async (_opts: unknown, ticket: unknown) => {
				assert.strictEqual(ticket, undefined);
				observed = true;
				return { pid: welcome.pid, deadlineNs: process.hrtime.bigint() + 75_000_000_000n };
			},
			connectDaemonSocket: async () => observed
				? { socket: {} }
				: { absent: true, reason: 'waiting for the older daemon' },
			Connection: class {
				active = true;
				async ask() { return welcome; }
				close() { this.active = false; }
			}
		};
		const { connectFramework } = load<typeof import('../host/framework/connection')>(require.resolve('../host/framework/connection'));
		const connected = await connectFramework({
			home: 'isolated', program: 'old-selected', startupObserverProgram: 'bundled', build, log: () => {}
		});
		try { assert.ok(observed); } finally { connected.dispose(); }
	});
	test('uses the exact daemon socket name', () => {
		const { daemonSocketPath } = withModules({ vscode })<typeof import('../host/framework/rpc')>(require.resolve('../host/framework/rpc'));
		const home = 'D:\\Facade home\\\u4f60\u597d';
		if (process.platform === 'win32') {
			assert.strictEqual(daemonSocketPath(home), '\\\\.\\pipe\\facade-framework-daemon-3023af2dc8');
			assert.strictEqual(FACADE_PROGRAM, 'bin/facade.exe');
		} else {
			assert.strictEqual(daemonSocketPath(home), path.join('/tmp', `facade-framework-${process.getuid?.() ?? os.userInfo().uid}`, 'daemon-3023af2dc8.sock'));
			assert.strictEqual(FACADE_PROGRAM, 'bin/facade');
		}
	});

	test('accepts the offered API independently of the software build and tolerates future catalog entries', async () => {
		await withHello({ result: { ...welcome, future: { count: 1 } } }, async connect => {
			const link = await connect();
			try {
				assert.strictEqual(link.connected, true);
				assert.strictEqual(link.machineId, machine);
			} finally { link.dispose(); }
		});
	});

	test('rejects a daemon selecting an API the editor never offered', async () => {
		await withHello({ result: { ...welcome, api_version: 2 } }, async connect => {
			await assert.rejects(connect);
		});
	});

	test('retains the incompatible hello refusal and sends no legacy takeover request', async () => {
		const refusal = { code: -32602, message: 'Provide hello.params.protocol.', data: { reason: 'invalid_argument' } };
		await withHello({ error: refusal }, async connect => {
			await assert.rejects(connect, error => {
				const rejected = error instanceof Error && error.cause instanceof Error ? error.cause : error;
				assert.ok(rejected instanceof Error);
				assert.strictEqual(rejected.message, refusal.message);
				assert.strictEqual((rejected as Error & { reason: string }).reason, refusal.data.reason);
				return true;
			});
		});
	});

	test('SET-2: Edit in facade.json uses the live status path and asks Framework to create only a missing file', async () => {
		const requests: TestRequest[] = [];
		const opened: { file: string; preview: boolean; text: string }[] = [];
		const errors: string[] = [];
		const template = '{\n\t// Framework defaults\n}\n';
		const competing = '{ "yolo": false }\n';
		let home: string;
		let file: string;
		let race: string;
		let settingsPath: string;
		await withDaemon((request, send) => {
			requests.push(request);
			if (request.method === 'hello') {
				send({ id: request.id, result: { ...welcome, ops: ['daemon.status', 'cli.list'] } });
			} else if ((request.params as { op?: string })?.op === 'cli.list') {
				fs.mkdirSync(path.dirname(settingsPath), { recursive: true });
				fs.writeFileSync(settingsPath, template, { flag: 'wx' });
				send({ id: request.id, result: { clis: [] } });
			} else {
				send({ id: request.id, result: {
					home, settings_file: settingsPath, build: welcome.build, daemon_pid: welcome.pid, agent_count: 0, machines: [],
				} });
			}
		}, async (connect, root) => {
			home = root;
			file = path.join(home, 'status', 'facade.json');
			race = path.join(home, 'other-status', 'facade.json');
			settingsPath = file;
			const handlers = new Map<string, () => Promise<void>>();
			const vscode = {
				Uri: { file: (fsPath: string) => ({ fsPath }) },
				l10n: { t: (text: string, ..._args: unknown[]) => text },
				commands: {
					registerCommand: (id: string, run: () => Promise<void>) => {
						handlers.set(id, run);
						return { dispose: () => handlers.delete(id) };
					}
				},
				window: {
					showTextDocument: async (uri: { fsPath: string }, options: { preview: boolean }) => {
						opened.push({ file: uri.fsPath, preview: options.preview, text: fs.readFileSync(uri.fsPath, 'utf8') });
					},
					showErrorMessage: async (message: string) => { errors.push(message); }
				}
			};
			const { frameworkSettings } = withModules({ vscode })<typeof import('../host/framework/settings')>(require.resolve('../host/framework/settings'));
			const link = await connect();
			const registration = frameworkSettings({
				status: () => link.call('daemon.status', {}),
				listClis: () => link.call('cli.list', { scope: { kind: 'local' } })
			}).register();
			try {
				const edit = handlers.get('facade.openSettingsFile') ?? assert.fail('Missing Open Settings File registration.');
				await edit();
				assert.strictEqual(fs.readFileSync(file, 'utf8'), template);
				settingsPath = race;
				fs.mkdirSync(path.dirname(race), { recursive: true });
				fs.writeFileSync(race, competing, { flag: 'wx' });
				await edit();
				assert.strictEqual(fs.readFileSync(race, 'utf8'), competing);
				assert.deepStrictEqual(opened, [
					{ file, preview: false, text: template },
					{ file: race, preview: false, text: competing },
				]);
				assert.deepStrictEqual(fs.readdirSync(path.dirname(file)), ['facade.json']);
				assert.deepStrictEqual(fs.readdirSync(path.dirname(race)), ['facade.json']);
				assert.deepStrictEqual(errors, []);
				assert.strictEqual(fs.existsSync(path.join(home, 'facade.json')), false, 'The command follows the status path.');
				settingsPath = 'relative/facade.json';
				await edit();
				assert.strictEqual(opened.length, 2);
				assert.deepStrictEqual(errors, ['Facade Code could not find the path to facade.json. Open the file manually from your Facade Code data folder.']);
			} finally {
				registration.dispose();
				link.dispose();
			}
		}, true);
		assert.deepStrictEqual(requests.map(({ method, params }) => [method, params]), [
			['hello', { api_versions: [1], build, kind: 'ide' }],
			['call', { op: 'daemon.status', args: {} }],
			['call', { op: 'cli.list', args: { scope: { kind: 'local' } } }],
			['call', { op: 'daemon.status', args: {} }],
			['call', { op: 'daemon.status', args: {} }],
		]);
	});

	test('reconnects Attach when the new daemon reuses a watch ID', async function () {
		this.timeout(10_000);
		const first = { machine_id: machine, agent_id: 'a1' };
		const second = { machine_id: machine, agent_id: 'a2' };
		const size = { cols: 80, rows: 24 };
		const restoredSize = { cols: 120, rows: 32 };
		const acknowledgements: TestRequest[] = [];
		const calls: { connection: number; request: TestRequest }[] = [];
		const requests: { connection: number; args: WatchParams }[] = [];
		const effects: unknown[] = [];
		const resize: ResizeAttach[] = [];
		let closingSent = false;
		const watchReply = (id: number | undefined, watch: number, reference: typeof first, screen: string, grid = size) => {
			const snapshot: ScreenSnapshot = { reference, address: reference.agent_id, size: grid, redraw: Buffer.from(screen).toString('base64') };
			return { id, result: { watch, snapshot } };
		};
		const changed = (watch: number, text: string) => {
			const change: ScreenChange = { kind: 'output', data: Buffer.from(text).toString('base64') };
			return { method: 'changed', params: { watch, change } };
		};
		await withDaemon((request, send, connection) => {
			switch (request.method) {
				case 'hello':
					send({ id: request.id, result: { ...welcome, pid: welcome.pid + connection, ops: ['attach.resize'] } });
					break;
				case 'watch': {
					const watch = request.params as Extract<WatchParams, { topic: 'attach' }>;
					requests.push({ connection, args: watch });
					const target = watch.args.target;
					const primary = typeof target !== 'string' && target.agent_id === first.agent_id;
					if (connection === 0 && !primary) {
						closingSent = true;
						// Keep this registration unanswered until after closing and deliver the stale frames in the same write.
						send({ method: 'closing', params: { build: '0.1.8' } }, changed(7, 'retired output'),
							{ method: 'watch_ended', params: { watch: 7, error: { code: -32000, message: 'retired watch', data: { reason: 'unavailable' } } } },
							watchReply(request.id, 8, second, 'retired reply'));
					} else if (primary) {
						send(watchReply(request.id, 7, first, connection ? 'restored' : 'initial', connection ? restoredSize : size));
					} else {
						send(watchReply(request.id, 8, second, 'second restored', restoredSize), changed(7, 'live output'));
					}
					break;
				}
				case 'closing':
					acknowledgements.push(request);
					break;
				default:
					calls.push({ connection, request });
					if (request.id !== undefined) { send({ id: request.id, result: {} }); }
			}
		}, async connect => {
			const link = await connect();
			let firstCapacity = size;
			const hold = (target: typeof first) => link.watchAttach(() => ({ target, size: target === first ? firstCapacity : size }), {
				snapshot(screen, setSize) {
					effects.push([screen.reference, Buffer.from(screen.redraw, 'base64').toString(), screen.size]);
					if (target === first) { resize.push(setSize); }
				},
				change(change) { effects.push(change.kind === 'output' ? Buffer.from(change.data, 'base64').toString() : change); },
				ended(error) { effects.push(error.message); },
				disconnected() { effects.push(['disconnected', target]); }
			});
			try {
				const primary = hold(first);
				await waitFor(() => resize.length === 1);
				firstCapacity = restoredSize;
				const secondary = hold(second);
				await waitFor(() => closingSent && effects.includes('live output'));
				assert.deepStrictEqual(requests, [
					{ connection: 0, args: { topic: 'attach', args: { target: first, size } } },
					{ connection: 0, args: { topic: 'attach', args: { target: second, size } } },
					{ connection: 1, args: { topic: 'attach', args: { target: first, size: restoredSize } } },
					{ connection: 1, args: { topic: 'attach', args: { target: second, size } } }
				]);
				assert.strictEqual(resize.length, 2);
				assert.deepStrictEqual(effects, [
					[first, 'initial', size], ['disconnected', first], ['disconnected', second],
					[first, 'restored', restoredSize], [second, 'second restored', restoredSize], 'live output'
				]);
				resize[0]({ size: { cols: 60, rows: 16 } });
				resize[1]({ size: restoredSize });
				secondary.dispose();
				primary.dispose();
				await waitFor(() => calls.filter(({ request }) => request.method === 'unwatch').length === 2);
				assert.deepStrictEqual(acknowledgements, [{ jsonrpc: '2.0', method: 'closing', params: {} }]);
				assert.deepStrictEqual(calls.map(({ connection, request: { method, params } }) => [connection, method, params]), [
					[1, 'call', { op: 'attach.resize', args: { watch: 7, size: restoredSize } }],
					[1, 'unwatch', { watch: 8 }],
					[1, 'unwatch', { watch: 7 }]
				]);
				assert.strictEqual(calls[0].request.id, undefined);
			} finally { link.dispose(); }
		});
	});
});
