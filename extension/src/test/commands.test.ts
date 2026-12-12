/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import type { RunFacts } from '../core/ports';
import { withModules } from './withModules';

const RUN = `run-${'3'.padStart(32, '0')}`;

const FACTS: RunFacts = {
	id: RUN, alias: '#a3', name: 'Ada Lovelace', cli: 'claude', displayName: 'Claude Code', command: 'claude', location: 'loc-main', cwd: '/shop', environment: 'local',
	yolo: true, createdAt: 1, pid: 7, startedAt: 2, activity: 'working', reporting: true,
	root: RUN, origin: 'human', tools: 'not_injected'
};

suite('Facade Framework agent command targets (CMD-7, VIEW-44)', () => {
	test('VIEW-44: Stop All immediately stops just the chosen group, including Pinned, without a dialog', async () => {
		const stopped: string[] = [];
		const groups = new Map([['pc/shop', ['one', 'two']], ['pinned', ['gpu/three', 'pc/four']]]);
		const model = { projectMembers: (key: string) => groups.get(key) ?? [] };
		const vscode = { window: { showWarningMessage: () => assert.fail('Stop All must not prompt') } };
		const { stopProjectAgents } = withModules({ vscode })<typeof import('../ui/commands/panel')>(require.resolve('../ui/commands/panel'));
		const stop = async (run: string) => { stopped.push(run); };
		await stopProjectAgents(model, 'other/shop', stop);
		assert.deepStrictEqual(stopped, []);
		await stopProjectAgents(model, 'pc/shop', stop);
		assert.deepStrictEqual(stopped, ['one', 'two']);
		await stopProjectAgents(model, 'pinned', stop);
		assert.deepStrictEqual(stopped, ['one', 'two', 'gpu/three', 'pc/four']);
	});

	test('VIEW-44: a card\'s menu names its exact run, including same-numbered agents on two machines; the palette acts on the selected card', async () => {
		const done: unknown[][] = [];
		const renames: unknown[] = [];
		const local = { ...FACTS, id: 'workstation/a3', alias: 'a3', address: 'a3@workstation', pinnable: true };
		const remote = { ...FACTS, id: 'devbox/a3', alias: 'a3', address: 'a3@0f12abcd', pin: 'pin-remote' } satisfies RunFacts;
		const entries = new Map<string, RunFacts>([[local.id, local], [remote.id, remote]]);
		const api = { l10n: { t: (value: string, ...args: unknown[]) => value.replace(/\{(\d+)\}/g, (_, n) => String(args[Number(n)])) } };
		const { agentActions, targetOf } = withModules({ vscode: api, '../pickers/stepping': {
			Flow: class { async text(options: unknown) { renames.push(options); return '  New name  '; } close() { } }
		} })<typeof import('../ui/commands/agent')>(require.resolve('../ui/commands/agent'));
		const agents = { get: (id: string) => entries.get(id) };
		const model = { selectedAgent: () => ({ run: local.id, canMoveUp: false, canMoveDown: false }) } as never;
		const card = { webview: 'facade.agents', webviewSection: 'agent', run_id: remote.id, preventDefaultContextMenuItems: true };
		assert.deepStrictEqual([targetOf(card, model, agents, false), targetOf(undefined, model, agents, true), targetOf(undefined, model, agents, false),
			targetOf({ run_id: 'gone/a9' }, model, agents, true)], [remote.id, local.id, undefined, undefined]);
		assert.throws(() => targetOf({ run: remote.id }, model, agents, true), /run_id/);
		const actions = agentActions({
			agents: {
				...agents,
				stop: async id => { done.push(['stop', id]); },
				setPinned: async (id, value) => { done.push(['pin', id, value]); },
				rename: async (id, name) => { done.push(['rename', id, name]); }
			},
			repeated: () => false,
			notifyError: text => assert.fail(text)
		});
		// A pinned card is not pinned again
		await actions.setPinned(remote.id, true);
		assert.strictEqual(done.length, 0);
		await actions.stopAgent(local.id);
		await actions.setPinned(local.id, true);
		await actions.setPinned(remote.id, false);
		await actions.renameAgent(remote.id);
		entries.set(remote.id, { ...remote, address: undefined, name: '' });
		await actions.renameAgent(remote.id);
		assert.deepStrictEqual(done, [
			['stop', local.id], ['pin', local.id, true], ['pin', remote.id, false], ['rename', remote.id, 'New name'], ['rename', remote.id, 'New name']
		]);
		assert.deepStrictEqual(renames, [
			{ title: 'Rename Agent · a3@0f12abcd', value: remote.name, placeholder: 'Enter a new name or leave blank to use a random name' },
			{ title: 'Rename Agent', value: '', placeholder: 'Enter a new name or leave blank to use a random name' }
		]);
	});

	test('AGENT-18, EXT-12: a Pin or Unpin from a card that fails says Could not pin {0}: {1}. or Could not unpin {0}: {1}.', async () => {
		const said: string[] = [];
		const unpinned = { ...FACTS, id: 'workstation/a3', address: 'a3@workstation', pinnable: true };
		const pinned = { ...FACTS, id: 'workstation/a4', address: 'a4@workstation', pin: 'pin-a4' } satisfies RunFacts;
		const entries = new Map<string, RunFacts>([[unpinned.id, unpinned], [pinned.id, pinned]]);
		const api = { l10n: { t: (value: string, ...args: unknown[]) => value.replace(/\{(\d+)\}/g, (_, n) => String(args[Number(n)])) } };
		const { agentActions } = withModules({ vscode: api })<typeof import('../ui/commands/agent')>(require.resolve('../ui/commands/agent'));
		const actions = agentActions({
			agents: {
				get: id => entries.get(id),
				stop: async () => assert.fail('no stop'),
				rename: async () => assert.fail('no rename'),
				setPinned: async () => { throw new Error('the disk is full.'); }
			},
			repeated: () => false,
			notifyError: text => said.push(text)
		});
		await actions.setPinned(unpinned.id, true);
		await actions.setPinned(pinned.id, false);
		assert.deepStrictEqual(said, ['Facade Code could not pin Ada Lovelace: the disk is full. Fix the reported problem and try again.', 'Facade Code could not unpin Ada Lovelace: the disk is full. Fix the reported problem and try again.']);
	});
});
