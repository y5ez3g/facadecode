/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import type { FacadeResult, RunFacts } from '../core/ports';
import { cardStateOf, dotOf, type CardState } from '../core/status';
import { PROGRAM_ICON, robotOf } from '../base/robot';
import type { Card, DetailPlace } from '../webview/protocol';
import { cliDisplayName } from './presentation';

/** The words a card is said in, in the person's language (PANEL-1.4, 1.5, COLLABORATION-2.2). */
export interface CardWords {
	/** Each state as the accessible label says it (PANEL-1.4). */
	readonly states: { readonly [state in CardState]: string };
	/** The second line's words (PANEL-1.4), each `{0}` its CLI's. */
	readonly error: (words: string) => string;
	readonly errorUnworded: string;
	readonly toolsDisconnected: string;
	readonly toolsUnavailable: string;
	readonly noInitialState: string;
	readonly permission: string;
	readonly permissionWorded: (words: string) => string;
	readonly input: string;
	readonly inputWorded: (words: string) => string;
	readonly signIn: string;
	readonly action: string;
	readonly actionWorded: (words: string) => string;
	/** `Starting {0}…`, {0} the CLI's name. */
	readonly startingCli: (cli: string) => string;
	readonly readyForInput: string;
	readonly working: string;
	readonly newResponse: string;
	readonly stateUnavailable: string;
	/** A Facade result's summary (COLLABORATION-2.2), each `{0}` the other agent's name, or the recipient's reference. */
	readonly results: {
		readonly requires: { readonly [need in Extract<FacadeResult, { kind: 'requires' }>['need']]: (agent: string) => string };
		readonly toolsUnavailable: (agent: string) => string;
		readonly error: (agent: string) => string;
		readonly ended: { readonly [how in Extract<FacadeResult, { kind: 'ended' }>['how']]: (agent: string) => string };
		readonly started: (agent: string) => string;
		readonly sendFailed: (recipient: string) => string;
		readonly other: string;
	};
	/** The accessible label's words (PANEL-1.5): `Pinned`, and the second line's source said in words rather than by its mark. */
	readonly pinned: string;
	readonly lastInput: (text: string) => string;
	readonly lastFromAgent: (sender: string, text: string) => string;
	readonly lastFromCommandLine: (text: string) => string;
	readonly facadeResult: (summary: string) => string;
}

/** The words a card is said in, in the window's language (PANEL-1.4, 1.5). */
export function cardWords(): CardWords {
	return {
		states: {
			starting: vscode.l10n.t("Starting"),
			working: vscode.l10n.t("Working"),
			attention: vscode.l10n.t("Attention required"),
			error: vscode.l10n.t("Error"),
			done: vscode.l10n.t("Done"),
			idle: vscode.l10n.t("Idle"),
			unknown: vscode.l10n.t("Unknown"),
			reconnecting: vscode.l10n.t("Reconnecting…")
		},
		// {0} is the error its CLI reported, in its own words
		error: words => vscode.l10n.t("Error: {0}", words),
		errorUnworded: vscode.l10n.t("Error: check terminal"),
		toolsDisconnected: vscode.l10n.t("Facade tools disconnected"),
		toolsUnavailable: vscode.l10n.t("Facade tools unavailable"),
		noInitialState: vscode.l10n.t("Startup timed out: check terminal"),
		permission: vscode.l10n.t("Permission required"),
		// {0} is what its CLI asks permission for, in its own words
		permissionWorded: words => vscode.l10n.t("Permission required: {0}", words),
		input: vscode.l10n.t("Input required"),
		// {0} is its CLI's question, in its own words
		inputWorded: words => vscode.l10n.t("Input required: {0}", words),
		signIn: vscode.l10n.t("Sign-in required"),
		action: vscode.l10n.t("Action required"),
		// {0} is what its CLI waits for, in its own words
		actionWorded: words => vscode.l10n.t("Action required: {0}", words),
		// {0} is the CLI's name, such as Claude Code
		startingCli: cli => vscode.l10n.t("Starting {0}…", cli),
		readyForInput: vscode.l10n.t("Ready for input"),
		working: vscode.l10n.t("Working on a task"),
		newResponse: vscode.l10n.t("New response"),
		stateUnavailable: vscode.l10n.t("State unavailable: check terminal"),
		results: {
			// {0} is the other agent's name
			requires: {
				permission: agent => vscode.l10n.t("{0} requires permission", agent),
				input: agent => vscode.l10n.t("{0} requires input", agent),
				'sign-in': agent => vscode.l10n.t("{0} requires sign-in", agent),
				attention: agent => vscode.l10n.t("{0} requires attention", agent)
			},
			toolsUnavailable: agent => vscode.l10n.t("{0}: Facade tools unavailable", agent),
			error: agent => vscode.l10n.t("{0} encountered an error", agent),
			ended: {
				stopped: agent => vscode.l10n.t("{0} stopped", agent),
				crashed: agent => vscode.l10n.t("{0} crashed", agent),
				ended: agent => vscode.l10n.t("{0} ended", agent)
			},
			started: agent => vscode.l10n.t("{0} started", agent),
			// {0} is the recipient's reference, such as a3@devbox
			sendFailed: recipient => vscode.l10n.t("Message to {0} failed", recipient),
			other: vscode.l10n.t("Agent update")
		},
		pinned: vscode.l10n.t("Pinned"),
		lastInput: text => vscode.l10n.t("Last input: {0}", text),
		// {0} is the agent that sent it; {1} its text
		lastFromAgent: (sender, text) => vscode.l10n.t("Last message from agent {0}: {1}", sender, text),
		lastFromCommandLine: text => vscode.l10n.t("Last message from the command line: {0}", text),
		facadeResult: summary => vscode.l10n.t("Facade result: {0}", summary)
	};
}

/** The mark of the person's own input on its card: someone at a computer, as `📨` marks a message and `🔔` a Facade result (PANEL-1.4). */
export const PERSON_MARK = '\u{1F9D1}‍\u{1F4BB}';
const MESSAGE_MARK = '\u{1F4E8}';
const RESULT_MARK = '\u{1F514}';

/** What a card's dot and second line say (PANEL-1.4), and the second line as a screen reader hears it (PANEL-1.5). */
export interface CardStatus {
	readonly state: CardState;
	readonly dot: Card['dot'];
	readonly stateText: string;
	readonly line: string;
	readonly heard: string;
}

/** Its CLI's words with a leading word of theirs removed, as the second line says them (PANEL-1.4); empty where nothing is left. */
function wordsOf(text: string | undefined, leading: RegExp): string {
	return (text ?? '').trim().replace(leading, '').trim();
}

/**
 * A card's dot and second line (PANEL-1.4): the first of six that holds - an error; an unreachable machine; what it requires the person
 * for; its start; the last item sent to it, marked by who sent it as Facade Framework's record keeps it; else its state's own words.
 * `editorDone` is Done's editor layer, which the model decides.
 */
export function statusOf(facts: RunFacts, words: CardWords, editorDone = false): CardStatus {
	const state = cardStateOf(facts, editorDone);
	const stateText = words.states[state];
	const plain = (line: string) => ({ state, dot: dotOf(state), stateText, line, heard: line });
	switch (state) {
		case 'error': {
			const cli = wordsOf(facts.error?.reason, /^error:\s*/iu);
			return plain(cli ? words.error(cli)
				: facts.tools === 'unavailable' ? facts.toolsProblem === 'disconnected' ? words.toolsDisconnected : words.toolsUnavailable
					: facts.notReady ? words.noInitialState : words.errorUnworded);
		}
		case 'reconnecting':
			return plain(stateText);
		case 'attention': {
			const text = wordsOf(facts.blocker?.text, /^(?:approve|answer)\b[:\s]*/iu);
			switch (facts.blocker?.kind) {
				case 'permission': return plain(text ? words.permissionWorded(text) : words.permission);
				case 'question': return plain(text ? words.inputWorded(text) : words.input);
				case 'auth': return plain(words.signIn);
				default: return plain(text ? words.actionWorded(text) : words.action);
			}
		}
		case 'starting':
			return plain(words.startingCli(cliDisplayName(facts.displayName)));
	}
	const said = facts.said;
	if (said !== undefined) {
		const source = facts.saidSource;
		switch (source?.kind) {
			case 'agent': {
				const sender = source.name || source.alias || '-';
				return { state, dot: dotOf(state), stateText, line: `${MESSAGE_MARK} ${sender}: ${said}`, heard: words.lastFromAgent(sender, said) };
			}
			case 'commandLine':
				return { state, dot: dotOf(state), stateText, line: `${MESSAGE_MARK} ${said}`, heard: words.lastFromCommandLine(said) };
			case 'facade': {
				const summary = resultText(source.result, words);
				return { state, dot: dotOf(state), stateText, line: `${RESULT_MARK} ${summary}`, heard: words.facadeResult(summary) };
			}
			default:
				return { state, dot: dotOf(state), stateText, line: `${PERSON_MARK} ${said}`, heard: words.lastInput(said) };
		}
	}
	return plain(state === 'working' ? words.working : state === 'idle' ? words.readyForInput : state === 'done' ? words.newResponse : words.stateUnavailable);
}

/** A Facade result's summary (COLLABORATION-2.2), worded from what Facade Framework's record says it reports, never from its text. */
function resultText(result: FacadeResult | undefined, words: CardWords): string {
	const { results } = words;
	switch (result?.kind) {
		case 'requires': return results.requires[result.need](result.agent);
		case 'toolsUnavailable': return results.toolsUnavailable(result.agent);
		case 'error': return results.error(result.agent);
		case 'ended': return results.ended[result.how](result.agent);
		case 'started': return results.started(result.agent);
		case 'sendFailed': return results.sendFailed(result.recipient);
		default: return results.other;
	}
}

/** The maker avatars of the built-in CLIs, by API ID, in `media/agents` (PANEL-1.3). */
const AVATARS: { readonly [cli: string]: string } = {
	claude: 'avatar-claude.png',
	codex: 'avatar-codex.png',
	agy: 'avatar-antigravity.png',
	muse: 'avatar-muse.png',
	opencode: 'avatar-opencode.png',
	pi: 'avatar-pi.png',
	devin: 'avatar-devin.png',
	grok: 'avatar-grok.png',
	'kiro-cli': 'avatar-kiro.png',
	qoder: 'avatar-qoder.png',
	omp: 'avatar-omp.png',
	copilot: 'avatar-copilot.png'
};

/**
 * A card's avatar (PANEL-1.3, CONFIGURATION-2.4), by the icon its CLI's entry shows: a built-in's maker avatar, or a robot. Anything else
 * - a CLI's name where no icon is known for it - shows a program's.
 */
export function avatarOf(icon: string): NonNullable<Card['avatar']> {
	const known = Object.hasOwn(AVATARS, icon) || robotOf(icon) ? icon : PROGRAM_ICON;
	return Object.hasOwn(AVATARS, known) ? { file: AVATARS[known] } : { file: `robot-${robotOf(known)}-face.svg`, eyes: 'robot-eyes.svg' };
}

/** What the model decides of a card beside its facts. */
export interface CardInput {
	readonly selected: boolean;
	/** Its name repeats among this window's cards (PANEL-1.3). */
	readonly repeated: boolean;
	readonly menu: Card['menu'];
	readonly words: CardWords;
	/** Done's editor layer (PANEL-1.4). */
	readonly editorDone: boolean;
	/** What its details and description name its session by: its CLI's name for it, else its title, as the card was drawn (PANEL-1.5). */
	readonly session?: string;
	/** Where it works, as its details say it, where the extension knows it (PANEL-1.5). */
	readonly place?: DetailPlace;
	readonly icon?: string;
}

/**
 * A running agent's card (PANEL-1.3-1.5): its name and full reference, its dot and second line by {@link statusOf}, and the accessible
 * label - name, reference, `Pinned`, CLI, state, second line in words. The page reckons how long ago it started.
 */
export function cardOf(facts: RunFacts, input: CardInput): Card {
	const { words } = input;
	const status = statusOf(facts, words, input.editorDone);
	const name = facts.name.trim() ? facts.name : '';
	const reference = facts.address || facts.alias;
	const pinned = facts.pin !== undefined;
	const label = [name, reference, pinned ? words.pinned : '', cliDisplayName(facts.displayName), status.stateText, status.heard === status.stateText ? '' : status.heard]
		.filter(Boolean).join(', ');
	const session = input.session?.trim();
	return {
		runId: facts.id,
		selected: input.selected,
		name,
		reference,
		...(input.repeated && name ? { repeated: true as const } : {}),
		...(pinned ? { pinned: true as const } : facts.pinnable ? { pinnable: true as const } : {}),
		avatar: avatarOf(input.icon ?? facts.cli),
		dot: status.dot,
		stateText: status.stateText,
		line: status.line,
		label,
		...(session ? { session } : {}),
		...(input.place ? { place: input.place } : {}),
		path: facts.cwd,
		...(facts.startedAt !== undefined ? { startedAt: facts.startedAt } : {}),
		menu: input.menu
	};
}
