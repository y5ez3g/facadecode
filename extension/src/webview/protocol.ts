/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// The panel's wire contract (PANEL-3.1): plain types shared by the host (`src/ui`) and the page. The host applies every business
// rule - order, filter, dot, second line, details, menu - and the page only draws what it is sent and reports what the person did.

export type PlaceIcon = 'repo' | 'worktree' | 'folder';

/** Where an agent works, as its details say it (PANEL-1.5): its location's icon, name and quieter context. */
export interface DetailPlace {
	readonly icon: PlaceIcon;
	readonly name: string;
	readonly context: string;
}

export interface Card {
	readonly runId: string;
	readonly selected: boolean;
	readonly name: string;
	readonly reference: string;
	readonly repeated?: true;
	readonly pinned?: true;
	readonly pinnable?: true;
	readonly avatar?: { readonly file: string; readonly eyes?: string };
	readonly dot: 'working' | 'attention' | 'error' | 'none';
	readonly stateText: string;
	readonly line: string;
	readonly label: string;
	readonly session?: string;
	/** Where it works, as the extension knows it: none until it does (PANEL-1.5). */
	readonly place?: DetailPlace;
	readonly path: string;
	readonly startedAt?: number;
	readonly menu: { readonly moveUp: boolean; readonly moveDown: boolean };
}

/** Where a card's agent works, read for its details where the extension did not know it (PANEL-1.5). */
export interface DetailFacts {
	readonly runId: string;
	readonly place?: DetailPlace;
}

export interface PanelState {
	readonly clockAt?: number;
	readonly revision: number;
	readonly loading: boolean;
	readonly cards: readonly Card[];
	readonly cardCount: number;
	/** An opaque key of the current filter: the cards a new one shows enter without motion (UX-2.2). */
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

/** Native list scrolling and scrollbar appearance (PANEL-3.3): the person's settings and the window's zoom. */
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

/** How long ago, as Resume Agent's list says it: one word for now, and for each unit its one and its many. */
export interface AgoWords {
	readonly now: string;
	readonly secs: string;
	readonly min: string;
	readonly mins: string;
	readonly hr: string;
	readonly hrs: string;
	readonly day: string;
	readonly days: string;
	readonly wk: string;
	readonly wks: string;
	readonly mo: string;
	readonly mos: string;
	readonly yr: string;
	readonly yrs: string;
	readonly seconds: string;
	readonly minute: string;
	readonly minutes: string;
	readonly hour: string;
	readonly hours: string;
	readonly week: string;
	readonly weeks: string;
	readonly month: string;
	readonly months: string;
	readonly year: string;
	readonly years: string;
}

export interface Strings {
	readonly agents: string;
	readonly newAgent: string;
	readonly resumeAgent: string;
	readonly showAllAgents: string;
	readonly noRunningAgents: string;
	readonly noMatch: string;
	readonly otherAgent: string;
	readonly otherAgents: string;
	readonly started: string;
	readonly session: string;
	readonly reference: string;
	readonly startTime: string;
	readonly location: string;
	readonly path: string;
	readonly ago: AgoWords;
}
