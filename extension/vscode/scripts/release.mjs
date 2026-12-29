// Prepares each product's tested files on the GitHub Pre-release of its own tag.
// The owner-approved publish workflow promotes those bytes to the product's release origins.
//
//   node scripts/release.mjs github --tag <product>/<v> --input-dir <dir>    tested files of this workflow attempt
//   node scripts/release.mjs github --backfill                              every version in archive/catalog.json
//   node scripts/release.mjs build-needed --tag <product>/<v> [--mode prepare|mirror|publish]
//   node scripts/release.mjs verify --tag <product>/<v>                     verify an existing GitHub candidate
//   node scripts/release.mjs verify --tag extension/<v> --evidence-dir <dir> --evidence-digest <sha256> [--release-dir <dir>]
//   node scripts/release.mjs check-notes --tag <product>/<v>                 stop when the Release has no notes yet
//   node scripts/release.mjs mirror --tag <product>/<v> [--mode mirror|publish]
//   node scripts/release.mjs stores --tag extension/<v> --manifest-digest <sha256>  publish the verified mirror bytes
//   node scripts/release.mjs promote --tag <product>/<v> --manifest-digest <sha256> [--resume]
//   node scripts/release.mjs version <product>/<v>                           change one product's version
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';
import { frameworkArchive, frameworkInstallers, frameworkVersionFile } from '../../../framework/scripts/package-framework.mjs';
import { FRAMEWORK, compareFrameworkBuilds, declaredFrameworkVersion, parseFrameworkBuild, releasedFrameworkBuild, sourceBuild, withWorkspaceVersion, workspaceVersion } from '../../scripts/framework.mjs';
import { signingRecord, validateSource, verifyArchivePrograms, verifyNativePackages, verifyVsixPrograms } from './native-package-evidence.mjs';
import { verifyMacSigningRecord } from './sign-macos.mjs';
import {
	SUMS, checksumsText, compareVersions, fileFor, nativeTargets, parseChecksums, sha256, targetsFor, verifyVsix,
} from './release-assets.mjs';
import { publishMirror, pruneMirror } from './release-mirror.mjs';
import { readNativeTestEvidence, verifyNativeTestEvidence } from './release-native-evidence.mjs';

export { SUMS, checksumsText, compareVersions, fileFor, parseChecksums, sha256, targetsFor, verifyVsix } from './release-assets.mjs';

const root = path.resolve(import.meta.dirname, '..');
const repository = 'y5ez3g/facadecode';
const vsce = '@vscode/vsce@4.1.0';
const ovsx = 'ovsx@1.3.0';
const candidateFile = 'release-candidate.json';
export function versionOfTag(tag) {
	const version = /^(?:extension|framework)\/(\d+\.\d+\.\d+)$/.exec(tag ?? '')?.[1];
	assert.ok(version, `Expected a tag extension/<major.minor.patch> or framework/<major.minor.patch>, not ${tag}`);
	return version;
}

/** The versions published to the stores before releases went to GitHub first; their original files and hashes. */
export function validateCatalog(catalog) {
	assert.equal(catalog.schemaVersion, 1, 'Unsupported archive catalog');
	assert.equal(catalog.repository, `https://github.com/${repository}.git`);
	assert.ok(Array.isArray(catalog.releases) && catalog.releases.length, 'No releases');
	const versions = new Set();
	for (const release of catalog.releases) {
		assert.match(release.version, /^\d+\.\d+\.\d+$/, 'Expected a release version');
		assert.ok(!versions.has(release.version), 'Duplicate release');
		versions.add(release.version);
		if (release.tag !== undefined) assert.equal(release.tag, `extension/${release.version}`, 'Wrong source tag');
		assert.ok(/^[a-f0-9]{40}$/.test(release.sourceRevision) || (release.tag && release.sourceRevision === release.tag), 'Invalid source revision');
		assert.ok(release.evidence && typeof release.evidence === 'object', 'Missing source evidence');
		assert.deepEqual(release.artifacts.map(a => a.target).sort(), [...targetsFor(release.version)].sort(),
			`Wrong, missing or duplicate platforms for ${release.version}`);
		for (const artifact of release.artifacts) {
			assert.equal(artifact.file, fileFor(release.version, artifact.target), 'Unexpected artifact name');
			assert.match(artifact.sha256, /^[a-f0-9]{64}$/, 'Invalid SHA-256');
			const url = new URL(artifact.sourceUrl);
			assert.equal(url.protocol, 'https:');
			assert.equal(url.hostname, 'facade.gallerycdn.vsassets.io');
			const component = artifact.target === 'universal' ? 'facadecode-window' : 'facadecode';
			assert.ok(url.pathname.startsWith(`/extensions/facade/${component}/${release.version}/`), 'Artifact URL names another release');
		}
	}
	return catalog;
}

/** The changelog's section for this version, without its heading. */
export function releaseNotes(changelog, version) {
	const lines = changelog.split('\n');
	const start = lines.findIndex(line => line.trim() === `## ${version}`);
	assert.ok(start >= 0, `CHANGELOG.md has no section for ${version}`);
	const end = lines.findIndex((line, i) => i > start && line.startsWith('## '));
	return lines.slice(start + 1, end < 0 ? undefined : end).join('\n').trim();
}

/** The standalone version marker and installers from the candidate's tag. */
function taggedInstallers(build, work, commit) {
	const releaseVersion = path.join(work, frameworkVersionFile);
	fs.writeFileSync(releaseVersion, build + '\n');
	const paths = [];
	for (const file of frameworkInstallers) {
		const installer = path.join(work, file);
		fs.writeFileSync(installer, releaseSource(commit, `framework/${file}`));
		paths.push(installer);
	}
	paths.push(releaseVersion);
	return paths.map(file => ({ file: path.basename(file), path: file, sha256: sha256(fs.readFileSync(file)) }));
}

function candidateAssets(assets) {
	return assets.map(({ target, file, sha256: digest }) => ({ ...(target ? { target } : {}), file, sha256: digest }));
}

function run(command, args, options = {}) {
	const result = spawnSync(command, args, { cwd: root, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024, ...options });
	if (result.error) throw result.error;
	return result;
}
function gh(args, options) {
	const result = run('gh', args, options);
	assert.equal(result.status, 0, result.stderr || result.stdout || `gh ${args[0]} failed`);
	return result.stdout;
}
async function download(url) {
	for (let attempt = 0; ; attempt++) {
		try {
			const response = await fetch(url, { signal: AbortSignal.timeout(120000) });
			assert.ok(response.ok, `${url}: HTTP ${response.status}`);
			return Buffer.from(await response.arrayBuffer());
		} catch (error) {
			if (attempt >= 2) throw error;
			await new Promise(resolve => setTimeout(resolve, 5000));
		}
	}
}

function existingRelease(tag) {
	const result = run('gh', ['release', 'view', tag, '--repo', repository, '--json', 'tagName,assets,isDraft,isPrerelease,body']);
	if (result.status !== 0) {
		assert.match(result.stderr, /release not found/i, result.stderr || 'Cannot read the release');
		return undefined;
	}
	return JSON.parse(result.stdout);
}

function releaseVersions(product, { stable = false } = {}) {
	const flags = stable ? ['--exclude-drafts', '--exclude-pre-releases'] : [];
	return JSON.parse(gh(['release', 'list', '--repo', repository, '--limit', '200', '--json', 'tagName', ...flags]))
		.flatMap(({ tagName }) => {
			const names = /^(extension|framework)\/(\d+\.\d+\.\d+)$/.exec(tagName);
			return names?.[1] === product ? [names[2]] : [];
		});
}

function frameworkFilesFor(release) {
	return release.standalone ? [...nativeTargets.map(frameworkArchive), ...frameworkInstallers, frameworkVersionFile] : [];
}

function releaseFiles(release) {
	const { product, version } = release;
	const editor = product === 'extension' ? targetsFor(version).map(target => ({ target, file: fileFor(version, target) })) : [];
	return [...editor, ...frameworkFilesFor(release).map(file => ({ file }))];
}

export function requiredReleaseFiles(release) {
	return [...releaseFiles(release).map(asset => asset.file), SUMS];
}

function requireReleaseAssets(release, expected, { allowMissing = false } = {}) {
	const present = release.assets.map(asset => asset.name).sort();
	const expectedNow = allowMissing ? expected.filter(file => present.includes(file)) : [...expected];
	assert.deepStrictEqual(present, expectedNow.sort(), `${release.tagName} has missing, unexpected or duplicate attached files`);
}

export function candidateNeedsBuild(spec, existing) {
	const present = new Set(existing?.assets.map(asset => asset.name));
	if (!present.size) {
		assert.ok(!existing || existing.isDraft || existing.isPrerelease, `${spec.tag} is already a stable Release`);
		return true;
	}
	assert.ok(requiredReleaseFiles(spec).every(file => present.has(file)),
		`${spec.tag} has an incomplete asset upload. Re-run the original failed GitHub Pre-release job to reuse its signed artifacts.`);
	return false;
}

/** Stages the requested Release assets and checks each against SHA256SUMS and any VSIX manifests. */
function stageRelease({ tag, version, declaredFramework }, dir, files, { archiveDir, manifestDigest } = {}) {
	fs.mkdirSync(dir, { recursive: true });
	const names = [SUMS, ...files.map(asset => asset.file)];
	if (archiveDir) {
		for (const file of names) {
			const original = path.join(archiveDir, file);
			assert.ok(fs.lstatSync(original, { throwIfNoEntry: false })?.isFile(), `${file} is not a regular archived release file`);
			fs.copyFileSync(original, path.join(dir, file));
		}
	} else {
		const patterns = names.flatMap(file => ['--pattern', file]);
		gh(['release', 'download', tag, '--repo', repository, '--dir', dir, '--clobber', ...patterns]);
	}
	const manifest = fs.readFileSync(path.join(dir, SUMS));
	if (manifestDigest) {
		assert.equal(sha256(manifest), manifestDigest, `${tag} ${SUMS} differs from the native test evidence`);
	}
	const sums = parseChecksums(manifest.toString('utf8'));
	return files.map(({ target, file }) => {
		assert.ok(sums.has(file), `${SUMS} on ${tag} does not list ${file}`);
		const local = path.join(dir, file);
		assert.ok(fs.existsSync(local), `${tag} has no ${file}`);
		assert.equal(sha256(fs.readFileSync(local)), sums.get(file), `${file} on ${tag} differs from ${SUMS}`);
		if (target) verifyVsix(version, target, local, declaredFramework);
		return { target, file, path: local, sha256: sums.get(file) };
	});
}

/**
 * Puts the files on the Release of `tag`, creating it at `commit` when it is new. An existing Release keeps every file it
 * has: a file of the same name with other bytes stops the release, and only missing files are added. Its notes are never
 * changed. The Release is then downloaded again and checked file by file.
 */
export function publishGithubRelease({ releaseSpec, assets, notes = '', latest, prerelease = false, work }) {
	const { tag, version, product } = releaseSpec;
	const display = product === 'framework' ? 'Framework' : 'Extension';
	const stage = fs.mkdtempSync(path.join(work, `${version}-`));
	fs.writeFileSync(path.join(stage, SUMS), checksumsText(assets));
	const files = [...assets.map(a => a.path), path.join(stage, SUMS)];
	const names = files.map(file => path.basename(file));
	const release = existingRelease(tag);
	if (!release) {
		const notesFile = path.join(stage, 'notes.md');
		fs.writeFileSync(notesFile, notes);
		const flags = prerelease ? ['--draft', '--prerelease', '--latest=false'] : [`--latest=${latest}`];
		gh(['release', 'create', tag, '--repo', repository, '--verify-tag', '--title', `Facade ${display} ${version}`,
			'--notes-file', notesFile, ...flags, ...files]);
		console.log(`${tag}: Release created with ${assets.length} files and ${SUMS}.`);
	} else {
		if (prerelease) requireReleaseAssets(release, names, { allowMissing: true });
		const existing = fs.mkdtempSync(path.join(work, `${version}-existing-`));
		const present = new Set(release.assets.map(a => a.name));
		if (present.size) gh(['release', 'download', tag, '--repo', repository, '--dir', existing]);
		const missing = files.filter(file => {
			const name = path.basename(file);
			if (!present.has(name)) return true;
			assert.equal(sha256(fs.readFileSync(path.join(existing, name))), sha256(fs.readFileSync(file)),
				`${name} is already on ${tag} with other bytes; the Release is left as it is`);
			return false;
		});
		if (missing.length) gh(['release', 'upload', tag, '--repo', repository, ...missing]);
		if (latest && JSON.parse(gh(['api', `repos/${repository}/releases/latest`])).tag_name !== tag) gh(['release', 'edit', tag, '--repo', repository, '--latest']);
		console.log(`${tag}: Release already there; ${missing.length} missing file(s) added, the rest match byte for byte.`);
	}
	const verify = fs.mkdtempSync(path.join(work, `${version}-check-`));
	const checked = stageRelease(releaseSpec, verify, assets);
	assert.deepEqual(checked.map(a => [a.file, a.sha256]), assets.map(a => [a.file, a.sha256]), `${tag} differs from the released files`);
	assert.equal(sha256(fs.readFileSync(path.join(verify, SUMS))), sha256(fs.readFileSync(path.join(stage, SUMS))),
		`${tag} serves a different ${SUMS}`);
	if (prerelease) {
		const uploaded = existingRelease(tag);
		assert.ok(uploaded, `${tag} disappeared during draft verification`);
		requireReleaseAssets(uploaded, names);
		if (!release || release.isDraft) publishCandidateDraft(tag);
	}
	console.log(`${tag}: downloaded again; all ${assets.length} files match.`);
	return checked;
}

function publishCandidateDraft(tag) {
	gh(['release', 'edit', tag, '--repo', repository, '--draft=false', '--prerelease', '--latest=false']);
}

function resolveCommit(ref) {
	return execFileSync('git', ['rev-parse', `${ref}^{commit}`], { cwd: root, encoding: 'utf8' }).trim();
}

function branchHead(branch) {
	const result = run('gh', ['api', `repos/${repository}/git/ref/heads/${branch}`]);
	assert.equal(result.status, 0, `Cannot read GitHub branch ${branch}. ${(result.stderr || '').trim()}`);
	const { ref, object } = JSON.parse(result.stdout);
	assert.ok(ref === `refs/heads/${branch}` && object?.type === 'commit' && /^[a-f0-9]{40}$/.test(object.sha),
		`GitHub did not return the commit for branch ${branch}`);
	return object.sha;
}

function requireReleaseRef({ product, tag, version, revision }, mode) {
	if (product !== 'framework') return;
	if (mode === 'prepare') {
		// REL-18. Read the current branch even if the tag's checkout is shallow.
		const branch = `release/framework-${version}`;
		assert.equal(revision, branchHead(branch), `${tag} must point to the head of ${branch} to prepare`);
	} else if (mode === 'publish') {
		// REL-23. Compare with the exact GitHub main commit in its complete history.
		const main = branchHead('main');
		const comparison = JSON.parse(gh(['api', `repos/${repository}/compare/${revision}...${main}?per_page=1`]));
		assert.equal(comparison.merge_base_commit?.sha, revision, `${tag} must be reachable from main to publish`);
	}
}

function taggedRelease(tag) {
	const version = versionOfTag(tag);
	const product = tag.split('/')[0];
	const revision = resolveCommit('refs/tags/' + tag);
	const tree = execFileSync('git', ['rev-parse', `${revision}^{tree}`], { cwd: root, encoding: 'utf8' }).trim();
	const release = { tag, product, version, revision, tree };
	if (product === 'framework') {
		const workspace = workspaceVersion(releaseSource(revision, 'framework/Cargo.toml').toString('utf8'));
		assert.equal(workspace, version, `${tag} is not the tagged Framework version ${workspace}`);
		return { ...release, standalone: true, frameworkVersion: version };
	}
	const folder = extensionFolder(revision);
	const manifest = JSON.parse(releaseSource(revision, `${folder}/package.json`));
	if (Object.hasOwn(manifest, 'facadeFrameworkVersion')) {
		assert.equal(manifest.version, version, `${tag} is not the tagged extension version ${manifest.version}`);
		const declaredFramework = declaredFrameworkVersion(manifest);
		const workspace = workspaceVersion(releaseSource(revision, 'framework/Cargo.toml').toString('utf8'));
		assert.equal(workspace, declaredFramework, `${tag} declares Framework ${declaredFramework}, its source contains ${workspace}`);
		return { ...release, folder, declaredFramework, frameworkVersion: declaredFramework };
	}
	// The pre-split 0.1.6 candidate included the standalone files in the Extension release.
	const standalone = version === '0.1.6';
	if (standalone) assert.equal(manifest.version, version, `${tag} is not the tagged extension version ${manifest.version}`);
	return { ...release, folder, standalone, frameworkVersion: standalone ? version : undefined };
}

function releaseSource(commit, file) {
	return execFileSync('git', ['show', `${commit}:${file}`], { cwd: root });
}

/** Where a commit has the extension (DEV-15): in extension/vscode/, or in extension/ itself from before it moved there. */
function extensionFolder(commit) {
	const folder = 'extension/vscode';
	const manifest = execFileSync('git', ['ls-tree', '--full-tree', '--name-only', commit, `${folder}/package.json`], { cwd: root, encoding: 'utf8' });
	return manifest ? folder : 'extension';
}

function ensureTag(tag, commit) {
	const remote = gh(['api', `repos/${repository}/git/matching-refs/tags/${tag}`]);
	if (JSON.parse(remote).some(ref => ref.ref === `refs/tags/${tag}`)) return;
	gh(['api', '-X', 'POST', `repos/${repository}/git/refs`, '-f', `ref=refs/tags/${tag}`, '-f', `sha=${commit}`]);
	console.log(`${tag}: tag created at the recorded source ${commit}.`);
}

async function backfill(work) {
	const catalog = validateCatalog(JSON.parse(fs.readFileSync(path.join(root, 'archive/catalog.json'), 'utf8')));
	const changelog = fs.readFileSync(path.join(root, 'CHANGELOG.md'), 'utf8');
	const releases = [...catalog.releases].sort((a, b) => compareVersions(a.version, b.version));
	const newest = [...releases.map(r => r.version), ...releaseVersions('extension')].sort(compareVersions).at(-1);
	const hasFramework = releaseVersions('framework', { stable: true }).length !== 0;
	for (const release of releases) {
		const tag = `extension/${release.version}`;
		const commit = resolveCommit(release.sourceRevision);
		if (release.tag) assert.equal(resolveCommit(release.tag), commit, `${release.tag} does not point to the recorded source`);
		ensureTag(tag, commit);
		const dir = fs.mkdtempSync(path.join(work, `${release.version}-catalog-`));
		const artifacts = [];
		for (const target of targetsFor(release.version)) {
			const recorded = release.artifacts.find(a => a.target === target);
			const bytes = await download(recorded.sourceUrl);
			assert.equal(sha256(bytes), recorded.sha256, `${recorded.file}: SHA-256 mismatch with the catalog`);
			const file = path.join(dir, recorded.file);
			fs.writeFileSync(file, bytes);
			verifyVsix(release.version, target, file);
			artifacts.push({ target, file: recorded.file, path: file, sha256: recorded.sha256 });
		}
		const notes = `${releaseNotes(changelog, release.version)}\n\n---\n\nThe original VSIX files as first published to VS Code ` +
			`Marketplace and Open VSX, byte for byte. Source: ${commit}. Their SHA-256 values are in ${SUMS} and ` +
			`[extension/vscode/archive/catalog.json](https://github.com/${repository}/blob/main/extension/vscode/archive/catalog.json).\n`;
		publishGithubRelease({ releaseSpec: { tag, product: 'extension', version: release.version },
			assets: artifacts, notes, latest: !hasFramework && release.version === newest, work });
	}
}

function nativeReleaseAssets(inputDir, { product, version }, build, packages) {
	for (const record of packages) {
		assert.equal(record.build, build, record.target + ' native package BUILD differs from the tagged source');
	}
	const packaged = (record, folder, file, target) => {
		const relative = folder + '/' + file;
		return { target, file, path: path.join(inputDir, product + '-' + record.target, relative), sha256: record.files[relative].sha256 };
	};
	const artifacts = [];
	if (product === 'extension') {
		artifacts.push(...packages.map(record => packaged(record, 'vsix', fileFor(version, record.target), record.target)));
		const linux = packages.find(record => record.target === 'linux-x64');
		artifacts.push(packaged(linux, 'vsix', fileFor(version, 'universal'), 'universal'));
	}
	const archives = packages.map(record => packaged(record, 'framework', frameworkArchive(record.target)));
	return { artifacts, archives };
}

/** The Framework build a tag's packages carry: an Extension's declared Framework release (DEV-14), else its tagged source's. */
async function taggedBuild({ product, frameworkVersion, declaredFramework, revision }) {
	if (product === 'extension' && declaredFramework) return releasedFrameworkBuild(declaredFramework);
	return sourceBuild(frameworkVersion, revision, { legacy: product === 'extension' && !declaredFramework });
}

async function releaseRun(tag, inputDir, work, packageAttempt = process.env.GITHUB_RUN_ATTEMPT) {
	const release = taggedRelease(tag);
	requireReleaseRef(release, 'prepare');
	const { product, version, standalone, revision, tree, folder, declaredFramework, frameworkVersion } = release;
	assert.ok(frameworkVersion, `${tag} uses the historical archive catalog`);
	// The VSIX carries the tagged changelog, so it needs this version's section.
	if (product === 'extension') releaseNotes(releaseSource(revision, `${folder}/CHANGELOG.md`).toString(), version);
	const source = { revision, tree, run: process.env.GITHUB_RUN_ID, attempt: packageAttempt };
	const build = await taggedBuild(release);
	const packages = verifyNativePackages(inputDir, version, source, { product, frameworkVersion: declaredFramework, requireSigning: true });
	const { artifacts, archives } = nativeReleaseAssets(inputDir, release, build, packages);
	const assets = standalone ? [...artifacts, ...archives, ...taggedInstallers(build, work, revision)] : artifacts;
	const candidate = {
		schemaVersion: 1,
		tag,
		source,
		assets: candidateAssets(assets),
		windowsSignatures: Object.fromEntries(packages.filter(record => record.signing).map(record => [record.target, record.signing])),
		macosSignatures: Object.fromEntries(packages.filter(record => record.macSigning).map(record => [record.target, record.macSigning])),
	};
	const record = path.join(work, candidateFile);
	const recordBytes = JSON.stringify(candidate, null, 2) + '\n';
	fs.writeFileSync(record, recordBytes);
	assets.push({ file: candidateFile, path: record, sha256: sha256(recordBytes) });
	publishGithubRelease({ releaseSpec: release, assets, latest: false, prerelease: true, work });
}

/** Publishing starts only once the owner has written the Release's notes on GitHub. */
export function requireReleaseNotes(tag, release) {
	assert.ok(release, `${tag} has no GitHub Release. Prepare a candidate first.`);
	assert.ok(release.body?.trim(), `${tag} has no release notes. Write them on the GitHub Release, then publish again.`);
	console.log(`${tag}: release notes are written.`);
}

async function verifyCandidate(release, build, assets, candidate, requireMacSigning) {
	const { tag, product, version, standalone, revision, tree } = release;
	assert.equal(candidate?.schemaVersion, 1, 'Unsupported release candidate record');
	assert.equal(candidate.tag, tag, 'Release candidate record names another version');
	validateSource(candidate.source ?? {});
	assert.ok(candidate.source.revision === revision && candidate.source.tree === tree, `${tag} has a stale candidate source`);
	assert.equal(build, await taggedBuild(release), `${tag} BUILD marker differs from ${release.declaredFramework ? 'its Framework release' : 'the tag commit'}`);
	const recorded = assets.filter(asset => asset.file !== candidateFile);
	assert.deepStrictEqual(candidate.assets, candidateAssets(recorded), `${tag} files differ from the accepted candidate record`);
	const byName = new Map(recorded.map(asset => [asset.file, asset]));
	if (standalone) {
		for (const file of frameworkInstallers) {
			assert.equal(byName.get(file).sha256, sha256(releaseSource(revision, 'framework/' + file)),
				`${file} differs from the tagged source`);
		}
	}
	const windowsSignatures = {};
	const macosSignatures = {};
	const checkMacSigning = requireMacSigning || candidate.macosSignatures !== undefined;
	for (const target of nativeTargets) {
		const vsix = product === 'extension' ? byName.get(fileFor(version, target)).path : undefined;
		const programs = standalone
			? verifyArchivePrograms(byName.get(frameworkArchive(target)).path, vsix, target, build).programs
			: verifyVsixPrograms(vsix, target, build);
		if (target.startsWith('win32-')) windowsSignatures[target] = signingRecord(programs);
		if (checkMacSigning && target.startsWith('darwin-')) {
			macosSignatures[target] = verifyMacSigningRecord(candidate.macosSignatures?.[target], programs);
		}
	}
	assert.deepStrictEqual(candidate.windowsSignatures, windowsSignatures, `${tag} signing evidence differs from the packaged programs`);
	if (checkMacSigning) {
		assert.deepStrictEqual(candidate.macosSignatures, macosSignatures, `${tag} macOS signing evidence differs from the packaged programs`);
	}
}

export function verifyReleaseBuild(tag, marker) {
	const version = versionOfTag(tag);
	const split = tag.startsWith('framework/');
	const build = marker.trimEnd();
	const parsed = parseFrameworkBuild(build);
	assert.ok(parsed?.version === version && marker === build + '\n' && parsed.framework === split && (!split || parsed.time),
		`${tag} has an invalid BUILD marker`);
	if (parsed.time) {
		assert.equal(build, sourceBuild(version, resolveCommit('refs/tags/' + tag), { legacy: !split }), `${tag} BUILD marker differs from the tag commit`);
	}
	return build;
}

async function verifyRelease(tag, work, {
	mode, requireCandidate = false, requireMacSigning = mode === 'prepare' || requireCandidate, archiveDir, manifestDigest,
} = {}) {
	const spec = taggedRelease(tag);
	requireReleaseRef(spec, mode);
	const prepare = mode === 'prepare';
	const { version, product, standalone, frameworkVersion, declaredFramework } = spec;
	const release = archiveDir
		? { tagName: tag, assets: fs.readdirSync(archiveDir).map(name => ({ name })) }
		: existingRelease(tag);
	assert.ok(release, `${tag} has no GitHub Release. Prepare a candidate first.`);
	assert.equal(release.tagName, tag, 'GitHub returned another Release');
	assert.ok(prepare || !release.isDraft, `${tag} is still a draft. Prepare a Pre-release first.`);
	const files = releaseFiles(spec);
	const hasCandidate = release.assets.some(asset => asset.name === candidateFile);
	if (requireCandidate || product === 'framework' || declaredFramework || (prepare && (release.isDraft || release.isPrerelease))) {
		assert.ok(hasCandidate, `${tag} is missing its accepted candidate record ${candidateFile}`);
	}
	if (hasCandidate) {
		assert.ok(frameworkVersion, `${tag} has an unexpected candidate record`);
		files.push({ file: candidateFile });
		requireReleaseAssets(release, [...requiredReleaseFiles(spec), candidateFile]);
	}
	const assets = stageRelease(spec, work, files, { archiveDir, manifestDigest });
	const build = standalone ? verifyReleaseBuild(tag, fs.readFileSync(path.join(work, frameworkVersionFile), 'utf8'))
		: frameworkVersion && await taggedBuild(spec);
	const sums = path.join(work, SUMS);
	let candidate;
	if (hasCandidate) {
		const digests = parseChecksums(fs.readFileSync(sums, 'utf8'));
		assert.deepStrictEqual([...digests.keys()].sort(), assets.map(asset => asset.file).sort(), `${tag} has an unexpected ${SUMS} file set`);
		candidate = JSON.parse(fs.readFileSync(path.join(work, candidateFile), 'utf8'));
		await verifyCandidate(spec, build, assets, candidate, requireMacSigning || product === 'framework' || declaredFramework !== undefined);
	} else if (build && build !== version) {
		for (const target of nativeTargets) {
			const vsix = assets.find(asset => asset.target === target);
			const archive = assets.find(asset => asset.file === frameworkArchive(target));
			verifyArchivePrograms(archive.path, vsix.path, target, build);
		}
	}
	assets.push({ file: SUMS, path: sums, sha256: sha256(fs.readFileSync(sums)) });
	if (prepare && release.isDraft) publishCandidateDraft(tag);
	if (!manifestDigest) console.log(`${tag}: verified ${assets.length} Release files.`);
	return { spec, build, assets, candidate };
}

async function verifyRun(args, work) {
	const { values } = parseArgs({ args, options: {
		tag: { type: 'string' }, prepare: { type: 'boolean' }, 'release-dir': { type: 'string' },
		'evidence-dir': { type: 'string' }, 'evidence-digest': { type: 'string' },
	} });
	const { tag, prepare, 'release-dir': archiveDir, 'evidence-dir': evidenceDir, 'evidence-digest': evidenceDigest } = values;
	assert.ok(archiveDir === undefined || archiveDir, 'Supply the archived release directory');
	if (evidenceDir === undefined && evidenceDigest === undefined) {
		assert.ok(!(archiveDir && prepare), 'An archived release is read-only');
		await verifyRelease(tag, work, { mode: prepare ? 'prepare' : undefined, archiveDir });
		return;
	}
	assert.ok(!prepare, 'Native evidence replay cannot prepare a draft');
	assert.ok(evidenceDir, 'Supply the native test evidence directory');
	const evidence = readNativeTestEvidence(evidenceDir, evidenceDigest);
	// Archived pre-split Extension candidates can carry Windows signing evidence alone.
	const { spec, build, assets, candidate } = await verifyRelease(tag, work, {
		archiveDir, manifestDigest: evidence.manifestSha256, requireCandidate: true, requireMacSigning: false,
	});
	assert.equal(spec.product, 'extension', 'Editor native evidence requires an Extension tag');
	assert.ok(Array.isArray(evidence.targets), 'Missing native test targets');
	// Combined historical releases already carry the installer inputs for the native replay.
	let targets = spec.standalone ? verifyNativeTestEvidence(evidenceDir, evidence, tag, spec.version, build, candidate.source, assets) : undefined;
	const inputDir = path.join(evidenceDir, 'packages');
	const evidenceDigests = new Map((targets ?? evidence.targets).map(({ target, packageEvidenceSha256 }) => [target, packageEvidenceSha256]));
	const packages = verifyNativePackages(inputDir, spec.version, candidate.source, {
		frameworkVersion: spec.declaredFramework, requireSigning: true,
		requireMacSigning: candidate.macosSignatures !== undefined, evidenceDigests,
	});
	const { artifacts, archives } = nativeReleaseAssets(inputDir, spec, build, packages);
	const releaseDigests = new Map(assets.map(asset => [asset.file, asset.sha256]));
	for (const { file, sha256 } of [...artifacts, ...(spec.standalone ? archives : [])]) {
		assert.equal(sha256, releaseDigests.get(file), `${file} differs from the retained native package`);
	}
	if (!targets) {
		const tested = [...assets, ...archives, ...taggedInstallers(build, work, spec.revision)];
		targets = verifyNativeTestEvidence(evidenceDir, evidence, tag, spec.version, build, candidate.source, tested);
	}
	console.log(JSON.stringify({
		schemaVersion: 1,
		kind: 'release-evidence-replay',
		tag,
		source: candidate.source,
		candidateSha256: releaseDigests.get(candidateFile),
		manifestSha256: evidence.manifestSha256,
		evidenceSha256: evidenceDigest,
		assets: candidate.assets,
		windowsSignatures: candidate.windowsSignatures,
		macosSignatures: candidate.macosSignatures,
		targets,
	}));
}

async function checkPromotion({ product, version, standalone }, build) {
	const newest = releaseVersions(product, { stable: true }).sort(compareVersions).at(-1);
	const productName = product === 'framework' ? 'Facade Framework' : 'Facade Extension';
	assert.ok(!newest || compareVersions(version, newest) >= 0, `Stable ${productName} is already at ${newest}`);
	if (!standalone) return;
	const response = await fetch(`https://facadecode.com/${frameworkVersionFile}`, {
		redirect: 'error', signal: AbortSignal.timeout(60_000),
	});
	if (response.status === 404) return;
	assert.ok(response.ok, `The website's stable marker returned HTTP ${response.status}`);
	const mirrored = (await response.text()).trim();
	assert.ok(parseFrameworkBuild(mirrored), 'The website has an invalid stable BUILD');
	assert.ok(compareFrameworkBuilds(build, mirrored) >= 0,
		`The website is already at Facade Framework ${mirrored}`);
	return mirrored;
}

async function mirrorRun(tag, work, publish) {
	const mode = publish ? 'publish' : undefined;
	const { spec, build, assets } = await verifyRelease(tag, work, { mode, requireCandidate: true });
	await checkPromotion(spec, build);
	await publishMirror(spec.version, assets, false, { product: spec.standalone ? 'framework' : 'extension' });
	const digest = assets.find(asset => asset.file === SUMS).sha256;
	if (process.env.GITHUB_OUTPUT) fs.appendFileSync(process.env.GITHUB_OUTPUT, `manifest=${digest}\n`);
}

function requireMirroredManifest(actual, expected) {
	assert.match(expected ?? '', /^[a-f0-9]{64}$/, 'Supply the verified mirror manifest digest');
	assert.equal(actual, expected, `The GitHub ${SUMS} changed after mirroring`);
}

async function promoteRun(tag, work, manifest, resume) {
	const { spec, build, assets } = await verifyRelease(tag, work, { mode: 'publish', requireCandidate: true });
	const { version, product, standalone } = spec;
	requireMirroredManifest(assets.find(asset => asset.file === SUMS).sha256, manifest);
	const stable = await checkPromotion(spec, build);
	if (!standalone) {
		await publishMirror(version, assets, true, { product: 'extension' });
		gh(['release', 'edit', tag, '--repo', repository, '--prerelease=false', '--latest=false']);
		return;
	}
	await publishMirror(version, assets, true, { resume: resume || stable === build });
	gh(['release', 'edit', tag, '--repo', repository, '--prerelease=false', '--latest']);
	assert.equal(JSON.parse(gh(['api', `repos/${repository}/releases/latest`])).tag_name, tag,
		`GitHub Latest did not switch to ${tag}`);
	const versions = releaseVersions(product, { stable: true })
		.filter(candidate => product === 'framework' || candidate === version).sort((left, right) => compareVersions(right, left));
	await pruneMirror(version, versions, { product: product === 'framework' ? 'framework' : undefined });
}

async function marketplaceVersions() {
	const response = await fetch(`https://marketplace.visualstudio.com/_apis/public/gallery/extensionquery?nonce=${Date.now()}`, {
		method: 'POST', signal: AbortSignal.timeout(60000),
		headers: { 'Content-Type': 'application/json', Accept: 'application/json;api-version=7.2-preview.1', 'Cache-Control': 'no-cache' },
		body: JSON.stringify({ filters: [{ criteria: [{ filterType: 7, value: 'facade.facadecode' }, { filterType: 7, value: 'facade.facadecode-window' }] }], flags: 1 | 2 | 16 | 128 })
	});
	assert.ok(response.ok, `Marketplace query: HTTP ${response.status}`);
	const extensions = (await response.json()).results.flatMap(r => r.extensions);
	return extensions.flatMap(e => e.versions.map(v => ({
		component: e.extensionName, version: v.version, target: v.targetPlatform || 'universal',
		url: v.files?.find(f => f.assetType === 'Microsoft.VisualStudio.Services.VSIXPackage')?.source
	})));
}

/** The Marketplace's download of this file, or undefined while it does not list it. */
export function marketplaceFile(listed, version, artifact) {
	const component = artifact.target === 'universal' ? 'facadecode-window' : 'facadecode';
	return listed.find(v => v.component === component && v.version === version && v.target === artifact.target)?.url;
}

async function openVsxFile(version, artifact) {
	const component = artifact.target === 'universal' ? 'facadecode-window' : `facadecode/${artifact.target}`;
	const response = await fetch(`https://open-vsx.org/api/facade/${component}/${version}?nonce=${Date.now()}`, { signal: AbortSignal.timeout(60000) });
	if (response.status === 404) return undefined;
	assert.ok(response.ok, `Open VSX ${component} ${version}: HTTP ${response.status}`);
	return (await response.json()).files?.download;
}

/** The Window Component first: the execution component's extension pack names it. */
export const storeOrder = artifacts => [...artifacts].sort((a, b) => (b.target === 'universal') - (a.target === 'universal'));

async function stores(tag, work, manifest) {
	assert.ok(tag?.startsWith('extension/'), 'Only an Extension release is published to the editor stores');
	const { spec: { version }, assets } = await verifyRelease(tag, work, { requireCandidate: true });
	const artifacts = storeOrder(assets.filter(asset => asset.target));
	requireMirroredManifest(assets.find(asset => asset.file === SUMS).sha256, manifest);
	console.log(`${tag}: ${artifacts.length} VSIX files downloaded from the Release and checked against ${SUMS}.`);
	const listed = await marketplaceVersions();
	const available = [];
	for (const artifact of artifacts) {
		const marketplace = marketplaceFile(listed, version, artifact);
		const open = await openVsxFile(version, artifact);
		if (marketplace) assert.equal(sha256(await download(marketplace)), artifact.sha256, `Marketplace serves another ${artifact.file}`);
		if (open) assert.equal(sha256(await download(open)), artifact.sha256, `Open VSX serves another ${artifact.file}`);
		available.push({ artifact, marketplace, open });
	}
	for (const { artifact, marketplace } of available) {
		if (marketplace) { console.log(`Marketplace already has ${artifact.file}.`); continue; }
		assert.ok(process.env.VSCE_PAT, 'VSCE_PAT is required to publish to VS Code Marketplace');
		const result = run('npx', ['--yes', vsce, 'publish', '--packagePath', artifact.path], { stdio: 'inherit', env: { ...process.env } });
		assert.equal(result.status, 0, `Marketplace refused ${artifact.file}`);
	}
	for (const { artifact, open } of available) {
		if (open) { console.log(`Open VSX already has ${artifact.file}.`); continue; }
		assert.ok(process.env.OVSX_PAT, 'OVSX_PAT is required to publish to Open VSX');
		const result = run('npx', ['--yes', ovsx, 'publish', artifact.path], { stdio: 'inherit', env: { ...process.env } });
		assert.equal(result.status, 0, `Open VSX refused ${artifact.file}`);
	}
	// Both stores serve exactly the Release's bytes; the Marketplace can take some minutes to list a new version.
	for (let attempt = 0, left = artifacts; left.length; attempt++) {
		const now = await marketplaceVersions();
		const pending = [];
		for (const artifact of left) {
			const marketplace = marketplaceFile(now, version, artifact), open = await openVsxFile(version, artifact);
			if (!marketplace || !open) { pending.push(artifact); continue; }
			assert.equal(sha256(await download(marketplace)), artifact.sha256, `Marketplace serves another ${artifact.file}`);
			assert.equal(sha256(await download(open)), artifact.sha256, `Open VSX serves another ${artifact.file}`);
		}
		left = pending;
		if (!left.length) break;
		assert.ok(attempt < 30, `Not yet listed after 15 minutes: ${left.map(a => a.file).join(', ')}`);
		await new Promise(resolve => setTimeout(resolve, 30000));
	}
	console.log(`${tag}: VS Code Marketplace and Open VSX both serve all ${artifacts.length} files byte for byte.`);
	if (process.env.GITHUB_STEP_SUMMARY) fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, `- ${tag}: Marketplace and Open VSX serve the Release's ${artifacts.length} VSIX files byte for byte.\n`);
}

/** Change only one product's version and lockfile. */
export function raiseVersion(tag) {
	const version = versionOfTag(tag);
	const rewrite = (file, change) => fs.writeFileSync(file, change(fs.readFileSync(file, 'utf8')));
	if (tag.startsWith('framework/')) {
		rewrite(path.join(FRAMEWORK, 'Cargo.toml'), text => withWorkspaceVersion(text, version));
		// The lock names the workspace crates by version.
		const result = run('cargo', ['update', '--workspace', '--offline'], { cwd: FRAMEWORK, stdio: 'inherit' });
		assert.equal(result.status, 0, 'cargo could not update framework\'s Cargo.lock');
		console.log(`Framework version ${version}: Cargo.toml and Cargo.lock.`);
		return;
	}
	const manifest = file => rewrite(file, text => text.replace(/^(\t"version": ")[^"]+/m, `$1${version}`));
	manifest(path.join(root, 'package.json'));
	manifest(path.join(root, 'window', 'package.json'));
	rewrite(path.join(root, 'package-lock.json'), text => {
		const lock = JSON.parse(text);
		lock.version = lock.packages[''].version = version;
		return `${JSON.stringify(lock, undefined, '\t')}\n`;
	});
	console.log(`Extension version ${version}: workspace and window manifests. CHANGELOG.md needs its ## ${version} section.`);
}

async function main() {
	const [command, ...args] = process.argv.slice(2);
	const option = name => { const at = args.indexOf(name); return at < 0 ? undefined : args[at + 1]; };
	const work = fs.mkdtempSync(path.join(os.tmpdir(), 'facade-release-'));
	try {
		if (command === 'github' && args.includes('--backfill')) await backfill(work);
		else if (command === 'github') {
			await releaseRun(option('--tag'), path.resolve(option('--input-dir') ?? 'missing --input-dir'), work, option('--package-attempt'));
		}
		else if (command === 'build-needed') {
			const tag = option('--tag');
			const spec = taggedRelease(tag);
			requireReleaseRef(spec, option('--mode'));
			console.log(candidateNeedsBuild(spec, existingRelease(tag)));
		}
		else if (command === 'verify') await verifyRun(args, work);
		else if (command === 'check-notes') requireReleaseNotes(option('--tag'), existingRelease(option('--tag')));
		else if (command === 'mirror') await mirrorRun(option('--tag'), work, option('--mode') === 'publish');
		else if (command === 'promote') await promoteRun(option('--tag'), work, option('--manifest-digest'), args.includes('--resume'));
		else if (command === 'stores') await stores(option('--tag'), work, option('--manifest-digest'));
		else if (command === 'version') raiseVersion(args[0]);
		else throw new Error('Usage: release.mjs <github|build-needed|verify|check-notes|mirror|stores|promote> --tag <product>/<v> | github --backfill | version <product>/<v>');
	} finally {
		fs.rmSync(work, { recursive: true, force: true });
	}
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
	main().catch(error => { console.error(error.message); process.exitCode = 1; });
}
