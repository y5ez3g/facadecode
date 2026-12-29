// Facade Framework's two programs for the extension (DEV-10): `facade` and `facade-mcp` for this host's target, put in
// bin/, from where packaging and the integration build take them. A Windows package carries facade.exe and facade-mcp.exe, with
// ConPTY in bin/conpty/. `stageFramework()` takes them from where FACADE_FRAMEWORK_PROGRAMS says:
//   unset or `release`   the signed programs of the GitHub release framework/<facadeFrameworkVersion>, downloaded over HTTPS
//                        and checked against its SHA256SUMS and, on Windows and macOS, their signatures
//   source    built from framework/ in release mode - on Linux for musl, so one file runs on every Linux
//   <folder>  that folder's programs as they are, such as an installed Framework's build folder, which is only read
//
//   node scripts/framework.mjs [--target <rust target triple>]   builds framework/ into bin/
//
// This file also holds what packaging checks about framework: that its version is the one the extension declares, that its copy of the
// protocol is framework's, and that a package carries the programs as it should.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { pathToFileURL } from 'node:url';
import { binaryTarget, filesOfZip } from './native.mjs';

const extension = path.join(import.meta.dirname, '..');
const vscode = path.join(extension, 'vscode');
export const FRAMEWORK = path.join(extension, '..', 'framework');
export const BIN = path.join(extension, 'bin');
/** Where the Framework release's files are downloaded to; git ignores it. */
export const FRAMEWORK_CACHE = path.join(extension, '.framework-release');
const RELEASES = 'https://github.com/y5ez3g/facadecode/releases/download/';
const VERSION_FILE = 'facade-framework-version.txt';
export const FRAMEWORK_BUILD_FILE = 'VERSION';
/** The programs, by the name each is run by; the Cargo package that builds each is named beside it. */
export const PROGRAMS = { facade: 'facade', 'facade-mcp': 'facade-relay' };

export function parseFrameworkBuild(build) {
	const match = /^(\d+\.\d+\.\d+)(?:\+(?:(framework)\.(?:dev|(\d+)\.([0-9a-f]{40}))|(?:(\d+)\.)?([0-9A-Za-z]+)))?$/.exec(build);
	if (match && match[0] === build) {
		return { version: match[1], framework: !!match[2], time: match[3] ?? match[5], revision: match[4] ?? match[6] };
	}
}

/** The companion Framework version recorded in a workspace Extension manifest. */
export function declaredFrameworkVersion(manifest) {
	const version = manifest?.facadeFrameworkVersion;
	assert.ok(typeof version === 'string' && /^\d+\.\d+\.\d+$/.test(version), 'Extension manifest must declare facadeFrameworkVersion as major.minor.patch');
	return version;
}

function compareFrameworkVersions(left, right) {
	const a = left.split('.').map(BigInt), b = right.split('.').map(BigInt);
	for (let i = 0; i < 3; i++) {
		if (a[i] !== b[i]) return a[i] > b[i] ? 1 : -1;
	}
	return 0;
}

export function compareFrameworkBuilds(left, right) {
	const a = parseFrameworkBuild(left), b = parseFrameworkBuild(right);
	assert.ok(a && b, 'Cannot compare invalid Framework builds');
	if (a.framework !== b.framework) return a.framework ? 1 : -1;
	const order = compareFrameworkVersions(a.version, b.version);
	if (order !== 0) return order;
	const aTime = BigInt(a.time ?? -1), bTime = BigInt(b.time ?? -1);
	return aTime === bTime ? 0 : aTime > bTime ? 1 : -1;
}

export function sourceBuild(version, revision = 'HEAD', { legacy = false } = {}) {
	const stamp = execFileSync('git', ['log', '--no-walk', '--format=%ct.%H', revision + '^{commit}', '--'], {
		cwd: FRAMEWORK, encoding: 'utf8',
	}).trim();
	const build = `${version}+${legacy ? '' : 'framework.'}${stamp}`;
	assert.ok(parseFrameworkBuild(build)?.revision, 'Invalid source build ' + build);
	return build;
}

export function executableBuild(program) {
	const output = execFileSync(program, ['--version'], { encoding: 'utf8' });
	const build = /^facade (.+)\r?\n$/.exec(output)?.[1];
	assert.ok(parseFrameworkBuild(build), `${program} did not report a valid Facade Framework build`);
	return build;
}

/** The Rust target framework is built for on this host, or none for an unsupported host. */
export function frameworkTriple(platform = process.platform, arch = process.arch) {
	const cpu = { x64: 'x86_64', arm64: 'aarch64' }[arch];
	if (!cpu) {
		return undefined;
	}
	return { darwin: `${cpu}-apple-darwin`, linux: `${cpu}-unknown-linux-musl`, win32: `${cpu}-pc-windows-msvc` }[platform];
}

/** Builds framework's release for `triple` and puts its programs and, on Windows, ConPTY in bin/. */
export function buildFramework(triple = frameworkTriple()) {
	if (!triple) {
		throw new Error(`Facade Framework is built for macOS, Windows and Linux on x64 and arm64, not for ${process.platform}-${process.arch}.`);
	}
	const version = workspaceVersion(fs.readFileSync(path.join(FRAMEWORK, 'Cargo.toml'), 'utf8'));
	const build = sourceBuild(version);
	const { time, revision } = parseFrameworkBuild(build);
	execFileSync('cargo', ['build', '--release', '--locked', '--target', triple, ...Object.values(PROGRAMS).flatMap(name => ['-p', name])], {
		cwd: FRAMEWORK, stdio: 'inherit', env: { ...process.env, FACADE_BUILD: `${time}.${revision}` },
	});
	const built = path.join(path.resolve(FRAMEWORK, process.env.CARGO_TARGET_DIR ?? 'target'), triple, 'release');
	fs.rmSync(BIN, { recursive: true, force: true });
	fs.mkdirSync(BIN, { recursive: true });
	const windows = triple.endsWith('-windows-msvc');
	for (const program of Object.keys(PROGRAMS)) {
		const file = windows ? `${program}.exe` : program;
		fs.copyFileSync(path.join(built, file), path.join(BIN, file));
		if (!windows) {
			fs.chmodSync(path.join(BIN, file), 0o755);
		}
	}
	if (windows) {
		fs.mkdirSync(path.join(BIN, 'conpty'));
		for (const file of ['conpty.dll', 'OpenConsole.exe']) {
			fs.copyFileSync(path.join(built, 'conpty', file), path.join(BIN, 'conpty', file));
		}
	}
	fs.writeFileSync(path.join(BIN, FRAMEWORK_BUILD_FILE), build + '\n');
	console.info(`Facade Framework ${build}: ${Object.keys(PROGRAMS).join(', ')} for ${triple} in bin/.`);
	return build;
}

/** The files of a Framework package for `target` under bin/, as the release archive holds them. */
function targetPrograms(target) {
	return target.startsWith('win32-') ? ['facade.exe', 'facade-mcp.exe', 'conpty/conpty.dll', 'conpty/OpenConsole.exe'] : Object.keys(PROGRAMS);
}

/**
 * Puts Facade Framework's programs for this host in bin/, from where FACADE_FRAMEWORK_PROGRAMS says, and gives their build.
 * Throws, saying why, when the programs differ from their release or report another build or version.
 */
export async function stageFramework() {
	const from = process.env.FACADE_FRAMEWORK_PROGRAMS || 'release';
	if (from === 'source') {
		return buildFramework();
	}
	const version = declaredFrameworkVersion(JSON.parse(fs.readFileSync(path.join(vscode, 'package.json'), 'utf8')));
	const target = `${process.platform}-${process.arch}`;
	const programs = targetPrograms(target);
	fs.rmSync(BIN, { recursive: true, force: true });
	fs.mkdirSync(path.join(BIN, 'conpty'), { recursive: true });
	let build;
	if (from === 'release') {
		build = await downloadRelease(version, target, programs);
	} else {
		for (const program of programs) {
			fs.copyFileSync(path.resolve(from, program), path.join(BIN, program));
		}
	}
	if (!target.startsWith('win32-')) {
		fs.rmSync(path.join(BIN, 'conpty'), { recursive: true });
		for (const program of programs) {
			fs.chmodSync(path.join(BIN, program), 0o755);
		}
	}
	const reported = executableBuild(path.join(BIN, programs[0]));
	if (build !== undefined && reported !== build) {
		throw new Error(`Facade Framework ${version}'s ${programs[0]} reports ${reported}, its release names ${build}.`);
	}
	if (parseFrameworkBuild(reported).version !== version) {
		throw new Error(`The Facade Framework programs are ${reported}, the extension declares ${version}.`);
	}
	fs.writeFileSync(path.join(BIN, FRAMEWORK_BUILD_FILE), reported + '\n');
	console.info(`Facade Framework ${reported}: ${programs.join(', ')} for ${target} in bin/, from ${from === 'release' ? `the release framework/${version}` : from}.`);
	return reported;
}

/** The bytes of `name` in the public GitHub release framework/<version>. */
async function releaseFile(version, name) {
	const url = `${RELEASES}framework/${version}/${name}`;
	let response;
	try {
		response = await fetch(url, { signal: AbortSignal.timeout(300000) });
	} catch (error) {
		throw new Error(`Could not download ${url}: ${error.cause?.message ?? error.message}.`);
	}
	if (!response.ok) {
		throw new Error(`Could not download ${url}: HTTP ${response.status}.`);
	}
	return Buffer.from(await response.arrayBuffer());
}

/** The build the GitHub release framework/<version> names in its facade-framework-version.txt. */
export async function releasedFrameworkBuild(version) {
	const build = (await releaseFile(version, VERSION_FILE)).toString('utf8').trim();
	const parsed = parseFrameworkBuild(build);
	if (!(parsed?.framework && parsed.time && parsed.version === version)) {
		throw new Error(`The release framework/${version} names no dated Framework ${version} build: ${build}.`);
	}
	return build;
}

/** Downloads the release framework/<version>'s archive for `target`, checks it and its programs, extracts them into bin/ and gives its build. */
async function downloadRelease(version, target, programs) {
	const archive = `facade-framework-${target}${target.startsWith('win32-') ? '.zip' : '.tar.gz'}`;
	const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');
	// The two text files every time - a release can be replaced at the same version - and the archive when the cached one differs
	const build = await releasedFrameworkBuild(version);
	const expected = (await releaseFile(version, 'SHA256SUMS')).toString('utf8').split(/\r?\n/)
		.map(line => /^([0-9a-f]{64}) [ *](.+)$/.exec(line)).find(match => match?.[2] === archive)?.[1];
	if (!expected) {
		throw new Error(`Facade Framework ${version}'s SHA256SUMS names no ${archive}.`);
	}
	const cache = path.join(FRAMEWORK_CACHE, version);
	const file = path.join(cache, archive);
	if (!fs.existsSync(file) || sha256(fs.readFileSync(file)) !== expected) {
		const bytes = await releaseFile(version, archive);
		if (sha256(bytes) !== expected) {
			throw new Error(`${archive} of Facade Framework ${version} differs from its SHA256SUMS.`);
		}
		fs.mkdirSync(cache, { recursive: true });
		fs.writeFileSync(file, bytes);
	}
	if (target.startsWith('win32-')) {
		const files = new Map(filesOfZip(file).map(each => [each.name, each.bytes]));
		for (const program of programs) {
			if (!files.has(program)) {
				throw new Error(`${archive} of Facade Framework ${version} has no ${program}.`);
			}
			fs.writeFileSync(path.join(BIN, program), files.get(program));
		}
	} else {
		execFileSync('tar', ['-xzf', file, '-C', BIN, ...programs], { stdio: 'inherit' });
	}
	checkSignatures(programs.map(program => path.join(BIN, program)));
	return build;
}

/** Fails unless each program carries a valid signature, where this host checks them: Windows and macOS. */
function checkSignatures(files) {
	if (process.platform === 'win32') {
		const command = '$args | ForEach-Object { (Get-AuthenticodeSignature -LiteralPath $_).Status.ToString() }';
		const statuses = execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', `& { ${command} }`, ...files], { encoding: 'utf8' })
			.trim().split(/\r?\n/);
		const invalid = files.filter((file, index) => statuses[index] !== 'Valid');
		if (invalid.length) {
			throw new Error(`No valid signature on ${invalid.map(file => path.relative(BIN, file)).join(', ')}: ${statuses.join(', ')}.`);
		}
	} else if (process.platform === 'darwin') {
		for (const file of files) {
			execFileSync('/usr/bin/codesign', ['--verify', '--strict', file], { stdio: 'inherit' });
		}
	}
}

/** A Cargo.toml's `[workspace.package]` table up to its version's digits, with LF or CRLF line ends (Windows checkouts). */
const WORKSPACE_VERSION = /^(\[workspace\.package\]\r?\n(?:(?!\[).*\r?\n)*?version = ")([^"]+)/m;

/** The version of framework's workspace: the `version` of the `[workspace.package]` table of a Cargo.toml. */
export function workspaceVersion(cargoToml) {
	const version = cargoToml.match(WORKSPACE_VERSION)?.[2];
	if (!version) {
		throw new Error('framework/Cargo.toml has no workspace version.');
	}
	return version;
}

/** `cargoToml` with its workspace version `version`. */
export function withWorkspaceVersion(cargoToml, version) {
	workspaceVersion(cargoToml);
	return cargoToml.replace(WORKSPACE_VERSION, `$1${version}`);
}

/** Why the components and companion build do not match the workspace manifest. */
export function versionProblems({ extension, window, framework, declaredFramework }) {
	const problems = [];
	if (window !== extension) problems.push(`window is ${window}, the extension is ${extension}`);
	if (framework !== declaredFramework) problems.push(`Framework is ${framework}, the extension declares ${declaredFramework}`);
	return problems;
}

/** Why the extension's copy of the protocol is not framework's. */
export function protocolProblems(copy, source) {
	return copy.equals(source) ? [] : ['src/base/frameworkProtocol.ts is not a copy of framework/protocol/protocol.ts: copy framework\'s file over it'];
}

/** Check the companion build, window component version and the protocol copy before packaging. */
export function checkSources() {
	const read = (...parts) => fs.readFileSync(path.join(vscode, ...parts));
	const manifest = JSON.parse(read('package.json').toString());
	const problems = [
		...versionProblems({
			extension: manifest.version,
			window: JSON.parse(read('window', 'package.json').toString()).version,
			framework: workspaceVersion(fs.readFileSync(path.join(FRAMEWORK, 'Cargo.toml')).toString()),
			declaredFramework: declaredFrameworkVersion(manifest)
		}),
		...protocolProblems(read('src', 'base', 'frameworkProtocol.ts'), fs.readFileSync(path.join(FRAMEWORK, 'protocol', 'protocol.ts')))
	];
	if (problems.length) {
		throw new Error(`Nothing is packaged: ${problems.join('; ')}.`);
	}
}

/** Whether an ELF64 little-endian file names a dynamic linker - a glibc one - where a musl build is a static one and names none. */
export function namesDynamicLinker(bytes) {
	if (bytes.length < 64 || bytes.readUInt32BE(0) !== 0x7f454c46) {
		return false;
	}
	const headers = Number(bytes.readBigUInt64LE(32)), size = bytes.readUInt16LE(54), count = bytes.readUInt16LE(56);
	for (let each = 0; each < count; each++) {
		if (bytes.readUInt32LE(headers + each * size) === 3) {
			return true;
		}
	}
	return false;
}

/** The mode of each file of the ZIP archive at `file`, by name: what its central directory says. */
export function zipModes(file) {
	const zip = fs.readFileSync(file);
	let end = zip.length - 22;
	while (end >= 0 && zip.readUInt32LE(end) !== 0x06054b50) {
		end--;
	}
	const modes = new Map();
	let at = zip.readUInt32LE(end + 16);
	for (let left = zip.readUInt16LE(end + 10); left > 0; left--) {
		const nameLength = zip.readUInt16LE(at + 28);
		modes.set(zip.toString('utf8', at + 46, at + 46 + nameLength), zip.readUInt32LE(at + 38) >>> 16);
		at += 46 + nameLength + zip.readUInt16LE(at + 30) + zip.readUInt16LE(at + 32);
	}
	return modes;
}

/**
 * Why `files` - a package's `{ name, bytes }` each, in `modes` by name - carry framework's programs wrongly for `target`: a
 * program or ConPTY file missing, no binary, on Unix not executable, or on Linux not a static one. No problems, none returned.
 * Whose OS and architecture a binary is of is `nativeProblems`'.
 */
export function programProblems(files, target, modes) {
	const inBin = files.filter(file => file.name.startsWith('extension/bin/'));
	const windows = target.startsWith('win32-');
	const required = windows ? ['facade.exe', 'facade-mcp.exe', 'conpty/conpty.dll', 'conpty/OpenConsole.exe'] : Object.keys(PROGRAMS);
	const problems = [];
	for (const program of required) {
		const file = inBin.find(each => each.name === `extension/bin/${program}`);
		if (!file) {
			problems.push(`bin/${program} is not in the package`);
		} else if (!binaryTarget(file.bytes)) {
			problems.push(`bin/${program} is no program`);
		} else if (!windows && !((modes.get(file.name) ?? 0) & 0o100)) {
			problems.push(`bin/${program} is not executable`);
		} else if (target.startsWith('linux-') && namesDynamicLinker(file.bytes)) {
			problems.push(`bin/${program} is not a static musl build: it names a dynamic linker`);
		}
	}
	return problems;
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
	const at = process.argv.indexOf('--target');
	buildFramework(at < 0 ? undefined : process.argv[at + 1]);
}
