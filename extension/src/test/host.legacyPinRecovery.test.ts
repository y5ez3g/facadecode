/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import { createHash } from 'crypto';
import * as fs from 'fs';
import * as net from 'net';
import * as os from 'os';
import * as path from 'path';
import { processStartTimeAsync } from '../base/system';
import type * as Implementation from '../host/implementation';
import { legacyPinMigration, stopLegacyRuns } from '../host/legacyCutover';
import type { LegacySessionPin } from '../host/legacyPins';
import { PTYD_PROTOCOL, ptydSocketPath } from '../host/migration/supervisor';
import { withModules } from './withModules';

const OWNER = 'aaaaaaaaaaaaaaaa';

/** A 0.1.5 Pin made before its CLI named a conversation: no session, only its ID, name, CLI and folder. */
const SESSIONLESS: LegacySessionPin = { id: 'pin-x', cwd: '/work/a', location: '/work/a', name: 'Fixture', conversation: { cli: 'codex', environment: 'local' } };

/** A released supervisor of this home listing runs of the workspace OWNER, each naming the Pin `pin`, or as `each` gives it. */
async function supervisor(runs: readonly string[], pin: string | undefined, sessionId?: string, name?: string,
	each: Readonly<Record<string, Readonly<Record<string, unknown>>>> = {}) {
	const home = fs.mkdtempSync(path.join(os.tmpdir(), 'fd-legacy-pin-'));
	fs.chmodSync(home, 0o700);
	const claim = path.join(home, 'claims', `${createHash('sha256').update(OWNER).digest('hex')}.json`);
	fs.mkdirSync(path.dirname(claim));
	fs.writeFileSync(claim, JSON.stringify({ owner: OWNER, generation: 1, token: 'retired' }));
	const pid = process.pid;
	const startedAt = await processStartTimeAsync(pid, true) ?? Date.now();
	const build = 'abcd123456';
	const socketFile = ptydSocketPath(home, PTYD_PROTOCOL, build);
	if (process.platform !== 'win32') { fs.mkdirSync(path.dirname(socketFile), { recursive: true, mode: 0o700 }); }
	const registry = path.join(home, 'ptyd', 'sockets');
	fs.mkdirSync(registry, { recursive: true });
	fs.writeFileSync(path.join(registry, 'current.json'), JSON.stringify({ protocol: PTYD_PROTOCOL, build, socket: socketFile, pid }));
	const rows = runs.map(run => ({ run, ended: false }));
	const sockets = new Set<net.Socket>();
	const server = net.createServer(socket => {
		sockets.add(socket);
		socket.on('close', () => sockets.delete(socket));
		socket.setEncoding('utf8');
		let pending = '';
		socket.on('data', (data: string) => {
			const lines = (pending + data).split('\n');
			pending = lines.pop() ?? '';
			for (const line of lines) {
				const { id, method, params } = JSON.parse(line);
				let result: unknown = null;
				if (method === 'hello') {
					result = { protocol: 17, pid, build };
				} else if (method === 'list') {
					result = rows.map(row => ({
						owner: OWNER, run: row.run, pid, cwd: SESSIONLESS.cwd, startedAt, claimedElsewhere: false,
						...(row.ended ? { exited: { exitCode: 0 } } : {}),
						meta: { environment: 'local', cli: 'codex', builtIn: 'codex', pin, sessionId, name, ...each[row.run] },
					}));
				} else if (method === 'terminate') {
					const row = rows.find(each => each.run === params.run);
					if (row) { row.ended = true; }
					result = 'terminated';
				} else if (method !== 'claim') {
					assert.fail(`Unexpected legacy request ${method}`);
				}
				socket.write(JSON.stringify({ id, result }) + '\n');
			}
		});
	});
	await new Promise<void>((resolve, reject) => { server.once('error', reject); server.listen(socketFile, resolve); });
	return {
		home,
		savePins(pins: readonly LegacySessionPin[]) {
			const workspace = path.join(home, 'workspaces', OWNER);
			fs.mkdirSync(workspace, { recursive: true });
			fs.writeFileSync(path.join(workspace, 'workspace-state.json'), JSON.stringify({ 'facade.pins': pins }));
		},
		async dispose() {
			for (const socket of sockets) { socket.destroy(); }
			await new Promise<void>(resolve => server.close(() => resolve()));
			fs.rmSync(home, { recursive: true, force: true });
		},
	};
}

suite('0.1.5 Pin recovery (WIN-30)', () => {
	test('only one window announces the engine upgrade with no running legacy agent (WIN-29)', async () => {
		const f = await supervisor([], undefined);
		try {
			const compatible = await stopLegacyRuns(f.home, OWNER);
			assert.strictEqual(compatible.announce, undefined);
			const upgrades = await Promise.all([stopLegacyRuns(f.home, OWNER, true), stopLegacyRuns(f.home, OWNER, true)]);
			assert.deepStrictEqual(upgrades.map(result => result.announce === true).sort(), [false, true]);
			assert.ok(upgrades.every(result => result.stopped.length === 0));
		} finally {
			await f.dispose();
		}
	});

	test('a carried Pin without a saved session waits for the legacy agents it holds, then is left to start again (WIN-30, AGENT-31)', async () => {
		const runs = ['run-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'run-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb'];
		const f = await supervisor(runs, SESSIONLESS.id);
		try {
			f.savePins([SESSIONLESS]);
			const migration = legacyPinMigration(f.home, OWNER);
			assert.strictEqual(await migration.held(SESSIONLESS), true, 'the running legacy agents still hold the Pin');
			const stop = await stopLegacyRuns(f.home, OWNER);
			assert.deepStrictEqual([stop.stopped.length, stop.unconfirmed], [2, []], 'the upgrade stopped both legacy agents and confirmed their exits');
			assert.deepStrictEqual(stop.stopped.map(run => run.pin), [SESSIONLESS.id, SESSIONLESS.id], 'Pin restoration brings back the agents the Pin held');
			assert.strictEqual(await migration.held(SESSIONLESS), false, 'no legacy agent holds the Pin once their exits are confirmed');
			assert.deepStrictEqual(migration.snapshot()?.pins, [SESSIONLESS], 'the frozen Pin has no session to take from two agents without one');
			const outcome = await migration.recover(SESSIONLESS, () => ({ attempted: false }),
				async () => assert.fail('a Pin without a saved session has no session to recover'));
			assert.deepStrictEqual(outcome, { kind: 'skipped' }, 'Pin restoration starts it again itself');
		} finally {
			await f.dispose();
		}
	});

	test('a Pin saved before its CLI named the session takes the session of the agent it holds (WIN-25, WIN-28)', async () => {
		const run = 'run-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa';
		const f = await supervisor([run], SESSIONLESS.id, 'saved-session');
		try {
			f.savePins([SESSIONLESS]);
			const stop = await stopLegacyRuns(f.home, OWNER);
			assert.deepStrictEqual(stop.stopped, [{ run, cli: 'codex', cwd: SESSIONLESS.cwd, sessionId: 'saved-session', pin: SESSIONLESS.id }],
				'Pin restoration resumes the session of the agent the Pin held');
			assert.deepStrictEqual(legacyPinMigration(f.home, OWNER).snapshot()?.pins,
				[{ ...SESSIONLESS, conversation: { ...SESSIONLESS.conversation, sessionId: 'saved-session' } }]);
		} finally {
			await f.dispose();
		}
	});

	test('the upgrade starts again each stopped agent without a saved session, with its CLI, folder and name, as resumed, and its introduction\'s Learn More opens facadecode.com\'s upgrade guide (WIN-28, WIN-29)', async () => {
		const run = (letter: string) => `run-${letter.repeat(32)}`;
		const f = await supervisor(['a', 'b', 'c', 'd', 'e', 'f'].map(run), undefined, undefined, undefined, {
			[run('a')]: { sessionId: 'gone-session', name: 'Vapor' },
			[run('b')]: { name: 'Magneto' },
			[run('c')]: { pin: 'pin-x', name: 'Ion' },
			[run('d')]: { pin: 'pin-x', name: 'Ion' },
			[run('e')]: { name: 'Broken' },
			[run('f')]: { sessionId: 'kept-session', name: 'Drone' },
		});
		try {
			f.savePins([SESSIONLESS]);
			const said: string[] = [];
			const opened: string[] = [];
			const vscode = {
				l10n: { t: (text: string, ...args: unknown[]) => text.replace(/\{(\d+)\}/g, (_, at: string) => String(args[Number(at)])) },
				// The person chooses Learn More where a notification offers it
				window: { showInformationMessage: async (text: string, ...items: string[]) => { said.push(text); return items.includes('Learn More') ? 'Learn More' : undefined; } },
				env: { language: 'en', openExternal: async (url: string) => { opened.push(url); return true; } },
				Uri: { parse: (url: string) => url },
			};
			const { stopLegacyAgents } = withModules({ vscode })<typeof Implementation>(require.resolve('../host/implementation'));
			const log: string[] = [];
			const upgrade = await stopLegacyAgents(f.home, { owner: OWNER }, line => log.push(line));
			assert.ok(upgrade, 'the upgrade stopped the workspace’s legacy agents');
			const resumed: string[] = [];
			const renamed: string[] = [];
			const started: unknown[] = [];
			const missing = new Error('no saved session gone-session is in that folder');
			await upgrade.resume({
				machineId: 'machine',
				resume: async candidate => {
					resumed.push(candidate.session ?? '');
					if (candidate.session === 'gone-session') { throw missing; }
					return { reference: { machine_id: 'machine', agent_id: 'a8' }, name: 'Nano' };
				},
				restoreName: async (agent, name) => { renamed.push(`${agent.reference.agent_id}: ${name}`); },
				isMissingSession: error => error === missing,
				start: async again => {
					started.push(again);
					if (again.name === 'Broken') { throw new Error('the folder does not exist'); }
					return `a${started.length}@machine`;
				},
				pinned: id => id === SESSIONLESS.id,
			});
			assert.deepStrictEqual(resumed, ['gone-session', 'kept-session'], 'only the saved sessions are resumed');
			assert.deepStrictEqual(started, ['Vapor', 'Magneto', 'Broken'].map(name => ({ cli: 'codex', folder: SESSIONLESS.cwd, name })),
				'each agent without a saved session starts again with its CLI, in its folder, with its name; the pinned ones restore with their Pin');
			assert.deepStrictEqual(renamed, ['a8: Drone'], 'the unpinned session gets its saved name after resuming');
			assert.deepStrictEqual(said, ['Facade Code’s engine has been rewritten in Rust as Facade Framework, built for high performance. Select Learn More to see what’s new in 0.1.6.',
				'After the update, 4 agents were resumed and 1 could not be resumed. Open Output and select Facade Code for details.'],
				'the agents started again count as resumed, and the Pin that held two agents once');
			assert.deepStrictEqual(opened, ['https://facadecode.com/docs/extension/upgrade/'], 'Learn More opens the upgrade guide of facadecode.com');
			assert.deepStrictEqual(log.filter(line => /^(Started|Could not start|Resumed|Could not resume) legacy/u.test(line)), [
				`Started legacy agent ${run('a')} again as a1@machine: it had no saved session.`,
				`Started legacy agent ${run('b')} again as a2@machine: it had no saved session.`,
				`Could not start legacy agent ${run('e')} again: the folder does not exist`,
				`Resumed legacy session kept-session of codex in ${SESSIONLESS.cwd}.`,
			]);
		} finally {
			await f.dispose();
		}
	});

	test('the upgrade keeps the name 0.1.5 gave each agent it stops (WIN-28)', async () => {
		const run = 'run-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa';
		const f = await supervisor([run], 'pin-unsaved', undefined, 'Vapor');
		try {
			const stop = await stopLegacyRuns(f.home, OWNER);
			assert.deepStrictEqual(stop.stopped, [{ run, cli: 'codex', cwd: SESSIONLESS.cwd, sessionId: undefined, pin: undefined, name: 'Vapor' }]);
		} finally {
			await f.dispose();
		}
	});
});
