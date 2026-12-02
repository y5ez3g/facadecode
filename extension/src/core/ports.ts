/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// The contracts between the core and its environment (ARCHITECTURE-1.3): the core decides, these ports act. Only plain data
// crosses them, so the core is tested with fakes and never imports vscode, sockets or a CLI's screen parser.

import type { AgentRef, AgentState } from '../base/frameworkProtocol';
import type { PlaceFacts } from './names';

export interface Disposable {
	dispose(): void;
}

/** Subscribes `listener`; the returned disposable unsubscribes it. */
export type Event<T> = (listener: (value: T) => void) => Disposable;

/** One accepted launch, unique across the client network and never reassigned: `run-<32 hex>` (RULES-2.2). */
export type RunId = string;

/** A qualified execution location: `loc-<hash of environment and canonical path>` (RULES-2.4, WORKTREES-1.2). */
export type LocationId = string;

// ---------------------------------------------------------------------------------------------------------------------------
// Locations (WORKTREES-1)

export interface WorkspaceFolderInfo {
	readonly index: number;
	readonly name: string;
	/** The folder's URI as the editor has it, with any remote authority. */
	readonly uri: string;
	/** Its path in its execution environment. */
	readonly path: string;
}

export type GitState = 'none' | 'pending' | 'ok' | 'stale' | 'failed' | 'missing';

export interface Location {
	readonly id: LocationId;
	/** The execution path in its own environment, as opened (not canonicalized for display). */
	readonly path: string;
	/** The location's URI, keeping the window's remote authority (WORKTREES-3.1). */
	readonly uri: string;
	/** `local`, or the remote environment the window runs in. */
	readonly environment: string;
	/** Its branch, else its folder's name (WORKTREES-1.2). */
	readonly label: string;
	/** The workspace folders this location is associated with, first the one it is listed under. */
	readonly folders: readonly WorkspaceFolderInfo[];
	/** `folder`: an opened folder that is no Git checkout (or Git is unavailable); `checkout`: a Git checkout. */
	readonly kind: 'folder' | 'checkout';
	readonly isMain?: boolean;
	/**
	 * A workspace folder opened inside a checkout rather than at its root: a launch location of its own, no checkout root, so its icon
	 * is a folder's (WORKTREES-1.2, PANEL-1.5).
	 */
	readonly subfolder?: true;
	readonly branch?: string;
	readonly detached?: boolean;
	/** Whether this is the location a workspace folder opened (the first in its folder group). */
	readonly opened: boolean;
	readonly git: GitState;
	/**
	 * For a folder inside a main checkout, worktree or folder - a conversation's own folder, which Resume runs it in - the location it
	 * is inside: no picker offers it, and its agents count and show as that location's (WORKTREES-1.2).
	 */
	readonly within?: LocationId;
}

export interface Catalog {
	/** Editor folder order; within a folder, the opened location first (WORKTREES-1.2). */
	readonly locations: readonly Location[];
	readonly folders: readonly WorkspaceFolderInfo[];
	/** Whether Git metadata is still being read for some folder; plain folders are always present. */
	readonly pending: boolean;
}

export interface LocationRemoval {
	readonly ids: readonly LocationId[];
	readonly cause: 'folder' | 'deleted';
}

export interface LocationPort {
	/** Validates a conversation cwd inside this window, without changing successful-launch history. */
	conversationLocation?(cwd: string): Location | undefined;
	rememberLocation?(cwd: string): LocationId | undefined;
	/** Returns at once; ordinary folders are always present, Git metadata follows (WORKTREES-1.1). */
	snapshot(): Catalog;
	resolve(id: LocationId): Location | undefined;
	/** Re-reads Git where needed; errors stay with the caller (WORKTREES-1.1, 1.3). */
	refresh(): Promise<void>;
	readonly onDidChange: Event<void>;
	/** Confirmed removal only: a workspace folder removed or a worktree confirmed deleted (RULES-2.4, S11). */
	readonly onDidRemove: Event<LocationRemoval>;
	/** Whether this session reported `id` removed: removals found as the host restarts can precede reattachment (RULES-2.4). */
	removalOf(id: LocationId): LocationRemoval['cause'] | undefined;
}

/** A location from location.list, identified by its machine and path (WORKTREES-1.2). */
export interface MachineLocation extends PlaceFacts {
	readonly machine: string;
}

/** A folder's location and, inside a repository, the name of its main checkout or bare repository. */
export interface FolderRead {
	readonly location: MachineLocation;
	readonly repository?: string;
}

export interface LocationCatalog extends LocationPort {
	/** The last report for this machine's workspace folders, in report order with each path once. Never waits. */
	workspaceLocations(): readonly MachineLocation[];
	/** The exact reported location, or the folder itself as kind 'folder' and labeled with its name. */
	placeOf(machine: string, folder: string): MachineLocation;
	/** The reported location at exactly this path. The first lookup reads an unknown folder and fires onDidChange on success. */
	locationAt(machine: string, folder: string): MachineLocation | undefined;
	/** Reads the workspace and given folders again, sharing in-flight folder reads. Resolves after publishing. A workspace
	 * failure rejects with Facade Framework's reason. Other failures keep the previous report and go to the log. */
	refresh(folders?: readonly { readonly machine: string; readonly folder: string }[]): Promise<void>;
	/** Reads one folder and updates its report. Rejects with Facade Framework's reason. */
	readFolder(machine: string, folder: string): Promise<FolderRead>;
}

export interface LaunchPreferences {
	readonly cli?: string;
	readonly start?: { readonly machine: string; readonly folder: string };
	readonly localFolder?: string;
}

// ---------------------------------------------------------------------------------------------------------------------------
// CLIs (CLIS-1, CLIS-3)

export interface CliChoice {
	/** API ID: `claude`. */
	readonly id: string;
	readonly displayName: string;
	/** What it shows in New Agent, its card and its terminal tab (CONFIGURATION-2.4); none: the icon its ID shows by default. */
	readonly icon?: string;
	/** Whether a new run can start: installed, enabled and validly configured in the destination environment. */
	readonly available: boolean;
	/** Why it cannot start, in English for agents and logs; the UI shows it with a way to the CLI's settings. */
	readonly problem?: string;
	/** The same, for the person's language (UX-2.4). */
	readonly said?: FacadeReason;
	/** A built-in that is simply not installed in this environment: New Agent does not list it (LIFECYCLE-1.1). */
	readonly notInstalled?: boolean;
}

/**
 * What New Agent offers for a location (CLIS-1.1, CONFIGURATION-4.1): its CLIs, and the configuration errors no CLI stands for - the
 * settings file wrong as a whole - said apart, with the way to the settings.
 */
export interface CliChoices {
	readonly clis: readonly CliChoice[];
	/** Each by the setting it is in, its English for agents and logs, and the same for the person's language (UX-2.4). */
	readonly problems: readonly { readonly setting: string; readonly problem: string; readonly said?: FacadeReason }[];
}

export interface CliCatalogPort {
	/** Built-ins in CLIS-1.1 order, then the added CLIs, for `location`'s environment; and what no CLI stands for. */
	list(location: Location): Promise<CliChoices>;
	/** What no CLI stands for - the settings file wrong as a whole - alone, no CLI looked for (CONFIGURATION-4.1). */
	problems?(): CliChoices['problems'];
}

/** What the core asks the planner to start. */
export interface PlanRequest {
	readonly run: RunId;
	readonly alias: string;
	readonly name: string;
	readonly cli: string;
	readonly location: Location;
	readonly yolo: boolean;
	/** The exact conversation it resumes. */
	readonly resume?: { readonly sessionId: string };
	/**
	 * The built-in that ran what this start continues - the conversation it resumes, or the agent its Pin restores - where known: an
	 * entry that runs another now is refused, never started as it is (CONFIGURATION-3.4).
	 */
	readonly builtIn?: string;
	/** This start's own model and effort, over its entry's (CLIS-1.4, CONFIGURATION-3.3). */
	readonly model?: string;
	readonly effort?: string;
	/** The creation prompt, given natively where the CLI's adapter maps one (COLLABORATION-2.2). */
	readonly prompt?: string;
	/** The run's MCP shim, where orchestration is on for this start; absent, nothing is injected (RULES-4.4, CLIS-2.2). */
	readonly tools?: McpServerLaunch;
}

/** An MCP stdio server as a CLI's configuration names it (MCP-6.1). */
export interface McpServerLaunch {
	readonly command: string;
	readonly args: readonly string[];
	readonly env: { readonly [name: string]: string };
	/** The same model instructions for a client's native context hook where MCP server instructions are not exposed. */
	readonly instructions?: string;
}

/**
 * Why an agent runs without its Facade Framework tools, as the card says it in plain words (PANEL-1.4): its CLI starts through cmd.exe, which
 * cannot take their arguments; the files they need could not be written; or its folder holds another `facade` skill or server.
 */
/**
 * Why a run has no Facade Framework tools, for the person's words (CLIS-2.2): its CLI runs through cmd.exe, its files could not be written, a
 * file of the person's is in the way, or a variable of theirs the tools' would go on could not be read.
 */
export type ToolsProblem = 'cmd' | 'files' | 'conflict' | 'variable' | 'disconnected';

/** A capability as an adapter stands behind it (CLIS-2.1). */
export interface CapabilityState {
	readonly state: 'supported' | 'unavailable' | 'unverified';
	readonly reason: string;
}

/** A fully computed launch, made before any file or process exists (CLIS-4.2). */
export interface LaunchPlan {
	readonly cli: string;
	/** The built-in whose adapter runs it (CONFIGURATION-2.3): its own ID for a built-in, none for a program. */
	readonly builtIn?: string;
	readonly displayName: string;
	/** The command name, which chooses the terminal's logo. */
	readonly command: string;
	readonly executable: string;
	readonly args: readonly string[];
	readonly env: { readonly [name: string]: string };
	readonly cwd: string;
	/** The CLI's installed version where its installation says it: a diagnostic, never a gate (CLIS-2.1). */
	readonly version?: string;
	readonly model?: string;
	readonly effort?: string;
	/** Whether the Facade Extension MCP server was injected, and why not where it could not be (CLIS-2.2), by kind for the person's words. */
	readonly tools: { readonly state: 'injected' | 'not_injected' | 'unavailable'; readonly reason?: string; readonly problem?: ToolsProblem; readonly file?: string };
	/** How a requested creation prompt goes in: in the invocation, or as the first message once the process starts. */
	readonly prompt?: { readonly path: 'native' | 'post_start'; readonly capability: CapabilityState };
	/**
	 * The input reader of the run's ordinary-message input (CLIS-2.1): it recognizes the input by its layout, whatever the CLI's
	 * version. A CLI without one is never typed a message into.
	 */
	readonly input: { readonly adapter?: string; readonly capability: CapabilityState };
	/** How ptyd reads its status from its screen while it reports nothing, where its adapter names a reader (CLIS-2.3). */
	readonly screenStatus?: string;
	/** Whether its title's spinner shows its turn alone, for ptyd to read its `working` by (CLIS-2.3). */
	readonly titleSpinner?: true;
	readonly sessionId?: string;
	/** Whether a run can keep identifying its exact conversation, including after native session changes. */
	readonly exactResume?: boolean;
	/**
	 * What its start types before its first turn (COLLABORATION-2.2): `text` into its empty input, Enter once its screen shows `typed`,
	 * then `close` once it shows `ready`, while it shows `opened` - regular expressions' sources - where its first turn could not use
	 * the Facade Framework tools otherwise.
	 */
	readonly warmUp?: { readonly text: string; readonly typed: string; readonly ready: string; readonly opened: string; readonly close: string };
}

/** A reason Facade Extension itself gives, by its kind and values, so that the person's language can say it (UX-2.4); the English is its message. */
export interface FacadeReason {
	readonly kind: string;
	readonly values: readonly string[];
}

/** A launch that cannot be planned: the actual configuration or prerequisite problem, before any effect (RULES-5.1). */
export class PlanError extends Error {
	constructor(message: string, readonly reason: 'configuration_invalid' | 'not_found' | 'unsupported' | 'unavailable', readonly said?: FacadeReason) {
		super(message);
	}
}

export interface LaunchPlanner {
	plan(request: PlanRequest): Promise<LaunchPlan>;
	/** The run ended or was closed: its injected files and project references go (CLIS-2.2). */
	release(run: RunId): Promise<void>;
	/** References of runs no longer alive are released, as after a window that ended without releasing them. */
	reconcile(alive: readonly RunId[]): Promise<void>;
}

// ---------------------------------------------------------------------------------------------------------------------------
// Execution: the agent's editor terminal and its process, held by ptyd (ARCHITECTURE-2.3, LIFECYCLE-1.5, 2.2, 3.1)

/** What the terminal shows of a run, from acceptance on. */
export interface PairFacts {
	readonly run: RunId;
	readonly name: string;
	readonly cli: string;
	readonly displayName: string;
	readonly command: string;
	readonly cwd: string;
	/** Where its tab is to open, or that it stays hidden: a reload opens a pinned agent's there, in its turn (LIFECYCLE-3.5). */
	readonly tab?: TabPlace;
	/** Its agent holds a Pin: the group's one unpinned agent tab does not count it (LIFECYCLE-2.2). */
	readonly pinned?: true;
}

/**
 * Where a run's tab is, kept with its process - a reload opens a pinned agent's tab in that group (LIFECYCLE-3.5, ARCHITECTURE-3.1): open
 * in the editor group of `column`, or hidden. None is a build's that kept no such record.
 */
export type TabPlace = { readonly column: number } | 'hidden';

export type Activity = 'working' | 'not_working' | 'unknown';

/** Why a run's activity is unknown: its CLI never reported, has not reported yet, took its report back, or its screen is not read. */
export type ActivityUnknown = 'not_reporting' | 'waiting' | 'cleared' | 'screen_unrecognized' | 'screen_reset';

/** What a run's CLI reports (CLIS-2.3), mapped to activity; `error` is a known error the CLI reported. */
export interface ActivityReport {
	readonly run: RunId;
	readonly activity: Activity;
	/** Source state-episode time on the execution environment's clock; absent without source evidence. */
	readonly observedAt?: number;
	/** A native blocker the CLI reports, in its own words where it gives them. */
	readonly blocker?: { readonly kind: 'permission' | 'question' | 'auth' | 'unknown'; readonly text?: string };
	/** Why activity is unknown or in error: in English where `unknown` names the reason, as agents read it (MCP-3.1). */
	readonly reason?: string;
	/** Which reason it is, where activity is unknown: the card words it in the person's language (PANEL-1.4). */
	readonly unknown?: ActivityUnknown;
	/** `reason` in the person's words, where it is Facade Extension's own English and differs: what the card says (UX-2.4). */
	readonly reasonWords?: string;
	/** A known error the CLI reported: its own words, else Facade Extension's in English, as agents read it (UX-2.4). */
	readonly error?: string;
	/** `error` in the person's words, where it is Facade Extension's own English and differs: what the card says (UX-2.4). */
	readonly errorWords?: string;
	/** A missing supervisor connection is infrastructure uncertainty, independent of the CLI's activity. */
	readonly disconnected?: boolean;
	/** Whether this run's CLI has proven it reports activity (S12). */
	readonly reporting: boolean;
	/**
	 * Its run is still starting - its CLI has not shown its activity yet, or its Facade Framework tools have not connected - within its bound
	 * from its process start (CLIS-2.3).
	 */
	readonly awaitingActivity?: true;
	/** Its bound passed before its CLI showed its activity or its Facade Framework tools connected: it did not start properly (RULES-3.2). */
	readonly notReady?: true;
}

export interface ExitReport {
	readonly run: RunId;
	readonly code?: number;
	readonly signal?: string;
	/** Whether the adapter verified an ordinary interrupt (for example the CLI's Ctrl+C handling) caused it (RULES-3.3). */
	readonly interruptVerified: boolean;
}

/** A run still held by ptyd for this workspace, found again after a reload (LIFECYCLE-3.5). */
export interface LiveRun {
	readonly run: RunId;
	/** What the window stored with the run when it started it. */
	readonly meta: RunMeta;
	readonly pid: number;
	readonly startedAt: number;
	readonly exited?: { readonly code?: number; readonly signal?: string; readonly interruptVerified: boolean };
	/** Whether another connected window of this workspace currently claims it. */
	readonly claimedElsewhere: boolean;
	/**
	 * Whether its grace ended it and the end is not confirmed: shown red, never reattached, holding its conversation until its exit is
	 * heard (LIFECYCLE-3.5).
	 */
	readonly uncertain?: boolean;
}

export type CleanupResult = 'terminated' | 'already_exited' | 'unconfirmed' | 'failed';

/**
 * What a Facade result reports, read from the first sentence of Facade Framework's own result text, whose record has no result kind;
 * a sentence it does not recognize is `other` (COLLABORATION-2.2). `agent` is the other agent's name, `recipient` its reference.
 */
export type FacadeResult = { readonly kind: 'requires'; readonly agent: string; readonly need: 'permission' | 'input' | 'sign-in' | 'attention' }
	| { readonly kind: 'toolsUnavailable'; readonly agent: string }
	| { readonly kind: 'error'; readonly agent: string }
	| { readonly kind: 'ended'; readonly agent: string; readonly how: 'stopped' | 'crashed' | 'ended' }
	| { readonly kind: 'started'; readonly agent: string }
	| { readonly kind: 'sendFailed'; readonly recipient: string }
	| { readonly kind: 'other' };

/**
 * Who sent what a card's second line says, as Facade Framework's record keeps it (PANEL-1.4, 1.5): the person typing in its terminal,
 * `facade send` from the command line, another agent by its name, or a Facade result. `alias` and `window` are an earlier build's
 * and are never set for a Facade Framework card.
 */
export type SaidSource = { readonly kind: 'person' } | { readonly kind: 'commandLine' }
	| { readonly kind: 'agent'; readonly name?: string; readonly alias?: string; readonly window?: string }
	| { readonly kind: 'facade'; readonly result?: FacadeResult };

export interface ExecutionPort {
	readonly onDidIdentify?: Event<{ readonly run: RunId; readonly sessionId: string | null; readonly cwd?: string }>;
	readonly onDidPinTab?: Event<{ readonly run: RunId; readonly pinned: boolean }>;
	/** The person pressed Enter over text in a run's input, and its CLI took it (PANEL-1.4): that text, as its input drew it. */
	readonly onDidSubmit?: Event<{ readonly run: RunId; readonly text: string }>;
	pinTab?(run: RunId, pinned: boolean): void;
	/** Turns the spinner on the run's tab while its card's dot is green, and stops it otherwise (LIFECYCLE-2.2). */
	spin?(run: RunId, busy: boolean): void;
	conversations?(): Promise<readonly ConversationKey[]>;
	/**
	 * Creates the run's terminal at once, before any process: the same terminal is used through startup (LIFECYCLE-1.5). Its tab opens
	 * then - `hidden`, as for an agent another agent starts, it opens only as the person opens the agent (LIFECYCLE-2.2), or, a pinned
	 * agent's a reload or a restart brings back, in its turn (openPinned).
	 */
	openPair(facts: PairFacts, options: { readonly reveal: boolean; readonly hidden?: boolean }): void;
	/** Writes a line of startup progress or failure into the run's terminal (UX-1.1: existing surfaces). */
	note(run: RunId, text: string): void;
	/** Starts the planned process in the run's existing terminal. Rejects with the actual error when it cannot. */
	spawn(run: RunId, plan: LaunchPlan, meta: RunMeta): Promise<{ readonly pid: number; readonly startedAt: number }>;
	/** Reattaches a live run's existing process to a new terminal after reload, without duplicating output, its tab hidden (LIFECYCLE-3.5). */
	attach(live: LiveRun, facts: PairFacts): Promise<void>;
	/**
	 * Opens the tab of a pinned agent a reload or a restart brings back, in its turn: in its recorded group, else the active one, in front
	 * there, its mark put on before this settles - nothing given back, the panel's selection unmoved (LIFECYCLE-3.4, 3.5).
	 */
	openPinned?(run: RunId): Promise<void>;
	/** A reload's or a restart's pinned tabs are open: the panel's selection goes to the last one opened, where one did (PANEL-2.1). */
	pinnedOpened?(): void;
	/**
	 * A pinned sequence is over, none of its tabs still to open: a recreated local registry may retire its predecessor's UI resources for
	 * the runs registered by now, and releases the old tab of each run hidden (ARCHITECTURE-2.2, LIFECYCLE-3.5). Said once at the end of
	 * the activation's sequence, and again after each later restoration that brings runs back.
	 */
	pinnedSequenceOver?(): Promise<void>;
	/** Stops further input, then ends the process in the background: graceful, then forced (LIFECYCLE-3.1). */
	terminate(run: RunId): Promise<CleanupResult>;
	/** Disposes the run's terminal at once (explicit close, normal exit, removal) and lets ptyd forget the run. */
	removePair(run: RunId): void;
	/** Shows the run's own terminal; false where it has none (LIFECYCLE-2.2). */
	reveal(run: RunId, options: { readonly preserveFocus: boolean }): Promise<boolean>;
	/** Whether the run's tab is open now - whatever its record says, which a pinned agent's turn and a hidden card keep (LIFECYCLE-3.4). */
	tabOpen(run: RunId): boolean;
	/** Opens a live run's terminal again after its tab was closed and the person kept the agent (LIFECYCLE-3.1). */
	reopen?(run: RunId): void;
	/** Updates the terminal's tab title for a renamed run (LIFECYCLE-2.2). */
	rename(run: RunId, name: string): void;
	/** Updates the meta ptyd keeps with a live run (name, location...). */
	setMeta(run: RunId, meta: RunMeta): void;
	/** The live runs ptyd holds for this workspace, after a reload (LIFECYCLE-3.5). */
	live(): Promise<readonly LiveRun[]>;
	/** Ends every run of this window: only on actual window closure evidence (RULES-4.1, ARCHITECTURE-2.2). */
	endWindow(): Promise<void>;
	readonly onDidReport: Event<ActivityReport>;
	readonly onDidExit: Event<ExitReport>;
	/**
	 * The run whose terminal is the active one, as the editor reports it; undefined when another editor/terminal is active. None is told
	 * while a reload's or a restart's pinned tab opens in its turn; once they are open, the last one opened is (PANEL-2.1, LIFECYCLE-3.5).
	 */
	readonly onDidActivate: Event<RunId | undefined>;
	/**
	 * The person renamed a run's terminal tab natively (LIFECYCLE-2.2), told by the run's own terminal: the complete `name` as they
	 * gave it. Whatever becomes of it, the tab then shows the agent's name.
	 */
	readonly onDidRenameTab?: Event<{ readonly run: RunId; readonly name: string }>;
	/**
	 * The person closed a run's terminal tab natively, as the editor reports a close of theirs: it is hidden, the agent going on, and
	 * `marked` where the tab showed its pin mark - such a close Unpins (LIFECYCLE-2.2, 3.4).
	 */
	readonly onDidClosePair?: Event<{ readonly run: RunId; readonly marked: boolean }>;
	/** Closes the run's terminal tab, its agent going on: false where it has none open (LIFECYCLE-2.2). */
	hideTab?(run: RunId): boolean;
	/** The run's short ID, and whether its tab shows it: its name repeats among this window's cards, or it has none (LIFECYCLE-2.2). */
	tabLabel?(run: RunId, alias: string, shown: boolean): void;
	/** Where a run's tab is now, for a reload to bring it back (LIFECYCLE-3.5). */
	readonly onDidPlaceTab?: Event<{ readonly run: RunId; readonly place: TabPlace }>;
	/** A successor activation owns the workspace. Detach cards without closing or forgetting transferred runs. */
	readonly onDidLoseOwnership?: Event<void>;
	/** A run's MCP shim connected: its tools are available (CLIS-2.2). */
	readonly onDidConnectTools?: Event<RunId>;
	/** No MCP shim of a run is connected any more: its tools are unavailable (RULES-3.1). */
	readonly onDidDisconnectTools?: Event<RunId>;
}

/** What ptyd keeps with a run so a reloaded window can show it again. Plain JSON. */
export interface RunMeta {
	/** Link to durable intent; validated against the workspace's saved Pins on reattachment. */
	readonly pin?: string;
	readonly sessionId?: string;
	readonly exactResume?: boolean;
	/** Whether its conversation is known to be saved - Facade Extension resumed it, or its CLI named it - so that it can be pinned (LIFECYCLE-3.4). */
	readonly resumable?: boolean;
	readonly alias: string;
	readonly name: string;
	readonly cli: string;
	/** The built-in whose adapter runs it, kept as its launch planned it: an added entry's built-in (CONFIGURATION-2.3). */
	readonly builtIn?: string;
	readonly displayName: string;
	readonly command: string;
	readonly location: LocationId;
	readonly cwd: string;
	readonly environment: string;
	readonly yolo: boolean;
	readonly createdAt: number;
	/** Its creation tree's root, and the agent that started it where an agent did (RULES-2.2). Absent, it is a root of its own. */
	readonly root?: RunId;
	readonly creator?: RunId;
	readonly creatorLabel?: string;
	readonly origin?: 'human' | 'agent';
	/** The creator's request ID for its start, where it gave one (MCP-1.1). */
	readonly requestId?: string;
	/** The original creation prompt's message ID, retained for start-result lookup without replay. */
	readonly promptId?: string;
	/** Original MCP start call, for matching a continuing start and its receipt after retries/reload. */
	readonly startCallId?: string;
	/** Reserved final receipt, allocated before accepting this start. */
	readonly resultMessageId?: string;
	readonly model?: string;
	readonly effort?: string;
	readonly version?: string;
	/** Whether the Facade Extension MCP server was injected and has connected, kept across a reload. */
	readonly tools?: RunFacts['tools'];
	readonly toolsReason?: string;
	readonly toolsProblem?: ToolsProblem;
	readonly toolsFile?: string;
	readonly promptLine?: string;
	/** Its conversation's title, as its CLI last kept it (CLIS-2.4), kept across a reload. */
	readonly title?: string;
	/** `conversation`: its title came from the native conversation reader; without it a kept title is an earlier build's, dropped (CLIS-2.4). */
	readonly titleSource?: 'conversation';
	/** The conversation store its launch used, where its titles are read (CLIS-2.4). */
	readonly titleStore?: string;
	/** The legacy implementation's persisted flag for a saved session started in a new run (PANEL-1.4). */
	readonly resumed?: true;
	/** The last message sent to it, which its card's second line says, kept across a reload (PANEL-1.4). */
	readonly said?: string;
	/** Who sent `said`, kept with it (PANEL-1.4, 1.5). */
	readonly saidSource?: SaidSource;
	/** Where its tab is (LIFECYCLE-3.5). */
	readonly tab?: TabPlace;
	/** Its ordinary-message input as its launch planned it, kept across a reload. */
	readonly inputAdapter?: string;
	readonly inputCapability?: CapabilityState;
}

// ---------------------------------------------------------------------------------------------------------------------------
// Conversations (RULES-2.2, 4.2; CLIS-2.4; LIFECYCLE-3.2, 3.3)

/** A conversation's identity: its execution environment, CLI and the vendor's exact session ID (RULES-2.2). */
export interface ConversationKey {
	readonly environment: string;
	readonly cli: string;
	readonly sessionId: string;
}

/**
 * The conversation a Pin restores: without a session where its agent was pinned before its CLI named one. That Pin starts a new
 * conversation of the CLI and takes the one the CLI names (LIFECYCLE-3.4).
 */
export type PinnedConversation = Omit<ConversationKey, 'sessionId'> & {
	readonly sessionId?: string;
	/** The built-in its CLI ran, where known: a restoration under an entry of another type is refused (CONFIGURATION-3.4). */
	readonly builtIn?: string;
};

export function conversationId(key: ConversationKey): string {
	return `${key.environment}\u0000${key.cli}\u0000${key.sessionId}`;
}

/** One vendor conversation the Resume picker lists: list metadata only (LIFECYCLE-3.2). */
export interface ConversationEntry {
	readonly key: ConversationKey;
	/** The built-in whose store keeps it, where known: an entry that runs another now cannot resume it (CONFIGURATION-3.4). */
	readonly builtIn?: string;
	readonly title?: string;
	/** The conversation's original working directory in its environment. */
	readonly cwd: string;
	/** A vendor workspace set with no original cwd: the person must choose before Resume (LIFECYCLE-3.2). */
	readonly cwdChoices?: readonly string[];
	/** Last activity, in milliseconds since 1970, where known. */
	readonly activityAt?: number;
	/** Why it cannot be resumed, when it cannot (missing CLI, unsupported exact resume...). */
	readonly unavailable?: string;
}

/** A retained Facade Framework agent offered by the Facade Framework Resume picker under its original number (LIFECYCLE-3.2). */
export interface RetainedConversation {
	readonly agent: string;
	readonly alias: string;
	readonly name: string;
	readonly entry: ConversationEntry;
}

/** A Continue Session history, read in batches of 100 with metadata reused (LIFECYCLE-3.2). */
export interface ConversationPager extends Disposable {
	/** The next batch, or `done` once every relevant store is exhausted; never silently stops at a scan limit. */
	next(): Promise<{ readonly entries: readonly ConversationEntry[]; readonly done: boolean }>;
}

export interface ConversationDiscoveryPort {
	/** Vendor histories for these directories and their subdirectories (LIFECYCLE-3.2): the window's locations. */
	open(scope: { readonly environment: string; readonly directories: readonly string[] }): ConversationPager;
}

/** What Facade Extension keeps of its own conversations so Resume/Pin restore their place and name (RULES-4.2, ARCHITECTURE-3.1). */
export interface ConversationMeta {
	readonly location?: LocationId;
	readonly cwd: string;
	readonly name: string;
}

export interface ConversationStore {
	get(key: ConversationKey): ConversationMeta | undefined;
	put(key: ConversationKey, meta: ConversationMeta): void;
	/**
	 * Records that the conversation `sessionId` of the built-in store `store` in `environment` was started with the entry `cli`
	 * (CONFIGURATION-3.4): Resume lists it under that entry and resumes it with it, whatever the settings say later.
	 */
	associate?(environment: string, store: string, sessionId: string, cli: string): void;
}

/**
 * A conversation's title as its CLI keeps it in its own history - a name the person gave it, the CLI's summary, or the first prompt -
 * as Resume Agent lists it, read by the conversation's ID alone in the store its CLI's launches in `cwd` find (CLIS-2.4).
 */
export interface ConversationTitlePort {
	/** None where its CLI keeps no history here, or has not saved it yet, or saved it untitled; rejects where its store cannot be read. */
	title(key: ConversationKey, cwd: string, store?: string): Promise<string | undefined>;
	/**
	 * The store `cli`'s launches in `cwd` find now - its folder - which an accepted launch keeps and its titles are read from for as long
	 * as it runs, whatever settings change later (CLIS-2.4). None where it has no store here.
	 */
	storeOf?(cli: string, cwd: string): string | undefined;
}

/** Saved intent to restore an exact conversation in this workspace (RULES-2.2, 4.2; LIFECYCLE-3.4). */
export interface Pin {
	/** `pin-<hex>`: identifies the Pin across runs; the panel orders the Pin area by it (PANEL-2.1). */
	readonly id: string;
	readonly conversation: PinnedConversation;
	readonly location: LocationId;
	readonly cwd: string;
	readonly name: string;
	readonly agent?: string;
	readonly machine_id?: string;
}

/** Settings from an accepted editor start. Location and name live on the Pin itself. */
export interface PinLaunch {
	readonly args: readonly string[];
	readonly model?: string;
	readonly effort?: string;
}

export type FrameworkPin = Pin & {
	readonly machine_id: string;
	readonly agent: string;
	readonly launch?: PinLaunch;
	readonly restartAttempt?: string;
};

/** Pins in workspace storage, in their saved order (ARCHITECTURE-3.1). */
export interface PinStore {
	list(): readonly Pin[];
	save(pin: Pin): void;
	remove(id: string): void;
	/** Saves the Pin area's order, top first. */
	reorder(ids: readonly string[]): void;
}

/** A Facade Framework Pin's identity is unique within a workspace, independently of which member window writes it. */
export interface FrameworkPinStore extends PinStore {
	/** Saves the person's Pin, reusing an entry for its identity or a matching session-only Pin. */
	pinAgent(pin: FrameworkPin): Pin;
	/** Applies fields changed by `after` to the same still-present entry (ARCHITECTURE-3.1). */
	updatePin(before: FrameworkPin, after: FrameworkPin): void;
	/** Unpins an agent in this workspace for worktree deletion (WORKTREES-3.3). */
	removeAgentPins(machineId: string, agent: string): void;
}

// ---------------------------------------------------------------------------------------------------------------------------
// New worktrees (WORKTREES-2)

export interface WorktreePlan {
	/** The selected source checkout (WORKTREES-2.1): its HEAD is the default base. */
	readonly source: LocationId;
	readonly branch: string;
	readonly baseRef: string;
	readonly baseCommit: string;
	/** `<main-folder>.worktrees/<branch-folder>`, with the next free numeric suffix (WORKTREES-2.2). */
	readonly destination: string;
}

/** Creation facts confirmed by Git/native results. Missing fields make no claim about unknown effects (WORKTREES-2.2). */
export interface WorktreeCreationEffects {
	readonly branch?: string;
	readonly folder?: string;
}

/** Why creation cannot start: `repository_required`, `commit_required`, `unavailable` (no native API), `invalid_argument`. */
export class WorktreeError extends Error {
	constructor(message: string, readonly reason: string, readonly effects: { readonly branchCreated?: boolean; readonly destinationCreated?: string } = {}) {
		super(message);
	}
}

export interface WorktreePort {
	/** Whether this location can get a new worktree here, and why not (UX-3.1 availability; WORKTREES-2.1). */
	availability(source: LocationId): Promise<{ readonly available: true } | { readonly available: false; readonly reason: string }>;
	/** Validates and proposes; no effect (WORKTREES-2.1, 2.2). */
	plan(source: LocationId, branch: string, baseRef?: string): Promise<WorktreePlan>;
	/** Creates through the editor's native Git API, then confirms with Git; partial effects are kept and reported (WORKTREES-2.2). */
	create(plan: WorktreePlan, stillWanted: () => boolean): Promise<Location>;
	/**
	 * Deletes a linked worktree that no workspace folder is in (WORKTREES-3.2): refused with nothing touched where Git lists a
	 * change that is not committed or an untracked file, or another worktree is inside it; otherwise `closeAgents` - the agents
	 * launched there closed, true once all their processes are known to have ended - then a second check and `git worktree remove`
	 * without `--force`. Its branch is kept.
	 */
	remove(id: LocationId, closeAgents: () => Promise<boolean>): Promise<void>;
}

// ---------------------------------------------------------------------------------------------------------------------------
// Runs as the core records them (RULES-2.2, 3.1)

/** Internal lifecycle (RULES-3.1). */
export type Lifecycle = 'starting' | 'running' | 'ended';

/** The visible startup stage of an accepted launch (LIFECYCLE-1.5). */
export type Phase = 'creating_worktree' | 'launching_cli' | 'running';

export interface RunError {
	/** The reason as the person reads it, in their language where Facade Extension words it (UX-2.4). */
	readonly reason: string;
	/** The same reason in English, for agents and logs (UX-1.3, MCP-1.2), where it differs from `reason`. */
	readonly english?: string;
	readonly worktree?: WorktreeCreationEffects;
	/** Where the error came from: `launch`, `cli`, `exit`, `activity`, `location`... */
	readonly source: string;
	readonly at: number;
}

export interface RunFacts {
	/** The Facade Framework facts for a card on the Facade Framework (PANEL-4.1). */
	readonly framework?: {
		readonly reference: AgentRef;
		readonly state: Exclude<AgentState, 'online'>;
		readonly machine?: string;
		/** Whether its machine is this window's: the details add ` · {machine}` otherwise (PANEL-1.5). Always set for a card. */
		readonly local?: boolean;
	};
	/** The running machine's display name when its ID differs from the editor window's. */
	readonly remoteMachine?: string;
	/** The copyable, machine-qualified Facade Framework reference. */
	readonly address?: string;
	readonly sessionId?: string;
	readonly resumable?: boolean;
	/**
	 * Whether it can be pinned (LIFECYCLE-3.4): its conversation is known to be saved, or it runs a CLI that names the conversation
	 * it holds, also before it has one (LIFECYCLE-3.4).
	 */
	readonly pinnable?: boolean;
	readonly pin?: string;
	/** This workspace's roster lists it: started or resumed here, or descended from one that was (PANEL-2.3's ②). */
	readonly member?: true;
	readonly id: RunId;
	/** `#aN` (LIFECYCLE-2.1, RULES-2.3): unique across the client network and never reassigned. */
	readonly alias: string;
	readonly name: string;
	readonly cli: string;
	/**
	 * The built-in whose adapter runs it, as its launch planned it (CONFIGURATION-2.3): its store, exits and session hooks go by it whatever
	 * the settings say later. None for a program, and for a run an earlier build started, whose `cli` is its built-in where it ran one.
	 */
	readonly builtIn?: string;
	readonly displayName: string;
	readonly command: string;
	readonly location: LocationId;
	/**
	 * The location its Resume cwd is within, its anchor, kept from its acceptance: the catalog records that cwd only once its process has
	 * started, and never for a start that failed, yet it shows and reports as its anchor's throughout (WORKTREES-1.2, MCP-3.1).
	 */
	readonly within?: LocationId;
	readonly cwd: string;
	readonly environment: string;
	readonly yolo: boolean;
	readonly createdAt: number;
	readonly lifecycle: Lifecycle;
	/** The card looks ended, but the latest start, resume or exit is still unconfirmed. */
	readonly endUnconfirmed?: true;
	readonly phase: Phase;
	readonly pid?: number;
	readonly startedAt?: number;
	readonly activity: Activity;
	/** Source state-episode time, not receipt/query time or a heartbeat (RULES-3.2). */
	readonly activitySince?: number;
	readonly disconnected?: boolean;
	readonly activityReason?: string;
	/** Which reason `activityReason` is, where its report named one: the card says it in the person's words (PANEL-1.4). */
	readonly activityUnknown?: ActivityUnknown;
	/** Whether the run's CLI proved it reports activity; without it activity is unknown (RULES-3.2). */
	readonly reporting: boolean;
	/**
	 * Its process started, and its CLI has not shown its activity yet or its Facade Framework tools have not connected: the run is still
	 * starting, within CLIS-2.3's bound (CLIS-2.3).
	 */
	readonly awaitingActivity?: true;
	/** Its bound passed before its CLI showed its activity or its Facade Framework tools connected: it did not start properly, red (RULES-3.2). */
	readonly notReady?: true;
	readonly blocker?: { readonly kind: 'permission' | 'question' | 'auth' | 'unknown'; readonly text?: string };
	/**
	 * Its conversation's complete title as its CLI stores it in its own history, the one Resume Agent lists (CLIS-2.4): none before its CLI
	 * saved the conversation. Never its terminal's title, nor a CLI's report's.
	 */
	readonly title?: string;
	/**
	 * Where `title` came from: `conversation`, the native conversation reader - the only title kept as a conversation's. A kept record
	 * without it is an earlier build's, which may hold a report's title: that title is dropped (CLIS-2.4).
	 */
	readonly titleSource?: 'conversation';
	/**
	 * The folder of the conversation store its accepted launch used, as its CLI's settings found it then: its titles are read there
	 * while it runs and after a reattachment, whatever its CLI's settings say since (CLIS-2.4).
	 */
	readonly titleStore?: string;
	/** A known opening. Resume reuses its agent number. Continue starts another agent from a saved session (PANEL-1.4). */
	readonly sessionOpening?: 'started' | 'resumed' | 'continued';
	/**
	 * The last message sent to it (PANEL-1.4): what its CLI took from its input after the person's Enter, or a message Facade Extension
	 * delivered. Its card's second line says it from then on.
	 */
	readonly said?: string;
	/** Who sent `said`, kept with it (PANEL-1.4, 1.5). */
	readonly saidSource?: SaidSource;
	/** Where its tab is (LIFECYCLE-3.5). */
	readonly tab?: TabPlace;
	/** The unresolved error that makes the card red (RULES-3.2): launch failure, abnormal exit, reported error. */
	readonly error?: RunError;
	/** How the process ended, where it ended and the pair is retained (abnormal exit or failed launch, RULES-3.3). */
	readonly end?: { readonly kind: 'abnormal' | 'failed'; readonly code?: number; readonly signal?: string; readonly at: number };
	/** Its creation tree: the person's agent it comes from, and the agent that started it where an agent did (RULES-2.2, 4.3). */
	readonly root: RunId;
	readonly creator?: RunId;
	/** The creator's label as its window named it at the start, `name #aN`: what the card's details say started it (PANEL-1.5). */
	readonly creatorLabel?: string;
	readonly origin: 'human' | 'agent';
	/** The request ID its creator gave the start: the same one again answers this run, never another start (MCP-1.1). */
	readonly requestId?: string;
	/** The original creation prompt's message ID; no new prompt is inferred from a repeated request. */
	readonly promptId?: string;
	/** Original MCP start call, for matching a continuing start and its receipt after retries/reload. */
	readonly startCallId?: string;
	/** Reserved final receipt, allocated before accepting this start. */
	readonly resultMessageId?: string;
	/** The model and effort this start asked for, where it asked (CLIS-1.4). */
	readonly model?: string;
	readonly effort?: string;
	/** Its CLI's installed version, where the installation says it: shown in diagnostics only (CLIS-2.1). */
	readonly version?: string;
	/** Tool connection axis (RULES-3.1): injected and connecting, connected, failed to inject, or none injected (CLIS-2.2). */
	readonly tools: 'connecting' | 'available' | 'unavailable' | 'not_injected';
	/** Why the Facade Framework tools could not be injected, where they could not: the CLI runs without them. English, for agents and the log. */
	readonly toolsReason?: string;
	/** The same, by kind, for the person's words (PANEL-1.4). */
	readonly toolsProblem?: ToolsProblem;
	/** For a conflict, the folder's file Facade Extension would not overwrite, relative to its folder: what the person moves or renames. */
	readonly toolsFile?: string;
	/** The first line of an agent's creation prompt, for the card's second line (PANEL-1.4). */
	readonly promptLine?: string;
	/** The input reader of its ordinary-message input, as its launch planned it (CLIS-2.1). */
	readonly inputAdapter?: string;
	/** Whether Facade Extension can read that input, and why not; none before its launch is planned. */
	readonly inputCapability?: CapabilityState;
}

export interface RunChange {
	readonly run: RunId;
	/** For `removed`: an exit removes after its process ended normally; a close or location removal at once (UX-2.2). */
	readonly cause?: 'exit' | 'close' | 'transfer';
	/** `added`, `removed` (pair gone), `lifecycle` (state/phase/error/end), `reported` (activity/title/blocker), `renamed`. */
	readonly kind: 'added' | 'removed' | 'lifecycle' | 'reported' | 'renamed';
}

// ---------------------------------------------------------------------------------------------------------------------------
// The person (RULES-1.8, UX-1.2)

/** A failure the core tells the person, as facts the window words in the person's language (UX-2.4). */
export type HumanFailure = { readonly kind: 'restore'; readonly name: string; readonly reason: string; readonly count: number; readonly worktree?: never }
	| { readonly kind: 'pin' | 'unpin'; readonly name: string; readonly reason: string; readonly worktree?: never }
	/** A close whose process could not be ended: its card is gone already (LIFECYCLE-3.1). */
	| { readonly kind: 'terminate'; readonly name: string; readonly reason?: never; readonly worktree?: never }
	| { readonly kind: 'start'; readonly name: string; readonly reason: string; readonly worktree?: WorktreeCreationEffects };

export interface HumanPort {
	/** A human-operation error or a known failure with no responsible agent, in the related window only (RULES-1.8). */
	failed(failure: HumanFailure, options: { readonly show?: RunId; readonly settingsFile?: boolean }): void;
	/** The same, for a human operation's error the UI has already worded. */
	error(text: string, options: { readonly show?: RunId; readonly settingsFile?: boolean }): void;
}

/** The person's last successful launch in this workspace (LIFECYCLE-1.2): written only once a human launch's CLI process starts. */
export interface LaunchHistoryPort {
	last(): { readonly location?: LocationId; readonly cli?: string };
	remember(location: LocationId, cli: string): void;
}

/** The window's lifetime evidence (RULES-4.1, ARCHITECTURE-2.2): `closed` only with demonstrated closure evidence. */
export interface WindowLifetimePort {
	readonly onDidClose: Event<void>;
}

/** Request-bearing run metadata can remain without a visible pair until its request ID expires (MCP-1.1). */
export type RetainedRun = Omit<RunFacts, 'sessionOpening'> & { readonly resumed?: true; readonly requestOnly?: true };

/** Durable run metadata: failed launches retained red, or request-bearing records without a pair. */
export interface RetainedStore {
	list(): readonly RetainedRun[];
	put(run: RetainedRun): void;
	remove(run: RunId): void;
}

/** Allocates `#aN` aliases, unique across the client network and never reused (RULES-2.2). */
export interface AliasPort {
	next(): string;
}

export interface Clock {
	now(): number;
}

export interface LogPort {
	/** Structured diagnostic facts only; callers never include prompts, terminal output or complete environments. */
	fact?(event: string, fields: Readonly<Record<string, unknown>>): void;
	/** One line of the agents log: UTC, safe references, no secrets or message text (ARCHITECTURE-3.3). */
	event(text: string): void;
}

// ---------------------------------------------------------------------------------------------------------------------------
// What the UI and the tools call (LIFECYCLE-4.1: one launch service and one run record for every origin)

export interface LaunchRequest {
	readonly name: string;
	readonly location: LocationId;
	readonly cli: string;
	/** Create this new worktree from `location` first (WORKTREES-2.1); the launch runs in it. */
	readonly worktree?: { readonly branch: string; readonly baseRef?: string };
	readonly model?: string;
	readonly effort?: string;
	/**
	 * Who starts it. The person's start shows its terminal; an agent's start opens it in the background (LIFECYCLE-2.2) and joins the
	 * calling agent's creation tree - `creator` and its `root`, from whichever window the caller is in (RULES-4.3, COLLABORATION-1.1).
	 */
	readonly origin: 'human' | 'agent';
	readonly creator?: { readonly run: RunId; readonly root: RunId; readonly label?: string };
	/** The caller's request ID, where it gave one: kept with the run, so that the same one again answers it (MCP-1.1). */
	readonly requestId?: string;
	readonly promptId?: string;
	/** Original MCP start call, for matching a continuing start and its receipt after retries/reload. */
	readonly startCallId?: string;
	/** Reserved final receipt, allocated before accepting this start. */
	readonly resultMessageId?: string;
	/** The creation prompt as the CLI is to receive it, handed to the planner for its native path (COLLABORATION-2.2). */
	readonly prompt?: string;
	/** The first line of the caller's own prompt text, shown on the card's second line (PANEL-1.4). */
	readonly promptLine?: string;
}

/** How an accepted launch turned out, once its process started or it failed (MCP-2.3). */
export interface StartOutcome {
	readonly state: 'running' | 'failed' | 'closed';
	readonly error?: string;
	/** A folder created by this launch, also when its card was closed before startup settled. */
	readonly worktreeCreated?: string;
	/** How the creation prompt went in, where one was asked for. */
	readonly prompt?: LaunchPlan['prompt'];
}

/** A new or retained run, or a conversation already running (LIFECYCLE-3.2). */
export type ResumeResult = RunId | { readonly running: RunId | 'elsewhere' };

/** An agent a Facade Framework window can adopt via Go to Agent (LIFECYCLE-2.3). */
export interface OtherAgent {
	readonly facts: RunFacts;
	readonly windows: readonly { readonly label: string; readonly connected?: boolean }[];
}

/** Whether the card can offer Dismiss Agent (LIFECYCLE-3.1). */
export function canDismiss(facts: RunFacts): boolean {
	return facts.lifecycle === 'ended' && !facts.endUnconfirmed;
}

/** The actual cleanup outcome, shared by editor Stop and existing close flows. */
export type AgentCloseResult = CleanupResult | 'already_ended' | 'not_started';

export interface Agents {
	/** Whether this window still owns its workspace's agents: once another window took them over, none is this window's (RULES-4.1). */
	owned?(): boolean;
	/** Continues a history entry under a new number, or finds the run already holding the session (LIFECYCLE-3.3). */
	resume(entry: ConversationEntry, options: { readonly reveal: boolean }): ResumeResult | Promise<ResumeResult>;
	holding(key: ConversationKey): RunId | 'elsewhere' | undefined;
	refreshConversations(): Promise<void>;
	pin(run: RunId): void;
	unpin(run: RunId): void;
	pins(): readonly Pin[];
	reorderPins(ids: readonly string[]): void;
	restorePins(): Promise<void>;
	/** Finds a caller's accepted start within the last hour, including a run whose pair has been removed. */
	requested(from: RunId, requestId: string): RunFacts | undefined;
	/** Validates (all problems together) and, once accepted, creates the pair at once and returns its run ID (LIFECYCLE-1.5). */
	launch(request: LaunchRequest): RunId;
	/** Settles when the accepted run's process started, its launch failed or it was closed first. */
	started(run: RunId): Promise<StartOutcome>;
	/**
	 * Settles once what the run's start types before its first turn is done or given up (COLLABORATION-2.2) - at once for a run whose
	 * CLI needs none, or that this window does not hold.
	 */
	warmedUp(run: RunId): Promise<void>;
	/** Whether the run's post-start creation prompt, its preparation included, is still to be delivered or given up (RULES-1.10). */
	creationPending?(run: RunId): boolean;
	/** Its post-start creation prompt was delivered or given up: its input is held for it no longer (RULES-1.10). */
	creationSettled?(run: RunId): void;
	/** Stop Agent rechecks the run before stopping. An ended pair remains available to dismiss. */
	stop(run: RunId): Promise<AgentCloseResult>;
	/** Dismiss Agent closes a confirmed ended pair in this window (LIFECYCLE-3.1). */
	dismiss(run: RunId): Promise<void>;
	/** The close and cleanup used by the existing MCP and worktree flows. */
	close(run: RunId, options?: { readonly forWorktreeDeletion: true }): Promise<AgentCloseResult>;
	/** Renames a run's display label, trimming it and allowing an empty string (LIFECYCLE-2.1). */
	rename(run: RunId, name: string): void;
	list(): readonly RunFacts[];
	get(run: RunId): RunFacts | undefined;
	readonly onDidChange: Event<RunChange>;
}
