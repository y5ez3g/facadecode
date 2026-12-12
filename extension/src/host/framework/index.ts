/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as path from 'path';
import * as vscode from 'vscode';
import type { DaemonTopics } from '../../base/frameworkProtocol';
import { clauseOf, messageOf } from '../../base/errors';
import { disposeAll } from '../../base/lifecycle';
import type { LogPort, RunFacts, WorkspaceFolderInfo } from '../../core/ports';
import { COMMANDS } from '../../ui/catalog';
import { registerFrameworkUi, type FrameworkUiDeps } from '../../ui/commands/index';
import { WindowColours } from '../terminal/terminalColours';
import { WindowHuman } from '../human';
import { showNotification } from '../notify';
import { stopLegacyAgents } from '../implementation';
import type { LegacyMigrationSource } from '../legacyPins';
import { FacadeCommand, facadeInTerminals, startEnvironment } from './environment';
import { responseTimeout, startDaemon } from './rpc';
import { entryIcon, entryIcons, frameworkSettings, openSettingsOf } from './settings';
import { FACADE_PROGRAM } from './daemonTypes';
import { optionalTerminalOwner } from '../windowComponent';
import { agentKey } from './agentFacts';
import { FrameworkAgents } from './agents';
import { LaunchLocationHistory, FrameworkLocations, folderGone, isFolderOnDisk } from './catalog';
import { connectFramework } from './connection';
import { facadeShell } from './machines';
import { FrameworkTerminals } from './terminals';
import { DaemonError } from './types';
import { openFrameworkWorkspace } from './workspace';

declare const FACADE_TEST_MODE: boolean;

type MachineInfo = DaemonTopics['machines']['snapshot'][number];

interface FrameworkDeps {
	readonly root: string;
	readonly home: string;
	/** The `Facade Extension` log, which outlives a failed start so that Show Log can open it (WIN-36). */
	readonly output: vscode.LogOutputChannel;
	readonly legacy?: LegacyMigrationSource;
}

/**
 * A failed start that has its own words (WIN-16), shown as they are and with no action but Open Settings at `opensSetting`
 * where a setting is what to fix: an unusable Facade Extension: Home, a FACADE_HOME that is not absolute, or a workspace record that
 * cannot be read.
 */
export class ActivationError extends Error {
	constructor(message: string, readonly opensSetting?: string, options?: ErrorOptions) {
		super(message, options);
	}
}

class HostSettingsError extends Error {}

function workspaceFolders(): readonly WorkspaceFolderInfo[] {
	return (vscode.workspace.workspaceFolders ?? []).map(folder => ({
		index: folder.index,
		name: folder.name,
		uri: folder.uri.toString(),
		path: folder.uri.fsPath
	}));
}

function panelPreferences(state: vscode.Memento): FrameworkUiDeps['workspaceState'] {
	return {
		get<T>(key: string): T | undefined { return state.get<T>(`facade.orchestrator.${key}`); },
		update: (key, value) => state.update(`facade.orchestrator.${key}`, value)
	};
}

/** VS Code shares its five-second shutdown allowance across all extensions. */
const DEACTIVATION_MS = 5_000;

/** WIN-21: pending Pin recovery and the one stop batch share the deadline set at deactivation entry. */
export async function stopWithinDeactivation(deadline: number, recovery: Promise<unknown> | undefined,
	stop: () => Promise<void>): Promise<void> {
	const expired = Promise.withResolvers<never>();
	const timer = setTimeout(() => expired.reject(responseTimeout(DEACTIVATION_MS)), Math.max(0, deadline - performance.now()));
	try {
		await Promise.race([recovery, expired.promise]);
		if (performance.now() >= deadline) { throw responseTimeout(DEACTIVATION_MS); }
		await Promise.race([stop(), expired.promise]);
	} finally {
		clearTimeout(timer);
	}
}

/** The extension host connects to its own Facade Framework, including in Remote SSH windows (EXT-6). */
export async function activateFramework(context: vscode.ExtensionContext, deps: FrameworkDeps): Promise<() => Promise<void>> {
	const log: LogPort = { event: text => deps.output.info(text) };
	const disposables: vscode.Disposable[] = [];
	let stopAgents: ((deadline: number) => Promise<void>) | undefined;
	// The step that failed goes to the log alone: the person sees the innermost reason (WIN-15)
	let step = 'connect to Facade Framework';
	try {
		const build: unknown = context.extension.packageJSON.facadeFrameworkVersion;
		if (typeof build !== 'string' || !/^\d+\.\d+\.\d+$/.test(build)) {
			throw new ActivationError(vscode.l10n.t('Facade Code could not start because its version information is invalid. Please reinstall the Facade Code extension.'), undefined, { cause: new Error('The extension manifest has no valid facadeFrameworkVersion.') });
		}
		await startDaemon({
			home: deps.root,
			program: path.join(context.extensionPath, FACADE_PROGRAM),
			log: log.event
		}, '--takeover');
		const program = path.join(deps.root, 'framework', FACADE_PROGRAM);
		log.event(`Using Facade Framework program ${program}.`);
		const link = await connectFramework({
			home: deps.root,
			program,
			startupObserverProgram: path.join(context.extensionPath, FACADE_PROGRAM),
			build,
			log: log.event
		});
		disposables.push(link);
		const legacyUpgrade = await stopLegacyAgents(deps.home, deps.legacy?.predecessor, log.event);
		step = 'open the workspace state';
		let workspace: ReturnType<typeof openFrameworkWorkspace>;
		try {
			workspace = openFrameworkWorkspace(context, {
				home: deps.home,
				log,
				legacy: deps.legacy
			});
		} catch (error) {
			// A corrupted roster or Pin recovery record says so in its own words, with no action (WIN-16)
			throw new ActivationError(messageOf(error), undefined, { cause: error });
		}
		disposables.push(workspace);
		step = 'set up the terminals';
		const terminalOwner = await optionalTerminalOwner(context, deps.home, log);
		// The settings file Facade Framework reads, in the same Facade home (WIN-4): each entry's icon (VIEW-16)
		const settingsFile = path.join(deps.root, 'facade.json');
		const icon = (cli: string) => entryIcon(settingsFile, cli);
		const colours = new WindowColours();
		disposables.push(colours);
		const terminals = new FrameworkTerminals(link, {
			media: vscode.Uri.joinPath(context.extensionUri, 'media'),
			icon,
			log: log.event,
			colours,
			viewer: vscode.workspace.name ?? vscode.env.appName,
			places: context.workspaceState,
			...(terminalOwner ? { terminalOwner } : {})
		});
		disposables.push(terminals);
		step = 'set up the Panel';
		const locations = new FrameworkLocations({
			folders: workspaceFolders,
			onDidChangeFolders: listener => vscode.workspace.onDidChangeWorkspaceFolders(() => listener(undefined)),
			list: args => link.call('location.list', args),
			hostMachineId: () => link.machineId,
			log,
			gone: folderGone
		});
		disposables.push(locations);
		const launchHistory = new LaunchLocationHistory(context.workspaceState, log, () => link.machineId);

		const machines = new Map<string, MachineInfo>();
		const machineNames = new vscode.EventEmitter<void>();
		disposables.push(machineNames, link.watch('machines', {}, {
			snapshot: rows => {
				machines.clear();
				for (const row of rows) { machines.set(row.machine_id, row); }
				machineNames.fire();
			},
			change: change => {
				if (change.kind === 'updated') {
					machines.set(change.machine.machine_id, change.machine);
				} else if (change.kind === 'removed') {
					machines.delete(change.machine_id);
				}
				machineNames.fire();
			}
		}));
		const environmentAt = (folder: string | undefined) =>
			startEnvironment(folder ? { uri: vscode.Uri.file(folder).toString() } : undefined, deps.root);
		const withSettingsError = async <T>(local: boolean, call: () => Promise<T>): Promise<T> => {
			try {
				return await call();
			} catch (error) {
				if (local && error instanceof DaemonError && error.reason === 'configuration_invalid') {
					throw new HostSettingsError(error.message, { cause: error });
				}
				throw error;
			}
		};
		const human: WindowHuman = new WindowHuman();
		const reportError: WindowHuman['error'] = (text, options) => {
			if (typeof FACADE_TEST_MODE !== 'undefined' && FACADE_TEST_MODE) { console.error(text); }
			human.error(text, options);
		};
		const notifyError = (error: unknown): void => {
			reportError(messageOf(error), { settingsFile: error instanceof HostSettingsError });
		};
		// The panel's Auto filter, once the panel exists: crash notifications show for its agents alone (AGENT-15, PICK-11)
		let shownInThisWorkspace: ((facts: RunFacts) => boolean) | undefined;
		let reportedWatchError: unknown;
		const agents = new FrameworkAgents({
			link, terminals, workspace, locations,
			onDidChangeMachineNames: machineNames.event,
			machineName: machineId => machines.get(machineId)?.name,
			environment: environmentAt,
			notifyError, log,
			notifyWarning: text => human.warning(text),
			shownInThisWorkspace: facts => shownInThisWorkspace?.(facts) ?? false,
			// No action: a reload is offered only once a test shows it restores the updates (WIN-20)
			updatesLost: error => {
				reportedWatchError = error;
				log.event(`Facade Code stopped receiving agent updates: ${error instanceof DaemonError ? error.english : messageOf(error)}`);
				void showNotification('error', vscode.l10n.t("Facade Code stopped receiving agent updates: {0}. Open Output and select Facade Code for details.", clauseOf(messageOf(error))));
			}
		});
		const logLocationError = (error: unknown) => log.event(`Could not refresh the working locations: ${messageOf(error)}`);
		disposables.push(human, agents, agents.onDidChange(change => {
			const facts = change.kind === 'added' ? agents.get(change.run) : undefined;
			if (facts?.framework) { void locations.agentAt(facts.framework.reference.machine_id, facts.cwd).catch(logLocationError); }
		}));
		stopAgents = async deadline => {
			const setting = vscode.workspace.getConfiguration('facade').get('stopAgentsOnWindowClose', 'workspaceanddescendants');
			agents.dispose();
			const recovery = agents.pendingPinRecovery()?.catch(error => log.event(messageOf(error)));
			await stopWithinDeactivation(deadline, recovery, () => agents.stopOnClose(setting));
		};
		void locations.refresh().catch(logLocationError);
		const ready = agents.loadWorkspace();
		void ready.then(async imported => {
			// Capture the registered predecessor keys before Pin recovery can replace an expired Agent.
			const { members, pins } = workspace.snapshot();
			const knownRuns = members.map(reference => ({ run: agentKey(reference), reference }));
			// A pending legacy roster can already have local Pins available for recovery.
			if (imported || pins.length || workspace.pendingLegacyPins().length) { await agents.restorePins(); }
			await legacyUpgrade?.resume({
				machineId: link.machineId,
				resume: candidate => agents.resumeLegacy(candidate),
				restoreName: (agent, name) => agents.restoreLegacyName(agent, name),
				isMissingSession: error => error instanceof DaemonError && error.reason === 'session_not_found',
				start: async ({ cli, folder, name }) => {
					let address = '';
					await agents.start({ cli, folder, size: { cols: 80, rows: 24 }, ...name ? { name } : {} }, agent => { address = agent.address; });
					return address;
				},
				pinned: id => workspace.snapshot().pins.some(pin => pin.id === id && pin.agent !== undefined)
			});
			await terminals.pinnedSequenceOver(knownRuns);
		}).catch(error => {
			// WIN-20: a watch refused before its first snapshot also rejects readiness with the same error.
			if (reportedWatchError === undefined || error !== reportedWatchError) { notifyError(error); }
		}).finally(() => agents.recheckLegacyPins());
		const settings = frameworkSettings({
			status: () => link.call('daemon.status', {}),
			listClis: () => link.call('cli.list', { scope: { kind: 'local' } })
		});
		const settingsWatcher = vscode.workspace.createFileSystemWatcher(new vscode.RelativePattern(vscode.Uri.file(deps.root), 'facade.json'));
		disposables.push(settingsWatcher);
		const panel = registerFrameworkUi({
			agents, locations, ready, log,
			pickers: {
				hostMachineId: () => link.machineId,
				machines: () => [...machines.values()],
				preferences: launchHistory,
				isFolder: isFolderOnDisk,
				agentFolders: () => agents.list().filter(run => run.framework)
					.map(run => ({ machine: run.framework!.reference.machine_id, folder: run.cwd })),
				listClis: args => {
					const local = args.scope?.kind !== 'machine';
					return withSettingsError(local, () => link.call('cli.list', { ...args, env: local ? environmentAt(args.folder) : undefined }));
				},
				listResumes: args => link.call('agent.resume_list', args),
				facade: facadeShell(program, deps.root),
				renameMachine: (machine, name) => link.call('machine.rename', { machine, name }),
				removeMachine: (machine, scope) => link.call('machine.remove', { machine, scope }),
				start: args => withSettingsError(args.scope?.kind !== 'machine', () => agents.start(args, agent => {
					launchHistory.rememberStart({ cli: args.cli, machine: agent.reference.machine_id, folder: agent.cwd });
				})),
				resume: candidate => withSettingsError(candidate.machine_id === link.machineId, () => agents.resume(candidate)),
				isSettingsError: error => error instanceof HostSettingsError,
				human: { error: reportError },
				settingsProblem: problem => human.warning(problem, { settingsFile: true }),
				notifyWarning: text => human.warning(text),
				notifyError,
				icons: icon
			},
			onDidActivate: terminals.onDidActivate,
			icons: () => entryIcons(settingsFile),
			onDidChangeSettings: listener => vscode.Disposable.from(
				settingsWatcher.onDidChange(() => listener()), settingsWatcher.onDidCreate(() => listener()), settingsWatcher.onDidDelete(() => listener())),
			openSettings: () => openSettingsOf(context.extension.id).catch(notifyError),
			extensionUri: context.extensionUri,
			workspaceState: panelPreferences(context.workspaceState),
			notifyError: reportError,
			motion: reduced => terminals.systemMotion(reduced)
		});
		shownInThisWorkspace = panel.shownInThisWorkspace;
		disposables.push(...panel.disposables, settings.register());

		const environment = context.environmentVariableCollection;
		facadeInTerminals(environment, deps.root);
		const facadeCommand = new FacadeCommand(path.join(deps.root, 'framework', 'bin'));
		disposables.push(facadeCommand, vscode.commands.registerCommand(COMMANDS.installCommand, () => facadeCommand.installFacadeCommand()));
	} catch (error) {
		disposeAll(disposables.reverse(), failure => log.event(messageOf(failure)));
		throw error instanceof ActivationError ? error : new Error(`Could not ${step}.`, { cause: error });
	}
	return async () => {
		const recovery = stopAgents?.(performance.now() + DEACTIVATION_MS);
		if (recovery) {
			await recovery.catch(error => log.event(messageOf(error)));
		}
		disposeAll(disposables.reverse(), error => log.event(messageOf(error)));
	};
}
