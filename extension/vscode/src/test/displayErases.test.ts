/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import { Terminal } from '@xterm/headless';
import { DisplayErases, IN_PLACE_ERASE } from '../base/displayErases';

/** Kiro's redraw after a resize: the saved lines erased, the display erased, then its whole frame. */
const KIRO_REDRAW = '\x1b[?2026h\x1b[3J\x1b[2J\x1b[H';

/**
 * A headless xterm.js, the editor terminal's own parser, with the editor's `scrollOnEraseInDisplay`. The reference one erases
 * in place exactly the sequences xterm.js itself reads as `ED` with first parameter 2: its own erase is the measure.
 */
function terminal(reference = false, cols = 10, rows = 5) {
	const term = new Terminal({ cols, rows, scrollback: 50, scrollOnEraseInDisplay: true, allowProposedApi: true, logLevel: 'off' });
	const core = (term as unknown as { _core: { writeSync?(data: string): void } })._core;
	const titles: string[] = [];
	const replies: string[] = [];
	let erases = 0;
	term.onTitleChange(title => titles.push(title));
	term.onData(data => replies.push(data));
	if (reference) {
		term.parser.registerCsiHandler({ final: 'J' }, params => {
			erases += params[0] === 2 ? 1 : 0;
			term.options.scrollOnEraseInDisplay = params[0] !== 2;
			return false;
		});
		term.parser.registerCsiHandler({ prefix: '?', final: 'J' }, () => {
			term.options.scrollOnEraseInDisplay = true;
			return false;
		});
	}
	return {
		// Parsed at once where xterm.js still offers it; nothing to write writes nothing, as an empty write's callback may never come
		write: async (data: string) => {
			if (!data) {
				return;
			}
			if (core.writeSync) {
				core.writeSync(data);
				return;
			}
			await new Promise<void>(resolve => term.write(data, resolve));
		},
		erases: () => erases,
		history: () => term.buffer.normal.baseY,
		/** Every line of both buffers cell by cell - text, width, colours, attributes - its wrap, the cursors, the titles and answers. */
		state: () => {
			const cell = term.buffer.normal.getNullCell();
			const buffers = [term.buffer.normal, term.buffer.alternate].map(buffer => {
				const lines: string[] = [];
				for (let y = 0; y < buffer.length; y++) {
					const line = buffer.getLine(y)!;
					const cells: string[] = [];
					for (let x = 0; x < term.cols; x++) {
						line.getCell(x, cell);
						cells.push([cell.getChars(), cell.getWidth(), cell.getFgColorMode(), cell.getFgColor(), cell.getBgColorMode(), cell.getBgColor(),
							cell.isBold(), cell.isInverse(), cell.isUnderline(), cell.isDim()].join(','));
					}
					lines.push(`${line.isWrapped ? 'wrapped ' : ''}${cells.join('|')}`);
				}
				return { baseY: buffer.baseY, cursor: [buffer.cursorX, buffer.cursorY], lines };
			});
			return { active: term.buffer.active.type, buffers, titles, replies };
		},
	};
}

/** The editor's terminal written `before`, then `after` through one {@link DisplayErases} in `chunks`, against the reference written the same bytes as they came. */
async function compare(before: string, chunks: readonly string[]): Promise<{ wanted: unknown; got: unknown; erases: number; written: string }> {
	const reference = terminal(true);
	const editor = terminal();
	const erases = new DisplayErases();
	await reference.write(before);
	await editor.write(before);
	let written = '';
	for (const chunk of chunks) {
		await reference.write(chunk);
		const shown = erases.shown(chunk);
		written += shown;
		await editor.write(shown);
	}
	return { wanted: reference.state(), got: editor.state(), erases: reference.erases(), written };
}

/** `after` written whole and cut in two at each position: each time, the same as the terminal's own erase in place. */
async function assertInPlace(name: string, before: string, after: string): Promise<void> {
	for (let at = 0; at < after.length; at++) {
		const chunks = at === 0 ? [after] : [after.slice(0, at), after.slice(at)];
		const { wanted, got } = await compare(before, chunks);
		assert.deepStrictEqual(got, wanted, `${name}, cut at ${at}`);
	}
}

const rows = (count: number, tag = 'r') => Array.from({ length: count }, (_, i) => `${tag}${i}`.padEnd(6, '.')).join('\r\n');
const at = (row: number, column: number) => `\x1b[${row + 1};${column + 1}H`;

suite('A full display erase is written to an editor terminal as an erase in place (TAB-45)', () => {

	test('Kiro\'s redraw after a resize leaves one frame and no old one in the history, where the editor\'s own erase kept the old frame above it', async () => {
		const welcome = rows(20, 'old') + '\r\n' + rows(5, 'welcome') + at(2, 3);
		const redraw = KIRO_REDRAW + rows(5, 'frame') + '\x1b[?2026l';
		const plain = terminal();
		await plain.write(welcome);
		await plain.write(redraw);
		const before = plain.state().buffers[0];
		assert.ok(before.baseY > 0 && before.lines.slice(0, before.baseY).some(line => line.startsWith('w,')), 'unchanged, the erase scrolls the welcome into the history');
		const { wanted, got } = await compare(welcome, [redraw]);
		assert.deepStrictEqual(got, wanted);
		const shown = got as ReturnType<ReturnType<typeof terminal>['state']>;
		assert.strictEqual(shown.buffers[0].baseY, 0, 'nothing in the history');
		assert.ok(!shown.buffers[0].lines.some(line => line.startsWith('w,')), 'no welcome left');
		await assertInPlace('Kiro\'s redraw', welcome, redraw);
	});

	test('the erased cells and the cursor are the terminal\'s own erase in place: the cursor on the second row and elsewhere, a background colour, wrapped lines, history, the alternate screen, a saved cursor', async () => {
		for (const [row, column] of [[1, 0], [1, 3], [0, 0], [2, 9], [4, 5]]) {
			await assertInPlace(`cursor ${row},${column}`, rows(5) + at(row, column), '\x1b[2JX');
		}
		for (const colour of ['44', '48;5;100', '48;2;1;2;3', '7']) {
			await assertInPlace(`SGR ${colour}`, rows(5) + at(1, 3) + `\x1b[${colour}m`, '\x1b[2JX\x1b[0mY');
		}
		await assertInPlace('wrapped lines', 'abcdefghijklmnopqrstuvwxy\r\nabcdefghijkl' + at(1, 4), '\x1b[2JX');
		await assertInPlace('history', rows(20, 'h') + '\r\n' + rows(5) + at(2, 2), '\x1b[2JX');
		await assertInPlace('history ending in wrapped lines', rows(8, 'h') + '\r\n' + 'z'.repeat(14) + at(0, 0), '\x1b[2JX');
		await assertInPlace('alternate screen', rows(8, 'n') + '\x1b[?1049h' + rows(5, 'a') + at(1, 3), '\x1b[2JX\x1b[?1049lY');
		await assertInPlace('saved cursor', rows(5) + at(3, 3) + '\x1b7' + at(1, 1), '\x1b[2J\x1b8X');
		await assertInPlace('scroll region in origin mode', rows(5) + '\x1b[2;4r\x1b[?6h' + at(1, 2), '\x1b[2JX\x1b[?6l\x1b[r');
	});

	test('only what the terminal reads as ED 2 is rewritten, wherever it starts; CSI 3 J, CSI ? 2 J and the rest come as they are', async () => {
		const before = rows(5) + at(1, 3);
		const cases: readonly [string, number][] = [
			['\x1b[2J', 1], ['\x9b2J', 1], ['\x1b[0002J', 1], ['\x1b[2;3J', 1], ['\x1b[2:1J', 1], ['\x1b[2;J', 1],
			// The controls inside run where they come, before the erase
			['\x1b[2\nJ', 1], ['\x1b\n[2J', 1], ['\x1b[2\x7fJ', 1], ['\x1b[2\x1b[2J', 1],
			// A string ends at ESC, and is left unended at C1 CSI
			['\x1b]2;title\x1b[2J', 1], ['\x1b]2;title\x9b2J', 1], ['\x1bP$qm\x1b[2J', 1], ['\x1bP$qm\x9b2J', 1], ['\x1b_x\x1b[2J', 1],
			['\x1bXx\x1b[2J', 1], ['\x1b^x\x9b2J', 1], ['\x1b]8;;https://example.com\x9b2Jlink', 1],
			['\x1b[3J', 0], ['\x1b[?2J', 0], ['\x1b[J', 0], ['\x1b[1J', 0], ['\x1b[20J', 0], ['\x1b[12J', 0], ['\x1b[:2J', 0], ['\x1b[;2J', 0],
			['\x1b[>2J', 0], ['\x1b[2?J', 0], ['\x1b[2 J', 0], ['\x1b[2\x18J', 0], ['\x1b[2\x1aJ', 0], ['\x1b[2éJ', 0], ['\x1b[2K', 0],
		];
		for (const [after, count] of cases) {
			const { wanted, got, erases, written } = await compare(before, [after + 'X']);
			assert.strictEqual(erases, count, `${JSON.stringify(after)}: the terminal's own count`);
			assert.strictEqual(written.split(IN_PLACE_ERASE).length - 1, count, `${JSON.stringify(after)} written ${JSON.stringify(written)}`);
			assert.deepStrictEqual(got, wanted, JSON.stringify(after));
		}
	});

	test('only the parameters of a sequence cut off at the end of a write wait for the next, which do nothing until its final byte; a reset drops them, and more than 256 go as they come', () => {
		const erases = new DisplayErases();
		assert.strictEqual(erases.shown('a\x1b'), 'a\x1b');
		assert.strictEqual(erases.shown('\r['), '\r[', 'the controls after ESC run at once');
		assert.strictEqual(erases.shown('2'), '');
		assert.strictEqual(erases.shown('\nJb'), `\n${IN_PLACE_ERASE}b`);
		assert.strictEqual(erases.shown('\x1b[2;'), '\x1b[');
		erases.reset();
		assert.strictEqual(erases.shown('J'), 'J', 'a screen drawn anew stands for what was cut off');
		assert.strictEqual(erases.shown('\x1b[2;'), '\x1b[');
		assert.strictEqual(erases.shown('5H'), '2;5H');
		const long = '\x1b[' + '0'.repeat(300);
		assert.strictEqual(erases.shown(long), long);
		assert.strictEqual(erases.shown('2J'), '2J');
		assert.strictEqual(erases.shown('\x1b[3'), '\x1b[3', 'what can no longer be ED 2 is not held');
	});
});
