/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import type { Location } from '../ports';

/**
 * A location's kind as its icon says it (PANEL-1.5, WORKTREES-1.2): a checkout's root is a main checkout or a worktree; a folder - one
 * opened inside a checkout among them - is a folder. Resolve a Resume cwd to its anchor first.
 */
export function placeKindOf(location: Pick<Location, 'kind' | 'isMain' | 'subfolder'> | undefined): 'folder' | 'repo' | 'worktree' {
	return location?.kind !== 'checkout' || location.subfolder ? 'folder' : location.isMain ? 'repo' : 'worktree';
}
