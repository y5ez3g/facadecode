/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

/** Built-in test inputs in catalog order, with the setting the released build reads. */
export const BUILT_INS: readonly { readonly id: string; readonly segment: string }[] = [
	{ id: 'claude', segment: 'claude' },
	{ id: 'codex', segment: 'codex' },
	{ id: 'agy', segment: 'antigravity' },
	{ id: 'muse', segment: 'muse' },
	{ id: 'opencode', segment: 'opencode' },
	{ id: 'pi', segment: 'pi' }
];
