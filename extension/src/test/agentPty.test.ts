/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import type * as AgentPtyModule from '../host/terminal/agentPty';
import type { ScreenBinding } from '../host/terminal/agentPty';
import { TerminalReplies } from '../base/terminalReplies';
import { TestEmitter, withModules } from './withModules';

const COLOURS = '\x1b]10;?\x1b\\\x1b]11;?\x1b\\';
const ANSWERED = '\x1b]10;rgb:cccc/cccc/cccc\x1b\\\x1b]11;rgb:1919/1a1a/1b1b\x1b\\';

suite('An editor terminal\'s answers reach the program only as the answer it waits for (TAB-23)', () => {

	// Codex, made behind other tabs, asked its terminal's colours; VS Code drew the question - and answered it - once the tab was
	// opened, minutes later: Codex read an Escape and `]10;rgb:cccc/cccc/cccc\]11;rgb:1919/1a1a/1b1b\` in its input (2026-11-03).
	// Codex waits 200 to 300 ms: through the window and ptyd, even a prompt answer of VS Code's can pass that on a busy machine
	test('an editor\'s colour report never reaches the program, however soon it comes: it tells the window its colours, which ptyd answers with', () => {
		const learned: string[] = [];
		const replies = new TerminalReplies((osc, rgb) => learned.push(`${osc} ${rgb}`));
		replies.wrote(`Codex starting${COLOURS}`, 1_000);
		assert.strictEqual(replies.typed(ANSWERED, 1_000 + 20), '', 'at once');
		assert.strictEqual(replies.typed(`a${ANSWERED}b`, 90_000), 'ab', 'late, the keys around it kept');
		// The cursor colour, a palette entry, BEL as well as ST
		assert.strictEqual(replies.typed('\x1b]12;rgb:ffff/ffff/ffff\x07\x1b]4;1;rgb:cd/31/31\x07', 100_000), '');
		assert.deepStrictEqual(learned, ['10 cccc/cccc/cccc', '11 1919/1a1a/1b1b', '10 cccc/cccc/cccc', '11 1919/1a1a/1b1b', '12 ffff/ffff/ffff']);
	});

	test('what ptyd answers itself never comes from the editor too; what only the editor knows comes when prompt; keys, pastes and mouse reports go through', () => {
		const replies = new TerminalReplies();
		// Device attributes, status, modes and settings: ptyd's headless terminal answered them as they were asked
		for (const answer of ['\x1b[?1;2c', '\x1b[>0;276;0c', '\x1b[0n', '\x1b[?2004;2$y', '\x1b[4;2$y', '\x1bP1$r0m\x1b\\', '\x1b[?3;5R']) {
			assert.strictEqual(replies.typed(answer, 1), '', JSON.stringify(answer));
		}
		// A cursor position answers a cursor question ptyd answered; with none asked it is a key - Ctrl+F3
		replies.wrote('\x1b[6n', 10);
		assert.strictEqual(replies.typed('\x1b[24;1R', 20), '');
		assert.strictEqual(replies.typed('\x1b[1;5R', 30), '\x1b[1;5R');
		// The kitty keyboard flags, the terminal's name, its unit and its size: the editor's own, when prompt
		replies.wrote('\x1b[?u\x1b[>q\x1b[=c\x1b[14t', 100);
		const own = '\x1b[?1u\x1bP>|xterm.js(6.1.0)\x1b\\\x1bP!|00000000\x1b\\\x1b[4;720;1280t';
		assert.strictEqual(replies.typed(own, 150), own);
		assert.strictEqual(replies.typed(own, 100_000), '', 'none asked any more');
		// Keys - kitty's too - a bracketed paste, a focus report and mouse reports are the person's
		const typed = 'hi\r\x1b[A\x1b[13;2u\x1b[200~text\x1b[201~\x1b[I\x1b[<0;10;5M\x1b[<0;10;5m\x1bOR';
		assert.strictEqual(replies.typed(typed, 200_000), typed);
	});

	test('a question of the editor\'s own it never answered stands for no later answer; a terminal gone takes its questions with it, so a modified F3 is a key again', () => {
		const replies = new TerminalReplies();
		// XTWINOPS: VS Code answers 14t, its size in pixels, and not 11t; an 11t long unanswered does not take the 14t answer's place
		replies.wrote('\x1b[11t', 1_000);
		replies.wrote('\x1b[14t', 10_000);
		assert.strictEqual(replies.typed('\x1b[4;720;1280t', 10_050), '\x1b[4;720;1280t');
		// A cursor question the terminal never answered - it went first - leaves the person's Ctrl+F3 their key
		replies.wrote('\x1b[6n', 20_000);
		replies.reset();
		assert.strictEqual(replies.typed('\x1b[1;5R', 30_000), '\x1b[1;5R');
	});
});

suite('An agent\'s terminal draws its run as it stands, from its screen (TAB-7)', () => {
	const made: { dispose(): void }[] = [];
	teardown(() => { made.splice(0).forEach(each => each.dispose()); });
	const load = () => {
		const vscode = { EventEmitter: TestEmitter };
		const module = withModules({ vscode })<typeof AgentPtyModule>(require.resolve('../host/terminal/agentPty'));
		const pty = new module.AgentPty('Ada');
		made.push(pty);
		// What reaches the editor's terminal of the run, Facade Extension's own colour questions aside
		const drawn: string[] = [];
		pty.onDidWrite(data => { if (!data.startsWith('\x1b]10;?')) { drawn.push(data); } });
		// The screens Facade Framework sends each watch, as the test says, and what reaches the run's process
		const taken: ((screen: string, seq: number) => void)[] = [];
		const typed: string[] = [];
		const binding: ScreenBinding = {
			watchScreen: draw => {
				taken.push((screen, seq) => draw({ screen, seq }));
				return { dispose: () => undefined };
			},
			input: data => typed.push(data),
			resize: () => undefined
		};
		return { pty, drawn, taken, typed, binding };
	};

	test('output that comes while it is not open is never kept for it: it opens on the run\'s screen, with no question asked before', () => {
		const { pty, drawn, taken, binding } = load();
		pty.bind(binding);
		pty.output(4, `Codex asks: ${COLOURS}`);
		pty.output(5, 'more');
		assert.strictEqual(taken.length, 0, 'no screen is watched for a terminal not open');
		pty.open({ columns: 80, rows: 24 });
		assert.deepStrictEqual(drawn, [], 'the run\'s output is not kept for it');
		assert.strictEqual(taken.length, 1);
		taken[0]('the screen at 5', 5);
		pty.output(6, 'live');
		assert.strictEqual(drawn.join(''), 'the screen at 5live');
		assert.ok(!drawn.join('').includes(COLOURS), 'the question asked while it was not open never reaches it');
	});

	test('how its process ended follows its last screen: a run that ended while its terminal was not open shows it after the screen it opens on, and again after a screen drawn anew', () => {
		const { pty, drawn, taken, binding } = load();
		pty.bind(binding);
		pty.exited('[Agent process exited with code 1]');
		assert.strictEqual(drawn.length, 0);
		pty.open({ columns: 80, rows: 24 });
		taken[0]('final screen', 3);
		const first = drawn.join('');
		assert.ok(/final screen\r\n\x1b\[2m\[Agent process exited with code 1\]\x1b\[0m\r\n$/.test(first), JSON.stringify(first));
		assert.strictEqual(first.split('exited with code 1').length, 2, 'said once');
		// Its terminal relaunched: the screen is drawn anew, and the line after it again
		pty.close();
		pty.open({ columns: 80, rows: 24 });
		taken[taken.length - 1]('final screen', 3);
		const again = drawn.join('').slice(first.length);
		assert.ok(again.startsWith('final screen') && again.endsWith('[Agent process exited with code 1]\x1b[0m\r\n'), JSON.stringify(again));
	});

	test('a terminal closed keeps nothing for later; opened again, it takes the screen anew', () => {
		const { pty, drawn, taken, binding } = load();
		pty.open({ columns: 80, rows: 24 });
		pty.bind(binding);
		taken[0]('screen', 1);
		pty.close();
		const before = drawn.length;
		pty.output(2, COLOURS);
		assert.strictEqual(drawn.length, before, 'nothing written to a terminal that is gone');
		pty.open({ columns: 80, rows: 24 });
		assert.strictEqual(taken.length, 2);
		taken[1]('screen at 2', 2);
		assert.ok(!drawn.join('').includes(COLOURS));
		assert.ok(drawn.join('').endsWith('screen at 2'));
	});

	test('mouse settings its CLI writes again that change nothing never reach the terminal, which would stop a drag in progress; a terminal opened anew takes them with its screen (TAB-18)', () => {
		const { pty, drawn, taken, binding } = load();
		const mouse = '\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h';
		pty.open({ columns: 80, rows: 24 });
		pty.bind(binding);
		taken[0](`\x1b[?1049h\x1b[Hscreen\x1b[?1003h\x1b[?1006h`, 1);
		// Claude Code's first input after five seconds without any brings its settings again, with the other modes it keeps
		pty.output(2, `\x1b(B\x0f\x1b[?2004h${mouse}`);
		assert.strictEqual(drawn[drawn.length - 1], '\x1b(B\x0f\x1b[?2004h');
		pty.output(3, mouse);
		pty.output(4, 'next frame');
		assert.strictEqual(drawn[drawn.length - 1], 'next frame', 'a write of nothing else is not made at all');
		// Opened anew, it starts from the default mouse: the screen drawn sets it, and the same settings again go nowhere
		pty.close();
		pty.open({ columns: 80, rows: 24 });
		taken[1]('\x1b[?1049h\x1b[Hscreen at 4\x1b[?1003h\x1b[?1006h', 4);
		assert.ok(drawn[drawn.length - 1].endsWith('screen at 4\x1b[?1003h\x1b[?1006h'), JSON.stringify(drawn[drawn.length - 1]));
		pty.output(5, `${mouse}after`);
		assert.strictEqual(drawn[drawn.length - 1], 'after');
	});

	test('a full display erase its CLI writes reaches the terminal as an erase in place, whole or cut off; the erase of the history and the selective erase come as they are, and a screen drawn anew drops what was cut off (TAB-45)', () => {
		const { pty, drawn, taken, binding } = load();
		pty.open({ columns: 80, rows: 24 });
		pty.bind(binding);
		taken[0]('\x1b[Hscreen', 1);
		// Kiro's redraw after a resize
		pty.output(2, '\x1b[?2026h\x1b[3J\x1b[2J\x1b[Hframe');
		assert.strictEqual(drawn[drawn.length - 1], '\x1b[?2026h\x1b[3J\x1b[1J\x1b[J\x1b[Hframe');
		pty.output(3, 'a\x1b[2');
		assert.strictEqual(drawn[drawn.length - 1], 'a\x1b[', 'its parameters wait for its final byte');
		pty.output(4, 'Jb\x1b[?2J');
		assert.strictEqual(drawn[drawn.length - 1], '1J\x1b[Jb\x1b[?2J');
		pty.output(5, '\x1b[2');
		taken[0]('\x1b[Hscreen at 6', 6);
		pty.output(7, 'J');
		assert.strictEqual(drawn[drawn.length - 1], 'J');
	});

	test('a screen sent to the watch of an opening before the last is not drawn: the last opening\'s screen and what comes after it are (TAB-23)', () => {
		const { pty, drawn, taken, binding } = load();
		pty.bind(binding);
		pty.open({ columns: 80, rows: 24 });
		pty.close();
		pty.open({ columns: 80, rows: 24 });
		assert.strictEqual(taken.length, 2);
		taken[0]('<S1>', 1);
		taken[1]('<S2>', 2);
		pty.output(3, '<C>');
		const shown = drawn.join('');
		assert.ok(shown.endsWith('<S2><C>') && !shown.includes('<S1>'), JSON.stringify(shown));
	});

	test('it asks the editor\'s terminal for its colours as it opens; what the editor answers for the program reaches the run but keys, and its colours go to the window', () => {
		const learned: string[] = [];
		const vscode = { EventEmitter: TestEmitter };
		const module = withModules({ vscode })<typeof AgentPtyModule>(require.resolve('../host/terminal/agentPty'));
		const pty = new module.AgentPty('Ada', () => false, (osc, rgb) => learned.push(`${osc} ${rgb}`));
		made.push(pty);
		const drawn: string[] = [];
		pty.onDidWrite(data => drawn.push(data));
		const { taken, typed, binding } = load();
		pty.open({ columns: 80, rows: 24 });
		assert.strictEqual(drawn.join(''), '\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b]12;?\x1b\\', 'the window\'s own questions');
		pty.bind(binding);
		taken[0]('', 0);
		pty.output(1, COLOURS);
		pty.handleInput(ANSWERED);
		pty.handleInput('\x1b[?1;2c');
		pty.handleInput('hello\r');
		assert.deepStrictEqual([typed, learned], [['hello\r'], ['10 cccc/cccc/cccc', '11 1919/1a1a/1b1b']]);
	});

	test('the editor\'s answers to the window\'s own colour questions - as a tab opens, as the theme changes - reach no program (TAB-23)', () => {
		const { pty, taken, typed, binding } = load();
		pty.bind(binding);
		pty.open({ columns: 80, rows: 24 });
		taken[0]('', 0);
		const own = `${ANSWERED}\x1b]12;rgb:bfbf/bfbf/bfbf\x1b\\`;
		pty.handleInput(own);
		// A theme change asks again
		pty.askColours();
		pty.handleInput(own);
		assert.deepStrictEqual(typed, []);
	});
});

suite('An agent\'s tab is titled by its agent until the person names it (TAB-11, TAB-12, TAB-14)', () => {
	const made: { dispose(): void }[] = [];
	teardown(() => { made.splice(0).forEach(each => each.dispose()); });
	/** An agent's terminal whose frame stands still, as under reduced motion, and the titles it gives its tab. */
	const load = (name: string) => {
		const vscode = { EventEmitter: TestEmitter };
		const module = withModules({ vscode })<typeof AgentPtyModule>(require.resolve('../host/terminal/agentPty'));
		const pty = new module.AgentPty(name, () => true);
		made.push(pty);
		const titles: string[] = [];
		pty.onDidChangeName(title => titles.push(title));
		return { pty, titles };
	};
	/** What the editor's open of the pseudoterminal is done with, and what comes at once after it. */
	const opened = () => Promise.resolve();

	test('TAB-12: a tab is created under the agent\'s name, or its reference without one, and told its title only once the editor has opened it', async () => {
		const { pty, titles } = load('Ada');
		pty.label('a7@devbox', false);
		const unnamed = load('  ').pty;
		unnamed.label('a8@devbox', false);
		assert.deepStrictEqual([pty.creationName(), unnamed.creationName()], ['Ada', 'a8@devbox']);
		pty.spin(true);
		pty.open({ columns: 80, rows: 24 });
		assert.deepStrictEqual(titles, [], 'nothing is said while the editor opens it');
		await opened();
		assert.deepStrictEqual(titles, ['⠋ Ada']);
	});

	test('TAB-12, AGENT-11, TAB-14: a title the person gives the tab is theirs until it closes - no name and no spinner frame said over it, theirs given again over a title of its own that comes after it, and the agent keeps its name - while its own titles, late or after a frame, are not theirs; the agent\'s next tab is titled again', async () => {
		const { pty, titles } = load('Ada');
		pty.label('a7@devbox', false);
		pty.creationName();
		pty.open({ columns: 80, rows: 24 });
		await opened();
		pty.spin(true);
		pty.rename('Bea');
		// The editor shows what was said in its order, late; its own first name and a frame before a name said are the tab's own
		for (const title of ['Ada', '⠋ Ada', '⠋ Bea', 'Bea', '⠙ Bea']) {
			pty.shown(title);
		}
		pty.spin(false);
		const before = titles.splice(0);
		pty.shown('Build');
		pty.spin(true);
		pty.rename('Cy');
		pty.label('a7@devbox', true);
		pty.spin(false);
		// A frame said before theirs reaches the tab after it, as Cursor lets one; then the person names the tab anew
		pty.shown('⠙ Bea');
		pty.shown('Build');
		pty.shown('Build 2');
		pty.rename('Dee');
		const named = titles.splice(0);
		pty.close();
		const next = pty.creationName();
		pty.open({ columns: 80, rows: 24 });
		await opened();
		assert.deepStrictEqual([before, named, next, titles], [['Ada', '⠋ Ada', '⠋ Bea', 'Bea'], ['Build'], 'Dee · a7@devbox', ['Dee · a7@devbox']]);
	});
});
