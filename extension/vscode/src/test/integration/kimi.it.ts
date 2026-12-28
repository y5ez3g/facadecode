/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// Kimi Code in New Agent and through a managed fake launch: the 13 built-in rows with Kimi last and its logo,
// the terminal tab's `facade-cli-kimi` glyph, and the run-private `kimi-home` overlay with its MCP server,
// SessionStart hook report and linked Kimi folders (PICK-18, TAB-13, START-67, SEC-18, SEC-48).

import * as assert from 'assert';
import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';
import { unspun } from '../../base/tabSpinner';
import type { PanelState } from '../../webview/protocol';
import { agentNumber } from './acceptanceImplementation';
import { until } from './editors';
import { RESUME_PICKER_STATE, type ResumePickerState } from './resumePickerFixture';

const ON = process.env.FACADE_IT_JOURNEY === 'kimi';
const RECORD = process.env.FACADE_IT_RECORD!;
const HOME = process.env.FACADE_HOME!;
const AGENTS_HOME = process.env.FACADE_IT_AGENTS_HOME!;

const BUILT_IN_NAMES = [
	'Claude Code', 'Codex', 'Antigravity', 'Muse Code', 'OpenCode', 'Pi',
	'Devin', 'Grok Build', 'Kiro', 'Qoder', 'Oh My Pi', 'GitHub Copilot CLI', 'Kimi Code'
];

async function state(): Promise<PanelState> {
	return vscode.commands.executeCommand<PanelState>('facade.state');
}

function pickerState(): Promise<ResumePickerState | undefined> {
	return Promise.resolve(vscode.commands.executeCommand<ResumePickerState>(RESUME_PICKER_STATE)).then(value => value, () => undefined);
}

function lower(file: string): string {
	return process.platform === 'win32' ? file.toLowerCase() : file;
}

function alive(pid: number): boolean {
	try {
		process.kill(pid, 0);
		return true;
	} catch {
		return false;
	}
}

let card: PanelState['cards'][number] | undefined;

(ON ? suite : suite.skip)('Journey: Kimi Code in New Agent and its fake launch chain (PICK-18, TAB-13, START-67, SEC-18, SEC-48)', () => {
	suiteSetup(async () => {
		await vscode.extensions.getExtension('facade.facadecode')!.activate();
		await until('the panel state', async () => (await state())?.loading === false ? true : undefined);
	});

	test('New Agent lists Kimi Code once, last among the 13 built-ins, with its logo, and starts it', async function () {
		this.timeout(90_000);
		const before = new Set((await state()).cards.map(each => each.runId));
		const command = vscode.commands.executeCommand('facade.newAgent');
		void command.then(undefined, () => undefined);
		const picker = await until('the loaded New Agent picker', async () => {
			const value = await pickerState();
			return value?.title === 'New Agent' && !value.busy && value.labels.includes('Options') && value.labels.includes('Kimi Code') ? value : undefined;
		});
		const optionsAt = picker.labels.indexOf('Options');
		const cliLabels = picker.labels.slice(0, optionsAt);
		assert.deepStrictEqual([...cliLabels].sort(), [...BUILT_IN_NAMES].sort(), `the 13 built-in CLIs in New Agent: ${JSON.stringify(picker.labels)}`);
		assert.strictEqual(cliLabels.filter(label => label === 'Kimi Code').length, 1, 'Kimi Code appears once');
		assert.strictEqual(optionsAt, 13, 'Kimi Code is the thirteenth, last built-in row');
		assert.strictEqual(picker.labels[12], 'Kimi Code');
		const logo = picker.iconFiles[12];
		assert.ok(logo && path.basename(logo) === 'kimi.png' && fs.existsSync(logo), `Kimi's logo row image: ${logo}`);
		const extension = vscode.extensions.getExtension('facade.facadecode')!;
		const icon = extension.packageJSON.contributes.icons['facade-cli-kimi']?.default;
		assert.ok(icon?.fontPath?.includes('agent-icons.woff'), JSON.stringify(icon));
		assert.strictEqual(icon.fontCharacter, '\\E00D');

		for (let step = 0; step < 30; step++) {
			const current = await pickerState();
			if (current?.active === 12) { break; }
			await vscode.commands.executeCommand('workbench.action.quickOpenSelectNext');
		}
		assert.strictEqual((await pickerState())?.active, 12, 'the Kimi Code row is selected');
		await vscode.commands.executeCommand('workbench.action.acceptSelectedQuickOpenItem');
		card = await until('the Kimi card', async () => (await state()).cards.find(each => !before.has(each.runId)), 60_000);
		await command;
	});

	test('fake Kimi starts on the overlay with Facade MCP tools, session hook and terminal glyph, leaving linked folders intact', async function () {
		this.timeout(120_000);
		assert.ok(card, 'the first test started the Kimi card');
		const runId = card.runId;
		const alias = `#${agentNumber(card)}`;
		try {
			const terminal = await until('the Kimi editor terminal', async () =>
				vscode.window.terminals.find(each => unspun(each.name) === card!.name), 30_000);
			const iconPath = (terminal.creationOptions as vscode.TerminalOptions).iconPath as vscode.ThemeIcon;
			assert.strictEqual(iconPath?.id, 'facade-cli-kimi', 'TAB-13 terminal icon');
			const shownCard = await until('the Kimi card with its glyph', async () =>
				(await state()).cards.find(each => each.runId === runId && each.tabIcon === String.fromCodePoint(0xe00d)));
			assert.strictEqual(shownCard.tabIcon, String.fromCodePoint(0xe00d));

			const launch = await until('fake Kimi launch record', async () =>
				fs.existsSync(`${RECORD}.args.${alias}`) ? JSON.parse(fs.readFileSync(`${RECORD}.args.${alias}`, 'utf8')) as { cwd: string; args: string[]; env: Record<string, string> } : undefined);
			assert.ok(launch.args.includes('--auto'), `YOLO work flag: ${launch.args.join(' ')}`);
			for (const forbidden of ['-p', '--prompt', '--yolo']) {
				assert.ok(!launch.args.includes(forbidden), `no ${forbidden} in ${launch.args.join(' ')}`);
			}
			assert.strictEqual(launch.env.KIMI_CODE_NO_AUTO_UPDATE, '1');
			assert.strictEqual(launch.env.KIMI_CODE_TRUST_WORKSPACE, '1');
			assert.strictEqual(launch.env.KIMI_CODE_EXPERIMENTAL_PROMPT_PREDICTION, '0');
			const kimiHome = launch.env.KIMI_CODE_HOME;
			assert.ok(kimiHome && path.basename(kimiHome) === 'kimi-home', `overlay home in launch env: ${kimiHome}`);
			assert.ok(lower(kimiHome).startsWith(lower(path.join(HOME, 'framework', 'runs')) + path.sep), `run-private overlay: ${kimiHome}`);

			const mcp = JSON.parse(fs.readFileSync(path.join(kimiHome, 'mcp.json'), 'utf8')).mcpServers.facade;
			assert.strictEqual(mcp.deferred, false);
			assert.ok(!('type' in mcp), 'no type field on Kimi MCP entry (SEC-18)');
			assert.ok(Array.isArray(mcp.args) && mcp.args.includes('--run-credential'), 'run credential in args');
			assert.deepStrictEqual(Object.keys(mcp.env), ['FACADE_HOME']);
			assert.strictEqual(mcp.env.FACADE_HOME, HOME);
			assert.ok(fs.existsSync(mcp.command), `MCP program exists: ${mcp.command}`);

			const config = fs.readFileSync(path.join(kimiHome, 'config.toml'), 'utf8');
			assert.ok(config.includes('mcp__facade__*') && config.includes('SessionStart') && config.includes('hook session-start'), 'overlay config.toml hooks and allow rule');
			const tui = fs.readFileSync(path.join(kimiHome, 'tui.toml'), 'utf8');
			assert.ok(tui.includes('auto_install = false'), `overlay tui.toml auto-update off: ${tui}`);

			const userKimi = path.join(AGENTS_HOME, '.kimi-code');
			for (const folder of ['sessions', 'credentials']) {
				const link = path.join(kimiHome, folder);
				const stat = fs.lstatSync(link);
				assert.ok(stat.isSymbolicLink() || stat.isDirectory(), `${folder} linked into overlay`);
				assert.ok(fs.existsSync(path.join(link, 'marker.txt')), `overlay link reaches ${folder} marker`);
			}

			// The fixture's fake Kimi connected to the MCP server in mcp.json and listed Facade's tools.
			await until('fake Kimi MCP tools/list', async () => {
				const file = `${RECORD}.mcp.${alias}`;
				if (!fs.existsSync(file)) { return undefined; }
				const lines = fs.readFileSync(file, 'utf8').split('\n').filter(Boolean).flatMap(line => { try { return [JSON.parse(line)]; } catch { return []; } });
				const listed = lines.find(line => line.step === 'tools/list')?.answer?.result?.tools as { name: string }[] | undefined;
				return listed?.some(tool => tool.name === 'list_agents') ? true : undefined;
			});

			// The SessionStart hook ran `facade hook session-start`, writing the Kimi session ID into the run's session file.
			const sessionFile = path.join(path.dirname(kimiHome), 'session');
			await until('the SessionStart hook session report', () => {
				if (!fs.existsSync(sessionFile)) { return undefined; }
				const id = fs.readFileSync(sessionFile, 'utf8').trim();
				return /^session_[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(id) ? id : undefined;
			});

			const pidFile = `${RECORD}.${alias}`;
			const pid = fs.existsSync(pidFile) ? Number(fs.readFileSync(pidFile, 'utf8').trim()) : 0;
			assert.ok(pid > 0 && alive(pid), 'fake Kimi is running');
			await vscode.commands.executeCommand('facade.stopAgent', { run_id: runId });
			await until('the Kimi card to leave after stop', async () =>
				(await state()).cards.every(each => each.runId !== runId) ? true : undefined);
			// SEC-48: stopping/retiring the run removes only the link objects, never the person's target files.
			for (const folder of ['sessions', 'credentials']) {
				assert.strictEqual(fs.readFileSync(path.join(userKimi, folder, 'marker.txt'), 'utf8'), 'keep');
			}
		} finally {
			if ((await state()).cards.some(each => each.runId === runId)) {
				await vscode.commands.executeCommand('facade.stopAgent', { run_id: runId }).then(undefined, () => undefined);
			}
		}
	});
});
