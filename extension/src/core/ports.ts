/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// The contracts between the core and its environment (ISL-7): the core decides, these ports act. Only plain data
// crosses them, so the core is tested with fakes and never imports vscode, sockets or a CLI's screen parser.

import type { AgentRef, AgentState } from '../base/frameworkProtocol';
import type { PlaceFacts } from './names';

export interface Disposable {
	dispose(): void;
}

/** Subscribes `listener`; the returned disposable unsubscribes it. */
export type Event<T> = (listener: (value: T) => void) => Disposable;

/** One accepted launch, unique across the client network and never reassigned: `run-<32 hex>` (AGENT-9, LIFE-1). */
export type RunId = string;

/** A qualified execution location: `loc-<hash of environment and canonical path>` (PICK-54, PICK-5). */
export type LocationId = string;

// ---------------------------------------------------------------------------------------------------------------------------
// Locations (PICK-54)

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
	/** The location's URI, keeping the window's remote authority (PICK-5). */
	readonly uri: string;
	/** `local`, or the remote environment the window runs in. */
	readonly environment: string;
	/** Its branch, else its folder's name (VIEW-33). */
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
	 * is inside: no picker offers it, and its agents count and show as that location's (PICK-5).
	 */
	readonly within?: LocationId;
}

export interface Catalog {
	/** Editor folder order; within a folder, the opened location first (PICK-5). */
	readonly locations: readonly Location[];
	readonly folders: readonly WorkspaceFolderInfo[];
	/** Whether Git metadata is still being read for some folder; plain folders are always present. */
	readonly pending: boolean;
}

export interface LocationPort {
	/** Validates a conversation cwd inside this window, without changing successful-launch history. */
	conversationLocation?(cwd: string): Location | undefined;
	rememberLocation?(cwd: string): LocationId | undefined;
	/** Returns at once; ordinary folders are always present, Git metadata follows (PICK-54). */
	snapshot(): Catalog;
	resolve(id: LocationId): Location | undefined;
	/** Re-reads Git where needed; errors stay with the caller (PICK-54, PICK-55). */
	refresh(): Promise<void>;
	readonly onDidChange: Event<void>;
}

/** A location from location.list, identified by its machine and path (PICK-5). */
export interface MachineLocation extends PlaceFacts {
	readonly machine: string;
	/** A worktree's repository's main folder, or a bare repository's own, on the same machine (PICK-4). */
	readonly mainPath?: string;
}

/** CMD-4: a Here command receives the originating location, never the panel selection. */
export type MenuLocation =
	| { readonly kind: 'agent'; readonly location: MachineLocation; readonly cli: string }
	| { readonly kind: 'project'; readonly location: MachineLocation };

/** A folder's location and, inside a repository, the name of its main checkout or bare repository. */
export interface FolderRead {
	readonly location: MachineLocation;
	/** PICK-28: the repository and linked worktrees, including idle ones, when the requested path matches the report. */
	readonly checkouts?: readonly MachineLocation[];
	readonly repository?: string;
}

export interface LocationCatalog extends LocationPort {
	/** The last report for this machine's workspace folders, in report order with each path once. Never waits. */
	workspaceLocations(): readonly MachineLocation[];
	/** The exact reported location, or the folder itself as kind 'folder' and labeled with its name. */
	placeOf(machine: string, folder: string): MachineLocation;
	/** The reported location at exactly this path, from memory. */
	locationAt(machine: string, folder: string): MachineLocation | undefined;
	/** Reads the workspace and given folders again, sharing in-flight folder reads. Resolves after publishing. A workspace
	 * failure rejects with Facade Framework's reason. Other failures keep the previous report and go to the log. */
	refresh(folders?: readonly { readonly machine: string; readonly folder: string }[],
		onCheckouts?: (places: readonly MachineLocation[]) => void): Promise<void>;
	/** Reads one folder and updates its report. Rejects with Facade Framework's reason. */
	readFolder(machine: string, folder: string): Promise<FolderRead>;
}

export interface LaunchPreferences {
	readonly cli?: string;
	readonly localFolder?: string;
}

// ---------------------------------------------------------------------------------------------------------------------------
// CLIs

/**
 * Why an agent runs without its Facade Framework tools, as the card says it in plain words (VIEW-26): its CLI starts through cmd.exe, which
 * cannot take their arguments; the files they need could not be written; or its folder holds another `facade` skill or server.
 */
/**
 * Why a run has no Facade Framework tools, for the person's words (VIEW-26): its CLI runs through cmd.exe, its files could not be written, a
 * file of the person's is in the way, or a variable of theirs the tools' would go on could not be read.
 */
export type ToolsProblem = 'cmd' | 'files' | 'conflict' | 'variable' | 'disconnected';

/** A reason Facade Extension itself gives, by its kind and values, so that the person's language can say it (EXT-13); the English is its message. */
export interface FacadeReason {
	readonly kind: string;
	readonly values: readonly string[];
}

// ---------------------------------------------------------------------------------------------------------------------------
// Execution: the agent's editor terminal and its process, held by ptyd (TAB-23)

/** What the terminal shows of a run, from acceptance on. */
export interface PairFacts {
	readonly run: RunId;
	readonly name: string;
	readonly cli: string;
	readonly displayName: string;
	readonly command: string;
	/** The folder for a copied tab's ordinary shell, where the agent runs on the workspace host (TAB-10). */
	readonly cwd?: string;
	/** Where its tab is to open, or that it stays hidden: a reload opens a pinned agent's there, in its turn (TAB-38). */
	readonly tab?: TabPlace;
	/** Its agent holds a Pin: the group's one unpinned agent tab does not count it (TAB-26). */
	readonly pinned?: true;
}

/**
 * Where a run's tab is, kept with its process - a reload opens a pinned agent's tab in that group (TAB-38, DATA-7): open
 * in the editor group of `column`, or hidden. None is a build's that kept no such record.
 */
export type TabPlace = { readonly column: number } | 'hidden';

export type Activity = 'working' | 'not_working' | 'unknown';

/**
 * What a Facade result reports, read from the first sentence of Facade Framework's own result text, whose record has no result kind;
 * a sentence it does not recognize is `other` (VIEW-30). `agent` is the other agent's name, `recipient` its reference.
 */
export type FacadeResult = { readonly kind: 'requires'; readonly agent: string }
	| { readonly kind: 'error'; readonly agent: string }
	| { readonly kind: 'ended'; readonly agent: string; readonly how: 'stopped' | 'crashed' | 'ended' }
	| { readonly kind: 'started'; readonly agent: string }
	| { readonly kind: 'sendFailed'; readonly recipient: string }
	| { readonly kind: 'other' };

/**
 * Who sent what a card's second line says, as Facade Framework's record keeps it (VIEW-29, VIEW-38): the person typing in its terminal,
 * `facade send` from the command line, another agent by its name, or a Facade result. `alias` and `window` are an earlier build's
 * and are never set for a Facade Framework card.
 */
export type SaidSource = { readonly kind: 'person' } | { readonly kind: 'commandLine' }
	| { readonly kind: 'agent'; readonly name?: string; readonly alias?: string; readonly window?: string }
	| { readonly kind: 'facade'; readonly result?: FacadeResult };

// ---------------------------------------------------------------------------------------------------------------------------
// Conversations (; ; PICK-30)

/** A conversation's identity: its execution environment, CLI and the vendor's exact session ID (AGENT-19). */
export interface ConversationKey {
	readonly environment: string;
	readonly cli: string;
	readonly sessionId: string;
}

/**
 * The conversation a Pin restores: without a session where its agent was pinned before its CLI named one. That Pin starts a new
 * conversation of the CLI and takes the one the CLI names.
 */
export type PinnedConversation = Omit<ConversationKey, 'sessionId'> & {
	readonly sessionId?: string;
	/** The built-in its CLI ran, where known: a restoration under an entry of another type is refused (AGENT-32). */
	readonly builtIn?: string;
};

/** Saved intent to restore an exact conversation in this workspace (AGENT-19). */
export interface Pin {
	/** `pin-<hex>`: identifies the Pin across runs; the panel orders the Pin area by it (VIEW-41). */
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
// Runs as the core records them (VIEW-9)

export interface RunError {
	/** The reason as the person reads it, in their language where Facade Extension words it (EXT-13). */
	readonly reason: string;
	/** The same reason in English, for agents and logs (WIN-36), where it differs from `reason`. */
	readonly english?: string;
	/** Where the error came from: `launch`, `cli`, `exit`, `activity`, `location`... */
	readonly source: string;
	readonly at: number;
}

export interface RunFacts {
	/** The Facade Framework facts for a card on the Facade Framework (VIEW-9). */
	readonly framework?: {
		readonly reference: AgentRef;
		readonly state: Exclude<AgentState, 'online'>;
		readonly machine?: string;
		/** Whether its machine is this window's: the details add ` · {machine}` otherwise (VIEW-33). Always set for a card. */
		readonly local?: boolean;
	};
	/** The copyable, machine-qualified Facade Framework reference. */
	readonly address?: string;
	readonly sessionId?: string;
	readonly resumable?: boolean;
	/**
	 * Whether it can be pinned (AGENT-17): its conversation is known to be saved, or it runs a CLI that names the conversation
	 * it holds, also before it has one (AGENT-22).
	 */
	readonly pinnable?: boolean;
	readonly pin?: string;
	readonly id: RunId;
	/** `#aN` (LIFE-1): unique across the client network and never reassigned. */
	readonly alias: string;
	readonly name: string;
	readonly cli: string;
	/**
	 * The built-in whose adapter runs it, as its launch planned it (START-24): its store, exits and session hooks go by it whatever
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
	/** Whether the run's CLI proved it reports activity; without it activity is unknown. */
	readonly reporting: boolean;
	/** Its bound passed before its CLI showed its activity or its Facade Framework tools connected: it did not start properly, red (VIEW-26). */
	readonly notReady?: true;
	readonly blocker?: { readonly kind: 'permission' | 'question' | 'auth' | 'unknown'; readonly text?: string };
	/**
	 * Its conversation's complete title as its CLI stores it in its own history, the one Resume Agent lists (VIEW-33): none before its CLI
	 * saved the conversation. Never its terminal's title, nor a CLI's report's.
	 */
	readonly title?: string;
	/**
	 * Its CLI's own name for its session, as the agents watch gives the editor one (`session_name`): the name its details say for the
	 * session, before the title (VIEW-33). Facade Framework 0.0.2 gives the editor none (DAPI-17).
	 */
	readonly sessionName?: string;
	/**
	 * The last message sent to it (VIEW-29): what its CLI took from its input after the person's Enter, or a message Facade Extension
	 * delivered. Its card's second line says it from then on.
	 */
	readonly said?: string;
	/** Who sent `said`, kept with it (VIEW-29, VIEW-38). */
	readonly saidSource?: SaidSource;
	/** Where its tab is (TAB-38). */
	readonly tab?: TabPlace;
	/** The unresolved error that makes the card red (VIEW-23): launch failure, abnormal exit, reported error. */
	readonly error?: RunError;
	/** How the process ended, where it ended and the pair is retained (abnormal exit or failed launch). */
	readonly end?: { readonly kind: 'abnormal' | 'failed'; readonly code?: number; readonly signal?: string; readonly at: number };
	/** Its creation tree: the person's agent it comes from, and the agent that started it where an agent did (LIFE-29, PICK-11). */
	readonly root: RunId;
	readonly creator?: RunId;
	readonly origin: 'human' | 'agent';
	/** The request ID its creator gave the start: the same one again answers this run, never another start. */
	readonly requestId?: string;
	/** The original creation prompt's message ID; no new prompt is inferred from a repeated request. */
	readonly promptId?: string;
	/** Original MCP start call, for matching a continuing start and its receipt after retries/reload. */
	readonly startCallId?: string;
	/** Reserved final receipt, allocated before accepting this start. */
	readonly resultMessageId?: string;
	/** The model and effort this start asked for, where it asked. */
	readonly model?: string;
	readonly effort?: string;
	/** Its CLI's installed version, where the installation says it: shown in diagnostics only. */
	readonly version?: string;
	/** Tool connection axis (VIEW-26): injected and connecting, connected, failed to inject, or none injected (VIEW-26). */
	readonly tools: 'connecting' | 'available' | 'unavailable' | 'not_injected';
	/** Why the Facade Framework tools could not be injected, where they could not: the CLI runs without them. English, for agents and the log. */
	readonly toolsReason?: string;
	/** The same, by kind, for the person's words (VIEW-26). */
	readonly toolsProblem?: ToolsProblem;
}

export interface RunChange {
	readonly run: RunId;
	/** For `removed`: an exit removes after its process ended normally; a close or location removal at once (VIEW-51). */
	readonly cause?: 'exit' | 'close' | 'transfer';
	/** `added`, `removed` (pair gone), `lifecycle` (state/error/end), `reported` (activity/title/blocker), `renamed`. */
	readonly kind: 'added' | 'removed' | 'lifecycle' | 'reported' | 'renamed';
}

// ---------------------------------------------------------------------------------------------------------------------------
// The person (WIN-19, EXT-11)

export interface HumanPort {
	/**
	 * A human operation's error, worded by the UI, in the related window only (WIN-19): one notification, with Edit in
	 * facade.json where the settings file caused it (EXT-11).
	 */
	error(text: string, options?: { readonly settingsFile?: boolean }): void;
}

/** Shell's own `facade machine` commands, as Manage Machines runs them (PICK-53). */
export interface FacadeShell {
	/** Opens an editor terminal named `name` running the bundled `facade machine <args>` (Add Machine, Sign In). */
	terminal(name: string, args: readonly string[]): void;
	/**
	 * Takes the machine's SSH key out of this machine's key file with the bundled `facade`, which asks Windows for
	 * administrator permission (SEC-47). False where it did not, as in a remote window, whose prompt nobody would see.
	 */
	removeKey(machineId: string): Promise<boolean>;
}

export interface LogPort {
	/** Structured diagnostic facts only; callers never include prompts, terminal output or complete environments. */
	fact?(event: string, fields: Readonly<Record<string, unknown>>): void;
	/** One line of the agents log: UTC, safe references, no secrets or message text (WIN-36). */
	event(text: string): void;
}

// ---------------------------------------------------------------------------------------------------------------------------
// What the UI and the tools call (: one launch service and one run record for every origin)

export interface Agents {
	pins(): readonly Pin[];
	reorderPins(ids: readonly string[]): void;
	list(): readonly RunFacts[];
	get(run: RunId): RunFacts | undefined;
	readonly onDidChange: Event<RunChange>;
}
