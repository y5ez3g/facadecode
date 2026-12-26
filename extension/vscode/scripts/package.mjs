// Packages the extension as it ships (DEV-12): the production build, then a VSIX of the workspace extension in
// build/extension/, with its Facade Framework programs, into build/vsix/. The integration stage is a separate build.
//
// It is made for one target, `--target <target>` or this host's - only ever this host's, whose artifacts the build loads and
// starts a PTY with - and its VSIX names it. The VSIX is read back as it was written: one whose manifest names another target,
// or which carries a binary not of its target, is removed and refused.
//
// Facade Framework's programs go in every package, from where FACADE_FRAMEWORK_PROGRAMS says (../scripts/framework.mjs): by default
// the signed programs of the release the manifest's facadeFrameworkVersion names. Packaging checks the companion version
// declared by the extension and its copy of the Framework protocol. `--sign`, which the release run gives a Windows
// package, signs its programs (scripts/sign.mjs) and packages none that still has no trusted signature.
// `--sign-macos <receipt>` signs and notarizes the macOS release pair (scripts/sign-macos.mjs).
import { execFileSync } from 'node:child_process';
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { parseArgs } from 'node:util';
import { BIN, FRAMEWORK_BUILD_FILE, checkSources, frameworkTriple, executableBuild, parseFrameworkBuild, programProblems, stageFramework, zipModes } from '../../scripts/framework.mjs';
import { filesOfZip, nativeProblems, packageTarget } from '../../scripts/native.mjs';
import { createSigner, signFolder } from './sign.mjs';
import { signMacFramework, takeMacSigningCredentials } from './sign-macos.mjs';

const root = path.join(import.meta.dirname, '..');
const vsce = path.join(root, 'node_modules', '@vscode', 'vsce', 'vsce');
const out = path.join(root, 'build', 'vsix');
const { values } = parseArgs({ options: { target: { type: 'string' }, sign: { type: 'boolean' }, 'sign-macos': { type: 'string' } } });
// Before anything is built: another target than this host's cannot be verified here
const target = packageTarget(values.target);
checkSources();
if (values.sign && !target.startsWith('win32-')) {
	throw new Error('Use --sign on a Windows target.');
}
const signer = values.sign ? createSigner() : undefined;
const macSigningReceipt = values['sign-macos'];
let macCredentials;
if (macSigningReceipt !== undefined) {
	assert.ok(target.startsWith('darwin-') && macSigningReceipt, '--sign-macos needs a macOS package and a receipt path.');
	macCredentials = takeMacSigningCredentials();
}

execFileSync(process.execPath, [path.join(root, 'scripts', 'build.mjs'), '--production'], { stdio: 'inherit' });
let build;
if (frameworkTriple()) {
	build = await stageFramework();
	if (signer) {
		signFolder(signer, BIN);
	}
	if (macCredentials) {
		signMacFramework(BIN, macSigningReceipt, macCredentials);
	}
	const program = target.startsWith('win32-') ? 'facade.exe' : 'facade';
	assert.equal(executableBuild(path.join(BIN, program)), build, 'The packaged executable reports a different BUILD');
	fs.cpSync(BIN, path.join(root, 'build', 'extension', 'bin'), { recursive: true });
}
fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(out, { recursive: true });
for (const [stage, native] of [['window', false], ['extension', true]]) {
	const dir = path.join(root, 'build', stage);
	const { name, version } = JSON.parse(fs.readFileSync(path.join(dir, 'package.json'), 'utf8'));
	const file = path.join(out, native ? `${name}-${target}-${version}.vsix` : `${name}-${version}.vsix`);
	// The stage has bundled JavaScript and native Facade Framework programs. Preserve README links.
	execFileSync(process.execPath, [vsce, 'package', ...(native ? ['--target', target] : []), '--no-rewrite-relative-links', '--out', file], { cwd: dir, stdio: 'inherit' });
	const files = filesOfZip(file);
	const identity = files.find(each => each.name === 'extension.vsixmanifest')?.bytes.toString('utf8').match(/<Identity\b[^>]*>/)?.[0] ?? '';
	const named = identity.match(/\bTargetPlatform="([^"]*)"/)?.[1];
	const buildMarker = files.find(each => each.name === `extension/bin/${FRAMEWORK_BUILD_FILE}`)?.bytes.toString('utf8');
	const manifest = JSON.parse(files.find(each => each.name === 'extension/package.json')?.bytes.toString('utf8') ?? '{}');
	const problems = [
		...(named === (native ? target : undefined) ? [] : [`its manifest names ${named === undefined ? 'no target' : `the target ${named}`}, not ${native ? target : 'none'}`]),
		...nativeProblems(files, target, { none: !native }),
		...(native ? programProblems(files, target, zipModes(file)) : []),
		...(native && buildMarker !== `${build}\n` ? ['its BUILD marker differs from the compiled build'] : []),
		...(native && manifest.facadeFrameworkVersion !== parseFrameworkBuild(build)?.version
			? ['its manifest declares a different Framework version from the compiled build'] : []),
	];
	if (problems.length) {
		fs.rmSync(file, { force: true });
		throw new Error(`${path.basename(file)} is refused and removed: ${problems.join('; ')}.`);
	}
	console.info(`${path.basename(file)}: ${native ? `for ${target} alone, its native binaries all ${target}'s, framework's programs with them` : 'for every target, no native binary'}.`);
}
