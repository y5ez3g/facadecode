// JB-22. Inspect the installable archive, including the JAR the IDE loads.
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { filesOfZip, hostTarget, nativeProblems } from '../scripts/native.mjs';
import { programProblems, zipModes } from '../scripts/framework.mjs';

const [archive, folder, complete] = process.argv.slice(2);
const entries = filesOfZip(archive);
const modes = zipModes(archive);
const jars = entries.filter(entry => /^facade-code\/lib\/facade-code-[^/]+\.jar$/.test(entry.name));
assert.equal(jars.length, 1);
// JB-42. A complete ZIP carries one Framework build for all four targets. A local one carries this computer's programs.
const targets = complete ? ['darwin-arm64', 'darwin-x64', 'linux-arm64', 'linux-x64'] : [hostTarget()];
assert.deepEqual(entries.filter(entry => entry !== jars[0]).map(entry => entry.name).sort(),
    targets.flatMap(target => ['VERSION', 'facade', 'facade-mcp'].map(file => `facade-code/bin/${target}/${file}`)));
const builds = new Set();
for (const target of targets) {
    const root = `facade-code/bin/${target}/`;
    const programs = entries.filter(entry => entry.name.startsWith(root)).map(({ name, bytes }) => ({ name: name.slice(root.length), bytes }));
    for (const { name, bytes } of programs) assert.ok(bytes.equals(readFileSync(join(folder, target, name))), target + '/' + name);
    builds.add(programs.find(file => file.name === 'VERSION').bytes.toString());
    assert.deepEqual(nativeProblems(programs, target), []);
    // The shared program check expects paths relative to a VSIX.
    const shared = name => 'extension/bin/' + name;
    assert.deepEqual(programProblems(programs.map(({ name, bytes }) => ({ name: shared(name), bytes })), target,
        new Map(programs.map(({ name }) => [shared(name), modes.get(root + name)]))), []);
}
assert.equal(builds.size, 1, 'The programs come from different builds: ' + [...builds].join(', '));

const dir = mkdtempSync(join(tmpdir(), 'facade-package-'));
try {
    const path = join(dir, 'plugin.jar');
    writeFileSync(path, jars[0].bytes);
    const files = new Map(filesOfZip(path).map(entry => [entry.name, entry.bytes]));
    for (const name of ['META-INF/plugin.xml', 'META-INF/pluginIcon.svg', 'messages/FacadeBundle.properties',
        'icons/facade.svg', 'icons/facade_dark.svg', 'icons/agents.txt', 'icons/agents/robot-pearl.svg', 'icons/agents/kimi.png',
        'l10n/bundle.l10n.json', 'META-INF/facade-json.xml', 'schemas/facade.json']) {
        assert.ok(files.get(name)?.length, name);
    }
    // JB-9. Every listed glyph must still be present after packaging.
    for (const name of files.get('icons/agents.txt').toString().trim().split('\n')) {
        assert.ok(files.get('icons/agents/' + name)?.equals(readFileSync('../media/agents/' + name)), name);
    }
    for (const name of ['LICENSE.txt', 'ThirdPartyNotices.txt']) {
        assert.ok(files.get(name)?.equals(readFileSync('../' + name)), name);
    }
    // JB-24. The stripe icons keep every layer of the logo in the native color of their theme.
    const logo = readFileSync('../media/facade.svg', 'utf8');
    const values = (svg, name) => [...svg.matchAll(new RegExp(' ' + name + '="([^"]+)"', 'g'))].map(match => match[1]);
    const layers = values(logo, 'fill-opacity');
    assert.ok(new Set(layers).size > 1);
    for (const [name, color] of [['icons/facade.svg', '#6C707E'], ['icons/facade_dark.svg', '#CED0D6']]) {
        const icon = files.get(name).toString();
        assert.deepEqual(values(icon, 'opacity'), layers, name);
        assert.deepEqual(values(icon, 'fill').filter(fill => fill.startsWith('#')), layers.map(() => color), name);
    }
    assert.equal(files.get('META-INF/pluginIcon.svg').toString(), logo.replaceAll('="24"', '="40"'));
    const descriptor = files.get('META-INF/plugin.xml').toString() + files.get('META-INF/facade-json.xml');
    assert.match(descriptor, /<id>com\.facadecode\.jetbrains<\/id>/);
    // JB-44. The change notes are those of the version in the ZIP's name.
    const [, version] = /facade-code-(.+)\.zip$/.exec(archive);
    assert.ok(descriptor.includes(`<version>${version}</version>`), version);
    assert.match(descriptor, /<change-notes>.*&lt;li&gt;|<change-notes><!\[CDATA\[<ul><li>/s);
    for (const [, className] of descriptor.matchAll(/(?:factoryClass|class|implementation|instance)="(facade\.[^"]+)"/g)) {
        assert.ok(files.has(className.replaceAll('.', '/') + '.class'), className);
    }
    for (const name of files.keys()) {
        assert.doesNotMatch(name, /Test(?:\$.*)?\.class$|fakeCli|^org\/(?:junit|objectweb)\/|^test\//);
    }
    console.log('Verified ' + archive + ' for ' + targets.join(', ') + ' including ' + files.size + ' JAR entries.');
} finally {
    rmSync(dir, { recursive: true, force: true });
}
