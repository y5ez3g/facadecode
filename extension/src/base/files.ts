/*---------------------------------------------------------------------------------------------
 *  Copyright (c) Microsoft Corporation. All rights reserved.
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as fs from 'fs';
import * as path from 'path';
import { sleepSync } from './async';
import { codeOf } from './errors';

/** How long each retry of a rename waits while another program holds the target open on Windows. */
const RENAME_RETRY_DELAYS_MS = [20, 40, 80, 160, 320];
/** The codes Windows fails a call on a file with while another program holds it open, or is deleting it. */
export const HELD_OPEN_CODES: ReadonlySet<string> = new Set(['EPERM', 'EACCES', 'EBUSY']);

/** Whether the file system names one file or folder by both paths: case is ignored on Windows and macOS. */
export function isEqualPath(a: string, b: string): boolean {
	return normalized(a) === normalized(b);
}

/** Whether `a` and `b` are one folder: as written, in the platform's letter case, or as they really are, links resolved. */
export function isSameFolder(a: string, b: string): boolean {
	return isEqualPath(a, b) || isEqualPath(realFolderOf(a), realFolderOf(b));
}

/** Whether `inner` is below the folder `outer`, not `outer` itself: case is ignored on Windows and macOS. */
export function isInsideFolder(inner: string, outer: string): boolean {
	const relative = path.relative(normalized(outer), normalized(inner));
	return !!relative && relative !== '..' && !relative.startsWith(`..${path.sep}`) && !path.isAbsolute(relative);
}

/** A path as the file system compares it: absolute, and in lower case where case is ignored. */
function normalized(value: string): string {
	const resolved = path.resolve(value);
	return process.platform === 'win32' || process.platform === 'darwin' ? resolved.toLowerCase() : resolved;
}

/**
 * A folder's real path, links resolved and in its real case, for a folder that is not there too: the nearest folder above it that is,
 * resolved, and the rest as written - a worktree deleted, or not made yet, is where its parent's real path puts it.
 */
export function realFolderOf(folder: string): string {
	const absolute = path.resolve(folder);
	let rest = '';
	for (let at = absolute; ; at = path.dirname(at)) {
		try {
			return path.join(fs.realpathSync.native(at), rest);
		} catch {
			if (path.dirname(at) === at) {
				return absolute;
			}
			rest = path.join(path.basename(at), rest);
		}
	}
}

/** What a folder is compared by: its real path, as `realFolderOf` finds it, in lower case where the file system ignores case. */
export function folderKeyOf(folder: string): string {
	return normalized(realFolderOf(folder));
}

/**
 * Replaces the content of `file` in one step: the content is written whole and flushed to a sibling
 * file, which is then renamed over it, so a reader sees either the old content or the new one. A link is
 * followed - what it points to is replaced, and it stays a link. The file keeps its permissions; a new one
 * has `newFileMode` - readable by the user only unless given - less what the umask takes away. Nothing is left beside it when replacing fails.
 * Content given as bytes is written as they are: a file put back as it was is put back byte for byte, whatever its encoding (X-62).
 */
export function replaceFile(file: string, content: string | Uint8Array, newFileMode = 0o600): void {
	let target = file;
	try {
		target = fs.realpathSync.native(file);
	} catch {
		// A new file, or a link to none.
	}
	const folder = path.dirname(target);
	fs.mkdirSync(folder, { recursive: true });
	let mode = newFileMode;
	try {
		mode = fs.statSync(target).mode & 0o777;
	} catch {
		// A new file.
	}
	const next = path.join(folder, `.${path.basename(target)}.${process.pid}-${Date.now().toString(36)}.next`);
	const fd = fs.openSync(next, 'wx', mode);
	try {
		try {
			fs.writeFileSync(fd, content);
			fs.fsyncSync(fd);
		} finally {
			fs.closeSync(fd);
		}
	} catch (err) {
		fs.rmSync(next, { force: true });
		throw err;
	}
	for (let retry = 0; ; retry++) {
		try {
			fs.renameSync(next, target);
			return;
		} catch (err) {
			if (retry >= RENAME_RETRY_DELAYS_MS.length || !HELD_OPEN_CODES.has(codeOf(err) ?? '')) {
				fs.rmSync(next, { force: true });
				throw err;
			}
			sleepSync(RENAME_RETRY_DELAYS_MS[retry]);
		}
	}
}
