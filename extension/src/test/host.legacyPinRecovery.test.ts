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
import { legacyPinMigration, stopLegacyRuns } from '../host/legacyCutover';
import type { LegacySessionPin } from '../host/legacyPins';
import { PTYD_PROTOCOL, ptydSocketPath } from '../host/migration/supervisor';

const OWNER = 'aaaaaaaaaaaaaaaa';
const REFERENCE = { machine_id: 'machine', agent_id: 'a9' };

/** A 0.1.5 Pin made before its CLI named a conversation: no session, only its ID, name, CLI and folder. */
const SESSIONLESS: LegacySessionPin = { id: 'pin-x', cwd: '/work/a', location: '/work/a', name: 'Fixture', conversation: { cli: 'codex', environment: 'local' } };

/** A released supervisor of this home listing `runs` of the workspace OWNER, none with a session, each naming the Pin `pin`. */
async function supervisor(runs: readonly string[], pin: string) {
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
						meta: { environment: 'local', cli: 'codex', builtIn: 'codex', pin },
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

suite('0.1.5 Pin recovery (ARCHITECTURE-6.2)', () => {
	test('case 3: a sessionless Pin that several stopped legacy agents match starts a new agent rather than waiting for one of them', async () => {
		const f = await supervisor(['run-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'run-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb'], SESSIONLESS.id);
		try {
			f.savePins([SESSIONLESS]);
			const stop = await stopLegacyRuns(f.home, OWNER);
			assert.deepStrictEqual([stop.stopped.length, stop.unconfirmed], [2, []], 'the upgrade stopped both legacy agents and confirmed their exits');
			let started = 0;
			const outcome = await legacyPinMigration(f.home, OWNER).recover(SESSIONLESS, () => ({ attempted: false }), async reservation => {
				await reservation.begin();
				started++;
				return REFERENCE;
			});
			assert.deepStrictEqual([outcome, started], [{ kind: 'confirmed', reference: REFERENCE }, 1],
				'the Pin goes on as unmatched, and one new agent starts with its name, CLI and folder');
		} finally {
			await f.dispose();
		}
	});
});
