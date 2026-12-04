/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import type { AgentInfo } from '../base/frameworkProtocol';
import type { FrameworkPin } from '../core/ports';
import type { AgentPty } from '../host/terminal/agentPty';
import { restoreFrameworkPins } from '../host/framework/pinRestore';
import { DaemonError, type AttachListener, type AttachWatchArgs, type FrameworkLink, type ResizeAttach } from '../host/framework/types';
import { TestEmitter, withModules } from './withModules';

const local = '00000000-0000-4000-8000-000000000001';
const gpu = '00000000-0000-4000-8000-000000000002';
const server = '00000000-0000-4000-8000-000000000003';
const none = { dispose() { } };

suite('Facade Framework terminals', () => {
	test('a tab\'s native Pin, its marked close and its group reach the agents, and a Pin reaches its tab (TAB-26, TAB-36)', async () => {
		type Reports = { pinned(run: string, pinned: boolean): void; placed(run: string, column: number | undefined): void; closed(run: string, marked: boolean): void };
		let reports!: Reports;
		const marks: [string, boolean][] = [];
		const turns: (number | undefined)[] = [];
		class AgentTerminals {
			constructor(options: Reports) { reports = options; }
			create() {
				return {
					pty: { isOpen: true, bind() { }, label() { } }, label() { }, isOpen: () => true, open() { },
					openInTurn(column?: number) { turns.push(column); return true; },
					async markOpened() { }, dispose() { }
				};
			}
			pin(run: string, pinned: boolean) { marks.push([run, pinned]); }
			turnsOver() { }
			async finishRestore() { }
			dispose() { }
		}
		const vscode = { EventEmitter: TestEmitter, l10n: { t: (message: string) => message } };
		const { FrameworkTerminals } = withModules({ vscode, '../terminal/agentTerminals': { AgentTerminals } })<typeof import('../host/framework/terminals')>(require.resolve('../host/framework/terminals'));
		const stored = new Map<string, unknown>();
		const places = { get: <T>(key: string) => stored.get(key) as T | undefined, update: async (key: string, value: unknown) => { stored.set(key, value); } };
		const link = { connected: true, onDidConnect: () => none } as unknown as FrameworkLink;
		const facts = (run: string) => ({ run, name: run, cli: 'codex', displayName: 'Codex', command: 'codex', cwd: '/work' });
		const options = { viewer: 'VS Code: Fixture', media: {} as never, log: () => undefined, places };
		const terminals = new FrameworkTerminals(link, options);
		const pins: unknown[] = [];
		const closes: string[] = [];
		terminals.onDidPinTab(change => pins.push(change));
		terminals.onDidCloseMarkedTab(run => closes.push(run));
		terminals.openPair(facts('a1'), { reveal: false, hidden: true });
		terminals.openPair(facts('a2'), { reveal: false, hidden: true });
		reports.pinned('a1', true);
		reports.pinned('a1', false);
		reports.closed('a1', false);
		reports.closed('a2', true);
		assert.deepStrictEqual(pins, [{ run: 'a1', pinned: true }, { run: 'a1', pinned: false }]);
		assert.deepStrictEqual(closes, ['a2'], 'only a close of a tab showing its mark Unpins');
		terminals.pin('a1', true);
		terminals.pin('gone', true);
		assert.deepStrictEqual(marks, [['a1', true]]);
		reports.placed('a1', 2);
		reports.placed('a2', undefined);
		await Promise.resolve();
		assert.deepStrictEqual(stored.get('facade.tabPlaces'), { a1: { column: 2 }, a2: 'hidden' });
		terminals.removePair('a2');
		await Promise.resolve();
		assert.deepStrictEqual(stored.get('facade.tabPlaces'), { a1: { column: 2 } }, 'a run gone keeps no place');
		terminals.dispose();
		// The next activation, as a reload: the pinned agent's tab opens in its group
		const reloaded = new FrameworkTerminals(link, options);
		reloaded.openPair(facts('a1'), { reveal: false, hidden: true });
		await reloaded.openPinned('a1');
		assert.deepStrictEqual(turns, [2]);
		reloaded.dispose();
	});

	test('Attach redraws after a refused watch or lost connection, ignores old watches and reports dropped input once per disconnect (TAB-25)', async () => {
		const watches: { args: () => AttachWatchArgs; listener: AttachListener; disposed: boolean }[] = [];
		const retries = new Set<() => void>();
		const sent: string[] = [];
		const attachResize: Parameters<ResizeAttach>[0][] = [];
		const writes: string[] = [];
		const renderer: (string | { columns: number; rows: number })[] = [];
		const themeChanges = new TestEmitter<void>();
		const vscode = {
			EventEmitter: TestEmitter,
			window: { activeColorTheme: { kind: 2 }, onDidChangeActiveColorTheme: themeChanges.event },
			l10n: { t: (message: string, ...args: unknown[]) => message.replace(/\{(\d+)\}/g, (_, at: string) => String(args[Number(at)])) }
		};
		const load = withModules({ vscode });
		const { AgentPty } = load<typeof import('../host/terminal/agentPty')>(require.resolve('../host/terminal/agentPty'));
		const { WindowColours } = load<typeof import('../host/terminal/terminalColours')>(require.resolve('../host/terminal/terminalColours'));
		const colors = new WindowColours();
		const pty: AgentPty = new AgentPty('Fixture', undefined, (osc, rgb) => colors.learn(osc, rgb));
		pty.onDidOverrideDimensions(grid => renderer.push(grid));
		pty.onDidWrite(data => {
			if (!data.startsWith('\x1b]10;?')) { writes.push(data); renderer.push(data); }
		});
		class AgentTerminals {
			create() {
				return {
					isOpen: () => pty.isOpen,
					reveal() { if (!pty.isOpen) { pty.open({ columns: 87, rows: 31 }); } return true; },
					label: pty.label.bind(pty),
					dispose() { pty.dispose(); }, pty
				};
			}
			async finishRestore() { }
			dispose() { pty.dispose(); }
		}
		const timers = {
			setTimeout: (callback: () => void) => { retries.add(callback); return { callback, unref() { return this; } }; },
			clearTimeout: (timer?: { callback: () => void }) => { if (timer) { retries.delete(timer.callback); } }
		};
		const retry = () => {
			assert.strictEqual(retries.size, 1);
			const [callback] = retries;
			retries.delete(callback);
			callback();
		};
		const { FrameworkTerminals } = withModules({ vscode, '../terminal/agentTerminals': { AgentTerminals } }, timers)<typeof import('../host/framework/terminals')>(require.resolve('../host/framework/terminals'));
		let canSend = true;
		const ref = { machine_id: gpu, agent_id: 'a7' };
		const link: FrameworkLink = {
			stopOnClose: async () => undefined,
			connected: true,
			machineId: local,
			onDidConnect: () => none,
			async call(op) { throw new Error(`Unexpected ${op}`); },
			watch(topic) { throw new Error(`Unexpected watch ${topic}`); },
			watchAttach(args, listener) {
				const watch = { args, listener, disposed: false };
				watches.push(watch);
				return { dispose: () => { watch.disposed = true; } };
			},
			notify(op, args) {
				assert.strictEqual(op, 'agent.type');
				assert.deepStrictEqual(args.target, ref);
				assert.strictEqual(args.input.kind, 'raw');
				if (!canSend) { return false; }
				sent.push(Buffer.from(args.input.raw, 'base64').toString());
				return true;
			},
			dispose() { }
		};
		const terminals = new FrameworkTerminals(link, {
			viewer: 'VS Code: Fixture', colours: colors, media: {} as never, log: () => undefined
		});
		const run = 'remote';
		terminals.openPair({ run, name: 'Fixture', cli: 'codex', displayName: 'Codex', command: 'codex', cwd: '/work' }, { reveal: false, hidden: true });
		terminals.bind(run, { ref, address: 'a7@gpu' }, true);
		assert.strictEqual(watches.length, 0);
		await terminals.reveal(run, { preserveFocus: false });
		const draw = (listener: AttachListener, text: string, machine_id = gpu, resize: ResizeAttach = () => undefined) => listener.snapshot({
			reference: { ...ref, machine_id }, address: 'a7@gpu', redraw: Buffer.from(text).toString('base64'), size: { cols: 80, rows: 24 }
		}, resize);
		const unavailable = new DaemonError('Lost route', 'unavailable', { reason: 'unavailable' });
		const refused = watches[0].listener;
		const refusal = assert.rejects(terminals.attached(run), err => err === unavailable);
		refused.ended?.(unavailable);
		await refusal;
		retry();
		const old = watches[1].listener;
		assert.deepStrictEqual(watches[1].args().size, { cols: 87, rows: 31 });
		draw(refused, 'refused screen');
		draw(old, 'wrong machine', server);
		pty.handleInput('é');
		draw(old, 'first screen', gpu, args => attachResize.push(args));
		await terminals.attached(run);
		const contents = (text: string) => {
			if (!text.startsWith('\x1b7')) { return text; }
			assert.ok(text.startsWith('\x1b7\x1b[999;1H\x1b[1A') && text.endsWith('\x1b8'), 'the notice spans the bottom two rows and restores the cursor');
			return text.slice(2, -2).replace(/\x1b\[[0-9;]*[ABHKm]|\r/g, '');
		};
		const lost = 'The connection was lost, and Facade Code is reconnecting. Wait until it reconnects before typing, as anything typed while disconnected will not be sent.';
		assert.deepStrictEqual(writes.map(contents), [lost, 'first screen']);
		assert.deepStrictEqual(renderer.slice(-2), [{ columns: 80, rows: 24 }, 'first screen']);
		assert.deepStrictEqual(attachResize, [{ size: { cols: 87, rows: 31 }, colors: { foreground: '#cccccc', background: '#1f1f1f', cursor: '#cccccc' } }]);
		old.change({ kind: 'redraw', data: Buffer.from('resized screen').toString('base64'), size: { cols: 83, rows: 26 } });
		assert.deepStrictEqual(renderer.slice(-2), [{ columns: 83, rows: 26 }, 'resized screen']);
		assert.deepStrictEqual(pty.dimensions, { columns: 87, rows: 31 });
		pty.handleInput('while connected');
		canSend = false;
		pty.handleInput('汉'); // The socket rejected the write before the watch announced its disconnect.
		old.disconnected?.();
		canSend = true;
		pty.handleInput('😊'); // The next connection exists but its complete screen has yet to arrive.
		pty.setDimensions({ columns: 101, rows: 39 });
		pty.handleInput('\x1b]11;rgb:1919/1a1a/1b1b\x1b\\');
		assert.deepStrictEqual(watches[1].args().size, { cols: 101, rows: 39 });
		assert.strictEqual(attachResize.length, 1);
		const reconnectedResize: Parameters<ResizeAttach>[0][] = [];
		draw(old, 'reconnected screen', gpu, args => reconnectedResize.push(args));
		assert.deepStrictEqual(writes.slice(-2).map(contents), [lost, 'reconnected screen']);
		assert.deepStrictEqual(reconnectedResize[0], { size: { cols: 101, rows: 39 }, colors: { foreground: '#cccccc', background: '#191a1b', cursor: '#cccccc' } });
		vscode.window.activeColorTheme.kind = 1;
		themeChanges.fire();
		assert.deepStrictEqual(reconnectedResize[1].colors, { foreground: '#3b3b3b', background: '#ffffff', cursor: '#3b3b3b' });
		pty.handleInput('\x1b]12;rgb:abcd/88/f\x07');
		assert.strictEqual(reconnectedResize[2].colors?.cursor, '#ab88ff');
		// The agents' sync arrives while the old watch still looks current, with no later agent update to prompt a retry.
		terminals.setReachable(run, true);
		assert.strictEqual(watches.length, 2);
		old.ended?.(unavailable);
		assert.strictEqual(watches[1].disposed, true);
		retry();
		const fresh = watches[2].listener;
		draw(fresh, 'second');
		old.ended?.(unavailable);
		old.disconnected?.();
		draw(old, 'stale screen');
		pty.handleInput('after the redraw');
		assert.deepStrictEqual(watches.map(watch => watch.args()), Array(3).fill({
			target: ref, viewer: 'VS Code: Fixture', keep_scrollback: true, size: { cols: 101, rows: 39 }
		}));
		assert.deepStrictEqual(writes.map(contents), [lost, 'first screen', 'resized screen', lost, 'reconnected screen', lost, 'second']);
		assert.deepStrictEqual(sent, ['while connected', 'after the redraw']);
		assert.strictEqual(retries.size, 0);
		fresh.ended?.(unavailable);
		assert.strictEqual(retries.size, 1);
		terminals.setReachable(run, false);
		assert.strictEqual(retries.size, 0);
		terminals.setReachable(run, true);
		assert.strictEqual(watches.length, 4);
		draw(watches[3].listener, 'reachable again');
		pty.close();
		assert.strictEqual(watches[3].disposed, true);
		await terminals.reveal(run, { preserveFocus: false });
		const closed = assert.rejects(terminals.attached(run), { message: 'the terminal was closed while connecting' });
		pty.close();
		await closed;
		assert.strictEqual(watches[4].disposed, true);
		terminals.dispose();
		colors.dispose();
	});

	test('Pin recovery adopts running sessions, reconciles lost Resume replies and distinguishes removal, expiry and failure (AGENT-24)', async () => {
		const at = '2026-11-17T00:00:00.000Z';
		const root = { machine_id: gpu, agent_id: 'a7' };
		const running: AgentInfo = {
			reference: root, address: 'a7@gpu', type: 'managed', name: 'Fixture', cli: 'work', args: [], cwd: '/work',
			process: 'running', created_at: at, started_at: at, root, yolo: true, state: 'idle', tools_state: 'available', session: 'gpu-session'
		};
		const crashed: AgentInfo = { ...running, reference: { machine_id: gpu, agent_id: 'a8' }, address: 'a8@gpu', process: 'ended', state: 'ended', exit: { code: 1, at }, session: 'crashed-session' };
		const refused: AgentInfo = { ...crashed, reference: { machine_id: server, agent_id: 'a8' }, address: 'a8@server', session: 'server-session' };
		const restored: AgentInfo = { ...running, reference: { machine_id: gpu, agent_id: 'a9' }, address: 'a9@gpu', session: 'expired-session' };
		const restoredCrash: AgentInfo = { ...running, reference: crashed.reference, address: crashed.address, session: crashed.session };
		const pin = (id: string, agent: AgentInfo): FrameworkPin => ({
			id, conversation: { environment: 'local', cli: agent.cli, sessionId: agent.session },
			location: 'folder', cwd: agent.cwd, name: agent.name, machine_id: agent.reference.machine_id, agent: agent.reference.agent_id
		});
		const refusedPin = pin('refused', refused);
		const runningPin = pin('running', running);
		const crashedPin = pin('crashed', { ...crashed, session: undefined });
		const expiredRecord = pin('expired-record', { ...restored, reference: { machine_id: gpu, agent_id: 'a1' } });
		const missingSession = pin('missing-session', { ...running, reference: { machine_id: gpu, agent_id: 'a2' }, session: 'gone' });
		const deleted = pin('deleted', { ...running, reference: { machine_id: gpu, agent_id: 'a3' } });
		const missingRecord = pin('missing-record', { ...running, reference: { machine_id: gpu, agent_id: 'a4' } });
		const offline = pin('offline', { ...running, reference: { machine_id: server, agent_id: 'a7' }, session: 'remote' });
		const beforeSession = { ...running, reference: { machine_id: gpu, agent_id: 'a10' }, session: undefined };
		const beforeSessionEnd = { ...beforeSession, reference: { machine_id: gpu, agent_id: 'a11' }, process: 'ended' as const };
		const early = pin('early', beforeSession);
		const restart = { ...pin('restart', beforeSessionEnd), launch: { args: ['--model', 'example'], model: 'example' } };
		const earlier = pin('earlier', { ...beforeSessionEnd, reference: { machine_id: gpu, agent_id: 'a12' } });
		const pending = { ...pin('pending', beforeSessionEnd), restartAttempt: 'start-pending' };
		const refusal = new DaemonError("clis.work runs Codex now, but this conversation is Claude Code's; it cannot be resumed with it",
			'unsupported', { reason: 'unsupported', details: { entry: 'work' } });
		const unavailable = new DaemonError('Lost route', 'unavailable', { reason: 'unavailable' });
		const gone = new DaemonError('Session is gone', 'session_not_found', { reason: 'session_not_found' });
		const unknown = new DaemonError('Agent is unknown', 'not_found', { reason: 'not_found' });
		const load = withModules({ vscode: { env: {}, workspace: {}, EventEmitter: TestEmitter, l10n: { t: (text: string) => text } } });
		const { mayHaveRun } = load<typeof import('../host/framework/agents')>(require.resolve('../host/framework/agents'));
		const { connectionClosed, responseTimeout } = load<typeof import('../host/framework/rpc')>(require.resolve('../host/framework/rpc'));
		const closed = connectionClosed();
		const noAnswer = responseTimeout(30_000);
		const records = new Map([
			[runningPin, running], [crashedPin, crashed], [refusedPin, refused],
			[early, beforeSession], [restart, beforeSessionEnd], [pending, beforeSessionEnd],
		]);
		const effects: unknown[][] = [];
		let snapshot = [restored];
		let missingSessionAttempted = false;
		await restoreFrameworkPins([refusedPin, runningPin, crashedPin, expiredRecord, missingSession, deleted, missingRecord, offline,
			early, restart, earlier, pending], {
			isCurrent: () => true,
			lookup: async pin => {
				effects.push(['lookup', pin]);
				if (pin === offline) { throw unavailable; }
				if (pin === deleted) { return { removal: 'removed' }; }
				if (pin === expiredRecord || pin === missingSession || pin === earlier) { return { removal: 'expired' }; }
				const agent = records.get(pin);
				if (!agent) { throw unknown; }
				return { agent };
			},
			resumeExisting: async agent => {
				effects.push(['resume record', agent]);
				if (agent === refused) { throw refusal; }
				throw closed;
			},
			resumeSession: async pin => {
				effects.push(['resume session', pin]);
				if (missingSessionAttempted) { throw gone; }
				missingSessionAttempted = true;
				throw noAnswer;
			},
			restart: async pin => { effects.push(['restart', pin]); return restored; },
			opened: async (pin, agent) => { effects.push(['opened', pin, agent]); },
			removed: pin => { effects.push(['removed', pin]); },
			expired: pin => { effects.push(['expired', pin]); },
			failed: (pin, error) => { effects.push(['failed', pin, error]); },
			isMissingSession: error => error instanceof DaemonError && error.reason === 'session_not_found',
			runningWithSession: pin => {
				effects.push(['watch', pin.id, pin.conversation.sessionId]);
				return snapshot.find(agent => agent.reference.machine_id === pin.machine_id
					&& agent.cli === pin.conversation.cli && agent.session === pin.conversation.sessionId);
			},
			reconnected: async () => {
				effects.push(['reconnected']);
				snapshot = [restored, restoredCrash];
			},
			isUncertain: mayHaveRun
		});
		assert.deepStrictEqual(effects, [
			['lookup', refusedPin], ['watch', refusedPin.id, refused.session], ['resume record', refused], ['failed', refusedPin, refusal],
			['lookup', runningPin], ['opened', runningPin, running],
			['lookup', crashedPin], ['watch', crashedPin.id, crashed.session], ['resume record', crashed], ['reconnected'],
			['watch', crashedPin.id, crashed.session], ['opened', crashedPin, restoredCrash],
			['lookup', expiredRecord], ['watch', expiredRecord.id, restored.session], ['opened', expiredRecord, restored],
			['lookup', missingSession], ['watch', missingSession.id, 'gone'], ['resume session', missingSession], ['reconnected'],
			['watch', missingSession.id, 'gone'], ['resume session', missingSession], ['expired', missingSession],
			['lookup', deleted], ['removed', deleted],
			['lookup', missingRecord], ['failed', missingRecord, unknown],
			['lookup', offline], ['failed', offline, unavailable],
			['lookup', early], ['opened', early, beforeSession],
			['lookup', restart], ['restart', restart], ['opened', restart, restored],
			['lookup', earlier], ['restart', earlier], ['opened', earlier, restored],
			['lookup', pending], ['restart', pending], ['opened', pending, restored]
		]);
	});
});
