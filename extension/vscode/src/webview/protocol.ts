/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// The panel's wire contract (VIEW-58): plain types shared by the host (`src/ui`) and the page. The host applies every business
// rule - order, filter, dot, second line, details, menu - and the page only draws what it is sent and reports what the person did.
// The one function here says how long ago something was: Resume Agent's rows and the page's details say it alike.

export type PlaceIcon = 'repo' | 'worktree' | 'folder';

/** Where an agent works, as its details say it (VIEW-33): its location's icon, name and quieter context. */
export interface DetailPlace {
	readonly icon: PlaceIcon;
	readonly name: string;
	readonly context: string;
}

export interface Card {
	/** VIEW-41: the Pinned section for a Pin, otherwise the main folder on its machine. */
	readonly project?: { readonly key: string; readonly name: string };
	readonly runId: string;
	readonly selected: boolean;
	readonly name: string;
	readonly reference: string;
	/** VIEW-13: the ID shown beside a repeated name. The full reference above stays available for details. */
	readonly nameTag?: string;
	readonly pinned?: true;
	readonly pinnable?: true;
	/** Session uses the terminal tab font glyph. Contact uses the maker image or robot face (VIEW-15). */
	readonly tabIcon?: string;
	readonly avatar?: { readonly file: string; readonly eyes?: string };
	readonly dot: 'working' | 'attention' | 'error' | 'none';
	readonly stateText: string;
	readonly line: string;
	readonly label: string;
	readonly session?: string;
	/** Where it works, as the extension knows it: none until it does (VIEW-33). */
	readonly place?: DetailPlace;
	readonly path: string;
	readonly startedAt: number;
	readonly menu: { readonly moveUp: boolean; readonly moveDown: boolean };
}

/** Where a card's agent works, read for its details where the extension did not know it (VIEW-33). */
export interface DetailFacts {
	readonly runId: string;
	readonly place?: DetailPlace;
}

export interface PanelState {
	readonly style?: 'session' | 'contact';
	readonly clockAt?: number;
	readonly revision: number;
	readonly loading: boolean;
	readonly cards: readonly Card[];
	readonly cardCount: number;
	/** An opaque key of the current filter: the cards a new one shows enter without motion (VIEW-50). */
	readonly filter: string;
	readonly empty?: 'noAgents' | 'noMatch';
	readonly hidden: number;
	readonly exited?: readonly string[];
}

export type Act = 'open' | 'new' | 'resume' | 'showAll' | 'rename' | 'pin' | 'unpin';

/** The host's answer to one action of the page that asked: `gone` (its card's run is gone) or `failed`. */
export interface Outcome {
	readonly action: string;
	readonly ok: boolean;
	readonly reason?: 'gone' | 'failed';
}

/** Native list scrolling and scrollbar appearance (VIEW-65): the person's settings and the window's zoom. */
export interface Scrolling {
	/** `workbench.list.mouseWheelScrollSensitivity`: what a wheel's movement is multiplied by. */
	readonly sensitivity: number;
	/** `workbench.list.fastScrollSensitivity`: by how much more with Alt held. */
	readonly fastSensitivity: number;
	/** `workbench.list.smoothScrolling`: whether a mouse wheel's scroll glides. */
	readonly smooth: boolean;
	/** `1.2 ^ window.zoomLevel`, which Chrome multiplies a wheel's movement by. */
	readonly zoomFactor: number;
	/** `workbench.list.scrollByPage`: track clicks page instead of centering; absent from older hosts, defaults to false. */
	readonly scrollByPage?: boolean;
	/** Effective `workbench.experimental.modernUI`; absent from older hosts, defaults to the traditional list appearance. */
	readonly modernUI?: boolean;
}

export interface Strings {
	readonly agents: string;
	readonly newAgent: string;
	readonly resumeAgent: string;
	readonly showAllAgents: string;
	readonly noRunningAgents: string;
	readonly otherAgent: string;
	readonly otherAgents: string;
	readonly started: string;
	readonly session: string;
	readonly reference: string;
	readonly location: string;
	readonly path: string;
	readonly ago: AgoWords;
}

type AgeUnit = 'second' | 'minute' | 'hour' | 'day' | 'week' | 'month' | 'year';

/** The phrases of an age a person sees, `{0}` its number: each unit's for more than one, then its for one (PICK-35). */
export type AgoWords = { readonly now: string } & { readonly [unit in AgeUnit]: readonly [many: string, one?: string] };

/** Each unit of an age, its seconds, and the age from which the next one says it. */
const AGES: readonly (readonly [unit: AgeUnit, seconds: number, until: number])[] = [
	['second', 1, 60], ['minute', 60, 3_600], ['hour', 3_600, 86_400], ['day', 86_400, 604_800], ['week', 604_800, 2_592_000],
	['month', 2_592_000, 31_536_000], ['year', 31_536_000, Infinity]
];

/**
 * How long ago `time` was (PICK-35, VIEW-36), by the units and rounding of VS Code's `fromNow` (Microsoft, MIT; ThirdPartyNotices.txt)
 * but `now` under 30 seconds: in the short `words` a person sees, or `full` in the language's own words and plural forms, as a screen
 * reader hears it (VIEW-39). A time ahead of `now`, which can supply no honest age, is said as its date and time.
 */
export function ago(time: number, now: number, language: string | undefined, words: AgoWords, full = false): string {
	if (time > now) {
		return new Intl.DateTimeFormat(language, { dateStyle: 'medium', timeStyle: 'medium' }).format(time);
	}
	const age = Math.round((now - time) / 1_000);
	if (age < 30) {
		return words.now;
	}
	const [unit, seconds] = AGES.find(([, , until]) => age < until)!;
	const count = Math.round(age / seconds), [many, one = many] = words[unit];
	return full ? new Intl.RelativeTimeFormat(language).format(-count, unit) : (count === 1 ? one : many).replace('{0}', String(count));
}
