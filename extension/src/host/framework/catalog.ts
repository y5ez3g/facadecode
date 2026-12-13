/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';
import type { DaemonOperations } from '../../base/frameworkProtocol';
import { messageOf } from '../../base/errors';
import { folderKeyOf, isEqualPath, isInsideFolder } from '../../base/files';
import type { Catalog, Disposable, Event, FolderRead, LaunchPreferences, Location, LocationCatalog, LocationId, LogPort, MachineLocation, WorkspaceFolderInfo } from '../../core/ports';

type LocationListArgs = DaemonOperations['location.list']['args'];
type LocationListResult = DaemonOperations['location.list']['result'];
type LocationRows = LocationListResult['locations'];
type FolderRequest = { readonly machine: string; readonly folder: string };
/** A repository: its name and its main folder, or a bare repository's own. */
type Repository = { readonly name: string; readonly path: string };

interface FolderReport {
	read?: { readonly exact?: MachineLocation };
	pending?: Promise<FolderRead>;
}

interface LocationOptions {
	readonly folders: () => readonly WorkspaceFolderInfo[];
	readonly onDidChangeFolders: Event<void>;
	readonly list: (args: LocationListArgs) => Promise<LocationListResult>;
	readonly log: LogPort;
	readonly hostMachineId: () => string;
	/** Whether a workspace folder is gone from this machine - deleted since the window opened - which leaves it no locations (PICK-56). */
	readonly gone: (folder: string) => Promise<boolean>;
}

/** Whether `folder` is a folder on this machine's disk; one that cannot be checked is not (PICK-16). */
export async function isFolderOnDisk(folder: string): Promise<boolean> {
	return fs.promises.stat(folder).then(info => info.isDirectory(), () => false);
}

/** Whether `folder` is gone from this machine's disk or is no folder now; one that cannot be checked is not (PICK-56). */
export async function folderGone(folder: string): Promise<boolean> {
	try {
		return !(await fs.promises.stat(folder)).isDirectory();
	} catch (error) {
		const code = (error as NodeJS.ErrnoException | undefined)?.code;
		return code === 'ENOENT' || code === 'ENOTDIR';
	}
}

/** Facade Framework's locations for this workspace, associated with their source roots (PICK-54). */
export class FrameworkLocations implements LocationCatalog, Disposable {
	private readonly changed = new vscode.EventEmitter<void>();
	readonly onDidChange = this.changed.event;
	private readonly subscription: Disposable;
	private rows: LocationRows = [];
	private workspaceRows: LocationRows = [];
	private workspacePlaces = new Map<string, MachineLocation>();
	private readonly folderReports = new Map<string, FolderReport>();
	private pending?: Promise<void>;
	private queued?: Promise<void>;
	private catalog: Catalog;

	constructor(private readonly options: LocationOptions) {
		this.catalog = { folders: options.folders(), locations: [], pending: false };
		this.subscription = options.onDidChangeFolders(() => {
			void this.refresh().catch(error => options.log.event(`Could not refresh the working locations: ${messageOf(error)}`));
		});
	}

	snapshot(): Catalog {
		return this.catalog;
	}

	resolve(id: LocationId): Location | undefined {
		return this.catalog.locations.find(location => location.id === id);
	}

	locationAt(directory: string): Location | undefined;
	locationAt(machine: string, folder: string): MachineLocation | undefined;
	locationAt(machine: string, folder?: string): Location | MachineLocation | undefined {
		if (folder === undefined) {
			const key = folderKeyOf(machine);
			return this.catalog.locations.find(location => isEqualPath(location.path, key));
		}
		const key = this.folderKey(machine, folder);
		return this.workspacePlaces.get(key) ?? this.folderReports.get(key)?.read?.exact;
	}

	workspaceLocations(): readonly MachineLocation[] {
		return [...this.workspacePlaces.values()];
	}

	placeOf(machine: string, folder: string): MachineLocation {
		return this.locationAt(machine, folder) ?? this.plainFolder(machine, folder);
	}

	readFolder(machine: string, folder: string): Promise<FolderRead> {
		const key = this.folderKey(machine, folder);
		const report = this.folderReports.get(key) ?? {};
		if (report.pending) {
			return report.pending;
		}
		const local = machine === this.options.hostMachineId();
		const args: LocationListArgs = local ? { folders: [folder] } : { scope: { kind: 'machine', machine }, folders: [folder] };
		report.pending = Promise.resolve().then(async () => {
			try {
				const { locations } = await this.options.list(args);
				const samePath = local ? isEqualPath : (a: string, b: string) => a === b;
				// PICK-27, PICK-28: Framework resolves links. Only this machine can resolve its selected path here.
				const selectedPath = local ? folderKeyOf(folder) : folder;
				const exact = locations.find(row => samePath(row.path, selectedPath));
				const repository = this.repositoryOf(machine, locations);
				const location = exact ? machineLocation(machine, exact, repository) : this.plainFolder(machine, folder);
				const selected: FolderRead = repository === undefined ? { location } : {
					location, repository: repository.name,
					// PICK-28: a peer may resolve an alias to a different path. Only offer a checkout list for a known match.
					checkouts: exact ? locations.filter(row => row.path === repository.path || row.kind === 'worktree')
						.map(row => machineLocation(machine, row, repository)) : undefined
				};
				report.read = { exact: exact ? location : undefined };
				this.changed.fire();
				return selected;
			} finally {
				report.pending = undefined;
			}
		});
		this.folderReports.set(key, report);
		return report.pending;
	}

	private readForCatalog(machine: string, folder: string, onCheckouts?: (places: readonly MachineLocation[]) => void): Promise<void> {
		return this.readFolder(machine, folder).then(read => {
			if (read.checkouts) { onCheckouts?.(read.checkouts); }
		}, error => {
			this.options.log.event(`Could not read folder ${folder}: ${messageOf(error)}.`);
		});
	}

	private folderName(machine: string, folder: string): string {
		const windows = machine === this.options.hostMachineId() ? process.platform === 'win32' : /^(?:[a-z]:[\\/]|[\\/]{2})/i.test(folder);
		return (windows ? path.win32 : path.posix).basename(folder) || folder;
	}

	private folderKey(machine: string, folder: string): string {
		if (machine !== this.options.hostMachineId()) {
			return JSON.stringify([machine, folder]);
		}
		const resolved = path.resolve(folder);
		return JSON.stringify([machine, process.platform === 'win32' || process.platform === 'darwin' ? resolved.toLowerCase() : resolved]);
	}

	private plainFolder(machine: string, folder: string): MachineLocation {
		return { machine, path: folder, kind: 'folder', label: this.folderName(machine, folder) };
	}

	private repositoryOf(machine: string, rows: LocationRows): Repository | undefined {
		const main = rows.find(row => row.kind === 'main');
		if (main) {
			return { name: this.folderName(machine, main.path), path: main.path };
		}
		// The first row of a bare repository is the repository's own folder.
		if (rows[0]?.kind === 'folder' && rows.some(row => row.kind === 'worktree')) {
			return { name: this.folderName(machine, rows[0].path), path: rows[0].path };
		}
		return undefined;
	}

	/**
	 * An agent appeared in `folder` on `machine`. On this machine and outside every workspace location, it may work in a worktree made
	 * since the workspace's locations were read, by Shell or another window: they are read again (PICK-55, PICK-11). With a
	 * read in flight, such as the window's first one while its first agents arrive, one more read follows it for all of them.
	 */
	async agentAt(machine: string, folder: string): Promise<void> {
		try {
			if (machine === this.options.hostMachineId()
				&& ![...this.workspacePlaces.values()].some(place => isEqualPath(folder, place.path) || isInsideFolder(folder, place.path))) {
				await this.refreshAfterPending();
			}
		} finally {
			// PICK-13: learn unknown running folders from the watch, so a picker can draw before its fresh read.
			if (!this.locationAt(machine, folder) && !this.folderReports.has(this.folderKey(machine, folder))) {
				await this.readForCatalog(machine, folder);
			}
		}
	}

	private refreshAfterPending(): Promise<void> {
		if (!this.pending) {
			return this.refreshWorkspace();
		}
		return this.queued ??= this.pending.catch(() => undefined).then(() => {
			this.queued = undefined;
			return this.refreshWorkspace();
		});
	}

	refresh(requested: readonly FolderRequest[] = [], onCheckouts?: (places: readonly MachineLocation[]) => void): Promise<void> {
		// PICK-28: let Location reuse each complete report without waiting for unrelated machines.
		const workspace = this.refreshWorkspace().then(() => onCheckouts?.(this.workspaceLocations()));
		if (requested.length === 0) {
			return workspace;
		}
		const distinct = new Map(requested.map(entry => [this.folderKey(entry.machine, entry.folder), entry]));
		for (const folder of this.options.folders()) {
			distinct.delete(this.folderKey(this.options.hostMachineId(), folder.path));
		}
		return Promise.all([workspace, ...[...distinct.values()].map(({ machine, folder }) => this.readForCatalog(machine, folder, onCheckouts))])
			.then(() => undefined);
	}

	private refreshWorkspace(): Promise<void> {
		const folders = this.options.folders();
		if (!folders.length) {
			this.rows = [];
			this.setWorkspaceRows([]);
			this.pending = undefined;
			this.publish(folders, false);
			return Promise.resolve();
		}
		const request: Promise<void> = Promise.resolve().then(async () => {
			try {
				const { rows, workspaceRows } = await this.readLocations(folders);
				if (this.pending === request) {
					this.rows = rows;
					this.setWorkspaceRows(workspaceRows);
				}
			} catch (error) {
				if (this.pending === request) { throw error; }
			} finally {
				// A folder change can supersede a read before it returns.
				if (this.pending === request) {
					this.pending = undefined;
					this.publish(folders, false);
				}
			}
			// Callers resolving a path after refresh need the catalog published by any superseding read.
			await this.pending;
		});
		this.pending = request;
		this.publish(folders, true);
		return request;
	}

	private async readLocations(folders: readonly WorkspaceFolderInfo[]): Promise<{ rows: LocationRows; workspaceRows: LocationRows }> {
		try {
			const { locations } = await this.options.list({ folders: folders.map(folder => folder.path) });
			return { rows: locations, workspaceRows: locations };
		} catch (error) {
			// Each folder on its own: one gone from the disk has no locations, and one that cannot be read keeps what memory has (PICK-56)
			const readAlone = async (folder: WorkspaceFolderInfo): Promise<LocationRows> => {
				try {
					// A single folder was read on its own already
					if (folders.length === 1) { throw error; }
					return (await this.options.list({ folders: [folder.path] })).locations;
				} catch (failure) {
					if (await this.options.gone(folder.path)) {
						this.options.log.event(`Workspace folder ${folder.path} no longer exists: it has no working locations.`);
						return [];
					}
					throw failure;
				}
			};
			const results = await Promise.allSettled(folders.map(readAlone));
			if (results.every(result => result.status === 'rejected')) { throw error; }
			const rows = results.flatMap((result, index) => {
				if (result.status === 'fulfilled') { return result.value; }
				this.options.log.event(`Could not read working locations for ${folders[index].path}: ${messageOf(result.reason)}`);
				return [];
			});
			const workspaceRows = results.flatMap((result, index) => result.status === 'fulfilled' ? result.value
				: this.workspaceRows.filter(row => row.source_folder !== undefined && isEqualPath(row.source_folder, folders[index].path)));
			return { rows, workspaceRows };
		}
	}

	private setWorkspaceRows(rows: LocationRows): void {
		this.workspaceRows = rows;
		const machine = this.options.hostMachineId();
		const bySource = new Map<string | undefined, LocationRows>();
		for (const row of rows) {
			const source = bySource.get(row.source_folder) ?? [];
			source.push(row);
			bySource.set(row.source_folder, source);
		}
		const repositories = new Map([...bySource].map(([source, places]) => [source, this.repositoryOf(machine, places)]));
		const places = new Map<string, MachineLocation>();
		for (const row of rows) {
			const key = this.folderKey(machine, row.path);
			if (!places.has(key)) {
				places.set(key, machineLocation(machine, row, repositories.get(row.source_folder)));
			}
		}
		this.workspacePlaces = places;
	}

	dispose(): void {
		this.pending = undefined;
		this.subscription.dispose();
		this.changed.dispose();
	}

	private publish(folders: readonly WorkspaceFolderInfo[], pending: boolean): void {
		const locations = locationsOf(folders, this.rows);
		this.catalog = { folders, locations, pending };
		this.changed.fire();
	}
}

/** PICK-23: the last CLI and this machine's last folder in this workspace. */
export class LaunchLocationHistory {
	constructor(
		private readonly state: Pick<vscode.Memento, 'get' | 'update'>,
		private readonly log: LogPort,
		private readonly hostMachineId: () => string
	) { }

	preferences(): LaunchPreferences {
		return {
			cli: this.state.get<string>('facade.launch.cli'),
			localFolder: this.localFolder()
		};
	}

	/** Remembers a person's accepted start (PICK-23). */
	rememberStart({ cli, machine, folder }: { readonly cli: string; readonly machine: string; readonly folder: string }): void {
		this.save('facade.launch.cli', cli);
		if (machine === this.hostMachineId()) {
			this.save(this.key(machine), [folder]);
		}
	}

	private save(key: string, value: unknown): void {
		const failed = (error: unknown) => this.log.event(`Could not save the last launch preference: ${messageOf(error)}.`);
		try {
			void Promise.resolve(this.state.update(key, value)).catch(failed);
		} catch (error) {
			failed(error);
		}
	}

	/** This machine's last folder: the first entry of the array an earlier version kept. */
	private localFolder(): string | undefined {
		const value = this.state.get<unknown>(this.key(this.hostMachineId()));
		return Array.isArray(value) && typeof value[0] === 'string' && value[0].length > 0 ? value[0] : undefined;
	}

	private key(machine: string): string {
		return `facade.orchestrator.launchLocations.${machine}`;
	}
}

/** A row as a location; a worktree's carries its repository's name and main folder, which leads it in the pickers (PICK-4). */
function machineLocation(machine: string, row: LocationRows[number], repository: Repository | undefined): MachineLocation {
	const { path, kind, label } = row;
	return kind === 'worktree' && repository !== undefined
		? { machine, path, kind, label, repository: repository.name, mainPath: repository.path }
		: { machine, path, kind, label };
}

/** Keeps the workspace folder URI's scheme and authority. */
function editorUriOf(folderUri: string, path: string): string {
	return vscode.Uri.parse(folderUri).with({ path: vscode.Uri.file(path).path }).toString();
}

function locationsOf(folders: readonly WorkspaceFolderInfo[], rows: LocationListResult['locations']): Location[] {
	const sources = new Map<LocationId, { row: LocationListResult['locations'][number]; folders: WorkspaceFolderInfo[] }>();
	const folderKeys = folders.map(folder => ({ folder, key: folderKeyOf(folder.path) }));
	for (const { folder } of folderKeys) {
		for (const row of rows) {
			if (row.source_folder === undefined || !isEqualPath(row.source_folder, folder.path)) {
				continue;
			}
			const previous = sources.get(row.location_id);
			if (!previous) {
				sources.set(row.location_id, { row, folders: [folder] });
			} else if (previous.folders.at(-1) !== folder) {
				previous.folders.push(folder);
			}
		}
	}
	return Array.from(sources.values(), ({ row, folders }): Location => {
		const opened = folderKeys.find(each => folders.includes(each.folder) && isEqualPath(row.path, each.key))?.folder;
		return {
			id: row.location_id, path: row.path, uri: opened?.uri ?? editorUriOf(folders[0].uri, row.path),
			environment: 'local', label: row.label, folders, kind: row.kind === 'folder' ? 'folder' : 'checkout',
			isMain: row.kind === 'main' || undefined, opened: opened !== undefined, git: row.kind === 'folder' ? 'none' : 'ok'
		};
	});
}
