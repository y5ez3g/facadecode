import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { test } from 'node:test';
import mirrorWorker from '../../../.github/release-mirror/worker.mjs';
import { compareFrameworkBuilds, withWorkspaceVersion } from '../../scripts/framework.mjs';
import { frameworkArchive, frameworkPrograms } from '../../../framework/scripts/package-framework.mjs';
import {
	SUMS, candidateNeedsBuild, checksumsText, fileFor, marketplaceFile, parseChecksums, releaseNotes,
	requiredReleaseFiles, sha256, storeOrder, targetsFor,
	validateCatalog, versionOfTag
} from './release.mjs';
import { publishMirror, pruneMirror } from './release-mirror.mjs';
import { nativeTargets } from './release-assets.mjs';
import { captureNativePackage, evidenceFile, verifyNativePackages } from './native-package-evidence.mjs';
import { acceptedNotarization, takeMacSigningCredentials } from './sign-macos.mjs';

const catalog = JSON.parse(fs.readFileSync(path.join(import.meta.dirname, '../archive/catalog.json'), 'utf8'));
const macSigningFixture = {
	APPLE_SIGNING_CERTIFICATE_P12_BASE64: Buffer.from('fixture pkcs12').toString('base64'),
	APPLE_SIGNING_CERTIFICATE_PASSWORD: 'fixture password',
	APPLE_NOTARY_KEY_P8_BASE64: Buffer.from('-----BEGIN PRIVATE KEY-----\nfixture\n').toString('base64'),
	APPLE_NOTARY_KEY_ID: 'TESTKEY123',
	APPLE_NOTARY_ISSUER_ID: '660ae410-e4ea-43df-aeb3-81a52dd9db55',
};

test('macOS release preflight names missing credentials and keeps provided secrets out of child environments', () => {
	const keys = Object.keys(macSigningFixture);
	assert.throws(() => takeMacSigningCredentials({}), error => keys.every(key => error.message.includes(key)));
	const env = { ...macSigningFixture, PATH: 'fixture path' };
	const inputs = takeMacSigningCredentials(env);
	assert.equal(inputs.issuer, macSigningFixture.APPLE_NOTARY_ISSUER_ID);
	assert.equal(inputs.certificate.toString(), 'fixture pkcs12');
	assert.deepStrictEqual(env, { PATH: 'fixture path' });
});

test('malformed Apple credentials are omitted from signed package diagnostics', t => {
	const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'facade-invalid-apple-credentials-'));
	t.after(() => fs.rmSync(directory, { recursive: true, force: true }));
	const receipt = path.join(directory, 'receipt.json');
	const entries = [['sign-macos.mjs', '--bin-dir', directory, '--receipt', receipt]];
	if (process.platform === 'darwin') {
		entries.push(['package.mjs', '--target', `darwin-${process.arch}`, '--sign-macos', receipt]);
	}
	for (const [script, ...args] of entries) {
		for (const field of ['APPLE_NOTARY_KEY_ID', 'APPLE_NOTARY_ISSUER_ID']) {
			const invalid = `malformed fixture ${field.toLowerCase()}`;
			const result = spawnSync(process.execPath, [path.join(import.meta.dirname, script), ...args], {
				cwd: path.join(import.meta.dirname, '..'),
				env: { ...macSigningFixture, [field]: invalid },
				encoding: 'utf8',
			});
			assert.equal(result.status, 1);
			assert.ok(result.stderr.includes(`${field} is invalid.`));
			assert.ok(!`${result.stdout}${result.stderr}`.includes(invalid), `${script} exposed the ${field} fixture value`);
			assert.ok(!fs.existsSync(receipt));
		}
	}
});

test('macOS release accepts only a completed Apple notarization submission', () => {
	const id = '660ae410-e4ea-43df-aeb3-81a52dd9db55';
	assert.deepStrictEqual(acceptedNotarization(JSON.stringify({ id, status: 'Accepted' })), { id, status: 'Accepted' });
	for (const status of ['Invalid', 'Rejected', 'In Progress']) {
		assert.throws(() => acceptedNotarization(JSON.stringify({ id, status })), /Apple did not accept/);
	}
	assert.throws(() => acceptedNotarization('{'), /valid JSON receipt/);
	assert.throws(() => acceptedNotarization('{"status":"Accepted"}'), /submission ID/);
});

test('the published BUILD marker is committed by the release tag', t => {
	const git = fs.mkdtempSync(path.join(os.tmpdir(), 'facade-release-tag-'));
	t.after(() => fs.rmSync(git, { recursive: true, force: true }));
	const cwd = path.join(import.meta.dirname, '../../..');
	execFileSync('git', ['init', '--quiet', '--bare', git]);
	const time = 1700000000;
	const date = `${time} +0000`;
	const env = {
		...process.env, GIT_DIR: git,
		GIT_AUTHOR_NAME: 'Facade Extension QA', GIT_AUTHOR_EMAIL: 'qa@example.invalid', GIT_AUTHOR_DATE: date,
		GIT_COMMITTER_NAME: 'Facade Extension QA', GIT_COMMITTER_EMAIL: 'qa@example.invalid', GIT_COMMITTER_DATE: date,
	};
	const read = (...args) => execFileSync('git', args, { cwd, env, encoding: 'utf8', input: '' }).trim();
	const tree = read('mktree');
	const commit = read('commit-tree', tree, '-m', 'Tagged package source');
	const other = read('commit-tree', tree, '-m', 'Different package source');
	const version = '0.1.6';
	const tag = `extension/${version}`;
	read('update-ref', `refs/tags/${tag}`, commit);
	const expected = `${version}+${time}.${commit}`;
	const wrong = `${version}+${time}.${other}`;
	const script = `
		import assert from 'node:assert/strict';
		import { verifyReleaseBuild } from ${JSON.stringify(new URL('./release.mjs', import.meta.url).href)};
		const [tag, expected, wrong] = process.argv.slice(1);
		const wrongTime = expected.replace(/[+][0-9]+[.]/, '+0.');
		assert.equal(verifyReleaseBuild(tag, expected + '\\n'), expected);
		assert.throws(() => verifyReleaseBuild(tag, wrong + '\\n'), /BUILD marker differs from the tag commit/);
		assert.throws(() => verifyReleaseBuild(tag, wrongTime + '\\n'), /BUILD marker differs from the tag commit/);
		assert.equal(verifyReleaseBuild('extension/0.0.1', '0.0.1\\n'), '0.0.1');
	`;
	execFileSync(process.execPath, ['--input-type=module', '-e', script, tag, expected, wrong], { cwd, env });
});

/** A stored (uncompressed) ZIP with the manifests a VSIX carries. */
function vsix(file, { name, version, target, programs = [], legacy = false, frameworkVersion }) {
	writeZip(file, [
		['extension/package.json', JSON.stringify({ publisher: 'facade', name, version, facadeFrameworkVersion: frameworkVersion })],
		['extension.vsixmanifest', `<Identity Id="${name}" Version="${version}" Publisher="facade"${target ? ` TargetPlatform="${target}"` : ''} />`],
		...programs.map(([program, bytes]) => ['extension/bin/' + program, bytes]),
		...(legacy ? [['extension/dist/ptyd.js', 'historical supervisor fixture']] : []),
	]);
}

function writeZip(file, content) {
	const entries = content.map(([entry, bytes]) => [Buffer.from(entry), Buffer.from(bytes)]);
	const locals = [], centrals = [];
	let offset = 0;
	for (const [entry, data] of entries) {
		const local = Buffer.alloc(30);
		local.writeUInt32LE(0x04034b50, 0); local.writeUInt32LE(data.length, 18); local.writeUInt32LE(data.length, 22); local.writeUInt16LE(entry.length, 26);
		const central = Buffer.alloc(46);
		central.writeUInt32LE(0x02014b50, 0); central.writeUInt32LE(data.length, 20); central.writeUInt32LE(data.length, 24);
		central.writeUInt16LE(entry.length, 28); central.writeUInt32LE(offset, 42);
		locals.push(local, entry, data); centrals.push(central, entry);
		offset += 30 + entry.length + data.length;
	}
	const directory = Buffer.concat(centrals), end = Buffer.alloc(22);
	end.writeUInt32LE(0x06054b50, 0); end.writeUInt16LE(entries.length, 8); end.writeUInt16LE(entries.length, 10);
	end.writeUInt32LE(directory.length, 12); end.writeUInt32LE(offset, 16);
	fs.mkdirSync(path.dirname(file), { recursive: true });
	fs.writeFileSync(file, Buffer.concat([...locals, directory, end]));
}

test('the catalog of store-first versions keeps one original file per platform and the Window Component', () => {
	validateCatalog(catalog);
	assert.deepEqual(catalog.releases.at(-1).artifacts.map(a => a.target).sort(), [...targetsFor('0.1.1')].sort());
});

test('a missing platform, repeated version, cross-version URL or unsafe file name fails before any download', () => {
	for (const mutate of [
		c => c.releases[0].artifacts.pop(),
		c => c.releases.push(structuredClone(c.releases[0])),
		c => { c.releases[0].artifacts[0].sourceUrl = c.releases[1].artifacts[0].sourceUrl; },
		c => { c.releases[0].artifacts[0].file = '../another.vsix'; },
		c => { c.releases[0].sourceRevision = 'main'; },
		c => { c.releases.at(-1).artifacts = c.releases.at(-1).artifacts.filter(a => a.target !== 'win32-arm64'); }
	]) {
		const changed = structuredClone(catalog);
		mutate(changed);
		assert.throws(() => validateCatalog(changed));
	}
});

test('releases from 0.1.1 carry six native packages, earlier ones their original three', () => {
	assert.deepEqual(targetsFor('0.1.0'), ['darwin-arm64', 'linux-x64', 'win32-x64', 'universal']);
	assert.equal(targetsFor('0.1.1').length, 7);
	assert.equal(targetsFor('0.2.0').length, 7);
	assert.equal(fileFor('0.1.2', 'universal'), 'facadecode-window-0.1.2.vsix');
	assert.equal(fileFor('0.1.2', 'linux-arm64'), 'facadecode-linux-arm64-0.1.2.vsix');
});

test('each product has its own numeric release tag', () => {
	assert.equal(versionOfTag('extension/0.1.12'), '0.1.12');
	assert.equal(versionOfTag('framework/0.0.1'), '0.0.1');
	for (const tag of ['facade/0.1.2', 'extension/0.1', 'extension/v0.1.2', 'extension/0.1.2-rc1', undefined]) assert.throws(() => versionOfTag(tag));
});

test('a standalone release requires its complete native, editor and installation asset set', () => {
	const assets = requiredReleaseFiles({ version: '0.1.6', product: 'extension', standalone: true });
	assert.equal(assets.length, 17);
	assert.equal(new Set(assets).size, 17);
	assert.equal(assets.filter(asset => asset.endsWith('.vsix')).length, 7);
	assert.equal(assets.filter(asset => asset.startsWith('facade-framework-') && !asset.endsWith('.txt')).length, 6);
	for (const name of ['install.sh', 'install.ps1', 'facade-framework-version.txt', 'SHA256SUMS']) assert.ok(assets.includes(name));
	assert.equal(requiredReleaseFiles({ version: '0.1.5', product: 'extension' }).length, 8);
});

test('a partial draft resumes with its original signatures instead of signing a new package', () => {
	const spec = { tag: 'framework/0.0.1', product: 'framework', version: '0.0.1', standalone: true };
	const assets = requiredReleaseFiles(spec).map(name => ({ name }));
	assert.equal(candidateNeedsBuild(spec), true);
	assert.equal(candidateNeedsBuild(spec, { isDraft: true, assets: [] }), true);
	assert.equal(candidateNeedsBuild(spec, { isDraft: true, assets }), false);
	assert.throws(() => candidateNeedsBuild(spec, { isDraft: true, assets: assets.slice(0, -1) }),
		/reuse its signed artifacts/);
});

test('SHA256SUMS is what sha256sum -c reads, and a malformed line is refused', () => {
	const artifacts = [{ file: 'a.vsix', sha256: 'a'.repeat(64) }, { file: 'b.vsix', sha256: 'b'.repeat(64) }];
	const text = checksumsText(artifacts);
	assert.equal(text, `${'a'.repeat(64)}  a.vsix\n${'b'.repeat(64)}  b.vsix\n`);
	assert.deepEqual([...parseChecksums(text)], [['a.vsix', 'a'.repeat(64)], ['b.vsix', 'b'.repeat(64)]]);
	assert.throws(() => parseChecksums('abc  a.vsix\n'), /Malformed/);
	assert.throws(() => parseChecksums(text + text), /Duplicate/);
});

test('the official installer switches to a mirrored release after every asset is verified', async t => {
	const version = '0.1.7';
	const versionFile = 'facade-framework-version.txt';
	const build = `${version}+1700000000.${'a'.repeat(40)}`;
	const contents = new Map([
		['install.sh', 'new Unix installer'],
		['install.ps1', 'new Windows installer'],
		[versionFile, build + '\n'],
		['facade-framework-linux-x64.tar.gz', 'new archive'],
	]);
	const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'facade-mirror-test-'));
	t.after(() => {
		for (const file of contents.keys()) fs.unlinkSync(path.join(folder, file));
		fs.rmdirSync(folder);
	});
	const assets = [...contents].map(([file, content]) => {
		const local = path.join(folder, file);
		fs.writeFileSync(local, content);
		return { file, path: local, sha256: sha256(content) };
	});
	const objects = new Map([
		[versionFile, Buffer.from('0.1.6\n')],
		['releases/0.1.6/install.sh', Buffer.from('old Unix installer')],
	]);
	const RELEASES = {
		get(key) {
			const body = objects.get(key);
			return body ? { body, size: body.length, text: async () => body.toString() } : null;
		},
	};
	let interrupted = true;
	const request = async (url, options) => {
		const address = new URL(url);
		if (address.hostname === 'facadecode.com') return mirrorWorker.fetch(new Request(url), { RELEASES });
		assert.equal(address.hostname, 'api.cloudflare.com');
		assert.equal(options.method, 'PUT');
		const key = address.pathname.split('/objects/')[1];
		if (interrupted && key.endsWith('.tar.gz')) return new Response(null, { status: 503 });
		objects.set(key, options.body);
		return Response.json({ success: true });
	};
	const credentials = { account: 'a'.repeat(32), token: 'test-token', request };
	const installSh = 'https://facadecode.com/install.sh';
	await assert.rejects(publishMirror(version, assets, false, credentials), /HTTP 503/);
	await assert.rejects(publishMirror(version, assets, true, credentials), /missing from the staged mirror/);
	assert.equal(await (await request(installSh)).text(), 'old Unix installer');
	interrupted = false;
	await publishMirror(version, assets, false, credentials);
	assert.equal(await (await request(installSh)).text(), 'old Unix installer');
	assert.ok(objects.has(`releases/${version}/facade-framework-linux-x64.tar.gz`));
	await publishMirror(version, assets, true, credentials);
	assert.equal(await (await request(installSh)).text(), contents.get('install.sh'));
	assert.equal(await (await request(`https://facadecode.com/${versionFile}`)).text(), build + '\n');
	const windows = await request('https://facadecode.com/install.ps1');
	assert.match(windows.headers.get('content-type'), /^text\/plain/);
	assert.equal(await windows.text(), contents.get('install.ps1'));
});

test('website retention keeps ten formal releases and an unpublished candidate', async () => {
	const stable = Array.from({ length: 11 }, (_, at) => `0.2.${10 - at}`);
	const objects = [...stable, '0.2.11'].map(version => ({ key: `releases/${version}/SHA256SUMS` }));
	objects.push({ key: 'facade-framework-version.txt' });
	const deleted = [];
	await pruneMirror(stable[0], stable, {
		account: 'a'.repeat(32),
		token: 'test-token',
		request: async (url, { method } = {}) => {
			const location = new URL(url);
			assert.equal(location.hostname, 'api.cloudflare.com');
			if (method === 'DELETE') {
				deleted.push(location.pathname.split('/objects/')[1]);
				return new Response(null, { status: 204 });
			}
			assert.equal(location.searchParams.get('prefix'), 'releases/');
			return Response.json({ success: true, result: objects });
		},
	});
	assert.deepEqual(deleted, ['releases/0.2.0/SHA256SUMS']);
});

test('release notes are the changelog section of that version alone', () => {
	const changelog = '# Changelog\n\n## 0.1.2\n\n- New.\n\n## 0.1.1\n\n- Older.\n- Second.\n\n## 0.1.0\n\n- Oldest.\n';
	assert.equal(releaseNotes(changelog, '0.1.1'), '- Older.\n- Second.');
	assert.equal(releaseNotes(changelog, '0.1.0'), '- Oldest.');
	assert.throws(() => releaseNotes(changelog, '0.1.3'), /no section for 0.1.3/);
	assert.ok(releaseNotes(fs.readFileSync(path.join(import.meta.dirname, '../CHANGELOG.md'), 'utf8'), '0.1.1').length > 0);
});

const programsFor = target => frameworkPrograms(target).map(program => [program, 'test fixture ' + target + ' ' + program]);

function writeArchive(directory, target, build, programs, license = 'fixture license', product = 'extension') {
	const framework = path.join(directory, product + '-' + target, 'framework');
	fs.mkdirSync(framework, { recursive: true });
	const name = frameworkArchive(target);
	const archive = path.join(framework, name);
	const files = [...programs, ['VERSION', build + '\n'], ['LICENSE.txt', license]];
	if (target.startsWith('win32-')) {
		writeZip(archive, files);
	} else {
		const scratch = fs.mkdtempSync(path.join(directory, 'tar-'));
		try {
			for (const [file, bytes] of files) fs.writeFileSync(path.join(scratch, file), bytes);
			execFileSync('tar', ['-czf', archive, '-C', scratch, ...files.map(([file]) => file)]);
		} finally {
			fs.rmSync(scratch, { recursive: true, force: true });
		}
	}
	fs.writeFileSync(path.join(framework, 'SHA256SUMS'), sha256(fs.readFileSync(archive)) + '  ' + name + '\n');
}

function writeNativePackages(directory, version, build, source, {
	mockSigning = false, legacy = false, product = 'extension', frameworkVersion,
} = {}) {
	const targets = product === 'framework' ? nativeTargets : targetsFor(version).filter(target => target !== 'universal');
	for (const target of targets) {
		const root = path.join(directory, product + '-' + target);
		const programs = programsFor(target);
		if (product === 'extension') {
			vsix(path.join(root, 'vsix', fileFor(version, target)), {
				name: 'facadecode', version, frameworkVersion, target, programs: [...programs, ['VERSION', build + '\n']], legacy,
			});
			vsix(path.join(root, 'vsix', fileFor(version, 'universal')), { name: 'facadecode-window', version, programs: [['fixture', target]] });
		}
		writeArchive(directory, target, build, programs, undefined, product);
		const evidence = captureNativePackage(root, target, version, source, { product, frameworkVersion });
		if (mockSigning && target.startsWith('win32-')) {
			// The named programs contain fixture text. This models the trusted runner record without exercising SignTool.
			evidence.signing = {
				method: 'windows-authenticode-timestamp',
				programs: Object.fromEntries(programs.map(([name, bytes]) => [name, sha256(bytes)])),
			};
		}
		if (mockSigning && target.startsWith('darwin-')) {
			evidence.macSigning = {
				method: 'macos-developer-id-notarization', team: 'ZTFPV7DVHN',
				notarization: { id: '660ae410-e4ea-43df-aeb3-81a52dd9db55', status: 'Accepted', archiveSha256: sha256('fixture image') },
				programs: Object.fromEntries(programs.map(([name, bytes]) => [name, sha256(bytes)])),
			};
		}
		fs.writeFileSync(path.join(root, evidenceFile), JSON.stringify(evidence));
	}
	return targets;
}

test('the candidate verifier requires every native target and the tested bytes for this source and attempt', t => {
	const version = '0.1.6';
	const source = { revision: 'a'.repeat(40), tree: 'b'.repeat(40), run: '1234', attempt: '1' };
	const build = `${version}+1700000000.${source.revision}`;
	const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'facade-candidate-evidence-'));
	t.after(() => fs.rmSync(directory, { recursive: true, force: true }));
	const targets = writeNativePackages(directory, version, build, source);
	assert.deepStrictEqual(verifyNativePackages(directory, version, source).map(record => [record.target, record.build]), targets.map(target => [target, build]));
	assert.throws(() => verifyNativePackages(directory, version, source, { requireSigning: true }), /darwin-x64 is missing macOS signature and notarization evidence/);
	assert.throws(() => verifyNativePackages(directory, version, { ...source, tree: 'c'.repeat(40) }), /stale candidate/);
	assert.throws(() => verifyNativePackages(directory, version, { ...source, attempt: '2' }), /stale candidate/);

	const root = path.join(directory, 'extension-linux-x64');
	const moved = path.join(directory, 'withheld');
	fs.renameSync(root, moved);
	assert.throws(() => verifyNativePackages(directory, version, source), /Missing or unexpected native package targets/);
	fs.renameSync(moved, root);

	const filename = frameworkArchive('linux-x64');
	const archive = path.join(root, 'framework', filename);
	const original = fs.readFileSync(archive);
	fs.writeFileSync(archive, 'altered archive');
	assert.throws(() => verifyNativePackages(directory, version, source), /differs from its candidate SHA256SUMS/);
	writeArchive(directory, 'linux-x64', build, programsFor('linux-x64'), 'changed license');
	assert.throws(() => verifyNativePackages(directory, version, source), /package bytes differ from the tested files/);
	writeArchive(directory, 'linux-x64', build, programsFor('linux-arm64'));
	assert.throws(() => captureNativePackage(root, 'linux-x64', version, source), /facade differs from the paired VSIX/);
	writeArchive(directory, 'linux-x64', `${version}+1700000001.${source.revision}`, programsFor('linux-x64'));
	assert.throws(() => captureNativePackage(root, 'linux-x64', version, source), /Facade Framework archive BUILD differs from the paired VSIX/);
	fs.writeFileSync(archive, original);
	fs.writeFileSync(path.join(root, 'framework', 'SHA256SUMS'), sha256(original) + '  ' + filename + '\n');

	assert.throws(() => captureNativePackage(root, 'linux-x64', version, { ...source, revision: 'd'.repeat(40) }), /VSIX BUILD differs from the source revision/);
	const window = path.join(root, 'vsix', fileFor(version, 'universal'));
	const alternate = path.join(root, 'vsix', 'alternate-window.vsix');
	fs.copyFileSync(window, alternate);
	assert.throws(() => verifyNativePackages(directory, version, source), /Missing or unexpected files in vsix/);
	fs.unlinkSync(alternate);
	vsix(window, { name: 'facadecode-window', version: '0.1.5' });
	assert.throws(() => verifyNativePackages(directory, version, source), /wrong version/);
});

/**
 * A tagged release and its packages, in a repository, a GitHub and a website of its own. The tagged source has the extension in
 * `folder`: extension/ in the releases from before it moved to extension/vscode/, as the pre-split ones all are.
 */
function disposableRelease(t, {
	legacy = false, split = false, product = 'extension', companion = '0.0.1', cargoVersion, changelog,
	folder = split ? 'extension/vscode' : 'extension', files = {},
} = {}) {
	const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'facade-release-rehearsal-'));
	t.after(() => fs.rmSync(directory, { recursive: true, force: true }));
	const gitDir = path.join(directory, 'git');
	const script = path.join(import.meta.dirname, 'release.mjs');
	const transport = new URL('./test-fixtures/release-transport.mjs', import.meta.url).href;
	const git = (...args) => execFileSync('git', args, { cwd: import.meta.dirname, encoding: 'utf8' }).trim();
	const version = product === 'extension' ? '0.1.6' : companion;
	const frameworkVersion = split ? companion : '0.1.6';
	const tag = product + '/' + version;
	const oldVersion = split ? '0.1.5' : '0.0.1';
	const inputs = path.join(directory, 'inputs');
	const mirror = path.join(directory, 'mirror');
	const release = path.join(directory, 'release');
	const marker = path.join(mirror, 'facade-framework-version.txt');
	const github = path.join(directory, 'github.json');
	const output = path.join(directory, 'output');
	const logFile = path.join(directory, 'transport.log');
	git('init', '--bare', '--quiet', gitDir);
	const objects = git('rev-parse', '--path-format=absolute', '--git-path', 'objects');
	fs.writeFileSync(path.join(gitDir, 'objects', 'info', 'alternates'), objects + '\n');
	const gitEnv = {
		...process.env, GIT_DIR: gitDir, GIT_INDEX_FILE: path.join(directory, 'index'),
		GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_NOSYSTEM: '1',
		GIT_AUTHOR_NAME: 'Facade QA', GIT_AUTHOR_EMAIL: 'qa@example.invalid',
		GIT_COMMITTER_NAME: 'Facade QA', GIT_COMMITTER_EMAIL: 'qa@example.invalid',
		GIT_AUTHOR_DATE: '1700000000 +0000', GIT_COMMITTER_DATE: '1700000000 +0000',
	};
	const pinned = (args, input) => execFileSync('git', args, { cwd: import.meta.dirname, env: gitEnv, encoding: 'utf8', input }).trim();
	pinned(['read-tree', git('rev-parse', 'HEAD^{tree}')]);
	const record = (file, contents) => {
		const object = pinned(['hash-object', '-w', '--stdin'], contents);
		pinned(['update-index', '--add', '--cacheinfo', `100644,${object},${file}`]);
	};
	const own = file => fs.readFileSync(path.join(import.meta.dirname, '..', file), 'utf8');
	// Mode 0 takes a file out: the tagged source has the manifest and the changelog in `folder` alone, wherever HEAD has them
	const moved = ['extension', 'extension/vscode'].flatMap(each => [`${each}/package.json`, `${each}/CHANGELOG.md`]);
	pinned(['update-index', '--index-info'], moved.map(file => `0 ${'0'.repeat(40)}\t${file}\n`).join(''));
	const manifest = JSON.parse(own('package.json'));
	manifest.version = '0.1.6';
	if (split) manifest.facadeFrameworkVersion = companion;
	else delete manifest.facadeFrameworkVersion;
	record(`${folder}/package.json`, JSON.stringify(manifest));
	record(`${folder}/CHANGELOG.md`, changelog ?? own('CHANGELOG.md'));
	record('framework/Cargo.toml', withWorkspaceVersion(git('show', 'HEAD:framework/Cargo.toml'), cargoVersion ?? frameworkVersion));
	for (const [file, contents] of Object.entries(files)) record(file, contents);
	const tree = pinned(['write-tree']);
	const commit = (message, ...parents) => pinned(['commit-tree', tree, '-m', message, ...parents.flatMap(parent => ['-p', parent])]);
	const setRef = (ref, target) => pinned(target ? ['update-ref', ref, target] : ['update-ref', '-d', ref]);
	const base = commit('Earlier release history');
	const revision = commit('Disposable release source', base);
	setRef('refs/tags/' + tag, revision);
	if (product === 'framework') {
		setRef(`refs/remotes/origin/release/framework-${version}`, revision);
		setRef('refs/remotes/origin/main', revision);
	}
	const source = { revision, tree, run: '1234', attempt: '1' };
	// A split Extension carries its declared Framework's release, built from another commit (DEV-14)
	const build = `${frameworkVersion}+${split ? 'framework.' : ''}1700000000.${split && product === 'extension' ? 'f'.repeat(40) : revision}`;
	fs.writeFileSync(github, JSON.stringify({ created: false, latest: 'extension/' + oldVersion }));
	fs.mkdirSync(mirror);
	fs.writeFileSync(marker, oldVersion + '\n');
	fs.writeFileSync(logFile, '');
	writeNativePackages(inputs, version, build, source, {
		mockSigning: true, legacy, product,
		frameworkVersion: split && product === 'extension' ? companion : undefined,
	});
	const command = (mode, args = [], { fault = '', attempt = source.attempt } = {}) => {
		const result = spawnSync(process.execPath, ['--import', transport, script, mode, '--tag', tag, ...args], {
			encoding: 'utf8',
			env: {
				PATH: process.env.PATH,
				GIT_CONFIG_GLOBAL: '/dev/null',
				GIT_CONFIG_NOSYSTEM: '1',
				GIT_DIR: gitDir,
				GITHUB_RUN_ID: source.run,
				GITHUB_RUN_ATTEMPT: attempt,
				GITHUB_OUTPUT: output,
				VSCE_PAT: 'disposable-token',
				OVSX_PAT: 'disposable-token',
				CLOUDFLARE_ACCOUNT_ID: 'a'.repeat(32),
				CLOUDFLARE_API_TOKEN: 'disposable-token',
				FACADE_RELEASE_TEST_ROOT: directory,
				FACADE_RELEASE_TEST_TAG: tag,
				FACADE_RELEASE_TEST_FAULT: fault,
				FACADE_RELEASE_TEST_FRAMEWORK_BUILD: build,
			},
		});
		assert.ifError(result.error);
		return result;
	};
	const prepare = () => command('github', ['--input-dir', inputs]);
	const state = () => JSON.parse(fs.readFileSync(github, 'utf8'));
	const latest = () => state().latest;
	const log = () => fs.readFileSync(logFile, 'utf8');
	const writeNotes = notes => fs.writeFileSync(github, JSON.stringify({ ...state(), notes }));
	const taggedContents = file => execFileSync('git', ['show', `${revision}:${file}`], { cwd: import.meta.dirname, env: gitEnv });
	return { source, version, build, tag, oldVersion, inputs, mirror, release, marker, output, command, prepare, latest, log, state, writeNotes, taggedContents,
		base, commit, setRef };
}

function checkExit(result, status, message) {
	assert.equal(result.status, status, result.stdout + result.stderr);
	if (message) assert.match(result.stderr, message);
}

test('REL-18 requires the version branch head for Framework prepare and draft recovery', t => {
	const fixture = disposableRelease(t, { product: 'framework', split: true, companion: '0.0.3' });
	const branch = `release/framework-${fixture.version}`;
	const remote = `refs/remotes/origin/${branch}`;
	const revision = fixture.source.revision;
	const plan = () => fixture.command('build-needed', ['--mode', 'prepare']);
	const recover = () => fixture.command('verify', ['--prepare']);
	fixture.setRef(`refs/heads/${branch}`, revision);
	fixture.setRef('refs/remotes/origin/release/framework-0.0.2', revision);
	fixture.setRef(remote);
	checkExit(plan(), 1, /Cannot read GitHub branch release\/framework-0\.0\.3/);
	checkExit(fixture.prepare(), 1, /Cannot read GitHub branch release\/framework-0\.0\.3/);
	assert.equal(fixture.state().created, false);

	fixture.setRef(remote, revision);
	const accepted = plan();
	checkExit(accepted, 0);
	assert.equal(accepted.stdout, 'true\n');
	checkExit(fixture.command('github', ['--input-dir', fixture.inputs], { fault: 'draft-download-fails' }),
		1, /disposable draft download failed/);
	assert.equal(fixture.state().draft, true);

	// The old tag is still an ancestor and has the same tree as the new branch head.
	fixture.setRef(remote, fixture.commit('Advanced release branch', revision));
	const before = fixture.log().length;
	for (const attempt of [plan, fixture.prepare, recover]) {
		checkExit(attempt(), 1, /must point to the head of release\/framework-0\.0\.3 to prepare/);
	}
	assert.doesNotMatch(fixture.log().slice(before), /^github release |^r2 put/m);
	assert.equal(fixture.state().draft, true);

	fixture.setRef(remote, revision);
	checkExit(recover(), 0);
	assert.equal(fixture.state().draft, false);
});

test('REL-23 checks Framework publish against GitHub main at planning, mirroring and promotion', t => {
	const fixture = disposableRelease(t, { product: 'framework', split: true, companion: '0.0.3' });
	const revision = fixture.source.revision;
	const main = 'refs/remotes/origin/main';
	const plan = () => fixture.command('build-needed', ['--mode', 'publish']);
	const publishMirror = () => fixture.command('mirror', ['--mode', 'publish']);
	fixture.setRef('refs/heads/main', revision);
	fixture.setRef(main, fixture.base);
	checkExit(fixture.prepare(), 0);
	checkExit(fixture.command('mirror'), 0);
	const manifest = fs.readFileSync(fixture.output, 'utf8').trim().split('=')[1];
	const promote = () => fixture.command('promote', ['--manifest-digest', manifest]);
	const other = fixture.commit('Other main work', fixture.base);
	const before = fixture.log().length;
	checkExit(plan(), 1, /must be reachable from main to publish/);
	fixture.setRef(main, other);
	for (const attempt of [plan, publishMirror, promote]) {
		checkExit(attempt(), 1, /must be reachable from main to publish/);
	}
	assert.doesNotMatch(fixture.log().slice(before), /^github release |^r2 put/m);
	assert.equal(fixture.state().prerelease, true);
	assert.equal(fs.readFileSync(fixture.marker, 'utf8'), fixture.oldVersion + '\n');

	fixture.setRef(main, fixture.commit('Merge the release', other, revision));
	const merged = plan();
	checkExit(merged, 0);
	assert.equal(merged.stdout, 'false\n');
	checkExit(publishMirror(), 0);
	checkExit(promote(), 0);
	assert.equal(fixture.latest(), fixture.tag);
	assert.equal(fs.readFileSync(fixture.marker, 'utf8'), fixture.build + '\n');
});

test('the marked Framework line sorts after any legacy build and keeps date ordering within a version', () => {
	const a = 'a'.repeat(40), b = 'b'.repeat(40);
	assert.equal(compareFrameworkBuilds(`0.0.1+framework.1.${a}`, `0.1.99+999999.${a}`), 1);
	assert.equal(compareFrameworkBuilds(`0.1.6+framework.1.${a}`, `0.1.6+999999.${a}`), 1);
	assert.equal(compareFrameworkBuilds('0.0.1+framework.dev', '0.1.6+framework'), 1);
	assert.equal(compareFrameworkBuilds(`0.0.2+framework.1.${a}`, `0.0.1+framework.999999.${a}`), 1);
	assert.equal(compareFrameworkBuilds(`0.0.1+framework.10.${a}`, `0.0.1+framework.10.${b}`), 0);
	assert.equal(compareFrameworkBuilds(`0.1.6+${a}`, '0.1.6'), 0);
	assert.equal(compareFrameworkBuilds('0.1.6', `0.1.6+1.${a}`), -1);
	assert.throws(() => compareFrameworkBuilds('0.0.1-rc.1', '0.0.1'), /Cannot compare invalid Framework builds/);
});

test('each product prepares, mirrors and promotes only its own verified assets', t => {
	const framework = disposableRelease(t, { split: true, product: 'framework' });
	const editor = disposableRelease(t, { split: true });
	for (const fixture of [framework, editor]) {
		checkExit(fixture.prepare(), 0);
		const attached = JSON.parse(fs.readFileSync(path.join(fixture.release, 'release-candidate.json'), 'utf8'));
		assert.equal(attached.tag, fixture.tag);
		assert.deepStrictEqual(attached.source, fixture.source);
		assert.deepStrictEqual(Object.keys(attached.windowsSignatures).sort(), ['win32-arm64', 'win32-x64']);
		assert.deepStrictEqual(Object.keys(attached.macosSignatures).sort(), ['darwin-arm64', 'darwin-x64']);
		assert.ok(Object.values(attached.macosSignatures).every(record => record.notarization.status === 'Accepted'));
		assert.equal(fixture.state().prerelease, true);
		assert.equal(fixture.state().draft, false);
		assert.equal(fixture.latest(), 'extension/' + fixture.oldVersion);
		assert.equal(fs.readFileSync(fixture.marker, 'utf8'), fixture.oldVersion + '\n');
		assert.doesNotMatch(fixture.log(), /^r2 put|^store read|^github release edit --latest$/m);
		t.diagnostic(`${fixture.tag} prepare: source=${fixture.source.revision}, prerelease=true, R2 writes=0, store calls=0, stable marker unchanged`);
		checkExit(fixture.command('verify', ['--release-dir', fixture.release]), 0);
		checkExit(fixture.command('mirror'), 0);
		const sumFile = path.join(fixture.release, SUMS);
		const pin = ['--manifest-digest', sha256(fs.readFileSync(sumFile))];
		if (fixture === framework) {
			assert.equal(attached.assets.length, 9);
			assert.ok(attached.assets.every(asset => !asset.file.endsWith('.vsix')));
			checkExit(fixture.command('stores', pin), 1, /Only an Extension release/);
		} else {
			assert.equal(attached.assets.length, 7);
			assert.ok(attached.assets.every(asset => asset.file.endsWith('.vsix')));
			checkExit(fixture.command('stores', pin, { fault: 'stores-matching' }), 0);
		}
		checkExit(fixture.command('promote', pin), 0);
		assert.equal(fixture.state().prerelease, false);
		const product = fixture.tag.split('/')[0];
		const staged = path.join(fixture.mirror, 'releases', product, fixture.version);
		for (const file of fs.readdirSync(fixture.release)) {
			assert.deepStrictEqual(fs.readFileSync(path.join(staged, file)), fs.readFileSync(path.join(fixture.release, file)));
		}
	}
	assert.equal(framework.latest(), framework.tag);
	assert.equal(fs.readFileSync(framework.marker, 'utf8'), framework.build + '\n');
	assert.equal(editor.latest(), 'extension/' + editor.oldVersion);
	assert.equal(fs.readFileSync(editor.marker, 'utf8'), editor.oldVersion + '\n');
	assert.doesNotMatch(editor.log(), /^r2 put facade-framework-version\.txt|^github release edit --latest$/m);
});

test('an Extension release tagged before the extension moved to extension/vscode is still verified, mirrored and promoted', t => {
	const fixture = disposableRelease(t, { split: true, folder: 'extension' });
	checkExit(fixture.prepare(), 0);
	const planned = fixture.command('build-needed', ['--mode', 'publish']);
	checkExit(planned, 0);
	assert.equal(planned.stdout, 'false\n');
	checkExit(fixture.command('verify', ['--release-dir', fixture.release]), 0);
	checkExit(fixture.command('mirror', ['--mode', 'publish']), 0);
	const pin = ['--manifest-digest', sha256(fs.readFileSync(path.join(fixture.release, SUMS)))];
	checkExit(fixture.command('stores', pin, { fault: 'stores-matching' }), 0);
	checkExit(fixture.command('promote', pin), 0);
	assert.equal(fixture.state().prerelease, false);
});

test('an Extension tag must match the manifest in the folder its source has the extension in', t => {
	const manifest = version => JSON.stringify({ version, facadeFrameworkVersion: '0.0.1' });
	for (const options of [
		{ folder: 'extension', files: { 'extension/package.json': manifest('0.1.7') } },
		// A matching manifest left in the former folder does not stand in for the extension's own
		{ files: { 'extension/vscode/package.json': manifest('0.1.7'), 'extension/package.json': manifest('0.1.6') } },
	]) {
		const fixture = disposableRelease(t, { split: true, ...options });
		checkExit(fixture.prepare(), 1, /extension\/0\.1\.6 is not the tagged extension version 0\.1\.7/);
		assert.equal(fixture.log(), '');
	}
	const fixture = disposableRelease(t, { split: true, cargoVersion: '0.0.2' });
	checkExit(fixture.prepare(), 1, /declares Framework 0\.0\.1, its source contains 0\.0\.2/);
	assert.equal(fixture.log(), '');
});

test('an Extension release refuses a different embedded Framework declaration and a Framework tag requires its own Cargo version', t => {
	const editor = disposableRelease(t, { split: true });
	const target = 'linux-x64';
	const file = path.join(editor.inputs, 'extension-' + target, 'vsix', fileFor(editor.version, target));
	vsix(file, { name: 'facadecode', version: editor.version, target, frameworkVersion: '0.0.2',
		programs: [...programsFor(target), ['VERSION', editor.build + '\n']] });
	checkExit(editor.prepare(), 1, /wrong companion Framework version/);
	assert.doesNotMatch(editor.log(), /^github release create$/m);
	const framework = disposableRelease(t, { split: true, product: 'framework', cargoVersion: '0.0.2' });
	checkExit(framework.prepare(), 1, /is not the tagged Framework version 0\.0\.2/);
	assert.doesNotMatch(framework.log(), /^github release create$/m);
});

function withArtifactChange(file, bytes, action) {
	const original = fs.readFileSync(file);
	try {
		if (bytes === undefined) fs.unlinkSync(file);
		else fs.writeFileSync(file, bytes);
		action();
	} finally {
		fs.writeFileSync(file, original);
	}
}

function nativeReplay(fixture, implementation = 'framework') {
	const { tag, source, version, build } = fixture;
	const directory = path.join(path.dirname(fixture.inputs), 'native-evidence');
	const packages = path.join(directory, 'packages');
	fs.cpSync(fixture.inputs, packages, { recursive: true });
	const manifest = fs.readFileSync(path.join(fixture.release, 'SHA256SUMS'));
	const sums = parseChecksums(manifest.toString('utf8'));
	const inputs = (...files) => Object.fromEntries(files.map(file => [file, sums.get(file)]));
	const logPath = (target, check) => path.join(directory, 'tests', target, check + '.log');
	const targets = targetsFor(version).filter(target => target !== 'universal').map(target => {
		const win = target.startsWith('win32-');
		const editor = { version: '1.147.0', commit: 'c'.repeat(40), sha256: sha256('fixture editor ' + target) };
		const priorVersion = '0.1.5';
		const prior = { tag: 'extension/' + priorVersion, files: Object.fromEntries([target, 'universal'].map(target => {
			const file = fileFor(priorVersion, target);
			return [file, sha256('prior fixture ' + file)];
		})) };
		fs.mkdirSync(path.dirname(logPath(target, 'framework-install')), { recursive: true });
		const log = (check, inputs, lines) => {
			const bytes = [...lines, ''].join(win ? '\r\n' : '\n');
			fs.writeFileSync(logPath(target, check), bytes);
			return { source, target, inputs, exitCode: 0, sha256: sha256(bytes) };
		};
		const archive = frameworkArchive(target);
		const installer = win ? 'install.ps1' : 'install.sh';
		const archiveDigest = sums.get(archive) ?? sha256(fs.readFileSync(path.join(packages, 'extension-' + target, 'framework', archive)));
		const installerDigest = sums.get(installer) ?? sha256(fixture.taggedContents('framework/' + installer));
		const install = log('framework-install', { [archive]: archiveDigest, [installer]: installerDigest }, [
			`Installed Facade ${build} in disposable-bin.`, `facade ${build}`,
		]);
		const pair = inputs(fileFor(version, target), fileFor(version, 'universal'));
		const editorLog = check => log(check, pair, [
			'Isolated editor profile cleanup finished.', 'Facade acceptance test ' + JSON.stringify({ name: check, implementation }),
		]);
		const packageEvidence = fs.readFileSync(path.join(packages, 'extension-' + target, evidenceFile));
		return { target, packageEvidenceSha256: sha256(packageEvidence), logs: {
			'framework-install': install,
			'install-pair': { ...editorLog('install-pair'), editor },
			'upgrade-pair': { ...editorLog('upgrade-pair'), editor, prior },
		} };
	});
	const index = path.join(directory, 'native-test-evidence.json');
	const evidence = { schemaVersion: 1, tag, source, manifestSha256: sha256(manifest), targets };
	fs.writeFileSync(index, JSON.stringify(evidence));
	const digest = sha256(fs.readFileSync(index));
	const verify = (pin = digest, args = []) => fixture.command('verify', ['--evidence-dir', directory, '--evidence-digest', pin, ...args]);
	return { packages, logPath, index, evidence, digest, verify };
}

test('read-only release replay binds every native install and editor result to the candidate bytes', t => {
	const fixture = disposableRelease(t);
	checkExit(fixture.prepare(), 0);
	const standard = fixture.command('verify', ['--prepare']);
	checkExit(standard, 0);
	assert.equal(standard.stdout, `${fixture.tag}: verified ${requiredReleaseFiles({ version: fixture.version, product: 'extension', standalone: true }).length + 1} Release files.\n`);
	const replay = nativeReplay(fixture);
	const before = fixture.log();
	const consulted = replay.verify();
	checkExit(consulted, 0);
	assert.equal(fixture.log().slice(before.length), 'github release view\ngithub release download\n');
	const candidateBytes = fs.readFileSync(path.join(fixture.release, 'release-candidate.json'));
	const candidate = JSON.parse(candidateBytes.toString('utf8'));
	assert.deepStrictEqual(JSON.parse(consulted.stdout), {
		schemaVersion: 1, kind: 'release-evidence-replay', tag: fixture.tag, source: fixture.source,
		candidateSha256: sha256(candidateBytes), manifestSha256: replay.evidence.manifestSha256, evidenceSha256: replay.digest,
		assets: candidate.assets, windowsSignatures: candidate.windowsSignatures, macosSignatures: candidate.macosSignatures,
		targets: replay.evidence.targets,
	});
	const readLog = fixture.log();
	const archived = replay.verify(replay.digest, ['--release-dir', fixture.release]);
	checkExit(archived, 0);
	assert.equal(archived.stdout, consulted.stdout);
	checkExit(replay.verify(replay.digest, ['--prepare']), 1, /replay cannot prepare a draft/);
	assert.equal(fixture.log(), readLog);
	assert.equal(fixture.latest(), 'extension/' + fixture.oldVersion);
	assert.equal(fs.existsSync(fixture.output), false);
});

test('read-only release replay retains the legacy receipt for packages with the earlier supervisor', t => {
	const fixture = disposableRelease(t, { legacy: true });
	checkExit(fixture.prepare(), 0);
	const candidateFile = path.join(fixture.release, 'release-candidate.json');
	const candidate = JSON.parse(fs.readFileSync(candidateFile, 'utf8'));
	delete candidate.macosSignatures;
	const candidateBytes = JSON.stringify(candidate, null, 2) + '\n';
	fs.writeFileSync(candidateFile, candidateBytes);
	const sumsFile = path.join(fixture.release, SUMS);
	const sums = parseChecksums(fs.readFileSync(sumsFile, 'utf8'));
	sums.set(path.basename(candidateFile), sha256(candidateBytes));
	fs.writeFileSync(sumsFile, checksumsText([...sums].map(([file, sha256]) => ({ file, sha256 }))));
	for (const target of nativeTargets.filter(target => target.startsWith('darwin-'))) {
		const file = path.join(fixture.inputs, 'extension-' + target, evidenceFile);
		const record = JSON.parse(fs.readFileSync(file, 'utf8'));
		delete record.macSigning;
		fs.writeFileSync(file, JSON.stringify(record));
	}
	const result = nativeReplay(fixture, 'legacy').verify();
	checkExit(result, 0);
	assert.deepStrictEqual(JSON.parse(result.stdout).windowsSignatures, candidate.windowsSignatures);
	checkExit(fixture.command('verify', ['--prepare']), 1, /Missing Developer ID signing evidence/);
});

test('split Extension replay binds the native install to retained packages and tagged installers', t => {
	const editor = disposableRelease(t, { split: true });
	checkExit(editor.prepare(), 0);
	const replay = nativeReplay(editor);
	const result = replay.verify(replay.digest, ['--release-dir', editor.release]);
	checkExit(result, 0);
	assert.equal(JSON.parse(result.stdout).targets.length, nativeTargets.length);
	assert.ok(JSON.parse(result.stdout).assets.every(asset => asset.file.endsWith('.vsix')));
});

test('read-only release replay refuses missing or conflicting native artifacts and results', t => {
	const fixture = disposableRelease(t);
	checkExit(fixture.prepare(), 0);
	const replay = nativeReplay(fixture);
	const before = fixture.log();
	const verify = digest => replay.verify(digest, ['--release-dir', fixture.release]);
	const reject = (result, message) => {
		checkExit(result, 1, message);
		assert.equal(result.stdout, '');
	};
	const reviseIndex = (change, action) => {
		const evidence = structuredClone(replay.evidence);
		change(evidence);
		const bytes = JSON.stringify(evidence);
		withArtifactChange(replay.index, bytes, () => action(sha256(bytes)));
	};
	const rejectIndex = (change, message) => reviseIndex(change, pin => reject(verify(pin), message));
	reject(verify('a'.repeat(64)), /differs from the reviewed digest/);
	rejectIndex(evidence => { evidence.manifestSha256 = 'b'.repeat(64); }, /SHA256SUMS differs from the native test evidence/);
	rejectIndex(evidence => { evidence.source.attempt = '2'; }, /another candidate source or attempt/);
	rejectIndex(evidence => evidence.targets.pop(), /Missing, unexpected or duplicate native test targets/);
	rejectIndex(evidence => evidence.targets.push(evidence.targets[0]), /Missing, unexpected or duplicate native test targets/);
	rejectIndex(evidence => { delete evidence.targets[0].logs['upgrade-pair']; }, /missing or unexpected native test records/);
	rejectIndex(evidence => { evidence.targets[0].logs['framework-install'].exitCode = 1; }, /missing successful native test record/);
	const installLog = replay.logPath('linux-x64', 'framework-install');
	const wrongBuild = fixture.build.replace(/\+\d+\./u, '+0.');
	const wrongLog = fs.readFileSync(installLog, 'utf8').replace(`facade ${fixture.build}`, `facade ${wrongBuild}`);
	withArtifactChange(installLog, wrongLog, () => rejectIndex(evidence => {
		evidence.targets.find(record => record.target === 'linux-x64').logs['framework-install'].sha256 = sha256(wrongLog);
	}, /Framework install did not report the installed Shell BUILD/));

	const target = 'win32-arm64';
	const check = 'install-pair';
	const changeEditorRecord = (change, message) => rejectIndex(evidence => {
		change(evidence.targets.find(record => record.target === target).logs[check]);
	}, message);
	const log = replay.logPath(target, check);
	const original = fs.readFileSync(log, 'utf8');
	withArtifactChange(log, undefined, () => reject(verify(), /missing or invalid evidence file/));
	withArtifactChange(log, original + 'changed', () => reject(verify(), /log differs from the native test record/));
	const rejectLog = (change, message) => {
		const changed = change(original);
		withArtifactChange(log, changed, () => changeEditorRecord(record => { record.sha256 = sha256(changed); }, message));
	};
	const window = fileFor(fixture.version, 'universal');
	const wrongWindow = path.join(replay.packages, 'extension-' + target, 'vsix', window);
	changeEditorRecord(record => {
		record.inputs = { ...record.inputs, [window]: sha256(fs.readFileSync(wrongWindow)) };
	}, /package inputs differ/);
	changeEditorRecord(record => { record.target = 'win32-x64'; }, /target or package inputs differ/);
	changeEditorRecord(record => { record.source = { ...record.source, attempt: '2' }; }, /source, target or package inputs differ/);
	rejectLog(bytes => bytes.replace('Isolated editor profile cleanup finished.\r\n', ''), /missing or repeated editor cleanup/);
	rejectLog(bytes => bytes.replace('"implementation":"framework"', '"implementation":"legacy"'), /missing exact installed editor result after cleanup/);

	const winEvidence = path.join(replay.packages, 'extension-' + target, evidenceFile);
	const record = JSON.parse(fs.readFileSync(winEvidence, 'utf8'));
	delete record.signing;
	const replaceStamp = (record, message, { keepPin = false } = {}) => {
		const bytes = JSON.stringify(record);
		withArtifactChange(winEvidence, bytes, () => {
			if (keepPin) reject(verify(), message);
			else rejectIndex(evidence => {
				evidence.targets.find(item => item.target === target).packageEvidenceSha256 = sha256(bytes);
			}, message);
		});
	};
	replaceStamp(record, /package evidence differs from the reviewed digest/, { keepPin: true });
	replaceStamp(record, /missing trusted signing evidence/);
	const native = path.join(replay.packages, 'extension-' + target);
	const withheld = path.join(replay.packages, 'withheld');
	fs.renameSync(native, withheld);
	try {
		reject(verify(), /Missing or unexpected native package targets/);
	} finally {
		fs.renameSync(withheld, native);
	}
	const stagedVsix = path.join(native, 'vsix', fileFor(fixture.version, target));
	withArtifactChange(stagedVsix, fs.readFileSync(stagedVsix), () => {
		vsix(stagedVsix, { target, name: 'facadecode', version: fixture.version,
			programs: [...programsFor(target), ['VERSION', fixture.build + '\n'], ['fixture', 'different package with the same version']],
		});
		const changed = captureNativePackage(native, target, fixture.version, fixture.source, {
			signing: JSON.parse(fs.readFileSync(winEvidence, 'utf8')).signing,
		});
		replaceStamp(changed, /differs from the retained native package/);
	});
	withArtifactChange(path.join(fixture.release, frameworkArchive(target)), undefined, () => {
		reject(verify(), /missing, unexpected or duplicate attached files/);
	});
	assert.equal(fixture.log(), before);
	assert.equal(fixture.latest(), 'extension/' + fixture.oldVersion);
	assert.equal(fs.existsSync(fixture.output), false);
});

test('a Pre-release starts without notes, and publishing needs the owner\'s notes and keeps them', t => {
	// The plan job checks the notes, and every publishing job runs only after plan succeeds.
	const workflow = fs.readFileSync(path.join(import.meta.dirname, '../../../.github/workflows/extension-release.yml'), 'utf8');
	const jobs = Object.fromEntries(workflow.split(/^jobs:$/m)[1].split(/^  (?=[a-z]+:$)/m).filter(Boolean)
		.map(block => [block.slice(0, block.indexOf(':')), block]));
	assert.match(jobs.plan, /if \[\[ "\$MODE" == publish \]\]; then\n\s+node extension\/vscode\/scripts\/release\.mjs check-notes --tag "\$TAG"/);
	for (const [name, block] of Object.entries(jobs)) {
		if (name !== 'plan') assert.doesNotMatch(block, /check-notes/, `${name} checks the notes`);
	}
	assert.match(jobs.mirror, /^    needs: plan$/m);
	assert.doesNotMatch(jobs.mirror, /always\(\)|cancelled\(\)/);
	for (const name of ['stores', 'promote']) {
		assert.match(jobs[name], /^    needs: \[plan, mirror[\],]/m, `${name} needs plan and mirror`);
		assert.match(jobs[name], /needs\.mirror\.result == 'success'/, `${name} runs only after mirror`);
	}
	for (const product of ['framework', 'extension']) {
		const fixture = disposableRelease(t, { split: true, product });
		checkExit(fixture.prepare(), 0);
		assert.equal(fixture.state().notes, '');
		const prepared = fixture.log();
		for (const blank of ['', ' \n']) {
			fixture.writeNotes(blank);
			checkExit(fixture.command('check-notes'), 1, /has no release notes. Write them on the GitHub Release/);
		}
		assert.equal(fixture.log().slice(prepared.length), 'github release view\ngithub release view\n');
		const notes = `## ${fixture.version}\n\n- Written by the owner.\n`;
		fixture.writeNotes(notes);
		checkExit(fixture.command('check-notes'), 0);
		checkExit(fixture.prepare(), 0);
		checkExit(fixture.command('mirror'), 0);
		const pin = ['--manifest-digest', sha256(fs.readFileSync(path.join(fixture.release, SUMS)))];
		if (product === 'extension') checkExit(fixture.command('stores', pin, { fault: 'stores-matching' }), 0);
		checkExit(fixture.command('promote', pin), 0);
		assert.equal(fixture.state().prerelease, false);
		assert.equal(fixture.state().notes, notes);
	}
});

test('an Extension tag without its changelog section prepares nothing', t => {
	for (const options of [
		{},
		// A changelog left in the former folder does not stand in for the extension's own
		{ split: true, files: { 'extension/CHANGELOG.md': '# Changelog\n\n## 0.1.6\n\n- Current.\n' } },
	]) {
		const fixture = disposableRelease(t, { changelog: '# Changelog\n\n## 0.1.5\n\n- Older.\n', ...options });
		checkExit(fixture.prepare(), 1, /CHANGELOG.md has no section for 0.1.6/);
		assert.equal(fixture.log(), '');
		assert.equal(fs.existsSync(fixture.release), false);
	}
});

test('release preparation refuses invalid native inputs before writing the GitHub draft', t => {
	const fixture = disposableRelease(t);
	const win = path.join(fixture.inputs, 'extension-win32-x64', evidenceFile);
	const mac = path.join(fixture.inputs, 'extension-darwin-arm64', evidenceFile);
	const linux = path.join(fixture.inputs, 'extension-linux-x64');
	const linuxArchive = path.join(linux, 'framework', frameworkArchive('linux-x64'));
	const linuxVsix = path.join(linux, 'vsix', fileFor(fixture.version, 'linux-x64'));
	const changedRecord = (file, action) => {
		const record = JSON.parse(fs.readFileSync(file, 'utf8'));
		action(record);
		return JSON.stringify(record);
	};
	withArtifactChange(win, changedRecord(win, record => { delete record.signing; }), () => {
		checkExit(fixture.prepare(), 1, /win32-x64 is missing trusted signing evidence/);
	});
	withArtifactChange(win, changedRecord(win, record => { record.signing.programs['facade.exe'] = '0'.repeat(64); }), () => {
		checkExit(fixture.prepare(), 1, /signing evidence differs from the packaged programs/);
	});
	withArtifactChange(mac, changedRecord(mac, record => { delete record.macSigning; }), () => {
		checkExit(fixture.prepare(), 1, /darwin-arm64 is missing macOS signature and notarization evidence/);
	});
	withArtifactChange(mac, changedRecord(mac, record => { record.macSigning.notarization.status = 'Invalid'; }), () => {
		checkExit(fixture.prepare(), 1, /Missing accepted Apple notarization evidence/);
	});
	withArtifactChange(mac, changedRecord(mac, record => { record.macSigning.programs.facade = '0'.repeat(64); }), () => {
		checkExit(fixture.prepare(), 1, /Mac signing evidence differs from the packaged programs/);
	});
	withArtifactChange(win, changedRecord(win, record => { record.source.attempt = '2'; }), () => {
		checkExit(fixture.prepare(), 1, /stale candidate source or run attempt/);
	});
	withArtifactChange(linuxArchive, 'corrupt archive', () => {
		checkExit(fixture.prepare(), 1, /differs from its candidate SHA256SUMS/);
	});
	withArtifactChange(linuxArchive, undefined, () => {
		checkExit(fixture.prepare(), 1, /Missing or unexpected files in framework/);
	});
	withArtifactChange(linuxVsix, fs.readFileSync(linuxVsix), () => {
		vsix(linuxVsix, { target: 'linux-x64', name: 'facadecode', version: fixture.oldVersion });
		checkExit(fixture.prepare(), 1, /wrong version/);
		vsix(linuxVsix, { target: 'linux-arm64', name: 'facadecode', version: fixture.version });
		checkExit(fixture.prepare(), 1, /wrong target/);
	});
	assert.equal(fixture.log(), '');
	assert.equal(fs.existsSync(fixture.release), false);
});

test('retrying the Pre-release job keeps the original package attempt and bytes', t => {
	const fixture = disposableRelease(t);
	const input = ['--input-dir', fixture.inputs];
	checkExit(fixture.command('github', input, { fault: 'draft-download-fails' }), 1, /disposable draft download failed/);
	const draftSums = fs.readFileSync(path.join(fixture.release, 'SHA256SUMS'));
	checkExit(fixture.command('github', input, { attempt: '2' }), 1, /stale candidate source or run attempt/);
	checkExit(fixture.command('github', [...input, '--package-attempt', ''], { attempt: '2' }), 1, /Invalid GitHub attempt/);
	checkExit(fixture.command('github', [...input, '--package-attempt', fixture.source.attempt], { attempt: '2' }), 0);
	assert.deepStrictEqual(fs.readFileSync(path.join(fixture.release, 'SHA256SUMS')), draftSums);
	assert.match(fixture.log(), /github release create\ngithub release download\ngithub release view\ngithub release download\ngithub release download\ngithub release view\ngithub release edit/);
});

test('release preparation leaves a draft closed if GitHub lists an extra attachment', t => {
	const fixture = disposableRelease(t);
	checkExit(fixture.command('github', ['--input-dir', fixture.inputs], { fault: 'extra-draft-asset' }), 1,
		/missing, unexpected or duplicate attached files/);
	checkExit(fixture.command('verify'), 1, /is still a draft/);
	assert.doesNotMatch(fixture.log(), /github release edit/);
});

test('release promotion checks the accepted source and bytes before switching stable', t => {
	const fixture = disposableRelease(t);
	checkExit(fixture.prepare(), 0);
	const sourceRecord = path.join(fixture.release, 'release-candidate.json');
	const candidate = JSON.parse(fs.readFileSync(sourceRecord, 'utf8'));
	assert.deepStrictEqual(candidate.source, fixture.source);
	assert.deepStrictEqual(Object.keys(candidate.windowsSignatures).sort(), ['win32-arm64', 'win32-x64']);
	assert.deepStrictEqual(Object.keys(candidate.macosSignatures).sort(), ['darwin-arm64', 'darwin-x64']);
	for (const [target, signing] of Object.entries(candidate.windowsSignatures)) {
		const packageFile = fileFor(fixture.version, target);
		assert.deepStrictEqual(candidate.assets.find(asset => asset.target === target), {
			target, file: packageFile, sha256: sha256(fs.readFileSync(path.join(fixture.release, packageFile))),
		});
		assert.deepStrictEqual(Object.keys(signing.programs).sort(), frameworkPrograms(target).sort());
	}
	const window = fileFor(fixture.version, 'universal');
	const linuxWindow = path.join(fixture.inputs, 'extension-linux-x64', 'vsix', window);
	assert.deepStrictEqual(fs.readFileSync(path.join(fixture.release, window)), fs.readFileSync(linuxWindow));

	checkExit(fixture.command('mirror'), 0);
	const sumFile = path.join(fixture.release, 'SHA256SUMS');
	const digest = sha256(fs.readFileSync(sumFile));
	assert.equal(fs.readFileSync(fixture.output, 'utf8'), 'manifest=' + digest + '\n');
	const promote = fault => fixture.command('promote', ['--manifest-digest', digest], { fault });
	const releaseArchive = path.join(fixture.release, frameworkArchive('linux-x64'));
	const staged = path.join(fixture.mirror, 'releases', fixture.version);
	const mirroredArchive = path.join(staged, frameworkArchive('linux-x64'));
	const rewriteSums = (changedFile, action) => {
		const sums = parseChecksums(fs.readFileSync(sumFile, 'utf8'));
		sums.set(path.basename(changedFile), sha256(fs.readFileSync(changedFile)));
		withArtifactChange(sumFile, checksumsText([...sums].map(([file, sha256]) => ({ file, sha256 }))), action);
	};
	withArtifactChange(releaseArchive, 'corrupt', () => {
		checkExit(promote(), 1, /differs from SHA256SUMS/);
		rewriteSums(releaseArchive, () => checkExit(promote(), 1, /files differ from the accepted candidate record/));
	});
	withArtifactChange(releaseArchive, undefined, () => checkExit(promote(), 1, /missing, unexpected or duplicate attached files/));
	withArtifactChange(sourceRecord, undefined, () => checkExit(promote(), 1, /missing its accepted candidate record/));
	const unexpected = path.join(fixture.release, 'unexpected.txt');
	fs.writeFileSync(unexpected, 'unapproved attachment');
	checkExit(promote(), 1, /missing, unexpected or duplicate attached files/);
	fs.unlinkSync(unexpected);
	withArtifactChange(sourceRecord, JSON.stringify({ ...candidate, source: { ...candidate.source, tree: 'f'.repeat(40) } }), () => {
		rewriteSums(sourceRecord, () => checkExit(promote(), 1, /stale candidate source/));
	});
	withArtifactChange(path.join(fixture.release, window), fs.readFileSync(linuxWindow), () => {
		const releaseWindow = path.join(fixture.release, window);
		vsix(releaseWindow, { name: 'facadecode-window', version: fixture.oldVersion });
		rewriteSums(releaseWindow, () => checkExit(promote(), 1, /wrong version/));
	});
	withArtifactChange(mirroredArchive, undefined, () => checkExit(promote(), 1, /missing from the staged mirror/));
	withArtifactChange(mirroredArchive, 'changed at the website', () => checkExit(promote(), 1, /differs from the GitHub Release/));
	checkExit(fixture.command('promote', ['--manifest-digest', '0'.repeat(64)]), 1, /SHA256SUMS changed after mirroring/);
	assert.equal(fs.readFileSync(fixture.marker, 'utf8'), fixture.oldVersion + '\n');
	assert.doesNotMatch(fixture.log(), /r2 put facade-framework-version\.txt|github release edit --latest/);
	assert.equal(fixture.latest(), 'extension/' + fixture.oldVersion);

	for (const [fault, mismatch] of [
		['stable-marker-changed', /facade-framework-version\.txt differs from the GitHub Release/],
		['stable-alias-changed', /install\.ps1 differs from the GitHub Release/],
	]) {
		withArtifactChange(fixture.marker, fixture.oldVersion + '\n', () => checkExit(promote(fault), 1, mismatch));
		assert.doesNotMatch(fixture.log(), /github release edit --latest/);
		assert.equal(fixture.latest(), 'extension/' + fixture.oldVersion);
	}
	checkExit(promote(), 0);
	assert.equal(fixture.latest(), fixture.tag);
	assert.equal(fs.readFileSync(fixture.marker, 'utf8'), fixture.build + '\n');
	for (const file of fs.readdirSync(fixture.release)) {
		assert.deepStrictEqual(fs.readFileSync(path.join(staged, file)), fs.readFileSync(path.join(fixture.release, file)));
	}
	const actions = fixture.log().split('\n');
	assert.deepStrictEqual(actions.slice(actions.lastIndexOf('r2 put facade-framework-version.txt'), -1), [
		'r2 put facade-framework-version.txt',
		'website get /facade-framework-version.txt',
		'website get /install.sh',
		'website get /install.ps1',
		'website get /facade-framework-version.txt',
		'github release edit --latest',
		'github api repos/y5ez3g/facadecode/releases/latest',
		'github release list',
	]);
});

test('partial promotion resumes the same pin and refuses a competing marker', t => {
	const fixture = disposableRelease(t);
	checkExit(fixture.prepare(), 0);
	checkExit(fixture.command('mirror'), 0);
	const digest = sha256(fs.readFileSync(path.join(fixture.release, 'SHA256SUMS')));
	const pin = ['--manifest-digest', digest];
	const marker = fixture.build + '\n';
	const oldLatest = 'extension/' + fixture.oldVersion;
	const markerWrites = () => fixture.log().match(/^r2 put facade-framework-version\.txt$/gm)?.length ?? 0;

	checkExit(fixture.command('promote', pin, { fault: 'stable-alias-changed' }), 1,
		/The website accepted the stable marker write for Facade Framework .*Stable read-back failed.*install\.ps1 differs/);
	assert.equal(fs.readFileSync(fixture.marker, 'utf8'), marker);
	assert.equal(fixture.latest(), oldLatest);
	assert.equal(markerWrites(), 1);

	checkExit(fixture.command('promote', ['--resume', '--manifest-digest', '0'.repeat(64)]), 1,
		/SHA256SUMS changed after mirroring/);
	withArtifactChange(fixture.marker, '0.0.2\n', () => {
		checkExit(fixture.command('promote', [...pin, '--resume']), 1, /facade-framework-version\.txt differs/);
		assert.equal(fs.readFileSync(fixture.marker, 'utf8'), '0.0.2\n');
		assert.equal(fixture.latest(), oldLatest);
	});

	withArtifactChange(fixture.marker, marker, () => {
		checkExit(fixture.command('promote', [...pin, '--resume'], { fault: 'competing-stable-marker' }), 1,
			/facade-framework-version\.txt differs/);
		assert.equal(fs.readFileSync(fixture.marker, 'utf8'), '0.0.2\n');
		assert.equal(fixture.latest(), oldLatest);
	});

	checkExit(fixture.command('promote', [...pin, '--resume']), 0);
	checkExit(fixture.command('promote', pin), 0);
	assert.equal(fixture.latest(), fixture.tag);
	assert.equal(fs.readFileSync(fixture.marker, 'utf8'), marker);
	assert.equal(markerWrites(), 1);
});

test('stores refuse wrong existing bytes before uploading any missing package', t => {
	const fixture = disposableRelease(t);
	checkExit(fixture.prepare(), 0);
	checkExit(fixture.command('mirror'), 0);
	const digest = sha256(fs.readFileSync(path.join(fixture.release, 'SHA256SUMS')));
	const pin = ['--manifest-digest', digest];
	checkExit(fixture.command('stores', pin, { fault: 'marketplace-wrong-bytes' }), 1, /Marketplace serves another facadecode-linux-x64/);
	checkExit(fixture.command('stores', pin, { fault: 'open-vsx-wrong-bytes' }), 1, /Open VSX serves another facadecode-linux-x64/);
	assert.equal(fixture.log().match(/store read store-fixture\.invalid\/changed\.vsix/g)?.length, 2);
	assert.doesNotMatch(fixture.log(), /unexpected subprocess|r2 put facade-framework-version\.txt|github release edit --latest/);
});

test('the stores get the Window Component before the packages that install it', () => {
	const ordered = storeOrder(targetsFor('0.1.2').map(target => ({ target })));
	assert.equal(ordered[0].target, 'universal');
	assert.equal(ordered.length, 7);
});

test('a Marketplace version counts only for the same component, version and platform', () => {
	const listed = [
		{ component: 'facadecode', version: '0.1.2', target: 'linux-x64', url: 'https://x/linux' },
		{ component: 'facadecode', version: '0.1.1', target: 'darwin-x64', url: 'https://x/old' },
		{ component: 'facadecode-window', version: '0.1.2', target: 'universal', url: 'https://x/window' }
	];
	assert.equal(marketplaceFile(listed, '0.1.2', { target: 'linux-x64' }), 'https://x/linux');
	assert.equal(marketplaceFile(listed, '0.1.2', { target: 'universal' }), 'https://x/window');
	assert.equal(marketplaceFile(listed, '0.1.2', { target: 'darwin-x64' }), undefined);
	assert.equal(marketplaceFile(listed, '0.1.2', { target: 'win32-x64' }), undefined);
});
