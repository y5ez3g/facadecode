/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as crypto from 'crypto';
import * as vscode from 'vscode';
import { isJsonObject, JsonObject } from '../base/json';
import type { LogPort } from '../core/ports';
import type { Act, Outcome, PanelState, Scrolling, Strings } from '../webview/protocol';
import { CONTEXT, PANEL_VIEW } from './catalog';
import { PanelModel } from './model';

/**
 * Native list scrolling and appearance (PANEL-3.3): the effective editor settings, their fallbacks and the window's zoom.
 */
export function scrollingOf(configuration: { get(section: string): unknown }): Scrolling {
	const number = (value: unknown, otherwise: number) => typeof value === 'number' && Number.isFinite(value) ? value : otherwise;
	return {
		sensitivity: number(configuration.get('workbench.list.mouseWheelScrollSensitivity'), 1),
		fastSensitivity: number(configuration.get('workbench.list.fastScrollSensitivity'), 5),
		smooth: configuration.get('workbench.list.smoothScrolling') === true,
		zoomFactor: Math.pow(1.2, number(configuration.get('window.zoomLevel'), 0)),
		scrollByPage: configuration.get('workbench.list.scrollByPage') === true,
		modernUI: configuration.get('workbench.experimental.modernUI') === true
	};
}

/** Defined by the build: true only in the integration suite's build (UX-3.2). */
declare const FACADE_TEST_MODE: boolean;

/** What a field of a message from the webview must be: a check of its value. */
type Check = (value: unknown) => boolean;

const isText: Check = value => typeof value === 'string';
/** A page's generation, as the webview makes it as it loads: 16 random bytes, in hex. */
const isPage: Check = value => typeof value === 'string' && /^[0-9a-f]{32}$/.test(value);
const isAction: Check = value => typeof value === 'string' && value.length > 0 && value.length <= 64;
const isTarget: Check = value => typeof value === 'string' && value.length > 0 && value.length <= 256;
const isFlag: Check = value => typeof value === 'boolean';

/** What the person can do on the page (PANEL-3.1, 1.2), each with whether it is a card's and so names the card's run. */
const ACTS: { readonly [what in Act]: { readonly target: boolean } } = {
	open: { target: true },
	new: { target: false },
	resume: { target: false },
	showAll: { target: false },
	// F2 on a card: the host opens the Input Box and validates the name (PANEL-3.1)
	rename: { target: true },
	// A card's Pin button (PANEL-1.3), as Pin Agent and Unpin Agent in the palette (UX-3.1)
	pin: { target: true },
	unpin: { target: true }
};

/**
 * What the webview may say, by type: the fields each has beside its type, and those it may have. A message of another type, without one
 * of its fields, with one of another type or with any other field is refused (PANEL-3.2).
 */
const MESSAGES: { readonly [type: string]: readonly [required: Readonly<Record<string, Check>>, optional?: Readonly<Record<string, Check>>] } = {
	// The system's reduced-motion preference comes with it, and alone as it changes (LIFECYCLE-2.2)
	ready: [{ page: isPage }, { reducedMotion: isFlag }],
	motion: [{ page: isPage, reduced: isFlag }],
	error: [{ page: isPage, message: isText }],
	act: [{ page: isPage, action: isAction, what: value => typeof value === 'string' && Object.hasOwn(ACTS, value) }, { target: isTarget }],
	// A card's details, as they open, ask for its title and where it works (PANEL-1.5, 4.1)
	inspect: [{ page: isPage, run: isTarget }],
	// A probe's answer, in the integration suite's build alone: the shipped one has none of its code (UX-3.2)
	...(typeof FACADE_TEST_MODE !== 'undefined' && FACADE_TEST_MODE ? { probed: [{ page: isPage, id: Number.isSafeInteger, value: () => true }] as const } : {})
};

/** Whether `value` is an object with each field of `required`, those of `optional` it has, each as its check says - and no other. */
function isShaped(value: unknown, required: Readonly<Record<string, Check>>, optional: Readonly<Record<string, Check>> = {}): value is JsonObject {
	return isJsonObject(value)
		&& Object.entries(required).every(([key, check]) => Object.hasOwn(value, key) && check(value[key]))
		&& Object.keys(value).every(key => Object.hasOwn(required, key) || (Object.hasOwn(optional, key) && optional[key](value[key])));
}

/** A message from the webview, checked: its type one the panel knows, its fields each what that type has; none for any other. */
function webviewMessageOf(raw: unknown): (JsonObject & { readonly type: string; readonly page: string }) | undefined {
	if (!isJsonObject(raw) || typeof raw.type !== 'string' || !Object.hasOwn(MESSAGES, raw.type)) {
		return undefined;
	}
	const [required, optional] = MESSAGES[raw.type];
	if (!isShaped(raw, { type: isText, ...required }, optional)) {
		return undefined;
	}
	// A card's action names its card's run, and no other has one
	if (raw.type === 'act' && ACTS[raw.what as Act].target !== (raw.target !== undefined)) {
		return undefined;
	}
	return raw as JsonObject & { readonly type: string; readonly page: string };
}

/** What the page's actions do: `undefined` when done, else why not (PANEL-3.1). Targets are revalidated by run ID, never by row. */
export type PanelActions = (what: Act, target: string | undefined) => Promise<Outcome['reason'] | undefined>;

/**
 * The panel's view (PANEL-1.1, 3.1, 3.2): one webview of this window's cards. The page of the generation that said it is ready gets
 * every state; badge, description and context keys come from the same state; an action's outcome goes to the page that asked alone.
 */
export class PanelView implements vscode.WebviewViewProvider, vscode.Disposable {
	private view: vscode.WebviewView | undefined;
	private readonly disposables: vscode.Disposable[] = [];
	private viewDisposables: vscode.Disposable[] = [];
	private readonly probing = new Map<number, (value: unknown) => void>();
	private nextProbe = 1;
	private waiting: (() => void)[] = [];
	/**
	 * The generation of the page shown, as it said it is ready; none until it has. What is sent goes to it alone, and what an earlier
	 * one says, late, is not acted on (PANEL-3.1).
	 */
	private page: string | undefined;
	private readonly contextSaid = new Map<string, boolean>();
	private progressing = false;

	constructor(private readonly extensionUri: vscode.Uri, private readonly model: PanelModel, private readonly actions: PanelActions, private readonly log: LogPort,
		/** The system's reduced-motion preference, as the page says it: the tab spinners follow it (LIFECYCLE-2.2). */
		private readonly motion?: (reduced: boolean) => void) {
		this.disposables.push(model.onDidChange(state => this.publish(state)), vscode.workspace.onDidChangeConfiguration(change => {
			if (change.affectsConfiguration('workbench.list') || change.affectsConfiguration('window.zoomLevel')
				|| change.affectsConfiguration('workbench.experimental.modernUI')) {
				this.postScrolling();
			}
		}));
		this.sayContext(model.state());
		this.showLoading();
	}

	resolveWebviewView(view: vscode.WebviewView): void {
		this.viewDisposables.forEach(each => each.dispose());
		this.view = view;
		this.page = undefined;
		const media = vscode.Uri.joinPath(this.extensionUri, 'media');
		// The page's own bundle alone: never the extension's or ptyd's code beside it (PANEL-3.2)
		const page = vscode.Uri.joinPath(this.extensionUri, 'dist', 'webview');
		// No retainContextWhenHidden: a page made as the view shows again is rebuilt from the model (PANEL-3.1)
		view.webview.options = { enableScripts: true, localResourceRoots: [media, page] };
		view.webview.html = this.html(view.webview, media, page);
		this.viewDisposables = [
			view.webview.onDidReceiveMessage((message: unknown) => void this.received(view, message)),
			view.onDidChangeVisibility(() => {
				if (!view.visible) {
					// Hidden, its document goes: what is asked of it waits for the one made as it shows again
					this.page = undefined;
				}
			}),
			view.onDidDispose(() => {
				if (this.view === view) {
					this.view = undefined;
					this.page = undefined;
				}
			})
		];
		this.publish(this.model.state());
		this.showLoading();
	}

	/**
	 * For the integration suite alone, in its build: has the page click, focus or read the elements `selector` finds,
	 * answering with what it found. The shipped build has none of it (UX-3.2).
	 */
	async probe(args: { readonly op: string; readonly selector: string; readonly index?: number }): Promise<unknown> {
		if (!(typeof FACADE_TEST_MODE !== 'undefined' && FACADE_TEST_MODE)) {
			return undefined;
		}
		if (!this.view?.visible) {
			await vscode.commands.executeCommand(`${PANEL_VIEW}.focus`);
		}
		const id = this.nextProbe++;
		return new Promise(resolve => {
			this.probing.set(id, resolve);
			this.whenReady(() => void this.view?.webview.postMessage({ type: 'probe', page: this.page, id, op: args.op, selector: args.selector, ...(args.index !== undefined ? { index: args.index } : {}) }));
		});
	}

	/**
	 * Opens the details of run `run`'s card for the keyboard (PANEL-1.5, UX-2.3): the view shown and focused first, then its page
	 * told, once it has said it is ready and been sent the state; a card it no longer draws opens nothing.
	 */
	async showDetails(run: string): Promise<void> {
		await vscode.commands.executeCommand(`${PANEL_VIEW}.focus`);
		this.whenReady(() => void this.view?.webview.postMessage({ type: 'details', page: this.page, run }));
	}

	dispose(): void {
		this.viewDisposables.forEach(each => each.dispose());
		this.disposables.forEach(each => each.dispose());
	}

	private whenReady(then: () => void): void {
		if (this.view && this.page !== undefined) {
			then();
		} else {
			this.waiting.push(then);
		}
	}

	/**
	 * What the webview of `view` said, checked first: what the panel does not know is refused. What an earlier page said, late, is not
	 * acted on; a current page's action acts on its card's own run while it is listed, never on another; and the outcome goes back to
	 * the page that asked alone (PANEL-3.1, 3.2).
	 */
	private async received(view: vscode.WebviewView, raw: unknown): Promise<void> {
		const message = webviewMessageOf(raw);
		if (!message) {
			this.log.event(`The panel refused a message from its webview: ${describe(raw)}`);
			return;
		}
		if (message.type === 'error') {
			this.log.event(`The panel's webview failed: ${message.message as string}`);
			return;
		}
		if (message.type === 'ready') {
			this.page = message.page;
			if (typeof message.reducedMotion === 'boolean') {
				this.motion?.(message.reducedMotion);
			}
			this.postScrolling();
			this.post(this.model.state());
			this.waiting.splice(0).forEach(then => then());
			return;
		}
		if (message.page !== this.page) {
			return;
		}
		if (message.type === 'motion') {
			this.motion?.(message.reduced as boolean);
			return;
		}
		if (message.type === 'probed') {
			if (typeof FACADE_TEST_MODE !== 'undefined' && FACADE_TEST_MODE) {
				const resolve = this.probing.get(message.id as number);
				this.probing.delete(message.id as number);
				resolve?.(message.value);
			}
			return;
		}
		if (message.type === 'inspect') {
			const details = await this.model.details(message.run as string).catch((err: unknown) => {
				this.log.event(`The panel could not read a card's details: ${err instanceof Error ? err.message : String(err)}`);
				return undefined;
			});
			// To the generation that asked alone (PANEL-3.1)
			if (details && this.view === view && this.page === message.page) {
				void view.webview.postMessage({ type: 'inspected', page: message.page, details });
			}
			return;
		}
		let reason: Outcome['reason'] | undefined;
		const what = message.what as Act;
		const target = message.target as string | undefined;
		try {
			if (what === 'open') {
				// Selected at once; its terminal opens after (PANEL-2.1)
				reason = target === undefined || !this.model.select(target) ? 'gone' : await this.actions(what, target);
			} else {
				reason = await this.actions(what, target);
			}
		} catch (err) {
			this.log.event(`The panel could not ${message.what as string}: ${err instanceof Error ? err.message : String(err)}`);
			reason = 'failed';
		}
		if (this.view === view && this.page === message.page) {
			const outcome: Outcome = { action: message.action as string, ok: reason === undefined, ...(reason ? { reason } : {}) };
			void view.webview.postMessage({ type: 'outcome', page: message.page, ...outcome });
		}
	}

	/** Says a state: on the badge, the description and the context keys at once, and to the page shown once it said it is ready. */
	private publish(state: PanelState): void {
		this.sayContext(state);
		if (this.view) {
			// The badge counts the cards the filter shows whose dot is yellow or red; nothing is said beside the title (PANEL-1.1)
			const lit = state.cards.filter(card => card.dot === 'attention' || card.dot === 'error').length;
			this.view.badge = lit ? { value: lit, tooltip: lit === 1 ? vscode.l10n.t("1 agent requires attention") : vscode.l10n.t("{0} agents require attention", lit) } : undefined;
		}
		this.post(state);
	}

	private post(state: PanelState): void {
		if (this.view && this.page !== undefined) {
			void this.view.webview.postMessage({ type: 'state', page: this.page, state: { ...state, clockAt: Date.now() } });
		}
	}

	/** Sends scrolling and appearance settings before the first cards and as they change (PANEL-3.1, 3.3). */
	private postScrolling(): void {
		if (this.view && this.page !== undefined) {
			void this.view.webview.postMessage({ type: 'scrolling', page: this.page, scrolling: scrollingOf(vscode.workspace.getConfiguration()) });
		}
	}

	/** The context keys of UX-3.2, from the same state, each set only where it changed. */
	private sayContext(state: PanelState): void {
		const selected = this.model.selectedAgent();
		const keys: readonly [string, boolean][] = [
			[CONTEXT.hasAgents, state.cardCount > 0],
			[CONTEXT.agentSelected, selected !== undefined],
			[CONTEXT.agentSelectedPinned, selected?.pinned === true],
			[CONTEXT.agentSelectedPinnable, selected?.pinnable === true],
			// Its card drawn: Show Agent Details has nothing to open for a card the filter hides (PANEL-2.3)
			[CONTEXT.agentSelectedVisible, selected !== undefined && state.cards.some(card => card.runId === selected.run)],
			// Move Up and Move Down in the palette, each while the selected card can move that way in its area (UX-3.2)
			[CONTEXT.agentSelectedCanMoveUp, selected?.canMoveUp === true],
			[CONTEXT.agentSelectedCanMoveDown, selected?.canMoveDown === true]
		];
		for (const [key, value] of keys) {
			if (this.contextSaid.get(key) !== value) {
				this.contextSaid.set(key, value);
				void vscode.commands.executeCommand('setContext', key, value);
			}
		}
	}

	/** The view's own progress until this window's runs are known: no false empty state is drawn meanwhile (PANEL-1.1). */
	private showLoading(): void {
		if (!this.model.state().loading || this.progressing) {
			return;
		}
		this.progressing = true;
		void vscode.window.withProgress({ location: { viewId: PANEL_VIEW } }, () => new Promise<void>(resolve => {
			const changed = this.model.onDidChange(state => {
				if (!state.loading) {
					changed.dispose();
					this.progressing = false;
					resolve();
				}
			});
		}));
	}

	private html(webview: vscode.Webview, media: vscode.Uri, page: vscode.Uri): string {
		const nonce = crypto.randomBytes(16).toString('base64');
		const styles = webview.asWebviewUri(vscode.Uri.joinPath(media, 'panel.css'));
		const script = webview.asWebviewUri(vscode.Uri.joinPath(page, 'webview.js'));
		const avatars = webview.asWebviewUri(vscode.Uri.joinPath(media, 'agents')).toString();
		const strings: Strings = {
			agents: vscode.l10n.t("Agents"),
			// The empty panel's buttons, without an ellipsis (PANEL-1.2)
			newAgent: vscode.l10n.t("New Agent"),
			resumeAgent: vscode.l10n.t("Resume Agent"),
			showAllAgents: vscode.l10n.t("Show All Agents"),
			// The empty panel, for why it is empty (PANEL-1.2)
			noRunningAgents: vscode.l10n.t("No agents are running. Start a new agent on this machine or a remote host, or resume a previous session."),
			noMatch: vscode.l10n.t("No agents match the current filter. Show all agents or start a new one."),
			otherAgent: vscode.l10n.t("No agents match the current filter, though 1 other agent is running. Show all agents to view it, or start a new one."),
			// {0} is how many running agents the filter hides, 2 or more
			otherAgents: vscode.l10n.t("No agents match the current filter, though {0} other agents are running. Show all agents to view them, or start a new one."),
			// When an agent started, in its details (PANEL-1.5). {0} is how long ago: just now, 5 mins ago, 2 hrs ago
			started: vscode.l10n.t("Started {0}"),
			// What a screen reader hears before each line of a card's details and in its description (PANEL-1.5)
			session: vscode.l10n.t("Session: {0}"),
			reference: vscode.l10n.t("Agent reference: {0}"),
			startTime: vscode.l10n.t("Start time: {0}"),
			location: vscode.l10n.t("Location: {0}"),
			path: vscode.l10n.t("Path: {0}"),
			// How long ago (UX-2.4): {0} is how many; the full forms are what a screen reader hears
			ago: {
				seconds: vscode.l10n.t("{0} seconds ago"),
				minute: vscode.l10n.t("{0} minute ago"),
				minutes: vscode.l10n.t("{0} minutes ago"),
				hour: vscode.l10n.t("{0} hour ago"),
				hours: vscode.l10n.t("{0} hours ago"),
				week: vscode.l10n.t("{0} week ago"),
				weeks: vscode.l10n.t("{0} weeks ago"),
				month: vscode.l10n.t("{0} month ago"),
				months: vscode.l10n.t("{0} months ago"),
				year: vscode.l10n.t("{0} year ago"),
				years: vscode.l10n.t("{0} years ago"),
				now: vscode.l10n.t("just now"),
				secs: vscode.l10n.t("{0} secs ago"),
				min: vscode.l10n.t("{0} min ago"),
				mins: vscode.l10n.t("{0} mins ago"),
				hr: vscode.l10n.t("{0} hr ago"),
				hrs: vscode.l10n.t("{0} hrs ago"),
				day: vscode.l10n.t("{0} day ago"),
				days: vscode.l10n.t("{0} days ago"),
				wk: vscode.l10n.t("{0} wk ago"),
				wks: vscode.l10n.t("{0} wks ago"),
				mo: vscode.l10n.t("{0} mo ago"),
				mos: vscode.l10n.t("{0} mos ago"),
				yr: vscode.l10n.t("{0} yr ago"),
				yrs: vscode.l10n.t("{0} yrs ago")
			}
		};
		return `<!DOCTYPE html>
<html lang="${escapeAttribute(vscode.env.language)}" data-vscode-context='{"preventDefaultContextMenuItems":true}'>
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src ${webview.cspSource}; img-src ${webview.cspSource}; script-src 'nonce-${nonce}';">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<link rel="stylesheet" href="${styles}">
</head>
<body>
<div id="list" role="listbox" aria-label="${escapeAttribute(strings.agents)}"></div>
<div id="empty" hidden></div>
<script nonce="${nonce}">window.FACADE_STRINGS = ${JSON.stringify(strings).replace(/</g, '\\u003c')}; window.FACADE_LOGOS = ${JSON.stringify(avatars).replace(/</g, '\\u003c')};</script>
<script nonce="${nonce}" src="${script}"></script>
</body>
</html>`;
	}
}

/** What the webview sent, for the log: its JSON's start, or its kind where it has none. */
function describe(raw: unknown): string {
	try {
		return String(JSON.stringify(raw)).slice(0, 200);
	} catch {
		return typeof raw;
	}
}

function escapeAttribute(text: string): string {
	return text.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;');
}
