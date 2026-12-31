// What the panel costs as the agents grow (performance P1 and P2): the extension host's work for one agent's report, and
// the page's for one state, at each card count. Run after `npm run compile`; the page part needs Chrome or Chromium.
//   node scripts/panel-scale.mjs [--tree <extension folder>] [--cards 50,100,200,300] [--settings <facade.json>]
// `--tree` measures another checkout's extension folder, compiled, as this one is measured: its `build/out`, its page's
// source and its style sheet. The cards' icons come from `--settings`, else from a facade.json of 60 CLI entries, read as
// the tree's panel reads it. Only a temporary folder and a headless browser with a throwaway profile are used.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { setTimeout as wait } from 'node:timers/promises';

const require = createRequire(import.meta.url);
const { build } = require('esbuild');
const option = name => { const at = process.argv.indexOf(name); return at < 0 ? undefined : process.argv[at + 1]; };
const tree = path.resolve(option('--tree') ?? path.join(import.meta.dirname, '..'));
const counts = (option('--cards') ?? '50,100,200,300').split(',').map(Number);
const settings = option('--settings');
const MACHINE = '00000000-0000-4000-8000-000000000001';
const tick = () => new Promise(resolve => setImmediate(resolve));

/**
 * P1: one agent's `updated` report among `n`, through Workspace agents - its roster a real file in a temporary folder -
 * and the panel model, the state made into the page's message as the view posts it. `visible` flips the agent between
 * Working and Idle, as a turn starts or ends; `title` moves its terminal title alone, which no card shows.
 */
async function host(n, reports, kind) {
	const out = path.join(tree, 'build', 'out');
	const { withModules, TestEmitter } = require(path.join(out, 'test', 'withModules.js'));
	const { PanelPrefs } = require(path.join(out, 'ui', 'order.js'));
	const vscode = {
		env: {}, EventEmitter: TestEmitter, l10n: { t: (text, ...args) => text.replace(/\{(\d+)\}/g, (_, at) => String(args[Number(at)])) },
		workspace: { getConfiguration: () => ({ get: (_key, fallback) => fallback }) }, window: { showErrorMessage: async () => undefined }
	};
	const load = withModules({ vscode });
	const { FrameworkAgents } = load(path.join(out, 'host', 'framework', 'agents.js'));
	const { FrameworkWorkspace } = load(path.join(out, 'host', 'framework', 'workspace.js'));
	const { PanelModel } = load(path.join(out, 'ui', 'model.js'));
	// The model of a tree before 0.1.8 takes a card's words, and asks whether the window has the focus
	const words = load(path.join(out, 'ui', 'cardView.js')).cardWords?.();
	const { entryIcon, entryIcons } = load(path.join(out, 'host', 'framework', 'settings.js'));
	const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'fd-panel-scale-'));
	const file = path.join(folder, 'facade.json');
	if (settings) {
		fs.copyFileSync(settings, file);
	} else {
		const clis = Object.fromEntries(Array.from({ length: 60 }, (_, at) => [`CLI ${at}`, { type: ['codex', 'opencode', 'muse'][at % 3], icon: 'facade-sky', args: ['--model', 'model-name', '--effort', 'medium'] }]));
		fs.writeFileSync(file, JSON.stringify({ clis }, undefined, '\t'));
	}
	// The icons as the tree's panel takes them: from one reading for every card where it has `entryIcons`, else read for each card
	const icons = entryIcons ? () => entryIcons(file) : () => cli => entryIcon(file, cli);
	const disposal = () => ({ dispose: () => undefined });
	const workspace = new FrameworkWorkspace(folder, {}, { event: () => undefined });
	let watch;
	const agents = new FrameworkAgents({
		link: { machineId: MACHINE, onDidConnect: disposal, watch: (_topic, _args, listener) => { watch = listener; return disposal(); }, call: async () => ({}) },
		workspace,
		terminals: {
			onDidPinTab: disposal, onDidCloseMarkedTab: disposal, setLabels: () => undefined, setReachable: () => undefined, rename: () => undefined,
			bind: () => undefined, openPair: () => undefined, reveal: async () => true, attached: async () => undefined, pin: () => undefined, spin: () => undefined
		},
		locations: { onDidChange: disposal, snapshot: () => ({ locations: [] }) },
		onDidChangeMachineNames: disposal, machineName: () => 'here', environment: () => ({}),
		notifyError: error => { throw error; }, notifyWarning: () => undefined, log: { event: () => undefined }
	});
	const languages = ['zh', 'ja', 'ko', 'es', 'pt', 'fr', 'de', 'it', 'ar', 'ru'];
	const records = Array.from({ length: n }, (_, at) => {
		const reference = { machine_id: MACHINE, agent_id: `a${at + 1}` };
		const created = new Date((at + 1) * 1000).toISOString();
		return {
			reference, address: `a${at + 1}@here`, type: 'managed', name: `Agent ${at + 1}`, cli: ['codex', 'opencode', 'muse'][at % 3], args: [],
			cwd: `/work/drill/${languages[at % 10]}`, process: 'running', state: 'working', created_at: created, started_at: created, root: reference,
			yolo: true, tools_state: 'available', session: `session-${at + 1}`, title: `task ${at + 1}`
		};
	});
	watch.snapshot({ agents: records, machines: [] });
	await agents.loadWorkspace();
	const storage = new Map();
	const model = new PanelModel({
		agents, hostMachineId: () => MACHINE, words, icons, ready: Promise.resolve(), place: () => undefined, details: async () => undefined, focused: () => true,
		locations: {
			workspaceLocations: () => [{ machine: MACHINE, path: '/work', kind: 'main', label: 'work' }],
			placeOf: (machine, cwd) => ({ machine, path: cwd, kind: 'folder', label: path.basename(cwd) }),
			resolve: () => undefined, snapshot: () => ({ locations: [], folders: [], pending: false }), onDidChange: disposal
		},
		prefs: new PanelPrefs({ get: key => storage.get(key), update: (key, value) => { storage.set(key, value); return Promise.resolve(); } })
	});
	model.setFilter({ kind: 'all' });
	let posts = 0;
	model.onDidChange(state => { posts++; JSON.stringify({ type: 'state', state }); });
	await tick();
	posts = 0;
	const working = records.map(() => true);
	const before = process.cpuUsage();
	for (let at = 0; at < reports; at++) {
		const k = (at * 7919) % n;
		if (kind === 'visible') { working[k] = !working[k]; }
		watch.change({ kind: 'updated', agent: { ...records[k], state: working[k] ? 'working' : 'idle', title: `task ${k + 1} · ${at}` } });
		await tick();
	}
	const used = process.cpuUsage(before);
	model.dispose();
	agents.dispose();
	workspace.dispose();
	fs.rmSync(folder, { recursive: true, force: true });
	return { cpuMs: (used.user + used.system) / 1000 / reports, states: posts / reports };
}

/**
 * P2: `n` cards in a headless Chrome 400 by 900 px, one card flipping between Working and Idle each state, a frame apart; the
 * main thread's task time per state, less what the same frames cost with no state, and that cost per frame.
 */
async function page(browser, n, states) {
	const { call, evaluate } = browser;
	const source = fs.readFileSync(path.join(tree, 'src', 'webview', 'panel.ts'), 'utf8');
	const hooks = `\n(window as any).panel = { render: (next: PanelState) => { state = next; render(); } };`;
	const bundle = (await build({ stdin: { contents: source + hooks, loader: 'ts', resolveDir: path.join(tree, 'src', 'webview') }, bundle: true, write: false, format: 'iife', minifySyntax: true, define: { FACADE_TEST_MODE: 'false' } })).outputFiles[0].text;
	const css = fs.readFileSync(path.join(tree, 'media', 'panel.css'), 'utf8');
	await call('Page.navigate', { url: 'about:blank' });
	await wait(100);
	await evaluate(`document.open(); document.write('<!DOCTYPE html><html lang="en"><head></head><body></body></html>'); document.close()`);
	await evaluate(`document.body.innerHTML = '<style>' + ${JSON.stringify(css)} + '</style><div id="list"></div><div id="empty"></div>'; window.acquireVsCodeApi = () => ({ postMessage() {}, getState: () => undefined, setState() {} }); window.FACADE_STRINGS = new Proxy({}, { get: (_, key) => String(key) }); window.FACADE_LOGOS = '';`);
	await evaluate(bundle);
	await evaluate(`
		window.cardOf = (i, working) => ({ runId: 'run-' + i, selected: i === 1, name: 'Agent ' + i, reference: 'a' + i + '@here', avatar: { file: 'avatar-codex.png' },
			dot: working ? 'working' : 'none', stateText: working ? 'Working' : 'Idle', line: working ? 'Working…' : 'Step ' + i, path: '/work/' + (i % 10),
			label: 'Agent ' + i + ', a' + i + '@here, Codex, ' + (working ? 'Working' : 'Idle'), startedAt: 1700000000000 + i, menu: { moveUp: i > 1, moveDown: i < ${n} } });
		window.working = Array.from({ length: ${n} }, () => true);
		window.revision = 1;
		window.stateNow = () => ({ revision: revision++, loading: false, cards: working.map((w, i) => cardOf(i + 1, w)), cardCount: ${n}, filter: 'all', hidden: 0 });
		panel.render(stateNow());`);
	await wait(500);
	const metrics = async () => Object.fromEntries((await call('Performance.getMetrics')).result.metrics.map(each => [each.name, each.value]));
	const frames = drawing => evaluate(`(async () => {
		for (let s = 0; s < ${states}; s++) {
			// A card turns Idle, and back at the next state: all but at most one stay Working, in these frames and the still ones after
			if (${drawing}) { const k = (Math.floor(s / 2) * 7919) % ${n}; working[k] = !working[k]; panel.render(structuredClone(stateNow())); }
			await new Promise(resolve => requestAnimationFrame(() => setTimeout(resolve, 0)));
		}
	})()`);
	const start = await metrics();
	await frames(true);
	const drawn = await metrics();
	await frames(false);
	const still = await metrics();
	// A frame with a state and a still one, each whole: a state's style work and the breathing dots' share a frame, so the two do not add
	return { stateMs: (drawn.TaskDuration - start.TaskDuration) * 1000 / states, frameMs: (still.TaskDuration - drawn.TaskDuration) * 1000 / states };
}

async function chrome() {
	const executable = [process.env.CHROMIUM_EXECUTABLE, '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', '/usr/bin/google-chrome', '/usr/bin/chromium', '/usr/bin/chromium-browser'].find(file => file && fs.existsSync(file));
	if (!executable) { return undefined; }
	const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'fd-panel-scale-chrome-'));
	const child = spawn(executable, ['--headless=new', '--remote-debugging-port=0', `--user-data-dir=${profile}`, '--disable-background-networking', '--disable-extensions', '--no-first-run', '--no-default-browser-check', 'about:blank'], { stdio: 'ignore' });
	let port;
	for (let at = 0; at < 300 && !port; at++) {
		try { port = fs.readFileSync(path.join(profile, 'DevToolsActivePort'), 'utf8').split('\n')[0]; } catch { await wait(50); }
	}
	const pages = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
	const socket = new WebSocket(pages.find(each => each.type === 'page').webSocketDebuggerUrl);
	await new Promise(resolve => socket.addEventListener('open', resolve, { once: true }));
	let id = 0;
	const pending = new Map();
	socket.addEventListener('message', event => { const reply = JSON.parse(String(event.data)); pending.get(reply.id)?.(reply); pending.delete(reply.id); });
	const call = (method, params = {}) => new Promise(resolve => { const request = ++id; pending.set(request, resolve); socket.send(JSON.stringify({ id: request, method, params })); });
	const evaluate = async expression => {
		const reply = await call('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
		if (reply.error || reply.result?.exceptionDetails) { throw new Error(JSON.stringify(reply).slice(0, 2_000)); }
		return reply.result.result.value;
	};
	await call('Performance.enable', { timeDomain: 'threadTicks' });
	await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 900, deviceScaleFactor: 2, mobile: false });
	const close = async () => {
		socket.close();
		child.kill();
		await wait(300);
		fs.rmSync(profile, { recursive: true, force: true, maxRetries: 3 });
	};
	return { call, evaluate, close };
}

const browser = await chrome();
try {
	for (const n of counts) {
		// A first pass warms each path; the second is measured
		await host(n, 200, 'visible');
		const visible = await host(n, 1_000, 'visible');
		await host(n, 200, 'title');
		const title = await host(n, 1_000, 'title');
		let drawn;
		if (browser) {
			await page(browser, n, 50);
			drawn = await page(browser, n, 200);
		}
		const ms = value => value === undefined ? 'no browser' : `${value.toFixed(2)} ms`;
		console.log(`${n} cards: host ${ms(visible.cpuMs)} a visible report, ${ms(title.cpuMs)} a title alone; page ${ms(drawn?.stateMs)} a frame with a state, ${ms(drawn?.frameMs)} a still frame`);
	}
} finally {
	await browser?.close();
}
