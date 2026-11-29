// Signs the Framework's release programs and obtains their Apple notarization (ARCHITECTURE-4.3).
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { pathToFileURL } from 'node:url';
import { isDeepStrictEqual, parseArgs } from 'node:util';
import { PROGRAMS } from './framework.mjs';

const team = 'ZTFPV7DVHN';
const method = 'macos-developer-id-notarization';
const programNames = Object.keys(PROGRAMS);
const uuid = /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/i;
const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');
const identityRequirement = '=anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists' +
	' and certificate leaf[field.1.2.840.113635.100.6.1.13] exists' +
	` and certificate leaf[subject.OU] = "${team}"`;
const secrets = {
	certificate: 'APPLE_SIGNING_CERTIFICATE_P12_BASE64',
	password: 'APPLE_SIGNING_CERTIFICATE_PASSWORD',
	key: 'APPLE_NOTARY_KEY_P8_BASE64',
	keyId: 'APPLE_NOTARY_KEY_ID',
	issuer: 'APPLE_NOTARY_ISSUER_ID',
};

function decode(value, secretName) {
	const encoded = value.replace(/\s+/g, '');
	const bytes = Buffer.from(encoded, 'base64');
	assert.ok(bytes.length && bytes.toString('base64').replace(/=+$/, '') === encoded.replace(/=+$/, ''),
		`${secretName} must contain a base64-encoded file.`);
	return bytes;
}

/** Early validation also removes secrets from the environment inherited by builds and packagers. */
export function takeMacSigningCredentials(env = process.env) {
	const values = Object.fromEntries(Object.entries(secrets).map(([name, key]) => [name, env[key]]));
	for (const key of Object.values(secrets)) delete env[key];
	const missing = Object.entries(secrets).filter(([name]) => !values[name]?.trim()).map(([, key]) => key);
	assert.ok(missing.length === 0, 'Mac release signing requires GitHub secrets ' + missing.join(', ') + '.');
	const certificate = decode(values.certificate, secrets.certificate);
	const key = decode(values.key, secrets.key);
	assert.ok(key.toString('utf8').startsWith('-----BEGIN PRIVATE KEY-----'),
		secrets.key + ' must contain the App Store Connect .p8 private key.');
	assert.ok(/^[A-Z0-9]{10,}$/.test(values.keyId), secrets.keyId + ' is invalid.');
	assert.ok(uuid.test(values.issuer), secrets.issuer + ' is invalid.');
	return { certificate, password: values.password, key, keyId: values.keyId, issuer: values.issuer };
}

function native(phase, command, args) {
	const result = spawnSync(command, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
	if (result.status !== 0) {
		// Security commands can carry private material in their arguments. Report the phase, never the command or its output.
		throw new Error(`Mac release signing failed at ${phase} (${result.status ?? result.signal ?? result.error?.code ?? 'no exit status'}).`);
	}
	return result.stdout;
}

function keychainSearchList() {
	return native('read the keychain search list', '/usr/bin/security', ['list-keychains', '-d', 'user'])
		.split('\n').map(line => line.trim()).filter(Boolean).map(line => {
			assert.match(line, /^"[^"]+"$/, 'Cannot read the macOS keychain search list.');
			return line.slice(1, -1);
		});
}

function signingIdentity(keychain) {
	const identities = native('select the Developer ID identity', '/usr/bin/security', ['find-identity', '-v', '-p', 'codesigning', keychain]);
	const lines = identities.split('\n').filter(line => line.trimEnd().endsWith(` (${team})"`));
	const hashes = lines.map(line => /^\s*\d+\)\s+([0-9a-f]{40})\s+"Developer ID Application: /i.exec(line)?.[1]).filter(Boolean);
	assert.equal(hashes.length, 1, `Supply one valid Developer ID Application identity for team ${team}.`);
	return hashes[0];
}

export function acceptedNotarization(json) {
	let result;
	try {
		result = JSON.parse(json);
	} catch {
		throw new Error('Apple notarytool did not return a valid JSON receipt.');
	}
	assert.ok(typeof result?.id === 'string' && uuid.test(result.id), 'Apple notarytool did not return a submission ID.');
	assert.ok(result.status === 'Accepted', `Apple did not accept notarization submission ${result.id}.`);
	return { id: result.id, status: result.status };
}

export function verifyMacBinaries(files, { notarized = true } = {}) {
	for (const file of files) {
		native(`verify ${path.basename(file)}`, '/usr/bin/codesign', [
			'--verify', '--deep', '--strict', '-R', identityRequirement,
			...(notarized ? ['--check-notarization'] : []), file,
		]);
	}
}

function programDigests(programs) {
	assert.deepStrictEqual(programs.map(([name]) => name).sort(), [...programNames].sort(), 'Mac signing requires the Framework program pair.');
	return Object.fromEntries(programs.map(([name, bytes]) => [name, sha256(bytes)]));
}

/** Checks the signed program bytes from the final package against the native runner's receipt. */
export function verifyMacSigningRecord(record, programs) {
	assert.ok(record?.method === method && record.team === team, `Missing Developer ID signing evidence for team ${team}.`);
	const { id, status, archiveSha256 } = record.notarization ?? {};
	assert.ok(typeof id === 'string' && uuid.test(id) && status === 'Accepted' &&
		typeof archiveSha256 === 'string' && /^[a-f0-9]{64}$/.test(archiveSha256), 'Missing accepted Apple notarization evidence.');
	const verified = { method, team, notarization: { id, status, archiveSha256 }, programs: programDigests(programs) };
	assert.ok(isDeepStrictEqual(record, verified), 'Mac signing evidence differs from the packaged programs.');
	return verified;
}

export function signMacFramework(directory, receipt, credentials) {
	assert.equal(process.platform, 'darwin', 'Mac release signing requires macOS.');
	assert.ok(receipt, 'Supply a path for the macOS signing receipt.');
	assert.ok(!fs.existsSync(receipt), 'The macOS signing receipt already exists.');
	const programs = programNames.map(name => path.resolve(directory, name));
	for (const file of programs) {
		assert.ok(fs.lstatSync(file).isFile(), `${path.basename(file)} is not a regular program file.`);
	}
	const originalKeychains = keychainSearchList();
	const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'facade-macos-signing-'));
	const keychain = path.join(scratch, 'signing.keychain-db');
	const keychainPassword = randomBytes(24).toString('hex');
	const security = (phase, args) => native(phase, '/usr/bin/security', args);
	let record;
	try {
		const certificate = path.join(scratch, 'certificate.p12');
		const key = path.join(scratch, 'notary.p8');
		fs.writeFileSync(certificate, credentials.certificate, { mode: 0o600, flag: 'wx' });
		fs.writeFileSync(key, credentials.key, { mode: 0o600, flag: 'wx' });
		security('create a private signing keychain', ['create-keychain', '-p', keychainPassword, keychain]);
		security('set the private keychain lifetime', ['set-keychain-settings', '-lut', '7200', keychain]);
		security('unlock the private keychain', ['unlock-keychain', '-p', keychainPassword, keychain]);
		security('import the Developer ID identity', ['import', certificate, '-f', 'pkcs12', '-P', credentials.password, '-T', '/usr/bin/codesign', '-k', keychain]);
		security('grant codesign access to the imported identity', ['set-key-partition-list', '-S', 'apple-tool:,apple:', '-s', '-k', keychainPassword, keychain]);
		security('include the private keychain for signing', ['list-keychains', '-d', 'user', '-s', keychain, ...originalKeychains]);
		const identity = signingIdentity(keychain);
		for (const file of programs) {
			const name = path.basename(file);
			native(`sign ${name}`, '/usr/bin/codesign', ['--force', '--sign', identity, '--keychain', keychain,
				'--timestamp', '--options', 'runtime', '--identifier', `com.facadecode.framework.${name}`, file]);
		}
		verifyMacBinaries(programs, { notarized: false });
		const payload = path.join(scratch, 'payload');
		fs.mkdirSync(payload);
		for (const file of programs) fs.copyFileSync(file, path.join(payload, path.basename(file)));
		const archive = path.join(scratch, 'Facade-Code-Framework.dmg');
		native('create the notarization disk image', '/usr/bin/hdiutil', ['create', '-srcfolder', payload,
			'-format', 'UDZO', '-volname', 'Facade Code Framework', archive]);
		native('sign the notarization disk image', '/usr/bin/codesign', ['--sign', identity, '--keychain', keychain,
			'--timestamp', '--identifier', 'com.facadecode.framework.distribution', archive]);
		const archiveSha256 = sha256(fs.readFileSync(archive));
		const result = native('submit the signed image to Apple', '/usr/bin/xcrun', ['notarytool', 'submit', archive,
			'--key', key, '--key-id', credentials.keyId, '--issuer', credentials.issuer,
			'--wait', '--timeout', '30m', '--output-format', 'json']);
		const notarization = { ...acceptedNotarization(result), archiveSha256 };
		native('staple the disk image ticket', '/usr/bin/xcrun', ['stapler', 'staple', archive]);
		native('validate the disk image ticket', '/usr/bin/xcrun', ['stapler', 'validate', archive]);
		native('assess the notarized disk image', '/usr/sbin/spctl', ['--assess', '--type', 'open',
			'--context', 'context:primary-signature', '-vv', archive]);
		const submitted = programNames.map(name => [name, fs.readFileSync(path.join(payload, name))]);
		record = { method, team, notarization, programs: programDigests(submitted) };
	} finally {
		try {
			if (fs.existsSync(keychain)) {
				try {
					security('restore the keychain search list', ['list-keychains', '-d', 'user', '-s', ...originalKeychains]);
				} finally {
					security('retire the temporary signing keychain', ['delete-keychain', keychain]);
				}
			}
		} finally {
			fs.rmSync(scratch, { recursive: true, force: true });
		}
	}
	fs.writeFileSync(receipt, JSON.stringify(record, null, 2) + '\n', { flag: 'wx' });
	console.log(`Developer ID team ${team} signed and notarized both Framework programs. Apple accepted ${record.notarization.id} and Gatekeeper accepted the stapled image.`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
	try {
		const { values } = parseArgs({ options: { 'bin-dir': { type: 'string' }, receipt: { type: 'string' } } });
		assert.ok(values['bin-dir'] && values.receipt, 'Supply --bin-dir and --receipt for Mac release signing.');
		signMacFramework(values['bin-dir'], values.receipt, takeMacSigningCredentials());
	} catch (error) {
		console.error(error.message);
		process.exitCode = 1;
	}
}
