/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// The Facade Framework's acceptance on the extension's side, in one window that runs on it: framework of this Facade Extension root runs the
// agents, the window's terminals get its home but no PATH, the person's Stop removes an agent's Pin while every other ending keeps it,
// and a program asking its terminal's colours is told the theme's. Fake CLIs only; the window runs
// `FACADE_IT_ONLY=framework` (or the whole suite with FACADE_IT_IMPLEMENTATION=framework) and no other part of the suite asks for these.

import * as assert from 'assert';
import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';
import type { PanelState } from '../../webview/protocol';
import { agentNumber } from './acceptanceImplementation';
import { frameworkProgram, normalizeDriveLetter, until } from './editors';
import { aliasOf, hasAgentTab, inspect, keepConversation, listed, newCard, pin, pins, recordOf, resumeCard, state, stop, stopFromShell } from './frameworkWindowDriver';

const RECORD = process.env.FACADE_IT_RECORD!;
/** The Facade Extension root of this run: framework's home, its settings file and its programs' state, as a terminal's `FACADE_HOME` names it. */
const HOME = process.env.FACADE_HOME!;
const ON = process.env.FACADE_IT_JOURNEY === 'framework';

type Card = PanelState['cards'][number];

/** The editor and Node can preserve different drive-letter casing for the same Windows folder. */
const resolvedFolder = (file: string) => normalizeDriveLetter(fs.realpathSync(file));

/** Two spellings of one folder as this system compares them: Windows ignores case and a trailing separator. */
const sameFolder = (a: string, b: string) => {
	const plain = (file: string) => normalizeDriveLetter(path.resolve(file)).replace(/[\\/]+$/u, '');
	return process.platform === 'win32' ? plain(a).toLowerCase() === plain(b).toLowerCase() : plain(a) === plain(b);
};

/** A launch's recorded arguments. */
async function launchOf(alias: string): Promise<{ cwd: string; args: string[] }> {
	const file = `${RECORD}.args.${alias}`;
	return until(`${alias}'s CLI to start`, () => fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, 'utf8')) as { cwd: string; args: string[] } : undefined);
}

/** What a program was given on its input so far: its terminal's answers among it. */
function stdinText(alias: string): string {
	const log = `${RECORD}.stdin.${alias}`;
	return (fs.existsSync(log) ? fs.readFileSync(log, 'utf8') : '').split('\n').filter(Boolean).map(line => (JSON.parse(line) as { data: string }).data).join('');
}

/** The colour of OSC 11 a program was answered with after the first `since` characters of its input, as a brightness from 0 to 1. */
async function backgroundOf(alias: string, since: number): Promise<number> {
	// eslint-disable-next-line no-control-regex
	const reply = await until('the answer to its colour question', () => /\x1b\]11;rgb:([0-9a-f]+)\/([0-9a-f]+)\/([0-9a-f]+)(?:\x07|\x1b\\)/i.exec(stdinText(alias).slice(since)) ?? undefined);
	const channel = (hex: string) => parseInt(hex, 16) / (16 ** hex.length - 1);
	return (channel(reply[1]) + channel(reply[2]) + channel(reply[3])) / 3;
}

/** Whether the workspace keeps a Pin of this agent's session. */
const pinnedSession = (session: string) => pins().some(each => each.conversation.sessionId === session);

(ON ? suite : suite.skip)('Journey: the Facade Framework in this window', () => {
	suiteSetup(async () => {
		await vscode.extensions.getExtension('facade.facadecode')!.activate();
		await until('the panel state', async () => (await state())?.loading === false ? true : undefined);
	});

	test('the window uses the Facade Framework for this Facade home', async () => {
		const log = path.join(HOME, 'framework', 'logs', 'daemon.log');
		await until('framework\'s daemon of this root to run', () => fs.existsSync(log) && /listening on/.test(fs.readFileSync(log, 'utf8')) ? true : undefined);
		assert.ok(fs.existsSync(path.join(HOME, 'framework', 'facade.db')), 'its store is in the root\'s framework folder');
		assert.deepStrictEqual(await listed(), [], 'no agent runs before this journey starts one');
	});

	test('TAB-41: the window\'s terminal gets FACADE_HOME and the auto-install switch but no PATH, and its `facade list` shows the agent the editor started', async function () {
		this.timeout(90_000);
		const card = await newCard();
		const out = path.join(path.dirname(RECORD), 'terminal-list');
		const windows = process.platform === 'win32';
		const programFolder = path.join(HOME, 'framework', 'bin');
		const program = frameworkProgram(programFolder);
		const shell = vscode.window.createTerminal({ name: 'implementation-journey shell', ...windows
			? { shellPath: 'powershell.exe', shellArgs: ['-NoProfile'] }
			: { shellPath: '/bin/bash', shellArgs: ['--noprofile', '--norc'] } });
		try {
			// The program by its full path: Facade Extension adds its folder to no PATH; Install 'facade' Command in PATH does that on request
			shell.sendText(windows
				? `$env:PATH | Out-File -Encoding utf8 '${out}.path'; $env:FACADE_HOME | Out-File -Encoding utf8 '${out}.home'; $env:CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL | Out-File -Encoding utf8 '${out}.skip'; & '${program}' list 2> '${out}.err' | Out-File -Encoding utf8 '${out}.txt'; $LASTEXITCODE | Out-File -Encoding utf8 '${out}.done'`
				: `printf '%s' "$PATH" > '${out}.path'; printf '%s' "$FACADE_HOME" > '${out}.home'; printf '%s' "$CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL" > '${out}.skip'; '${program}' list > '${out}.txt' 2> '${out}.err'; echo $? > '${out}.done'`);
			const read = (suffix: string) => fs.existsSync(`${out}.${suffix}`) ? fs.readFileSync(`${out}.${suffix}`, 'utf8').replace(/^﻿/u, '').trim() : '';
			const code = await until('the terminal\'s `facade list`', () => read('done') || undefined, 60_000);
			const stdout = read('txt');
			const stderr = read('err');
			assert.strictEqual(code, '0', `${stdout}\n${stderr}`);
			assert.strictEqual(stderr, '');
			const entries = read('path').split(path.delimiter).filter(Boolean);
			assert.ok(!entries.some(entry => sameFolder(entry, programFolder)), `no PATH entry names the program's folder: ${read('path')}`);
			assert.ok(sameFolder(read('home'), HOME), `the terminal's FACADE_HOME is the window's: ${read('home')}`);
			assert.strictEqual(read('skip'), '1', 'CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL=1');
			const created = await inspect(agentNumber(card));
			assert.deepStrictEqual(created.started_by, { kind: 'vs_code' });
			assert.strictEqual(resolvedFolder(created.agent.cwd), resolvedFolder(vscode.workspace.workspaceFolders![0].uri.fsPath));
			const [header, ...rows] = stdout.split(/\r?\n/u);
			assert.deepStrictEqual(header.trimEnd().split(/ {2,}/u), ['Name', 'Reference', 'State', 'CLI', 'Type', 'Working directory', 'Started', 'Session']);
			const row = rows.find(line => line.split(/ {2,}/u)[1] === created.agent.address);
			assert.ok(row, `the terminal lists ${created.agent.address}: ${stdout}`);
			const [name, , , cli, type] = row.split(/ {2,}/u);
			assert.deepStrictEqual([name, cli, type], [card.name, created.agent.cli, 'Managed']);
			assert.ok(row.split(/ {2,}Managed {2,}/u)[1]?.startsWith(`${created.agent.cwd}  `), row);
		} finally {
			shell.dispose();
			await stop(card);
		}
	});

	test('AGENT-13, AGENT-21: a stop from the command line and a crash keep the Pin, the card leaving each time; Resume Agent brings the agent back at its own number, pinned; the person\'s Stop removes the Pin', async function () {
		this.timeout(120_000);
		const first = await newCard();
		const alias = aliasOf(first);
		const id = agentNumber(first);
		let running: Card | undefined = first;
		try {
			const launch = await launchOf(alias);
			const session = await until('its session in framework', async () => (await recordOf(id)).session);
			keepConversation(launch.cwd, session, 'Implementation journey conversation');
			const screens = path.join(HOME, 'framework', 'screens');
			await until('its screen log in framework', () => fs.existsSync(path.join(screens, id)) || undefined);
			await until('its terminal tab to open', () => hasAgentTab(first) || undefined);
			await pin(first);
			// The session above is the daemon's: a Pin made before the window hears it takes it from the agents watch (AGENT-22)
			await until('its Pin to hold its session', () => pinnedSession(session) || undefined);

			await stopFromShell(first);
			running = undefined;
			const stopped = await recordOf(id);
			assert.deepStrictEqual([stopped.session, stopped.state_detail?.how], [session, 'stopped']);
			assert.ok(!(await listed()).some(each => each.address === stopped.address), 'the stopped agent leaves the active roster');
			assert.ok(fs.existsSync(path.join(screens, id)), 'its screen log stays');
			assert.ok(pinnedSession(session), 'a stop from the command line keeps the Pin');

			const second = await resumeCard(id);
			running = second;
			assert.strictEqual(agentNumber(second), id, 'Resume Agent brings the ended agent back at its own number');
			await until('the resumed card pinned', async () => (await state()).cards.find(each => each.runId === second.runId)?.pinned || undefined);
			const resumed = await until('the CLI to resume its original session', async () => {
				const now = await launchOf(alias);
				return now.args[now.args.indexOf('--resume') + 1] === session ? now : undefined;
			});
			assert.strictEqual(resolvedFolder(resumed.cwd), resolvedFolder(launch.cwd), 'in the same folder');
			const agent = await until('the resumed process', async () => { const now = await recordOf(id); return now.process === 'running' && now.pid ? now : undefined; });
			assert.strictEqual(agent.session, session);
			assert.deepStrictEqual((await listed()).map(each => each.address), [stopped.address], 'one running agent keeps the original address');
			await until('the resumed tab to open', () => hasAgentTab(second) || undefined);

			process.kill(agent.pid!, 'SIGKILL');
			await until('the crashed agent\'s card to leave', async () =>
				(await recordOf(id)).process === 'ended' && !(await state()).cards.some(each => each.runId === second.runId) || undefined);
			running = undefined;
			assert.strictEqual((await recordOf(id)).session, session);
			assert.ok(pinnedSession(session), 'a crash keeps the Pin');

			const third = await resumeCard(id);
			running = third;
			await until('the resumed card pinned again', async () => (await state()).cards.find(each => each.runId === third.runId)?.pinned || undefined);
			await stop(third);
			running = undefined;
			await until('the person\'s Stop to remove the Pin', () => !pinnedSession(session) || undefined);
			assert.strictEqual((await recordOf(id)).process, 'ended');
		} finally {
			if (running) { await stop(running).then(undefined, () => undefined); }
		}
	});

	test('a program that asks for its terminal\'s colours is told the dark theme\'s, then, in a light theme, the light one\'s', async function () {
		this.timeout(120_000);
		const theme = vscode.workspace.getConfiguration('workbench');
		const original = theme.inspect<string>('colorTheme')?.globalValue;
		const ask = (alias: string) => fs.writeFileSync(`${RECORD}.quirks.${alias}`, JSON.stringify({ ask: '\x1b]11;?\x1b\\', asked: Date.now() }));
		const cards: Card[] = [];
		try {
			await theme.update('colorTheme', 'Default Dark Modern', vscode.ConfigurationTarget.Global);
			await until('the dark theme', () => vscode.window.activeColorTheme.kind === vscode.ColorThemeKind.Dark ? true : undefined);
			const dark = await newCard();
			cards.push(dark);
			const darkAlias = aliasOf(dark);
			await launchOf(darkAlias);
			const darkSince = stdinText(darkAlias).length;
			ask(darkAlias);
			const darkBackground = await backgroundOf(darkAlias, darkSince);
			assert.ok(darkBackground < 0.3, `a dark background in a dark theme: ${darkBackground}`);

			await theme.update('colorTheme', 'Default Light Modern', vscode.ConfigurationTarget.Global);
			await until('the light theme', () => vscode.window.activeColorTheme.kind === vscode.ColorThemeKind.Light ? true : undefined);
			// The window tells framework about its colours when the theme changes; a program started after that is answered with them
			const light = await newCard();
			cards.push(light);
			const lightAlias = aliasOf(light);
			await launchOf(lightAlias);
			const lightSince = stdinText(lightAlias).length;
			ask(lightAlias);
			const lightBackground = await backgroundOf(lightAlias, lightSince);
			assert.ok(lightBackground > 0.7, `a light background in a light theme: ${lightBackground}`);
		} finally {
			await theme.update('colorTheme', original, vscode.ConfigurationTarget.Global);
			for (const card of cards) {
				await stop(card);
			}
		}
	});
});
