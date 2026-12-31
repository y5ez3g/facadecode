/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import * as fs from 'fs';
import * as path from 'path';
import { ROBOT_ICONS, ROBOTS } from '../base/robot';
import type { RunFacts } from '../core/ports';
import type * as CardViewModule from '../ui/cardView';
import type * as PresentationModule from '../ui/presentation';
import { withModules } from './withModules';

/** The window's words in English, as `vscode.l10n.t` gives them with no translation. */
const l10n = { t: (text: string, ...args: unknown[]) => text.replace(/\{(\d+)\}/g, (_, n: string) => String(args[Number(n)])) };
const { avatarOf, tabIconOf, cardOf, cardWords, statusOf } = withModules({ vscode: { l10n } })<typeof CardViewModule>(require.resolve('../ui/cardView'));
const WORDS = cardWords();

function run(more: Partial<RunFacts> = {}): RunFacts {
	return {
		id: 'devbox/a1', alias: 'a1', address: 'a1@devbox', name: 'Ada', cli: 'claude', displayName: 'Claude Code', command: 'claude',
		location: 'devbox:/app', cwd: '/app', environment: 'machine:devbox', yolo: true, createdAt: 1000,
		startedAt: 2000, activity: 'working', reporting: true,
		framework: { reference: { machine_id: 'devbox', agent_id: 'a1' }, state: 'working', local: true },
		root: 'devbox/a1', origin: 'human', tools: 'available', pinnable: true, ...more
	};
}

/** The facts with Facade Framework's state `state`. */
function inState(state: NonNullable<RunFacts['framework']>['state'], more: Partial<RunFacts> = {}): RunFacts {
	return run({ framework: { reference: { machine_id: 'devbox', agent_id: 'a1' }, state, local: true }, ...more });
}

const menu = { moveUp: false, moveDown: true };
const input = { selected: false, repeated: false, menu, words: WORDS, editorDone: false };
const line = (facts: RunFacts, editorDone = false) => {
	const { dot, stateText, line } = statusOf(facts, WORDS, editorDone);
	return [dot, stateText, line];
};

suite('Cards: dot, second line and label (VIEW-23, VIEW-12, VIEW-25, VIEW-38)', () => {
	test('VIEW-23, VIEW-22: the dot lights what the person must act on - green starting or working, steady yellow requiring attention, red an error - and none for Done, Idle, Unknown or Reconnecting…', () => {
		assert.deepStrictEqual([
			line(inState('starting')), line(inState('working')), line(inState('waiting_for_you')), line(inState('error')),
			line(inState('just_done')), line(inState('idle')), line(inState('unknown')), line(inState('idle', { disconnected: true }))
		], [
			['working', 'Starting', 'Starting Claude Code…'], ['working', 'Working', 'Working…'], ['attention', 'Action required', 'Action required: Check the terminal'],
			['error', 'Error', 'Error: Check the terminal'], ['none', 'New response', 'New response'], ['none', 'Idle', 'Ready for input'],
			['none', 'Unknown', 'Status unavailable: Check the terminal'], ['none', 'Reconnecting…', 'Reconnecting…']
		]);
	});

	test('VIEW-26: an error says Error: and its CLI\'s words without a leading Error: of theirs, else Facade\'s own reason, else check terminal; it comes before an unreachable machine and every other line', () => {
		const said = { said: 'Fix the build', saidSource: { kind: 'person' } } as const;
		assert.deepStrictEqual([
			line(inState('error', { error: { reason: 'Error: quota exceeded', source: 'cli', at: 1 }, disconnected: true, ...said })),
			line(inState('error', { tools: 'unavailable', toolsProblem: 'disconnected' })),
			line(inState('error', { tools: 'unavailable' })),
			line(inState('error', { notReady: true })),
			line(inState('error'))
		].map(([, , text]) => text), ['Error: quota exceeded', 'Error: Facade tools disconnected', 'Error: Facade tools unavailable', 'Error: Startup timed out', 'Error: Check the terminal']);
	});

	test('VIEW-10: an unreachable machine says Reconnecting… over what it requires and what was sent; once reachable, its latest content', () => {
		const waiting = inState('waiting_for_you', { blocker: { kind: 'permission' }, said: 'Go', saidSource: { kind: 'person' } });
		assert.deepStrictEqual([line({ ...waiting, disconnected: true }), line(waiting)],
			[['none', 'Reconnecting…', 'Reconnecting…'], ['attention', 'Action required', 'Action required: Check the terminal']]);
	});

	test('VIEW-27: what it requires says Action required and its CLI\'s words, else check terminal, whatever the kind of wait - its words as the CLI gave them - over what was sent', () => {
		const wait = (kind: NonNullable<RunFacts['blocker']>['kind'], text?: string) =>
			line(inState('waiting_for_you', { blocker: { kind, ...text ? { text } : {} }, said: 'Go', saidSource: { kind: 'person' } }))[2];
		assert.deepStrictEqual([
			wait('permission'), wait('permission', 'Approve: run npm test'), wait('question'), wait('question', 'answer Which branch?'),
			wait('auth'), wait('auth', 'Sign in at example.com'), wait('unknown'), wait('unknown', '  Approval required  ')
		], [
			'Action required: Check the terminal', 'Action required: Approve: run npm test', 'Action required: Check the terminal', 'Action required: answer Which branch?',
			'Action required: Check the terminal', 'Action required: Sign in at example.com', 'Action required: Check the terminal', 'Action required: Approval required'
		]);
	});

	test('VIEW-29, VIEW-38: the last item sent is said without its sender\'s name; two-line cards mark who sent it, from the record\'s source, never from its text, and the single-line list does not; the label says the source in words', () => {
		const sent = (saidSource: RunFacts['saidSource'], said = '📨 Check the build') => {
			const facts = inState('idle', { said, ...saidSource ? { saidSource } : {} });
			const card = cardOf(facts, input), single = cardOf(facts, { ...input, style: 'session' });
			assert.deepStrictEqual([single.line, single.label], [said, card.label]);
			return [card.line, card.label];
		};
		assert.deepStrictEqual([
			sent({ kind: 'person' }), sent({ kind: 'agent', name: 'Maker' }), sent({ kind: 'agent', alias: 'a2' }), sent({ kind: 'commandLine' }),
			sent({ kind: 'facade' })
		], [
			['🧑‍💻 📨 Check the build', 'Ada, a1@devbox, Claude Code, Idle, Last input: 📨 Check the build'],
			['📨 📨 Check the build', 'Ada, a1@devbox, Claude Code, Idle, Last message from agent Maker: 📨 Check the build'],
			['📨 📨 Check the build', 'Ada, a1@devbox, Claude Code, Idle, Last message from agent a2: 📨 Check the build'],
			['📨 📨 Check the build', 'Ada, a1@devbox, Claude Code, Idle, Last message from the command line: 📨 Check the build'],
			['🔔 📨 Check the build', 'Ada, a1@devbox, Claude Code, Idle, Facade Code notification: 📨 Check the build']
		]);
	});

	test('VIEW-30: a result says what follows the notice\'s title, whatever name the title gives; a text without such a title - a notice of 0.1.0 or 0.1.1 has none - is said whole; the label says all of it', () => {
		const notices: readonly (readonly [title: string, rest: string])[] = [
			['Agent Maker (a3@devbox) · Blocked ', 'The CLI is waiting for a response. Use `read_screen` to review the prompt.'],
			['Agent Night shift (2) · Ended? (a4@devbox) · Error ', 'The CLI reported “out of credits”.'],
			['Agent a9@devbox · Ended ', 'The CLI exited with code 0 after a stop request.'],
			['Message m7@devbox to Maker (a3@devbox) · Not delivered ', 'A draft in the message box blocked delivery.'],
			['Message m7@devbox to a3@devbox · Delivery unconfirmed ', 'Facade could not confirm whether the CLI received the message.'],
			['', 'Agent Maker (a3@devbox) · Resting The CLI is resting.'],
			['', 'Maker (a3@devbox) was stopped with signal SIGHUP. Its saved session can be resumed.'],
			['', 'Message m7@devbox to a3@devbox failed. Delivery failed because a draft blocked the input.']
		];
		for (const [title, rest] of notices) {
			const { line, heard } = statusOf(inState('idle', { said: title + rest, saidSource: { kind: 'facade' } }), WORDS);
			assert.deepStrictEqual([line, heard], [`🔔 ${rest}`, `Facade Code notification: ${title}${rest}`]);
		}
		const typed = 'Agent Maker (a3@devbox) · Blocked The CLI is waiting for a response.';
		assert.strictEqual(line(inState('idle', { said: typed, saidSource: { kind: 'person' } }))[2], `🧑‍💻 ${typed}`);
	});

	test('VIEW-24, VIEW-31: Done by either decider - Facade Framework\'s, or the editor\'s layer the model passes - with no dot, New response before anything was sent', () => {
		assert.deepStrictEqual([line(inState('just_done')), line(inState('idle'), true), line(inState('working'), true)],
			[['none', 'New response', 'New response'], ['none', 'New response', 'New response'], ['working', 'Working', 'Working…']]);
	});

	test('VIEW-12, VIEW-38, VIEW-39: a card is its name and full reference, the reference alone in the name\'s style without one; the label says name, reference, Pinned, CLI, state and second line, never a location; the description\'s facts come with it', () => {
		const card = cardOf(inState('working', { pin: 'pin-1', title: '  Fix login  ' }), { ...input, repeated: true, selected: true, session: 'Fix login' });
		const unnamed = cardOf(inState('idle', { name: '  ' }), { ...input, repeated: true });
		assert.deepStrictEqual(card, {
			runId: 'devbox/a1', selected: true, name: 'Ada', reference: 'a1@devbox', nameTag: 'a1', pinned: true,
			avatar: { file: 'avatar-claude.png' }, dot: 'working', stateText: 'Working', line: 'Working…',
			label: 'Ada, a1@devbox, Pinned, Claude Code, Working, Working…', session: 'Fix login', path: '/app', startedAt: 2000, menu
		});
		assert.deepStrictEqual([unnamed.name, unnamed.nameTag, unnamed.pinnable, unnamed.session, unnamed.label],
			['', undefined, true, undefined, 'a1@devbox, Claude Code, Idle, Ready for input']);
	});

	test('avatars: each built-in\'s maker avatar and each robot, files of media/agents; a name with no icon known shows a program\'s (VIEW-15)', () => {
		const builtIns = ['claude', 'codex', 'agy', 'muse', 'opencode', 'pi', 'devin', 'grok', 'kiro-cli', 'qoder', 'omp', 'copilot', 'kimi'];
		assert.deepStrictEqual(builtIns.map(icon => avatarOf(icon)), [
			{ file: 'avatar-claude.png' }, { file: 'avatar-codex.png' }, { file: 'avatar-antigravity.png' }, { file: 'avatar-muse.png' }, { file: 'avatar-opencode.png' }, { file: 'avatar-pi.png' },
			{ file: 'avatar-devin.png' }, { file: 'avatar-grok.png' }, { file: 'avatar-kiro.png' }, { file: 'avatar-qoder.png' }, { file: 'avatar-omp.png' }, { file: 'avatar-copilot.png' }, { file: 'avatar-kimi.png' }
		]);
		// A robot: its face, and its eyes over it, which look toward the pointer
		assert.deepStrictEqual(ROBOT_ICONS.map(icon => avatarOf(icon)), ROBOTS.map(robot => ({ file: `robot-${robot}-face.svg`, eyes: 'robot-eyes.svg' })));
		const root = path.join(__dirname, '..', '..', '..');
		const media = path.join(root, '..', 'media');
		assert.deepStrictEqual([...builtIns, ...ROBOT_ICONS].flatMap(icon => { const { file, eyes } = avatarOf(icon); return [file, ...eyes ? [eyes] : []]; })
			.filter(file => !fs.existsSync(path.join(media, 'agents', file))), []);
		// A name where no icon is known: a built-in's own, else a program's, the whitest robot
		assert.deepStrictEqual([avatarOf('codex'), avatarOf('my-cli')], [{ file: 'avatar-codex.png' }, { file: 'robot-pearl-face.svg', eyes: 'robot-eyes.svg' }]);
		// Pickers: the same images, a built-in's in each theme's variant
		const vscode = {
			ThemeIcon: class { constructor(readonly id: string) { } },
			ThemeColor: class { constructor(readonly id: string) { } },
			Uri: { joinPath: (base: { fsPath: string }, ...parts: string[]) => ({ fsPath: path.join(base.fsPath, ...parts) }) },
			env: { language: 'en' }
		};
		const { cliIcon, cliTerminalIcon } = withModules({ vscode })<typeof PresentationModule>(require.resolve('../ui/presentation'));
		type Images = { readonly light: { readonly fsPath: string }; readonly dark: { readonly fsPath: string } };
		const images = [...builtIns, ...ROBOT_ICONS].map(icon => cliIcon({ fsPath: media } as never, icon) as unknown as Images);
		assert.deepStrictEqual(images.flatMap(image => [image.light?.fsPath, image.dark?.fsPath]).filter(file => !file || !fs.existsSync(file)), []);
		assert.deepStrictEqual((cliIcon({ fsPath: media } as never, 'facade-sky') as unknown as Images).dark.fsPath, path.join(media, 'agents', 'robot-sky.svg'));
		assert.deepStrictEqual(cliIcon({ fsPath: media } as never, 'qwen codex'), cliIcon({ fsPath: media } as never, 'facade-pearl'));
		// Tabs: a registered glyph for each - a built-in's logo, or a robot at its code point in Facade Extension's robot font, which
		// scripts/robot-icons.py draws in ROBOTS' order - and no letter font left
		const manifest = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
		for (const entry of [...builtIns, ...ROBOT_ICONS, 'custom']) {
			const glyph = manifest.contributes.icons[cliTerminalIcon(entry).id].default.fontCharacter;
			assert.strictEqual(tabIconOf(entry), String.fromCodePoint(parseInt(glyph.slice(1), 16)));
		}
		assert.strictEqual(tabIconOf('kimi'), String.fromCodePoint(0xE00D));
		const panel = fs.readFileSync(path.join(root, 'src', 'webview', 'panel.ts'), 'utf8');
		const tabIconMatch = /tabIcon: value => typeof value === 'string' && \/(.+?)\/([a-z]*)\.test\(value\)/.exec(panel);
		assert.ok(tabIconMatch, 'panel.ts validates tabIcon with a regular expression');
		const tabIconPattern = new RegExp(tabIconMatch[1], tabIconMatch[2]);
		for (const entry of [...builtIns, ...ROBOT_ICONS, 'custom']) {
			const icon = tabIconOf(entry);
			assert.ok(icon && tabIconPattern.test(icon), `${entry}'s tabIcon (${icon}) passes panel.ts validation`);
		}
		for (const invalid of ['\uE000', '\uE00E', '\uE1FF', '\uE210', '\uE00D\uE200']) {
			assert.ok(!tabIconPattern.test(invalid));
		}
		for (const cli of builtIns) {
			const icon = cliTerminalIcon(cli);
			assert.strictEqual(icon.id, `facade-cli-${cli}`);
			assert.ok(manifest.contributes.icons[icon.id], `${cli}'s terminal icon is registered`);
		}
		const robots = ROBOTS.map((robot, index) => [`facade-robot-${robot}`,
			{ description: '%icon.robot%', default: { fontPath: './media/robots.woff', fontCharacter: `\\${(0xE200 + index).toString(16).toUpperCase()}` } }]);
		assert.deepStrictEqual(Object.entries(manifest.contributes.icons).filter(([id]) => id.startsWith('facade-robot-')), robots);
		assert.deepStrictEqual(Object.keys(manifest.contributes.icons).filter(id => id.startsWith('facade-letter-')), []);
		assert.deepStrictEqual(ROBOT_ICONS.map(icon => cliTerminalIcon(icon).id), ROBOTS.map(robot => `facade-robot-${robot}`));
		assert.strictEqual(cliTerminalIcon('qwen codex').id, 'facade-robot-pearl');
		const script = fs.readFileSync(path.join(root, 'scripts', 'robot-icons.py'), 'utf8');
		assert.deepStrictEqual([...script.matchAll(/\("(\w+)", "#[0-9A-F]{6}", "#[0-9A-F]{6}"\)/g)].map(match => match[1]), ROBOTS);
		assert.ok(fs.statSync(path.join(root, 'media', 'robots.woff')).isFile());
		// A card: its entry's icon where the panel is told it, else its name's default
		const cardFor = (more: Partial<RunFacts>, icon?: string) => cardOf(run(more), { ...input, ...icon ? { icon } : {} });
		assert.deepStrictEqual([cardFor({}).avatar, cardFor({ cli: 'my-cli', displayName: 'my-cli' }).avatar, cardFor({ cli: 'my-cli', displayName: 'my-cli' }, 'facade-pearl').avatar, cardFor({}, 'facade-red').avatar],
			[{ file: 'avatar-claude.png' }, ...['pearl', 'pearl', 'red'].map(robot => ({ file: `robot-${robot}-face.svg`, eyes: 'robot-eyes.svg' }))]);
	});
	test('a custom kimi entry keeps its icon and unknown icons use pearl (VIEW-15, VIEW-16, TAB-13)', () => {
		const facts = run({ cli: 'kimi', displayName: 'kimi', command: 'my-tool' });
		const { entryIcon } = withModules({
			vscode: {},
			fs: { readFileSync: () => JSON.stringify({ clis: { kimi: { type: 'custom', program: 'my-tool', icon: configured } } }) }
		})<typeof import('../host/framework/settings')>(require.resolve('../host/framework/settings'));
		let configured: string | undefined;
		for (configured of [undefined, 'facade-blue', 'future-icon']) {
			const icon = entryIcon('facade.json', facts.cli);
			const expected = configured === 'facade-blue' ? 'facade-blue' : 'facade-pearl';
			assert.deepStrictEqual(cardOf(facts, { ...input, icon }).avatar, avatarOf(expected));
			assert.strictEqual(cardOf(facts, { ...input, icon, style: 'session' }).tabIcon, tabIconOf(expected));
		}
		assert.strictEqual(cardOf(facts, { ...input, style: 'session' }).tabIcon, '\uE00D');
	});
});
