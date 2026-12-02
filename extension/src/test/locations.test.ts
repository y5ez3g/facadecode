/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import * as path from 'path';
import type { LocationListResult } from '../base/frameworkProtocol';
import type { WorkspaceFolderInfo } from '../core/ports';
import { TestEmitter, withModules } from './withModules';

const SHOP: WorkspaceFolderInfo = { index: 0, name: 'shop', uri: 'file:///shop', path: '/shop' };
const HOST = 'local-id';

suite('Workspace locations (WORKTREES-1.3)', () => {
	const vscode = {
		EventEmitter: TestEmitter,
		Uri: {
			parse: () => ({ with: ({ path }: { path: string }) => ({ toString: () => `file://${path}` }) }),
			file: (path: string) => ({ path })
		}
	};
	const { FrameworkLocations } = withModules({ vscode })<typeof import('../host/framework/catalog')>(require.resolve('../host/framework/catalog'));

	test('PANEL-2.3, WORKTREES-1.3: an agent appearing outside every workspace location reads them again, so a worktree that Shell or another window made joins This Workspace; one inside them or on another machine reads nothing', async () => {
		const worktree = '/shop.worktrees/handoff';
		const main: LocationListResult['locations'][number] = { location_id: 'loc-main', path: SHOP.path, label: 'shop', kind: 'main', source_folder: SHOP.path };
		let rows = [main];
		let reads = 0;
		const locations = new FrameworkLocations({
			hostMachineId: () => HOST,
			folders: () => [SHOP],
			onDidChangeFolders: new TestEmitter<void>().event,
			list: async () => { reads++; return { locations: rows }; },
			log: { event: assert.fail }
		});
		try {
			await locations.refresh();
			rows = [main, { location_id: 'loc-handoff', path: worktree, label: 'handoff', kind: 'worktree', source_folder: SHOP.path }];
			await locations.agentAt(HOST, path.join(SHOP.path, 'src'));
			await locations.agentAt('gpu-id', worktree);
			assert.strictEqual(reads, 1);
			await locations.agentAt(HOST, worktree);
			assert.deepStrictEqual([reads, locations.workspaceLocations().map(location => location.path)], [2, [SHOP.path, worktree]]);
		} finally {
			locations.dispose();
		}
	});

	test('WORKTREES-1.3: agents arriving while a read runs, as a window\'s first agents do during its first read, make one more read for all of them', async () => {
		const main: LocationListResult['locations'][number] = { location_id: 'loc-main', path: SHOP.path, label: 'shop', kind: 'main', source_folder: SHOP.path };
		let answerFirst = () => { };
		const first = new Promise<void>(resolve => { answerFirst = resolve; });
		let reads = 0;
		const locations = new FrameworkLocations({
			hostMachineId: () => HOST,
			folders: () => [SHOP],
			onDidChangeFolders: new TestEmitter<void>().event,
			list: async () => { if (++reads === 1) { await first; } return { locations: [main] }; },
			log: { event: assert.fail }
		});
		try {
			const firstRead = locations.refresh();
			await Promise.resolve();
			const arrivals = ['/elsewhere/a', '/elsewhere/b', '/elsewhere/c'].map(folder => locations.agentAt(HOST, folder));
			await Promise.resolve();
			assert.strictEqual(reads, 1);
			answerFirst();
			await Promise.all([firstRead, ...arrivals]);
			assert.strictEqual(reads, 2);
		} finally {
			locations.dispose();
		}
	});
});
