/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See License.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import { randomBytes } from 'crypto';
import * as fs from 'fs';
import * as vscode from 'vscode';
import { GuidedError, messageOf, StopUnconfirmed } from '../../base/errors';
import { isSameFolder } from '../../base/files';
import { disposeAll } from '../../base/lifecycle';
import type { AgentRef, DaemonOperations, DaemonTopics } from '../../base/frameworkProtocol';
import type { LocationPort, LogPort, RunChange, RunFacts, RunId, FrameworkPin, Pin, PinLaunch } from '../../core/ports';
import { cardStateOf, dotOf } from '../../core/status';
import { failureText, nextStepOf, withNextStep } from '../../ui/failures';
import { agentTarget } from '../../ui/presentation';
import type { LegacyPinMigration, LegacyResumeTarget, LegacySessionPin } from '../legacyPins';
import { showNotification } from '../notify';
import { errorOf, isConnectionError } from './rpc';
import { agentFacts, agentKey, referenceOf, referenceOfPin } from './agentFacts';
import { restoreFrameworkPins } from './pinRestore';
import { confirmsLegacyResume, LegacySessionGone, matchesLegacyPin, recoverLegacyPin, verifyLegacyRestart } from './legacyRecovery';
import { TerminalAgentError, type FrameworkTerminals } from './terminals';
import { DaemonError, type FrameworkLink, type StartupNotice } from './types';
import type { FrameworkWorkspace, WorkspacePinFailure } from './workspace';

type AgentInfo = DaemonOperations['agent.inspect']['result']['agent'];
type ResumeCandidate = DaemonOperations['agent.resume_list']['result']['items'][number];
type ResumeTarget = DaemonOperations['agent.resume']['args']['target'];
type StartArgs = DaemonOperations['agent.start']['args'];
type AgentsSnapshot = DaemonTopics['agents']['snapshot'];
type AgentsChange = DaemonTopics['agents']['change'];
type AgentMachineState = AgentsSnapshot['machines'][number];

const LEGACY_RECHECK_MS = 4_000;
const START_REQUEST_WINDOW_MS = 60 * 60 * 1_000;
const INITIAL_TERMINAL_SIZE = { cols: 80, rows: 24 };
const AGENT_OUTPUT_SCHEME = 'facade-agent-output';
declare const FACADE_TEST_MODE: boolean;

class PinResumeError extends Error {}

function unconfirmedPinStart(): Error {
	return new PinResumeError(vscode.l10n.t('the previous start could not be confirmed'));
}

/** A carried Pin's saved session is gone: not among its folder's saved sessions, or Facade Framework says so (AGENT-31). */
function legacySessionGone(error: unknown): boolean {
	return error instanceof LegacySessionGone || error instanceof DaemonError && error.reason === 'session_not_found';
}

/** The carried Pin as it starts again: a new agent holds none of its earlier session. */
function withoutSession(pin: LegacySessionPin): LegacySessionPin {
	const { sessionId: _gone, ...conversation } = pin.conversation;
	return { ...pin, conversation };
}

/** Whether a failed call may have run: the connection failed, or Facade Framework reports the outcome unknown (CALL-14). */
export function mayHaveRun(error: unknown): boolean {
	return isConnectionError(error)
		|| (error instanceof DaemonError && error.reason === 'unavailable' && error.data.details?.execution === 'outcome_unknown');
}

/** Whether its tab spins: while its card's dot is green (TAB-14, VIEW-23). */
function busy(card: RunFacts | undefined): boolean {
	return !!card && dotOf(cardStateOf(card, false)) === 'working';
}

function pinTarget(pin: Pin): string {
	return agentTarget({ name: pin.name, cli: pin.conversation.cli, reference: '', repeated: false });
}

function openFailure(target: string, error: unknown): Error {
	const text = error instanceof TerminalAgentError && error.reason === 'removed'
		? vscode.l10n.t('{0} is no longer running. Start a new agent or resume a previous session.', target)
		: failureText('open', target, error);
	return new Error(text, { cause: error });
}

function tracePinRestore(phase: string, detail: unknown): void {
	if (typeof FACADE_TEST_MODE !== 'undefined' && FACADE_TEST_MODE && process.env.FACADE_IT_WINDOW_CONTROL) {
		fs.appendFileSync(`${process.env.FACADE_IT_WINDOW_CONTROL}.pin-restore.log`, `${JSON.stringify({ at: Date.now(), phase, detail })}\n`);
	}
}

interface AgentDeps {
	readonly link: FrameworkLink;
	readonly terminals: FrameworkTerminals;
	readonly workspace: FrameworkWorkspace;
	readonly locations: Pick<LocationPort, 'snapshot' | 'onDidChange'>;
	readonly onDidChangeMachineNames: vscode.Event<void>;
	readonly machineName: (machineId: string) => string | undefined;
	readonly environment: (folder: string | undefined) => Record<string, string>;
	readonly notifyError: (error: unknown) => void;
	readonly notifyWarning: (text: string) => void;
	readonly log: LogPort;
	/** PICK-11's Auto, the workspace's agents, for crash notifications (AGENT-15); without it none shows. */
	readonly shownInThisWorkspace?: (facts: RunFacts) => boolean;
	/** The agents watch ended (WIN-20): the window words the lost updates; without it, `notifyError` reports it. */
	readonly updatesLost?: (error: unknown) => void;
}

/** Joins Facade Framework's records with the workspace's presentation (AGENT-2). */
export class FrameworkAgents implements vscode.Disposable {
	private readonly records = new Map<RunId, AgentInfo>();
	private readonly watchedRecords = new Map<RunId, AgentInfo>();
	private readonly launches = new Map<RunId, PinLaunch>();
	private readonly watchReferences = new Map<RunId, AgentRef>();
	private readonly absent = new Map<RunId, AgentRef>();
	private readonly changed = new vscode.EventEmitter<RunChange>();
	private readonly first = Promise.withResolvers<void>();
	private nextSnapshot?: ReturnType<typeof Promise.withResolvers<void>>;
	private watchError?: DaemonError;
	private readonly subscriptions: vscode.Disposable[];
	private readonly attached = new Map<RunId, string>();
	private cards = new Map<RunId, RunFacts>();
	/** Each card's facts with what they were made of, as `render` made them last. */
	private made = new Map<RunId, CardSource>();
	private pinPositions = new Map<string, number>();
	private pinRecovery?: Promise<unknown>;
	private recoveringHere = false;
	private legacyRecovery?: Promise<void>;
	private migratedInRound = false;
	private outputRegistered = false;
	private legacyTimer?: ReturnType<typeof setTimeout>;
	private readonly deferredLegacyPins = new Set<string>();
	private pruning = false;
	private disconnected = false;
	private disposed = false;

	readonly onDidChange = this.changed.event;

	constructor(private readonly deps: AgentDeps) {
		this.captureWorkspaceMembers();
		this.subscriptions = [
			this.changed,
			deps.workspace.onDidChange(() => this.render()),
			deps.onDidChangeMachineNames(() => this.render()),
			deps.terminals.onDidPinTab(({ run, pinned }) => this.tabPinned(run, pinned)),
			deps.terminals.onDidCloseMarkedTab(run => this.markedTabClosed(run)),
			deps.link.onDidConnect(() => this.captureWorkspaceMembers()),
			deps.link.watch('agents', {}, {
				snapshot: view => this.snapshot(view),
				change: change => this.change(change),
				disconnected: () => {
					this.disconnected = true;
					this.render();
				},
				ended: error => {
					this.watchError = error;
					this.first.reject(error);
					this.nextSnapshot?.reject(error);
					(deps.updatesLost ?? deps.notifyError)(error);
				}
			})
		];
	}

	async loadWorkspace(): Promise<boolean> {
		const [imported] = await Promise.all([this.loadLocalPins(), this.first.promise]);
		if (this.disposed) { return false; }
		this.pruning = imported;
		this.reconcile();
		return imported;
	}

	private async loadLocalPins(): Promise<boolean> {
		try {
			return await this.deps.workspace.loadLocalPins();
		} catch (error) {
			if (!this.disposed) { this.deps.notifyError(error); }
			return false;
		}
	}

	list(): readonly RunFacts[] {
		return [...this.cards.values()];
	}

	get(run: RunId): RunFacts | undefined {
		return this.cards.get(run);
	}

	pins(): readonly FrameworkPin[] {
		return this.deps.workspace.snapshot().pins;
	}

	reorderPins(ids: readonly string[]): void {
		this.deps.workspace.reorderPins(ids);
	}

	async start(input: StartArgs, onStarted?: (agent: Pick<AgentInfo, 'reference' | 'address' | 'cwd'>) => void): Promise<RunId | undefined> {
		const requestId = `start-${randomBytes(16).toString('hex')}`;
		const record = await this.waitingToStart(queued => this.startRecord(input, requestId, queued));
		const model = record.model ?? input.model;
		const effort = record.effort ?? input.effort;
		const run = agentKey(record.reference);
		const launch = {
			args: input.args ?? [],
			...(model !== undefined ? { model } : {}),
			...(effort !== undefined ? { effort } : {})
		};
		this.launches.set(run, launch);
		// The watch can publish the running card before the start receipt arrives.
		const pin = this.pins().find(each => agentKey(referenceOfPin(each)) === run);
		if (pin) { this.deps.workspace.replacePin(pin, { ...pin, launch }); }
		onStarted?.(record);
		return this.show(record);
	}

	private async startRecord(input: StartArgs, requestId: string, queued?: StartupNotice): Promise<AgentInfo> {
		const args: StartArgs = {
			...input,
			env: input.scope?.kind === 'machine' ? undefined : this.deps.environment(input.folder),
			request_id: requestId
		};
		const started = await this.deps.link.call('agent.start', args, queued);
		this.warnOutsideDesktop(started);
		return started.agent;
	}

	async resume({ target, machine_id, folder }: ResumeCandidate): Promise<RunId | undefined> {
		// TAB-39: the row carries the destination folder for both an ended agent and a saved session.
		const record = await this.waitingToStart(queued => this.resumeOn(machine_id, target, folder, queued));
		return this.show(record);
	}

	/** CALL-15: a queued foreground launch keeps its progress until its original call settles. */
	private async waitingToStart<T>(run: (queued: StartupNotice) => Promise<T>): Promise<T> {
		let finish = () => {};
		const finished = new Promise<void>(resolve => { finish = resolve; });
		let shown = false;
		try {
			return await run(limit => {
				if (shown) { return; }
				shown = true;
				void vscode.window.withProgress({
					location: vscode.ProgressLocation.Notification,
					title: vscode.l10n.t('Waiting to start: this machine is already starting {0} agents.', limit)
				}, () => finished);
			});
		} finally {
			finish();
		}
	}

	/** WIN-28: expose the resumed identity even when only opening its tab fails. */
	async resumeLegacy({ target, machine_id, folder }: ResumeCandidate): Promise<AgentInfo> {
		const agent = await this.resumeOn(machine_id, target, folder);
		await this.show(agent);
		return agent;
	}

	async open(run: RunId): Promise<boolean> {
		const card = this.cards.get(run);
		const known = this.records.get(run);
		const reference = card?.framework?.reference ?? known?.reference;
		if (!reference || !known) { return false; }
		const target = this.targetOf(known);
		try {
			if (known.process === 'ended') { throw new TerminalAgentError('ended'); }
			const record = await this.inspect(reference);
			await this.attach(record);
		} catch (error) {
			throw openFailure(target, error);
		}
		return true;
	}

	async stop(run: RunId): Promise<void> {
		const reference = this.cards.get(run)?.framework?.reference;
		if (reference) { await this.stopReference(reference); }
	}

	/** WIN-21: keep Pins for the next window and dispatch all selected stops in one request. */
	async stopOnClose(setting: string): Promise<void> {
		if (setting === 'none') { return; }
		const targets = new Map<RunId, AgentRef>();
		if (setting === 'auto') {
			for (const card of this.cards.values()) {
				if (card.framework && this.deps.shownInThisWorkspace?.(card)) {
					targets.set(card.id, card.framework.reference);
				}
			}
		} else if (setting === 'workspace' || setting === 'workspaceanddescendants') {
			for (const ref of this.deps.workspace.snapshot().members) { targets.set(agentKey(ref), ref); }
			if (setting === 'workspaceanddescendants') {
				const children = new Map<RunId, AgentRef[]>();
				for (const record of this.records.values()) {
					if (!record.creator) { continue; }
					const parent = agentKey(record.creator);
					const siblings = children.get(parent) ?? [];
					siblings.push(record.reference);
					children.set(parent, siblings);
				}
				// Map iteration visits newly selected descendants, including those of an ended parent.
				for (const key of targets.keys()) {
					for (const child of children.get(key) ?? []) { targets.set(agentKey(child), child); }
				}
			}
		}
		for (const key of targets.keys()) {
			const record = this.records.get(key);
			if (record && (record.type !== 'managed' || record.process === 'ended')) { targets.delete(key); }
		}
		if (targets.size) { await this.deps.link.stopOnClose({ selection: { kind: 'targets', targets: [...targets.values()] } }); }
	}

	private async stopReference(reference: AgentRef): Promise<void> {
		const { items: [item] } = await this.deps.link.call('agent.stop', { selection: { kind: 'targets', targets: [reference] } });
		if (item?.status === 'failed') {
			if (item.error.data.reason !== 'ended') { throw errorOf(item.error); }
		} else if (item?.status !== 'stopped') {
			throw new StopUnconfirmed('The stop request was not confirmed.');
		}
		this.deps.workspace.removePin(reference);
	}

	async rename(run: RunId, name: string): Promise<void> {
		const reference = this.cards.get(run)?.framework?.reference;
		if (!reference) { return; }
		await this.deps.link.call('agent.rename', { target: reference, name });
	}

	/**
	 * The person's Pin or Unpin - from its card, the Command Palette or a key - is their attention to that agent: once saved, its tab is
	 * shown as a click on its card shows it, a Pin opening a hidden one and an Unpin keeping it hidden, and its mark goes on there
	 * (TAB-29).
	 */
	async setPinned(run: RunId, pinned: boolean): Promise<void> {
		const card = this.cards.get(run);
		if (!card) { return; }
		if (!pinned) {
			if (!card.pin) { return; }
			this.deps.workspace.removePin(card.pin);
		} else {
			const record = this.records.get(run);
			if (record?.type !== 'managed' || card.pin) { return; }
			this.deps.workspace.savePin(this.pinFor(record));
		}
		if (pinned || this.deps.terminals.isOpen(run)) { this.showTab(run, card); }
	}

	/** Shows `run`'s tab as its card's click does; an open tab at once, before its mark's turn comes (TAB-4, TAB-29). */
	private showTab(run: RunId, card: RunFacts): void {
		const shown = this.attached.has(run)
			? this.deps.terminals.reveal(run, { preserveFocus: false }).catch(error => { throw openFailure(this.targetOf(card), error); })
			: this.open(run);
		void shown.catch(error => this.notifyError(messageOf(error)));
	}

	/** The person pinned or unpinned `run`'s tab natively: its Pin follows, or the tab is undone and they are told why (TAB-27). */
	private tabPinned(run: RunId, pinned: boolean): void {
		const card = this.cards.get(run);
		if (!card || pinned === !!card.pin) { return; }
		const record = this.records.get(run);
		try {
			if (!pinned) {
				this.deps.workspace.removePin(card.pin!);
			} else if (card.pinnable && record?.type === 'managed') {
				this.deps.workspace.savePin(this.pinFor(record));
			} else {
				this.deps.terminals.pin(run, false);
			}
		} catch (error) {
			this.deps.terminals.pin(run, !!card.pin);
			const target = this.targetOf(card);
			this.notifyError(failureText(pinned ? 'pin' : 'unpin', target, error));
		}
	}

	/** The person closed `run`'s tab showing its pin mark: it Unpins, or opens again pinned where the Unpin cannot be saved (TAB-28). */
	private markedTabClosed(run: RunId): void {
		const card = this.cards.get(run);
		if (!card?.pin) { return; }
		try {
			this.deps.workspace.removePin(card.pin);
		} catch (error) {
			this.deps.terminals.pin(run, true);
			this.showTab(run, card);
			this.notifyError(failureText('unpin', this.targetOf(card), error));
		}
	}

	dispose(): void {
		if (this.disposed) { return; }
		this.disposed = true;
		clearTimeout(this.legacyTimer);
		this.first.resolve();
		this.nextSnapshot?.reject(new Error(vscode.l10n.t('the workspace closed before Facade Code could reconnect')));
		disposeAll(this.subscriptions, error => this.deps.log.event(messageOf(error)));
	}

	/** The host keeps its connection while this window commits the shared outcome it started. */
	pendingPinRecovery(): Promise<unknown> | undefined {
		return this.recoveringHere ? this.pinRecovery : this.legacyRecovery;
	}

	private async show(record: AgentInfo): Promise<RunId | undefined> {
		const run = agentKey(record.reference);
		this.remember(record);
		this.deps.workspace.show(record.reference);
		this.reconcile();
		try {
			await this.attach(record);
		} catch (error) {
			// AGENT-8: the start or resume succeeded. Only the tab failed, so the card stays unselected.
			this.deps.notifyError(openFailure(this.targetOf(record), error));
			return undefined;
		}
		return run;
	}

	private async inspect(reference: AgentRef): Promise<AgentInfo> {
		const { agent } = await this.deps.link.call('agent.inspect', { target: reference });
		this.remember(agent);
		return agent;
	}

	private async attach(record: AgentInfo, pinned = false): Promise<void> {
		if (this.disposed) { return; }
		if (record.process === 'ended') { throw new TerminalAgentError('ended'); }
		if (record.process !== 'running') { throw new TerminalAgentError('removed'); }
		const run = agentKey(record.reference);
		const terminals = this.deps.terminals;
		if (this.attached.get(run) !== record.started_at) { this.closeView(run); }
		if (!this.attached.has(run)) {
			this.attached.set(run, record.started_at);
			terminals.openPair({
				run, name: record.name, cli: record.cli,
				displayName: record.cli, command: record.cli,
				// TAB-10: a copy opens a shell on this workspace host, including in Remote-SSH.
				...(record.reference.machine_id === this.deps.link.machineId ? { cwd: record.cwd } : {}),
				...(pinned || this.cards.get(run)?.pin ? { pinned: true as const } : {})
			}, { reveal: false, hidden: true });
			const machineName = this.deps.machineName(record.reference.machine_id);
			terminals.bind(run, { ref: record.reference, address: record.address, machineName }, !this.unreachable(record));
			terminals.spin(run, busy(this.cards.get(run)));
		}
		if (pinned) {
			// In its turn: the selection goes to the last pinned tab once all of them are open (pinnedOpened; TAB-36)
			await terminals.openPinned(run);
		} else if (!await terminals.reveal(run, { preserveFocus: false })) {
			throw new TerminalAgentError('removed');
		}
		await terminals.attached(run);
	}

	private closeView(run: RunId): void {
		if (this.attached.delete(run)) { this.deps.terminals.removePair(run); }
	}

	async restorePins(): Promise<void> {
		if (this.disposed) { return; }
		tracePinRestore('start', this.pins().map(pin => pin.agent));
		const legacyFailures: { pin: Pin; error: unknown }[] = [];
		const recovery = this.deps.workspace.restorePinsOnce(() => {
			tracePinRestore('recover', undefined);
			this.recoveringHere = true;
			return this.recoverPins((pin, error) => legacyFailures.push({ pin, error }));
		});
		this.pinRecovery = recovery;
		const restored = await recovery.finally(() => {
			this.recoveringHere = false;
			this.pinRecovery = undefined;
		}).catch(error => {
			tracePinRestore('recovery error', messageOf(error));
			throw error;
		});
		if (this.disposed) { return; }
		const pins = this.pins();
		tracePinRestore('shared outcome', { ...restored, pins: pins.map(pin => pin.agent) });
		const failedPins = new Set<string>();
		for (const failed of restored.failures) {
			const pin = pins.find(pin => pin.id === failed.id && agentKey(referenceOfPin(pin)) === agentKey(failed.reference));
			if (!pin) { continue; }
			failedPins.add(pin.id);
			if (restored.performed) { this.reportPinFailure(pin, new GuidedError(failed.reason, failed.nextStep)); }
		}
		for (const { pin, error } of legacyFailures) { this.reportPinFailure(pin, error); }
		this.render();
		for (const pin of pins) {
			if (this.disposed) { return; }
			const reference = referenceOfPin(pin);
			const run = agentKey(reference);
			const known = this.records.get(run);
			if (failedPins.has(pin.id) && known?.process !== 'running') { continue; }
			let target = pinTarget(pin);
			try {
				const record = restored.performed ? known : await this.inspect(reference);
				tracePinRestore('record', { agent: pin.agent, process: record?.process, startedAt: record?.started_at });
				if (record?.process === 'running' && this.deps.workspace.hasPin(pin)) {
					target = this.targetOf(record);
					tracePinRestore('attach', pin.agent);
					await this.attach(record, true);
					tracePinRestore('attached', pin.agent);
				}
			} catch (error) {
				tracePinRestore('error', messageOf(error));
				this.notifyError(openFailure(target, error).message);
			}
		}
		// All of them open: the selection moves once, to the last, in front (TAB-36)
		this.deps.terminals.pinnedOpened();
		this.render();
	}

	private async recoverPins(legacyFailure: (pin: Pin, error: unknown) => void): Promise<readonly WorkspacePinFailure[]> {
		const failed: WorkspacePinFailure[] = [];
		await restoreFrameworkPins(this.pins(), {
			isCurrent: pin => !this.disposed && this.deps.workspace.hasPin(pin),
			lookup: async pin => {
				const reference = referenceOfPin(pin);
				try { return { agent: await this.inspect(reference) }; }
				catch (error) {
					const removal = error instanceof DaemonError && error.reason === 'not_found' && error.data.details?.record_removal;
					if (removal === 'expired' || removal === 'removed') {
						this.records.delete(agentKey(reference));
						return { removal };
					}
					throw error;
				}
			},
			resumeExisting: async agent => {
				try {
					return await this.resumeOn(agent.reference.machine_id, { kind: 'agent', reference: agent.reference }, agent.cwd);
				} catch (error) {
					if (!(error instanceof DaemonError) || error.reason !== 'unavailable') { throw error; }
					// A different workspace can resume this Agent between our lookup and resume.
					const current = await this.inspect(agent.reference).catch(() => undefined);
					if (current?.process === 'running') { return current; }
					throw error;
				}
			},
			resumeSession: pin => {
				if (!pin.conversation.sessionId) {
					throw new PinResumeError(vscode.l10n.t('no saved session was found'));
				}
				return this.resumeOn(pin.machine_id, {
					kind: 'session', machine_id: pin.machine_id, cli: pin.conversation.cli, session: pin.conversation.sessionId, folder: pin.cwd
				}, pin.cwd);
			},
			restart: pin => this.startPinned(pin, pin.machine_id, pin.launch,
				requestId => this.deps.workspace.beginPinRestart(pin, requestId),
				requestId => this.deps.workspace.clearPinRestart(pin, requestId), pin.restartAttempt),
			opened: async (pin, agent) => {
				if (!this.currentPin(pin)) { return; }
				this.remember(agent);
				this.deps.workspace.replacePin(pin, this.pinFor(agent, pin));
			},
			removed: pin => {
				if (this.currentPin(pin)) { this.deps.workspace.forget(referenceOfPin(pin)); }
			},
			expired: pin => {
				if (!this.currentPin(pin)) { return; }
				const reference = referenceOfPin(pin);
				if (this.records.has(agentKey(reference))) {
					this.deps.workspace.removePin(pin.id, false);
				} else {
					this.deps.workspace.forget(reference);
				}
				if (!this.disposed) {
					void showNotification('information', vscode.l10n.t('Facade Code unpinned {0} because its saved session is no longer available. Start a new agent.', pinTarget(pin)));
				}
			},
			failed: (pin, error) => {
				if (!this.currentPin(pin)) { return; }
				failed.push({ id: pin.id, reference: referenceOfPin(pin), reason: messageOf(error), nextStep: nextStepOf(error) });
			},
			isMissingSession: error => error instanceof DaemonError && error.reason === 'session_not_found',
			runningWithSession: pin => this.runningWithSession(pin.machine_id, pin.conversation.cli, pin.conversation.sessionId),
			reconnected: () => this.reconnected(),
			isUncertain: mayHaveRun
		});
		this.migratedInRound = true;
		await this.recoverLegacyPins(false, legacyFailure);
		return failed;
	}

	private async reconnected(): Promise<void> {
		if (this.disposed) { throw new Error(vscode.l10n.t('the workspace closed before Facade Code could reconnect')); }
		if (this.watchError) { throw this.watchError; }
		if (this.disconnected) {
			this.nextSnapshot ??= Promise.withResolvers<void>();
			await this.nextSnapshot.promise;
		}
	}

	private reportPinFailure(pin: Pin, error: unknown): void {
		const target = pinTarget(pin);
		const unpin = vscode.l10n.t('Unpin');
		const message = failureText('resumePin', target, error);
		this.deps.log.event(message);
		void showNotification('error', message, unpin).then(action => {
			if (action !== unpin || this.disposed) { return; }
			try {
				this.deps.workspace.removePin(pin.id);
			} catch (error) {
				this.notifyError(failureText('unpin', target, error));
			}
		});
	}

	/** Retry just the deferred legacy Pins, outside the ordinary workspace restore round. */
	recheckLegacyPins(): void {
		if (this.disposed || this.legacyTimer || this.legacyRecovery || !this.deps.workspace.legacyPinMigration()) { return; }
		const pending = this.deps.workspace.pendingLegacyPins();
		if (!this.migratedInRound) {
			for (const pin of pending) { this.deferredLegacyPins.add(pin.id); }
			this.migratedInRound = true;
		}
		if (!pending.some(pin => this.deferredLegacyPins.has(pin.id))) { return; }
		this.legacyTimer = setTimeout(() => {
			this.legacyTimer = undefined;
			const recovery = this.recoverLegacyPins(true);
			this.legacyRecovery = recovery;
			void recovery.catch(this.deps.notifyError).finally(() => {
				this.legacyRecovery = undefined;
				if (this.deferredLegacyPins.size) { this.recheckLegacyPins(); }
			});
		}, LEGACY_RECHECK_MS);
		this.legacyTimer.unref?.();
	}

	private async recoverLegacyPins(background: boolean, reportFailure?: (pin: Pin, error: unknown) => void): Promise<void> {
		const { workspace, link } = this.deps;
		const migration = workspace.legacyPinMigration();
		if (!migration) { return; }
		for (const pin of workspace.pendingLegacyPins()) {
			if (this.disposed) { break; }
			if (background && !this.deferredLegacyPins.has(pin.id)) { continue; }
			let reconcileAttempt = false;
			let checkingReference = false;
			try {
				let launchedFromSession = false;
				let record: AgentInfo | undefined;
				// AGENT-31: a carried Pin without a saved session, or whose saved session is gone, starts again
				let restarted = !pin.conversation.sessionId;
				if (!restarted) {
					try {
						let confirmed: AgentInfo | undefined;
						const recover = (begin: (target?: LegacyResumeTarget) => Promise<boolean>, refused: () => Promise<void>) =>
							recoverLegacyPin(pin, {
								link,
								inspect: target => this.inspect(target),
								resume: async (machine, target, folder) => {
									const result = await this.requestResume(machine, target, folder);
									launchedFromSession = target.kind === 'session' && result.from_saved_session === true;
									return result.agent;
								},
								begin,
								confirmedNoStart: refused,
							});
						const outcome = await migration.recover(pin, () => workspace.legacyPinProgress(pin), async reservation => {
							const begin = async (target?: LegacyResumeTarget) => {
								if (this.disposed || !workspace.pendingLegacyPins().some(each => each.id === pin.id)) { return false; }
								await reservation.begin(target);
								if (!this.disposed && workspace.beginLegacyPinResume(pin)) {
									reconcileAttempt = target !== undefined;
									return true;
								}
								await reservation.refused();
								return false;
							};
							const refused = async () => {
								reconcileAttempt = false;
								workspace.clearLegacyPinAttempt(pin);
								await reservation.refused();
							};
							confirmed = await recover(begin, refused);
							return confirmed.reference;
						}, async attempt => {
							const observed = await this.inspect(attempt.reference).catch(() => undefined);
							if (!observed || !confirmsLegacyResume(pin, link.machineId, attempt, observed)) { return; }
							confirmed = observed;
							return observed.reference;
						}, async reference => {
							const observed = await this.inspect(reference).catch(() => undefined);
							if (!observed || agentKey(observed.reference) !== agentKey(reference)
								|| !matchesLegacyPin(pin, link.machineId, observed)
								|| (observed.process !== 'running' && observed.process !== 'ended')) { return; }
							confirmed = observed;
							return observed.reference;
						});
						if (outcome.kind === 'deferred') {
							this.deferredLegacyPins.add(pin.id);
							continue;
						}
						if (outcome.kind === 'skipped' || this.disposed) {
							this.deferredLegacyPins.delete(pin.id);
							continue;
						}
						if (outcome.kind === 'unconfirmed') {
							// The existing attempt is already durable. Framework refuses a repeated resume if the original is running.
							confirmed = this.runningWithSession(link.machineId, pin.conversation.cli, pin.conversation.sessionId)
								?? await recover(async () => !this.disposed && workspace.pendingLegacyPins().some(each => each.id === pin.id), async () => {});
						}
						const reference = outcome.kind === 'confirmed' ? outcome.reference : confirmed!.reference;
						checkingReference = true;
						record = confirmed ?? await this.inspect(reference);
						checkingReference = false;
						if (agentKey(record.reference) !== agentKey(reference) || !matchesLegacyPin(pin, link.machineId, record)) {
							this.deferredLegacyPins.delete(pin.id);
							continue;
						}
					} catch (error) {
						if (!legacySessionGone(error)) { throw error; }
						restarted = true;
					}
				}
				if (restarted) {
					record = await this.restartLegacyPin(pin, migration);
					if (!record) {
						this.deferredLegacyPins.add(pin.id);
						continue;
					}
				}
				this.deferredLegacyPins.delete(pin.id);
				if (!record) { continue; }
				this.remember(record);
				const recovered = this.pinFor(record, restarted ? withoutSession(pin) : pin);
				if (!workspace.importLegacyPin(pin, recovered)) { continue; }
				if (launchedFromSession && this.currentPin(recovered)) {
					const renamed = await this.restoreLegacyName(record, pin.name);
					if (renamed) { workspace.replacePin(recovered, { ...recovered, name: renamed.name }); }
				}
				if (background && this.currentPin(recovered) && record.process === 'running') {
					try { await this.attach(record, true); }
					catch (error) { this.notifyError(openFailure(this.targetOf(record), error).message); }
				}
			} catch (error) {
				const retryInspect = checkingReference && !(error instanceof DaemonError && error.reason === 'not_found');
				if (reconcileAttempt || retryInspect) { this.deferredLegacyPins.add(pin.id); }
				else { this.deferredLegacyPins.delete(pin.id); }
				if (!this.disposed) {
					const reason = messageOf(error);
					if (workspace.reportLegacyPinFailure(pin, reason)) {
						if (reportFailure && (error instanceof DaemonError || error instanceof PinResumeError)) {
							reportFailure(pin, error);
						} else {
							this.deps.log.event(`Could not recover the legacy Pin for ${pin.name || pin.conversation.cli}: ${reason}`);
						}
					}
				}
			}
		}
		// The pinned tabs it opened in the background, all open: the selection moves once, to the last (TAB-36)
		if (background) { this.deps.terminals.pinnedOpened(); }
	}

	/**
	 * AGENT-31: a carried Pin without a saved session starts its CLI again on this machine, in its folder, with its name, by
	 * AGENT-26's procedure, once no legacy agent may still hold it. Answers nothing while one may (WIN-30).
	 */
	private async restartLegacyPin(pin: LegacySessionPin, migration: LegacyPinMigration): Promise<AgentInfo | undefined> {
		const { workspace, link } = this.deps;
		if (await migration.held(pin)) { return undefined; }
		await verifyLegacyRestart(pin, link);
		return this.startPinned(pin, link.machineId, undefined,
			requestId => workspace.beginLegacyPinRestart(pin, requestId),
			requestId => workspace.clearLegacyPinRestart(pin, requestId), workspace.legacyPinRestart(pin));
	}

	/** WIN-28, AGENT-31: a name is restored after its session, which already counts as recovered. */
	async restoreLegacyName(recovered: Pick<AgentInfo, 'reference' | 'name'>, savedName: string): Promise<AgentInfo | undefined> {
		const name = savedName.trim();
		if (this.disposed || !name || name === recovered.name) { return; }
		const target = recovered.reference;
		try {
			const { agent } = await this.deps.link.call('agent.rename', { target, name });
			if (agentKey(agent.reference) !== agentKey(target)) { throw new Error('Facade Framework returned a different agent.'); }
			if (!this.disposed) { this.remember(agent); }
			return agent;
		} catch (error) {
			this.deps.log.event(`Could not restore the saved legacy name ${JSON.stringify(name)}. ${messageOf(error)}`);
			return undefined;
		}
	}

	private async resumeOn(machineId: string, target: ResumeTarget, folder?: string, queued?: StartupNotice): Promise<AgentInfo> {
		return (await this.requestResume(machineId, target, folder, queued)).agent;
	}

	private async requestResume(machineId: string, target: ResumeTarget, folder?: string, queued?: StartupNotice): Promise<DaemonOperations['agent.resume']['result']> {
		const resumed = await this.deps.link.call('agent.resume', {
			target, size: INITIAL_TERMINAL_SIZE,
			...(machineId === this.deps.link.machineId ? { env: this.deps.environment(folder) } : {})
		}, queued);
		this.warnOutsideDesktop(resumed);
		return resumed;
	}

	/**
	 * START-65: after a start or a resume on a machine whose Facade Framework runs on Windows outside a desktop session,
	 * what Shell prints as its warning and its tip, each a warning of its own, as one notification holds only one of
	 * them (EXT-10). A reason this build does not know says nothing.
	 */
	private warnOutsideDesktop({ outside_desktop: reason, agent }: Pick<DaemonOperations['agent.start']['result'], 'outside_desktop' | 'agent'>): void {
		const machine = agent.address.slice(agent.address.lastIndexOf('@') + 1);
		if (reason === 'signed_out') {
			this.deps.notifyWarning(vscode.l10n.t('Facade Framework on {0} started while the Windows account running it was not signed in to the desktop. Some CLI programs or saved sign-ins may be unavailable.', machine));
			this.deps.notifyWarning(vscode.l10n.t('Please sign in to the Windows desktop on {0} using the account running Facade Framework. After the running agents on {0} end, Facade Framework will try to use the desktop session on its next start.', machine));
		} else if (reason === 'task_failed') {
			this.deps.notifyWarning(vscode.l10n.t('Facade Framework on {0} could not start in the Windows desktop session. Some CLI programs or saved sign-ins may be unavailable.', machine));
			this.deps.notifyWarning(vscode.l10n.t('Check framework/logs/daemon.log in the Facade Framework home on {0} for details.', machine));
		}
	}

	/** The running managed agent with this machine, CLI and session, as the watch last reported it (AGENT-25 case 2). */
	private runningWithSession(machineId: string, cli: string, session: string | undefined): AgentInfo | undefined {
		if (!session) { return undefined; }
		for (const record of this.watchedRecords.values()) {
			if (record.type === 'managed' && record.process === 'running' && record.reference.machine_id === machineId
				&& record.cli === cli && record.session === session) { return record; }
		}
		return undefined;
	}

	private currentPin(pin: FrameworkPin): boolean {
		return this.pins().some(current => current.id === pin.id && current.machine_id === pin.machine_id && current.agent === pin.agent);
	}

	private async startPinned(pin: Pin, machineId: string, launch: PinLaunch | undefined,
		begin: (requestId: string) => boolean | Promise<boolean>, clear: (requestId: string) => void | Promise<void>,
		previousAttempt?: string): Promise<AgentInfo> {
		const requestId = previousAttempt ?? `start-${Date.now()}-${randomBytes(16).toString('hex')}`;
		if (this.disposed || !await begin(requestId)) { throw unconfirmedPinStart(); }
		if (previousAttempt) {
			// DAPI-28: the ID records the original dispatch time. An earlier undated ID has no safe replay window.
			const started = /^start-(\d+)-[0-9a-f]{32}$/u.exec(previousAttempt)?.[1];
			const age = Date.now() - Number(started);
			if (started === undefined || age < 0) { throw unconfirmedPinStart(); }
			if (age >= START_REQUEST_WINDOW_MS) {
				throw new PinResumeError(vscode.l10n.t('the previous start could not be confirmed within one hour'));
			}
		}
		const local = machineId === this.deps.link.machineId;
		const args = launch?.args;
		try {
			const agent = await this.startRecord({
				cli: pin.conversation.cli, folder: pin.cwd, name: pin.name.trim() || undefined, size: INITIAL_TERMINAL_SIZE,
				...(local ? {} : { scope: { kind: 'machine', machine: `id:${machineId.replaceAll('-', '')}` } }),
				...(Array.isArray(args) && args.every(value => typeof value === 'string' && !value.includes('\0')) ? { args } : {}),
				...(typeof launch?.model === 'string' ? { model: launch.model } : {}),
				...(typeof launch?.effort === 'string' ? { effort: launch.effort } : {})
			}, requestId);
			if (agent.type !== 'managed' || agent.reference.machine_id !== machineId
				|| agent.cli !== pin.conversation.cli || !isSameFolder(agent.cwd, pin.cwd)) {
				throw unconfirmedPinStart();
			}
			return agent;
		} catch (error) {
			// Definite argument or settings refusals precede launch. Other outcomes can have started an agent.
			if (error instanceof DaemonError && ['invalid_argument', 'invalid_settings', 'configuration_invalid'].includes(error.reason)) {
				await clear(requestId);
			}
			throw error;
		}
	}

	private pinFor(record: AgentInfo, previous?: Pin & Partial<Pick<FrameworkPin, 'launch'>>): FrameworkPin {
		const { machine_id, agent_id } = record.reference;
		const launch = this.launches.get(agentKey(record.reference)) ?? previous?.launch;
		return {
			id: previous?.id ?? `pin-${randomBytes(16).toString('hex')}`,
			machine_id,
			agent: agent_id,
			location: this.cards.get(agentKey(record.reference))?.location ?? previous?.location ?? record.cwd,
			cwd: record.cwd,
			name: record.name,
			...(launch ? { launch } : {}),
			conversation: {
				...previous?.conversation,
				environment: `machine:${machine_id}`,
				cli: record.cli,
				...(record.session ? { sessionId: record.session } : {})
			}
		};
	}

	private snapshot(view: AgentsSnapshot): void {
		this.disconnected = false;
		const local = this.deps.link.machineId;
		this.markUnreachable(machine => machine !== local);
		this.replaceRecords(local, view.agents.filter(record => record.reference.machine_id === local));
		for (const record of view.agents) {
			if (record.reference.machine_id !== local) { this.watchRecord(record); }
		}
		for (const machine of view.machines) { this.machineState(machine); }
		this.reconcile();
		this.first.resolve();
		this.nextSnapshot?.resolve();
		this.nextSnapshot = undefined;
	}

	private change(change: AgentsChange): void {
		switch (change.kind) {
			case 'updated': {
				const record = change.agent;
				const card = this.cards.get(agentKey(record.reference));
				if (record.process === 'ended' && record.state_detail?.how === 'crashed' && card
					&& this.deps.shownInThisWorkspace?.(card)) {
					void this.reportCrash(record, this.targetOf(card));
				}
				this.watchRecord(record);
				break;
			}
			case 'removed': {
				const reference = referenceOf(change);
				const run = agentKey(reference);
				this.records.delete(run);
				this.watchedRecords.delete(run);
				this.launches.delete(run);
				this.watchReferences.delete(run);
				if (change.cause === 'removed') {
					this.absent.delete(run);
					this.deps.workspace.forget(reference);
				} else if (change.cause === 'expired') {
					this.absent.set(run, reference);
				}
				break;
			}
			case 'machine_state':
				this.machineState(change.machine);
				break;
		}
		this.reconcile();
	}

	private targetOf(agent: Pick<AgentInfo, 'address' | 'cli' | 'name'> | RunFacts): string {
		const name = agent.name.trim();
		const repeated = name !== '' && this.list().some(card => card.address !== agent.address && card.name.trim() === name);
		return agentTarget({ name, cli: agent.cli, reference: agent.address ?? '', repeated });
	}

	private notifyError(message: string): void {
		this.deps.log.event(message);
		void showNotification('error', message);
	}

	private async reportCrash(record: AgentInfo, target: string): Promise<void> {
		const exit = record.exit;
		const reason = exit?.code !== undefined ? vscode.l10n.t('exit code {0}', exit.code)
			: exit?.signal ? vscode.l10n.t('stopped by {0}', exit.signal) : undefined;
		const sentence = reason ? vscode.l10n.t('{0} ended unexpectedly: {1}.', target, reason) : vscode.l10n.t('{0} ended unexpectedly.', target);
		const message = withNextStep(sentence, record.session ? vscode.l10n.t('Select Resume to continue, or View Output for details.') : vscode.l10n.t('Select View Output for details.'));
		const resume = vscode.l10n.t('Resume');
		const view = vscode.l10n.t('View Output');
		this.deps.log.event(message);
		const chosen = await showNotification('error', message, ...(record.session ? [resume, view] : [view]));
		if (this.disposed) { return; }
		if (chosen === resume) {
			let resumed: AgentInfo;
			try {
				resumed = await this.waitingToStart(queued => this.resumeOn(
					record.reference.machine_id, { kind: 'agent', reference: record.reference }, record.cwd, queued
				));
			} catch (error) {
				this.notifyError(failureText('resume', target, error));
				return;
			}
			try { await this.show(resumed); }
			catch (error) { this.notifyError(messageOf(error)); }
		} else if (chosen === view) {
			const title = vscode.l10n.t('{0} · Output', target);
			try { await this.viewOutput(record.reference, title); }
			catch (error) { this.notifyError(openFailure(title, error).message); }
		}
	}

	private async viewOutput(reference: AgentRef, title: string): Promise<void> {
		if (!this.outputRegistered) {
			this.subscriptions.push(vscode.workspace.registerTextDocumentContentProvider(AGENT_OUTPUT_SCHEME, {
				provideTextDocumentContent: async uri => {
					const params = new URLSearchParams(uri.query);
					const machine_id = params.get('machine');
					const agent_id = params.get('agent');
					if (!machine_id || !agent_id) { return undefined; }
					return (await this.deps.link.call('agent.screen', { target: { machine_id, agent_id } })).text;
				}
			}));
			this.outputRegistered = true;
		}
		const query = new URLSearchParams({ machine: reference.machine_id, agent: reference.agent_id }).toString();
		const uri = vscode.Uri.from({ scheme: AGENT_OUTPUT_SCHEME, path: `/${title}`, query });
		await vscode.window.showTextDocument(await vscode.workspace.openTextDocument(uri), { preview: false });
	}

	private machineState(machine: AgentMachineState): void {
		if (machine.state === 'synced' && machine.agents) {
			this.replaceRecords(machine.machine_id, machine.agents);
		} else if (machine.state !== 'synced') {
			this.markUnreachable(id => id === machine.machine_id);
		}
	}

	private markUnreachable(matches: (machine: string) => boolean): void {
		for (const records of [this.records, this.watchedRecords]) {
			for (const [run, record] of records) {
				if (matches(record.reference.machine_id)) { records.set(run, { ...record, unreachable: true }); }
			}
		}
	}

	private replaceRecords(machineId: string, records: readonly AgentInfo[]): void {
		const present = new Set(records.map(record => agentKey(record.reference)));
		for (const [run, reference] of this.watchReferences) {
			if (reference.machine_id === machineId && !present.has(run)) {
				this.watchReferences.delete(run);
				this.absent.set(run, reference);
				this.records.delete(run);
				this.watchedRecords.delete(run);
			}
		}
		for (const record of records) { this.watchRecord(record); }
	}

	private captureWorkspaceMembers(): void {
		// The host's snapshot can confirm missing members that predate this watch. The daemon's
		// remote cache can lag a Start from another window, so only use remote records we observed.
		const local = this.deps.link.machineId;
		for (const reference of this.deps.workspace.snapshot().members) {
			if (reference.machine_id === local) {
				this.watchReferences.set(agentKey(reference), reference);
			}
		}
	}

	private watchRecord(record: AgentInfo): void {
		const run = agentKey(record.reference);
		this.watchReferences.set(run, record.reference);
		this.watchedRecords.set(run, record);
		this.remember(record);
	}

	private remember(record: AgentInfo): void {
		const run = agentKey(record.reference);
		this.absent.delete(run);
		this.records.set(run, record);
	}

	private unreachable(record: AgentInfo): boolean {
		return this.disconnected || record.unreachable === true;
	}

	private reconcile(): void {
		const absent = this.pruning ? [...this.absent.values()] : [];
		this.deps.workspace.reconcile([...this.records.values()], absent);
		if (absent.length) { this.absent.clear(); }
		this.render();
	}

	private render(): void {
		const { pins } = this.deps.workspace.snapshot();
		const byRef = new Map(pins.map(pin => [agentKey(referenceOfPin(pin)), pin]));
		const next = new Map<RunId, RunFacts>();
		const made = new Map<RunId, CardSource>();
		for (const [run, record] of this.watchedRecords) {
			if (record.type !== 'managed' || record.process === 'ended') { continue; }
			const local = record.reference.machine_id === this.deps.link.machineId;
			const machine = this.deps.machineName(record.reference.machine_id);
			const disconnected = this.unreachable(record);
			const pin = byRef.get(run);
			// One agent's report rebuilds its card alone: a card made of the same record, machine, reach and Pin is kept (VIEW-57)
			const before = this.made.get(run);
			const source = before && before.record === record && before.local === local && before.machine === machine
				&& before.disconnected === disconnected && before.pin === pin?.id ? before : {
					record, local, machine, disconnected, pin: pin?.id, facts: agentFacts(record, { local, machine, disconnected, pin })
				};
			made.set(run, source);
			next.set(run, source.facts);
		}
		const previous = this.cards;
		const previousPinPositions = this.pinPositions;
		this.cards = next;
		this.made = made;
		this.pinPositions = new Map(pins.map((pin, index) => [pin.id, index]));
		for (const [run, startedAt] of this.attached) {
			const record = this.records.get(run);
			if (!record || record.process === 'ended' || record.started_at !== startedAt) {
				tracePinRestore('close view', { run, startedAt, process: record?.process, recordStartedAt: record?.started_at });
				this.closeView(run);
			} else {
				this.deps.terminals.setReachable(run, !this.unreachable(record));
				if (previous.get(run)?.name !== record.name) { this.deps.terminals.rename(run, record.name); }
				// Its Pin changed, wherever from: its tab's mark follows (TAB-26)
				const pinned = !!next.get(run)?.pin;
				if (next.has(run) && !!previous.get(run)?.pin !== pinned) { this.deps.terminals.pin(run, pinned); }
				this.deps.terminals.spin(run, busy(next.get(run)));
			}
		}
		// The tabs' titles change only with the cards, their names or their references (TAB-11)
		const labelled = (before: RunFacts | undefined, card: RunFacts) => before?.name === card.name && before.address === card.address;
		if (previous.size !== next.size || [...next].some(([run, card]) => !labelled(previous.get(run), card))) {
			this.deps.terminals.setLabels([...next].map(([run, card]) => ({ run, name: card.name, reference: card.address! })));
		}
		for (const run of previous.keys()) {
			if (!next.has(run)) {
				// VIEW-51: only a reported normal end closes up its row.
				const ended = this.watchedRecords.get(run);
				const cause = ended?.process === 'ended' && ended.state_detail?.how === 'normal' ? 'exit' : 'close';
				this.changed.fire({ run, kind: 'removed', cause });
			}
		}
		for (const [run, card] of next) {
			const before = previous.get(run);
			const pinMoved = card.pin !== undefined && previousPinPositions.get(card.pin) !== this.pinPositions.get(card.pin);
			if (!before) { this.changed.fire({ run, kind: 'added' }); }
			else if (before.pin !== card.pin || pinMoved) { this.changed.fire({ run, kind: 'lifecycle' }); }
			else if (before === card) { continue; }
			else if (before.name !== card.name) { this.changed.fire({ run, kind: 'renamed' }); }
			else if (JSON.stringify(before) !== JSON.stringify(card)) { this.changed.fire({ run, kind: 'reported' }); }
		}
	}
}

/** What a card's facts were made of: the same again makes the same facts. */
interface CardSource {
	readonly record: AgentInfo;
	readonly local: boolean;
	readonly machine: string | undefined;
	readonly disconnected: boolean;
	readonly pin: string | undefined;
	readonly facts: RunFacts;
}
