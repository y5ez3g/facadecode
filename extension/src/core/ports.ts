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

/**
 * Why an agent runs without its Facade Framework tools, as the card says it in plain words (PANEL-1.4): its CLI starts through cmd.exe, which
 * cannot take their arguments; the files they need could not be written; or its folder holds another `facade` skill or server.
 */
/**
 * Why a run has no Facade Framework tools, for the person's words (CLIS-2.2): its CLI runs through cmd.exe, its files could not be written, a
 * file of the person's is in the way, or a variable of theirs the tools' would go on could not be read.
 */
export type ToolsProblem = 'cmd' | 'files' | 'conflict' | 'variable' | 'disconnected';

/** A reason Facade Extension itself gives, by its kind and values, so that the person's language can say it (UX-2.4); the English is its message. */
export interface FacadeReason {
	readonly kind: string;
	readonly values: readonly string[];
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

// ---------------------------------------------------------------------------------------------------------------------------
// Runs as the core records them (RULES-2.2, 3.1)

export interface RunError {
	/** The reason as the person reads it, in their language where Facade Extension words it (UX-2.4). */
	readonly reason: string;
	/** The same reason in English, for agents and logs (UX-1.3, MCP-1.2), where it differs from `reason`. */
	readonly english?: string;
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
	readonly cwd: string;
	readonly environment: string;
	readonly yolo: boolean;
	readonly createdAt: number;
	/** The card looks ended, but the latest start, resume or exit is still unconfirmed. */
	readonly endUnconfirmed?: true;
	readonly pid?: number;
	readonly startedAt?: number;
	readonly activity: Activity;
	readonly disconnected?: boolean;
	/** Whether the run's CLI proved it reports activity; without it activity is unknown (RULES-3.2). */
	readonly reporting: boolean;
	/** Its bound passed before its CLI showed its activity or its Facade Framework tools connected: it did not start properly, red (RULES-3.2). */
	readonly notReady?: true;
	readonly blocker?: { readonly kind: 'permission' | 'question' | 'auth' | 'unknown'; readonly text?: string };
	/**
	 * Its conversation's complete title as its CLI stores it in its own history, the one Resume Agent lists (CLIS-2.4): none before its CLI
	 * saved the conversation. Never its terminal's title, nor a CLI's report's.
	 */
	readonly title?: string;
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
}

export interface RunChange {
	readonly run: RunId;
	/** For `removed`: an exit removes after its process ended normally; a close or location removal at once (UX-2.2). */
	readonly cause?: 'exit' | 'close' | 'transfer';
	/** `added`, `removed` (pair gone), `lifecycle` (state/error/end), `reported` (activity/title/blocker), `renamed`. */
	readonly kind: 'added' | 'removed' | 'lifecycle' | 'reported' | 'renamed';
}

// ---------------------------------------------------------------------------------------------------------------------------
// The person (RULES-1.8, UX-1.2)

export interface HumanPort {
	/**
	 * A human operation's error, worded by the UI, in the related window only (RULES-1.8): one notification, with Edit in
	 * facade.json where the settings file caused it (UX-1.2).
	 */
	error(text: string, options?: { readonly settingsFile?: boolean }): void;
}

/** Shell's own `facade machine` commands, as Manage Machines runs them (RULES-6.7, COLLABORATION-5.3). */
export interface FacadeShell {
	/** Opens an editor terminal named `name` running the bundled `facade machine <args>` (Add Machine, Sign In). */
	terminal(name: string, args: readonly string[]): void;
}

/** The person's last successful launch in this workspace (LIFECYCLE-1.2): written only once a human launch's CLI process starts. */
export interface LaunchHistoryPort {
	last(): { readonly location?: LocationId; readonly cli?: string };
	remember(location: LocationId, cli: string): void;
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

/** A new or retained run, or a conversation already running (LIFECYCLE-3.2). */
export type ResumeResult = RunId | { readonly running: RunId | 'elsewhere' };

/** An agent a Facade Framework window can adopt via Go to Agent (LIFECYCLE-2.3). */
export interface OtherAgent {
	readonly facts: RunFacts;
	readonly windows: readonly { readonly label: string; readonly connected?: boolean }[];
}

/** The actual cleanup outcome, shared by editor Stop and existing close flows. */
export type AgentCloseResult = CleanupResult | 'already_ended' | 'not_started';

export interface Agents {
	/** Whether this window still owns its workspace's agents: once another window took them over, none is this window's (RULES-4.1). */
	owned?(): boolean;
	holding(key: ConversationKey): RunId | 'elsewhere' | undefined;
	refreshConversations(): Promise<void>;
	pin(run: RunId): void;
	unpin(run: RunId): void;
	pins(): readonly Pin[];
	reorderPins(ids: readonly string[]): void;
	restorePins(): Promise<void>;
	/** Finds a caller's accepted start within the last hour, including a run whose pair has been removed. */
	requested(from: RunId, requestId: string): RunFacts | undefined;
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
