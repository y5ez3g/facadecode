// Capture and verify the exact native package files produced by a candidate's GitHub workflow.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';
import { frameworkArchive, frameworkPrograms } from '../../../framework/scripts/package-framework.mjs';
import { FRAMEWORK, FRAMEWORK_BUILD_FILE, declaredFrameworkVersion, parseFrameworkBuild, releasedFrameworkBuild, sourceBuild, workspaceVersion } from '../../scripts/framework.mjs';
import { filesOfZip, packageTarget } from '../../scripts/native.mjs';
import { fileFor, nativeTargets, parseChecksums, sha256, targetsFor, verifyVsix } from './release-assets.mjs';
import { verifyTimestampedSignatures } from './sign.mjs';
import { verifyMacBinaries, verifyMacSigningRecord } from './sign-macos.mjs';

export const evidenceFile = 'native-package-evidence.json';

function platforms(product, version) {
	assert.ok(product === 'extension' || product === 'framework', 'Unknown release product ' + product);
	assert.ok(/^\d+\.\d+\.\d+$/u.test(version ?? ''), 'Supply a candidate version as major.minor.patch.');
	return product === 'framework' ? nativeTargets : targetsFor(version).filter(target => target !== 'universal');
}

export function validateSource({ revision, tree, run, attempt }) {
	for (const [field, hash] of Object.entries({ revision, tree })) {
		assert.ok(typeof hash === 'string' && /^[a-f0-9]{40}$/u.test(hash), 'Invalid candidate ' + field);
	}
	for (const [field, number] of Object.entries({ run, attempt })) {
		assert.ok(typeof number === 'string' && /^[1-9][0-9]*$/u.test(number), 'Invalid GitHub ' + field);
	}
}

function fileBytes(directory, relative) {
	const file = path.join(directory, relative);
	assert.ok(fs.lstatSync(file).isFile(), relative + ' is not a regular artifact file');
	return fs.readFileSync(file);
}

function requireFiles(directory, subdirectory, names) {
	const folder = path.join(directory, subdirectory);
	assert.ok(fs.lstatSync(folder).isDirectory(), subdirectory + ' is not an artifact directory');
	assert.deepStrictEqual(fs.readdirSync(folder).sort(), [...names].sort(),
		'Missing or unexpected files in ' + subdirectory);
}

export function verifyArchivePrograms(archive, vsix, target, build) {
	const editor = vsix && new Map(filesOfZip(vsix).map(file => [file.name, file.bytes]));
	const windows = target.startsWith('win32-');
	const zip = windows ? new Map(filesOfZip(archive).map(file => [file.name, file.bytes])) : null;
	const member = name => zip ? zip.get(name)
		: execFileSync('tar', ['-xOf', archive, name], { maxBuffer: 64 * 1024 * 1024 });
	const programs = frameworkPrograms(target).map(name => {
		const bytes = member(name);
		assert.ok(bytes?.length, 'Framework archive is missing ' + name);
		if (editor) assert.ok(editor.get('extension/bin/' + name)?.equals(bytes), name + ' differs from the paired VSIX');
		return [name, bytes];
	});
	const marker = member(FRAMEWORK_BUILD_FILE);
	// Earlier release candidates recorded a numeric archive version before VSIXs carried BUILD.
	if (editor && (build === undefined || parseFrameworkBuild(build)?.revision)) {
		assert.ok(marker && editor.get('extension/bin/' + FRAMEWORK_BUILD_FILE)?.equals(marker), 'Facade Framework archive BUILD differs from the paired VSIX');
	}
	const text = marker?.toString('utf8');
	if (build !== undefined) assert.equal(text, build + '\n', 'Facade Framework archive names a different BUILD');
	return { programs, marker: text };
}

/** Check the released VSIX's companion BUILD and give its programs for signature evidence. */
export function verifyVsixPrograms(vsix, target, build) {
	const files = new Map(filesOfZip(vsix).map(file => [file.name, file.bytes]));
	assert.equal(files.get('extension/bin/' + FRAMEWORK_BUILD_FILE)?.toString('utf8'), build + '\n', 'VSIX names a different BUILD');
	return frameworkPrograms(target).map(name => {
		const bytes = files.get('extension/bin/' + name);
		assert.ok(bytes?.length, 'VSIX is missing ' + name);
		return [name, bytes];
	});
}

function verifyPackagedSignatures(programs, verify) {
	const stage = fs.mkdtempSync(path.join(os.tmpdir(), 'facade-signature-check-'));
	try {
		const files = programs.map(([name, bytes]) => {
			const file = path.join(stage, name);
			fs.mkdirSync(path.dirname(file), { recursive: true });
			fs.writeFileSync(file, bytes, { mode: 0o755 });
			return file;
		});
		verify(files);
	} finally {
		fs.rmSync(stage, { recursive: true, force: true });
	}
}

export function signingRecord(programs) {
	return {
		method: 'windows-authenticode-timestamp',
		programs: Object.fromEntries(programs.map(([name, bytes]) => [name, sha256(bytes)])),
	};
}

export function captureNativePackage(directory, target, version, source, {
	product = 'extension', frameworkVersion, signing, macSigning, verifySignatures = false, verifyMacSignatures = false,
} = {}) {
	validateSource(source);
	assert.ok(platforms(product, version).includes(target), 'Unexpected package target ' + target);
	const vsixName = fileFor(version, target);
	const componentName = fileFor(version, 'universal');
	const vsix = 'vsix/' + vsixName;
	const component = 'vsix/' + componentName;
	const archiveName = frameworkArchive(target);
	const archive = 'framework/' + archiveName;
	const manifest = 'framework/SHA256SUMS';
	const editor = product === 'extension';
	if (editor) {
		requireFiles(directory, 'vsix', [vsixName, componentName]);
		verifyVsix(version, target, path.join(directory, vsix), frameworkVersion);
		verifyVsix(version, 'universal', path.join(directory, component));
	}
	requireFiles(directory, 'framework', [archiveName, 'SHA256SUMS']);
	const checksumBytes = fileBytes(directory, manifest);
	const names = editor ? [vsix, component, archive, manifest] : [archive, manifest];
	const files = Object.fromEntries(names.map(file => {
		const bytes = file === manifest ? checksumBytes : fileBytes(directory, file);
		return [file, { size: bytes.length, sha256: sha256(bytes) }];
	}));
	const checksums = parseChecksums(checksumBytes.toString('utf8'));
	assert.deepStrictEqual([...checksums], [[archiveName, files[archive].sha256]],
		archiveName + ' differs from its candidate SHA256SUMS');
	const { programs, marker } = verifyArchivePrograms(path.resolve(directory, archive), editor ? path.join(directory, vsix) : undefined, target);
	const build = marker?.trimEnd();
	const parsed = parseFrameworkBuild(build);
	const label = editor ? 'VSIX' : 'Framework archive';
	assert.equal(parsed?.version, frameworkVersion ?? version, label + ' BUILD differs from the Framework version');
	assert.ok(parsed.time, label + ' has no dated BUILD');
	if (!editor || frameworkVersion !== undefined) assert.ok(parsed.framework, label + ' BUILD has no Framework release marker');
	// An Extension that declares its Framework may carry that Framework's release, of another commit: its exact build is checked
	// by whoever records or releases it (DEV-15)
	if (!editor || frameworkVersion === undefined) {
		assert.equal(parsed?.revision, source.revision, label + ' BUILD differs from the source revision');
	}
	assert.equal(marker, build + '\n', 'Invalid ' + label + ' BUILD marker');
	const record = { target, version, build, source, files };
	if (verifySignatures || signing !== undefined) {
		assert.ok(target.startsWith('win32-'), 'Unexpected Windows signing evidence for ' + target);
		record.signing = signingRecord(programs);
		if (verifySignatures) {
			packageTarget(target);
			verifyPackagedSignatures(programs, verifyTimestampedSignatures);
		} else {
			assert.deepStrictEqual(signing, record.signing, target + ' signing evidence differs from the packaged programs');
		}
	}
	if (macSigning !== undefined || verifyMacSignatures) {
		assert.ok(target.startsWith('darwin-'), 'Unexpected macOS signing evidence for ' + target);
		record.macSigning = verifyMacSigningRecord(macSigning, programs);
		if (verifyMacSignatures) {
			packageTarget(target);
			verifyPackagedSignatures(programs, verifyMacBinaries);
		}
	}
	return record;
}

export function verifyNativePackages(directory, version, source, {
	product = 'extension', frameworkVersion, requireSigning = false, requireMacSigning = requireSigning, evidenceDigests,
} = {}) {
	validateSource(source);
	const targets = platforms(product, version);
	const prefix = product + '-';
	const expected = targets.map(target => prefix + target);
	const present = fs.readdirSync(directory, { withFileTypes: true })
		.filter(entry => entry.isDirectory() && /^(extension|framework)-/.test(entry.name)).map(entry => entry.name);
	assert.deepStrictEqual(present.sort(), [...expected].sort(), 'Missing or unexpected native package targets');
	return targets.map(target => {
		const folder = prefix + target;
		requireFiles(directory, folder, product === 'extension' ? ['framework', evidenceFile, 'vsix'] : ['framework', evidenceFile]);
		const root = path.join(directory, folder);
		const bytes = fileBytes(root, evidenceFile);
		if (evidenceDigests) {
			assert.equal(sha256(bytes), evidenceDigests.get(target), target + ' package evidence differs from the reviewed digest');
		}
		const record = JSON.parse(bytes.toString('utf8'));
		assert.deepStrictEqual(record.source, source, target + ' has a stale candidate source or run attempt');
		if (requireSigning && target.startsWith('win32-')) {
			assert.ok(record.signing, target + ' is missing trusted signing evidence');
		}
		if (requireMacSigning && target.startsWith('darwin-')) {
			assert.ok(record.macSigning, target + ' is missing macOS signature and notarization evidence');
		}
		const current = captureNativePackage(root, target, version, source, {
			product, frameworkVersion, signing: record.signing, macSigning: record.macSigning,
		});
		assert.deepStrictEqual(record, current, target + ' package bytes differ from the tested files');
		return current;
	});
}

function head(ref) {
	return execFileSync('git', ['rev-parse', '--verify', ref], { encoding: 'utf8' }).trim();
}

async function main(args) {
	const { values, positionals } = parseArgs({
		args, allowPositionals: true, options: {
			target: { type: 'string' }, product: { type: 'string', default: 'extension' }, version: { type: 'string' }, revision: { type: 'string' },
			tree: { type: 'string' }, run: { type: 'string' }, attempt: { type: 'string' },
			sign: { type: 'boolean' },
			'mac-signing': { type: 'string' },
		}
	});
	const [mode, directory] = positionals;
	assert.equal(positionals.length, 2, 'Supply a stamp or verify command and the artifact directory.');
	const { product } = values;
	assert.ok(product === 'extension' || product === 'framework', 'Unknown release product ' + product);
	const manifest = product === 'extension' ? JSON.parse(fs.readFileSync(new URL('../package.json', import.meta.url), 'utf8')) : undefined;
	const frameworkVersion = manifest && declaredFrameworkVersion(manifest);
	if (mode === 'stamp') {
		const version = manifest?.version ?? workspaceVersion(fs.readFileSync(path.join(FRAMEWORK, 'Cargo.toml'), 'utf8'));
		const source = { revision: head('HEAD'), tree: head('HEAD^{tree}'),
			run: process.env.GITHUB_RUN_ID, attempt: process.env.GITHUB_RUN_ATTEMPT };
		const macReceipt = values['mac-signing'];
		const macSigning = macReceipt === undefined ? undefined : JSON.parse(fs.readFileSync(macReceipt, 'utf8'));
		const record = captureNativePackage(directory, values.target, version, source, {
			product, frameworkVersion, verifySignatures: values.sign, macSigning, verifyMacSignatures: macReceipt !== undefined,
		});
		// The programs packaging took (DEV-14): an Extension's declared Framework release unless CI built framework/
		const released = frameworkVersion !== undefined && process.env.FACADE_FRAMEWORK_PROGRAMS !== 'source';
		assert.equal(record.build, released ? await releasedFrameworkBuild(frameworkVersion) : sourceBuild(frameworkVersion ?? version),
			released ? `Native package BUILD differs from the release framework/${frameworkVersion}` : 'Native package BUILD differs from its source commit');
		fs.writeFileSync(path.join(directory, evidenceFile), JSON.stringify(record, null, 2) + '\n');
		console.log('Recorded native package evidence for ' + values.target + ' on ' + source.tree);
		return;
	}
	assert.equal(mode, 'verify', 'Supply a stamp or verify command.');
	const { revision, tree, run, attempt } = values;
	const packages = verifyNativePackages(directory, values.version, { revision, tree, run, attempt }, { product, frameworkVersion, requireSigning: values.sign });
	console.log(packages.length + ' native package sets match candidate tree ' + tree + ' and GitHub attempt ' + run + '/' + attempt);
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
	try { await main(process.argv.slice(2)); }
	catch (error) { console.error(error.message); process.exitCode = 1; }
}
