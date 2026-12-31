/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import type { RunFacts } from '../core/ports';
import { PROGRAM_ICON, ROBOT_ICONS, robotOf } from '../base/robot';
import type { Card, DetailPlace } from '../webview/protocol';
import { cliDisplayName } from './presentation';

/** The mark of the person's own input on its card: someone at a computer, as `📨` marks a message and `🔔` a Facade result (VIEW-29). */
export const PERSON_MARK = '\u{1F9D1}‍\u{1F4BB}';
const MESSAGE_MARK = '\u{1F4E8}';
const RESULT_MARK = '\u{1F514}';

/**
 * The title that Facade Framework 0.1.2 and later give a notice, such as `Agent Cedar (a7@mac) · Blocked`, with the space that joins
 * it to the rest in `said`. The card leaves it out (VIEW-30).
 */
const NOTICE_TITLE = /^(?:Message \S+ to|Agent) (?:.+? \()?a\d+(?:@[^\s()]+)?\)? · (?:Not delivered|Delivery unconfirmed|Blocked|Error|Ended) /u;

/** What a card says of its agent (VIEW-25). */
export interface CardStatus {
	readonly dot: Card['dot'];
	/** Its state's own sentence: the second line where nothing sent takes its place, and what a screen reader hears of the state (VIEW-38). */
	readonly stateText: string;
	/** The last item sent, where the second line says it: as it is shown, and as a screen reader hears it (VIEW-29, VIEW-38). */
	readonly sent?: { readonly line: string; readonly heard: string };
}

/**
 * A card's dot and words (VIEW-22, VIEW-25), straight from Facade Framework's record: an error first, then an unreachable machine, then
 * the state. The last item sent takes the place of a state that asks nothing of the person.
 */
export function statusOf({ framework, disconnected, cli, said }: RunFacts, contact = true): CardStatus {
	const state = framework?.state, words = framework?.detail?.text?.trim();
	if (state === 'error') {
		return { dot: 'error', stateText: errorText(framework?.detail?.reason, words) };
	}
	if (disconnected) {
		return { dot: 'none', stateText: vscode.l10n.t("Reconnecting…") };
	}
	const sent = said && sentOf(said, contact);
	switch (state) {
		case 'waiting_for_you':
			// One line whatever the kind of wait: the kind is Facade Framework's reading of the CLI (VIEW-27).
			// {0} is what its CLI asks the person for, in its own words: a permission, a question, a sign-in or anything else
			return { dot: 'attention', stateText: words ? vscode.l10n.t("Action required: {0}", words) : vscode.l10n.t("Action required: Check the terminal") };
		case 'starting':
			// {0} is the CLI's name, such as Claude Code
			return { dot: 'working', stateText: vscode.l10n.t("Starting {0}…", cliDisplayName(cli)) };
		case 'working':
			return { dot: 'working', stateText: vscode.l10n.t("Working…"), sent };
		case 'idle':
		case 'just_done':
			return { dot: 'none', stateText: vscode.l10n.t("Ready for input"), sent };
		default:
			return { dot: 'none', stateText: vscode.l10n.t("Status unavailable: Check the terminal"), sent };
	}
}

/** What went wrong (VIEW-26): Facade Framework's own reason, whose words beside it are for a log; else its CLI's words, without a leading `Error:` of theirs. */
function errorText(reason: string | undefined, words: string | undefined): string {
	switch (reason) {
		case 'not_ready': return vscode.l10n.t("Error: Startup timed out");
		case 'tools_unavailable': return vscode.l10n.t("Error: Facade tools unavailable");
	}
	const own = words?.replace(/^error:\s*/iu, '');
	// {0} is the error its CLI reported, in its own words
	return own ? vscode.l10n.t("Error: {0}", own) : vscode.l10n.t("Error: Check the terminal");
}

/** The last item sent, marked in two-line cards by who sent it as Facade Framework's record keeps it (VIEW-29), and said in words (VIEW-38). */
function sentOf({ from, from_name, text }: NonNullable<RunFacts['said']>, contact: boolean): CardStatus['sent'] {
	const line = (mark: string, shown = text) => contact ? `${mark} ${shown}` : shown;
	switch (from) {
		case 'human': return { line: line(PERSON_MARK), heard: vscode.l10n.t("Last input: {0}", text) };
		case 'command_line': return { line: line(MESSAGE_MARK), heard: vscode.l10n.t("Last message from the command line: {0}", text) };
		case 'facade': return { line: line(RESULT_MARK, text.replace(NOTICE_TITLE, '')), heard: vscode.l10n.t("Facade Code notification: {0}", text) };
		// {0} is the agent that sent it; {1} its text
		default: return { line: line(MESSAGE_MARK), heard: vscode.l10n.t("Last message from agent {0}: {1}", from_name?.trim() || from, text) };
	}
}

/** The maker avatars of the built-in CLIs, by API ID, in `media/agents` (VIEW-15). */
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
	copilot: 'avatar-copilot.png',
	kimi: 'avatar-kimi.png',
	qwen: 'avatar-qwen.png'
};

/**
 * A card's avatar (VIEW-15), by the icon its CLI's entry shows: a built-in's maker avatar, or a robot. Anything else
 * - a CLI's name where no icon is known for it - shows a program's.
 */
export function avatarOf(icon: string): NonNullable<Card['avatar']> {
	const known = Object.hasOwn(AVATARS, icon) || robotOf(icon) ? icon : PROGRAM_ICON;
	return Object.hasOwn(AVATARS, known) ? { file: AVATARS[known] } : { file: `robot-${robotOf(known)}-face.svg`, eyes: 'robot-eyes.svg' };
}

/** The tab fonts' glyphs in manifest order (TAB-13, VIEW-15). Unknown programs use the same pearl robot as their tab. */
const BUILT_INS = Object.keys(AVATARS);
export function tabIconOf(icon: string): string {
	const cli = BUILT_INS.indexOf(icon);
	if (cli >= 0) {
		return String.fromCodePoint(0xE001 + cli);
	}
	return String.fromCodePoint(0xE200 + ROBOT_ICONS.indexOf(robotOf(icon) ? icon : PROGRAM_ICON));
}

/** What the model decides of a card beside its facts. */
export interface CardInput {
	readonly style?: 'session' | 'contact';
	readonly selected: boolean;
	/** Its name repeats among this window's cards (VIEW-13). */
	readonly repeated: boolean;
	/** Another visible Pin shares this name and agent ID (VIEW-13). */
	readonly qualifyId?: boolean;
	readonly menu: Card['menu'];
	/** Where it works, as its details say it, where the extension knows it (VIEW-33). */
	readonly place?: DetailPlace;
	readonly icon?: string;
}

/**
 * A running agent's card (VIEW-12, VIEW-25, VIEW-38): its name and full reference, its dot and words by {@link statusOf}, and the accessible
 * label - name, reference, `Pinned`, CLI, state, the last item sent. The page reckons how long ago it started.
 */
export function cardOf(facts: RunFacts, input: CardInput): Card {
	const { dot, stateText, sent } = statusOf(facts, input.style !== 'session');
	const name = facts.name.trim() ? facts.name : '';
	const reference = facts.address || facts.alias;
	const machine = facts.framework?.machine || facts.framework?.reference.machine_id;
	const nameTag = input.qualifyId ? (facts.address || (machine ? `${facts.alias}@${machine}` : facts.alias)) : facts.alias;
	const pinned = facts.pin !== undefined;
	const label = [name, reference, pinned ? vscode.l10n.t("Pinned") : '', cliDisplayName(facts.cli), stateText, sent?.heard].filter(Boolean).join(', ');
	const icon = input.icon ?? facts.cli;
	return {
		runId: facts.id,
		selected: input.selected,
		name,
		reference,
		...(input.repeated && name ? { nameTag } : {}),
		...(pinned ? { pinned: true as const } : facts.pinnable ? { pinnable: true as const } : {}),
		...(input.style === 'session' ? { tabIcon: tabIconOf(icon) } : { avatar: avatarOf(icon) }),
		dot,
		stateText,
		line: sent?.line ?? stateText,
		label,
		...(facts.sessionName ? { session: facts.sessionName } : {}),
		...(input.place ? { place: input.place } : {}),
		path: facts.cwd,
		startedAt: facts.startedAt,
		menu: input.menu
	};
}
