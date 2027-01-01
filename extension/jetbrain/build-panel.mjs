// JB-1, DEV-8. Package only the icons and catalogs used by the native tool window.
import { readFile, readdir, mkdir, writeFile, cp, rm } from 'node:fs/promises';
import assert from 'node:assert/strict';

const out = 'build/panelResources';
const extra = JSON.parse(await readFile('compact/strings.json', 'utf8'));
await rm(out, { recursive: true, force: true });
await mkdir(out + '/l10n', { recursive: true });
// CMD-1. Find Action uses a ResourceBundle. Keep command names in the shared catalogs.
const manifest = await readFile('src/main/resources/META-INF/plugin.xml', 'utf8');
const commands = [...manifest.matchAll(/<action id="Facade\.(\w+)"/g)].map(match => match[1]);
await mkdir(out + '/messages', { recursive: true });
const files = (await readdir('../l10n')).filter(name => /^(?:package\.nls|bundle\.l10n)\..*json$/.test(name));
assert.deepEqual(Object.keys(extra).sort(), files.sort(), 'JetBrains and shared locales differ');
const placeholders = text => text.match(/\{\d+\}/g)?.sort() ?? [];
for (const file of files) {
    const base = extra[file.startsWith('package.') ? 'package.nls.json' : 'bundle.l10n.json'];
    assert.deepEqual(Object.keys(extra[file]).sort(), Object.keys(base).sort(), file);
    for (const [key, value] of Object.entries(extra[file])) {
        assert.ok(value.trim(), file + ': ' + key);
        assert.deepEqual(placeholders(value), placeholders(base[key]), file + ': ' + key);
    }
    const catalog = { ...JSON.parse(await readFile('../l10n/' + file, 'utf8')), ...extra[file] };
    // JB-25. The running-agent picker belongs to VS Code alone.
    delete catalog['command.goToAgent'];
    delete catalog['Go to Agent'];
    delete catalog['Select a running agent to open its terminal'];
    await writeFile(out + '/l10n/' + file, JSON.stringify(catalog));
    const match = /^package\.nls(?:\.([a-z-]+))?\.json$/.exec(file);
    if (!match) continue;
    const [language, region] = (match[1] || '').split('-');
    const suffix = (language ? '_' + language : '') + (region ? '_' + region.toUpperCase() : '');
    const lines = commands.map(id => {
        const title = catalog['command.' + id];
        if (!title) throw Error('Missing command ' + id + ' in ' + file);
        return 'action.Facade.' + id + '.text=' + catalog['command.category'] + ': ' + title;
    });
    await writeFile(out + '/messages/FacadeBundle' + suffix + '.properties', lines.join('\n') + '\n');
}
await mkdir(out + "/icons", { recursive: true });
await mkdir(out + "/META-INF", { recursive: true });
for (const name of ["filter", "resume", "newAgent", "detail-folder", "detail-talk", "detail-tag",
    "detail-clock", "detail-repo", "detail-worktree"]) {
    const icon = await readFile("src/main/resources/icons/" + name + ".svg", "utf8");
    await writeFile(out + "/icons/" + name + "_dark.svg", icon.replace("#6C707E", name.startsWith("detail-") ? "#A8ADBD" : "#CED0D6"));
}
// JB-24. The IDE recolors the stripe icon of an active tool window and drops fill-opacity as it does.
// Plain opacity keeps the logo's layers there. The Marketplace icon stays as drawn.
const logo = await readFile('../media/facade.svg', 'utf8');
const stripe = logo.replaceAll('="24"', '="16"').replaceAll('fill-opacity=', 'opacity=');
await writeFile(out + '/icons/facade.svg', stripe.replaceAll('#000000', '#6C707E'));
await writeFile(out + '/icons/facade_dark.svg', stripe.replaceAll('#000000', '#CED0D6'));
await writeFile(out + '/META-INF/pluginIcon.svg', logo.replaceAll('="24"', '="40"'));
await writeFile(out + '/ThirdPartyNotices.txt', await readFile('../ThirdPartyNotices.txt'));
await cp('../media/agents', out + '/icons/agents', { recursive: true });
// JB-9. Index only tab artwork. Avatars and robot faces belong to the VS Code panel.
const artwork = (await readdir('../media/agents')).filter(name =>
    /\.(svg|png)$/.test(name) && !name.startsWith('avatar-') && !name.endsWith('-face.svg') && name !== 'robot-eyes.svg');
await writeFile(out + '/icons/agents.txt', artwork.sort().join('\n') + '\n');
// JB-34. The VS Code extension keeps the schema of facade.json.
await cp('../vscode/media/settings.schema.json', out + '/schemas/facade.json');
