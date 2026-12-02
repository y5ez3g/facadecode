/*---------------------------------------------------------------------------------------------
 *  Copyright (c) Microsoft Corporation. All rights reserved.
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import { spawn, spawnSync } from 'child_process';
import { getEventListeners, once } from 'events';
import * as fs from 'fs';
import * as path from 'path';
import { sleepSync, timeout, untilAnswered } from '../base/async';
import { codeOf, messageOf } from '../base/errors';
import { canonicalFolder, compactPath, FileChangedError, folderKeyOf, formatJson, homeRelative, isEqualPath, JsonFile, jsonLayoutOf, readJsonFile, realFolderOf, replaceFile, updateJsonFile, writeJsonFile } from '../base/files';
import { isJsonObject } from '../base/json';
import { disposeAll } from '../base/lifecycle';
import { LockTimeout, removeLockIfUnchanged, withFileLock, withLongFileLock } from '../base/lock';
import { isProcessRunning, processStartTime } from '../base/system';

/** The id of a process that ran and ended: no process has it now, unless one was given it since. */
const ENDED_PID = spawnSync(process.execPath, ['-e', '']).pid ?? 0;
import { cutNextWriteShort, outcomeOf, replaceFsFunction, tempDir } from './util';

const BOM = String.fromCharCode(0xfeff);

suite('Base: errors, JSON values, processes and promises', () => {

	test('worktree path previews fit 40 graphemes with native roots and an identifiable destination', () => {
		assert.strictEqual(compactPath('/home/ada/repo.worktrees/fix', '/home/ada', 'linux'), '~/repo.worktrees/fix');
		assert.strictEqual(compactPath('/home/adam/repo', '/home/ada', 'linux'), '/home/adam/repo');
		for (const [file, platform, root] of [
			['/home/ada/projects/a-very-long-parent-folder/repo.worktrees/fix', 'linux', '~/'],
			['/var/projects/a-very-long-parent-folder/repo.worktrees/fix', 'darwin', '/'],
			['C:/projects/a-very-long-parent-folder/repo.worktrees/fix', 'win32', 'C:/'],
			['C:\\projects\\a-very-long-parent-folder\\repo.worktrees\\fix', 'win32', 'C:\\'],
			['\\\\server\\share\\a-very-long-parent-folder\\repo.worktrees\\fix', 'win32', '\\\\server\\share\\']
		] as const) {
			const shown = compactPath(file, '/home/ada', platform);
			assert.ok(shown.startsWith(root), shown);
			assert.ok(shown.endsWith('fix'), shown);
			assert.ok(shown.length <= 40, shown);
			assert.ok(shown.includes('…'), shown);
		}
		const cluster = '👩🏽‍💻';
		const file = `/home/ada/${cluster.repeat(45)}/${'e\u0301'.repeat(45)}-end`;
		const shown = compactPath(file, '/home/ada', 'linux');
		assert.ok([...new Intl.Segmenter(undefined, { granularity: 'grapheme' }).segment(shown)].length <= 40);
		assert.ok(shown.endsWith('-end'), shown);
		assert.ok(shown.includes(cluster), shown);
		assert.ok(!shown.includes('\ufffd'), shown);
	});

	test('disposing a list disposes each, in order: one that throws is said, and the rest are disposed all the same - a deactivation stopped at the first left the window\'s subscriptions and the record open (C4)', () => {
		const seen: string[] = [];
		disposeAll([
			{ dispose: () => seen.push('first') },
			{ dispose: () => { throw new Error('it broke'); } },
			{ dispose: () => seen.push('last') }
		], err => seen.push(`said: ${messageOf(err)}`));

		assert.deepStrictEqual(seen, ['first', 'said: it broke', 'last']);
	});

	test('what was thrown is read whatever it is: an Error, a Node error by its code, or a value thrown as it is', () => {
		const coded = Object.assign(new Error('gone'), { code: 'ENOENT' });

		assert.deepStrictEqual({
			messages: [messageOf(new Error('broke')), messageOf('just words'), messageOf(undefined)],
			codes: [codeOf(coded), codeOf(new Error('no code')), codeOf('ENOENT'), codeOf(Object.assign(new Error('odd'), { code: 7 }))]
		}, {
			messages: ['broke', 'just words', 'undefined'],
			codes: ['ENOENT', undefined, undefined, undefined]
		});
	});

	test('a parsed JSON value is an object when it is neither null nor a list', () => {
		assert.deepStrictEqual([{}, { a: 1 }, null, [], 'x', 1].map(isJsonObject), [true, true, false, false, false, false]);
	});

	test('a process runs while it can be signalled, or is another user\'s; a PID that is no process\'s does not', () => {
		assert.deepStrictEqual([isProcessRunning(process.pid), isProcessRunning(0), isProcessRunning(-1), isProcessRunning(1.5), isProcessRunning(2 ** 30)], [true, false, false, false, false]);
	});

	test('a wait ends as soon as it is cancelled, as cancelled, and one cancelled before it began does not begin; one that runs its course leaves no listener behind', async () => {
		const cancelled = new AbortController();
		const started = Date.now();
		const long = outcomeOf(timeout(10_000, cancelled.signal));
		cancelled.abort();
		const ran = new AbortController();
		await timeout(10, ran.signal);

		assert.deepStrictEqual({
			long: await long,
			atOnce: Date.now() - started < 1000,
			before: await outcomeOf(timeout(10, cancelled.signal)),
			listeners: getEventListeners(ran.signal, 'abort').length
		}, { long: 'CANCELLED: Cancelled', atOnce: true, before: 'CANCELLED: Cancelled', listeners: 0 });
	});

	test('what is tried until it answers is tried again after a call that fails as after one that does not answer, its waits doubling up to their most, and stops when told (RULES-4.1)', async () => {
		const waits: number[] = [];
		const failures: string[] = [];
		const answers: (() => Promise<number | undefined>)[] = [
			() => Promise.reject(new Error('EBUSY: resource busy or locked')),
			() => Promise.resolve(undefined),
			() => Promise.resolve(undefined),
			() => Promise.resolve(7)
		];
		let calls = 0;
		const answered = await untilAnswered(() => answers[calls++](), { first: 10, most: 25, stopped: () => false, failed: err => failures.push(messageOf(err)), wait: async ms => void waits.push(ms) });
		let stopping = 0;
		const given = await untilAnswered(() => Promise.resolve(undefined), { first: 10, most: 25, stopped: () => ++stopping > 2, failed: () => undefined, wait: async () => undefined });
		assert.deepStrictEqual({ answered, calls, waits, failures, given, stopping }, { answered: 7, calls: 4, waits: [10, 20, 25], failures: ['EBUSY: resource busy or locked'], given: undefined, stopping: 3 });
	});

	test('a synchronous wait blocks for as long as it is asked', () => {
		const start = Date.now();
		sleepSync(50);

		assert.strictEqual(Date.now() - start >= 45, true);
	});
});

suite('Base: files', () => {

	let temp: { dir: string; remove(): void };

	setup(() => {
		temp = tempDir('facade-files-');
	});

	teardown(() => {
		temp.remove();
	});

	test('two paths name the same file however they are written, and whatever their case where case does not matter; a folder\'s real path is its own', () => {
		const caseless = process.platform === 'win32' || process.platform === 'darwin';
		const folder = path.join(temp.dir, 'Lab');
		fs.mkdirSync(folder);

		assert.deepStrictEqual({
			same: [isEqualPath('/lab/a/../b', '/lab/b'), isEqualPath('/Lab/B', '/lab/b'), isEqualPath('/lab/b', '/lab/c')],
			real: canonicalFolder(caseless ? folder.toLowerCase() : folder) === folder,
			missing: canonicalFolder(path.join(temp.dir, 'gone', '..', 'none')) === path.join(temp.dir, 'none')
		}, { same: [true, caseless, false], real: true, missing: true });
	});

	test('a path is said with the home folder as ~, as VS Code says it - not on Windows, and not a folder beside the home folder', () => {
		assert.deepStrictEqual([
			homeRelative('/home/ada/Desktop/shop', '/home/ada', 'linux'),
			homeRelative('/home/ada', '/home/ada', 'linux'),
			homeRelative('/home/adam/shop', '/home/ada', 'linux'),
			homeRelative('/tmp/shop', '/home/ada', 'linux'),
			homeRelative('C:\\Users\\ada\\shop', 'C:\\Users\\ada', 'win32')
		], ['~/Desktop/shop', '~', '/home/adam/shop', '/tmp/shop', 'C:\\Users\\ada\\shop']);
	});

	test('a folder named through a link is the folder it points to - one not made yet, or deleted, where its parent\'s real path puts it', function () {
		const real = path.join(temp.dir, 'real');
		const link = path.join(temp.dir, 'link');
		const repo = path.join(real, 'repo');
		fs.mkdirSync(repo, { recursive: true });
		try {
			// As /tmp is /private/tmp on macOS
			fs.symlinkSync(real, link, 'junction');
		} catch (err) {
			// Windows lets only an administrator, or Developer Mode, make one.
			if (codeOf(err) === 'EPERM') {
				this.skip();
			}
			throw err;
		}
		const linked = path.join(link, 'repo');

		assert.deepStrictEqual({
			real: realFolderOf(linked),
			notMade: realFolderOf(path.join(linked, 'not', 'made')),
			sameKey: folderKeyOf(linked) === folderKeyOf(repo)
		}, {
			real: repo,
			notMade: path.join(repo, 'not', 'made'),
			sameKey: true
		});
	});

	test('a file replaced in one step holds the new content, keeps its permissions, and leaves nothing beside it; a new one is made with its folder', () => {
		const file = path.join(temp.dir, 'settings.json');
		fs.writeFileSync(file, 'old', { mode: 0o644 });
		replaceFile(file, 'new');
		const made = path.join(temp.dir, 'deep', 'er', 'made.json');
		replaceFile(made, 'made');

		assert.deepStrictEqual({
			content: fs.readFileSync(file, 'utf8'),
			mode: process.platform === 'win32' || (fs.statSync(file).mode & 0o777) === 0o644,
			made: fs.readFileSync(made, 'utf8'),
			left: fs.readdirSync(temp.dir).sort()
		}, { content: 'new', mode: true, made: 'made', left: ['deep', 'settings.json'] });
	});

	test('a file whose new content the disk took only part of is left as it was, with nothing beside it', () => {
		const file = path.join(temp.dir, 'settings.json');
		fs.writeFileSync(file, 'old');
		const restore = cutNextWriteShort();
		let failed = 'replaced';
		try {
			replaceFile(file, 'new content');
		} catch (err) {
			failed = codeOf(err) ?? messageOf(err);
		} finally {
			restore();
		}

		assert.deepStrictEqual({ failed, content: fs.readFileSync(file, 'utf8'), left: fs.readdirSync(temp.dir) }, { failed: 'ENOSPC', content: 'old', left: ['settings.json'] });
	});

	test('a link is followed: what it points to is replaced, and it stays a link', function () {
		const real = path.join(temp.dir, 'real.json');
		const link = path.join(temp.dir, 'link.json');
		fs.writeFileSync(real, 'old');
		try {
			fs.symlinkSync(real, link, 'file');
		} catch (err) {
			// Windows lets only an administrator, or Developer Mode, make one.
			if (codeOf(err) === 'EPERM') {
				this.skip();
			}
			throw err;
		}
		replaceFile(link, 'new');

		assert.deepStrictEqual({ real: fs.readFileSync(real, 'utf8'), link: fs.lstatSync(link).isSymbolicLink(), left: fs.readdirSync(temp.dir).sort() }, { real: 'new', link: true, left: ['link.json', 'real.json'] });
	});

	test('on Windows, a file another program holds open for a moment is replaced once it lets go', async function () {
		if (process.platform !== 'win32') {
			this.skip();
		}
		this.timeout(30_000);
		const file = path.join(temp.dir, 'held.json');
		fs.writeFileSync(file, 'old');
		// Opened sharing nothing, as a scanner may hold it, for a quarter of a second: until then it cannot be replaced.
		// Direct sleep avoids counting PowerShell's first module import as part of the intended 250 ms hold.
		const script = '$file = [System.IO.File]::Open($env:HELD, \'Open\', \'Read\', \'None\'); [Console]::Out.Write(\'held\'); [Console]::Out.Flush(); [System.Threading.Thread]::Sleep(250); $file.Close()';
		// Allow cold PowerShell startup separately from the 250 ms hold, and subscribe before awaiting its output.
		const holder = spawn('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script], { env: { ...process.env, HELD: file }, windowsHide: true, timeout: 20_000 });
		const exited = once(holder, 'close');
		let errors = '';
		holder.stderr.on('data', data => { errors += data; });
		try {
			await Promise.race([once(holder.stdout, 'data'), exited.then(([code, signal]) => { throw new Error(`File holder closed before acquiring the lock (${code ?? signal}): ${errors}`); })]);
			// A rename over it fails while it is held: replaceFile gets through only by trying again.
			const probe = path.join(temp.dir, 'probe');
			fs.writeFileSync(probe, 'probe');
			let whileHeld = 'renamed';
			try {
				fs.renameSync(probe, file);
			} catch (err) {
				whileHeld = codeOf(err) ?? messageOf(err);
			}
			fs.rmSync(probe, { force: true });
			replaceFile(file, 'new');
			assert.strictEqual((await exited)[0], 0, errors);

			assert.deepStrictEqual({ whileHeld, content: fs.readFileSync(file, 'utf8'), left: fs.readdirSync(temp.dir) }, { whileHeld: 'EPERM', content: 'new', left: ['held.json'] });
		} finally {
			holder.kill();
		}
	});

	test('a JSON file is read with the layout it has - its byte order mark, line endings, indentation and final newline - and written back in it', () => {
		const file = path.join(temp.dir, 'theirs.json');
		const theirs = `${BOM}{\r\n    "a": 1,\r\n    "b": [\r\n        "x"\r\n    ]\r\n}`;
		fs.writeFileSync(file, theirs);
		const read = readJsonFile(file);
		if (read.kind !== 'object') {
			assert.fail(`read as ${read.kind}`);
		}
		writeJsonFile(file, { ...read.value, c: true }, read.layout);

		assert.deepStrictEqual({
			layout: read.layout,
			written: fs.readFileSync(file, 'utf8'),
			tabs: jsonLayoutOf('{\n\t"a": 1\n}\n'),
			flat: jsonLayoutOf('{}'),
			fresh: formatJson({ a: 1 })
		}, {
			layout: { byteOrderMark: true, lineEnding: '\r\n', indent: 4, finalNewline: false },
			written: `${BOM}{\r\n    "a": 1,\r\n    "b": [\r\n        "x"\r\n    ],\r\n    "c": true\r\n}`,
			tabs: { byteOrderMark: false, lineEnding: '\n', indent: '\t', finalNewline: true },
			flat: { byteOrderMark: false, lineEnding: '\n', indent: 2, finalNewline: false },
			fresh: '{\n  "a": 1\n}\n'
		});
	});

	/** Makes another program write `file` as Facade Extension writes its new one, `times` times, each time to a size it did not have. */
	function writtenMeanwhile(file: string, times: number): () => void {
		let count = 0;
		return replaceFsFunction('writeFileSync', original => (target, data, options) => {
			original(target, data, options);
			if (typeof target === 'number' && count < times) {
				count++;
				original(file, `{"theirs": ${'9'.repeat(count + 1)}}\n`);
			}
		});
	}

	test('a JSON file another program writes too is read again when it wrote the file meanwhile, so that what it wrote is kept; one that goes on changing throws, and Facade Extension writes nothing', () => {
		const file = path.join(temp.dir, 'settings.json');
		fs.writeFileSync(file, '{"theirs": 1}\n');
		const ours = (read: JsonFile) => read.kind === 'object' ? { outcome: 'written', write: { ...read.value, ours: true } } : { outcome: read.kind };
		let restore = writtenMeanwhile(file, 1);
		let once: string;
		try {
			once = updateJsonFile(file, ours);
		} finally {
			restore();
		}
		const kept = JSON.parse(fs.readFileSync(file, 'utf8'));
		restore = writtenMeanwhile(file, 10);
		let always = 'written';
		try {
			updateJsonFile(file, ours);
		} catch (err) {
			always = err instanceof FileChangedError ? 'changed' : messageOf(err);
		} finally {
			restore();
		}

		assert.deepStrictEqual({ once, kept, always, theirs: JSON.parse(fs.readFileSync(file, 'utf8')), left: fs.readdirSync(temp.dir) }, {
			once: 'written',
			kept: { theirs: 99, ours: true },
			always: 'changed',
			theirs: { theirs: 9999 },
			left: ['settings.json']
		});
	});

	test('a JSON file written while it is read is read again', () => {
		const file = path.join(temp.dir, 'settings.json');
		fs.writeFileSync(file, '{"theirs": 1}\n');
		let once = true;
		const restore = replaceFsFunction('readFileSync', original => ((...args: Parameters<typeof fs.readFileSync>) => {
			const text = original(...args);
			if (once && args[0] === file) {
				once = false;
				fs.writeFileSync(file, '{"theirs": 22}\n');
			}
			return text;
		}) as typeof fs.readFileSync);
		let read: JsonFile;
		try {
			read = readJsonFile(file);
		} finally {
			restore();
		}

		assert.deepStrictEqual(read.kind === 'object' ? read.value : read.kind, { theirs: 22 });
	});

	test('a JSON file that is missing, not JSON, not an object or not readable is told apart', () => {
		const at = (name: string, content?: string) => {
			const file = path.join(temp.dir, name);
			if (content !== undefined) {
				fs.writeFileSync(file, content);
			}
			return readJsonFile(file).kind;
		};
		fs.mkdirSync(path.join(temp.dir, 'folder.json'));

		assert.deepStrictEqual([at('missing.json'), at('broken.json', '{"a":'), at('list.json', '[1]'), at('folder.json'), at('object.json', '{}')], ['missing', 'other', 'other', 'other', 'object']);
	});
});

suite('Base: a lock windows take turns at', () => {

	let temp: { dir: string; remove(): void };

	setup(() => {
		temp = tempDir('facade-lock-');
	});

	teardown(() => {
		temp.remove();
	});

	test('one holder at a time: another process\'s lock is waited for, and taken only once that process let it go, as it says itself', async function () {
		this.timeout(10_000);
		const file = path.join(temp.dir, 'shared.json');
		const lock = `${file}.lock`;
		// Record before removal: another process can take the lock before the holder reports releasing it. Delay that report
		// deliberately, so the assertion cannot accidentally depend on stdout being scheduled first.
		const other = spawn(process.execPath, ['-e', `const fs = require('fs'); fs.writeFileSync(${JSON.stringify(lock)}, 'other', { flag: 'wx' }); console.log('took', Date.now()); setTimeout(() => { const letGo = Date.now(); fs.rmSync(${JSON.stringify(lock)}); setTimeout(() => console.log('let go', letGo), 50); }, 500);`], { env: { ...process.env, ELECTRON_RUN_AS_NODE: '1' } });
		let said = '';
		other.stdout.on('data', (chunk: Buffer) => said += chunk.toString('utf8'));
		const closed = once(other, 'close');
		while (!said.includes('took')) {
			await new Promise(resolve => setTimeout(resolve, 10));
		}

		const held = withFileLock(file, () => ({ at: Date.now(), mark: fs.readFileSync(lock, 'utf8') }));
		// The process can exit while its stdout still has bytes to deliver.
		const [code] = await closed;
		assert.strictEqual(code, 0);
		const released = /let go (\d+)/.exec(said);
		assert.ok(released, 'Expected the lock holder to report its release time');
		const letGo = Number(released[1]);

		assert.deepStrictEqual({ afterItLetGo: held.at >= letGo, mine: held.mark.startsWith(`${process.pid} `), gone: fs.existsSync(lock) }, { afterItLetGo: true, mine: true, gone: false });
	});

	test('a lock in the form another program takes it - a folder, as Claude Code locks its configuration - is waited for while its holder has it, and broken once it is older than such a holder keeps one', async function () {
		this.timeout(10_000);
		const file = path.join(temp.dir, '.claude.json');
		const lock = `${file}.lock`;
		const releasing = `${lock}.releasing`;
		// The holder records the release immediately before rmdir. Its successful removal and
		// the contender's exclusive file at the same path establish the order.
		const claude = spawn(process.execPath, ['-e', `
			const fs = require('fs');
			fs.mkdirSync(${JSON.stringify(lock)});
			console.log('took');
			setTimeout(() => {
				fs.writeFileSync(${JSON.stringify(releasing)}, '', { flag: 'wx' });
				fs.rmdirSync(${JSON.stringify(lock)});
				setTimeout(() => console.log('let go'), 50);
			}, 500);
		`], { env: { ...process.env, ELECTRON_RUN_AS_NODE: '1' } });
		let said = '';
		claude.stdout.on('data', (chunk: Buffer) => said += chunk.toString('utf8'));
		const closed = once(claude, 'close');
		while (!said.includes('took')) {
			await new Promise(resolve => setTimeout(resolve, 10));
		}
		const held = withFileLock(file, () => ({
			releaseStarted: fs.existsSync(releasing),
			mine: fs.readFileSync(lock, 'utf8').startsWith(`${process.pid} `),
		}));
		const [code] = await closed;
		assert.strictEqual(code, 0);
		assert.ok(said.includes('let go'), 'Expected the lock holder to report removing its directory');
		// One a Claude Code killed as it saved left behind, untouched since.
		fs.mkdirSync(lock);
		const longAgo = new Date(Date.now() - 20_000);
		fs.utimesSync(lock, longAgo, longAgo);
		const leftBehind = withFileLock(file, () => 'took');

		assert.deepStrictEqual({ ...held, leftBehind, left: fs.existsSync(lock) }, { releaseStarted: true, mine: true, leftBehind: 'took', left: false });
	});

	test('a lock goes only by its holder: one that is another\'s by the time it lets go - its own broken as stale, and taken since - stays', () => {
		const file = path.join(temp.dir, 'shared.json');
		const lock = `${file}.lock`;
		withFileLock(file, () => fs.writeFileSync(lock, '4242 another'));

		assert.deepStrictEqual({ left: fs.readFileSync(lock, 'utf8'), aside: fs.readdirSync(temp.dir).filter(name => name.endsWith('.stale')) }, { left: '4242 another', aside: [] });
	});

	test('a lock found left behind goes only while it is that one: one taken anew in the meantime is put back', () => {
		const lock = path.join(temp.dir, 'shared.json.lock');
		fs.writeFileSync(lock, '4242 taken anew');
		removeLockIfUnchanged(lock, '4242 left behind');
		const kept = fs.readFileSync(lock, 'utf8');
		removeLockIfUnchanged(lock, '4242 taken anew');

		assert.deepStrictEqual({ kept, left: fs.readdirSync(temp.dir) }, { kept: '4242 taken anew', left: [] });
	});

	test('a lock of this process\'s own that it does not hold - one it could not let go of - is taken over, keepLive too; one it holds is waited for, however long it has held it (L12)', async () => {
		const file = path.join(temp.dir, 'counters.json');
		const lock = `${file}.lock`;
		const longAgo = new Date(Date.now() - 60_000);
		fs.writeFileSync(lock, `${process.pid} ${processStartTime(process.pid)} 0123456789ab`);
		fs.utimesSync(lock, longAgo, longAgo);
		const leftOver = withFileLock(file, () => 'taken', { keepLive: true, waitMs: 200 });
		const held = await withLongFileLock(file, async () => {
			fs.utimesSync(lock, longAgo, longAgo);
			return withLongFileLock(file, async () => 'taken from its holder', 300).catch((err: unknown) => {
				assert.ok(err instanceof LockTimeout);
				assert.strictEqual(err.file, file);
				return err.message;
			});
		}, 1_000);

		assert.deepStrictEqual({ leftOver, held, left: fs.readdirSync(temp.dir) }, {
			leftOver: 'taken',
			held: `Timed out after 0.3 seconds waiting for another window to release the lock on '${file}'.`,
			left: []
		});
	});

	test('a lock left behind is broken by one process at a time: while another that runs breaks it, it stays - one known by its start however long ago it began; a hold on breaking goes once its breaker ended, or - left empty, or its breaker\'s start unknown - once it is older than any breaker keeps one, and the lock with the next try', () => {
		const lock = path.join(temp.dir, 'shared.json.lock');
		const breaking = `${lock}.break`;
		const longAgo = new Date(Date.now() - 60_000);
		const outcome = (hold: string, old: boolean) => {
			fs.writeFileSync(lock, '4242 left behind');
			fs.writeFileSync(breaking, hold);
			if (old) {
				fs.utimesSync(breaking, longAgo, longAgo);
			}
			removeLockIfUnchanged(lock, '4242 left behind');
			const after = fs.readdirSync(temp.dir).sort();
			fs.rmSync(breaking, { force: true });
			removeLockIfUnchanged(lock, '4242 left behind');
			return { after, then: fs.readdirSync(temp.dir) };
		};

		assert.deepStrictEqual({ running: outcome(String(process.pid), false), knownLongAgo: outcome(`${process.pid} ${processStartTime(process.pid)}`, true), ownLeft: outcome(`${process.pid} ${processStartTime(process.pid)} 0123456789ab`, false), ended: outcome(String(ENDED_PID), false), runningLongAgo: outcome(String(process.pid), true), empty: outcome('', true), emptyNow: outcome('', false) }, {
			running: { after: ['shared.json.lock', 'shared.json.lock.break'], then: [] },
			knownLongAgo: { after: ['shared.json.lock', 'shared.json.lock.break'], then: [] },
			// This process's own, which it could not remove as it let go: it breaks one at a time, so it takes it away itself
			ownLeft: { after: ['shared.json.lock'], then: [] },
			ended: { after: ['shared.json.lock'], then: [] },
			runningLongAgo: { after: ['shared.json.lock'], then: [] },
			empty: { after: ['shared.json.lock'], then: [] },
			emptyNow: { after: ['shared.json.lock', 'shared.json.lock.break'], then: [] }
		});
	});

	test('a lock left behind by a process that ended goes once it is older than any holder keeps one; a holder\'s error lets it go', () => {
		const file = path.join(temp.dir, 'shared.json');
		const lock = `${file}.lock`;
		fs.writeFileSync(lock, '4242');
		const longAgo = new Date(Date.now() - 60_000);
		fs.utimesSync(lock, longAgo, longAgo);

		const took = withFileLock(file, () => 'took');
		let failed = '';
		try {
			withFileLock(file, () => {
				throw new Error('Broke.');
			});
		} catch (err) {
			failed = messageOf(err);
		}

		assert.deepStrictEqual({ took, failed, gone: fs.existsSync(lock) }, { took: 'took', failed: 'Broke.', gone: false });
	});

	test('a lock whose holder still runs - slowed by a disk, a scanner - is not broken as stale: it is waited for, and the wait ends in an error; one that old for half a minute is broken all the same', function () {
		this.timeout(15_000);
		const file = path.join(temp.dir, 'shared.json');
		const lock = `${file}.lock`;
		// Another process that runs holds it, as another window does, its mark the holder's process id first: not this
		// one's own, which it would take back as one it left
		const other = spawn(process.execPath, ['-e', 'setTimeout(() => {}, 30000)'], { stdio: 'ignore' });
		const held = `${other.pid} a1b2c3d4e5f6`;
		let slow = '';
		let left = '';
		let abandoned = '';
		try {
			fs.writeFileSync(lock, held);
			const secondsAgo = (seconds: number) => new Date(Date.now() - seconds * 1000);
			fs.utimesSync(lock, secondsAgo(5), secondsAgo(5));
			try {
				slow = withFileLock(file, () => 'took');
			} catch (err) {
				assert.ok(err instanceof LockTimeout);
				assert.strictEqual(err.file, file);
				slow = err.message;
			}
			left = fs.readFileSync(lock, 'utf8');
			fs.utimesSync(lock, secondsAgo(40), secondsAgo(40));
			abandoned = withFileLock(file, () => 'took');
		} finally {
			other.kill();
		}

		assert.deepStrictEqual({ slow, left, abandoned }, { slow: `Timed out after 5 seconds waiting for another window to release the lock on '${file}'.`, left: held, abandoned: 'took' });
	});
});
