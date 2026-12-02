/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import { StringDecoder } from 'node:string_decoder';
import * as vscode from 'vscode';
import { timeout } from '../../base/async';
import { messageOf } from '../../base/errors';
import type { AgentRef, DaemonTopics } from '../../base/frameworkProtocol';
import { repeatedNames } from '../../core/names';
import type { Disposable, PairFacts, RunId } from '../../core/ports';
import type { ScreenBinding } from '../terminal/agentPty';
import { AgentTerminals, type AgentTerminal } from '../terminal/agentTerminals';
import { encodeTerminalInput, type FrameworkLink, type ResizeAttach } from './types';

type TerminalOptions = ConstructorParameters<typeof AgentTerminals>[0];
type Options = Pick<TerminalOptions, 'media' | 'icon' | 'log' | 'colours' | 'terminalOwner'> & {
	readonly viewer: string;
	/** The editor's workspace storage: where each agent's tab is, for a reload (LIFECYCLE-3.5, ARCHITECTURE-3.1). */
	readonly places?: Pick<vscode.Memento, 'get' | 'update'>;
};
type Target = { readonly ref: AgentRef; readonly address: string; readonly machineName?: string };
type Draw = Parameters<ScreenBinding['watchScreen']>[0];
type ScreenSnapshot = DaemonTopics['attach']['snapshot'];
type ScreenChange = DaemonTopics['attach']['change'];
type Size = ScreenSnapshot['size'];
type TabPlace = NonNullable<PairFacts['tab']>;

const OPEN_WAIT_MS = 10_000;
/** Where each agent's tab is, by run, in the editor's workspace storage (LIFECYCLE-3.5). */
const PLACES_KEY = 'facade.tabPlaces';
const SCREEN_RETRY_MS = 250;

/** The watched agent ended or was removed before its terminal attached (LIFECYCLE-5.2). */
export class TerminalAgentError extends Error {
	constructor(readonly reason: 'ended' | 'removed') {
		super(reason);
	}
}

interface Pair {
	readonly facts: PairFacts;
	readonly terminal: AgentTerminal;
	target?: Target;
	reachable: boolean;
	view?: View;
	shown?: boolean;
	failure?: Error;
	attachment?: ReturnType<typeof Promise.withResolvers<void>>;
}

interface View {
	readonly target: Target;
	readonly draw: Draw;
	watch?: { handle?: Disposable };
	retry?: ReturnType<typeof setTimeout>;
	decoder: StringDecoder;
	seq: number;
	resizeAttach?: ResizeAttach;
	ready: boolean;
	ended?: boolean;
	disconnected: boolean;
}

/** One editor's Attach views. Each native tab holds its own watch (RULES-6.3, LIFECYCLE-5.3). */
export class FrameworkTerminals implements vscode.Disposable {
	private readonly terminals: AgentTerminals;
	private readonly pairs = new Map<RunId, Pair>();
	private labels = new Map<RunId, { readonly reference: string; readonly repeated: boolean }>();
	private readonly activations = new vscode.EventEmitter<RunId | undefined>();
	readonly onDidActivate = this.activations.event;
	private readonly renameRequests = new vscode.EventEmitter<{ readonly run: RunId; readonly name: string }>();
	readonly onDidRequestRename = this.renameRequests.event;
	/** The person pinned or unpinned an agent's tab natively (LIFECYCLE-3.4). */
	private readonly tabPins = new vscode.EventEmitter<{ readonly run: RunId; readonly pinned: boolean }>();
	readonly onDidPinTab = this.tabPins.event;
	/** The person closed an agent's tab showing its pin mark (LIFECYCLE-2.2, 3.4). */
	private readonly markedCloses = new vscode.EventEmitter<RunId>();
	readonly onDidCloseMarkedTab = this.markedCloses.event;
	private readonly colourChanges?: Disposable;

	constructor(private readonly link: FrameworkLink, private readonly options: Options) {
		this.terminals = new AgentTerminals({
			...options,
			activated: run => this.activations.fire(run),
			renamed: (run, name) => this.renameRequests.fire({ run, name }),
			pinned: (run, pinned) => this.tabPins.fire({ run, pinned }),
			placed: (run, column) => this.place(run, column === undefined ? 'hidden' : { column }),
			closed: (run, marked) => {
				const pair = this.pairs.get(run);
				if (pair) { this.closeView(pair); }
				if (marked) { this.markedCloses.fire(run); }
			}
		});
		void this.terminals.finishRestore();
		this.colourChanges = options.colours?.onDidChange(() => {
			for (const pair of this.pairs.values()) {
				this.resize(pair);
			}
		});
	}

	openPair(given: PairFacts, options: { readonly reveal: boolean; readonly hidden?: boolean }): void {
		if (this.pairs.has(given.run)) { return; }
		// A reload opens a pinned agent's tab in the group it was in (LIFECYCLE-3.5)
		const kept = given.tab ?? this.places()[given.run];
		const facts: PairFacts = kept ? { ...given, tab: kept } : given;
		const terminal = this.terminals.create(facts, options.reveal);
		const pair: Pair = { facts, terminal, reachable: false };
		this.pairs.set(facts.run, pair);
		this.updateLabel(pair);
		if (!options.hidden && facts.tab !== 'hidden') {
			terminal.open(options.reveal, typeof facts.tab === 'object' ? facts.tab.column : undefined);
		}
	}

	/** Refreshes labels from all cards in this window, including those hidden by its filter (PANEL-1.3). */
	setLabels(cards: readonly { readonly run: RunId; readonly name: string; readonly reference: string }[]): void {
		const repeated = repeatedNames(cards);
		this.labels = new Map(cards.map(({ run, name, reference }) => [run, {
			reference, repeated: repeated.has(name.trim())
		}]));
		for (const pair of this.pairs.values()) { this.updateLabel(pair); }
	}

	bind(run: RunId, target: Target, reachable: boolean): void {
		const pair = this.pairs.get(run);
		if (!pair) { return; }
		const previous = pair.target;
		pair.target = target;
		this.updateLabel(pair);
		if (previous && sameRef(previous.ref, target.ref)) {
			this.setReachable(run, reachable);
			return;
		}
		pair.reachable = reachable;
		pair.terminal.pty.bind({
			watchScreen: draw => this.openView(pair, target, draw),
			input: data => this.input(pair, data),
			resize: () => this.resize(pair)
		});
	}

	setReachable(run: RunId, reachable: boolean): void {
		const pair = this.pairs.get(run);
		if (!pair || pair.reachable === reachable) { return; }
		pair.reachable = reachable;
		const view = pair.view;
		if (!view) { return; }
		if (!reachable) {
			this.stopWatching(view);
			this.suspend(pair, view);
			if (!pair.shown) { this.unreachable(pair, view); }
		} else if (!view.watch && !view.retry) {
			this.watchAttach(pair, view);
		}
	}

	async reveal(run: RunId, options: { readonly preserveFocus: boolean }): Promise<boolean> {
		const pair = this.pairs.get(run);
		if (!pair) { return false; }
		this.prepareOpen(pair);
		if (!pair.terminal.reveal(options.preserveFocus)) { return false; }
		this.checkOpened(await this.waitForOpen(pair));
		return true;
	}

	/** Resolves once the current tab's initial screen has been written to its renderer. */
	async attached(run: RunId): Promise<void> {
		const pair = this.pairs.get(run);
		if (!pair) { throw this.closedError(); }
		if (pair.failure) { throw pair.failure; }
		if (pair.shown) { return; }
		pair.attachment ??= Promise.withResolvers<void>();
		return pair.attachment.promise;
	}

	rename(run: RunId, name: string): void {
		this.pairs.get(run)?.terminal.rename(name);
	}

	/** `run`'s Pin changed: its tab's mark follows (LIFECYCLE-3.4). */
	pin(run: RunId, pinned: boolean): void {
		if (this.pairs.has(run)) { this.terminals.pin(run, pinned); }
	}

	/** Whether `run`'s tab is open now. */
	isOpen(run: RunId): boolean {
		return this.pairs.get(run)?.terminal.isOpen() ?? false;
	}

	/** Turns the spinner on `run`'s tab while its card's dot is green, and stops it otherwise (LIFECYCLE-2.2). */
	spin(run: RunId, busy: boolean): void {
		this.pairs.get(run)?.terminal.pty.spin(busy);
	}

	exited(run: RunId, text: string): void {
		this.pairs.get(run)?.terminal.pty.exited(text);
	}

	removePair(run: RunId): void {
		const pair = this.pairs.get(run);
		if (!pair) { return; }
		this.pairs.delete(run);
		this.closeView(pair);
		pair.terminal.dispose();
		this.place(run, undefined);
	}

	async openPinned(run: RunId): Promise<void> {
		const pair = this.pairs.get(run);
		if (!pair) { return; }
		this.prepareOpen(pair);
		const place = pair.facts.tab;
		if (!pair.terminal.openInTurn(typeof place === 'object' ? place.column : undefined)) { return; }
		const opened = await this.waitForOpen(pair);
		await pair.terminal.markOpened(opened === true && this.pairs.get(run) === pair);
		this.checkOpened(opened);
	}

	pinnedOpened(): void {
		this.terminals.turnsOver();
	}

	async pinnedSequenceOver(knownRuns?: readonly { readonly run: RunId; readonly reference: AgentRef }[]): Promise<void> {
		const registrations = knownRuns?.flatMap(({ run, reference }) => [
			run, `#${reference.agent_id}@id:${reference.machine_id.replaceAll('-', '')}`
		]);
		await this.terminals.retirePredecessor(registrations);
	}

	systemMotion(reduced: boolean): void {
		this.terminals.systemMotion(reduced);
	}

	dispose(): void {
		this.colourChanges?.dispose();
		for (const pair of this.pairs.values()) { this.closeView(pair); }
		this.pairs.clear();
		this.terminals.dispose();
		this.activations.dispose();
		this.renameRequests.dispose();
		this.tabPins.dispose();
		this.markedCloses.dispose();
	}

	private places(): Readonly<Record<RunId, TabPlace>> {
		return this.options.places?.get<Record<RunId, TabPlace>>(PLACES_KEY) ?? {};
	}

	/** Keeps where `run`'s tab is, for a reload - nothing once its run is gone (LIFECYCLE-3.5). */
	private place(run: RunId, place: TabPlace | undefined): void {
		const store = this.options.places;
		const places = this.places();
		if (!store || JSON.stringify(places[run]) === JSON.stringify(place)) { return; }
		const { [run]: _gone, ...others } = places;
		void Promise.resolve(store.update(PLACES_KEY, place === undefined ? others : { ...others, [run]: place }))
			.catch(error => this.options.log(`Could not keep where ${run}'s tab is: ${messageOf(error)}`));
	}

	private updateLabel(pair: Pair): void {
		const label = this.labels.get(pair.facts.run);
		const reference = label?.reference || pair.target?.address;
		if (reference) { pair.terminal.label(reference, label?.repeated ?? false); }
	}

	private prepareOpen(pair: Pair): void {
		if (!pair.terminal.isOpen()) { pair.failure = undefined; }
	}

	private waitForOpen({ terminal }: Pair): Promise<boolean | void> {
		const { pty } = terminal;
		return pty.isOpen ? Promise.resolve(true) : Promise.race([pty.nextOpen(), timeout(OPEN_WAIT_MS)]);
	}

	private checkOpened(opened: boolean | void): void {
		if (opened === false) { throw this.closedError(); }
		if (opened === undefined) { throw new Error(vscode.l10n.t('the terminal did not open in time')); }
	}

	private openView(pair: Pair, target: Target, draw: Draw): Disposable {
		pair.shown = false;
		pair.failure = undefined;
		const view: View = {
			target, draw, decoder: new StringDecoder('utf8'), seq: 0, ready: false, disconnected: false
		};
		pair.view = view;
		if (!pair.reachable || !this.link.connected) { this.suspend(pair, view); }
		if (pair.reachable) {
			this.watchAttach(pair, view);
		} else {
			this.unreachable(pair, view);
		}
		return { dispose: () => { if (pair.view === view) { this.closeView(pair); } } };
	}

	private watchAttach(pair: Pair, view: View): void {
		const watch: NonNullable<View['watch']> = {};
		view.watch = watch;
		const current = () => pair.view === view && view.watch === watch;
		const handle = this.link.watchAttach(() => ({
			target: view.target.ref,
			viewer: this.options.viewer,
			keep_scrollback: true,
			size: screenSize(pair.terminal.pty.dimensions)
		}), {
			snapshot: (screen, resize) => { if (current()) { this.snapshot(pair, view, screen, resize); } },
			change: change => { if (current()) { this.change(pair, view, change); } },
			disconnected: () => { if (current()) { this.suspend(pair, view); } },
			ended: error => {
				if (!current()) { return; }
				this.stopWatching(view);
				view.ready = false;
				this.failAttach(pair, error);
				if (error.reason === 'unavailable') {
					this.suspend(pair, view);
					// A remote Attach can end after the roster's last reachable update.
					const retry = setTimeout(() => {
						if (pair.view !== view || view.retry !== retry) { return; }
						view.retry = undefined;
						if (pair.reachable) { this.watchAttach(pair, view); }
					}, SCREEN_RETRY_MS);
					view.retry = retry.unref();
				}
			}
		});
		if (current()) { watch.handle = handle; } else { handle.dispose(); }
	}

	private snapshot(pair: Pair, view: View, snapshot: ScreenSnapshot, resize: ResizeAttach): void {
		if (!sameRef(view.target.ref, snapshot.reference)) { return; }
		view.resizeAttach = resize;
		this.redraw(pair, view, snapshot.size, snapshot.redraw);
		view.ended = snapshot.process === 'ended';
		if (view.ended) {
			this.failAttach(pair, new TerminalAgentError('ended'));
			return;
		}
		view.ready = true;
		view.disconnected = false;
		this.resize(pair);
		pair.shown = true;
		pair.failure = undefined;
		pair.attachment?.resolve();
		pair.attachment = undefined;
	}

	private change(pair: Pair, view: View, change: ScreenChange): void {
		if (change.kind === 'removed') {
			this.stopWatching(view);
			view.ready = false;
			this.failAttach(pair, new TerminalAgentError('removed'));
			return;
		}
		if (!view.ready) { return; }
		if (change.kind === 'redraw') {
			this.redraw(pair, view, change.size, change.data);
		} else if (change.kind === 'output') {
			pair.terminal.pty.output(++view.seq, decode(change.data, view.decoder));
		} else if (change.kind === 'exit') {
			view.ended = true;
		}
	}

	private redraw(pair: Pair, view: View, { cols, rows }: Size, data: string): void {
		view.decoder = new StringDecoder('utf8');
		pair.terminal.pty.setGrid({ columns: cols, rows });
		view.draw({ screen: decode(data, view.decoder), seq: ++view.seq });
	}

	private input(pair: Pair, data: string): void {
		const view = pair.view;
		if (!view?.ready || view.ended) { return; }
		if (!this.link.notify('agent.type', { target: view.target.ref, input: { kind: 'raw', raw: encodeTerminalInput(data) } })) {
			this.suspend(pair, view);
		}
	}

	private resize(pair: Pair): void {
		const view = pair.view;
		if (!view?.ready || !view.resizeAttach || view.ended) { return; }
		const size = screenSize(pair.terminal.pty.dimensions);
		if (!size) { return; }
		const colors = this.options.colours?.currentHex();
		view.resizeAttach({ size, colors });
	}

	private suspend(pair: Pair, view: View): void {
		view.ready = false;
		view.resizeAttach = undefined;
		if (!view.disconnected) {
			view.disconnected = true;
			pair.terminal.pty.screenNote(vscode.l10n.t('Connection lost. Reconnecting… Keys typed while disconnected are not sent.'));
		}
	}

	private stopWatching(view: View): void {
		const watch = view.watch;
		view.watch = undefined;
		view.resizeAttach = undefined;
		clearTimeout(view.retry);
		view.retry = undefined;
		watch?.handle?.dispose();
	}

	private closedError(): Error {
		return new Error(vscode.l10n.t('the terminal was closed while connecting'));
	}

	private closeView(pair: Pair): void {
		const view = pair.view;
		pair.view = undefined;
		if (view) { this.stopWatching(view); }
		pair.shown = false;
		this.failAttach(pair, this.closedError());
	}

	private failAttach(pair: Pair, error: Error): void {
		pair.failure = error;
		pair.attachment?.reject(error);
		pair.attachment = undefined;
	}

	private unreachable(pair: Pair, view: View): void {
		const { address, machineName } = pair.target ?? view.target;
		this.failAttach(pair, new Error(vscode.l10n.t('unable to reach {0}', machineName || address.slice(address.indexOf('@') + 1))));
	}
}

function sameRef(left: AgentRef, right: AgentRef): boolean {
	return left.machine_id === right.machine_id && left.agent_id === right.agent_id;
}

function screenSize(dimensions: vscode.TerminalDimensions | undefined): Size | undefined {
	if (dimensions && dimensions.columns >= 2 && dimensions.rows >= 1) {
		return { cols: dimensions.columns, rows: dimensions.rows };
	}
	return undefined;
}

function decode(data: string, decoder: StringDecoder): string {
	return decoder.write(Buffer.from(data, 'base64'));
}
