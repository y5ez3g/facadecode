/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import * as fs from 'fs';
import * as path from 'path';
import type { LocationListResult } from '../base/frameworkProtocol';
import type { WorkspaceFolderInfo } from '../core/ports';
import { tempDir } from './util';
import { TestEmitter, withModules } from './withModules';

const SHOP: WorkspaceFolderInfo = { index: 0, name: 'shop', uri: 'file:///shop', path: '/shop' };
const HOST = 'local-id';

suite('Workspace locations (PICK-55)', () => {
	const vscode = {
		EventEmitter: TestEmitter,
		Uri: {
			parse: () => ({ with: ({ path }: { path: string }) => ({ toString: () => `file://${path}` }) }),
			file: (path: string) => ({ path })
		}
	};
	const { FrameworkLocations, folderGone } = withModules({ vscode })<typeof import('../host/framework/catalog')>(require.resolve('../host/framework/catalog'));

	test('PICK-13, PICK-54, PICK-55: the watch learns new folders and refreshes the workspace for local arrivals outside it', async () => {
		const worktree = '/shop.worktrees/handoff';
		const main: LocationListResult['locations'][number] = { location_id: 'loc-main', path: SHOP.path, label: 'shop', kind: 'main', source_folder: SHOP.path };
		let rows = [main];
		const sub = path.join(SHOP.path, 'src');
		const reads: unknown[] = [];
		const locations = new FrameworkLocations({
			hostMachineId: () => HOST,
			folders: () => [SHOP],
			onDidChangeFolders: new TestEmitter<void>().event,
			list: async args => {
				reads.push(args);
				const folder = args.folders?.[0] ?? assert.fail('expected folder');
				return { locations: folder === SHOP.path ? rows : [{ location_id: 'other', path: folder, label: folder, kind: 'folder' }] };
			},
			log: { event: assert.fail },
			gone: async () => false
		});
		try {
			await locations.refresh();
			rows = [main, { location_id: 'loc-handoff', path: worktree, label: 'handoff', kind: 'worktree', source_folder: SHOP.path }];
			await Promise.all([locations.agentAt(HOST, sub), locations.agentAt(HOST, sub), locations.agentAt('gpu-id', worktree)]);
			await locations.agentAt('gpu-id', worktree);
			assert.equal(locations.locationAt('gpu-id', worktree)?.kind, 'folder');
			assert.equal(locations.locationAt(HOST, sub)?.kind, 'folder');
			assert.equal(locations.placeOf('gpu-id', '/checked-but-unknown').kind, 'folder');
			await locations.agentAt(HOST, worktree);
			assert.deepStrictEqual(locations.workspaceLocations().map(location => location.path), [SHOP.path, worktree]);
			assert.deepStrictEqual(reads, [
				{ folders: [SHOP.path] }, { folders: [sub] }, { folders: [worktree], scope: { kind: 'machine', machine: 'gpu-id' } }, { folders: [SHOP.path] }
			]);
		} finally {
			locations.dispose();
		}
	});

	test('PICK-54: a worktree\'s location names its repository\'s main folder, which leads it in the pickers - from the workspace\'s read and from a folder read on another machine', async () => {
		const main: LocationListResult['locations'][number] = { location_id: 'loc-main', path: SHOP.path, label: 'shop', kind: 'main', source_folder: SHOP.path };
		const worktree: LocationListResult['locations'][number] = { location_id: 'loc-fix', path: '/shop.worktrees/fix', label: 'fix', kind: 'worktree', source_folder: SHOP.path };
		const locations = new FrameworkLocations({
			hostMachineId: () => HOST,
			folders: () => [SHOP],
			onDidChangeFolders: new TestEmitter<void>().event,
			list: async args => args.scope?.kind === 'machine'
				? { locations: [{ location_id: 'r-main', path: '/home/ada/app', label: 'app', kind: 'main' }, { location_id: 'r-wt', path: '/home/ada/app.wt/ui', label: 'ui', kind: 'worktree' }] }
				: { locations: [main, worktree] },
			log: { event: assert.fail },
			gone: async () => false
		});
		try {
			await locations.refresh();
			// PICK-54: a watch arrival learns the remote repository without opening a picker.
			assert.strictEqual(locations.locationAt('gpu-id', '/home/ada/app.wt/ui'), undefined);
			await locations.agentAt('gpu-id', '/home/ada/app.wt/ui');
			assert.strictEqual(locations.placeOf('gpu-id', '/home/ada/app.wt/ui').mainPath, '/home/ada/app');
			const remote = await locations.readFolder('gpu-id', '/home/ada/app.wt/ui');
			assert.deepStrictEqual(remote.checkouts?.map(each => [each.machine, each.kind, each.path]), [
				['gpu-id', 'main', '/home/ada/app'], ['gpu-id', 'worktree', '/home/ada/app.wt/ui']
			]);
			assert.deepStrictEqual([
				locations.workspaceLocations().map(each => [each.path, each.kind, each.repository, each.mainPath]),
				[remote.location.path, remote.location.repository, remote.location.mainPath, remote.repository]
			], [
				[[SHOP.path, 'main', undefined, undefined], [worktree.path, 'worktree', 'shop', SHOP.path]],
				['/home/ada/app.wt/ui', 'app', '/home/ada/app', 'app']
			]);
		} finally {
			locations.dispose();
		}
	});

	test('PICK-27, PICK-28: choosing an alias of the main checkout never substitutes another worktree for it', async () => {
		const temp = tempDir('fc-location-alias-');
		const main = path.join(temp.dir, 'shop');
		const alias = path.join(temp.dir, 'shop-link');
		fs.mkdirSync(main);
		fs.symlinkSync(main, alias, process.platform === 'win32' ? 'junction' : 'dir');
		const canonical = fs.realpathSync.native(main);
		const locations = new FrameworkLocations({
			hostMachineId: () => HOST, folders: () => [], onDidChangeFolders: new TestEmitter<void>().event,
			list: async () => ({ locations: [
				{ location_id: 'main', path: canonical, kind: 'main', label: 'main' },
				{ location_id: 'other', path: path.join(temp.dir, 'unrelated'), kind: 'worktree', label: 'other' }
			] }),
			log: { event: assert.fail },
			gone: async () => false
		});
		try {
			const local = await locations.readFolder(HOST, alias);
			assert.deepStrictEqual([local.location.path, local.repository], [canonical, 'shop']);
			// Even an identical spelling on this host supplies no evidence about the peer's symbolic links.
			const peer = await locations.readFolder('gpu', alias);
			assert.deepStrictEqual([peer.location.path, peer.repository, peer.checkouts], [alias, 'shop', undefined]);
		} finally {
			locations.dispose();
			temp.remove();
		}
	});

	test('PICK-55: agents arriving while a read runs, as a window\'s first agents do during its first read, make one more read for all of them', async () => {
		const main: LocationListResult['locations'][number] = { location_id: 'loc-main', path: SHOP.path, label: 'shop', kind: 'main', source_folder: SHOP.path };
		let answerFirst = () => { };
		const first = new Promise<void>(resolve => { answerFirst = resolve; });
		let reads = 0;
		const locations = new FrameworkLocations({
			hostMachineId: () => HOST,
			folders: () => [SHOP],
			onDidChangeFolders: new TestEmitter<void>().event,
			list: async args => {
				if (args.folders?.[0] === SHOP.path && ++reads === 1) { await first; }
				return { locations: [main] };
			},
			log: { event: assert.fail },
			gone: async () => false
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

	test('PICK-25, PICK-55: a failed workspace read tries each folder and reports the original error if all fail', async () => {
		const guide: WorkspaceFolderInfo = { index: 1, name: 'guide', uri: 'file:///guide', path: '/guide' };
		const calls: unknown[] = [];
		const unavailable = new Error('workspace unavailable');
		const locations = new FrameworkLocations({
			hostMachineId: () => HOST,
			folders: () => [SHOP, guide],
			onDidChangeFolders: new TestEmitter<void>().event,
			list: async args => {
				calls.push(args);
				throw args.folders?.length === 2 ? unavailable : new Error('folder unavailable');
			},
			log: { event: assert.fail },
			gone: async () => false
		});
		try {
			await assert.rejects(locations.refresh(), { message: unavailable.message });
			assert.deepStrictEqual(calls, [{ folders: [SHOP.path, guide.path] }, { folders: [SHOP.path] }, { folders: [guide.path] }]);
		} finally {
			locations.dispose();
		}
	});

	test('PICK-25, PICK-56: a workspace folder deleted since the window opened has no locations, alone or beside one that reads, and its read fails nothing; one that is there and cannot be read still does', async () => {
		const guide: WorkspaceFolderInfo = { index: 1, name: 'guide', uri: 'file:///guide', path: '/guide' };
		const main: LocationListResult['locations'][number] = { location_id: 'loc-main', path: SHOP.path, label: 'shop', kind: 'main', source_folder: SHOP.path };
		let folders = [guide];
		let deleted = new Set([guide.path]);
		const logged: string[] = [];
		const missing = (folder: string) => new Error(`the folder ${folder} does not exist`);
		const locations = new FrameworkLocations({
			hostMachineId: () => HOST,
			folders: () => folders,
			onDidChangeFolders: new TestEmitter<void>().event,
			list: async args => {
				const gone = (args.folders ?? []).find(folder => deleted.has(folder));
				if (gone !== undefined) { throw missing(gone); }
				return { locations: args.folders?.includes(SHOP.path) ? [main] : [] };
			},
			log: { event: line => logged.push(line) },
			gone: async folder => deleted.has(folder)
		});
		try {
			await locations.refresh();
			const alone = [locations.workspaceLocations().length, [...logged]];
			folders = [SHOP, guide];
			logged.length = 0;
			await locations.refresh();
			const beside = [locations.workspaceLocations().map(location => location.path), [...logged]];
			// There, but its read fails: the Location step says why (PICK-25)
			folders = [guide];
			deleted = new Set();
			const unreadable = new Error('permission denied');
			const failing = new FrameworkLocations({
				hostMachineId: () => HOST, folders: () => folders, onDidChangeFolders: new TestEmitter<void>().event,
				list: async () => { throw unreadable; }, log: { event: assert.fail }, gone: async () => false
			});
			try {
				await assert.rejects(failing.refresh(), { message: unreadable.message });
			} finally {
				failing.dispose();
			}
			assert.deepStrictEqual({ alone, beside }, {
				alone: [0, ['Workspace folder /guide no longer exists: it has no working locations.']],
				beside: [[SHOP.path], ['Workspace folder /guide no longer exists: it has no working locations.']]
			});
		} finally {
			locations.dispose();
		}
	});

	test('PICK-56: a folder is gone where it is not on the disk or is no folder now; one that is there is not', async () => {
		const { dir, remove } = tempDir('facade-gone-');
		try {
			const file = path.join(dir, 'file');
			fs.writeFileSync(file, '');
			assert.deepStrictEqual(await Promise.all([dir, file, path.join(dir, 'deleted'), path.join(file, 'below')].map(folderGone)), [false, true, true, true]);
		} finally {
			remove();
		}
	});
});
