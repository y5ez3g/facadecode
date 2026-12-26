/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// The full display erases a CLI writes to an editor terminal, written as erases in place (TAB-45). VS Code creates its
// terminal (xterm.js) with `scrollOnEraseInDisplay`: an ordinary `CSI 2 J` then scrolls the rows down to the last one with
// text into the history, where Facade Framework's screen clears them in place. Kiro writes `CSI 3 J`, `CSI 2 J` and its whole
// frame after each resize, so each resize left its last frame above the new one. Erasing above the cursor and then below it
// clears the same cells, in the same colours, and keeps the cursor, its saved position, the modes and the history.
//
// xterm.js reads a control sequence from ESC [ or C1 CSI wherever either comes: ESC ends a string - OSC, DCS, APC, SOS or PM -
// and C1 CSI leaves one unended. So no string is followed here, and each such sequence is read as xterm.js reads it. It runs
// the C0 controls after ESC and inside the sequence as they come, and leaves the sequence at CAN, SUB, ESC, another C1 control
// or a character past U+009F. It reads the parameters with zero for an empty one, and `ED` takes the first, sub-parameters
// apart; a prefix (`<`, `=`, `>`, `?`) or an intermediate makes another sequence. Everything is written as it comes but the
// parameter characters, which do nothing until the final byte: they wait for it, and for a full display erase `1J` and
// `ESC [ J` take their place and the final's. The sequence keeps its own ESC [ or C1 CSI, so it ends a string, or not, as it did.

/** What takes the place of a full display erase's parameters and final byte: erase above the cursor, then below it. */
export const IN_PLACE_ERASE = '1J\x1b[J';
/** The most parameter characters held for a final byte: more are no erase a CLI writes, and are written as they come. */
const MOST_HELD = 256;

const ESC = 0x1b;

/** Whether xterm.js runs `code` after ESC or inside a control sequence and stays in it: a C0 control but CAN, SUB and ESC, or DEL, which it ignores. */
function isControl(code: number): boolean {
	return code <= 0x17 || code === 0x19 || (code >= 0x1c && code <= 0x1f) || code === 0x7f;
}

/** Where the output stands: outside a control sequence, after ESC, or in a CSI's parameters. */
const enum State { Ground, Escape, Parameters }
/** What the first parameter read so far is: none or zeros, zeros and then one 2, or anything else. */
const enum First { Zero, Two, Other }

/** One editor terminal's output, with each full display erase written as an erase in place. */
export class DisplayErases {
	private state = State.Ground;
	/** The parameter characters of the CSI the output is in, held for its final byte, and what its first parameter is. */
	private parameters = '';
	private first = First.Zero;
	private firstRead = false;

	/** The terminal opened anew or went, or is to be drawn from a reset: a sequence in progress is dropped, and nothing is held for it. */
	reset(): void {
		this.state = State.Ground;
		this.parameters = '';
	}

	/**
	 * What of `data`, written after what came before, the terminal is to be written: all of it, but each control sequence the
	 * terminal reads as `ED` with first parameter 2 goes with {@link IN_PLACE_ERASE} for its parameters and final byte. The
	 * parameters of a sequence that could still be one wait for its final byte, in the next write if this one ends first.
	 */
	shown(data: string): string {
		const length = data.length;
		let shown = '';
		// Where the part of `data` not yet shown starts, where the reading is, and where the next ESC and C1 CSI are
		let from = 0;
		let at = 0;
		let nextEsc = -2;
		let nextCsi = -2;
		while (at < length) {
			if (this.state === State.Ground) {
				if (nextEsc !== -1 && nextEsc < at) {
					nextEsc = data.indexOf('\x1b', at);
				}
				if (nextCsi !== -1 && nextCsi < at) {
					nextCsi = data.indexOf('\x9b', at);
				}
				const start = nextEsc < 0 ? nextCsi : nextCsi < 0 ? nextEsc : Math.min(nextEsc, nextCsi);
				if (start < 0) {
					break;
				}
				at = start + 1;
				if (data.charCodeAt(start) === ESC) {
					this.state = State.Escape;
				} else {
					this.enterParameters();
				}
				continue;
			}
			const code = data.charCodeAt(at);
			if (this.state === State.Escape) {
				if (isControl(code)) {
					at++;
				} else if (code === 0x5b) {
					at++;
					this.enterParameters();
				} else {
					// No CSI: this character is read again outside a sequence
					this.state = State.Ground;
				}
				continue;
			}
			if (isControl(code)) {
				// Run where it comes, before the parameters held
				at++;
			} else if ((code >= 0x30 && code <= 0x39) || code === 0x3a || code === 0x3b) {
				shown += data.slice(from, at);
				this.parameters += data[at];
				from = ++at;
				if (code === 0x3a || code === 0x3b) {
					this.firstRead = true;
				} else if (!this.firstRead) {
					this.first = this.first === First.Zero && code === 0x30 ? First.Zero : this.first === First.Zero && code === 0x32 ? First.Two : First.Other;
				}
				if (this.first === First.Other || (this.firstRead && this.first === First.Zero) || this.parameters.length > MOST_HELD) {
					// No full display erase, or none a CLI writes: what was held goes, and the rest as it comes
					shown += this.parameters;
					this.parameters = '';
					this.state = State.Ground;
				}
			} else if (code >= 0x40 && code <= 0x7e) {
				shown += data.slice(from, at) + (code === 0x4a && this.first === First.Two ? IN_PLACE_ERASE : this.parameters + data[at]);
				this.parameters = '';
				from = ++at;
				this.state = State.Ground;
			} else {
				// A prefix, an intermediate, or what leaves the sequence or starts another: what was held goes, and this character
				// is read again outside a sequence
				shown += data.slice(from, at) + this.parameters;
				this.parameters = '';
				from = at;
				this.state = State.Ground;
			}
		}
		return shown + data.slice(from);
	}

	private enterParameters(): void {
		this.state = State.Parameters;
		this.parameters = '';
		this.first = First.Zero;
		this.firstRead = false;
	}
}
