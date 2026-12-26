/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import type { RunFacts } from '../core/ports';
import type { PanelActions, PanelView } from '../ui/panel';
import type { SelectedAgent } from '../ui/model';
import type { Card, PanelState } from '../webview/protocol';
import { TestEmitter, withModules } from './withModules';

function runFacts(facts: Pick<RunFacts, 'id' | 'alias' | 'name'>): RunFacts {
	return { ...facts, cli: 'claude', displayName: 'Claude Code', command: 'claude', location: 'folder', cwd: '/work', environment: 'local',
		yolo: true, createdAt: 0, activity: 'not_working', reporting: true,
		root: facts.id, origin: 'human', tools: 'not_injected' };
}

/** The panel's view and its webview's page, with no editor behind them: what the extension posts, and what the page says to it. */
suite('The panel\'s view: what it takes from its webview, and which page it answers (VIEW-1, VIEW-59, VIEW-61)', () => {
	const none = { dispose: () => undefined };
	let posted: { readonly type: string;[key: string]: unknown }[];
	let acts: [string, string | undefined][];
	let contexts: Record<string, unknown>;
	let progress: number;
	let logged: string[];
	/** The system's reduced-motion preference, each time the page says it. */
	let motions: boolean[];
	let state: PanelState;
	/** The editor's settings as the panel reads them, and their changes. */
	let settings: Record<string, unknown>;
	let configChanged: TestEmitter<{ affectsConfiguration(section: string): boolean }>;
	let front: SelectedAgent | undefined;
	let changed: TestEmitter<PanelState>;
	let said: TestEmitter<unknown>;
	let visibility: TestEmitter<void>;
	let view: { visible: boolean; badge: unknown; description: string | undefined; webview: { options: unknown; html: string } };
	/** What the actions answer next: a promise the test settles, where it holds the answer back. */
	let answer: () => Promise<'gone' | 'failed' | undefined>;
	let panel: PanelView;
	/** The commands the panel ran, other than its context keys. */
	let ran: string[];

	const page = (n: number) => n.toString(16).padStart(32, '0');
	const settle = () => new Promise(resolve => setTimeout(resolve, 0));
	const say = async (message: unknown) => {
		said.fire(message);
		await settle();
	};
	const states = () => posted.filter(message => message.type === 'state') as unknown as { readonly page: string; readonly state: PanelState }[];
	const stateOf = (revision: number, more: Partial<PanelState> = {}): PanelState => ({ revision, loading: false, cards: [], cardCount: 2, filter: 'workspace', hidden: 0, ...more });
	const update = async (next: PanelState) => {
		state = next;
		changed.fire(next);
		await settle();
	};

	/** The panel's view as the extension makes it, its build's test mode as `testMode` says, its webview resolved. */
	const make = (testMode = false, select?: (run: string) => RunFacts | undefined) => {
		const api = {
			Uri: { joinPath: (base: { path: string }, ...parts: string[]) => ({ path: [base.path, ...parts].join('/') }) },
			l10n: { t: (text: string, ...args: unknown[]) => text.replace(/\{(\d+)\}/g, (_, n) => String(args[Number(n)])) },
			env: { language: 'en' },
			commands: { executeCommand: async (command: string, arg: unknown, value: unknown) => {
				if (command === 'setContext') { contexts[String(arg)] = value; }
				else { ran.push(command); }
			} },
			window: { withProgress: async () => void progress++ },
			workspace: {
				onDidChangeConfiguration: configChanged.event,
				getConfiguration: () => ({ get: (key: string) => settings[key] })
			}
		};
		(globalThis as { FACADE_TEST_MODE?: boolean }).FACADE_TEST_MODE = testMode;
		const { PanelView: View } = withModules({ vscode: api })<typeof import('../ui/panel')>(require.resolve('../ui/panel'));
		const model = { onDidChange: changed.event, state: () => state, selectedAgent: () => front,
			select: select ?? ((run: string) => runFacts({ id: run, alias: run, name: run })),
			details: async (run: string) => run === 'gone' ? undefined : { runId: run, title: 'Fix login', place: { icon: 'repo', name: 'main', context: 'shop' } } };
		const actions: PanelActions = async (what, target) => {
			acts.push([what, target]);
			return answer();
		};
		panel = new View({ path: '/extension' } as never, model as never, actions, { event: message => logged.push(message) }, reduced => motions.push(reduced));
		view = {
			visible: true,
			badge: undefined,
			description: undefined,
			webview: {
				options: {},
				html: '',
				cspSource: 'vscode-resource:',
				asWebviewUri: (uri: { path: string }) => ({ toString: () => `webview:${uri.path}` }),
				onDidReceiveMessage: said.event,
				postMessage: async (message: { readonly type: string }) => {
					posted.push(message);
					return true;
				}
			},
			onDidChangeVisibility: visibility.event,
			onDidDispose: () => none,
			show: () => undefined
		} as never;
		panel.resolveWebviewView(view as never);
	};

	setup(() => {
		posted = []; acts = []; contexts = {}; progress = 0; logged = []; motions = []; ran = [];
		settings = {};
		configChanged = new TestEmitter();
		state = stateOf(1);
		front = undefined;
		changed = new TestEmitter();
		said = new TestEmitter();
		visibility = new TestEmitter();
		answer = async () => undefined;
		make();
	});

	teardown(() => {
		panel.dispose();
		delete (globalThis as { FACADE_TEST_MODE?: boolean }).FACADE_TEST_MODE;
	});

	test('VIEW-37: Show Agent Details focuses the view, then tells the page that said it is ready which card\'s details to open; a page not ready yet is told once it is', async () => {
		await panel.showDetails('run-2');
		const before = posted.filter(message => message.type === 'details').length;
		await say({ type: 'ready', page: page(1), reducedMotion: false });
		await panel.showDetails('run-3');
		assert.deepStrictEqual([ran, before, posted.filter(message => message.type === 'details').map(message => [message.page, message.run])],
			[['facade.agents.focus', 'facade.agents.focus'], 0, [[page(1), 'run-2'], [page(1), 'run-3']]]);
	});

	test('TAB-14: the page says the system\'s reduced-motion preference with ready and as it changes; an earlier page\'s is not heard, a malformed one refused', async () => {
		await say({ type: 'ready', page: page(1), reducedMotion: false });
		view.visible = false;
		visibility.fire();
		await say({ type: 'motion', page: page(1), reduced: true });
		await say({ type: 'motion', page: page(2), reduced: false });
		await say({ type: 'motion', page: page(1), reduced: 'yes' });
		assert.deepStrictEqual([motions, logged.filter(line => line.startsWith('The panel refused a message from its webview')).length], [[false, true], 1]);
	});

	test('each state goes to the page that said it is ready, with the model\'s own revision; nothing goes before', async () => {
		await update(stateOf(2));
		const before = states().length;
		await say({ type: 'ready', page: page(1) });
		await update(stateOf(3));
		assert.deepStrictEqual([before, states().map(each => [each.page, each.state.revision])], [0, [[page(1), 2], [page(1), 3]]]);
	});

	test('the page that said it is ready is told the list settings its wheel follows - VS Code\'s defaults where one is not a number - and told again as they or the window\'s zoom change, nothing else (VIEW-65)', async () => {
		const scrolls = () => posted.filter(message => message.type === 'scrolling').map(message => [message.page, message.scrolling]);
		settings = { 'workbench.list.mouseWheelScrollSensitivity': 'much' };
		await say({ type: 'ready', page: page(1) });
		settings = { 'workbench.list.mouseWheelScrollSensitivity': 2, 'workbench.list.fastScrollSensitivity': 3, 'workbench.list.smoothScrolling': true, 'workbench.list.scrollByPage': true, 'window.zoomLevel': 1 };
		configChanged.fire({ affectsConfiguration: section => section === 'editor.fontSize' });
		configChanged.fire({ affectsConfiguration: section => section === 'workbench.list' });
		configChanged.fire({ affectsConfiguration: section => section === 'window.zoomLevel' });
		assert.deepStrictEqual(scrolls(), [
			[page(1), { sensitivity: 1, fastSensitivity: 5, smooth: false, zoomFactor: 1, scrollByPage: false, modernUI: false }],
			[page(1), { sensitivity: 2, fastSensitivity: 3, smooth: true, zoomFactor: 1.2, scrollByPage: true, modernUI: false }],
			[page(1), { sensitivity: 2, fastSensitivity: 3, smooth: true, zoomFactor: 1.2, scrollByPage: true, modernUI: false }]
		]);
	});

	test('VIEW-67: effective Modern UI is sent before cards, updated live independently of color theme and refreshed after hiding', async () => {
		settings = { 'workbench.experimental.modernUI': true };
		await say({ type: 'ready', page: page(1) });
		assert.deepStrictEqual(posted.map(message => message.type), ['scrolling', 'state']);
		for (const value of [false, undefined, 'true', true]) {
			settings['workbench.experimental.modernUI'] = value;
			configChanged.fire({ affectsConfiguration: section => section === 'workbench.experimental.modernUI' });
		}
		configChanged.fire({ affectsConfiguration: section => section === 'workbench.colorTheme' });
		assert.deepStrictEqual(posted.filter(message => message.type === 'scrolling').map(message => (message.scrolling as { modernUI: boolean }).modernUI), [true, false, false, false, true]);
		assert.equal(states().length, 1, 'appearance changes do not rebuild cards');
		view.visible = false;
		visibility.fire();
		settings['workbench.experimental.modernUI'] = false;
		configChanged.fire({ affectsConfiguration: section => section === 'workbench.experimental.modernUI' });
		assert.equal(posted.length, 6, 'a hidden page is not sent stale settings');
		view.visible = true;
		visibility.fire();
		assert.deepStrictEqual(posted.slice(6).map(message => [message.type, message.page]), [['scrolling', page(1)]]);
		assert.equal((posted.at(-1)!.scrolling as { modernUI: boolean }).modernUI, false);
	});

	test('VIEW-59, VIEW-62: a retained page receives only the latest state before queued commands, without another ready', async () => {
		await say({ type: 'ready', page: page(1) });
		view.visible = false;
		visibility.fire();
		await update(stateOf(2));
		await update(stateOf(3, { cardCount: 0 }));
		assert.strictEqual(contexts['facade.hasAgents'], false);
		await say({ type: 'act', page: page(1), action: 'hidden', what: 'new' });
		assert.deepStrictEqual(acts, []);
		await panel.showDetails('run-1');
		assert.deepStrictEqual(posted.map(message => message.type), ['scrolling', 'state']);
		view.visible = true;
		visibility.fire();
		assert.deepStrictEqual(posted.slice(2).map(message => [message.type, message.page]), [
			['scrolling', page(1)], ['state', page(1)], ['details', page(1)]
		]);
		assert.deepStrictEqual(states().map(each => each.state.revision), [1, 3]);
		await say({ type: 'act', page: page(1), action: 'after', what: 'new' });
		assert.deepStrictEqual(acts, [['new', undefined]]);
	});

	test('VIEW-59: a hidden open result is delivered on return only if its page survived', async () => {
		for (const replaced of [false, true]) {
			const current = page(replaced ? 2 : 1);
			await say({ type: 'ready', page: current });
			let release!: (reason: 'failed') => void;
			answer = () => new Promise(resolve => release = resolve);
			await say({ type: 'act', page: current, action: current, what: 'open', target: 'run-1' });
			view.visible = false;
			visibility.fire();
			posted = [];
			release('failed');
			await settle();
			if (replaced) { await say({ type: 'ready', page: page(3) }); }
			assert.strictEqual(posted.length, 0);
			view.visible = true;
			visibility.fire();
			assert.deepStrictEqual(posted.filter(message => message.type === 'outcome'), replaced ? [] : [
				{ type: 'outcome', page: current, action: current, ok: false, reason: 'failed' }
			]);
			if (replaced) { assert.deepStrictEqual(states().map(each => each.page), [page(3)]); }
		}
	});

	test('a message of an unknown type, without a field its type has, with a field of the wrong type or any other field is refused and logged, and nothing is done (VIEW-61)', async () => {
		await say({ type: 'ready', page: page(1) });
		const refused = [
			{ type: 'navigate', page: page(1), url: 'command:workbench.action.reloadWindow' },
			{ type: 'act', page: page(1), action: `${page(1)}-1`, what: 'open' },
			{ type: 'act', page: page(1), action: `${page(1)}-1`, what: 'rename' },
			{ type: 'act', page: page(1), action: `${page(1)}-1`, what: 'pin' },
			{ type: 'act', page: page(1), action: `${page(1)}-1`, what: 'unpin' },
			{ type: 'act', page: page(1), action: `${page(1)}-1`, what: 'copyReference', target: 'devbox/a1' },
			{ type: 'act', page: page(1), action: `${page(1)}-1`, what: 'new', target: '1' },
			{ type: 'act', page: page(1), action: `${page(1)}-1`, what: 'unknown' },
			{ type: 'act', page: page(1), action: `${page(1)}-1`, what: 'showAll', target: '1' },
			{ type: 'inspect', page: page(1), run: 'run-1', target: 'run-1' },
			{ type: 'act', page: page(1), action: `${page(1)}-1`, what: 'deleteWorktree' },
			{ type: 'act', page: page(1), action: `${page(1)}-1`, what: 'open', revision: 1, target: '1' },
			{ type: 'act', page: page(1), action: `${page(1)}-1`, what: 'open', target: '1', args: { agent: '2' } },
			{ type: 'act', page: 'not a page', action: `${page(1)}-1`, what: 'new' },
			{ type: 'ask', page: page(1), action: `${page(1)}-1`, what: 'rename', target: '1', name: 'Zed' },
			{ type: 'probed', page: page(1), id: 1, value: [] },
			{ type: 'ready', page: page(1), size: 10 },
			'ready',
			null
		];
		for (const message of refused) {
			await say(message);
		}
		assert.deepStrictEqual([acts, logged.length], [[], refused.length]);
		assert.ok(logged.every(line => line.startsWith('The panel refused a message from its webview')), logged.join('\n'));
	});

	test('what the person did on the page goes to the panel\'s actions with its card\'s run, and its outcome back to that page under its action ID (VIEW-7, VIEW-60)', async () => {
		await say({ type: 'ready', page: page(1) });
		answer = async () => acts.length === 1 ? 'gone' : undefined;
		for (const [what, target] of [['open', 'run-2'], ['new'], ['showAll'], ['resume'], ['rename', 'run-3'], ['pin', 'run-4'], ['unpin', 'run-5']]) {
			await say({ type: 'act', page: page(1), action: `${page(1)}-${what}`, what, ...target ? { target } : {} });
		}
		assert.deepStrictEqual(acts, [['open', 'run-2'], ['new', undefined], ['showAll', undefined], ['resume', undefined], ['rename', 'run-3'], ['pin', 'run-4'], ['unpin', 'run-5']]);
		assert.deepStrictEqual(posted.filter(message => message.type === 'outcome').map(({ action, ok, reason }) => [action, ok, reason]), [
			[`${page(1)}-open`, false, 'gone'], [`${page(1)}-new`, true, undefined], [`${page(1)}-showAll`, true, undefined], [`${page(1)}-resume`, true, undefined], [`${page(1)}-rename`, true, undefined],
			[`${page(1)}-pin`, true, undefined], [`${page(1)}-unpin`, true, undefined]
		]);
	});

	test('U02: an action of an earlier page is not done; one of the current page is, its target left for the actions to revalidate by run ID, with no expected revision', async () => {
		await say({ type: 'ready', page: page(1) });
		await update(stateOf(4));
		await say({ type: 'act', page: page(2), action: `${page(2)}-1`, what: 'open', target: 'run-1' });
		const before = [...acts];
		await say({ type: 'act', page: page(1), action: `${page(1)}-3`, what: 'open', target: 'run-1' });
		await say({ type: 'act', page: page(1), action: `${page(1)}-4`, what: 'open', revision: 4, target: 'run-1' });
		assert.deepStrictEqual([before, acts, logged.length], [[], [['open', 'run-1']], 1]);
	});

	test('the Facade Framework host answers the new ready page, dispatches only its exact card run and reports errors without effects (VIEW-59, VIEW-60)', async () => {
		panel.dispose();
		const local = runFacts({ id: 'workstation/a1', alias: 'a1', name: 'Gauge' });
		const peer = runFacts({ id: 'devbox/a1', alias: 'a1', name: 'Gauge' });
		const runs = new Map([[local.id, local], [peer.id, peer]]);
		const selected: string[] = [];
		make(false, target => {
			const facts = runs.get(target);
			if (facts) { selected.push(facts.id); }
			return facts;
		});
		const prior = page(1), current = page(2);
		assert.deepStrictEqual(states(), []);
		await say({ type: 'ready', page: prior });
		view.visible = false;
		visibility.fire();
		await update(stateOf(7));
		assert.deepStrictEqual(states().map(({ page, state }) => [page, state.revision]), [[prior, 1]]);
		await say({ type: 'ready', page: current });
		view.visible = true;
		visibility.fire();
		assert.deepStrictEqual(states().map(({ page, state }) => [page, state.revision]), [[prior, 1], [current, 7]]);

		await say({ type: 'act', page: prior, action: `${prior}-stale`, what: 'open', target: peer.id });
		await say({ type: 'act', page: current, action: `${current}-misleading`, what: 'open', target: 'Gauge' });
		await say({ type: 'act', page: current, action: `${current}-extra`, what: 'open', target: peer.id, args: { agent: local.id } });
		assert.deepStrictEqual([selected, acts], [[], []]);
		await say({ type: 'act', page: current, action: `${current}-exact`, what: 'open', target: peer.id });
		assert.deepStrictEqual([selected, acts], [[peer.id], [['open', peer.id]]]);
		const outcomes = posted.filter(message => message.type === 'outcome');
		assert.deepStrictEqual(outcomes, [
			{ type: 'outcome', page: current, action: `${current}-misleading`, ok: false, reason: 'gone' },
			{ type: 'outcome', page: current, action: `${current}-exact`, ok: true }
		]);
		assert.strictEqual(logged.length, 1, 'only the malformed action is reported');

		await say({ type: 'error', page: current, message: 'Fixture page could not render a card' });
		assert.strictEqual(logged.at(-1), "The panel's webview failed: Fixture page could not render a card");
		assert.deepStrictEqual([selected, acts, posted.filter(message => message.type === 'outcome')], [[peer.id], [['open', peer.id]], outcomes]);
	});

	test('U02: the outcome goes to the page that asked alone - not to the page made in its place since', async () => {
		await say({ type: 'ready', page: page(1) });
		let release!: (reason: 'failed' | undefined) => void;
		answer = () => new Promise(resolve => release = resolve);
		await say({ type: 'act', page: page(1), action: `${page(1)}-1`, what: 'open', target: 'run-1' });
		// A replacement page becomes ready before the action on the original one finishes.
		view.visible = false;
		visibility.fire();
		view.visible = true;
		visibility.fire();
		await say({ type: 'ready', page: page(2) });
		release('failed');
		await settle();
		const late = posted.filter(message => message.type === 'outcome');
		answer = async () => 'failed';
		await say({ type: 'act', page: page(2), action: `${page(2)}-1`, what: 'open', target: 'run-1' });
		assert.deepStrictEqual([late, posted.filter(message => message.type === 'outcome')], [[], [{ type: 'outcome', page: page(2), action: `${page(2)}-1`, ok: false, reason: 'failed' }]]);
	});

	test('VIEW-5, CMD-9: the badge counts the shown cards whose dot is yellow or red - none at zero - nothing is said beside the title, and the context keys come from the same state', async () => {
		const card = (runId: string, dot: Card['dot']): Card => ({ runId, selected: false, name: runId, reference: `${runId}@devbox`, dot, stateText: '', line: '', label: '', path: '/work', menu: { moveUp: false, moveDown: false } });
		const badges = [view.badge];
		front = { run: 'a1', pinnable: true, canMoveDown: true };
		await update(stateOf(2, { cards: [card('a1', 'attention'), card('a2', 'error'), card('a3', 'working'), card('a4', 'none')], cardCount: 5, hidden: 1 }));
		badges.push(view.badge);
		const selected = { ...contexts };
		front = undefined;
		await update(stateOf(3, { cards: [card('a1', 'attention')], cardCount: 1 }));
		badges.push(view.badge);
		await update(stateOf(4, { cardCount: 0 }));
		badges.push(view.badge);
		assert.deepStrictEqual([badges, view.description, selected, contexts], [
			[undefined, { value: 2, tooltip: '2 agents require attention' }, { value: 1, tooltip: '1 agent requires attention' }, undefined],
			undefined,
			{ 'facade.hasAgents': true, 'facade.agentSelected': true, 'facade.agentSelectedPinned': false, 'facade.agentSelectedPinnable': true, 'facade.agentSelectedVisible': true, 'facade.agentSelectedCanMoveUp': false, 'facade.agentSelectedCanMoveDown': true },
			{ 'facade.hasAgents': false, 'facade.agentSelected': false, 'facade.agentSelectedPinned': false, 'facade.agentSelectedPinnable': false, 'facade.agentSelectedVisible': false, 'facade.agentSelectedCanMoveUp': false, 'facade.agentSelectedCanMoveDown': false }
		]);
	});

	test('the view shows its own progress while this window\'s runs are not yet known, and draws nothing false meanwhile (VIEW-4)', () => {
		panel.dispose();
		state = stateOf(1, { loading: true });
		progress = 0;
		make();
		assert.strictEqual(progress, 1);
	});

	test('the page loads only bundled resources under an exact CSP, with its words escaped, and no probe flag (VIEW-63, VIEW-64, DEV-8, VIEW-16)', () => {
		const html = view.webview.html;
		assert.match(html, /content="default-src 'none'; style-src vscode-resource:; img-src vscode-resource:; font-src vscode-resource:; script-src 'nonce-[A-Za-z0-9+/=]{24}';"/);
		// Never all of dist/: the extension's and ptyd's code stay out of the page's reach
		assert.deepStrictEqual([html.includes('FACADE_PROBE'), (view.webview.options as { localResourceRoots: { path: string }[] }).localResourceRoots.map(root => root.path)], [false, ['/extension/media', '/extension/dist/webview']]);
		assert.deepStrictEqual([...html.matchAll(/(?:src|href)="webview:([^"]+)"/g)].map(match => match[1]), ['/extension/media/panel.css', '/extension/dist/webview/webview.js']);
		const words = html.slice(html.indexOf('window.FACADE_STRINGS'), html.indexOf('</script>', html.indexOf('window.FACADE_STRINGS')));
		assert.ok(words.includes('No agents are running.') && !words.includes('<'), 'the embedded words, with no raw <');
		assert.match(words, /"resumeAgent":"Resume Agent","showAllAgents":"Show All Agents"/);
	});

	test('VIEW-6: the empty panel distinguishes an empty workspace from a filter hiding running agents', () => {
		const html = view.webview.html;
		const start = html.indexOf('window.FACADE_STRINGS = ') + 'window.FACADE_STRINGS = '.length;
		const strings = JSON.parse(html.slice(start, html.indexOf('; window.FACADE_LOGOS', start))) as Record<string, unknown>;
		assert.deepStrictEqual([strings.noRunningAgents, strings.otherAgent], [
			'No agents are running. Start a new agent or resume a previous session.',
			'The current filter hides the only running agent.'
		]);
		// How many is the page's to fill in
		assert.match(String(strings.otherAgents), /^The current filter hides all \S+ running agents\.$/);
	});

	test('the shipped build answers no probe; the integration build has the page shown answer one (DEV-8)', async () => {
		const shipped = [await panel.probe({ op: 'read', selector: '.name' }), posted.filter(message => message.type === 'probe').length];
		panel.dispose();
		posted = [];
		make(true);
		await say({ type: 'ready', page: page(3) });
		const probed = panel.probe({ op: 'read', selector: '.name', index: 1 });
		await settle();
		const sent = posted.filter(message => message.type === 'probe');
		await say({ type: 'probed', page: page(3), id: sent[0]?.id, value: ['Agent 2'] });
		assert.deepStrictEqual([shipped, sent, await probed], [[undefined, 0], [{ type: 'probe', page: page(3), id: 1, op: 'read', selector: '.name', index: 1 }], ['Agent 2']]);
	});
});
