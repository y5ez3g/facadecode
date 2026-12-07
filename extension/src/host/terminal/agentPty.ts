/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import { DisplayErases } from '../../base/displayErases';
import { MouseModes } from '../../base/mouseModes';
import { MouseReports } from '../../base/mouseReports';
import { TerminalReplies } from '../../base/terminalReplies';
import { SPINNER_FRAMES as FRAMES, spunName } from '../../base/tabSpinner';
import type { Disposable } from '../../core/ports';

/** The most output an unopened terminal keeps for its first draw; beyond it, the run's screen is taken anew as it opens. */
const MOST_UNOPENED = 8 * 1024 * 1024;

/** The window's own questions for an editor terminal's colours: foreground, background and cursor (OSC 10, 11, 12). */
const COLOUR_QUESTIONS = '\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b]12;?\x1b\\';

/** The most names said for a tab that are still told from a person's as the tab shows them: far more than are ever on their way. */
const MOST_SAID = 32;

/** How often a working agent's tab turns its spinner to the next frame (TAB-14). */
const FRAME_MS = 100;

/** A tab title as the editor shows it, which drops line breaks and tabs from what it is given (TAB-12). */
function shownAs(title: string): string {
	return title.replace(/[\n\r\t]/g, '');
}

/**
 * What an agent's tab showing a title means (TAB-12): `reset`, the editor naming it by the name its terminal was created
 * with, as it does after each open of its pseudoterminal; or the name a person gave the tab.
 */
export type TabShown = 'reset' | { readonly renamed: string };

/** A run's screen: the number of the last output in it, and the size the run has where known. */
export interface RunScreen {
	readonly screen: string;
	readonly seq: number;
	readonly cols?: number;
	readonly rows?: number;
}

/**
 * What an agent terminal shows of its run's process: a screen stream with complete redraws from Facade Framework (TAB-25), and
 * what it types. Facade Framework answers the program's terminal queries itself: the editor terminal's answers to them are kept from
 * the program (TAB-23).
 */
export interface ScreenBinding {
	watchScreen(draw: (screen: RunScreen) => void): Disposable;
	/** What the person typed: straight to the process. */
	input(data: string): void;
	resize(columns: number, rows: number): void;
}

function plainNote(text: string): string {
	// eslint-disable-next-line no-control-regex
	return text.replace(/[\u0000-\u001f\u007f-\u009f]/g, ' ').trimEnd();
}

/** A line of Facade Extension's own in the terminal: dim, one line per line of text, no escape sequence of the text's own. */
function noteLine(text: string): string {
	const lines = text.replace(/\r\n?/g, '\n').split('\n').map(plainNote);
	return lines.map(line => `\x1b[2m${line}\x1b[0m\r\n`).join('');
}

/**
 * An agent's editor terminal (TAB-1): a Pseudoterminal that exists from the accepted launch on, before any process.
 * Once bound to the run's process, it shows the run - its screen as it stands, then each numbered output after it, never one twice -
 * and a dim line once the process ended. Its tab shows the agent's name and its reference where needed; its CLI's titles
 * are shown nowhere, and its status belongs to the panel.
 */
export class AgentPty implements vscode.Pseudoterminal {

	private readonly writeEmitter = new vscode.EventEmitter<string>();
	readonly onDidWrite = this.writeEmitter.event;
	private readonly gridEmitter = new vscode.EventEmitter<vscode.TerminalDimensions>();
	readonly onDidOverrideDimensions = this.gridEmitter.event;
	private screenGrid: vscode.TerminalDimensions | undefined;
	private reference: string | undefined;
	private repeated = false;
	private readonly nameEmitter = new vscode.EventEmitter<string>();
	readonly onDidChangeName = this.nameEmitter.event;
	private opened = false;
	private completeOpen!: (opened: boolean) => void;
	/** VS Code has installed its listeners and opened this pseudoterminal, or it was disposed before that. */
	readonly ready = new Promise<boolean>(resolve => { this.completeOpen = resolve; });
	/** What waits for its next opening: a tab opened anew opens it once more, which {@link ready} - its first - does not say. */
	private openWaiters: ((opened: boolean) => void)[] = [];
	private size: vscode.TerminalDimensions | undefined;
	/** What waits for the terminal to open: VS Code drops what is written before. */
	private unopened: string[] = [];
	private unopenedLength = 0;
	private binding: ScreenBinding | undefined;
	private screenWatch: Disposable | undefined;
	/** The number of the last output drawn; undefined until the run's screen is. */
	private applied: number | undefined;
	/** Whether the run's screen must be taken anew as the terminal opens. */
	private stale = false;
	/** Which screen taken is the one to draw: each taking, and each close, makes those taken before it stale. */
	private ticket = 0;
	private ended = false;
	/** The line saying how its process ended, once it did: drawn after the run's screen. */
	private exitLine: string | undefined;
	/** The name the terminal was created with, which the editor gives its tab once more after each open (TAB-12). */
	private created: string;
	/** Whether the editor's naming of the tab by {@link created} is to come: from each open until it is seen or the agent renamed. */
	private resetDue = false;
	/** The names said for the tab, oldest first: dropped once one said after it is seen. */
	private said: string[] = [];
	/** What the tab was last seen showing. */
	private seen: string;
	/** The mouse reports the person's clicks type, a release the editor could not measure given its press's position (TAB-17). */
	private readonly mouse = new MouseReports();
	/** The terminal's mouse as what was written to it set it: settings that would change nothing are not written (TAB-18). */
	private readonly mouseModes = new MouseModes();
	/** Its full display erases, which the editor's terminal would scroll into its history, written as erases in place (TAB-45). */
	private readonly displayErases = new DisplayErases();
	/** The program's questions written to the editor's terminal, by which its answers reach the program or not (TAB-23). */
	private readonly replies: TerminalReplies;
	/** Whether Facade Extension holds its tab in front for a mark: the person's keys meanwhile are left out (TAB-16). */
	private muted = false;
	/** Whether its tab spins while the agent works, the frame it shows and what turns it (TAB-14). */
	private spinning = false;
	private frame = 0;
	private spinner: ReturnType<typeof setInterval> | undefined;
	/**
	 * `still` says whether the editor is to reduce motion: the tab then shows one frame while the agent works (TAB-14). `learn`
	 * hears each colour the editor's terminal reports, the window's to tell ptyd (TAB-23).
	 */
	constructor(private name: string, private readonly still: () => boolean = () => false,
		learn?: (osc: '10' | '11' | '12', rgb: string) => void) {
		this.created = name;
		this.seen = name;
		this.replies = new TerminalReplies(learn);
	}

	/**
	 * Asks the editor's terminal for its colours, where it is open: its answers teach the window the colours ptyd answers a program
	 * asking them, and reach no program (TAB-23).
	 */
	askColours(): void {
		if (this.opened) {
			// Its answers are the window's, whatever the run's supervisor: never typed into the program (TAB-23)
			this.replies.askedColours();
			this.writeEmitter.fire(COLOUR_QUESTIONS);
		}
	}

	/** The pane's capacity, as reported by VS Code's setDimensions. */
	get dimensions(): vscode.TerminalDimensions | undefined {
		return this.size;
	}

	get confirmedGrid(): vscode.TerminalDimensions | undefined {
		return this.screenGrid;
	}

	/** Apply the Attach frame's grid before writing its bytes (TAB-21). */
	setGrid(grid: vscode.TerminalDimensions): void {
		if (this.screenGrid?.columns === grid.columns && this.screenGrid.rows === grid.rows) {
			return;
		}
		this.screenGrid = grid;
		this.gridEmitter.fire(grid);
	}

	get isOpen(): boolean {
		return this.opened;
	}

	/** Whether VS Code opened it: at once where it is open, else as it next opens - its tab's terminal opened anew - or false as it goes. */
	nextOpen(): Promise<boolean> {
		return this.opened ? Promise.resolve(true) : new Promise(resolve => this.openWaiters.push(resolve));
	}

	/** Shows an Attach notice at the bottom of the grid and restores the cursor used by later output. */
	screenNote(text: string): void {
		const columns = this.size?.columns ?? this.screenGrid?.columns ?? 80;
		const width = Math.min(columns, this.screenGrid?.columns ?? columns) - 1;
		if (width < 1) { return; }
		const rows = Math.min(this.size?.rows ?? 24, this.screenGrid?.rows ?? this.size?.rows ?? 24);
		const lines = [''];
		let used = 0;
		for (const { segment } of new Intl.Segmenter(undefined, { granularity: 'grapheme' }).segment(plainNote(text))) {
			// The shipped localizations include full-width punctuation, Chinese, Japanese and Korean.
			const cells = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}\u3000-\u303f\uff01-\uff60]/u.test(segment) ? 2 : 1;
			if (used + cells > width) {
				if (lines.length >= rows) { break; }
				lines.push('');
				used = 0;
			}
			lines[lines.length - 1] += segment;
			used += cells;
		}
		const up = lines.length > 1 ? `\x1b[${lines.length - 1}A` : '';
		this.write(`\x1b7\x1b[999;1H${up}\x1b[0m\x1b[2K${lines.join('\x1b[1B\r\x1b[2K')}\x1b8`);
	}

	/**
	 * Shows the run's process from now on (TAB-7): its screen is watched now where the terminal is open, else as it
	 * opens. A terminal not open keeps none of the run's output for later, so it takes the screen anew as it opens.
	 */
	bind(binding: ScreenBinding): void {
		this.binding = binding;
		this.applied = undefined;
		if (this.opened) {
			this.take();
		}
		if (this.opened && this.size) {
			binding.resize(this.size.columns, this.size.rows);
		}
	}

	/**
	 * Output numbered `seq`: drawn once, after the screen it follows, by a terminal open as it comes. A terminal not open does not
	 * keep it for later: replayed, the questions in it - its terminal's colours, its cursor - would be answered long after the program
	 * stopped waiting, and it would read the answer as typed keys, an Escape among them. It takes the run's screen anew as it opens,
	 * which holds no question (TAB-7).
	 */
	output(seq: number, data: string): void {
		if (this.applied !== undefined && seq > this.applied) {
			if (this.opened) {
				this.applied = seq;
				this.write(data);
			} else {
				this.applied = undefined;
				this.stale = true;
			}
		}
	}

	/**
	 * The run's process ended: a dim line says how, after its last screen - now where that is drawn, else after the screen the
	 * terminal draws as it opens - and again after each screen drawn anew.
	 */
	exited(text: string): void {
		if (!this.ended) {
			this.ended = true;
			this.exitLine = `\r\n${noteLine(text)}`;
			// With no screen of the run to come - none bound, as for a run whose supervisor went - it is written as Facade Extension's other lines
			if (!this.binding || (this.opened && this.applied !== undefined)) {
				this.write(this.exitLine);
			}
		}
	}

	/** The agent was renamed: the editor's naming of the tab by the name it was created with is no longer to come for this open. */
	rename(name: string): void {
		if (name !== this.name) {
			this.name = name;
			this.resetDue = false;
			this.say();
		}
	}

	/** Gives its tab the name it has again, once open: the editor or a person named the tab otherwise meanwhile (TAB-12). */
	sayName(): void {
		if (this.opened) {
			this.say();
		}
	}

	/**
	 * Sets the reference and whether its name repeats among the window's cards. An open tab shows the new title;
	 * a hidden one has it as it next opens (TAB-11).
	 */
	label(reference: string, repeated: boolean): void {
		const before = this.tabName();
		this.reference = reference;
		this.repeated = repeated;
		if (this.tabName() !== before) {
			this.resetDue = false;
			this.say();
		}
	}

	/**
	 * The tab's name (TAB-11): the agent's display name with its reference where needed, shown after the
	 * spinner while it is busy.
	 */
	tabName(): string {
		if (!this.reference) { return this.name; }
		if (!this.name.trim()) { return this.reference; }
		return this.repeated ? `${this.name} · ${this.reference}` : this.name;
	}

	/** Spins a frame before the agent's name on its tab while it is busy, and shows the name alone once it is not (TAB-14). */
	spin(working: boolean): void {
		if (working === this.spinning) {
			return;
		}
		this.spinning = working;
		clearInterval(this.spinner);
		this.spinner = undefined;
		this.frame = 0;
		if (working && !this.still()) {
			this.turn();
		}
		if (this.opened) {
			this.say();
		}
	}

	/** Whether motion is wanted changed: a busy tab's spinner stops on its frame, or turns again (TAB-14). */
	motionChanged(): void {
		const still = this.still();
		if (!this.spinning || still === (this.spinner === undefined)) {
			return;
		}
		clearInterval(this.spinner);
		this.spinner = undefined;
		if (!still) {
			this.turn();
		}
	}

	private turn(): void {
		this.spinner = setInterval(() => {
			this.frame = (this.frame + 1) % FRAMES.length;
			if (this.opened) {
				this.nameEmitter.fire(this.titled());
			}
		}, FRAME_MS);
	}

	/** What its tab is given to show: the name, after the spinner's frame while the agent is busy (TAB-14). */
	private titled(): string {
		return this.spinning ? `${FRAMES[this.frame]} ${this.tabName()}` : this.tabName();
	}

	/** The name its current native terminal was created under: what a copy of its tab is named (TAB-10). */
	createdName(): string {
		return this.created;
	}

	/** The native terminal's initial name, set before VS Code opens the pseudoterminal. */
	creationName(): string {
		this.created = this.tabName();
		this.seen = this.created;
		return this.created;
	}

	/**
	 * The tab shows `title` now (TAB-12): undefined where that is no change, or a name this terminal said - the editor shows
	 * them in the order they were said, each perhaps late; `reset` where the editor named the tab by the name the terminal was created
	 * with, as it does after each open; else the complete name the person gave it.
	 */
	shown(title: string): TabShown | undefined {
		if (title === this.seen) {
			return undefined;
		}
		this.seen = title;
		const shown = shownAs(title);
		if (this.resetDue && shown === shownAs(this.created)) {
			this.resetDue = false;
			return 'reset';
		}
		// Match titles we sent, including their spinner frames, before interpreting a native rename (TAB-12).
		const spun = spunName(shown);
		let at = this.said.indexOf(shown);
		if (at < 0 && spun !== undefined) { at = this.said.indexOf(spun); }
		if (at >= 0) {
			// The names said before it are shown already, or never will be
			this.said.splice(0, at);
			return undefined;
		}
		if (spun !== undefined && spun === shownAs(this.tabName())) {
			return undefined;
		}
		return { renamed: this.withoutOwnReference(spun ?? shown) };
	}

	/**
	 * A name typed on the tab, with one trailing ` · {reference}` removed if it is this tab's own (TAB-12).
	 */
	private withoutOwnReference(named: string): string {
		if (!this.reference) { return named; }
		const suffix = ` · ${this.reference}`;
		return named.endsWith(suffix) ? named.slice(0, -suffix.length) : named;
	}

	open(dimensions: vscode.TerminalDimensions | undefined): void {
		const reopened = this.opened;
		this.opened = true;
		this.completeOpen(true);
		for (const waiter of this.openWaiters.splice(0)) {
			waiter(true);
		}
		// The editor names the tab by the name it was created with once its process is ready, after each open - a relaunch's too
		this.resetDue = true;
		this.size = dimensions;
		this.screenGrid = undefined;
		// A terminal opened, or opened anew, has the default mouse until it is written (TAB-18)
		this.mouseModes.reset();
		this.displayErases.reset();
		const waiting = this.unopened;
		this.unopened = [];
		this.unopenedLength = 0;
		for (const data of waiting) {
			this.replies.wrote(data, Date.now());
			this.show(data);
		}
		if (!reopened) {
			this.askColours();
		}
		this.say();
		if (this.binding && (reopened || this.applied === undefined || this.stale)) {
			// Relaunching the native terminal clears its renderer; the same live run needs its current screen drawn again.
			this.take();
		}
		if (this.binding && dimensions) {
			this.binding.resize(dimensions.columns, dimensions.rows);
		}
	}

	close(): void {
		// Closing the tab is the window's to report as the person's close (TAB-1); nothing ends here. Its terminal is gone, though:
		// nothing more is written to it, and a terminal opened anew draws the run's screen anew (TAB-7)
		for (const waiter of this.openWaiters.splice(0)) {
			waiter(false);
		}
		if (!this.opened) {
			return;
		}
		this.opened = false;
		this.applied = undefined;
		this.stale = true;
		this.mouseModes.reset();
		this.displayErases.reset();
		// A screen still being taken was for the terminal that went
		this.ticket++;
		this.stopWatching();
		// The questions written to the terminal that went are answered by none that opens later (TAB-23)
		this.replies.reset();
	}

	/** Leaves out the person's keys while Facade Extension holds its tab in front for its mark, its answers to the program still going (TAB-16). */
	muteInput(muted: boolean): void {
		this.muted = muted;
	}

	/**
	 * What the person typed, and what the editor's terminal answered for the program's questions, straight to its process - but for
	 * the answers ptyd gives itself and those that come too late for the program to wait for them (TAB-23).
	 */
	handleInput(given: string): void {
		// Facade Extension holds its tab in front for its mark: what the person types meanwhile is not its CLI's (TAB-16)
		const data = this.muted ? this.replies.answersOnly(given) : given;
		if (this.binding && !this.ended && data) {
			// Read for the colours it teaches; the editor's answers kept from the program, which Facade Framework answers itself
			const typed = this.mouse.repair(this.replies.typed(data, Date.now()));
			if (typed) {
				this.binding.input(typed);
			}
		}
	}

	setDimensions(dimensions: vscode.TerminalDimensions): void {
		this.size = dimensions;
		if (this.opened) {
			this.binding?.resize(dimensions.columns, dimensions.rows);
		}
	}

	dispose(): void {
		this.completeOpen(false);
		for (const waiter of this.openWaiters.splice(0)) {
			waiter(false);
		}
		this.stopWatching();
		clearInterval(this.spinner);
		this.spinner = undefined;
		this.binding = undefined;
		this.writeEmitter.dispose();
		this.gridEmitter.dispose();
		this.nameEmitter.dispose();
	}

	/** Names the tab by {@link tabName}, noting it as said: as the tab shows it, it is not a person's name for it. */
	private say(): void {
		const name = this.tabName();
		const said = shownAs(name);
		if (said === shownAs(this.seen)) {
			// The tab shows it already - a person named it so - and no change will say so: the names said before it are over, and a
			// person naming the tab one of them again renames the agent (TAB-12)
			this.said = [said];
		} else {
			this.said.push(said);
			if (this.said.length > MOST_SAID) {
				this.said.shift();
			}
		}
		this.nameEmitter.fire(this.titled());
	}

	/** Watches the run's screen and draws each one it sends. */
	private take(): void {
		const binding = this.binding;
		if (!binding) {
			return;
		}
		this.stale = false;
		const ticket = ++this.ticket;
		this.stopWatching();
		this.screenWatch = binding.watchScreen(({ screen, seq }) => {
			if (this.opened && this.binding === binding && this.ticket === ticket) {
				this.draw(screen, seq);
			}
		});
	}

	private stopWatching(): void {
		this.screenWatch?.dispose();
		this.screenWatch = undefined;
	}

	/** Draws the run's screen as it stood at output `seq` - a complete redraw - then how its process ended where it did. */
	private draw(screen: string, seq: number): void {
		this.applied = seq;
		// The screen holds the mouse its program set: what was cut off before it belongs to output it stands for (TAB-18, TAB-45)
		this.mouseModes.reset();
		this.displayErases.reset();
		this.write(screen);
		if (this.exitLine) {
			this.write(this.exitLine);
		}
	}

	private write(data: string): void {
		if (this.opened) {
			this.replies.wrote(data, Date.now());
			this.show(data);
			return;
		}
		this.unopenedLength += data.length;
		if (this.unopenedLength > MOST_UNOPENED && this.binding) {
			// Too much to keep for a terminal not yet open: its screen is taken anew as it opens
			this.unopened = [];
			this.unopenedLength = 0;
			this.applied = undefined;
			this.stale = true;
			return;
		}
		this.unopened.push(data);
	}

	/**
	 * Writes `data` to the open terminal, but for mouse settings that would change nothing in it (TAB-18), and with each full display
	 * erase as an erase in place (TAB-45), read in what the terminal is written.
	 */
	private show(data: string): void {
		const shown = this.displayErases.shown(this.mouseModes.shown(data));
		if (shown) {
			this.writeEmitter.fire(shown);
		}
	}
}
