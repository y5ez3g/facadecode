/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import { spawn, ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { setTimeout as wait } from 'timers/promises';
import * as zlib from 'zlib';
import { build } from 'esbuild';
import type { Card } from '../webview/protocol';

/** Real Chromium input and layout, in a throwaway headless profile. No installed browser profile or editor is attached. */
suite('The agent panel in Chromium', function () {
	this.timeout(15_000);
	// Chrome or Chromium where each platform installs it; CHROMIUM_EXECUTABLE names another
	const windowsChrome = [process.env.PROGRAMFILES, process.env['PROGRAMFILES(X86)'], process.env.LOCALAPPDATA].filter((dir): dir is string => !!dir).map(dir => path.join(dir, 'Google', 'Chrome', 'Application', 'chrome.exe'));
	const executable = [process.env.CHROMIUM_EXECUTABLE, '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', '/usr/bin/google-chrome', '/usr/bin/chromium', '/usr/bin/chromium-browser', ...windowsChrome].find(file => file && fs.existsSync(file));
	let child: ChildProcess;
	let profile: string;
	let socket: WebSocket;
	let call: (method: string, params?: object) => Promise<any>;
	let evaluate: (expression: string) => Promise<any>;
	const until = async (check: () => boolean | Promise<boolean>, ms = 8_000, what = 'Chromium did not become ready') => {
		const deadline = Date.now() + ms;
		while (!await check()) {
			if (Date.now() > deadline) { throw new Error(what); }
			await wait(30);
		}
	};
	/** Whether a page condition comes true within a deadline: a busy CI runner can fire a page's timer late, so tests wait for
	 * what the page does instead of sleeping for exactly as long as its timer. */
	const becomes = (expression: string, ms = 5_000) => until(() => evaluate(expression), ms).then(() => true, () => false);
	/** Read the rendered pixel: validates the actual visible color/opacity rather than only its CSS declaration. */
	const pixelAt = async (x: number, y: number): Promise<number[]> => {
		const offset = await evaluate('({ x: scrollX, y: scrollY })');
		const png = Buffer.from((await call('Page.captureScreenshot', { format: 'png', clip: { x: x + offset.x, y: y + offset.y, width: 1, height: 1, scale: 1 } })).result.data, 'base64');
		const chunks: Buffer[] = [];
		for (let at = 8; at < png.length; at += 12 + png.readUInt32BE(at)) {
			if (png.toString('ascii', at + 4, at + 8) === 'IDAT') { chunks.push(png.subarray(at + 8, at + 8 + png.readUInt32BE(at))); }
		}
		return [...zlib.inflateSync(Buffer.concat(chunks)).subarray(1, 4)];
	};
	const snapshot = async (name: string) => {
		const folder = process.env.FACADE_UI_EVIDENCE_DIR;
		if (folder) {
			fs.mkdirSync(folder, { recursive: true });
			const shot = await call('Page.captureScreenshot', { format: 'png' });
			fs.writeFileSync(path.join(folder, `${name}.png`), Buffer.from(shot.result.data, 'base64'));
		}
	};
	/** The shipped page, and the integration build's: the same source, its test mode defined either way (DEV-8). */
	let shipped: string;
	let tested: string;
	let css: string;
	/** The page's words: each its own key, the templates as the extension gives them. */
	const words = { noRunningAgents: 'No agents are running. Start a new agent or resume a previous session.', otherAgents: 'The current filter hides all {0} running agents.', otherAgent: 'The current filter hides the only running agent.', started: 'Started {0}',
		session: 'Session: {0}', reference: 'Agent reference: {0}', startTime: 'Start time: {0}', location: 'Location: {0}', path: 'Path: {0}',
		ago: { now: 'just now', secs: '{0} seconds ago', min: '{0} minute ago', mins: '{0} minutes ago', hr: '{0} hour ago', hrs: '{0} hours ago', day: '{0} day ago', days: '{0} days ago', wk: '{0} week ago', wks: '{0} weeks ago', mo: '{0} month ago', mos: '{0} months ago', yr: '{0} year ago', yrs: '{0} years ago' } };
	/** Loads a new page of the panel, as the view does each time it shows. */
	const load = async (bundle = shipped, saved?: unknown) => {
		await call('Page.navigate', { url: 'about:blank' });
		await wait(50);
		// The shipped webview declares HTML5. about:blank otherwise leaves this fixture in quirks mode, where the body owns scrolling.
		await evaluate(`document.open(); document.write('<!DOCTYPE html><html lang="en"><head></head><body></body></html>'); document.close()`);
		await evaluate(`document.body.innerHTML = '<style>' + ${JSON.stringify(css)} + '</style><div id="list"></div><div id="empty"></div>'; window.errors = []; window.posted = []; window.saved = ${JSON.stringify(saved ?? null)}; window.acquireVsCodeApi = () => ({postMessage(message) { window.posted.push(message); if (message.type === 'error') window.errors.push(message.message); }, getState: () => window.saved ?? undefined, setState: state => { window.saved = state; }}); window.FACADE_STRINGS = new Proxy(${JSON.stringify(words)}, {get: (words, key) => words[key] ?? String(key)}); window.FACADE_LOGOS = '';`);
		await evaluate(bundle);
		await evaluate(CARDS);
	};
	/** What the extension says to this page: a message as it posts one, for this page's generation. */
	const deliver = (message: object) => evaluate(`window.dispatchEvent(new MessageEvent('message', {data: {page: panel.page, ...${JSON.stringify(message)}}}))`);
	/** Thirty working cards, `window.agents`, drawn by `redraw()`; `newCard(i, more)` and `stateOf(cards, more)` make others as the host does. */
	const CARDS = `
		window.newCard = (i, more = {}) => ({ runId: 'run-' + i, selected: false, name: 'Agent ' + i, reference: 'a' + i + '@devbox', avatar: { file: 'avatar-claude.png' },
			dot: 'working', stateText: 'Working', line: 'Step one', path: '/project', place: { icon: 'repo', name: 'main', context: 'shop' },
			label: 'Agent ' + i + ', a' + i + '@devbox, Claude Code, Working, Step one', startedAt: Date.now(), menu: { moveUp: false, moveDown: false }, ...more });
		window.stateOf = (cards, more = {}) => ({ revision: 1, loading: false, cards, cardCount: cards.length, filter: 'workspace', hidden: 0, ...more });
		// The host's answer to a card's details as they open (VIEW-33)
		window.inspected = (i, more = {}) => panel.deliver({ type: 'inspected', details: { runId: 'run-' + i, place: { icon: 'repo', name: 'main', context: 'shop' }, ...more } });
		window.agents = Array.from({ length: 30 }, (_, i) => newCard(i + 1));
		window.redraw = (more = {}) => panel.render(stateOf(agents, more));
		// A row of the details as the person reads it: its words after its icon, what only a screen reader hears left out, a no-break
		// space read as a space
		window.wordsOf = row => [...row.children].filter(child => !(child instanceof SVGElement) && !child.classList.contains('visually-hidden')).map(child => child.textContent).join('').replace(/\u00a0/g, ' ');
		// A card's details as lines, its ⓘ opening and closing them: each shown row's words
		window.detailsOf = card => {
			card.querySelector('.details-button').click();
			const lines = [...document.querySelectorAll('.details .details-fact')].filter(row => !row.hidden).map(wordsOf);
			card.querySelector('.details-button').click();
			return lines;
		};
		redraw();`;
	suiteSetup(async function () {
		if (!executable) { this.skip(); return; }
		// A browser's cold start on a busy computer can take longer than the page's own checks wait: on a CI Windows runner more than
		// eight seconds, in one run of many
		this.timeout(75_000);
		const root = path.resolve(__dirname, '../../..');
		const source = fs.readFileSync(path.join(root, 'src/webview/panel.ts'), 'utf8');
		const hooks = `\n(window as any).panel = { page, revision: () => state.revision, render: (next: PanelState) => { state = next; render(); }, deliver: (message: object) => window.dispatchEvent(new MessageEvent('message', { data: { page, ...message } })) };`;
		const bundle = async (testMode: boolean) => (await build({ stdin: { contents: source + hooks, loader: 'ts', resolveDir: path.join(root, 'src/webview') }, bundle: true, write: false, format: 'iife', minifySyntax: true, define: { FACADE_TEST_MODE: String(testMode) } })).outputFiles[0].text;
		[shipped, tested] = await Promise.all([bundle(false), bundle(true)]);
		css = fs.readFileSync(path.join(root, 'media/panel.css'), 'utf8');
		profile = fs.mkdtempSync(path.join(os.tmpdir(), 'fd-panel-'));
		child = spawn(executable, ['--headless=new', '--remote-debugging-port=0', `--user-data-dir=${profile}`, '--disable-background-networking', '--disable-extensions', '--no-first-run', '--no-default-browser-check', 'about:blank'], { stdio: ['ignore', 'ignore', 'pipe'] });
		// What it said last, for a start that fails
		let said = '';
		child.stderr?.on('data', chunk => { said = `${said}${chunk}`.slice(-2_000); });

		// Keep the successful read. Another read could hit a file lock on Windows.
		const port = await waitForChromiumPort(
			path.join(profile, 'DevToolsActivePort'),
			child,
			() => said
		);

		const pages = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json() as { type: string; webSocketDebuggerUrl: string }[];
		socket = new WebSocket(pages.find(page => page.type === 'page')!.webSocketDebuggerUrl);
		await new Promise<void>(resolve => socket.addEventListener('open', () => resolve(), { once: true }));
		let id = 0;
		const pending = new Map<number, (reply: any) => void>();
		socket.addEventListener('message', event => {
			const reply = JSON.parse(String(event.data));
			pending.get(reply.id)?.(reply); pending.delete(reply.id);
		});
		call = (method, params = {}) => new Promise(resolve => { const request = ++id; pending.set(request, resolve); socket.send(JSON.stringify({ id: request, method, params })); });
		evaluate = async expression => {
			const reply = await call('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
			assert.ok(!reply.error && !reply.result?.exceptionDetails, JSON.stringify(reply));
			return reply.result.result.value;
		};
	});
	suiteTeardown(async () => {
		socket?.close();
		if (child) {
			const exited = new Promise(resolve => child.once('exit', resolve));
			child.kill(); await Promise.race([exited, wait(1_000)]);
			if (child.exitCode === null) { child.kill('SIGKILL'); }
		}
		if (profile) { fs.rmSync(profile, { recursive: true, force: true, maxRetries: 3 }); }
	});
	setup(async function () {
		// The first page a cold browser lays out can take longer than eight seconds on a busy CI runner, as its start can
		this.timeout(45_000);
		await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 300, deviceScaleFactor: 2, mobile: false });
		await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'no-preference' }] });
		await load();
		// The initial cards schedule a ResizeObserver update; input tests need its overlay ready first.
		await until(() => evaluate(`!document.querySelector('.facade-scrollbar').hidden && document.querySelector('.facade-scrollbar-thumb').getBoundingClientRect().height > 0`),
			30_000, 'The panel\'s scrollbar overlay was not ready within 30 seconds of loading the page');
		assert.deepStrictEqual(await evaluate('window.errors'), []);
	});

	test('a card keeps its element, face and dot through every change of what it says; its dot, second line, label and details are the host\'s (VIEW-58)', async () => {
		assert.deepStrictEqual(await evaluate(`(() => {
			const card = document.querySelector('.agent'), dot = card.querySelector('.dot'), face = card.querySelector('.face');
			agents[0] = newCard(1, { dot: 'none', stateText: 'Idle', line: '🧑‍💻 Fix the login', label: 'Agent 1, a1@devbox, Claude Code, Idle, Last input: Fix the login', session: 'Fix the login' });
			redraw({ revision: 2 });
			return [card === document.querySelector('.agent'), dot === card.querySelector('.dot'), face === card.querySelector('.face'), dot.className, card.querySelector('.title').textContent, card.getAttribute('aria-label'), detailsOf(card), card.getAttribute('aria-description').replace(/ /g, ' ')];
		})()`), [true, true, true, 'dot none', '🧑‍💻 Fix the login', 'Agent 1, a1@devbox, Claude Code, Idle, Last input: Fix the login',
			['Fix the login', 'a1@devbox', 'Started just now', 'main shop'],
			'Session: Fix the login, Agent reference: a1@devbox, Started just now, Path: /project']);
		await deliver({ type: 'state', state: await evaluate(`stateOf([newCard(1, { dot: 'attention', stateText: 'Action required',
			line: '<Action required: Check the terminal>', label: 'Agent 1, a1@devbox, Claude Code, Action required, <Action required: Check the terminal>' })], { revision: 3 })`) });
		assert.deepStrictEqual(await evaluate(`(() => {
			const card = document.querySelector('.agent');
			document.documentElement.style.setProperty('--vscode-charts-yellow', '#deb921');
			const dot = card.querySelector('.dot');
			return [card.querySelector('.line.bottom').textContent, card.getAttribute('aria-label'), dot.className,
				getComputedStyle(dot).getPropertyValue('--facade-dot-color').trim(), getComputedStyle(dot, '::after').animationName,
				window.posted.filter(message => message.type === 'act').map(({ what, target }) => [what, target]), window.errors];
		})()`), ['<Action required: Check the terminal>', 'Agent 1, a1@devbox, Claude Code, Action required, <Action required: Check the terminal>', 'dot attention', '#deb921', 'none', [], []]);
	});

	test('VIEW-58, VIEW-14: a state that changes one card of thirty writes to that card alone, the same state again writes nothing, and only a changed name is measured again', async () => {
		assert.deepStrictEqual(await evaluate(`(() => {
			const observer = new MutationObserver(() => undefined);
			observer.observe(document.querySelector('#list'), { subtree: true, childList: true, attributes: true, characterData: true });
			const written = () => [...new Set(observer.takeRecords().map(record => (record.target.nodeType === Node.ELEMENT_NODE ? record.target : record.target.parentElement).closest('.agent')?.dataset.run))];
			// Which cards' first lines are measured: fitting one reads its line's style
			const measuredLines = [];
			const style = window.getComputedStyle;
			window.getComputedStyle = function (element, pseudo) {
				if (element instanceof Element && element.matches('.agent .line.top')) { measuredLines.push(element.closest('.agent').dataset.run); }
				return style.call(this, element, pseudo);
			};
			const measured = () => [...new Set(measuredLines.splice(0))];
			try {
				agents[4] = newCard(5, { dot: 'none', stateText: 'Idle', line: 'Done for now', label: 'Agent 5, a5@devbox, Claude Code, Idle, Done for now' });
				redraw({ revision: 2 });
				const changed = [written(), measured()];
				// The same cards again: nothing is written or measured
				redraw({ revision: 3 });
				const same = [written(), measured()];
				// A new name is fitted on its card alone
				agents[6] = newCard(7, { name: 'Agent seven with a longer name', label: 'Agent seven with a longer name, a7@devbox, Claude Code, Working, Step one' });
				redraw({ revision: 4 });
				return [changed, same, [written(), measured()]];
			} finally {
				window.getComputedStyle = style;
				observer.disconnect();
			}
		})()`), [[['run-5'], []], [[], []], [['run-7'], ['run-7']]]);
	});

	test('VIEW-58, VIEW-43: a clicked card is highlighted at once, and the next state shows the extension\'s selection whichever card it changed: never two cards selected, never none', async () => {
		assert.deepStrictEqual(await evaluate(`(() => {
			// The cards highlighted, and those a screen reader hears as selected: the same cards
			const selected = () => {
				const shown = [...document.querySelectorAll('.agent.selected')].map(card => card.dataset.run);
				const heard = [...document.querySelectorAll('.agent[aria-selected="true"]')].map(card => card.dataset.run);
				return JSON.stringify(shown) === JSON.stringify(heard) ? shown : { shown, heard };
			};
			const idle = i => ({ dot: 'none', stateText: 'Idle', line: 'Done', label: 'Agent ' + i + ', a' + i + '@devbox, Claude Code, Idle, Done' });
			agents[0] = newCard(1, { selected: true });
			redraw({ revision: 2 });
			document.querySelectorAll('.agent')[1].click();
			const clicked = selected();
			// A report of the selected card, sent before the extension has the click
			agents[0] = newCard(1, { selected: true, ...idle(1) });
			redraw({ revision: 3 });
			const reportedSelected = selected();
			agents[0] = newCard(1, idle(1));
			agents[1] = newCard(2, { selected: true });
			redraw({ revision: 4 });
			const confirmed = selected();
			// A report of the clicked card, sent before the extension has the click
			document.querySelectorAll('.agent')[2].click();
			agents[2] = newCard(3, idle(3));
			redraw({ revision: 5 });
			return [clicked, reportedSelected, confirmed, selected()];
		})()`), [['run-2'], ['run-1'], ['run-2'], ['run-2']]);
	});

	test('VIEW-23: a working card out of view keeps its dot still, and breathes again as it comes into view', async () => {
		const breathing = (at: number) => `document.querySelectorAll('.agent')[${at}].querySelector('.dot').getAnimations({ subtree: true }).some(animation => animation.playState === 'running')`;
		assert.ok(await becomes(`${breathing(0)} && !${breathing(29)}`), 'the first card, in view, breathes and the last, out of view, does not');
		await evaluate(`document.querySelectorAll('.agent')[29].scrollIntoView()`);
		assert.ok(await becomes(`${breathing(29)} && !${breathing(0)}`), 'scrolled to the last card, it breathes and the first keeps still');
	});

	test('VIEW-33: a card\'s details are four lines drawn at once from the card, each an icon and one fact: its session, `-` without one; its full reference; when it started; where it works, its icon its kind\'s and its context quieter; a card without a place asks for it and shows nothing until all four can; a screen reader hears each after its label', async () => {
		await deliver({ type: 'state', state: await evaluate(`stateOf([
			newCard(1, { startedAt: Date.now() - 5 * 60_000, session: 'Fix the login', place: { icon: 'worktree', name: 'rrr', context: 'shop' } }),
			newCard(2, { place: { icon: 'repo', name: 'main', context: '~/Code · devbox' } }),
			newCard(3, { name: '', place: undefined })
		])`) });
		await evaluate(`window.posted.length = 0`);
		// The theme's text and quieter colours apart, as a theme has them
		await evaluate(`document.documentElement.style.cssText = '--vscode-foreground:#cccccc;--vscode-descriptionForeground:#999999;--vscode-editorHoverWidget-foreground:#cccccc;--vscode-editorHoverWidget-background:#202020'`);
		// Only the card without a place waits, for the host's answer
		const answers = [undefined, undefined, { place: { icon: 'folder', name: 'shop', context: '' } }];
		const seen = await evaluate(`(() => ${JSON.stringify(answers)}.map((answer, i) => {
			const card = document.querySelectorAll('.agent')[i];
			card.querySelector('.details-button').click();
			const box = document.querySelector('.details');
			const before = box.hidden ? 'unseen' : [...document.querySelectorAll('.details .details-fact')].filter(row => !row.hidden).map(wordsOf);
			if (answer) {
				inspected(i + 1, answer);
			}
			const rows = [...document.querySelectorAll('.details .details-fact')];
			const color = element => getComputedStyle(element).color;
			const shown = { before, seen: !box.hidden, lines: rows.filter(row => !row.hidden).map(wordsOf), heard: rows.map(row => row.querySelector('.visually-hidden')?.textContent ?? null),
				icons: rows.map(row => row.querySelector('svg path')?.getAttribute('d')),
				// Where it works in the text colour, its context and icon quieter
				colors: [color(rows[3].querySelector('span:not(.visually-hidden)')), color(rows[3].querySelector('.details-more')), color(rows[3].querySelector('svg'))],
				named: document.getElementById(box.getAttribute('aria-labelledby')).parentElement === rows[1] };
			card.querySelector('.details-button').click();
			return shown;
		}))()`);
		await evaluate(`document.documentElement.style.cssText = ''`);
		assert.deepStrictEqual(seen.map((each: { before: string[] | string; seen: boolean; lines: string[] }) => [each.before, each.seen, each.lines]), [
			[['Fix the login', 'a1@devbox', 'Started 5 minutes ago', 'rrr shop'], true, ['Fix the login', 'a1@devbox', 'Started 5 minutes ago', 'rrr shop']],
			[['-', 'a2@devbox', 'Started just now', 'main ~/Code · devbox'], true, ['-', 'a2@devbox', 'Started just now', 'main ~/Code · devbox']],
			['unseen', true, ['-', 'a3@devbox', 'Started just now', 'shop']]
		]);
		const posted = await evaluate(`window.posted.filter(message => message.type === 'inspect').map(message => message.run)`);
		assert.deepStrictEqual([posted, seen[0].heard, seen.every((each: { named: boolean }) => each.named)],
			[['run-1', 'run-2', 'run-3'], ['Session: ', 'Agent reference: ', '', 'Location: '], true]);
		const [placeText, context, placeIcon] = seen[0].colors;
		assert.deepStrictEqual([placeText !== context, context === placeIcon], [true, true]);
		// The title's, who's, the start's and where's icons: four; a worktree's, a main checkout's and a folder's are three
		const icons = seen.map((each: { icons: string[] }) => each.icons);
		assert.deepStrictEqual([new Set(icons[0]).size, new Set(icons.map((each: string[]) => each[3])).size, icons[0].every(Boolean)], [4, 3, true]);
		assert.ok(icons[0][2].startsWith('M2 8C2 4.68629'), 'the start\'s icon is codicon clockface');
		assert.deepStrictEqual(await evaluate('window.errors'), []);
	});

	test('VIEW-33: each details line stays on one line, cut at its end with an ellipsis where it does not fit - where it works, its name and quieter context together - never wrapped, each after its icon as the others are, with no tooltip', async () => {
		const title = 'Agent-pickers leaf for PR 155-interaction-copy, with words enough that no panel this narrow holds them';
		const place = { icon: 'worktree', name: 'feature/155-panel-and-pickers-agent-pickers', context: 'facadecode' };
		await evaluate(`document.body.style.width = '300px'`);
		await deliver({ type: 'state', state: await evaluate(`stateOf([newCard(1, { session: ${JSON.stringify(title)}, place: ${JSON.stringify(place)} })])`) });
		const seen = await evaluate(`(() => {
			document.querySelector('.agent .details-button').click();
			const lines = [...document.querySelectorAll('.details .details-fact')].filter(row => !row.hidden).map(row => {
				const value = row.querySelector('.details-value');
				const style = getComputedStyle(value);
				return { words: wordsOf(row), lines: Math.round(value.getBoundingClientRect().height / parseFloat(style.lineHeight)),
					cut: value.scrollWidth > value.clientWidth, ellipsis: style.textOverflow, left: Math.round(value.getBoundingClientRect().left - row.getBoundingClientRect().left) };
			});
			const tips = document.querySelectorAll('.details [title]').length;
			document.querySelector('.agent .details-button').click();
			document.body.style.width = '';
			return { lines, tips };
		})()`);
		assert.deepStrictEqual(seen.lines.map((line: { words: string }) => line.words), [title, 'a1@devbox', 'Started just now', `${place.name} ${place.context}`], 'each line keeps its whole words, cut by its width alone');
		assert.deepStrictEqual(seen.lines.map((line: { lines: number; cut: boolean }) => [line.lines, line.cut]), [[1, true], [1, false], [1, false], [1, true]], JSON.stringify(seen));
		assert.ok(seen.lines.every((line: { ellipsis: string; left: number }) => line.ellipsis === 'ellipsis' && line.left === seen.lines[0].left), JSON.stringify(seen));
		assert.strictEqual(seen.tips, 0);
	});

	test('VIEW-36: the start says how long ago by the host\'s clock in Resume Agent\'s words - just now under 30 s - lower-cased within the sentence and kept whole on a wrap; a time ahead of the clock, its date and time', async () => {
		const sourceNow = Date.UTC(2020, 0, 1, 12);
		const ago = [10_000, 45_000, 60_000, 40 * 60_000, 2 * 3_600_000, 3 * 86_400_000];
		await deliver({ type: 'state', state: await evaluate(`stateOf(${JSON.stringify(ago)}.map((ms, i) => newCard(i + 1, { startedAt: ${sourceNow} - ms })), { clockAt: ${sourceNow} })`) });
		// The start's row: its words as they are, a no-break space among them
		const startOf = `(card => { card.querySelector('.details-button').click(); const start = document.querySelectorAll('.details .details-fact')[2].querySelector('span:not(.visually-hidden)').textContent; card.querySelector('.details-button').click(); return start; })`;
		const seen = await evaluate(`[...document.querySelectorAll('.agent')].map(${startOf})`);
		assert.deepStrictEqual(seen.map((start: string) => start.replace(/\u00a0/g, ' ')), [
			'Started just now', 'Started 45 seconds ago', 'Started 1 minute ago', 'Started 40 minutes ago', 'Started 2 hours ago', 'Started 3 days ago'
		]);
		// One unit: no line breaks inside "Started 40 mins ago"
		assert.strictEqual(seen[3], 'Started\u00a040\u00a0minutes\u00a0ago');
		// A language whose word for it begins a list's line in upper case says it in lower case within the sentence
		await evaluate(`window.FACADE_STRINGS.ago.mins = 'Vor {0} Minuten'`);
		await deliver({ type: 'state', state: await evaluate(`stateOf([newCard(1, { startedAt: ${sourceNow} - 5 * 60_000 })], { revision: 2, clockAt: ${sourceNow} })`) });
		const lowered = (await evaluate(`${startOf}(document.querySelector('.agent'))`)).replace(/\u00a0/g, ' ');
		await evaluate(`window.FACADE_STRINGS.ago.mins = '{0} mins ago'`);
		await deliver({ type: 'state', state: await evaluate(`stateOf([newCard(1, { startedAt: ${sourceNow} + 60_000 })], { revision: 3, clockAt: ${sourceNow} })`) });
		const future = await evaluate(`detailsOf(document.querySelector('.agent'))[2]`);
		assert.deepStrictEqual([lowered, /2020/.test(future), future.includes('just now')], ['Started vor 5 Minuten', true, false]);
	});

	test('VIEW-36: a start ahead of the clock says the locale\'s whole date and time, its capitals kept, while a past start is lower-cased within the sentence', async () => {
		const sourceNow = Date.UTC(2020, 0, 1, 12);
		await deliver({ type: 'state', state: await evaluate(`stateOf([newCard(1, { startedAt: ${sourceNow} + 60_000 }), newCard(2, { startedAt: ${sourceNow} - 5 * 60_000 })], { clockAt: ${sourceNow} })`) });
		const [future, past] = await evaluate(`[...document.querySelectorAll('.agent')].map(card => detailsOf(card)[2])`);
		const absolute = await evaluate(`new Intl.DateTimeFormat(document.documentElement.lang || undefined, { dateStyle: 'medium', timeStyle: 'medium' }).format(${sourceNow} + 60_000)`);
		assert.deepStrictEqual([future, past.replace(/\u00a0/g, ' ')], [`Started ${absolute}`, 'Started 5 minutes ago']);
		assert.ok(/[A-Z]/.test(absolute), absolute);
	});

	test('VIEW-35, VIEW-36: open details say their start again at the next age where its words change - 30 rounded seconds, each second, each half minute the minutes round up - a start ahead of the clock as it stops being ahead, and anew as their card\'s start changes', async () => {
		const sourceNow = Date.UTC(2020, 0, 1, 12);
		// A clock the test moves, and the page's timers recorded rather than run
		await evaluate(`(() => {
			window.fakeNow = 1_000_000; window.timers = []; window.realSetTimeout = window.setTimeout;
			Object.defineProperty(performance, 'now', { configurable: true, value: () => window.fakeNow });
			window.setTimeout = (run, wait) => { window.timers.push({ run, wait }); return window.timers.length; };
			window.startNow = () => document.querySelectorAll('.details .details-fact')[2].querySelector('span:not(.visually-hidden)').textContent.replace(/\u00a0/g, ' ');
			// Opened on the first card, then each next timer run: what the start says, and how long until its next
			window.clockSteps = count => {
				document.querySelector('.agent .details-button').click();
				const steps = [[startNow(), timers.at(-1).wait]];
				for (let i = 0; i < count; i++) {
					const timer = timers.at(-1);
					fakeNow += timer.wait;
					timer.run();
					steps.push([startNow(), timers.at(-1).wait]);
				}
				return steps;
			};
		})()`);
		let revision = 10;
		const opened = async (age: number, count: number) => {
			await deliver({ type: 'state', state: await evaluate(`stateOf([newCard(1, { startedAt: ${sourceNow} - ${age} })], { revision: ${++revision}, clockAt: ${sourceNow} })`) });
			const steps = await evaluate(`clockSteps(${count})`);
			await evaluate(`document.querySelector('.agent .details-button').click()`);
			return steps;
		};
		try {
			assert.deepStrictEqual(await opened(10_000, 3), [['Started just now', 19_500], ['Started 30 seconds ago', 1_000], ['Started 31 seconds ago', 1_000], ['Started 32 seconds ago', 1_000]]);
			// The last second, then the minutes as they round up: 59.5 s, 89.5 s, 149.5 s
			assert.deepStrictEqual(await opened(58_000, 4), [['Started 58 seconds ago', 500], ['Started 59 seconds ago', 1_000], ['Started 1 minute ago', 30_000], ['Started 2 minutes ago', 60_000], ['Started 3 minutes ago', 60_000]]);
			// Opened within a minute's words: to where they next change, not a minute on
			assert.deepStrictEqual(await opened(75_000, 1), [['Started 1 minute ago', 14_500], ['Started 2 minutes ago', 60_000]]);
			// The last of the minutes gives way to the hour; past it, a look each minute
			assert.deepStrictEqual(await opened(3_569_000, 2), [['Started 59 minutes ago', 500], ['Started 60 minutes ago', 30_000], ['Started 1 hour ago', 60_000]]);
			// Ahead of the clock by 5 s: its date and time for those 5 s, then how long ago; far ahead, looked at again within a minute
			const ahead = await opened(-5_000, 1);
			assert.deepStrictEqual([/2020/.test(ahead[0][0]), ahead[0][1], ahead[1]], [true, 5_000, ['Started just now', 29_500]]);
			assert.deepStrictEqual((await opened(-3_600_000, 0))[0][1], 60_000);
			// Its card's start changing while they are open: from the new start at once
			const moved = await evaluate(`(() => { clockSteps(0); return timers.at(-1).wait; })()`);
			await deliver({ type: 'state', state: await evaluate(`stateOf([newCard(1, { startedAt: ${sourceNow} - 75_000 })], { revision: ${++revision}, clockAt: ${sourceNow} })`) });
			assert.deepStrictEqual([moved, await evaluate(`[startNow(), timers.at(-1).wait]`)], [60_000, ['Started 1 minute ago', 14_500]]);
			await evaluate(`document.querySelector('.agent .details-button').click()`);
		} finally {
			await evaluate(`window.setTimeout = window.realSetTimeout; delete performance.now;`);
		}
	});

	test('VIEW-32: with the focus in the details - pressed in, by real input - the ⓘ closes them once and gives the focus to the card, not closing and opening them again', async () => {
		await deliver({ type: 'state', state: await evaluate(`stateOf(agents)`) });
		const middle = (selector: string) => evaluate(`(() => { const box = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect(); return { x: box.left + box.width / 2, y: box.top + box.height / 2 }; })()`);
		const press = async ({ x, y }: { x: number; y: number }) => {
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y });
			await call('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: 1 });
			await call('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', clickCount: 1 });
			await wait(30);
		};
		// Its buttons show under the pointer
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...await middle('.agent .title') });
		await wait(30);
		const info = await middle('.agent .details-button');
		await press(info);
		const open = await evaluate(`!document.querySelector('.details').hidden`);
		await press(await middle('.details .details-fact'));
		const inside = await evaluate(`document.querySelector('.details').contains(document.activeElement)`);
		await evaluate(`(() => { window.hiddenChanges = 0; new MutationObserver(records => { window.hiddenChanges += records.length; }).observe(document.querySelector('.details'), { attributes: true, attributeFilter: ['hidden'] }); })()`);
		await press(info);
		assert.deepStrictEqual([open, inside, await evaluate(`[document.querySelector('.details').hidden, window.hiddenChanges, document.activeElement === document.querySelector('.agent')]`)], [true, true, [true, 1, true]]);
		// With none open, a press on it opens them, the keyboard on its card
		await press(info);
		assert.deepStrictEqual(await evaluate(`[document.querySelector('.details').hidden, document.activeElement === document.querySelector('.agent')]`), [false, true]);
		await press(info);
	});

	test('VIEW-39: a card\'s accessible description says how long ago it started as of when it gets the focus, with no new state, writing only where its words changed', async () => {
		const sourceNow = Date.UTC(2020, 0, 1, 12);
		await call('Emulation.setFocusEmulationEnabled', { enabled: true });
		await evaluate(`(() => { window.fakeNow = 1_000_000; Object.defineProperty(performance, 'now', { configurable: true, value: () => window.fakeNow }); })()`);
		try {
			await deliver({ type: 'state', state: await evaluate(`stateOf([newCard(1, { startedAt: ${sourceNow} - 5_000 }), newCard(2, { startedAt: ${sourceNow} - 5_000 })], { clockAt: ${sourceNow} })`) });
			const said = `document.querySelector('.agent').getAttribute('aria-description').replace(/\\u00a0/g, ' ')`;
			const before = await evaluate(said);
			await evaluate(`document.activeElement?.blur(); window.fakeNow += 3_600_000`);
			const unfocused = await evaluate(said);
			await evaluate(`document.querySelector('.agent').focus()`);
			const focused = await evaluate(said);
			// Focused again at once: the same words, and no attribute written
			const writes = await evaluate(`new Promise(resolve => { const seen = []; new MutationObserver(records => seen.push(records.length)).observe(document.querySelector('.agent'), { attributes: true, attributeFilter: ['aria-description'] }); document.querySelector('.agent').blur(); document.querySelector('.agent').focus(); setTimeout(() => resolve(seen.length), 20); })`);
			assert.deepStrictEqual([before.includes('Started just now'), unfocused, focused.includes('Started 1 hour ago'), writes], [true, before, true, 0]);
		} finally {
			await evaluate(`delete performance.now`);
		}
	});

	test('VIEW-39, EXT-14: the full age uses the editor language\'s plural forms', async () => {
		const sourceNow = Date.UTC(2020, 0, 1, 12);
		await evaluate(`document.documentElement.lang = 'ru'`);
		await deliver({ type: 'state', state: await evaluate(`stateOf([31, 120, 300].map((seconds, i) => newCard(i + 1, {
			startedAt: ${sourceNow} - seconds * 1000
		})), { clockAt: ${sourceNow} })`) });
		const descriptions: string[] = await evaluate(`Array.from(document.querySelectorAll('.agent'), card =>
			card.getAttribute('aria-description').replace(/\\u00a0/g, ' '))`);
		assert.ok(descriptions[0].includes('31 секунду назад'), descriptions[0]);
		assert.ok(descriptions[1].includes('2 минуты назад'), descriptions[1]);
		assert.ok(descriptions[2].includes('5 минут назад'), descriptions[2]);
	});

	// ---- Batch 3: the details, the buttons, the menu and the stylesheet, each rule proved where a break of it would pass unnoticed

	/** A long title, so that details too tall for a short view scroll within themselves. */
	const LONG = Array.from({ length: 30 }, (_, i) => `Line ${i + 1} of a long native title`).join('\n');
	const frames = () => evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
	const middleOf = (selector: string) => evaluate(`(() => { const box = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect(); return { x: box.left + box.width / 2, y: box.top + box.height / 2 }; })()`);
	const pressAt = async ({ x, y }: { x: number; y: number }) => {
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y });
		await call('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: 1 });
		await call('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', clickCount: 1 });
		await wait(30);
	};
	const longCard = `newCard(1, { session: ${JSON.stringify(LONG)} })`;

	test('VIEW-35: open details keep where the person scrolled them across a new state and a clock tick', async () => {
		// A view too short for the details' four lines on either side of their card: they scroll within themselves
		await call('Emulation.setDeviceMetricsOverride', { width: 300, height: 110, deviceScaleFactor: 2, mobile: false });
		await evaluate(`(() => { window.fakeNow = 1_000_000; window.timers = []; window.realSetTimeout = window.setTimeout; Object.defineProperty(performance, 'now', { configurable: true, value: () => window.fakeNow }); window.setTimeout = (run, wait) => { window.timers.push({ run, wait }); return window.timers.length; }; })()`);
		try {
			const sourceNow = Date.UTC(2020, 0, 1, 12);
			await deliver({ type: 'state', state: await evaluate(`stateOf([${longCard.replace('newCard(1, {', `newCard(1, { startedAt: ${sourceNow} - 40_000,`)}, newCard(2)], { clockAt: ${sourceNow} })`) });
			await evaluate(`document.querySelector('.agent .details-button').click()`);
			await frames();
			const scroll = `document.querySelector('.details-scroll')`;
			const room = await evaluate(`${scroll}.scrollHeight > ${scroll}.clientHeight + 40`);
			await evaluate(`${scroll}.scrollTop = 40`);
			await deliver({ type: 'state', state: await evaluate(`stateOf([${longCard.replace('newCard(1, {', `newCard(1, { startedAt: ${sourceNow} - 40_000,`)}, newCard(2, { line: 'Another' })], { revision: 2, clockAt: ${sourceNow} })`) });
			const afterState = await evaluate(`${scroll}.scrollTop`);
			await evaluate(`(() => { const timer = timers.at(-1); fakeNow += timer.wait; timer.run(); })()`);
			const afterTick = await evaluate(`${scroll}.scrollTop`);
			assert.deepStrictEqual([room, afterState, afterTick, await evaluate(`!document.querySelector('.details').hidden`)], [true, 40, 40, true]);
		} finally {
			await evaluate(`window.setTimeout = window.realSetTimeout; delete performance.now;`);
		}
	});

	test('VIEW-34, VIEW-37: focused details have one border and four rows aligned with the card icon and name', async () => {
		await call('Emulation.setFocusEmulationEnabled', { enabled: true });
		await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] });
		try {
			for (const style of ['session', 'contact']) {
				await evaluate(`agents = [newCard(1, { selected: true })]; redraw({ revision: ${style === 'session' ? 2 : 3}, style: '${style}' });`);
				await deliver({ type: 'details', run: 'run-1' });
				await frames();
				await frames();
				const seen = await evaluate(`(() => {
					const box = selector => document.querySelector(selector).getBoundingClientRect();
					const card = box('.agent'), face = box('.avatar'), name = box('.agent .name'), popover = box('.details');
					const scroll = document.querySelector('.details-scroll');
					const same = (a, b) => Math.abs(a - b) < 0.5;
					const cx = r => r.left + r.width / 2;
					const button = box('.agent .actions button:not([hidden])');
					return [document.activeElement === scroll, getComputedStyle(scroll).outlineStyle, same(card.left, popover.left),
						same(card.width, popover.width), same(cx(button), cx(box('.details-arrow'))),
						[...document.querySelectorAll('.details-fact')].map(row => {
							const icon = row.querySelector('svg').getBoundingClientRect();
							const value = row.querySelector('.details-value').getBoundingClientRect();
							return [row.offsetHeight, same(cx(face), cx(icon)), same(name.left, value.left),
								same(icon.top + icon.height / 2, value.top + value.height / 2)];
						})];
				})()`);
				assert.deepStrictEqual(seen, [true, 'none', true, true, true, Array(4).fill([26, true, true, true])], style);
				await evaluate("document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))");
			}
		} finally {
			await call('Emulation.setEmulatedMedia', { features: [] });
			await call('Emulation.setFocusEmulationEnabled', { enabled: false });
		}
	});

	test('VIEW-34: open details follow their card when a card above it closes up and goes', async () => {
		await deliver({ type: 'state', state: await evaluate(`stateOf(agents)`) });
		await evaluate(`document.querySelectorAll('.agent')[1].querySelector('.details-button').click()`);
		// Measure after Chromium finishes the details' entrance transition.
		await frames();
		await evaluate(`Promise.all(document.querySelector('.details').getAnimations().map(animation => animation.finished))`);
		const gap = `(() => { const card = document.querySelector('[data-run="run-2"]').getBoundingClientRect(), details = document.querySelector('.details').getBoundingClientRect(); return Math.round(details.top - card.bottom); })()`;
		assert.strictEqual(await evaluate(gap), 8);
		await evaluate(`agents.splice(0, 1); redraw({ revision: 3, exited: ['run-1'] })`);
		// Removing the card changes the layout before ResizeObserver repositions the details.
		await until(() => evaluate(`!document.querySelector('[data-run="run-1"]') && ${gap} === 8`),
			3_000, 'The details did not follow their card after the card above it was removed');
	});

	test('VIEW-20: a press on any of a card\'s buttons puts the keyboard on that card, never on the button - the ⓘ of its open details too, with the keyboard on another card', async () => {
		await deliver({ type: 'state', state: await evaluate(`stateOf(agents)`) });
		const keyed = `[document.activeElement?.dataset?.run, [...document.querySelectorAll('.agent')].find(card => card.tabIndex === 0)?.dataset.run]`;
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...await middleOf('.agent .title') });
		await wait(30);
		const info = await middleOf('.agent .details-button');
		await pressAt(info);
		// The keyboard moved on to the next card, the details still open on the first
		await evaluate(`document.querySelectorAll('.agent')[1].focus()`);
		await pressAt(info);
		const afterInfo = await evaluate(keyed);
		await evaluate(`document.querySelectorAll('.agent')[2].focus()`);
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...await middleOf('.agent .title') });
		await wait(30);
		await pressAt(await middleOf('.agent .menu-button'));
		const afterGear = await evaluate(keyed);
		assert.deepStrictEqual([afterInfo, afterGear, await evaluate(`document.activeElement.classList.contains('action')`)], [['run-1', 'run-1'], ['run-1', 'run-1'], false]);
	});

	test('VIEW-32: the view losing the focus closes the details; so does the gear, whose menu opens', async () => {
		await deliver({ type: 'state', state: await evaluate(`stateOf(agents)`) });
		await evaluate(`document.querySelector('.agent .details-button').click()`);
		await evaluate(`window.dispatchEvent(new Event('blur'))`);
		const blurred = await evaluate(`document.querySelector('.details').hidden`);
		await evaluate(`document.querySelector('.agent .details-button').click()`);
		await evaluate(`document.querySelector('.agent .menu-button').click()`);
		assert.deepStrictEqual([blurred, await evaluate(`[document.querySelector('.details').hidden, document.querySelector('.agent').classList.contains('menu-open')]`)], [true, [true, true]]);
	});

	test('VIEW-35, U01: a fact with selected text keeps its words across a new state, and takes the new ones once the selection ends', async () => {
		const titled = (value: string, revision: number) => evaluate(`stateOf([newCard(1, { session: ${JSON.stringify(value)} })], { revision: ${revision} })`);
		await deliver({ type: 'state', state: await titled('First title', 2) });
		await evaluate(`document.querySelector('.agent .details-button').click()`);
		const words = `document.querySelectorAll('.details .details-fact')[0].querySelector('span:not(.visually-hidden)').textContent`;
		await evaluate(`(() => { const range = document.createRange(); range.selectNodeContents(document.querySelectorAll('.details .details-fact')[0].querySelector('span:not(.visually-hidden)')); getSelection().removeAllRanges(); getSelection().addRange(range); })()`);
		await deliver({ type: 'state', state: await titled('Second title', 3) });
		const held = await evaluate(words);
		await evaluate(`getSelection().removeAllRanges()`);
		await wait(30);
		assert.deepStrictEqual([held, await evaluate(words)], ['First title', 'Second title']);
	});

	test('VIEW-34: details open above only where they do not fit below, and keep the side they opened on while they fit there', async () => {
		await call('Emulation.setDeviceMetricsOverride', { width: 300, height: 400, deviceScaleFactor: 2, mobile: false });
		await deliver({ type: 'state', state: await evaluate(`stateOf(agents.slice(0, 8))`) });
		await frames();
		const side = (index: number) => evaluate(`(() => { const card = document.querySelectorAll('.agent')[${index}]; card.querySelector('.details-button').click(); const above = document.querySelector('.details').classList.contains('above'); return above; })()`);
		// Near the top there is room below; near the bottom there is not
		const top = await side(0);
		await evaluate(`document.querySelectorAll('.agent')[0].querySelector('.details-button').click()`);
		const bottom = await side(7);
		// The view grown: they would now fit below, and stay above while they fit there
		await call('Emulation.setDeviceMetricsOverride', { width: 300, height: 900, deviceScaleFactor: 2, mobile: false });
		await frames();
		const kept = await evaluate(`[document.querySelector('.details').classList.contains('above'), !document.querySelector('.details').hidden]`);
		await evaluate(`document.querySelectorAll('.agent')[7].querySelector('.details-button').click()`);
		// A card past the middle of a longer list: more room above it, but they fit below, where they open
		await deliver({ type: 'state', state: await evaluate(`stateOf(agents, { revision: 5 })`) });
		await frames();
		const middle = await evaluate(`(() => { const card = [...document.querySelectorAll('.agent')].find(each => { const at = each.getBoundingClientRect(); return at.top > innerHeight * 0.55 && at.bottom < innerHeight * 0.65; }); card.querySelector('.details-button').click(); const at = card.getBoundingClientRect(), shown = document.querySelector('.details').getBoundingClientRect(); return [at.top > innerHeight - at.bottom, shown.height < innerHeight - at.bottom - 14, document.querySelector('.details').classList.contains('above')]; })()`);
		assert.deepStrictEqual([top, bottom, kept, middle], [false, true, [true, true], [true, true, false]]);
	});

	test('VIEW-37: with the focus in the details Home scrolls them and the wheel scrolls them, never the list under them', async () => {
		// A view too short for the details' four lines on either side of their card: they scroll within themselves
		await call('Emulation.setDeviceMetricsOverride', { width: 300, height: 110, deviceScaleFactor: 2, mobile: false });
		await deliver({ type: 'state', state: await evaluate(`stateOf([${longCard}, ...agents.slice(1)])`) });
		await deliver({ type: 'details', run: 'run-1' });
		await frames();
		const scroll = `document.querySelector('.details-scroll')`;
		await evaluate(`${scroll}.scrollTop = 40`);
		const listBefore = await evaluate(`document.scrollingElement.scrollTop`);
		await evaluate(`${scroll}.dispatchEvent(new KeyboardEvent('keydown', { key: 'Home', bubbles: true, cancelable: true }))`);
		const home = await evaluate(`${scroll}.scrollTop`);
		const at = await middleOf('.details');
		await call('Input.dispatchMouseEvent', { type: 'mouseWheel', x: at.x, y: at.y, deltaX: 0, deltaY: 60 });
		await wait(200);
		assert.deepStrictEqual([home, (await evaluate(`${scroll}.scrollTop`)) > 0, await evaluate(`document.scrollingElement.scrollTop`)], [0, true, listBefore]);
	});

	test('VIEW-37: their card going with the focus in its details puts the focus on the keyboard\'s card', async () => {
		await deliver({ type: 'state', state: await evaluate(`stateOf(agents)`) });
		await deliver({ type: 'details', run: 'run-1' });
		await frames();
		const inside = await evaluate(`document.querySelector('.details').contains(document.activeElement)`);
		await evaluate(`agents.splice(0, 1); redraw({ revision: 5 })`);
		assert.deepStrictEqual([inside, await evaluate(`document.activeElement?.dataset?.run`)], [true, 'run-2']);
	});

	test('VIEW-37: Show Agent Details scrolls its card into view, as little as it takes, and opens them; another card\'s then leaves the first unmarked', async () => {
		await deliver({ type: 'state', state: await evaluate(`stateOf(agents)`) });
		await deliver({ type: 'details', run: 'run-25' });
		await frames();
		const shown = await evaluate(`(() => { const card = document.querySelector('[data-run="run-25"]').getBoundingClientRect(); return card.top >= 0 && card.bottom <= innerHeight && !document.querySelector('.details').hidden; })()`);
		await deliver({ type: 'details', run: 'run-24' });
		await frames();
		assert.deepStrictEqual([shown, await evaluate(`[...document.querySelectorAll('.agent.details-open')].map(card => card.dataset.run)`)], [true, ['run-24']]);
	});

	test('VIEW-44, VIEW-46: Shift+F10 opens the card\'s menu, F10 alone does not, and opening the menu closes the details; a menu the editor never shows leaves no mark after a second', async () => {
		await deliver({ type: 'state', state: await evaluate(`stateOf(agents)`) });
		const key = (shiftKey: boolean) => evaluate(`(() => { const card = document.querySelector('.agent'); card.focus(); card.dispatchEvent(new KeyboardEvent('keydown', { key: 'F10', shiftKey: ${shiftKey}, bubbles: true, cancelable: true })); return card.classList.contains('menu-open'); })()`);
		const alone = await key(false);
		await evaluate(`document.querySelector('.agent .details-button').click()`);
		const shifted = await key(true);
		const closed = await evaluate(`document.querySelector('.details').hidden`);
		const cleared = await becomes(`!document.querySelector('.agent').classList.contains('menu-open')`);
		assert.deepStrictEqual([alone, shifted, closed, !cleared], [false, true, true, false]);
	});

	test('VIEW-18, VIEW-19, VIEW-20: pointer leaving restores only the passive Pin without an extra Tab stop', async () => {
		await deliver({ type: 'state', state: await evaluate(`stateOf([newCard(1, { pinned: true, menu: { moveUp: false, moveDown: true } }), newCard(2, { pinnable: true, menu: { moveUp: true, moveDown: false } })])`) });
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...await middleOf('.agent .title') });
		await wait(30);
		const hovered = await evaluate(`document.querySelector('.agent').classList.contains('hovered')`);
		await evaluate(`document.dispatchEvent(new PointerEvent('pointerout', { bubbles: true, relatedTarget: null }))`);
		const facts = await evaluate(`[document.querySelector('.agent').classList.contains('hovered'),
			[...document.querySelectorAll('.agent .action')].every(button => button.tabIndex === -1),
			document.querySelectorAll('.pin').length, document.querySelectorAll('.pin-button').length,
			getComputedStyle(document.querySelector('.agent .pin')).display !== 'none']`);
		assert.deepStrictEqual([hovered, ...facts], [true, false, true, 1, 2, true]);
	});

	test('VIEW-51, VIEW-52: a closing card where its animation does not run goes all the same; with reduced motion details only appear', async () => {
		await deliver({ type: 'state', state: await evaluate(`stateOf(agents)`) });
		await evaluate(`(() => { const style = document.createElement('style'); style.id = 'no-animation'; style.textContent = '.item.closing { animation: none !important; }'; document.head.append(style); })()`);
		await evaluate(`agents.splice(1, 1); redraw({ revision: 6, exited: ['run-2'] })`);
		const gone = await becomes(`!document.querySelector('[data-run="run-2"]')`, 3_000);
		await evaluate(`document.getElementById('no-animation').remove()`);
		await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] });
		await evaluate(`document.querySelector('.agent .details-button').click()`);
		await frames();
		const transition = await evaluate(`document.querySelector('.details').classList.contains('open') && getComputedStyle(document.querySelector('.details')).transitionDuration`);
		await evaluate(`document.querySelector('.agent .details-button').click()`);
		assert.deepStrictEqual([gone, String(transition).split(',').every((each: string) => parseFloat(each) === 0)], [true, true]);
	});

	test('VIEW-52: with the editor\'s workbench.reduceMotion - its mark on the page, the system asking for nothing - details only appear', async () => {
		await deliver({ type: 'state', state: await evaluate(`stateOf(agents)`) });
		await evaluate(`document.body.classList.add('vscode-reduce-motion')`);
		try {
			await evaluate(`document.querySelector('.agent .details-button').click()`);
			await frames();
			const transition = await evaluate(`document.querySelector('.details').classList.contains('open') && getComputedStyle(document.querySelector('.details')).transitionDuration`);
			assert.ok(String(transition).split(',').every((each: string) => parseFloat(each) === 0), String(transition));
		} finally {
			await evaluate(`document.body.classList.remove('vscode-reduce-motion')`);
		}
	});

	test('VIEW-37: details the pointer opened, the keyboard on their card, are replaced by another card\'s that Show Agent Details opens: the first left unmarked, its ⓘ released', async () => {
		await deliver({ type: 'state', state: await evaluate(`stateOf(agents)`) });
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...await middleOf('.agent .title') });
		await wait(30);
		await pressAt(await middleOf('.agent .details-button'));
		await frames();
		const first = await evaluate(`[!document.querySelector('.details').hidden, document.querySelector('.details').contains(document.activeElement)]`);
		await deliver({ type: 'details', run: 'run-2' });
		await frames();
		assert.deepStrictEqual([first, await evaluate(`[[...document.querySelectorAll('.agent.details-open')].map(card => card.dataset.run), document.querySelector('.agent .details-button').classList.contains('active')]`)],
			[[true, false], [['run-2'], false]]);
	});

	test('VIEW-48, VIEW-49, D7, VIEW-19: the stylesheet - a card\'s close is 150 ms; its line keeps room for a third button where it can be pinned; a selected card\'s buttons at 80%, whole where 80% reads below 4.5:1 and in high contrast, edged there under the pointer', async () => {
		await deliver({ type: 'state', state: await evaluate(`stateOf([newCard(1, { selected: true, pinnable: true, menu: { moveUp: false, moveDown: true } }), newCard(2)])`) });
		const close = await evaluate(`(() => { const probe = document.createElement('div'); probe.className = 'item agent closing'; document.querySelector('#list').append(probe); const duration = getComputedStyle(probe).animationDuration; probe.remove(); return duration; })()`);
		const room = await evaluate(`[...document.querySelectorAll('.agent')].map(card => { card.classList.add('hovered'); const padding = getComputedStyle(card.querySelector('.line.top')).paddingRight; card.classList.remove('hovered'); return padding; })`);
		// Each read once the page has looked at the theme again: a body class is a theme's change to it
		await evaluate(`document.documentElement.style.cssText = ''`);
		const opacity = async () => { await wait(60); return evaluate(`getComputedStyle(document.querySelector('.agent.selected .action')).opacity`); };
		const quiet = await opacity();
		// A selection whose foreground at 80% reads below 4.5:1: the page draws its quieter text whole
		await evaluate(`document.documentElement.style.cssText = '--vscode-list-activeSelectionForeground:#ffffff;--vscode-list-activeSelectionBackground:#8a8a8a'`);
		const whole = [await opacity(), await evaluate(`document.body.classList.contains('whole-quiet-text')`)];
		await evaluate(`document.documentElement.style.cssText = '--vscode-contrastActiveBorder:#f38518'; document.body.classList.add('vscode-high-contrast')`);
		const contrast = await opacity();
		await evaluate(`document.querySelector('.agent .menu-button').classList.add('active')`);
		await wait(60);
		const edge = await evaluate(`(() => { const button = document.querySelector('.agent .menu-button'); const outline = [getComputedStyle(button).outlineStyle, getComputedStyle(button).outlineWidth]; button.classList.remove('active'); return outline; })()`);
		await evaluate(`document.body.classList.remove('vscode-high-contrast'); document.documentElement.style.cssText = ''`);
		assert.deepStrictEqual([close, room, quiet, whole, contrast, edge], ['0.15s', ['58px', '38px'], '0.8', ['1', true], '1', ['dashed', '1px']]);
	});

	test('VIEW-48: flat dim takes the text colour at 75% only where that keeps 4.5:1, and selected quiet text goes whole where 80% of it reads below 4.5:1', async () => {
		const set = async (style: string) => {
			await evaluate(`document.body.className = 'vscode-light'; document.documentElement.style.cssText = '${style}';`);
			await evaluate('new Promise(resolve => setTimeout(resolve, 0))');
			return evaluate(`[document.body.classList.contains('flat-dim'), document.body.classList.contains('whole-quiet-text')]`);
		};
		await deliver({ type: 'state', state: await evaluate(`stateOf([newCard(1, { selected: true })])`) });
		const flat = await set('--vscode-foreground:#3b3b3b;--vscode-descriptionForeground:#3b3b3b;--vscode-sideBar-background:#f8f8f8;--vscode-editorHoverWidget-background:#f8f8f8');
		const dim = await evaluate(`getComputedStyle(document.body).getPropertyValue('--facade-dim')`);
		// Text too faint for 75% to keep 4.5:1: no flat dim
		const faint = await set('--vscode-foreground:#8a8a8a;--vscode-descriptionForeground:#8a8a8a;--vscode-sideBar-background:#f8f8f8;--vscode-editorHoverWidget-background:#f8f8f8');
		// A selection whose foreground at 80% reads below 4.5:1
		const selection = await set('--vscode-foreground:#3b3b3b;--vscode-descriptionForeground:#717171;--vscode-sideBar-background:#f8f8f8;--vscode-editorHoverWidget-background:#f8f8f8;--vscode-list-activeSelectionForeground:#ffffff;--vscode-list-activeSelectionBackground:#8a8a8a;--vscode-list-inactiveSelectionForeground:#ffffff;--vscode-list-inactiveSelectionBackground:#8a8a8a');
		await evaluate(`document.body.className = ''; document.documentElement.style.cssText = '';`);
		assert.deepStrictEqual([flat[0], dim.includes('75%'), faint[0], selection[1]], [true, true, false, true], dim);
	});

	test('VIEW-34: a view resize\'s own scroll re-places open details on their card', async () => {
		const size = (width: number, height: number) => call('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 2, mobile: false });
		try {
			await deliver({ type: 'state', state: await evaluate(`stateOf(agents)`) });
			await evaluate(`document.scrollingElement.scrollTop = document.scrollingElement.scrollHeight`);
			await frames();
			await evaluate(`[...document.querySelectorAll('.agent')].at(-1).querySelector('.details-button').click()`);
			await until(() => evaluate(`!!document.querySelector('.details.open')`), 8_000, 'The details did not open');
			await evaluate(`Promise.all(document.querySelector('.details').getAnimations().map(animation => animation.finished))`);
			// The page scrolls during resize. Sample the layout after the panel handles that scroll.
			await evaluate(`(() => {
				window.resizeScroll = new Promise(resolve => {
					window.addEventListener('resize', () => {
						window.addEventListener('scroll', () => resolve(), { once: true });
						document.scrollingElement.scrollTop -= 40;
					}, { once: true });
				});
			})()`);
			await size(400, 500);
			await evaluate(`window.resizeScroll`);
			const gap = await evaluate(`(() => { const card = [...document.querySelectorAll('.agent')].at(-1).getBoundingClientRect(), details = document.querySelector('.details').getBoundingClientRect(); return [Math.round(details.top - card.bottom), Math.round(card.top - details.bottom)]; })()`);
			assert.ok(gap.some((each: number) => each === 8), JSON.stringify(gap));
		} finally {
			await size(400, 300);
			await frames();
		}
	});

	test('VIEW-32, VIEW-34: a view resize keeps open details open, placed again as wide as their card and on the side they opened on; a scroll the page makes as it fits the new size does not close them, and the person\'s scroll still does', async () => {
		const size = (width: number, height: number) => call('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 2, mobile: false });
		const frames = () => evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
		const seen = `(() => { const details = document.querySelector('.details'), card = document.querySelector('.agent.details-open'); return [!!card && !details.hidden, card && Math.round(details.getBoundingClientRect().width) === Math.round(card.getBoundingClientRect().width), Math.round(details.getBoundingClientRect().width)]; })()`;
		try {
			await deliver({ type: 'state', state: await evaluate(`stateOf(agents)`) });
			await evaluate(`document.querySelector('.agent .details-button').click()`);
			await frames();
			const [open, matched, wide] = await evaluate(seen);
			await size(260, 300);
			await frames();
			const [openNarrow, matchedNarrow, narrow] = await evaluate(seen);
			assert.deepStrictEqual([open, matched, openNarrow, matchedNarrow, narrow < wide], [true, true, true, true, true]);
			await evaluate(`document.querySelector('.agent .details-button').click()`);
			// Scrolled to the end, then the view grows: the list no longer reaches as far, and the page scrolls by itself
			await size(400, 300);
			await evaluate(`document.scrollingElement.scrollTop = document.scrollingElement.scrollHeight`);
			await frames();
			const before = await evaluate(`document.scrollingElement.scrollTop`);
			await evaluate(`[...document.querySelectorAll('.agent')].at(-1).querySelector('.details-button').click()`);
			await frames();
			await size(400, 500);
			await frames();
			const after = await evaluate(`document.scrollingElement.scrollTop`);
			const [stayed] = await evaluate(seen);
			assert.deepStrictEqual([after < before, stayed], [true, true]);
			// The person's own scroll closes them, as ever
			await evaluate(`document.scrollingElement.scrollTop = 0`);
			await frames();
			assert.strictEqual((await evaluate(seen))[0], false);
		} finally {
			await size(400, 300);
			await frames();
		}
	});

	test('VIEW-48: where the theme\'s quieter colour is its text colour, the panel\'s quieter words take the text colour at 75%; never in high contrast; details whose quieter colour reads below 4.5:1 take the text colour', async () => {
		const flat = async (style: string, kind = 'vscode-light') => {
			await evaluate(`document.body.className = '${kind}'; document.documentElement.style.cssText = '${style}';`);
			await evaluate('new Promise(resolve => setTimeout(resolve, 0))');
			return evaluate(`[document.body.classList.contains('flat-dim'), getComputedStyle(document.querySelector('.agent .title')).color]`);
		};
		const light = '--vscode-foreground:#3b3b3b;--vscode-descriptionForeground:#3b3b3b;--vscode-sideBar-background:#f8f8f8;--vscode-editorHoverWidget-background:#f8f8f8';
		const same = await flat(light);
		const own = await flat(light.replace('--vscode-descriptionForeground:#3b3b3b', '--vscode-descriptionForeground:#717171'));
		const contrast = await flat(light, 'vscode-high-contrast-light');
		assert.deepStrictEqual([same[0], own, contrast[0]], [true, [false, 'rgb(113, 113, 113)'], false]);
		assert.notStrictEqual(same[1], 'rgb(59, 59, 59)', 'the quieter words are quieter than the text');
		// A quieter colour too faint on the hover colour: the details' quieter words in the text colour
		await flat('--vscode-foreground:#333333;--vscode-descriptionForeground:#bbbbbb;--vscode-sideBar-background:#ffffff;--vscode-editorHoverWidget-background:#ffffff');
		const plain = await evaluate(`(() => { const card = document.querySelector('.agent'); card.querySelector('.details-button').click(); const details = document.querySelector('.details'); const seen = [details.classList.contains('plain-quiet'), getComputedStyle(details.querySelector('.details-more')).color]; card.querySelector('.details-button').click(); return seen; })()`);
		await evaluate(`document.body.className = ''; document.documentElement.style.cssText = '';`);
		assert.deepStrictEqual(plain[0], true);
	});

	test('VIEW-23: the single-line dot stays 6 px when the display rounds the ring to device pixels', async () => {
		await evaluate(`agents = [newCard(1, { selected: true }), newCard(2)]; redraw({ revision: 2, style: 'session' });`);
		for (const scale of [1, 1.25, 2]) {
			await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 300, deviceScaleFactor: scale, mobile: false });
			const dots = await evaluate(`[...document.querySelectorAll('.agent .dot')].map(dot => {
				const style = getComputedStyle(dot);
				const ring = parseFloat(style.borderTopWidth);
				const bounds = dot.getBoundingClientRect();
				return [bounds.width - 2 * ring, bounds.height - 2 * ring, Math.round(ring * devicePixelRatio)];
			})`);
			const expected = [6, 6, Math.round(scale)];
			assert.deepStrictEqual(dots, [expected, expected], `display scale ${scale}`);
		}
	});

	// Two shadows stacked the same size each smoothed their edge, and the side bar's under the row's showed through it at 125%: a light
	// rim round the dot of a card selected in blue (2026-11-03). The ring is the dot's own border, painted with it as one shape
	test('the dot\'s cut-out ring is the colour the row shows: a translucent hover or selection colour over the side bar, never over the avatar, painted as the dot\'s own border (VIEW-23)', async () => {
		await evaluate(`document.documentElement.style.cssText = '--vscode-charts-green:#00ff00;--vscode-sideBar-background:#202020;--vscode-list-activeSelectionBackground:rgba(0, 120, 255, 0.3)';`);
		const rings = await evaluate(`(() => { agents[0] = newCard(1, { selected: true }); redraw({ revision: 2 }); const cards = document.querySelectorAll('.agent'); return [cards[0], cards[1]].map(card => { const dot = card.querySelector('.dot'), style = getComputedStyle(dot); return [style.backgroundImage, style.backgroundClip, style.borderTopWidth, style.width, style.boxShadow, getComputedStyle(dot, '::after').backgroundImage.startsWith('linear-gradient')]; }); })()`);
		const layers = (row: string) => `linear-gradient(rgb(0, 255, 0), rgb(0, 255, 0)), linear-gradient(${row}, ${row}), linear-gradient(rgb(32, 32, 32), rgb(32, 32, 32))`;
		assert.deepStrictEqual(rings, [
			[layers('rgba(0, 120, 255, 0.3)'), 'padding-box, border-box, border-box', '2px', '14px', 'none', true],
			[layers('rgb(32, 32, 32)'), 'padding-box, border-box, border-box', '2px', '14px', 'none', true]
		]);
	});

	test('J05: green work breathes and a red error is still; idle, a blocker and unknown activity show no dot, each named in its card\'s label (VIEW-23)', async () => {
		await evaluate(`document.documentElement.style.cssText = '--vscode-charts-green:#00ff00;--vscode-descriptionForeground:#888888;--vscode-charts-yellow:#ffff00;--vscode-charts-red:#ff0000;--vscode-sideBar-background:#202020';`);
		const cards = await evaluate(`[newCard(1), newCard(2, { dot: 'none', stateText: 'Idle' }), newCard(3, { dot: 'none', stateText: 'Permission needed', line: 'Permission needed · Run tests?' }), newCard(4, { dot: 'none', stateText: 'State unavailable · check terminal', line: 'State unavailable · check terminal' }), newCard(5, { dot: 'error', stateText: 'Error · Process exited · code 2' })]`);
		await deliver({ type: 'state', state: { revision: 2, loading: false, cards, cardCount: 5, filter: 'workspace', hidden: 0 } });
		const seen = await evaluate(`(() => { return [...document.querySelectorAll('.agent')].map(card => { const dot = card.querySelector('.dot'), style = getComputedStyle(dot); const paint = style.backgroundImage.match(/rgba?\\([^)]+\\)/)?.[0] ?? style.backgroundColor; return [dot.className, style.display === 'none' ? 'hidden' : paint, getComputedStyle(dot, '::after').animationName, style.boxShadow.includes('inset')]; }); })()`);
		assert.deepStrictEqual(seen, [
			['dot working', 'rgb(0, 255, 0)', 'facade-breathe', false],
			['dot none', 'hidden', 'none', false],
			['dot none', 'hidden', 'none', false],
			['dot none', 'hidden', 'none', false],
			['dot error', 'rgb(255, 0, 0)', 'none', false]
		]);
		assert.deepStrictEqual(await evaluate('window.errors'), []);
	});

	test('a card has no unread dot, completed check, bold name or extra badge (VIEW-23)', async () => {
		assert.deepStrictEqual(await evaluate(`(() => { const cards = [...document.querySelectorAll('.agent')]; return [document.querySelectorAll('.unread-dot, .done-mark, .codicon-check, .item.unread, .item.attention, .badge').length, new Set(cards.map(card => getComputedStyle(card.querySelector('.name')).fontWeight)).size, getComputedStyle(cards[0].querySelector('.name')).fontWeight, cards[0].querySelector('.line.bottom').children.length]; })()`), [0, 1, '400', 1]);
	});

	test('CLI words in the card, accessible label and details are literal text, never HTML or command links (VIEW-64)', async () => {
		const text = '[Review](command:test.run) <a href="command:test.run">Review</a>';
		assert.deepStrictEqual(await evaluate(`(() => { agents = [newCard(1, { name: ${JSON.stringify(text)}, line: ${JSON.stringify(text)}, label: ${JSON.stringify(text)}, session: ${JSON.stringify(text)} })]; redraw({ revision: 2 }); const card = document.querySelector('.agent'); const name = card.querySelector('.name').textContent; card.querySelector('.details-button').click(); const links = document.querySelectorAll('a').length; card.querySelector('.details-button').click(); return [name === ${JSON.stringify(text)} || name.endsWith('…') && ${JSON.stringify(text)}.startsWith(name.slice(0, -1)), card.querySelector('.title').textContent, detailsOf(card).join('\\n').includes(${JSON.stringify(text)}), card.getAttribute('aria-label'), links]; })()`), [true, text, true, text, 0]);
	});

	test('working dots breathe without per-frame style recalculation, and both reduced-motion settings leave them still', async () => {
		// Give the isolated page real theme colors, and let its initial layout and compositor promotion settle.
		await evaluate(`document.documentElement.style.cssText = '--vscode-charts-green:#89d185;--vscode-sideBar-background:#252526';`);
		await call('Performance.enable');
		await wait(300);
		const metrics = async () => Object.fromEntries((await call('Performance.getMetrics')).result.metrics.map((each: { name: string; value: number }) => [each.name, each.value]));
		const before = await metrics();
		await wait(1_000);
		const after = await metrics();
		assert.ok(after.RecalcStyleCount - before.RecalcStyleCount < 10, `Working dots caused ${after.RecalcStyleCount - before.RecalcStyleCount} style recalculations in one second`);
		assert.strictEqual(await evaluate(`document.getAnimations().some(animation => animation.playState === 'running')`), true, 'working dots still breathe');
		await evaluate(`document.body.classList.add('vscode-reduce-motion')`);
		assert.strictEqual(await evaluate(`document.getAnimations().some(animation => animation.playState === 'running')`), false);
		await evaluate(`document.body.classList.remove('vscode-reduce-motion')`);
		await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] });
		assert.strictEqual(await evaluate(`document.getAnimations().some(animation => animation.playState === 'running')`), false);
		assert.strictEqual(await evaluate(`getComputedStyle(document.querySelector('.dot')).backgroundImage.match(/rgba?\\([^)]+\\)/)[0]`), 'rgb(137, 209, 133)');
	});

	test('VIEW-50: a new card opens in 200 ms, but not on the first draw, a change of filter or with reduced motion; a card that goes is removed at once, never animated out', async () => {
		const seen = await evaluate(`(() => {
			const first = document.querySelectorAll('.agent.opening').length;
			agents = [newCard(31), ...agents]; redraw({ revision: 2 });
			const opened = document.querySelector('.agent').classList.contains('opening') ? getComputedStyle(document.querySelector('.agent')).animationDuration : 'none';
			agents = agents.slice(2); redraw({ revision: 3 });
			const gone = [document.querySelectorAll('.agent').length, document.querySelectorAll('.closing').length, [...document.querySelectorAll('.agent .name')].some(name => name.textContent === 'Agent 1')];
			agents = [newCard(32), ...agents]; redraw({ revision: 4, filter: 'loc-1' });
			const filtered = document.querySelector('.agent').classList.contains('opening');
			// The same filter again: a new card opens as ever
			agents = [newCard(34), ...agents]; redraw({ revision: 5, filter: 'loc-1' });
			const sameFilter = document.querySelector('.agent').classList.contains('opening');
			document.body.classList.add('vscode-reduce-motion');
			agents = [newCard(33), ...agents]; redraw({ revision: 6, filter: 'loc-1' });
			return [first, opened, gone, filtered, sameFilter, document.querySelector('.agent').classList.contains('opening')];
		})()`);
		assert.deepStrictEqual(seen, [0, '0.2s', [29, 0, false], false, true, false]);
	});

	test('filtering preserves keyboard navigation and F2 targets the visible custom agent', async () => {
		const result = await evaluate(`(() => {
			document.querySelector('[data-run="run-1"]').focus();
			agents = [newCard(2, { avatar: { file: 'robot-teal-face.svg', eyes: 'robot-eyes.svg' } }), newCard(3)];
			redraw({ revision: 2, filter: 'filtered' });
			const stops = [...document.querySelectorAll('.agent')].filter(card => card.tabIndex === 0);
			stops[0].focus();
			window.posted = [];
			stops[0].dispatchEvent(new KeyboardEvent('keydown', { key: 'F2', bubbles: true, cancelable: true }));
			return [stops.map(card => card.dataset.run), stops[0].querySelector('.face img').getAttribute('src').split('/').pop(),
				window.posted.filter(message => message.type === 'act').map(({ what, target }) => [what, target])];
		})()`);
		assert.deepStrictEqual(result, [['run-2'], 'robot-teal-face.svg', [['rename', 'run-2']]]);
	});

	test('VIEW-12, VIEW-40: an agent without a name is said by its full reference when its state changes', async () => {
		await evaluate(`agents[0] = newCard(1, { name: '' }); redraw()`);
		await evaluate(`agents[0] = newCard(1, { name: '', dot: 'none', stateText: 'Idle' }); redraw()`);
		assert.strictEqual(await evaluate(`document.querySelector('[role="status"]').textContent`), 'a1@devbox: Idle');
	});

	test('VIEW-51: a card whose process ended, in view, fades as its row closes up from its own height where it was - the cards after it are not put before it - and then goes; one out of view goes at once', async () => {
		await evaluate(`agents.splice(4, 1); redraw({ exited: ['run-5'] })`);
		const during = await evaluate(`(() => { const children = [...document.querySelector('#list').children]; const closing = document.querySelector('.agent.closing'); return [closing?.dataset.run, children.indexOf(closing), children.length, closing?.style.getPropertyValue('--facade-closing-height'), closing?.getAttribute('aria-hidden'), closing?.tabIndex]; })()`);
		await becomes(`!document.querySelector('.agent.closing')`, 3_000);
		const after = await evaluate(`[document.querySelectorAll('.agent.closing').length, document.querySelectorAll('.agent').length]`);
		await evaluate(`agents.splice(-1, 1); redraw({ exited: ['run-30'] })`);
		const away = await evaluate(`[document.querySelectorAll('.agent.closing').length, document.querySelectorAll('.agent').length]`);
		assert.deepStrictEqual([during, after, away], [['run-5', 4, 30, '44px', 'true', -1], [0, 29], [0, 28]]);
	});

	test('a state change is said politely, once, in a live region; a repeated state says nothing new (VIEW-40)', async () => {
		const said = await evaluate(`(() => {
			const status = document.querySelector('[role=status]');
			agents[0] = newCard(1, { dot: 'none', stateText: 'Idle' }); agents[1] = newCard(2, { dot: 'error', stateText: 'Error · Process exited · code 2' }); redraw({ revision: 2 });
			const first = status.textContent;
			agents[0] = newCard(1, { dot: 'none', stateText: 'Idle', line: 'Another line' }); redraw({ revision: 3 });
			return [status.getAttribute('aria-live'), first, status.textContent];
		})()`);
		assert.deepStrictEqual(said, ['polite', 'Agent 1: Idle. Agent 2: Error · Process exited · code 2', 'Agent 1: Idle. Agent 2: Error · Process exited · code 2']);
	});

	test('VIEW-12, VIEW-14: a repeated name yields to its full marker and comes back whole as the panel widens', async () => {
		const seen = await evaluate(`(async () => {
			const long = 'Refactor the authentication middleware 👩🏽‍💻👩🏽‍💻👩🏽‍💻 Cafe\u0301 and everything around it';
			agents = [
				newCard(1, { name: long, nameTag: 'a1' }),
				newCard(2, { name: 'Ada', nameTag: 'a2', pinned: true }),
				newCard(3, { name: long, nameTag: 'a3', pinned: true }),
				newCard(4, { name: '' }),
				newCard(5, { name: 'Ada', pinned: true }),
				newCard(6, { name: 'Ada' }),
				newCard(7, { name: 'Ada Lovelace with a long display name', pinned: true, nameTag: 'a7@office', reference: 'a7@office' })
			];
			document.body.style.width = '260px';
			redraw({ revision: 3 });
			await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
			const read = () => [...document.querySelectorAll('.agent')].map(card => {
				const top = card.querySelector('.top').getBoundingClientRect(), name = card.querySelector('.name'), id = card.querySelector('.short-id:not([hidden])'), pin = card.querySelector('.pin, .pin-button');
				const nameBox = name.getBoundingClientRect(), idBox = id?.getBoundingClientRect();
				return { name: name.textContent, id: id?.textContent, idCut: !!id && id.scrollWidth > id.clientWidth, idGap: idBox && idBox.left - nameBox.right, hasPin: !!pin, end: top.right - (idBox ?? nameBox).right, text: card.textContent };
			});
			const narrow = read();
			const segment = text => [...new Intl.Segmenter(undefined, { granularity: 'grapheme' }).segment(text)].map(each => each.segment);
			const whole = [narrow[0], narrow[2]].every(row => segment(row.name.slice(0, -1)).every(part => segment(long).includes(part)));
			const hover = detailsOf(document.querySelector('.agent')).join('\\n'), label = document.querySelector('.agent').getAttribute('aria-label');
			document.body.style.width = '900px';
			await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
			const wide = read();
			document.body.style.width = '';
			return { narrow, whole, hover, wide, long, errors: window.errors };
		})()`);
		const [cut, short, cutPinned, empty, pinned, plain, longReference] = seen.narrow;
		assert.deepStrictEqual([seen.errors, seen.whole], [[], true]);
		assert.ok(seen.narrow.every((row: { text: string }) => !row.text.includes('project') && !row.text.includes('main')), 'no card says where it works');
		assert.ok(seen.hover.split('\n').includes('a1@devbox'), 'its details say who it is');
		// Reserve the complete ID, including the separator, before shortening the name (VIEW-14).
		assert.ok(cut.name.endsWith('…') && cut.id === '· a1' && !cut.idCut && cut.end >= -1 && cut.end < 40, JSON.stringify(cut));
		assert.ok(short.name === 'Ada' && short.id === '· a2' && !short.idCut && Math.abs(short.idGap - 4) <= 1 && short.end > 40 && short.hasPin, JSON.stringify(short));
		assert.ok(cutPinned.name.endsWith('…') && cutPinned.id === '· a3' && !cutPinned.idCut && cutPinned.hasPin && cutPinned.end >= 15, JSON.stringify(cutPinned));
		assert.deepStrictEqual([empty.name, empty.id], ['a4@devbox', undefined], 'an agent without a name shows its full reference alone, as a name');
		assert.ok(pinned.id === undefined && pinned.hasPin && pinned.end === plain.end, JSON.stringify(pinned));
		assert.ok(plain.id === undefined && plain.end > 40, 'an unpinned card reserves no Pin box');
		assert.ok(longReference.name.endsWith('…') && longReference.id === '· a7@office' && !longReference.idCut, JSON.stringify(longReference));
		assert.strictEqual(seen.wide[0].name, seen.long.replace(/\s+/g, ' '), 'widened, the original name comes back');
		assert.deepStrictEqual([seen.wide[0].id, seen.wide[6].idCut], ['· a1', false], 'the ID remains whole at both widths');
	});

	test('VIEW-58: a state the extension sends is drawn whichever of a card\'s fields it has - two cards of one name with distinct IDs among them; none is refused', async () => {
		// Every field a card can have: a field the host's cards gain that the page's check does not know fails here, as `repeated` did
		const every: { readonly [K in keyof Required<Card>]: Card[K] } = {
			project: { key: 'pinned', name: 'Pinned' }, tabIcon: undefined,
			pinned: true, pinnable: true, runId: 'run-1', selected: true, name: 'Ada', reference: 'a1@devbox', avatar: { file: 'avatar-claude.png' }, nameTag: 'a1',
			dot: 'attention', stateText: 'Action required', line: 'Action required: Check the terminal', session: 'Check the build', place: { icon: 'worktree', name: 'login-fix', context: 'shop' }, path: '/project',
			label: 'Ada, a1@devbox, Pinned, Claude Code, Action required, Action required: Check the terminal', startedAt: Date.now(),
			menu: { moveUp: false, moveDown: true } satisfies Required<Card['menu']>
		};
		const twin: Card = { ...every, project: { key: 'shop', name: 'shop' }, pinned: undefined, selected: false, runId: 'run-2', reference: 'a2@devbox', nameTag: 'a2', avatar: { file: 'robot-sky-face.svg', eyes: 'robot-eyes.svg' }, menu: { moveUp: true, moveDown: false } };
		const other: Card = { ...twin, project: { key: 'api', name: 'api' }, nameTag: undefined, pinnable: undefined, session: undefined, runId: 'run-3', name: '', reference: 'a3@gpu', dot: 'error' };
		await deliver({ type: 'state', state: { revision: 7, loading: false, cards: [every, twin, other], cardCount: 3, filter: 'workspace', hidden: 0, clockAt: Date.now() } });
		await evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
		assert.deepStrictEqual(await evaluate(`[window.errors, [...document.querySelectorAll('.agent')].map(card => [card.querySelector('.name').textContent, card.querySelector('.short-id')?.textContent ?? null, !!card.querySelector('.pin-button'), card.querySelector('.dot').className])]`),
			[[], [['Ada', '· a1', true, 'dot attention'], ['Ada', '· a2', true, 'dot attention'], ['a3@gpu', null, false, 'dot error']]]);
		assert.deepStrictEqual(await evaluate(`[...document.querySelectorAll('.agent')].map(card => JSON.parse(card.dataset.vscodeContext))`), [
			{ webviewSection: 'agent', run_id: 'run-1', webviewUnpin: true, webviewMoveDown: true, preventDefaultContextMenuItems: true },
			{ webviewSection: 'agent', run_id: 'run-2', webviewPin: true, webviewMoveUp: true, preventDefaultContextMenuItems: true },
			{ webviewSection: 'agent', run_id: 'run-3', webviewMoveUp: true, preventDefaultContextMenuItems: true }
		]);
		// VIEW-11, VIEW-41, VIEW-44: the same cards switch style and keep their projects and exact menu targets.
		await deliver({ type: 'state', state: { revision: 8, style: 'session', loading: false, cards: [
			{ ...every, avatar: undefined, tabIcon: '\uE002', name: 'iiiiiiiiiiiiiiiiiiii', nameTag: undefined }, twin, other
		], cardCount: 3, filter: 'workspace', hidden: 0 } });
		assert.deepStrictEqual(await evaluate(`(() => {
			const items = [...document.querySelectorAll('.agent')];
			const first = items[0];
			const heads = [...document.querySelectorAll('.project-heading')];
			const contexts = items.map(item => JSON.parse(item.dataset.vscodeContext));
			const shape = [first.offsetHeight, first.querySelector('.avatar').offsetWidth, first.offsetLeft,
				document.querySelectorAll('#list [tabindex="0"]').length, first.querySelector('.name').textContent,
				getComputedStyle(first.querySelector('.menu-button')).visibility, first.querySelector('.details-button').hidden,
				!first.querySelector('.pin, .pin-button'), first.querySelector('.tab-icon').textContent,
				first.querySelector('.more-icon').textContent, getComputedStyle(first.querySelector('.more-icon')).fontSize];
			heads[0].click();
			const collapsed = items.map(item => item.hidden);
			heads[0].click();
			return [shape, heads.map(h => h.textContent), collapsed, items.map(item => item.hidden),
				contexts.map(c => [c.run_id, !!c.webviewSession, !!c.webviewPin, !!c.webviewUnpin])];
		})()`), [[26, 16, 5, 1, 'iiiiiiiiiiiiiiiiiiii', 'hidden', true, true, '\uE002', '\uEA7C', '16px'], ['Pinned', 'shop', 'api'], [true, false, false], [false, false, false],
			[['run-1', true, false, true], ['run-2', true, true, false], ['run-3', true, false, false]]]);
	});

	test('VIEW-41, VIEW-44, VIEW-56: project headings use the row height, no margins and their own exact menu without toggling', async () => {
		const result = await evaluate(`(() => {
			agents = ['one', 'two', 'three'].map((key, i) => newCard(i + 1, { project: { key, name: key }, selected: i === 0 }));
			redraw({ revision: 2, style: 'session' });
			const headings = [...document.querySelectorAll('.project-heading')];
			const row = document.querySelector('.agent');
			row.focus();
			const geometry = [headings[0].offsetHeight, row.offsetHeight, row.offsetTop - headings[0].offsetTop,
				headings[1].offsetTop - row.offsetTop, getComputedStyle(row).outlineStyle];
			const heading = headings[0].getBoundingClientRect();
			const label = headings[0].querySelector('.project-name').getBoundingClientRect();
			const menu = headings[0].querySelector('.project-menu').getBoundingClientRect();
			const chevron = headings[0].querySelector('.project-chevron').getBoundingClientRect();
			const cardMenu = row.querySelector('.menu-button').getBoundingClientRect(), card = row.getBoundingClientRect();
			geometry.push(label.left - heading.left, heading.right - menu.right, menu.top - heading.top, heading.bottom - menu.bottom,
				chevron.width, chevron.left - label.right, chevron.top + chevron.height / 2 - heading.top,
				card.right - cardMenu.right, cardMenu.top - card.top, card.bottom - cardMenu.bottom);
			const opened = [];
			document.addEventListener('contextmenu', e => opened.push(JSON.parse(e.target.dataset.vscodeContext)));
			headings[0].querySelector('.project-menu').click();
			headings[1].dispatchEvent(new KeyboardEvent('keydown', { key: 'F10', shiftKey: true, bubbles: true }));
			headings[2].querySelector('.project-menu').click();
			return [geometry, headings.map(h => h.getAttribute('aria-expanded')),
				opened.map(c => [c.webviewSection, c.projectKey, c.webviewMoveUp, c.webviewMoveDown, !!c.run_id])];
		})()`);
		assert.deepStrictEqual(result, [[26, 26, 26, 26, 'none', 8, 3, 3, 3, 12, 4, 13.5, 3, 3, 3], ['true', 'true', 'true'], [
			['project', 'one', false, true, false], ['project', 'two', true, true, false], ['project', 'three', true, false, false]
		]]);
	});

	test('VIEW-33, VIEW-40, VIEW-41, VIEW-54: Pinned and projects share the same disclosure, with right arrows at rest only when folded', async () => {
		await evaluate(`agents = [
			newCard(1, { pinned: true, project: { key: 'pinned', name: 'Pinned' } }),
			newCard(2, { project: { key: 'shop', name: 'shop · devbox', path: '/home/shop' } })
		]; redraw({ revision: 2, style: 'session' });`);
		const move = async (x: number, y: number) => call('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y });
		await move(1, 1);
		const offsets = () => evaluate(`[...document.querySelectorAll('.project-heading')].map(h => {
			const arrow = h.querySelector('.project-chevron').getBoundingClientRect(), row = h.getBoundingClientRect();
			return (arrow.top + arrow.bottom - row.top - row.bottom) / 2;
		})`);
		const read = () => evaluate(`[...document.querySelectorAll('.project-heading')].map(h => {
			const arrow = h.querySelector('.project-chevron'), label = h.querySelector('.project-name');
			return [getComputedStyle(h).fontWeight, label.title, h.getAttribute('aria-expanded'), getComputedStyle(arrow).visibility,
				getComputedStyle(arrow).transform !== 'none', h.nextElementSibling.hidden, h.nextElementSibling.getAttribute('aria-level')];
		})`);
		const open = ['600', '', 'true', 'hidden', false, false, '2'];
		const shop = ['600', '/home/shop', 'true', 'hidden', false, false, '2'];
		assert.deepStrictEqual(await read(), [open, shop]);
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...await middleOf('.pinned-heading') });
		assert.deepStrictEqual(await read(), [[...open.slice(0, 3), 'visible', false, false, '2'], shop]);
		await evaluate("document.querySelector('.pinned-heading').click()");
		await move(1, 1);
		assert.deepStrictEqual(await read(), [['600', '', 'false', 'visible', true, true, '2'], shop]);
		assert.deepStrictEqual(await offsets(), [0.5, 0.5]);
		// VIEW-41: a real key switches Chromium from pointer to keyboard focus (:focus-visible).
		await evaluate("document.querySelector('.pinned-heading').focus()");
		assert.strictEqual(await evaluate("document.activeElement === document.querySelector('.pinned-heading')"), true);
		for (const type of ['keyDown', 'keyUp']) {
			await call('Input.dispatchKeyEvent', { type, key: 'ArrowRight', code: 'ArrowRight', windowsVirtualKeyCode: 39 });
		}
		assert.deepStrictEqual(await read(), [[...open.slice(0, 3), 'visible', false, false, '2'], shop]);
		assert.deepStrictEqual(await evaluate(`(() => {
			const heading = document.activeElement;
			const css = getComputedStyle(heading);
			const normal = css.outlineStyle;
			document.body.classList.add('vscode-high-contrast');
			document.body.style.setProperty('--vscode-contrastActiveBorder', '#ff00aa');
			return [normal, css.outlineColor, css.outlineOffset];
		})()`), ['solid', 'rgb(255, 0, 170)', '-1px']);
	});

	test('VIEW-11, VIEW-13, VIEW-14: Session fits 60% by width, preserves IDs on hover and restores names longer than 16 characters', async () => {
		const seen = await evaluate(`(async () => {
			const setWidth = async width => {
				document.body.style.width = width + 'px';
				await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
			};
			const original = 'authentication-middleware';
			agents = [
				newCard(1, { name: original, nameTag: 'a55' }),
				newCard(2, { name: 'Ada', nameTag: 'a2' }),
				newCard(3, { name: original, nameTag: 'a2@devbox', pinned: true }),
				newCard(4, { name: 'iiiiiiiiiiiiiiiiiiii' })
			];
			await setWidth(244);
			redraw({ revision: 3, style: 'session' });
			const read = () => [...document.querySelectorAll('.agent')].map(row => {
				const top = row.querySelector('.top'), id = row.querySelector('.short-id'), full = row.querySelector('.body');
				return [row.querySelector('.name').textContent, id?.textContent ?? '', !id || id.scrollWidth <= id.clientWidth,
					top.getBoundingClientRect().width / full.getBoundingClientRect().width];
			});
			const narrow = read();
			document.querySelector('.agent').dispatchEvent(new PointerEvent('pointerenter'));
			const hovered = read();
			await setWidth(720);
			const wide = read();
			document.body.style.width = '';
			return { narrow, hovered, wide, original };
		})()`);
		const { narrow, hovered, wide, original } = seen;
		assert.deepStrictEqual(narrow, hovered);
		assert.ok(narrow.every((r: [string, string, boolean, number]) => r[2] && r[3] <= 0.6), JSON.stringify(narrow));
		assert.ok(narrow[0][3] > 0.53 && narrow[0][0].endsWith('…') && narrow[2][0].endsWith('…'), JSON.stringify(narrow));
		assert.deepStrictEqual(narrow.map((r: string[]) => r[1]), ['· a55', '· a2', '· a2@devbox', '']);
		assert.strictEqual(narrow[1][0], 'Ada');
		assert.strictEqual(narrow[3][0], 'iiiiiiiiiiiiiiiiiiii');
		assert.deepStrictEqual([wide[0][0], wide[2][0]], [original, original]);
	});

	test('VIEW-14, VIEW-65: a qualified ID wider than the name area stays intact and scrolls horizontally within that card only', async () => {
		const marker = 'a2@a-machine-whose-name-is-longer-than-the-line';
		await evaluate(`document.body.style.width = '220px';
			agents = [newCard(1, { name: 'Stylus', pinned: true, nameTag: '${marker}' })];
			redraw({ revision: 3, style: 'session' });`);
		await frames();
		const point = await middleOf('.agent .short-id');
		await call('Input.dispatchMouseEvent', { type: 'mouseWheel', ...point, deltaX: 350, deltaY: 0 });
		await until(() => evaluate("document.querySelector('.agent .short-id').scrollLeft > 0"));
		assert.deepStrictEqual(await evaluate(`(() => {
			const ref = document.querySelector('.agent .short-id');
			return [ref.textContent, ref.scrollWidth > ref.clientWidth, document.scrollingElement.scrollLeft, document.scrollingElement.scrollTop];
		})()`), ['· ' + marker, true, 0, 0]);
		await evaluate("document.body.style.width = '850px'");
		await frames();
		assert.deepStrictEqual(await evaluate(`(() => {
			const ref = document.querySelector('.agent .short-id');
			return [document.querySelector('.agent .name').textContent, ref.scrollLeft, ref.scrollWidth <= ref.clientWidth];
		})()`), ['Stylus', 0, true]);
	});

	test('VIEW-13, VIEW-25: Session keeps the name and reference together in body type, while Contact retains its quieter reference', async () => {
		await evaluate(`document.documentElement.style.cssText = '--vscode-foreground:#cccccc;--vscode-descriptionForeground:#999999;--vscode-list-activeSelectionForeground:white';
			agents = [newCard(1, { name: 'Stylus', nameTag: 'a1' }), newCard(2, { name: 'Stylus', nameTag: 'a2', selected: true })];
			redraw({ revision: 2, style: 'session' });`);
		const read = () => evaluate(`[...document.querySelectorAll('.agent')].map(row => {
			const style = selector => getComputedStyle(row.querySelector(selector));
			const name = style('.name'), ref = style('.short-id');
			return [name.fontSize, ref.fontSize, name.fontWeight === ref.fontWeight, name.color === ref.color,
				ref.opacity, style('.title').fontSize, row.querySelector('.short-id').hidden];
		})`);
		assert.deepStrictEqual(await read(), Array(2).fill(['13px', '13px', true, true, '1', '12px', false]));
		await evaluate("redraw({ revision: 3, style: 'contact' })");
		assert.deepStrictEqual((await read())[0], ['13px', '12px', true, false, '1', '12px', false]);
	});

	test('VIEW-11, VIEW-44: a flat pinned row shares the menu slot without moving its summary', async () => {
		await evaluate(`agents = [newCard(1, { selected: true, pinned: true }), newCard(2)];
			redraw({ revision: 2, style: 'session' });`);
		const move = async (selector: string) => call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...await middleOf(selector) });
		const layout = () => evaluate(`[...document.querySelectorAll('.agent')].map(row => {
			const rect = selector => row.querySelector(selector).getBoundingClientRect();
			return [rect('.title').width, rect('.title').left, rect('.name').left, rect('.name').width,
				rect('.avatar').left, getComputedStyle(row.querySelector('.menu-button')).visibility];
		})`) as Promise<[number, number, number, number, number, string][]>;
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 1, y: 1 });
		const before = await layout();
		assert.deepStrictEqual(before.map(row => row[5]), ['hidden', 'hidden']);
		for (const i of [0, 1]) {
			await move('[data-run="run-' + (i + 1) + '"] .name');
			const expected = before.map(row => [...row]);
			expected[i][0] = before[i][0] - (i === 0 ? 0 : 23);
			assert.deepStrictEqual(await evaluate(`(() => {
				const first = document.querySelector('.agent'), mark = first.querySelector('.pin');
				return [!!first.querySelector('.pin-button'), getComputedStyle(mark).display !== 'none',
					document.querySelectorAll('.project-heading, .agent:not(.pinned) .pin').length];
			})()`), [false, i !== 0, 0]);
			expected[i][5] = 'visible';
			assert.deepStrictEqual(await layout(), expected);
		}
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 1, y: 1 });
		assert.deepStrictEqual(await layout(), before);
	});

	test('VIEW-13, VIEW-14: Pin and Unpin refit the same card, and adding or removing its ID refits the original name', async () => {
		const seen = await evaluate(`(async () => {
			document.body.style.width = '220px';
			agents = [newCard(1, { name: 'A name long enough to need most of the first line of its card' }), newCard(2, { name: 'Ada' })];
			redraw({ revision: 2 });
			const settle = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
			await settle();
			const read = () => [...document.querySelectorAll('.agent')].map(card => ({ name: card.querySelector('.name').textContent, pin: !!card.querySelector('.pin'), id: card.querySelector('.short-id:not([hidden])')?.textContent }));
			const before = read();
			agents = agents.map(card => ({ ...card, pinned: true })); redraw({ revision: 3 }); await settle();
			const pinned = read();
			agents = agents.map((card, i) => ({ ...card, nameTag: 'a' + (i + 1) })); redraw({ revision: 4 }); await settle();
			const both = read();
			agents = agents.map(card => ({ ...card, pinned: false, nameTag: undefined })); redraw({ revision: 5 }); await settle();
			document.body.style.width = '';
			return [before, pinned, both, read()];
		})()`);
		const [before, pinned, both, after] = seen as { name: string; pin: boolean; id?: string }[][];
		// Both IDs stay whole. Only a long name needs to shrink.
		assert.deepStrictEqual([before, pinned, both, after].map(cards => cards.map(card => [card.pin, card.id ?? null])),
			[[[false, null], [false, null]], [[true, null], [true, null]], [[true, '· a1'], [true, '· a2']], [[false, null], [false, null]]]);
		assert.ok(pinned[0].name.length < before[0].name.length && pinned[1].name === 'Ada', JSON.stringify(seen));
		assert.ok(both[0].name.endsWith('…') && both[0].name.length < pinned[0].name.length && both[1].name === 'Ada');
		assert.deepStrictEqual(after, before, 'Unpin returns all of the space to the name');
	});

	test('U13: first-line bounds survive narrow widths, theme changes and zoom scales', async function () {
		this.timeout(60_000);
		// Bundled VS Code theme values and their registered defaults. Scaling the CSS viewport and output together emulates editor zoom.
		const themes = [
			{ name: 'dark-modern', kind: 'vscode-dark', background: '#181818', foreground: '#cccccc', secondary: '#9d9d9d', green: '#89d185', yellow: '#cca700', red: '#f14c4c' },
			{ name: 'light-modern', kind: 'vscode-light', background: '#f8f8f8', foreground: '#3b3b3b', secondary: '#3b3b3b', green: '#388a34', yellow: '#bf8803', red: '#e51400' },
			{ name: 'hc-dark', kind: 'vscode-high-contrast', background: '#000000', foreground: '#ffffff', secondary: '#ffffffb3', green: '#89d185', yellow: '#ffd370', red: '#f48771' },
			{ name: 'hc-light', kind: 'vscode-high-contrast-light', background: '#ffffff', foreground: '#292929', secondary: '#292929b3', green: '#374e06', yellow: '#895503', red: '#b5200d' },
			{ name: 'solarized-light', kind: 'vscode-light', background: '#eee8d5', foreground: '#616161', secondary: '#717171', green: '#388a34', yellow: '#bf8803', red: '#e51400' }
		];
		const capture = process.env.FACADE_PANEL_CAPTURE;
		if (capture) { fs.mkdirSync(capture, { recursive: true }); }
		const root = path.resolve(__dirname, '../../..');
		const logo = `data:image/png;base64,${fs.readFileSync(path.join(root, 'media/agents/avatar-claude.png')).toString('base64')}`;
		for (const theme of themes) {
			await evaluate(`(() => {
				document.body.className = ${JSON.stringify(theme.kind)};
				const vars = ${JSON.stringify({ '--vscode-font-family': '-apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif', '--vscode-sideBar-background': theme.background, '--vscode-foreground': theme.foreground, '--vscode-descriptionForeground': theme.secondary, '--vscode-charts-green': theme.green, '--vscode-charts-yellow': theme.yellow, '--vscode-charts-red': theme.red })};
				for (const [key, value] of Object.entries(vars)) document.documentElement.style.setProperty(key, value);
				document.body.style.backgroundColor = ${JSON.stringify(theme.background)};
				agents = [
					newCard(1, { name: 'Ada', nameTag: 'a1', line: '✳ Improving the panel layout' }),
					newCard(2, { name: 'Moss', dot: 'none', stateText: 'Idle', line: 'Ready for input' }),
					newCard(3, { name: 'Luna', dot: 'none', stateText: 'Permission needed', line: 'Permission needed · Run tests?' }),
					newCard(4, { name: 'Nova', dot: 'error', stateText: 'Error · Connection lost', line: 'Connection lost' }),
					newCard(5, { name: 'Authentication middleware helper with a long name', nameTag: 'a5', pinned: true, line: 'OC | Update the login flow' }),
					newCard(6, { name: '小林 👩🏽‍💻', pinned: true, line: '正在调整工作区显示' })
				]; redraw({ revision: 3 });
				for (const img of document.querySelectorAll('.face img')) img.src = ${JSON.stringify(logo)};
			})()`);
			for (const width of [180, 260, 420, 720]) {
				for (const zoom of [-1, 0, 2]) {
					const factor = 1.2 ** zoom;
					await call('Emulation.setDeviceMetricsOverride', { width: Math.round(width / factor), height: Math.round(340 / factor), deviceScaleFactor: factor * 2, mobile: false });
					await evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
					const result = await evaluate(`(() => {
						const rows = [...document.querySelectorAll('.agent')].map(card => {
							const top = card.querySelector('.top').getBoundingClientRect();
							const parts = [card.querySelector('.name'), card.querySelector('.short-id:not([hidden])'), card.querySelector('.pin')].filter(Boolean).map(part => part.getBoundingClientRect());
							return { gaps: parts.slice(1).map((part, i) => part.left - parts[i].right), over: parts[parts.length - 1].right - top.right, hasPin: !!card.querySelector('.pin, .pin-button, .pin-icon') };
						});
						return { rows, overflow: document.documentElement.scrollWidth > window.innerWidth, errors: window.errors, colours: [...document.querySelectorAll('.dot')].slice(0, 4).map(dot => getComputedStyle(dot).display === 'none' ? 'none' : getComputedStyle(dot).backgroundImage.match(/rgba?\\([^)]+\\)/)[0]) };
					})()`);
					const context = `${theme.name}, ${width}px, zoom ${zoom}: ${JSON.stringify(result)}`;
					assert.ok(result.rows.every((row: { gaps: number[]; over: number; hasPin: boolean }) => row.gaps.every(gap => gap >= 3.5) && row.over <= (row.hasPin ? 3 : 1)), context);
					assert.deepStrictEqual(result.rows.map((row: { hasPin: boolean }) => row.hasPin), [false, false, false, false, true, true], context);
					assert.strictEqual(result.overflow, false, context);
					assert.deepStrictEqual(result.errors, [], context);
					// Work green and an error red, apart; idle and a blocker without a dot (VIEW-23)
					assert.deepStrictEqual([result.colours[1], result.colours[2], new Set([result.colours[0], result.colours[3], 'none']).size], ['none', 'none', 3], context);
					if (capture && zoom === 0 && (width === 260 || width === 420)) {
						const shot = await call('Page.captureScreenshot', { format: 'png' });
						fs.writeFileSync(path.join(capture, `${theme.name}-${width}.png`), Buffer.from(shot.result.data, 'base64'));
					}
				}
			}
		}
		if (capture) {
			fs.writeFileSync(path.join(capture, 'environment.json'), JSON.stringify({ browser: (await call('Browser.getVersion')).result, isolatedProfile: profile, widths: [180, 260, 420, 720], emulatedZoom: [-1, 0, 2], themes: themes.map(theme => theme.name) }, null, 2));
		}
	});

	test('VIEW-33: cards have no native tooltip, and with its buttons hidden a card is the card itself under the pointer, including its status dot', async () => {
		const seen = await evaluate(`(async () => {
			document.body.style.width = '300px';
			agents = [
				newCard(1, { selected: true }),
				newCard(2, { name: 'Refactor the authentication middleware', nameTag: 'a2', pinned: true, menu: { moveUp: false, moveDown: true } }),
				newCard(3, { pinnable: true, menu: { moveUp: true, moveDown: false } })
			];
			redraw({ revision: 3 });
			await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
			const under = new Set();
			for (const card of document.querySelectorAll('.agent')) {
				const box = card.getBoundingClientRect();
				for (let y = box.top + 1; y < box.bottom - 1; y += 3) {
					for (let x = box.left + 5; x < box.right - 5; x += 3) {
						const at = document.elementFromPoint(x, y);
						under.add(at === card ? 'card' : String(at.className?.baseVal ?? at.className) || at.tagName);
					}
				}
			}
			document.body.style.width = '';
			return [[...under].sort(), document.querySelectorAll('[title]').length];
		})()`);
		assert.deepStrictEqual(seen, [['card'], 0]);
	});

	test('VIEW-40, VIEW-41: in both layouts a flat list reveals folded cards and switching back restores the tree and its folds', async () => {
		for (const style of ['session', 'contact']) {
			const result = await evaluate(`(() => {
				const group = { key: 'repo-' + '${style}', name: 'repo' };
				const pin = { key: 'pinned', name: 'Pinned' };
				const render = grouped => {
					agents = [newCard(1, { pinned: true, project: grouped ? pin : undefined }),
						newCard(2, { selected: true, project: grouped ? group : undefined })];
					redraw({ style: '${style}' });
				};
				render(true);
				const row = document.querySelector('[data-run="run-2"]');
				const read = () => [document.querySelector('#list').role, document.querySelectorAll('.project-heading').length,
					row.getAttribute('role'), row.getAttribute('aria-level'), row.hidden, !!document.querySelector('.pinned .pin')];
				document.querySelector('.project-heading:not(.pinned-heading)').click();
				const before = read();
				render(false);
				const flat = read();
				render(true);
				return [before, flat, read(), row === document.querySelector('[data-run="run-2"]')];
			})()`);
			const tree = ['tree', 2, 'treeitem', '2', true, style === 'contact'];
			assert.deepStrictEqual(result, [tree, ['listbox', 0, 'option', null, false, true], tree, true]);
		}
	});

	test('VIEW-18, VIEW-21, VIEW-41, VIEW-44: Pinned stays first with only Stop All and vanishes after Unpin', async () => {
		for (const style of ['session', 'contact']) {
			const seen = await evaluate(`(() => {
				const project = { key: 'shop', name: 'shop' };
				const pinned = { key: 'pinned', name: 'Pinned' };
				agents = [newCard(1, { selected: true, pinned: true, project: pinned }), newCard(2, { project })];
				redraw({ style: '${style}', revision: 7 });
				const first = document.querySelector('.agent');
				first.dispatchEvent(new PointerEvent('pointerenter'));
				const group = document.querySelector('.project-heading:not(.pinned-heading)');
				const read = () => [...document.querySelectorAll('#list > :not(.closing)')].map(el => el.dataset.run ?? el.textContent);
				const heading = document.querySelector('.pinned-heading');
				let context;
				heading.addEventListener('contextmenu', e => { context = JSON.parse(e.target.dataset.vscodeContext); });
				heading.querySelector('.project-menu').click();
				const before = [read(), !!first.querySelector('.pin, .pin-button, .pin-icon'), !!JSON.parse(first.dataset.vscodeContext).webviewUnpin,
					!!JSON.parse(group.dataset.vscodeContext).webviewMoveUp, heading.getAttribute('aria-expanded'),
					context.webviewSection, context.projectKey, context.webviewMoveUp, context.webviewMoveDown];
				group.click();
				const folded = group.getAttribute('aria-expanded') === 'false';
				agents[0] = newCard(1, { selected: true, pinnable: true, project }); redraw({ style: '${style}', revision: 8 });
				return [before, read(), first === document.querySelector('.agent'), !!JSON.parse(first.dataset.vscodeContext).webviewPin,
					folded && !first.hidden && group.getAttribute('aria-expanded') === 'true', first.getAttribute('aria-level')];
			})()`);
			assert.deepStrictEqual(seen, [[['Pinned', 'run-1', 'shop', 'run-2'], style === 'contact', true, false, 'true', 'project', 'pinned', false, false], ['shop', 'run-1', 'run-2'], true, true, true, '2']);
		}
	});

	test('VIEW-21: the pointer on a pinned card puts its Pin button where its Pin was, whose click Unpins without opening the card', async () => {
		const seen = await evaluate(`(async () => {
			agents = [newCard(1, { pinned: true, menu: { moveUp: false, moveDown: true } }), newCard(2)];
			redraw({ revision: 2 });
			await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
			const mark = document.querySelector('.agent .pin svg').getBoundingClientRect();
			window.posted = [];
			return { x: mark.left + mark.width / 2, y: mark.top + mark.height / 2 };
		})()`);
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: seen.x, y: seen.y });
		const shown = await evaluate(`(() => {
			const card = document.querySelector('.agent'), icon = card.querySelector('.pin-button svg').getBoundingClientRect();
			return { mark: getComputedStyle(card.querySelector('.pin')).display, visible: getComputedStyle(card.querySelector('.actions')).visibility, under: document.elementFromPoint(${seen.x}, ${seen.y}).className, x: icon.left + icon.width / 2, y: icon.top + icon.height / 2 };
		})()`);
		for (const type of ['mousePressed', 'mouseReleased']) {
			await call('Input.dispatchMouseEvent', { type, x: seen.x, y: seen.y, button: 'left', clickCount: 1 });
		}
		const acted = await evaluate(`window.posted.filter(message => message.type === 'act').map(message => [message.what, message.target])`);
		assert.deepStrictEqual([shown.mark, shown.visible, shown.under, acted], ['none', 'visible', 'action pin-button', [['unpin', 'run-1']]]);
		assert.ok(Math.abs(shown.x - seen.x) <= 1 && Math.abs(shown.y - seen.y) <= 1, JSON.stringify([seen, shown]));
	});


	test('VIEW-21, VIEW-20: the Pin button Pins or Unpins its card, and shows only where it can; a button\'s press opens no card and never puts the focus on the button', async () => {
		const seen = await evaluate(`(async () => {
			agents = [newCard(1, { pinnable: true, menu: { moveUp: false, moveDown: true } }), newCard(2, { pinned: true, menu: { moveUp: true, moveDown: true } }), newCard(3)];
			redraw({ revision: 2 });
			await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
			window.posted = [];
			const cards = [...document.querySelectorAll('.agent')];
			const shown = cards.map(card => !!card.querySelector('.pin-button')), looks = cards.map(card => card.querySelector('.pin-button')?.dataset.look ?? null);
			cards[0].querySelector('.pin-button').click();
			cards[1].querySelector('.pin-button').click();
			const card = cards[2].getBoundingClientRect(), info = cards[2].querySelector('.details-button').getBoundingClientRect();
			return { shown, looks, card: { x: card.left + 40, y: card.top + 10 }, info: { x: info.left + info.width / 2, y: info.top + info.height / 2 }, focused: document.activeElement === document.body };
		})()`);
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: seen.card.x, y: seen.card.y });
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: seen.info.x, y: seen.info.y });
		for (const type of ['mousePressed', 'mouseReleased']) {
			await call('Input.dispatchMouseEvent', { type, x: seen.info.x, y: seen.info.y, button: 'left', clickCount: 1 });
		}
		const after = await evaluate(`[!document.activeElement.closest('.action'), window.posted.filter(message => message.type === 'act').map(message => [message.what, message.target]), !document.querySelector('.details').hidden]`);
		assert.deepStrictEqual([seen.shown, seen.looks, seen.focused], [[true, true, false], ['outline', 'filled', null], true]);
		assert.deepStrictEqual(after, [true, [['pin', 'run-1'], ['unpin', 'run-2']], true]);
	});


	test('VIEW-19: the pointer on a card shows its ⓘ, gear at the first line\'s end, its name giving them room, and they go with the pointer', async () => {
		const seen = await evaluate(`(async () => {
			document.body.style.width = '260px';
			agents = [newCard(1, { name: 'A name long enough to need most of the first line of its card', pinnable: true, menu: { moveUp: false, moveDown: true } }), newCard(2, { name: 'Short' }), newCard(3)];
			redraw({ revision: 2 });
			await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
			const [first, second] = [...document.querySelectorAll('.agent')].map(card => card.getBoundingClientRect());
			return { first: { x: first.left + 40, y: first.top + 10 }, second: { x: second.left + 40, y: second.top + 10 }, name: document.querySelector('.agent .name').textContent };
		})()`);
		const read = () => evaluate(`[...document.querySelectorAll('.agent')].slice(0, 2).map(card => {
			const buttons = [...card.querySelectorAll('.action')].filter(button => !button.hidden), boxes = buttons.map(button => button.getBoundingClientRect());
			const name = card.querySelector('.name').getBoundingClientRect(), box = card.getBoundingClientRect(), icon = buttons[0].querySelector('svg').getBoundingClientRect();
			return { visible: getComputedStyle(card.querySelector('.actions')).visibility, kinds: buttons.map(button => button.classList[1]), name: card.querySelector('.name').textContent, room: boxes[0].left - name.right,
				insets: [boxes[0].top - box.top, box.right - boxes[boxes.length - 1].right].map(Math.round), iconTop: Math.round(icon.top - box.top), sizes: boxes.map(each => [each.width, each.height]) };
		})`);
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: seen.first.x, y: seen.first.y });
		const over = await read();
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: seen.second.x, y: seen.second.y });
		const moved = await read();
		assert.deepStrictEqual([over[0].visible, over[0].kinds, over[1].visible, moved[0].visible, moved[1].visible, moved[1].kinds],
			['visible', ['details-button', 'menu-button', 'pin-button'], 'hidden', 'hidden', 'visible', ['details-button', 'menu-button']]);
		assert.ok(over[0].name.endsWith('…') && over[0].name.length < seen.name.length && over[0].room >= 3.5, JSON.stringify([seen, over[0]]));
		// As far from the card's top as from its right, the icons centered on the first line
		assert.deepStrictEqual([over[0].insets, over[0].iconTop, moved[1].insets], [[5, 5], 7, [5, 5]]);
		assert.ok(over[0].sizes.every(([width, height]: number[]) => width === 18 && height === 18), JSON.stringify(over[0].sizes));
		assert.strictEqual(moved[0].name, seen.name, 'the name takes its room back as the pointer goes');
	});

	test('VIEW-44: the gear opens its card\'s native menu under it, Shift+F10 and the menu key too, the card keeping its buttons while the editor shows it; a right click opens nothing', async () => {
		const seen = await evaluate(`(async () => {
			agents = [newCard(1, { menu: { moveUp: false, moveDown: true } }), newCard(2)];
			redraw({ revision: 2 });
			await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
			// A context menu event as the editor's webview takes it: the card it is on, where, and whether the page let it through
			window.menus = [];
			window.addEventListener('contextmenu', event => window.menus.push([event.target.closest?.('.agent')?.dataset.run ?? null, Math.round(event.clientX), Math.round(event.clientY), event.isTrusted, event.defaultPrevented]));
			window.posted = [];
			const [first, second] = [...document.querySelectorAll('.agent')].map(card => card.getBoundingClientRect());
			return { first: { x: first.left + 40, y: first.top + 10 }, second: { x: Math.round(second.left + 40), y: Math.round(second.top + 10) } };
		})()`);
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: seen.first.x, y: seen.first.y });
		const gear = await evaluate(`(() => { const box = document.querySelector('.agent .menu-button').getBoundingClientRect(); return { x: box.left + box.width / 2, y: box.top + box.height / 2, left: Math.round(box.left), bottom: Math.round(box.bottom) }; })()`);
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: gear.x, y: gear.y });
		for (const type of ['mousePressed', 'mouseReleased']) {
			await call('Input.dispatchMouseEvent', { type, x: gear.x, y: gear.y, button: 'left', clickCount: 1 });
		}
		const opened = await evaluate(`(() => { const card = document.querySelector('.agent'); return [card.classList.contains('menu-open'), card.querySelector('.menu-button').classList.contains('active'), window.posted.filter(message => message.type === 'act').length]; })()`);
		// The editor marks the page while its menu shows, and unmarks it as the menu closes
		const closed = await evaluate(`(async () => {
			document.body.classList.add('vscode-context-menu-visible');
			await new Promise(resolve => setTimeout(resolve, 0));
			document.body.classList.remove('vscode-context-menu-visible');
			await new Promise(resolve => setTimeout(resolve, 0));
			return document.querySelector('.agent').classList.contains('menu-open');
		})()`);
		for (const type of ['mousePressed', 'mouseReleased']) {
			await call('Input.dispatchMouseEvent', { type, x: seen.second.x, y: seen.second.y, button: 'right', clickCount: 1 });
		}
		const menus = await evaluate(`(() => {
			const card = document.querySelector('.agent');
			card.focus();
			card.dispatchEvent(new KeyboardEvent('keydown', { key: 'F10', shiftKey: true, bubbles: true, cancelable: true }));
			card.dispatchEvent(new KeyboardEvent('keydown', { key: 'ContextMenu', bubbles: true, cancelable: true }));
			return window.menus;
		})()`);
		assert.deepStrictEqual([opened, closed], [[true, true, 0], false]);
		assert.deepStrictEqual(menus, [
			['run-1', gear.left, gear.bottom, false, false],
			['run-2', seen.second.x, seen.second.y, true, true],
			['run-1', gear.left, gear.bottom, false, false],
			['run-1', gear.left, gear.bottom, false, false]
		]);
	});

	/**
	 * Two cards, the first's middle and gear, the second's middle and a place below them: the page as a card's menu tests take it. The
	 * editor marks the page as it shows the menu the page's own context menu event asks for, unless a test holds that back.
	 */
	const menuCards = () => evaluate(`(async () => {
		agents = [newCard(1), newCard(2)];
		redraw({ revision: 2 });
		await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
		window.marking = true;
		window.addEventListener('contextmenu', event => {
			if (!event.isTrusted && window.marking) {
				setTimeout(() => document.body.classList.add('vscode-context-menu-visible'), 0);
			}
		});
		const [card, last] = [...document.querySelectorAll('.agent')].map(each => each.getBoundingClientRect()), gear = document.querySelector('.agent .menu-button').getBoundingClientRect();
		return { card: { x: card.left + 40, y: card.top + 10 }, gear: { x: gear.left + gear.width / 2, y: gear.top + gear.height / 2 }, second: { x: last.left + 40, y: last.top + 10 }, below: { x: card.left + 40, y: last.bottom + 60 } };
	})()`);
	/** The pointer's move out of the page: the leave a page hears as the pointer moves on the menu the editor draws over it. */
	const away = async () => {
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: -1, y: -1 });
		await wait(30);
	};
	/** Shift+F10 on the first card, which opens its menu. */
	const keysOpen = `(() => { const card = document.querySelector('.agent'); card.focus(); card.dispatchEvent(new KeyboardEvent('keydown', { key: 'F10', shiftKey: true, bubbles: true, cancelable: true })); })()`;

	test('VIEW-46: the editor\'s menu over the page takes the pointer from it; the click on the card that closes the menu leaves the card as under the pointer - its buttons and hover colour - until the page sees the pointer again', async () => {
		const seen = await menuCards();
		await evaluate(`document.documentElement.style.setProperty('--vscode-list-hoverBackground', 'rgb(1, 2, 3)')`);
		const read = `(() => { const card = document.querySelector('.agent'); return [getComputedStyle(card.querySelector('.actions')).visibility, getComputedStyle(card).backgroundColor, card.querySelector('.menu-button').classList.contains('active')]; })()`;
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...seen.card });
		await pressAt(seen.gear);
		// The pointer moves on the menu, which the editor draws in its window over the page where its menus are not native
		await away();
		const shown = await evaluate(read);
		// The press on the card closes the menu, the editor unmarking the page, before anything of the pointer reaches the page
		const closed = await evaluate(`(async () => { document.body.classList.remove('vscode-context-menu-visible'); await new Promise(resolve => setTimeout(resolve, 0)); return ${read}; })()`);
		// Its release does, on the card
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...seen.card });
		await wait(30);
		const back = await evaluate(read);
		assert.deepStrictEqual([shown, closed, back], [['visible', 'rgb(1, 2, 3)', true], ['visible', 'rgb(1, 2, 3)', false], ['visible', 'rgb(1, 2, 3)', false]]);
	});

	test('VIEW-46, VIEW-49: a menu the keys open on one card while the pointer rests on another leaves that one as under the pointer once the menu closes - in high contrast its dashed edge - and while a menu opened again before the page hears of the pointer shows', async () => {
		const seen = await menuCards();
		await evaluate(`document.body.classList.add('vscode-high-contrast'); document.documentElement.style.setProperty('--vscode-contrastActiveBorder', 'rgb(4, 5, 6)')`);
		const read = `(() => { const card = document.querySelectorAll('.agent')[1]; return [getComputedStyle(card.querySelector('.actions')).visibility, getComputedStyle(card).outlineStyle]; })()`;
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...seen.second });
		await wait(30);
		const over = await evaluate(read);
		await evaluate(keysOpen);
		await wait(30);
		await away();
		const shown = await evaluate(read);
		const closed = await evaluate(`(async () => { document.body.classList.remove('vscode-context-menu-visible'); await new Promise(resolve => setTimeout(resolve, 0)); return ${read}; })()`);
		// Opened again at once by the keys, the editor showing it only after the second the closed one left the card has passed
		const again = await evaluate(`(async () => {
			window.marking = false;
			${keysOpen};
			await new Promise(resolve => setTimeout(resolve, 1300));
			const showing = ${read};
			document.body.classList.add('vscode-context-menu-visible');
			await new Promise(resolve => setTimeout(resolve, 0));
			document.body.classList.remove('vscode-context-menu-visible');
			await new Promise(resolve => setTimeout(resolve, 0));
			return [showing, ${read}];
		})()`);
		// The menu not yet shown, nothing keeps the dashed edge from the card under the pointer
		assert.deepStrictEqual([over, shown, closed, ...again], [['visible', 'dashed'], ['visible', 'none'], ['visible', 'dashed'], ['visible', 'dashed'], ['visible', 'dashed']]);
	});

	test('VIEW-46: a card going while its menu shows leaves the pointer the menu\'s: the card under the pointer stays as it was until the editor closes the menu, whether the pointer moved before the card went or after', async () => {
		const seen = await menuCards();
		const buttons = `getComputedStyle(document.querySelector('.agent .actions')).visibility`;
		// The menu of the second card, the pointer resting on the first, which stays where it is as the second goes
		const openSecond = `(() => { const card = document.querySelectorAll('.agent')[1]; card.focus(); card.dispatchEvent(new KeyboardEvent('keydown', { key: 'F10', shiftKey: true, bubbles: true, cancelable: true })); })()`;
		const closeLater = `(async () => {
			await new Promise(resolve => setTimeout(resolve, 1300));
			const showing = ${buttons};
			document.body.classList.remove('vscode-context-menu-visible');
			await new Promise(resolve => setTimeout(resolve, 0));
			return [document.querySelectorAll('.agent').length, showing, ${buttons}];
		})()`;
		const phases = [];
		for (const movedFirst of [true, false]) {
			await evaluate(`agents = [newCard(1), newCard(2)]; redraw({ revision: ${movedFirst ? 3 : 5} })`);
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...seen.card });
			await wait(30);
			await evaluate(openSecond);
			await wait(30);
			if (movedFirst) {
				await away();
			}
			await evaluate(`agents = [agents[0]]; redraw({ revision: ${movedFirst ? 4 : 6} })`);
			if (!movedFirst) {
				await away();
			}
			phases.push(await evaluate(closeLater));
		}
		assert.deepStrictEqual(phases, [[1, 'visible', 'visible'], [1, 'visible', 'visible']]);
	});

	test('VIEW-46: a menu the editor shows only after the page took it for one never shown has the pointer all the same: the card under the pointer stays as it was until that menu closes', async () => {
		const seen = await menuCards();
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...seen.second });
		await wait(30);
		await evaluate(`window.marking = false; ${keysOpen}`);
		await wait(30);
		await away();
		const late = await evaluate(`(async () => {
			const buttons = () => getComputedStyle(document.querySelectorAll('.agent')[1].querySelector('.actions')).visibility;
			const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
			// Past the page's second for the editor to show the menu, which then shows at last
			await sleep(1100);
			document.body.classList.add('vscode-context-menu-visible');
			// Past the second the page would have waited for the pointer had the menu not shown
			await sleep(1200);
			const showing = buttons();
			document.body.classList.remove('vscode-context-menu-visible');
			await sleep(0);
			return [showing, buttons()];
		})()`);
		assert.deepStrictEqual(late, ['visible', 'visible']);
	});

	test('VIEW-46: a menu opened again, which the editor shows late, is no menu the editor never showed to the check of the one before it', async () => {
		await menuCards();
		const marks = await evaluate(`(async () => {
			const card = document.querySelector('.agent');
			const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
			${keysOpen};
			await sleep(300);
			// Esc closes it
			document.body.classList.remove('vscode-context-menu-visible');
			await sleep(300);
			// Opened again, the editor showing this one only after the first's second has passed
			window.marking = false;
			${keysOpen};
			await sleep(550);
			const kept = card.classList.contains('menu-open');
			document.body.classList.add('vscode-context-menu-visible');
			await sleep(0);
			const shown = card.classList.contains('menu-open');
			document.body.classList.remove('vscode-context-menu-visible');
			await sleep(0);
			return [kept, shown, card.classList.contains('menu-open')];
		})()`);
		assert.deepStrictEqual(marks, [true, true, false]);
	});

	test('VIEW-46: once the editor\'s menu closes, the card it took the pointer from loses its buttons where the page sees the pointer off it, or a second on where it sees nothing of it; a card whose pointer the menu never took keeps them', async () => {
		const seen = await menuCards();
		const buttons = `getComputedStyle(document.querySelector('.agent .actions')).visibility`;
		const open = async () => {
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...seen.card });
			await pressAt(seen.gear);
		};
		const close = () => evaluate(`(async () => { document.body.classList.remove('vscode-context-menu-visible'); await new Promise(resolve => setTimeout(resolve, 0)); return ${buttons}; })()`);
		// Closed by a press below the cards, whose release the page sees there
		await open();
		await away();
		const kept = await close();
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...seen.below });
		await wait(30);
		const below = await evaluate(buttons);
		// Closed by a press outside the view: the page sees nothing more. Kept as long as a click's release can take to reach a busy
		// window's page, then gone
		await open();
		await away();
		const timed = await evaluate(`(async () => {
			document.body.classList.remove('vscode-context-menu-visible');
			const closedAt = performance.now();
			await new Promise(resolve => setTimeout(resolve, 300));
			const later = ${buttons};
			while (${buttons} === 'visible' && performance.now() - closedAt < 4000) {
				await new Promise(resolve => setTimeout(resolve, 20));
			}
			return [later, ${buttons}, performance.now() - closedAt];
		})()`);
		// The pointer stays on the page while the menu shows - a native menu, as macOS's, takes nothing from the page: the card keeps its
		// buttons as long as the pointer rests on it
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...seen.card });
		await wait(30);
		await evaluate(keysOpen);
		await wait(30);
		const stayed = await evaluate(`(async () => {
			document.body.classList.remove('vscode-context-menu-visible');
			await new Promise(resolve => setTimeout(resolve, 1500));
			return ${buttons};
		})()`);
		assert.deepStrictEqual([kept, below, timed[0], timed[1], stayed], ['visible', 'hidden', 'visible', 'hidden', 'visible']);
		assert.ok(timed[2] < 4000, `gone ${Math.round(timed[2])} ms after the menu closed`);
	});

	test('VIEW-32, VIEW-34: the ⓘ opens its card\'s details under it, as wide as it, their arrow at the ⓘ, fading in as they slide 10 px down over 400 ms; Esc, a press elsewhere, the ⓘ again and the card going close them at once; the same words again keep their rows and a selection in them', async () => {
		const seen = await evaluate(`(async () => {
			const frames = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
			agents = [newCard(1, { pinned: true, menu: { moveUp: false, moveDown: true }, session: 'Fix the login' }), newCard(2), newCard(3)];
			redraw({ revision: 2 });
			await frames();
			const card = document.querySelector('.agent'), info = card.querySelector('.details-button'), details = document.querySelector('.details');
			// Closed as the person asked: gone at once, out of the accessibility tree
			const closed = () => details.hidden && !details.classList.contains('open') && details.getAttribute('aria-hidden') === 'true';
			info.click();
			const entering = [getComputedStyle(details).opacity, getComputedStyle(details).translate];
			await frames();
			const style = getComputedStyle(details);
			const motion = [style.transitionProperty, style.transitionDuration];
			// Await the transitions themselves: CI can delay a rendering frame beyond a wall-clock sleep.
			await Promise.all(details.getAnimations().map(animation => animation.finished));
			motion.push(style.opacity, style.translate);
			const box = card.getBoundingClientRect(), shown = details.getBoundingClientRect(), arrow = details.querySelector('.details-arrow').getBoundingClientRect(), button = info.getBoundingClientRect();
			const open = { role: details.getAttribute('role'), named: wordsOf(document.getElementById(details.getAttribute('aria-labelledby')).parentElement), ariaHidden: details.getAttribute('aria-hidden'), shown: details.classList.contains('open'),
				below: shown.top >= box.bottom, width: Math.round(shown.width) === Math.round(box.width), left: Math.round(shown.left) === Math.round(box.left), arrowAtInfo: Math.abs(arrow.left + arrow.width / 2 - (button.left + button.width / 2)) <= 2,
				rows: details.querySelectorAll('.details-fact').length, extras: details.querySelectorAll('.face, .details-note, .details-head, .details-group').length,
				buttons: card.querySelector('.actions').getAttribute('aria-hidden'), visible: getComputedStyle(card.querySelector('.actions')).visibility, pressed: info.classList.contains('active') };
			const first = details.querySelector('.details-fact');
			getSelection().selectAllChildren(details.querySelector('.details-scroll'));
			redraw({ revision: 3 });
			const kept = details.querySelector('.details-fact') === first && getSelection().toString().includes('Fix the login');
			getSelection().removeAllRanges();
			card.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
			const escaped = closed();
			info.click();
			document.querySelectorAll('.agent')[2].dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
			const pressed = closed();
			info.click(); info.click();
			const again = closed();
			info.click();
			agents = agents.slice(1); redraw({ revision: 4 });
			const gone = closed();
			return { entering, motion, open, kept, closed: [escaped, pressed, again, gone], acts: window.posted.filter(message => message.type === 'act').length, errors: window.errors };
		})()`);
		assert.deepStrictEqual([seen.entering, seen.motion], [['0', '0px -10px'], ['opacity, translate', '0.4s, 0.4s', '1', 'none']]);
		assert.deepStrictEqual(seen.open, { role: 'dialog', named: 'a1@devbox', ariaHidden: null, shown: true, below: true, width: true, left: true, arrowAtInfo: true, rows: 4, extras: 0, buttons: 'true', visible: 'visible', pressed: true });
		assert.deepStrictEqual([seen.kept, seen.closed, seen.acts, seen.errors], [true, [true, true, true, true], 0, []]);
	});

	test('VIEW-37: Show Agent Details opens a card\'s details with the focus in them; the scroll keys scroll them alone, Esc takes the focus back to the card, and the focus leaving them closes them', async () => {
		// Focus events as a focused window has them, in a view too short for the details' four lines: they scroll within themselves
		await call('Emulation.setFocusEmulationEnabled', { enabled: true });
		await call('Emulation.setDeviceMetricsOverride', { width: 300, height: 110, deviceScaleFactor: 2, mobile: false });
		const seen = await evaluate(`(async () => {
			const frames = (count = 3) => new Promise(resolve => { const next = left => left ? requestAnimationFrame(() => next(left - 1)) : resolve(); next(count); });
			const long = Array.from({ length: 120 }, (_, i) => 'word' + i).join(' ');
			agents = [newCard(1), newCard(2, { session: long }), newCard(3)];
			redraw({ revision: 2 });
			await frames();
			const details = document.querySelector('.details'), scroll = details.querySelector('.details-scroll'), [, second, third] = document.querySelectorAll('.agent');
			window.dispatchEvent(new MessageEvent('message', { data: { page: panel.page, type: 'details', run: 'run-2' } }));
			await frames();
			const opened = [document.activeElement === scroll, scroll.tabIndex, second.classList.contains('details-open'), scroll.scrollHeight > scroll.clientHeight];
			const listTop = (document.scrollingElement ?? document.documentElement).scrollTop;
			scroll.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }));
			const scrolled = [scroll.scrollTop > 0, (document.scrollingElement ?? document.documentElement).scrollTop === listTop, details.classList.contains('open')];
			scroll.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
			const escaped = [document.activeElement === second, details.getAttribute('aria-hidden')];
			window.dispatchEvent(new MessageEvent('message', { data: { page: panel.page, type: 'details', run: 'run-2' } }));
			await frames();
			third.focus();
			const left = [document.activeElement === third, details.getAttribute('aria-hidden'), details.hidden];
			return { opened, scrolled, escaped, left, errors: window.errors };
		})()`);
		assert.deepStrictEqual(seen, { opened: [true, 0, true, true], scrolled: [true, true, true], escaped: [true, 'true'], left: [true, 'true', true], errors: [] });
	});

	test('VIEW-21, VIEW-20: menus reflect exact Pin capabilities and a details press never opens a card or takes focus', async () => {
		const seen = await evaluate(`(async () => {
			agents = [newCard(1, { pinnable: true, menu: { moveUp: false, moveDown: true } }), newCard(2, { pinned: true, menu: { moveUp: true, moveDown: true } }), newCard(3)];
			redraw({ revision: 2 });
			await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
			window.posted = [];
			const cards = [...document.querySelectorAll('.agent')];
			const shown = cards.map(card => !!JSON.parse(card.dataset.vscodeContext).webviewPin);
			const looks = cards.map(card => !!JSON.parse(card.dataset.vscodeContext).webviewUnpin);
			const card = cards[2].getBoundingClientRect(), info = cards[2].querySelector('.details-button').getBoundingClientRect();
			return { shown, looks, card: { x: card.left + 40, y: card.top + 10 }, info: { x: info.left + info.width / 2, y: info.top + info.height / 2 }, focused: document.activeElement === document.body };
		})()`);
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: seen.card.x, y: seen.card.y });
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: seen.info.x, y: seen.info.y });
		for (const type of ['mousePressed', 'mouseReleased']) {
			await call('Input.dispatchMouseEvent', { type, x: seen.info.x, y: seen.info.y, button: 'left', clickCount: 1 });
		}
		const after = await evaluate(`[!document.activeElement.closest('.action'), window.posted.filter(message => message.type === 'act').map(message => [message.what, message.target]), !document.querySelector('.details').hidden]`);
		assert.deepStrictEqual([seen.shown, seen.looks, seen.focused], [[true, false, false], [false, true, false], true]);
		assert.deepStrictEqual(after, [true, [], true]);
	});

	test('VIEW-45: outside a card there is no menu at all - the webview\'s default Cut/Copy/Paste included - below the last card too', async () => {
		// The context VS Code's webview gives a right click: each marked element's from the one clicked up, the nearest winning
		const contextAt = `(element => { let context = {}; for (let at = element; (at = at && at.closest('[data-vscode-context]')); at = at.parentElement) { context = { ...JSON.parse(at.dataset.vscodeContext), ...context }; } return context; })`;
		// Below the last card in VS Code the click lands on the page's root, which the body does not reach down to
		const at = await evaluate(`(() => { agents = [newCard(1)]; redraw({}); return [document.documentElement, document.elementFromPoint(5, innerHeight - 5), document.getElementById('empty')].map(${contextAt}); })()`);
		assert.deepStrictEqual(at, [{ preventDefaultContextMenuItems: true }, { preventDefaultContextMenuItems: true }, { preventDefaultContextMenuItems: true }]);
	});

	test('VIEW-44: a card\'s menu carries its exact run and the action context for its implementation', async () => {
		assert.deepStrictEqual(await evaluate(`(() => { agents[0] = newCard(1, { menu: { moveUp: false, moveDown: true } }); agents[1] = newCard(2, { pinnable: true, menu: { moveUp: true, moveDown: false } }); agents[2] = newCard(3, { pinned: true, menu: { moveUp: false, moveDown: false } }); redraw({ revision: 7 }); return [...document.querySelectorAll('.agent')].slice(0, 4).map(card => JSON.parse(card.dataset.vscodeContext)); })()`), [
			{ webviewSection: 'agent', run_id: 'run-1', webviewMoveDown: true, preventDefaultContextMenuItems: true },
			{ webviewSection: 'agent', run_id: 'run-2', webviewPin: true, webviewMoveUp: true, preventDefaultContextMenuItems: true },
			{ webviewSection: 'agent', run_id: 'run-3', webviewUnpin: true, preventDefaultContextMenuItems: true },
			{ webviewSection: 'agent', run_id: 'run-4', preventDefaultContextMenuItems: true }
		]);
		assert.deepStrictEqual(await evaluate(`(() => {
			agents = [
				newCard(1, { runId: 'local/a1', pinnable: true, menu: { moveUp: false, moveDown: false } }),
				newCard(2, { runId: 'remote/a1', pinned: true, menu: { moveUp: false, moveDown: false } }),
				newCard(3, { runId: 'remote/a2', menu: { moveUp: false, moveDown: false } })
			];
			redraw({ revision: 8 });
			return [...document.querySelectorAll('.agent')].filter(card => !card.classList.contains('closing')).map(card =>
				[JSON.parse(card.dataset.vscodeContext), !!card.querySelector('.pin-button'), Boolean(card.querySelector('.pin'))]);
		})()`), [
			[{ webviewSection: 'agent', run_id: 'local/a1', webviewPin: true, preventDefaultContextMenuItems: true }, true, false],
			[{ webviewSection: 'agent', run_id: 'remote/a1', webviewUnpin: true, preventDefaultContextMenuItems: true }, true, true],
			[{ webviewSection: 'agent', run_id: 'remote/a2', preventDefaultContextMenuItems: true }, false, false]
		]);
	});

	test('VIEW-56: the card a context menu is open on gets no frame', async () => {
		const seen = await evaluate(`(() => {
			document.documentElement.style.setProperty('--vscode-focusBorder', '#0078d4');
			agents = [newCard(1), newCard(2)]; redraw({ revision: 2 });
			const [card] = document.querySelectorAll('.agent');
			card.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, button: 2 }));
			document.body.classList.add('vscode-context-menu-visible');
			const framed = getComputedStyle(card).outlineStyle;
			document.body.classList.remove('vscode-context-menu-visible');
			document.documentElement.style.removeProperty('--vscode-focusBorder');
			return framed;
		})()`);
		assert.strictEqual(seen, 'none');
	});

	test('VIEW-41, VIEW-43: a new card goes last; the one the person started, selected, scrolls into view once it has opened, and an agent\'s leaves the list where it is', async () => {
		const seen = await evaluate(`(async () => {
			const root = document.scrollingElement ?? document.documentElement;
			agents = Array.from({ length: 30 }, (_, i) => newCard(i + 1)); redraw({ revision: 2 });
			root.scrollTop = 0;
			// An agent's start, which selects nothing
			agents = [...agents, newCard(31)]; redraw({ revision: 3 });
			await new Promise(resolve => setTimeout(resolve, 500));
			const stayed = root.scrollTop;
			// The person's start, selected
			agents = [...agents, newCard(32, { selected: true })]; redraw({ revision: 4 });
			await new Promise(resolve => setTimeout(resolve, 500));
			const box = document.querySelector('[data-run="run-32"]').getBoundingClientRect();
			const shown = box.top >= 0 && box.bottom <= innerHeight + 1;
			const last = [...document.querySelectorAll('.agent')].at(-1).dataset.run;
			agents = Array.from({ length: 30 }, (_, i) => newCard(i + 1)); redraw({ revision: 5 });
			return [stayed, shown, last];
		})()`);
		assert.deepStrictEqual(seen, [0, true, 'run-32']);
	});

	test('U02: a click posts the page\'s generation, an action ID no other page has and the card\'s run - no expected revision; a failed open gives the highlight back to the selected card', async () => {
		const first = await evaluate(`(() => { agents[0] = newCard(1, { selected: true }); redraw({ revision: 3 }); window.posted = []; const cards = document.querySelectorAll('.agent'); cards[2].click(); const moved = [cards[0].classList.contains('selected'), cards[2].classList.contains('selected')]; cards[4].click(); return { page: panel.page, posted: window.posted, moved }; })()`);
		await deliver({ type: 'outcome', action: `${first.page}-1`, ok: false, reason: 'gone' });
		const restored = await evaluate(`[...document.querySelectorAll('.agent')].map((card, i) => card.classList.contains('selected') ? i : -1).filter(i => i >= 0)`);
		await load();
		const second = await evaluate(`(() => { window.posted = []; document.querySelectorAll('.agent')[2].click(); return panel.page; })()`);
		assert.match(first.page, /^[0-9a-f]{32}$/);
		assert.notStrictEqual(first.page, second);
		assert.deepStrictEqual([first.moved, first.posted, restored], [[false, true], [
			{ type: 'act', action: `${first.page}-1`, what: 'open', target: 'run-3', page: first.page },
			{ type: 'act', action: `${first.page}-2`, what: 'open', target: 'run-5', page: first.page }
		], [0]]);
	});

	test('the Facade Framework cards, revision and pending open belong to the current page and exact action ID (VIEW-59)', async () => {
		const older = await evaluate('panel.page');
		await load();
		const current = await evaluate('panel.page');
		assert.notStrictEqual(current, older);
		const frame = await evaluate(`stateOf([
			newCard(1, { runId: 'workstation/a1', name: 'Gauge', reference: 'a1@workstation', selected: true }),
			newCard(2, { runId: 'devbox/a1', name: 'Gauge', reference: 'a1@devbox' })
		], { revision: 42 })`);
		const rendered = () => evaluate(`[panel.revision(), [...document.querySelectorAll('.agent')].map(card => card.dataset.run),
			[...document.querySelectorAll('.agent.selected')].map(card => card.dataset.run)]`);
		const cards = ['workstation/a1', 'devbox/a1'];
		await deliver({ type: 'state', state: frame });
		assert.deepStrictEqual(await rendered(), [42, cards, ['workstation/a1']]);
		await deliver({ type: 'state', page: older, state: { ...frame, revision: 99, cards: [], cardCount: 0 } });
		assert.deepStrictEqual(await rendered(), [42, cards, ['workstation/a1']]);

		const posted = await evaluate(`(() => {
			window.posted = [];
			document.querySelector('[data-run="devbox/a1"]').click();
			return window.posted;
		})()`);
		assert.deepStrictEqual(posted, [{ type: 'act', what: 'open', page: current, action: current + '-1', target: 'devbox/a1' }]);
		const action = posted[0].action;
		assert.deepStrictEqual(await rendered(), [42, cards, ['devbox/a1']]);
		await deliver({ type: 'outcome', page: older, action, ok: false, reason: 'gone' });
		await deliver({ type: 'outcome', action: current + '-999', ok: false, reason: 'failed' });
		assert.deepStrictEqual(await rendered(), [42, cards, ['devbox/a1']]);
		await deliver({ type: 'outcome', action, ok: false, reason: 'failed' });
		assert.deepStrictEqual(await rendered(), [42, cards, ['workstation/a1']]);
		assert.deepStrictEqual(await evaluate('window.errors'), []);
	});

	test('VIEW-41, VIEW-62: folded headings survive a new page without hiding a different folder of the same name', async () => {
		const groups = `agents = [
			newCard(1, { pinned: true, project: { key: 'pinned', name: 'Pinned' } }),
			newCard(2, { project: { key: 'one', name: 'shop' } }),
			newCard(3, { project: { key: 'two', name: 'shop' } })
		]; redraw({ revision: 2 });`;
		// Finish the redraw's save first. Only the fold should save the state we restore (VIEW-62).
		await evaluate('window.saved = null; ' + groups);
		await until(() => evaluate('window.saved !== null'));
		await evaluate(`window.saved = null; document.querySelectorAll('.project-heading')[1].click();`);
		await until(() => evaluate("window.saved?.folded?.[0] === 'one'"));
		const saved = await evaluate('window.saved');
		await load(shipped, saved);
		await evaluate(groups);
		const hidden = () => evaluate("[...document.querySelectorAll('.agent')].map(card => card.hidden)");
		assert.deepStrictEqual(await hidden(), [false, true, false]);
		assert.strictEqual(await evaluate('document.activeElement === document.body'), true);
		await load(shipped, { ...saved, folded: ['one', 7] });
		await evaluate(groups);
		assert.deepStrictEqual(await hidden(), [false, false, false]);
	});

	test('VIEW-62: a page made as the view shows again restores the still-valid scroll position and keyboard card from its saved state, without taking focus', async () => {
		await call('Emulation.setFocusEmulationEnabled', { enabled: true });
		await evaluate(`document.querySelector('[data-run="run-12"]').focus(); (document.scrollingElement ?? document.documentElement).scrollTop = 400; document.activeElement.blur()`);
		// The page keeps where the person was as the scroll's event comes, a frame or more later on a busy machine: waited for, not timed
		await until(() => evaluate(`window.saved?.scrollTop === 400`)).catch(() => undefined);
		const saved = await evaluate('window.saved');
		await load(shipped, saved);
		// Restored on the first list drawn
		await until(() => evaluate(`(document.scrollingElement ?? document.documentElement).scrollTop === 400`)).catch(() => undefined);
		const back = await evaluate(`[(document.scrollingElement ?? document.documentElement).scrollTop, document.activeElement === document.body, [...document.querySelectorAll('.agent')].filter(card => card.tabIndex === 0).map(card => card.dataset.run)]`);
		// A scroll beyond the list is kept within it; a card no longer there, or what an earlier build saved beside it, is nothing
		await load(shipped, { scrollTop: 1e6, target: 'run-99', focused: 'run-12' });
		await until(() => evaluate(`(() => { const root = document.scrollingElement ?? document.documentElement; return JSON.stringify(window.saved) === JSON.stringify({ scrollTop: root.scrollHeight - window.innerHeight, target: 'run-1' }); })()`));
		const kept = await evaluate(`(() => { const root = document.scrollingElement ?? document.documentElement, end = root.scrollHeight - window.innerHeight; return [root.scrollTop === end, document.activeElement === document.body, [...document.querySelectorAll('.agent')].filter(card => card.tabIndex === 0).map(card => card.dataset.run), JSON.stringify(window.saved) === JSON.stringify({ scrollTop: end, target: 'run-1' })]; })()`);
		await load();
		assert.deepStrictEqual([saved, back, kept], [{ scrollTop: 400, target: 'run-12' }, [400, true, ['run-12']], [true, true, ['run-1'], true]]);
	});

	test('U02: a state meant for an earlier page does nothing on the page made since in its place (VIEW-59)', async () => {
		const earlier = await evaluate('panel.page');
		await load();
		await evaluate(`window.dispatchEvent(new MessageEvent('message', {data: {type: 'state', page: ${JSON.stringify(earlier)}, state: stateOf([], { revision: 99 })}}))`);
		await wait(30);
		assert.deepStrictEqual([await evaluate(`document.querySelectorAll('.agent').length`), await evaluate(`document.getElementById('empty').hidden`), await evaluate('window.errors')], [30, true, []]);
	});

	test('a message for this page of an unknown type, with a missing, extra or mistyped field, is refused with a diagnostic and changes nothing (VIEW-61)', async () => {
		const bad = await evaluate(`[stateOf([newCard(1, { dot: 'just_done' })]), stateOf([{ ...newCard(1), avatar: { file: '../x.png' } }]), (() => { const state = stateOf([newCard(1)]); delete state.hidden; return state; })(), stateOf([{ ...newCard(1), extra: true }]),
			stateOf([newCard(1, { line: 7 })]), stateOf([newCard(1, { menu: { moveUp: false, moveDown: false, pin: false } })]), stateOf([newCard(1, { pinned: false })]),
			stateOf([newCard(1)], { capabilities: { remote: false } }), stateOf([newCard(1)], { empty: 'noFolder' }), stateOf([newCard(1)], { filter: 3 })]`);
		const inspectedBad = [{ details: {} }, { details: { runId: 'run-1', place: { icon: 'globe', name: 'x', context: '' } } }, { details: { runId: 'run-1', title: '-' } }];
		for (const message of [{ type: 'navigate', url: 'https://example.com' }, { type: 'state' }, ...bad.map((state: object) => ({ type: 'state', state })),
			...inspectedBad.map(each => ({ type: 'inspected', ...each })), { type: 'renameAgent', agent: '1' }, { type: 'answer', action: 'x', value: {} }, { type: 'outcome', action: 'x', ok: 'yes' }, { type: 'scrolling', scrolling: { sensitivity: 1, fast: 5, smooth: false } }]) {
			await evaluate('window.errors = []');
			await deliver(message);
			assert.deepStrictEqual([(await evaluate('window.errors')).length, await evaluate(`document.querySelectorAll('.agent').length`)], [1, 30], JSON.stringify(message));
		}
	});

	test('VIEW-6, J13: the empty panel says why - none running anywhere, or the filter hides those that run - each with its own native, keyboard-reachable buttons; nothing while loading', async () => {
		const empty = (state: object) => evaluate(`(() => { panel.render(stateOf([], ${JSON.stringify(state)})); const empty = document.getElementById('empty'); return [empty.hidden, [...empty.children].map(each => { const button = each.querySelector('button'); return button ? (button.classList.contains('secondary') ? 'secondary:' : 'button:') + button.textContent : each.textContent; })]; })()`);
		// No agent running anywhere: New Agent, no ellipsis (VIEW-6), with Resume Agent secondary
		assert.deepStrictEqual(await empty({ empty: 'noAgents' }), [false, ['No agents are running. Start a new agent or resume a previous session.', 'button:newAgent', 'secondary:resumeAgent']]);
		// The filter shows none: how many it hides, Show All Agents first and New Agent secondary
		assert.deepStrictEqual(await empty({ empty: 'noMatch', cardCount: 3, hidden: 3 }), [false, ['The current filter hides all 3 running agents.', 'button:showAllAgents', 'secondary:newAgent']]);
		assert.deepStrictEqual((await empty({ empty: 'noMatch', cardCount: 1, hidden: 1 }))[1][0], 'The current filter hides the only running agent.');
		assert.deepStrictEqual((await empty({ loading: true }))[0], true);
		const acted = await evaluate(`(() => { window.posted = []; const render = () => panel.render(stateOf([], { revision: 8, empty: 'noMatch', hidden: 2 })); render(); const buttons = [...document.querySelectorAll('#empty button')]; buttons[0].focus(); render(); const kept = document.activeElement === buttons[0]; buttons.forEach(button => button.click()); panel.render(stateOf([], { revision: 9, empty: 'noAgents' })); document.querySelector('#empty .secondary').click(); return [buttons.every(button => button.type === 'button' && button.tabIndex === 0), kept, window.posted.map(({ type, what, revision, target }) => ({ type, what, revision, target }))]; })()`);
		assert.deepStrictEqual(acted, [true, true, [{ type: 'act', what: 'showAll' }, { type: 'act', what: 'new' }, { type: 'act', what: 'resume' }]]);
	});

	test('E03, DEV-8: the shipped page has none of the probe\'s code and answers no probe; the integration build\'s page does', async () => {
		const probe = { type: 'probe', id: 5, op: 'read', selector: '.agent .name' };
		await deliver(probe);
		const inShipped = [await evaluate(`[window.posted.filter(each => each.type === 'probed').length, window.errors.length]`), /probed|"layout"/.test(shipped)];
		await load(tested);
		await evaluate(`agents = agents.slice(0, 2); redraw()`);
		await deliver(probe);
		assert.deepStrictEqual([inShipped, await evaluate(`window.posted.filter(each => each.type === 'probed').map(({ id, value }) => ({ id, value }))`)], [[[0, 1], false], [{ id: 5, value: ['Agent 1', 'Agent 2'] }]]);
	});

	test('VIEW-53, VIEW-54, VIEW-56: the list is one Tab stop the keys move - arrows, Home, End and the page keys, scrolled into view as little as it takes, with no outline - Enter or Space opens, F2 renames; a key with Ctrl is the editor\'s', async () => {
		/** Presses `key` as the person does, its virtual key code `vk`. */
		const press = async (key: string, vk: number, code = key) => {
			for (const type of ['rawKeyDown', 'keyUp']) {
				await call('Input.dispatchKeyEvent', { type, key, code, windowsVirtualKeyCode: vk });
			}
		};
		const on = () => evaluate(`document.activeElement?.closest('.agent')?.dataset.run ?? null`);
		const stops = await evaluate(`[...document.querySelectorAll('.agent')].filter(card => card.tabIndex === 0).map(card => card.dataset.run)`);
		// Start in a focused page before the tree, even when this test runs alone in headless Chromium.
		await call('Emulation.setFocusEmulationEnabled', { enabled: true });
		await evaluate(`const beforeList = document.createElement('button'); document.body.prepend(beforeList); beforeList.style.position = 'fixed'; beforeList.focus();`);
		await press('Tab', 9);
		const tabbed = await on();
		await press('ArrowDown', 40);
		const down = [await on(), await evaluate(`getComputedStyle(document.activeElement).outlineStyle`)];
		await press('ArrowUp', 38);
		const up = await on();
		await press('End', 35);
		const end = [await on(), await evaluate(`(() => { const box = document.activeElement.getBoundingClientRect(); return box.top >= 0 && box.bottom <= innerHeight; })()`)];
		await press('Home', 36);
		const home = [await on(), await evaluate('(document.scrollingElement ?? document.documentElement).scrollTop')];
		const visible = await evaluate(`[...document.querySelectorAll('.agent')].filter(card => { const box = card.getBoundingClientRect(); return box.top >= 0 && box.bottom <= innerHeight; }).length`);
		await press('PageDown', 34, 'PageDown');
		const paged = await on();
		await press('PageUp', 33, 'PageUp');
		const back = await on();
		await press('ArrowDown', 40);
		await evaluate('window.posted = []');
		await press('Enter', 13);
		await press(' ', 32, 'Space');
		await press('F2', 113);
		const posted = await evaluate(`window.posted.filter(message => message.type === 'act').map(message => [message.what, message.target])`);
		const stopsNow = await evaluate(`[...document.querySelectorAll('.agent')].filter(card => card.tabIndex === 0).map(card => card.dataset.run)`);
		const editors = await evaluate(`['ArrowDown', 'End', 'a'].map(key => document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key, ctrlKey: true, bubbles: true, cancelable: true })))`);
		// Tab leaves the list for what follows it on the page, never another card
		await evaluate(`document.body.append(Object.assign(document.createElement('button'), { id: 'after', textContent: 'After' }))`);
		await press('Tab', 9);
		const left = await evaluate(`document.activeElement?.id || document.activeElement?.closest('.agent')?.dataset.run || null`);
		assert.deepStrictEqual({ stops, tabbed, down, up, end, home, paged, back, posted, stopsNow, editors, left }, {
			stops: ['run-1'], tabbed: 'run-1', down: ['run-2', 'none'], up: 'run-1', end: ['run-30', true], home: ['run-1', 0],
			paged: `run-${Math.max(1, visible - 1) + 1}`, back: 'run-1',
			posted: [['open', 'run-2'], ['open', 'run-2'], ['rename', 'run-2']], stopsNow: ['run-2'], editors: [true, true, true], left: 'after'
		});
	});

	test('VIEW-55, VIEW-56: typing goes to the next card whose name starts with what was typed within 750 ms, wrapping; a click focuses a card without an outline', async () => {
		await call('Emulation.setFocusEmulationEnabled', { enabled: true });
		await evaluate(`agents[19].name = 'Zed'; agents[24].name = 'Zelda Two'; redraw()`);
		const type = async (text: string) => {
			for (const char of text) {
				await call('Input.dispatchKeyEvent', { type: 'keyDown', key: char, text: char, code: char === ' ' ? 'Space' : `Key${char.toUpperCase()}` });
				await call('Input.dispatchKeyEvent', { type: 'keyUp', key: char, code: char === ' ' ? 'Space' : `Key${char.toUpperCase()}` });
			}
		};
		const on = () => evaluate(`document.activeElement?.closest('.agent')?.dataset.run ?? null`);
		await evaluate(`document.querySelector('.agent').focus()`);
		await type('z');
		const first = await on();
		await type('el');
		const longer = await on();
		await evaluate('window.posted = []');
		await type('da t');
		const spaced = [await on(), await evaluate(`window.posted.filter(message => message.type === 'act').length`)];
		await wait(800);
		await type('z');
		const wrapped = await on();
		const box = await evaluate(`(() => { document.querySelector('[data-run="run-3"]').scrollIntoView({ block: 'nearest' }); const box = document.querySelector('[data-run="run-3"]').getBoundingClientRect(); return { x: box.left + 40, y: box.top + 10 }; })()`);
		for (const type of ['mousePressed', 'mouseReleased']) {
			await call('Input.dispatchMouseEvent', { type, x: box.x, y: box.y, button: 'left', clickCount: 1 });
		}
		const clicked = [await on(), await evaluate(`getComputedStyle(document.activeElement).outlineStyle !== 'none'`), await evaluate(`[...document.querySelectorAll('.agent')].filter(card => card.tabIndex === 0).map(card => card.dataset.run)`)];
		assert.deepStrictEqual({ first, longer, spaced, wrapped, clicked }, {
			first: 'run-20', longer: 'run-25', spaced: ['run-25', 0], wrapped: 'run-20', clicked: ['run-3', false, ['run-3']]
		});
	});

	test('VIEW-56: no card is outlined for the focus - not the keys\' card, not a clicked one, not the one the view getting the focus back gives it to - and the view focused again on no card gives the focus to the keyboard\'s card', async () => {
		await call('Emulation.setFocusEmulationEnabled', { enabled: true });
		const press = async (key: string, vk: number, code = key) => {
			for (const type of ['rawKeyDown', 'keyUp']) {
				await call('Input.dispatchKeyEvent', { type, key, code, windowsVirtualKeyCode: vk });
			}
		};
		const read = `[document.activeElement?.closest('.agent')?.dataset.run ?? null, getComputedStyle(document.activeElement).outlineStyle]`;
		// The view focused again, on no card, as a picker or the rename box closes: the keyboard's card has the focus
		const untouched = await evaluate(`(() => { document.activeElement.blur(); window.dispatchEvent(new FocusEvent('focus')); return ${read}; })()`);
		await press('ArrowDown', 40);
		const keyed = await evaluate(read);
		const box = await evaluate(`(() => { const box = document.activeElement.getBoundingClientRect(); return { x: box.left + 40, y: box.top + 10 }; })()`);
		for (const type of ['mousePressed', 'mouseReleased']) {
			await call('Input.dispatchMouseEvent', { type, x: box.x, y: box.y, button: 'left', clickCount: 1 });
		}
		const pressed = await evaluate(read);
		const back = await evaluate(`(() => { document.activeElement.blur(); window.dispatchEvent(new FocusEvent('focus')); return ${read}; })()`);
		await press('ArrowUp', 38);
		const again = await evaluate(read);
		assert.deepStrictEqual({ untouched, keyed, pressed, back, again }, {
			untouched: ['run-1', 'none'], keyed: ['run-2', 'none'], pressed: ['run-2', 'none'], back: ['run-2', 'none'], again: ['run-1', 'none']
		});
	});

	test('VIEW-56, VIEW-53: the keyboard\'s card closed with the focus on it gives the focus to the card in its place; the Tab stop is the selected card until the keys move it (VIEW-53)', async () => {
		await call('Emulation.setFocusEmulationEnabled', { enabled: true });
		await evaluate(`agents[4].selected = true; redraw()`);
		const stop = await evaluate(`[...document.querySelectorAll('.agent')].filter(card => card.tabIndex === 0).map(card => card.dataset.run)`);
		await evaluate(`document.querySelector('[data-run="run-5"]').focus()`);
		await evaluate(`agents.splice(4, 1); redraw()`);
		const after = await evaluate(`[document.activeElement?.dataset.run ?? null, [...document.querySelectorAll('.agent')].filter(card => card.tabIndex === 0).map(card => card.dataset.run)]`);
		await evaluate(`agents.splice(agents.length - 1, 1); redraw()`);
		await evaluate(`document.querySelector('[data-run="run-29"]').focus()`);
		await evaluate(`agents.splice(agents.length - 1, 1); redraw()`);
		const last = await evaluate(`document.activeElement?.dataset.run ?? null`);
		assert.deepStrictEqual({ stop, after, last }, { stop: ['run-5'], after: ['run-6', ['run-6']], last: 'run-28' });
	});

	test('VIEW-65, VIEW-67: a wheel scrolls the page as it does a VS Code list - 50 px a line times `mouseWheelScrollSensitivity`, `fastScrollSensitivity` times more with Alt, never past its end, the list taking every wheel and leaving Ctrl\'s to the editor - and its scrollbar is VS Code\'s: 10px in the slider colours over no track, whatever VS Code\'s own webview default', async () => {
		await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 300, deviceScaleFactor: 1, mobile: false });
		// VS Code's own webview defaults must not restore a browser scrollbar/gutter behind the overlay.
		await evaluate(`(() => {
			const vscode = document.createElement('style');
			vscode.textContent = '@layer vscode-default { html { scrollbar-color: var(--vscode-scrollbarSlider-background) var(--vscode-editor-background); } ::-webkit-scrollbar { width: 10px; height: 10px; } ::-webkit-scrollbar-thumb { background-color: var(--vscode-scrollbarSlider-background); } }';
			document.head.prepend(vscode);
			document.documentElement.style.cssText = '--vscode-scrollbarSlider-background:#ff0000;--vscode-scrollbarSlider-hoverBackground:#00ff00;--vscode-scrollbarSlider-activeBackground:#0000ff;--vscode-editor-background:#ffff00';
			window.cancelled = [];
			window.addEventListener('wheel', event => window.cancelled.push(event.defaultPrevented));
		})()`);
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 100, y: 100 });
		await wait(150);
		const width = await evaluate('innerWidth - document.documentElement.clientWidth');
		const [slider, track] = [(await pixelAt(395, 5)).join(','), (await pixelAt(395, 295)).join(',')];
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 395, y: 10 });
		const hovered = (await pixelAt(395, 5)).join(',');
		await call('Input.dispatchMouseEvent', { type: 'mousePressed', x: 395, y: 10, button: 'left', clickCount: 1 });
		const pressed = (await pixelAt(395, 5)).join(',');
		await call('Input.dispatchMouseEvent', { type: 'mouseReleased', x: 395, y: 10, button: 'left', clickCount: 1 });
		// A real wheel turn: one line to Chromium, whatever its pixels - natively, these four would scroll 373 px
		const wheel = async (modifiers = 0) => {
			await call('Input.dispatchMouseEvent', { type: 'mouseWheel', x: 100, y: 100, deltaX: 0, deltaY: 100, modifiers });
			return evaluate('document.scrollingElement.scrollTop');
		};
		const lines = [await wheel(), await wheel()];
		await deliver({ type: 'scrolling', scrolling: { sensitivity: 2, fastSensitivity: 5, smooth: false, zoomFactor: 1 } });
		const sensitive = await wheel();
		// Alt: CDP's modifier 1
		const fast = await wheel(1);
		const end = await evaluate('document.scrollingElement.scrollHeight - document.scrollingElement.clientHeight');
		await evaluate(`document.scrollingElement.scrollTop = ${end} - 10`);
		const atEnd = await wheel();
		const cancelled = await evaluate('window.cancelled');
		// Ctrl's wheel is the editor's: not taken, nothing scrolled
		const ctrl = await evaluate(`(() => { const before = document.scrollingElement.scrollTop; const event = new WheelEvent('wheel', { deltaY: 100, ctrlKey: true, cancelable: true }); window.dispatchEvent(event); return [event.defaultPrevented, document.scrollingElement.scrollTop === before]; })()`);
		// Out of every card's way, for the tests after
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 395, y: 295 });
		assert.deepStrictEqual([width, slider, track, hovered, pressed, await evaluate(`document.querySelectorAll('.facade-scrollbar').length`)], [0, '255,0,0', '255,255,255', '0,255,0', '0,0,255', 1]);
		assert.deepStrictEqual({ lines, sensitive, fast, atEnd: atEnd === end, cancelled: cancelled.length === 5 && cancelled.every(Boolean), ctrl, errors: await evaluate('window.errors') },
			{ lines: [50, 100], sensitive: 200, fast: 700, atEnd: true, cancelled: true, ctrl: [false, true], errors: [] });
	});

	test('VIEW-68: the overlay reveals on hover/scroll and fades while idle without taking width', async () => {
		await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 300, deviceScaleFactor: 1, mobile: false });
		await evaluate(`document.documentElement.style.cssText = '--vscode-scrollbarSlider-background:#ff0000;--vscode-scrollbarSlider-hoverBackground:#00ff00;--vscode-scrollbarSlider-activeBackground:#0000ff'`);
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 420, y: 310 });
		await wait(900);
		const bounds = () => evaluate(`({ gutter: innerWidth - document.documentElement.clientWidth, width: document.querySelector('.agent').getBoundingClientRect().width })`);
		const hiddenBounds = await bounds();
		assert.deepStrictEqual(hiddenBounds, { gutter: 0, width: 392 });
		assert.deepStrictEqual(await pixelAt(395, 5), [255, 255, 255]);
		await snapshot('scrollbar-hidden');
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 100, y: 100 });
		assert.ok(await becomes(`getComputedStyle(document.querySelector('.facade-scrollbar')).opacity === '1'`), 'hover must finish revealing the scrollbar');
		assert.deepStrictEqual(await pixelAt(395, 5), [255, 0, 0]);
		assert.deepStrictEqual(await bounds(), hiddenBounds);
		await snapshot('scrollbar-visible');
		await wait(600);
		assert.deepStrictEqual(await pixelAt(395, 5), [255, 0, 0], 'hover holds the scrollbar beyond the scroll idle timeout');
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 420, y: 310 });
		await wait(200);
		const fading = await pixelAt(395, 5);
		assert.ok(fading[0] === 255 && fading[1] > 0 && fading[1] < 255, `overlay must actually fade: ${fading}`);
		await snapshot('scrollbar-fading');
		await wait(700);
		assert.deepStrictEqual(await pixelAt(395, 5), [255, 255, 255]);
		assert.deepStrictEqual(await bounds(), hiddenBounds);
		// A scroll without hover, such as keyboard navigation, wakes the thumb and extends its idle deadline.
		await evaluate(`document.scrollingElement.scrollTop = 50`);
		assert.ok(await becomes(`getComputedStyle(document.querySelector('.facade-scrollbar')).opacity === '1'`), 'scrolling must finish revealing the scrollbar');
		assert.deepStrictEqual(await pixelAt(395, 25), [255, 0, 0]);
		await wait(250);
		await evaluate(`document.scrollingElement.scrollTop = 100`);
		await wait(250);
		await snapshot('scrollbar-scrolled');
		assert.deepStrictEqual(await pixelAt(395, 25), [255, 0, 0]);
		await wait(1200);
		assert.deepStrictEqual(await pixelAt(395, 25), [255, 255, 255]);
		assert.equal(await evaluate('document.scrollingElement.scrollTop'), 100);
		assert.deepStrictEqual(await evaluate('window.errors'), []);
	});

	test('VIEW-68: dragging outside stays visible and releasing outside cannot leave the overlay stuck', async () => {
		await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 300, deviceScaleFactor: 1, mobile: false });
		await evaluate(`document.documentElement.style.cssText = '--vscode-scrollbarSlider-background:#ff0000;--vscode-scrollbarSlider-hoverBackground:#00ff00;--vscode-scrollbarSlider-activeBackground:#0000ff'`);
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 395, y: 10 });
		await call('Input.dispatchMouseEvent', { type: 'mousePressed', x: 395, y: 10, button: 'left', clickCount: 1 });
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 420, y: 140, button: 'left', buttons: 1 });
		await wait(1450);
		assert.ok(await evaluate('document.scrollingElement.scrollTop') > 0, 'captured pointer movement must scroll outside the viewport');
		const thumbY = await evaluate(`document.querySelector('.facade-scrollbar-thumb').getBoundingClientRect().top + 5`);
		await snapshot('scrollbar-dragging');
		assert.deepStrictEqual(await pixelAt(395, thumbY), [0, 0, 255]);
		await call('Input.dispatchMouseEvent', { type: 'mouseReleased', x: 420, y: 140, button: 'left', clickCount: 1 });
		await wait(900);
		assert.deepStrictEqual(await pixelAt(395, thumbY), [255, 255, 255]);
		// Track clicks scroll without triggering a card underneath the overlay.
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 395, y: 295 });
		const before = await evaluate('document.scrollingElement.scrollTop');
		await call('Input.dispatchMouseEvent', { type: 'mousePressed', x: 395, y: 295, button: 'left', clickCount: 1 });
		await call('Input.dispatchMouseEvent', { type: 'mouseReleased', x: 395, y: 295, button: 'left', clickCount: 1 });
		await wait(250);
		assert.ok(await evaluate('document.scrollingElement.scrollTop') > before);
		assert.deepStrictEqual(await evaluate(`window.posted.filter(message => message.type === 'act')`), []);
	});

	test('VIEW-68: entering the overlay thumb fades its hover color too', async () => {
		await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 300, deviceScaleFactor: 1, mobile: false });
		await evaluate(`document.documentElement.style.cssText = '--vscode-scrollbarSlider-background:#ff0000;--vscode-scrollbarSlider-hoverBackground:#00ff00'`);
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 420, y: 310 });
		await wait(900);
		// Slow CSS animations for this one observation, so the 100 ms reveal cannot finish during screenshot capture.
		await call('Animation.enable');
		await call('Animation.setPlaybackRate', { playbackRate: 0.1 });
		try {
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 100, y: 10 });
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 395, y: 10 });
			await wait(120);
			const fading = await pixelAt(395, 5);
			assert.ok(fading[1] === 255 && fading[0] > 0 && fading[0] < 255, `hover must fade, not appear at full opacity: ${fading}`);
		} finally {
			await call('Animation.setPlaybackRate', { playbackRate: 1 });
		}
	});

	test('VIEW-68: scrollbar follows both reduced-motion preferences and clears visibility after focus loss', async () => {
		await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 300, deviceScaleFactor: 1, mobile: false });
		await evaluate(`document.documentElement.style.cssText = '--vscode-scrollbarSlider-background:#ff0000'`);
		for (const source of ['editor', 'system']) {
			await evaluate(`document.body.classList.toggle('vscode-reduce-motion', ${source === 'editor'})`);
			await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: source === 'system' ? 'reduce' : 'no-preference' }] });
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 420, y: 310 });
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 100, y: 100 });
			assert.deepStrictEqual(await pixelAt(395, 5), [255, 0, 0]);
			assert.equal(await evaluate(`getComputedStyle(document.querySelector('.facade-scrollbar')).transitionDuration`), '0s');
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 420, y: 310 });
			assert.deepStrictEqual(await pixelAt(395, 5), [255, 255, 255]);
		}
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 100, y: 100 });
		await evaluate(`window.dispatchEvent(new Event('blur'))`);
		assert.deepStrictEqual(await pixelAt(395, 5), [255, 255, 255]);
		await evaluate(`window.dispatchEvent(new Event('focus'))`);
		assert.deepStrictEqual(await pixelAt(395, 5), [255, 0, 0]);
		assert.deepStrictEqual(await evaluate('window.errors'), []);
	});

	test('VIEW-67: Modern UI changes width, painted corners and hit area live without moving cards, scrolling or keyboard focus', async () => {
		await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 300, deviceScaleFactor: 1, mobile: false });
		await evaluate(`document.body.classList.add('vscode-reduce-motion'); document.documentElement.style.cssText = '--vscode-scrollbarSlider-background:#ff0000;--vscode-scrollbar-background:#123456';
			document.querySelectorAll('.agent')[3].focus({ preventScroll: true }); scrollTo(0, 50)`);
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 100, y: 100 });
		await wait(30);
		const settings = { sensitivity: 1, fastSensitivity: 5, smooth: false, zoomFactor: 1 };
		const geometry = () => evaluate(`(() => {
			const bar = document.querySelector('.facade-scrollbar'), thumb = bar.firstElementChild;
			return { width: bar.getBoundingClientRect().width, left: bar.getBoundingClientRect().left, radius: getComputedStyle(thumb).borderRadius,
				top: thumb.getBoundingClientRect().top, gutter: innerWidth - document.documentElement.clientWidth,
				cardWidth: document.querySelector('.agent').getBoundingClientRect().width, scroll: scrollY, focus: document.activeElement.dataset.run };
		})()`);
		for (const modernUI of [true, false, true]) {
			await deliver({ type: 'scrolling', scrolling: { ...settings, modernUI } });
			const seen = await geometry();
			assert.deepStrictEqual([seen.width, seen.radius, seen.gutter, seen.cardWidth, seen.scroll, seen.focus], [modernUI ? 8 : 10, modernUI ? '4px' : '0px', 0, 392, 50, 'run-4']);
			const corner = await pixelAt(seen.left, seen.top);
			assert.deepStrictEqual(corner, modernUI ? [18, 52, 86] : [255, 0, 0], 'rounded corners expose the track; square ones fill it: ' + JSON.stringify(seen));
			assert.deepStrictEqual(await pixelAt(396, seen.top + 6), [255, 0, 0]);
			await snapshot(modernUI ? 'scrollbar-modern' : 'scrollbar-traditional');
		}
		await evaluate(`document.documentElement.style.setProperty('--vscode-cornerRadius-small', '2px')`);
		assert.equal((await geometry()).radius, '2px', 'the native size token takes precedence over the 4 px fallback');
		// At x=390 the old 10 px bar covered the card; the inset modern 8 px bar must leave it clickable. The card's second line there,
		// clear of the buttons at its first line's corner (VIEW-19)
		await evaluate('scrollTo(0, 0); window.posted = []');
		const click = async () => {
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 390, y: 212 });
			for (const type of ['mousePressed', 'mouseReleased']) {
				await call('Input.dispatchMouseEvent', { type, x: 390, y: 212, button: 'left', clickCount: 1 });
			}
		};
		await click();
		assert.equal(await evaluate('scrollY'), 0);
		assert.deepStrictEqual(await evaluate(`window.posted.filter(message => message.type === 'act').map(message => message.what)`), ['open']);
		// An old host's message removes the optional mode: the same pixel belongs to the traditional track again.
		await deliver({ type: 'scrolling', scrolling: settings });
		assert.deepStrictEqual([(await geometry()).width, (await geometry()).radius], [10, '0px']);
		await evaluate('window.posted = []');
		await click();
		assert.ok(await evaluate('scrollY') > 0);
		assert.deepStrictEqual(await evaluate(`window.posted.filter(message => message.type === 'act')`), []);
		assert.deepStrictEqual(await evaluate('window.errors'), []);
		await deliver({ type: 'scrolling', scrolling: { ...settings, modernUI: 'true' } });
		assert.equal((await evaluate('window.errors')).length, 1);
	});

	test('VIEW-70: host clipping is corrected and removed even when the inner iframe size stays unchanged', async () => {
		await call('Page.navigate', { url: 'about:blank' });
		await wait(50);
		await evaluate(`document.open(); document.write('<!DOCTYPE html><html><body style="margin:0"><div id="clip" style="width:400px;height:300px;overflow:hidden"><iframe style="display:block;border:0;width:400px;height:300px"></iframe></div></body></html>'); document.close()`);
		const inside = (script: string) => evaluate(`document.querySelector('iframe').contentWindow.eval(${JSON.stringify(script)})`);
		await inside(`document.open(); document.write('<!DOCTYPE html><html><head></head><body></body></html>'); document.close();
			document.body.innerHTML = '<style>' + ${JSON.stringify(css)} + '</style><div id="list"></div><div id="empty"></div>';
			window.errors = []; window.posted = []; window.acquireVsCodeApi = () => ({ postMessage(message) { posted.push(message); if (message.type === 'error') errors.push(message.message); }, getState() {}, setState() {} });
			window.FACADE_STRINGS = new Proxy(${JSON.stringify(words)}, { get: (words, key) => words[key] ?? String(key) }); window.FACADE_LOGOS = '';`);
		await inside(shipped);
		await inside(CARDS);
		await inside(`document.body.classList.add('vscode-reduce-motion'); document.querySelectorAll('.agent')[3].focus({ preventScroll: true }); scrollTo(0, 50)`);
		for (const deviceScaleFactor of [1, 1.25, 1.5, 2]) {
			await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 300, deviceScaleFactor, mobile: false });
			for (const modernUI of [true, false]) {
				await inside(`window.dispatchEvent(new MessageEvent('message', { data: { page: panel.page, type: 'scrolling', scrolling: { sensitivity: 1, fastSensitivity: 5, smooth: false, zoomFactor: 1, modernUI: ${modernUI} } } }))`);
				for (const lostPixels of [0, 1, 2, 1, 0]) {
					const width = 400 - lostPixels / deviceScaleFactor, height = 300 - lostPixels / deviceScaleFactor;
					await evaluate(`document.getElementById('clip').style.width = '${width}px'; document.getElementById('clip').style.height = '${height}px'`);
					const geometry = () => inside(`(() => { const bar = document.querySelector('.facade-scrollbar'); return { rect: bar.getBoundingClientRect().toJSON(), viewport: [innerWidth, innerHeight], card: document.querySelector('.agent').getBoundingClientRect().width, scroll: scrollY, focus: document.activeElement.dataset.run }; })()`);
					await until(async () => { const { rect } = await geometry(); return Math.abs(rect.right - (width - (modernUI ? 1 : 0))) < 0.05 && Math.abs(rect.bottom - (height - (modernUI ? 2 : 0))) < 0.05; });
					const seen = await geometry();
					assert.deepStrictEqual([seen.viewport, seen.scroll, seen.focus, seen.rect.width], [[400, 300], 50, 'run-4', modernUI ? 8 : 10]);
					assert.ok(Math.abs(seen.card - (width - 8)) < 0.05, 'card layout follows the same visible width as the track');
				}
				await inside('scrollTo(0, document.documentElement.scrollHeight)');
				// Scroll events update the overlay on the next animation frame, which can be delayed on CI.
				await until(() => inside(`Math.abs(document.querySelector('.facade-scrollbar-thumb').getBoundingClientRect().bottom - ${modernUI ? 298 : 300}) < 0.05`));
				const end = await inside(`({ card: document.querySelector('.agent:last-child').getBoundingClientRect().bottom, thumb: document.querySelector('.facade-scrollbar-thumb').getBoundingClientRect().bottom })`);
				assert.ok(Math.abs(end.card - 300) < 0.05);
				assert.ok(Math.abs(end.thumb + (modernUI ? 2 : 0) - end.card) < 1 / deviceScaleFactor, 'only the modern slider is inset from the safe content bottom: ' + JSON.stringify({ deviceScaleFactor, modernUI, end }));
				await inside('scrollTo(0, 50)');
			}
		}
		// Clipping compensation is also needed when no scrollbar exists, and after the list becomes empty.
		await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 300, deviceScaleFactor: 1, mobile: false });
		await evaluate(`document.getElementById('clip').style.width = '398px'; document.getElementById('clip').style.height = '298px'`);
		await inside(`agents = agents.slice(0, 2); redraw({ revision: 2 }); scrollTo(0, 0)`);
		await until(() => inside(`Math.abs(document.querySelector('.agent').getBoundingClientRect().right - 394) < 0.05 && document.querySelector('.facade-scrollbar').hidden`));
		assert.deepStrictEqual(await inside(`({ hidden: document.querySelector('.facade-scrollbar').hidden, top: document.querySelector('.agent').getBoundingClientRect().top })`), { hidden: true, top: 0 });
		await inside(`agents = []; redraw({ revision: 3, empty: 'noAgents' })`);
		await wait(30);
		assert.deepStrictEqual(await inside(`({ hidden: document.querySelector('.facade-scrollbar').hidden, right: document.body.getBoundingClientRect().right - parseFloat(getComputedStyle(document.body).paddingRight), bottomPadding: getComputedStyle(document.body).paddingBottom })`), { hidden: true, right: 398, bottomPadding: '2px' });
		assert.deepStrictEqual(await inside('window.errors'), []);
	});

	test('VIEW-70: both modern caps survive the rounded host clip at four display scales, with full-range dragging and clickable clearance', async () => {
		await evaluate(`document.body.classList.add('vscode-reduce-motion'); document.documentElement.style.cssText = '--vscode-scrollbarSlider-background:#ff0000';`);
		const settings = { sensitivity: 1, fastSensitivity: 5, smooth: false, zoomFactor: 1 };
		await deliver({ type: 'scrolling', scrolling: { ...settings, modernUI: true } });
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 100, y: 100 });
		// The native webview overlay clips all four corners, including the top below the title bar.
		await evaluate(`(() => {
			const clip = document.createElement('div'); clip.id = 'host-clip-fixture';
			clip.style.cssText = 'position:fixed;inset:0;overflow:hidden;transform:translateZ(0);pointer-events:none';
			document.body.append(clip); clip.append(document.querySelector('.facade-scrollbar'));
		})()`);
		const box = () => evaluate(`document.querySelector('.facade-scrollbar-thumb').getBoundingClientRect().toJSON()`);
		// Compare the cap against the same unclipped layer: preserve its filled shape, allowing shared-edge antialiasing.
		const cap = async (bottom: boolean): Promise<number[]> => {
			const bounds = await box();
			const offset = await evaluate('scrollY');
			const png = (await call('Page.captureScreenshot', { format: 'png', clip: { x: bounds.left, y: offset + (bottom ? bounds.bottom - 8 : bounds.top), width: 8, height: 8, scale: 1 } })).result.data;
			return evaluate(`(async () => {
				const image = new Image(); image.src = 'data:image/png;base64,${png}'; await image.decode();
				const canvas = document.createElement('canvas'); canvas.width = image.width; canvas.height = image.height;
				const context = canvas.getContext('2d'); context.drawImage(image, 0, 0);
				return [...context.getImageData(0, 0, image.width, image.height).data];
			})()`);
		};
		const clippedCaps: { scale: number; bottom: boolean; filledPixelsLost: number; edgePixelsLost: number }[] = [];
		for (const deviceScaleFactor of [1, 1.25, 1.5, 2]) {
			await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 300, deviceScaleFactor, mobile: false });
			for (const bottom of [false, true]) {
				await evaluate(`scrollTo(0, ${bottom ? 'document.documentElement.scrollHeight' : '0'}); document.getElementById('host-clip-fixture').style.borderRadius = '0'`);
				await until(async () => (await box())[bottom ? 'bottom' : 'top'] === (bottom ? 298 : 2));
				assert.equal((await box())[bottom ? 'bottom' : 'top'], bottom ? 298 : 2, `The thumb reaches the track endpoint at scale ${deviceScaleFactor}, including fractional scroll limits`);
				const before = await cap(bottom);
				assert.ok(before.some((value, index) => index % 4 === 1 && value === 0), 'the reference contains the painted red cap');
				await evaluate(`document.getElementById('host-clip-fixture').style.borderRadius = '8px'`);
				const after = await cap(bottom);
				assert.equal(after.length, before.length);
				let filledPixelsLost = 0, edgePixelsLost = 0;
				for (let pixel = 0; pixel < before.length; pixel += 4) {
					if (before[pixel + 1] === 0 && after[pixel + 1] !== 0) { filledPixelsLost++; }
					// Red on white: green measures uncovered area. Preserve the half-coverage contour;
					// subpixel fringes outside it can disappear where the two antialiased clips meet.
					else if (before[pixel + 1] < 128 && after[pixel + 1] >= 128) { edgePixelsLost++; }
				}
				if (filledPixelsLost || edgePixelsLost) { clippedCaps.push({ scale: deviceScaleFactor, bottom, filledPixelsLost, edgePixelsLost }); }
				if (deviceScaleFactor === 1) { await snapshot(`scrollbar-${bottom ? 'bottom' : 'top'}-host-clip`); }
			}
		}
		await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 300, deviceScaleFactor: 1, mobile: false });
		const end = await evaluate('scrollY');
		for (const modernUI of [false, true]) {
			const previous = await evaluate('scrollY');
			await deliver({ type: 'scrolling', scrolling: { ...settings, modernUI } });
			assert.equal(await evaluate('scrollY'), previous, 'mode changes preserve scroll position without adding content height');
		}
		await evaluate('scrollTo(0, 0)');
		await wait(30);
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 395, y: 12 });
		await call('Input.dispatchMouseEvent', { type: 'mousePressed', x: 395, y: 12, button: 'left', clickCount: 1 });
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 395, y: 310, button: 'left', buttons: 1 });
		await call('Input.dispatchMouseEvent', { type: 'mouseReleased', x: 395, y: 310, button: 'left', clickCount: 1 });
		assert.equal(await evaluate('scrollY'), end, 'the shortened track still maps to the full content range');
		assert.equal((await box()).bottom, 298);
		assert.equal(await evaluate(`document.querySelector('.agent:last-child').getBoundingClientRect().bottom`), 300);
		for (const [position, y, targets] of [[end, 299, ['run-30']], [0, 1, ['run-1']]] as const) {
			await evaluate(`scrollTo(0, ${position}); window.posted = []`);
			await wait(30);
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 393, y });
			for (const type of ['mousePressed', 'mouseReleased']) {
				await call('Input.dispatchMouseEvent', { type, x: 393, y, button: 'left', clickCount: 1 });
			}
			assert.deepStrictEqual(await evaluate(`window.posted.filter(message => message.type === 'act').map(message => message.target)`), targets, 'the strips beyond the inset scrollbar still belong to the first and last cards');
		}
		await evaluate(`document.querySelector('.agent').focus()`);
		await call('Input.dispatchKeyEvent', { type: 'keyDown', key: 'End', code: 'End' });
		await call('Input.dispatchKeyEvent', { type: 'keyUp', key: 'End', code: 'End' });
		await wait(30);
		assert.deepStrictEqual(await evaluate(`({ target: document.activeElement.dataset.run, bottom: document.activeElement.getBoundingClientRect().bottom })`), { target: 'run-30', bottom: 300 }, 'keyboard End reaches the corrected content edge without decorative padding');
		assert.deepStrictEqual(await evaluate('window.errors'), []);
		if (process.env.FACADE_UI_EVIDENCE_DIR) {
			fs.writeFileSync(path.join(process.env.FACADE_UI_EVIDENCE_DIR, 'cap-clipping.json'), JSON.stringify(clippedCaps, null, 2));
		}
		assert.deepStrictEqual(clippedCaps, [], 'the host clip must preserve both filled cap contours');
	});

	test('VIEW-67: resizing and changing card counts never reserve a gutter; the slider overlays card paint and reaches both ends', async () => {
		await evaluate(`document.body.classList.add('vscode-reduce-motion')`);
		let revision = 2;
		for (const [width, height] of [[400, 300], [200, 300], [500, 120]]) {
			await call('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
			for (const count of [2, 30, 100, 2]) {
				await evaluate(`agents = Array.from({ length: ${count} }, (_, i) => newCard(i + 1)); redraw({ revision: ${revision++} }); scrollTo(0, 0)`);
				// Card layout is synchronous, but ResizeObserver schedules the overlay's next frame.
				await until(() => evaluate(`document.querySelector('.facade-scrollbar').hidden === ${count === 2}
					&& (${count === 2} || document.querySelector('.facade-scrollbar-thumb').getBoundingClientRect().top === 0)`));
				const geometry = await evaluate(`(() => {
					const bar = document.querySelector('.facade-scrollbar'), thumb = bar.firstElementChild, card = document.querySelector('.agent').getBoundingClientRect();
					return { gutter: innerWidth - document.documentElement.clientWidth, content: document.documentElement.scrollWidth,
						card: [card.left, card.right], hidden: bar.hidden, width: bar.getBoundingClientRect().width,
						size: thumb.getBoundingClientRect().height, top: thumb.getBoundingClientRect().top, tab: bar.tabIndex,
						aria: bar.getAttribute('aria-hidden'), position: getComputedStyle(bar).position };
				})()`);
				assert.deepStrictEqual([geometry.gutter, geometry.content, geometry.card, geometry.hidden, geometry.tab, geometry.aria, geometry.position],
					[0, width, [4, width - 4], count === 2, -1, 'true', 'fixed']);
				if (count > 2) {
					assert.equal(geometry.width, 10);
					assert.equal(geometry.top, 0);
					assert.ok(geometry.size >= 20 && geometry.size < height);
					await evaluate('scrollTo(0, document.documentElement.scrollHeight)');
					await until(async () => await evaluate(`document.querySelector('.facade-scrollbar-thumb').getBoundingClientRect().bottom`) === height);
				}
			}
		}
		await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 300, deviceScaleFactor: 1, mobile: false });
		await evaluate(`document.documentElement.style.cssText = '--vscode-list-activeSelectionBackground:#123456;--vscode-scrollbarSlider-background:#ff0000';
			agents = Array.from({ length: 30 }, (_, i) => newCard(i + 1, { selected: i === 0 })); redraw({ revision: ${revision++} }); scrollTo(0, 0)`);
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 420, y: 310 });
		await until(async () => await evaluate(`getComputedStyle(document.querySelector('.facade-scrollbar')).opacity`) === '0');
		assert.deepStrictEqual(await pixelAt(392, 30), [18, 52, 86], 'card paint must extend under the hidden overlay');
		assert.ok(await evaluate(`document.elementFromPoint(392, 30).closest('.agent') !== null`));
		await snapshot('overlay-card-hidden');
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 100, y: 100 });
		assert.deepStrictEqual(await pixelAt(392, 30), [255, 0, 0], 'the revealed slider paints over the same card pixels');
		await snapshot('overlay-card-visible');
	});

	test('VIEW-69: track clicks center the slider or page by the live list setting, keeping keyboard focus and card actions untouched', async () => {
		await evaluate(`document.body.classList.add('vscode-reduce-motion'); document.querySelector('.agent').focus()`);
		const click = async (y: number) => {
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 395, y });
			for (const type of ['mousePressed', 'mouseReleased']) {
				await call('Input.dispatchMouseEvent', { type, x: 395, y, button: 'left', clickCount: 1 });
			}
			await wait(30);
		};
		await click(200);
		const centered = await evaluate(`(() => { const box = document.querySelector('.facade-scrollbar-thumb').getBoundingClientRect(); return (box.top + box.bottom) / 2; })()`);
		assert.ok(Math.abs(centered - 200) <= 1);
		await deliver({ type: 'scrolling', scrolling: { sensitivity: 1, fastSensitivity: 5, smooth: false, zoomFactor: 1, scrollByPage: true } });
		await evaluate('scrollTo(0, 0)');
		await wait(30);
		await click(200);
		assert.equal(await evaluate('scrollY'), 300);
		await click(10);
		assert.equal(await evaluate('scrollY'), 0);
		// A modern track starts below the viewport top: centering and thumb hit testing use track-local coordinates.
		for (const scrollByPage of [false, true]) {
			await deliver({ type: 'scrolling', scrolling: { sensitivity: 1, fastSensitivity: 5, smooth: false, zoomFactor: 1, modernUI: true, scrollByPage } });
			await evaluate('scrollTo(0, 0)');
			await wait(30);
			await click(200);
			const bounds = await evaluate(`document.querySelector('.facade-scrollbar-thumb').getBoundingClientRect().toJSON()`);
			if (scrollByPage) { assert.equal(await evaluate('scrollY'), 300); }
			else { assert.ok(Math.abs((bounds.top + bounds.bottom) / 2 - 200) <= 1); }
			const before = await evaluate('scrollY');
			await click(bounds.bottom - 2);
			assert.equal(await evaluate('scrollY'), before, 'pressing the lower cap is a thumb press, not a track click');
			if (scrollByPage) { await click(10); assert.equal(await evaluate('scrollY'), 0); }
		}
		// Old host messages remain valid during an update; absence resets the optional setting to its default.
		await deliver({ type: 'scrolling', scrolling: { sensitivity: 1, fastSensitivity: 5, smooth: false, zoomFactor: 1 } });
		await click(200);
		assert.ok(await evaluate('scrollY') > 300);
		assert.deepStrictEqual(await evaluate(`[document.activeElement.dataset.run, window.posted.filter(message => message.type === 'act'), window.errors]`), ['run-1', [], []]);
		await deliver({ type: 'scrolling', scrolling: { sensitivity: 1, fastSensitivity: 5, smooth: false, zoomFactor: 1, scrollByPage: 'yes' } });
		assert.equal((await evaluate('window.errors')).length, 1);
	});

	test('VIEW-69: canceled, interrupted and touch drags release capture and visibility; Windows sideways reset keeps the original position', async () => {
		await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 300, deviceScaleFactor: 1, mobile: false });
		await evaluate(`document.body.classList.add('vscode-reduce-motion'); window.addEventListener('pointerdown', event => window.pointer = event.pointerId, true)`);
		for (const end of ['cancel', 'capture', 'blur']) {
			await evaluate('scrollTo(0, 0)');
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 100, y: 10 });
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 395, y: 10 });
			await call('Input.dispatchMouseEvent', { type: 'mousePressed', x: 395, y: 10, button: 'left', clickCount: 1 });
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 420, y: 120, button: 'left', buttons: 1 });
			assert.ok(await evaluate('scrollY') > 0);
			if (process.platform === 'win32') {
				await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 550, y: 120, button: 'left', buttons: 1 });
				assert.equal(await evaluate('scrollY'), 0, 'moving over 140 px sideways resets the drag');
				await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 420, y: 120, button: 'left', buttons: 1 });
				assert.ok(await evaluate('scrollY') > 0);
			}
			// Cancellation and loss are event-driven, but each follows a real captured drag, never a synthetic pointerdown.
			await evaluate(end === 'cancel' ? `window.dispatchEvent(new PointerEvent('pointercancel', { pointerId: window.pointer }))`
				: end === 'capture' ? `document.querySelector('.facade-scrollbar').releasePointerCapture(window.pointer)`
					: `window.dispatchEvent(new Event('blur'))`);
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 421, y: 121, button: 'left', buttons: 1 });
			await wait(550);
			assert.deepStrictEqual(await evaluate(`(() => { const bar = document.querySelector('.facade-scrollbar'); return [bar.hasPointerCapture(window.pointer), bar.classList.contains('dragging'), getComputedStyle(bar).opacity]; })()`), [false, false, '0'], end);
			const top = await evaluate('scrollY');
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 420, y: 250, button: 'left', buttons: 1 });
			assert.equal(await evaluate('scrollY'), top);
			await call('Input.dispatchMouseEvent', { type: 'mouseReleased', x: 420, y: 250, button: 'left', clickCount: 1 });
		}
		// Touch has no persistent hover after release, even when the finger ends inside the view.
		await evaluate('scrollTo(0, 50)');
		// VIEW-68: the scroll event reveals the bar asynchronously, and CDP can acknowledge touch input before Chromium applies it.
		await until(() => evaluate(`scrollY === 50 && !document.querySelector('.facade-scrollbar').hidden && document.querySelector('.facade-scrollbar').classList.contains('visible')`), 5_000, 'The scrollbar did not become ready for touch.');
		const touch = await evaluate(`(() => {
			const box = document.querySelector('.facade-scrollbar-thumb').getBoundingClientRect();
			return { x: box.left + box.width / 2, y: box.top + box.height / 2 };
		})()`) as { x: number; y: number };
		await call('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [touch] });
		await until(() => evaluate(`document.querySelector('.facade-scrollbar').hasPointerCapture(window.pointer) && document.querySelector('.facade-scrollbar').classList.contains('dragging')`), 5_000, 'The touch did not capture the scrollbar.');
		await call('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: touch.x, y: touch.y + 130 }] });
		await until(() => evaluate('scrollY > 50'), 5_000, 'The captured touch did not scroll the page.');
		assert.ok(await evaluate('scrollY') > 50);
		await call('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
		await wait(550);
		assert.deepStrictEqual(await evaluate(`(() => { const bar = document.querySelector('.facade-scrollbar'); return [bar.hasPointerCapture(window.pointer), bar.classList.contains('dragging'), getComputedStyle(bar).opacity]; })()`), [false, false, '0']);
		assert.deepStrictEqual(await evaluate('window.errors'), []);
	});

	test('VIEW-66: with `smoothScrolling` a mouse wheel\'s scroll glides over 125 ms, ended where it is by what else scrolls the page; for a person who asked for less motion it does not glide; settings the page cannot read are refused', async () => {
		await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 300, deviceScaleFactor: 1, mobile: false });
		const wheel = () => call('Input.dispatchMouseEvent', { type: 'mouseWheel', x: 100, y: 100, deltaX: 0, deltaY: 100 });
		const top = () => evaluate('document.scrollingElement.scrollTop');
		// Every scroll position the page went through
		await evaluate(`window.tops = []; window.addEventListener('scroll', () => window.tops.push(document.scrollingElement.scrollTop))`);
		await deliver({ type: 'scrolling', scrolling: { sensitivity: 1, fastSensitivity: 5, smooth: true, zoomFactor: 1 } });
		await wheel();
		await wait(400);
		const glided = await evaluate('window.tops');
		// A glide begun - nothing moves at once - and the page scrolled otherwise in the same task, the scrollbar dragged, before its
		// first frame: it stays where the person took it. A mouse wheel's line, as Chromium gives one
		const taken = await evaluate(`(async () => {
			const before = document.scrollingElement.scrollTop;
			window.dispatchEvent(new WheelEvent('wheel', { deltaY: 100, wheelDeltaY: -120, cancelable: true }));
			const atOnce = document.scrollingElement.scrollTop;
			document.scrollingElement.scrollTop = 400;
			await new Promise(resolve => setTimeout(resolve, 400));
			return [atOnce === before, document.scrollingElement.scrollTop];
		})()`);
		await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] });
		await wheel();
		const still = await top();
		await deliver({ type: 'scrolling', scrolling: { sensitivity: 'fast', fastSensitivity: 5, smooth: true, zoomFactor: 1 } });
		const refused = (await evaluate('window.errors')).map((error: string) => error.startsWith('The panel refused a message'));
		assert.deepStrictEqual({ glides: glided.some((at: number) => at > 0 && at < 50), glided: glided[glided.length - 1], taken, still, refused },
			{ glides: true, glided: 50, taken: [true, 400], still: 450, refused: [true] });
	});

	test('VIEW-51: a card that ends while the list glides goes at once, with no closing animation, and the glide reaches its target; one that ends with no glide under way closes as ever', async () => {
		await call('Emulation.setDeviceMetricsOverride', { width: 400, height: 300, deviceScaleFactor: 1, mobile: false });
		await deliver({ type: 'scrolling', scrolling: { sensitivity: 1, fastSensitivity: 5, smooth: true, zoomFactor: 1 } });
		await deliver({ type: 'state', state: await evaluate(`stateOf(agents, { revision: 5 })`) });
		const glided = await evaluate(`(async () => {
			const before = document.scrollingElement.scrollTop;
			window.dispatchEvent(new WheelEvent('wheel', { deltaY: 100, wheelDeltaY: -120, cancelable: true }));
			// A card in view ends, mid-glide
			agents.splice(1, 1);
			panel.render(stateOf(agents, { revision: 6, exited: ['run-2'] }));
			const closing = document.querySelectorAll('.closing').length;
			const gone = !document.querySelector('[data-run="run-2"]');
			await new Promise(resolve => setTimeout(resolve, 400));
			return [closing, gone, document.scrollingElement.scrollTop - before];
		})()`);
		const settled = await evaluate(`(async () => {
			const [{ runId }] = agents.splice(3, 1);
			panel.render(stateOf(agents, { revision: 7, exited: [runId] }));
			const closing = document.querySelectorAll('.closing').length;
			await new Promise(resolve => setTimeout(resolve, 400));
			return [closing, document.querySelectorAll('.closing').length];
		})()`);
		assert.deepStrictEqual([glided, settled], [[0, true, 50], [1, 0]]);
	});

	test('New Agent\'s own icon draws where codicons\' `new-session` does: at 300 px, ink from 38 to 281 px of a 300 px advance, as its outline is placed in VS Code\'s codicon.ttf (VIEW-2)', async () => {
		const root = path.resolve(__dirname, '../../..');
		const font = fs.readFileSync(path.join(root, 'media', 'codicons.woff')).toString('base64');
		const drawn = await evaluate(`(async () => {
			const face = new FontFace('facade-new-agent-test', 'url(data:font/woff;base64,${font})');
			document.fonts.add(await face.load());
			const context = document.createElement('canvas').getContext('2d');
			context.font = '300px facade-new-agent-test';
			const metrics = context.measureText('\\uEC84');
			return [-metrics.actualBoundingBoxLeft, metrics.actualBoundingBoxRight, metrics.width].map(Math.round);
		})()`);
		assert.deepStrictEqual(drawn, [38, 281, 300]);
	});

	test('a card\'s face is its CLI\'s maker avatar, and an empty circle for a CLI the host gave none; a face changes only with its avatar (VIEW-15)', async () => {
		const seen = await evaluate(`(() => {
			agents = [newCard(1), { ...newCard(2), avatar: undefined }]; redraw({ revision: 2 });
			const faces = [...document.querySelectorAll('.agent .face')];
			const drawn = faces.map(face => [face.querySelector('img')?.getAttribute('src') ?? '', face.textContent, face.getAttribute('aria-hidden')]);
			agents = [newCard(1, { line: 'Another line' }), newCard(2)]; redraw({ revision: 3 });
			const after = [...document.querySelectorAll('.agent .face')];
			return [drawn, after[0] === faces[0], after[1] === faces[1], after[1].querySelector('img')?.getAttribute('src')];
		})()`);
		assert.deepStrictEqual(seen, [[['/avatar-claude.png', '', 'true'], ['', '', 'true']], true, false, '/avatar-claude.png']);
	});

	test('a robot\'s face is its face with its eyes over it, both images of media/agents, kept while it stays; any other avatar is refused (VIEW-15)', async () => {
		const seen = await evaluate(`(() => {
			const robot = color => ({ file: 'robot-' + color + '-face.svg', eyes: 'robot-eyes.svg' });
			agents = [newCard(1, { avatar: robot('sky') }), newCard(2, { avatar: robot('pearl') })]; redraw({ revision: 2 });
			const faces = [...document.querySelectorAll('.agent .face')];
			const drawn = faces.map(face => [[...face.querySelectorAll('img')].map(img => [img.getAttribute('src').split('/').pop(), img.className]), face.getAttribute('aria-hidden')]);
			agents = [newCard(1, { avatar: robot('sky'), line: 'Another line' }), newCard(2, { avatar: robot('ocean') })]; redraw({ revision: 3 });
			const after = [...document.querySelectorAll('.agent .face')];
			return [drawn, after[0] === faces[0], after[1] === faces[1], after[1].querySelector('img').getAttribute('src').split('/').pop()];
		})()`);
		assert.deepStrictEqual(seen, [[
			[[['robot-sky-face.svg', ''], ['robot-eyes.svg', 'eyes']], 'true'],
			[[['robot-pearl-face.svg', ''], ['robot-eyes.svg', 'eyes']], 'true']
		], true, false, 'robot-ocean-face.svg']);
		// A file of media/agents by its plain name, and nothing else - an earlier build's letter avatar either - as any malformed state is refused
		for (const avatar of [{ file: '../x.svg' }, { file: 'robot-sky-face.svg', eyes: '../eyes.svg' }, { initial: 'M', color: 'blue' }, { robot: 'data:image/svg+xml;base64,' }]) {
			await evaluate('window.errors = []');
			await deliver({ type: 'state', state: { revision: 9, loading: false, cards: [{ ...(await evaluate('newCard(1)')), avatar }], cardCount: 1, filter: 'workspace', hidden: 0 } });
			assert.strictEqual((await evaluate('window.errors')).length, 1, JSON.stringify(avatar));
		}
	});

	test('a robot\'s eyes go a quarter of the way each frame, reach less within a face and a half of the pointer, keep their gaze when the window loses focus, keep still with the system\'s reduced motion, and ask for no frame at rest (VIEW-17)', async function () {
		// Each frame is drawn without a graphics card on a CI runner: as many as the eyes take to settle, and time for them
		this.timeout(60_000);
		const seen = await evaluate(`(async () => {
			agents = [newCard(1, { avatar: { file: 'robot-sky-face.svg', eyes: 'robot-eyes.svg' } })]; redraw({ revision: 2 });
			const frames = count => new Promise(resolve => { const step = left => left ? requestAnimationFrame(() => step(left - 1)) : resolve(); step(count); });
			const eyes = document.querySelector('.agent .face .eyes');
			const box = eyes.parentElement.getBoundingClientRect();
			const at = () => { const shift = /translate\\((-?[\\d.]+)px, (-?[\\d.]+)px\\)/.exec(eyes.style.transform); return shift ? [Number(shift[1]), Number(shift[2])] : [0, 0]; };
			const reach = box.width * 4 / 32;
			const cx = box.left + box.width / 2, cy = box.top + box.height / 2;
			const move = x => document.dispatchEvent(new PointerEvent('pointermove', { clientX: x, clientY: cy, bubbles: true }));
			// Until the eyes stand still: three frames alike
			const settled = async () => { let last; for (let same = 0, left = 240; same < 3 && left; left--) { await frames(1); const now = eyes.style.transform; same = now === last ? same + 1 : 0; last = now; } };
			// From rest, one frame goes a quarter of the way
			move(cx + box.width * 2); await frames(1);
			const first = at()[0] / reach;
			await settled();
			// Three quarters of a face from its middle: half the reach
			move(cx + box.width * 0.75); await settled();
			const near = at()[0] / reach;
			// A card click can move focus to its terminal: the eyes keep looking at the pointer
			window.dispatchEvent(new Event('blur')); await settled();
			const blurred = at().map(value => value / reach);
			// The system's reduced motion, while the eyes look aside: in the middle at once
			move(cx + box.width * 2); await settled();
			const real = window.matchMedia;
			window.matchMedia = query => query.includes('reduced-motion') ? { matches: true, addEventListener() {}, removeEventListener() {} } : real.call(window, query);
			move(cx + box.width * 2); await frames(2);
			const still = at();
			window.matchMedia = real;
			// At rest, nothing asks for a frame
			move(cx + box.width * 2); await settled();
			let asked = 0;
			const ask = window.requestAnimationFrame;
			window.requestAnimationFrame = callback => { asked++; return ask.call(window, callback); };
			await new Promise(resolve => setTimeout(resolve, 300));
			window.requestAnimationFrame = ask;
			return [first, near, blurred, still, asked];
		})()`);
		const [first, near, blurred, still, asked] = seen as [number, number, number[], number[], number];
		assert.ok(Math.abs(first - 0.25) < 0.01 && Math.abs(near - 0.5) < 0.02, JSON.stringify(seen));
		assert.ok(Math.abs(blurred[0] - near) < 0.02 && blurred[1] === 0, JSON.stringify(seen));
		assert.deepStrictEqual([still, asked], [[0, 0], 0]);
	});

	test('a robot\'s eyes follow the pointer up to 4/32 of its face, return to the middle on exit, and stay still with reduced motion (VIEW-17)', async function () {
		// Each frame is drawn without a graphics card on a CI runner: as many as the eyes take to settle, and time for them
		this.timeout(60_000);
		const seen = await evaluate(`(async () => {
			agents = [newCard(1, { avatar: { file: 'robot-sky-face.svg', eyes: 'robot-eyes.svg' } })]; redraw({ revision: 2 });
			const frames = count => new Promise(resolve => { const step = left => left ? requestAnimationFrame(() => step(left - 1)) : resolve(); step(count); });
			const eyes = document.querySelector('.agent .face .eyes');
			const box = eyes.parentElement.getBoundingClientRect();
			// Until the eyes stand still: three frames alike
			const settled = async () => { let last; for (let same = 0, left = 240; same < 3 && left; left--) { await frames(1); const now = eyes.style.transform; same = now === last ? same + 1 : 0; last = now; } };
			const at = () => { const shift = /translate\\((-?[\\d.]+)px, (-?[\\d.]+)px\\)/.exec(eyes.style.transform); return shift ? [Number(shift[1]), Number(shift[2])] : [0, 0]; };
			document.dispatchEvent(new PointerEvent('pointermove', { clientX: box.right + 200, clientY: box.top + box.height / 2, bubbles: true }));
			await frames(4);
			const moving = at();
			await settled();
			const right = at();
			// Reduced motion turned on while the eyes look aside: they stand in the middle at once, without easing there
			document.body.classList.add('vscode-reduce-motion');
			document.dispatchEvent(new PointerEvent('pointermove', { clientX: box.right + 200, clientY: box.top + box.height / 2, bubbles: true }));
			await frames(2);
			const snapped = at();
			document.body.classList.remove('vscode-reduce-motion');
			document.dispatchEvent(new PointerEvent('pointermove', { clientX: box.right + 200, clientY: box.top + box.height / 2, bubbles: true }));
			await settled();
			document.dispatchEvent(new PointerEvent('pointerout', { relatedTarget: null, clientX: -1, clientY: box.top, bubbles: true }));
			await settled();
			const left = at();
			document.body.classList.add('vscode-reduce-motion');
			document.dispatchEvent(new PointerEvent('pointermove', { clientX: box.left - 200, clientY: box.top, bubbles: true }));
			await settled();
			const reduced = at();
			document.body.classList.remove('vscode-reduce-motion');
			return [box.width, moving, right, snapped, left, reduced];
		})()`);
		const [width, moving, right, snapped, left, reduced] = seen as [number, number[], number[], number[], number[], number[]];
		// Partway there after a few frames, then the full reach toward the pointer on its right
		assert.ok(moving[0] > 0 && moving[0] < width * 4 / 32, JSON.stringify(seen));
		assert.ok(Math.abs(right[0] - width * 4 / 32) < 0.06 && Math.abs(right[1]) < 0.06, JSON.stringify(seen));
		assert.deepStrictEqual(left, [0, 0]);
		assert.deepStrictEqual([snapped, reduced], [[0, 0], [0, 0]]);
	});

	test('VIEW-17: a robot keeps looking at the pointer through a card click, terminal focus, details, menu handoff and state updates', async function () {
		this.timeout(60_000);
		await evaluate(`(() => {
			agents = [newCard(1, { avatar: { file: 'robot-sky-face.svg', eyes: 'robot-eyes.svg' } })]; redraw({ revision: 2 });
			window.settleEyes = async () => {
				let last;
				for (let same = 0, left = 240; same < 3 && left; left--) {
					await new Promise(resolve => requestAnimationFrame(resolve));
					const now = document.querySelector('.agent .face .eyes').style.transform;
					same = now === last ? same + 1 : 0; last = now;
				}
			};
		})()`);
		const read = `(async () => { await settleEyes(); return document.querySelector('.agent .face .eyes').style.transform; })()`;
		const at = await middleOf('.agent .title');
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...at });
		const before = await evaluate(read);
		assert.ok(before && before !== 'translate(0.00px, 0.00px)', before);
		await pressAt(at);
		assert.deepStrictEqual(await evaluate(`posted.filter(message => message.type === 'act').map(message => [message.what, message.target])`), [['open', 'run-1']]);
		// The host focuses the terminal after Open Agent; losing focus alone does not mean the pointer left the panel.
		await evaluate(`window.dispatchEvent(new Event('blur'))`);
		assert.strictEqual(await evaluate(read), before, 'opening the terminal must keep the gaze');
		await evaluate(`document.querySelector('.details-button').click()`);
		assert.strictEqual(await evaluate(read), before, 'details must keep the gaze');
		await evaluate(`document.querySelector('.menu-button').click(); document.body.classList.add('vscode-context-menu-visible')`);
		await evaluate(`document.dispatchEvent(new PointerEvent('pointerout', { relatedTarget: null, clientX: ${at.x}, clientY: ${at.y}, bubbles: true }))`);
		assert.strictEqual(await evaluate(read), before, 'a menu taking the pointer must keep the gaze');
		await evaluate(`document.body.classList.remove('vscode-context-menu-visible'); agents[0] = { ...agents[0], selected: true, dot: 'none', line: 'Updated' }; redraw({ revision: 3 }); document.dispatchEvent(new PointerEvent('pointerover', { clientX: ${at.x}, clientY: ${at.y}, bubbles: true }))`);
		assert.strictEqual(await evaluate(read), before, 'menu dismissal, selection and status must keep the gaze');
		// The next real movement takes over smoothly from the retained position.
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 1, y: at.y });
		const after = await evaluate(read);
		assert.ok(after.startsWith('translate(-'), after);
		assert.deepStrictEqual(await evaluate('errors'), []);
	});

	test('VIEW-17: real pointer exits at every panel edge center the eyes, scrolling and redraw do not restore the old gaze, and captured movement outside centers them too', async function () {
		this.timeout(60_000);
		await evaluate(`agents = Array.from({ length: 30 }, (_, i) => newCard(i + 1, { avatar: { file: 'robot-sky-face.svg', eyes: 'robot-eyes.svg' } })); redraw({ revision: 2 })`);
		const eye = `document.querySelector('.agent .face .eyes').style.transform`;
		const viewport = await evaluate(`({ width: innerWidth, height: innerHeight })`) as { width: number; height: number };
		for (const outside of [{ x: -10, y: 100 }, { x: viewport.width + 10, y: 100 }, { x: 100, y: -10 }, { x: 100, y: viewport.height + 10 }]) {
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...await middleOf('.agent .title') });
			assert.ok(await becomes(`${eye} !== ''`), 'reentering the panel must resume tracking');
			await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...outside });
			assert.ok(await becomes(`${eye} === ''`), `exit at ${JSON.stringify(outside)} must center the eyes`);
		}
		await evaluate(`(async () => { document.scrollingElement.scrollTop = 100; agents[0] = { ...agents[0], line: 'Updated after exit' }; redraw({ revision: 3 }); await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))); })()`);
		assert.ok(await becomes(`${eye} === ''`), 'scrolling and redraw after exit must keep eyes centered');
		// The webview's original mouseout signal is sufficient on its own, without a PointerEvent or a focus change.
		await evaluate(`document.dispatchEvent(new PointerEvent('pointermove', { clientX: 200, clientY: 100, bubbles: true }))`);
		assert.ok(await becomes(`${eye} !== ''`));
		await evaluate(`document.dispatchEvent(new MouseEvent('mouseout', { relatedTarget: null, clientX: -1, clientY: 100, bubbles: true }))`);
		assert.ok(await becomes(`${eye} === ''`), 'a mouse exit alone must center the eyes');
		const thumb = await middleOf('.facade-scrollbar-thumb');
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...thumb });
		await call('Input.dispatchMouseEvent', { type: 'mousePressed', button: 'left', clickCount: 1, ...thumb });
		assert.ok(await becomes(`document.querySelector('.facade-scrollbar').classList.contains('dragging')`), 'scrollbar must capture the drag');
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', buttons: 1, x: viewport.width + 10, y: thumb.y + 30 });
		assert.ok(await becomes(`${eye} === ''`), 'captured movement outside the viewport must center the eyes');
		await call('Input.dispatchMouseEvent', { type: 'mouseReleased', button: 'left', clickCount: 1, x: viewport.width + 10, y: thumb.y + 30 });
		assert.deepStrictEqual(await evaluate('errors'), []);
	});

	test('VIEW-17: a menu taking the pointer inside the panel keeps the gaze only until its pointer wait expires; an outside leave centers even while it shows', async function () {
		this.timeout(60_000);
		await evaluate(`agents = [newCard(1, { avatar: { file: 'robot-sky-face.svg', eyes: 'robot-eyes.svg' } })]; redraw({ revision: 2 })`);
		const eye = `document.querySelector('.agent .face .eyes').style.transform`;
		const at = await middleOf('.agent .title');
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...at });
		assert.ok(await becomes(`${eye} !== ''`));
		const menu = `document.querySelector('.menu-button').click(); document.body.classList.add('vscode-context-menu-visible')`;
		await evaluate(`${menu}; document.dispatchEvent(new PointerEvent('pointerout', { relatedTarget: null, clientX: ${at.x}, clientY: ${at.y}, bubbles: true }))`);
		assert.notStrictEqual(await evaluate(eye), '', 'a menu handoff inside the panel keeps the gaze');
		await evaluate(`document.body.classList.remove('vscode-context-menu-visible')`);
		assert.ok(await becomes(`${eye} === ''`), 'closing the menu without another pointer event must eventually center the eyes');
		await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 1, y: at.y });
		assert.ok(await becomes(`${eye} !== ''`));
		await evaluate(`${menu}; document.dispatchEvent(new PointerEvent('pointerout', { relatedTarget: null, clientX: -1, clientY: ${at.y}, bubbles: true }))`);
		assert.ok(await becomes(`${eye} === ''`), 'an exit outside the panel centers while the menu is still open');
		await evaluate(`document.body.classList.remove('vscode-context-menu-visible')`);
		assert.deepStrictEqual(await evaluate('errors'), []);
	});

	test('VIEW-17: pointer entry and presses update a robot\'s gaze without a move, and scrolling follows the cards at the retained pointer position', async function () {
		this.timeout(60_000);
		const seen = await evaluate(`(async () => {
			agents = Array.from({ length: 30 }, (_, i) => newCard(i + 1, { avatar: { file: 'robot-sky-face.svg', eyes: 'robot-eyes.svg' } })); redraw({ revision: 2 });
			const eyes = document.querySelectorAll('.agent .face .eyes')[3];
			const face = eyes.parentElement;
			const settle = async () => {
				let last;
				for (let same = 0, left = 240; same < 3 && left; left--) {
					await new Promise(resolve => requestAnimationFrame(resolve));
					const now = eyes.style.transform;
					same = now === last ? same + 1 : 0; last = now;
				}
			};
			const at = () => (eyes.style.transform.match(/-?[\\d.]+(?=px)/g) ?? ['0', '0']).map(Number);
			const box = face.getBoundingClientRect(), cy = box.top + box.height / 2;
			document.dispatchEvent(new PointerEvent('pointerover', { clientX: box.right + 100, clientY: cy, bubbles: true }));
			await settle(); const entered = at();
			document.dispatchEvent(new PointerEvent('pointerdown', { clientX: 1, clientY: cy, bubbles: true }));
			await settle(); const pressed = at();
			// No pointer event follows: scrolling alone moves the face above the retained pointer.
			document.scrollingElement.scrollTop = 100;
			await settle(); const scrolled = at();
			return [entered, pressed, scrolled, document.scrollingElement.scrollTop];
		})()`);
		const [entered, pressed, scrolled, scrollTop] = seen as [number[], number[], number[], number];
		assert.ok(entered[0] > 0 && entered[1] === 0, JSON.stringify(seen));
		assert.ok(pressed[0] < 0 && pressed[1] === 0, JSON.stringify(seen));
		assert.ok(scrollTop === 100 && scrolled[0] < 0 && scrolled[1] > 0, JSON.stringify(seen));
	});

	test('a robot\'s eyes looking aside stand in the middle at once when reduced motion turns on - the editor\'s or the system\'s - with the pointer still and nothing else moving, and look again when it turns off (VIEW-17)', async function () {
		// Each frame is drawn without a graphics card on a CI runner: as many as the eyes take to settle, and time for them
		this.timeout(60_000);
		const aside = await evaluate(`(async () => {
			agents = [newCard(1, { avatar: { file: 'robot-sky-face.svg', eyes: 'robot-eyes.svg' } })]; redraw({ revision: 2 });
			window.framesOf = count => new Promise(resolve => { const step = left => left ? requestAnimationFrame(() => step(left - 1)) : resolve(); step(count); });
			// Until the eyes stand still: three frames alike
			window.settledOf = async () => { let last; for (let same = 0, left = 240; same < 3 && left; left--) { await framesOf(1); const now = document.querySelector('.agent .face .eyes').style.transform; same = now === last ? same + 1 : 0; last = now; } };
			window.eyesAt = () => { const shift = /translate\\((-?[\\d.]+)px, (-?[\\d.]+)px\\)/.exec(document.querySelector('.agent .face .eyes').style.transform); return shift ? [Number(shift[1]), Number(shift[2])] : [0, 0]; };
			const box = document.querySelector('.agent .face').getBoundingClientRect();
			document.dispatchEvent(new PointerEvent('pointermove', { clientX: box.right + 300, clientY: box.top + box.height / 2, bubbles: true }));
			await settledOf();
			return eyesAt();
		})()`) as number[];
		// The editor's: VS Code's class on the page's body, and no other event
		const editor = await evaluate(`(async () => { document.body.classList.add('vscode-reduce-motion'); await framesOf(2); return eyesAt(); })()`);
		const editorOff = await evaluate(`(async () => { document.body.classList.remove('vscode-reduce-motion'); await settledOf(); return eyesAt(); })()`) as number[];
		// The system's: the media query the page listens to changes, and no other event; the page is told it in a later frame, and
		// the eyes stand in the middle in the frame after - easing there would take some twenty
		await evaluate(`(() => { window.motionQuery = matchMedia('(prefers-reduced-motion: reduce)'); window.motionChanged = new Promise(resolve => motionQuery.addEventListener('change', resolve, { once: true })); })()`);
		await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] });
		const system = await evaluate(`(async () => { await motionChanged; await framesOf(2); return eyesAt(); })()`);
		await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'no-preference' }] });
		const systemOff = await evaluate(`(async () => { await settledOf(); return eyesAt(); })()`) as number[];
		assert.ok(aside[0] > 0 && editorOff[0] > 0 && systemOff[0] > 0, JSON.stringify([aside, editorOff, systemOff]));
		assert.deepStrictEqual([editor, system], [[0, 0], [0, 0]]);
	});
});

async function waitForChromiumPort(
	portFile: string,
	child: Pick<ChildProcess, 'exitCode' | 'signalCode'>,
	stderr: () => string,
	readFile: (file: string, encoding: 'utf8') => string = fs.readFileSync
): Promise<string> {
	const timeoutSeconds = 60;
	const deadline = performance.now() + timeoutSeconds * 1_000;
	while (true) {
		// Chromium can leave the file missing, empty or locked while it publishes the port.
		try {
			const [port] = readFile(portFile, 'utf8').split('\n', 1);
			if (/^\d+$/.test(port)) { return port; }
		} catch (error) {
			if (error?.code !== 'ENOENT' && error?.code !== 'EBUSY') { throw error; }
		}
		const exit = child.exitCode ?? child.signalCode;
		if (exit !== null || performance.now() >= deadline) {
			const status = exit === null ? 'Chromium is still running.' : `Chromium exited (${exit}).`;
			throw new Error(`Chromium did not become ready within ${timeoutSeconds} seconds. ${status}\n${stderr().trim() || 'No stderr output.'}`);
		}
		await wait(30);
	}
}

suite('Chromium DevTools port discovery', () => {
	const portFile = path.join('profile', 'DevToolsActivePort');
	const running = { exitCode: null, signalCode: null };

	test('waits for a missing, locked or empty file and returns the port once readable', async () => {
		const reads = [
			Object.assign(new Error('missing'), { code: 'ENOENT' }),
			Object.assign(new Error('locked'), { code: 'EBUSY' }),
			'',
			'41850\n/devtools/browser/test'
		];
		const port = await waitForChromiumPort(portFile, running, () => '', file => {
			assert.strictEqual(file, portFile);
			const result = reads.shift();
			assert.ok(result !== undefined, 'the readable port only needs one read');
			if (result instanceof Error) { throw result; }
			return result;
		});
		assert.strictEqual(port, '41850');
	});

	test('reports a file permission error on the first attempt', async () => {
		const denied = Object.assign(new Error('permission denied'), { code: 'EACCES' });
		let reads = 0;
		await assert.rejects(waitForChromiumPort(portFile, running, () => '', () => {
			if (++reads === 1) { throw denied; }
			return '41850\n';
		}), error => error === denied);
	});

	test('reports an early browser exit with its stderr', async () => {
		await assert.rejects(waitForChromiumPort(portFile, { exitCode: null, signalCode: 'SIGTERM' }, () => 'Unusable profile\n', () => ''),
			/Chromium exited \(SIGTERM\)\.\nUnusable profile/);
	});
});
