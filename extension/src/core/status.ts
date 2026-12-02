/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import type { RunFacts } from './ports';

/** A card's state as its accessible label says it (PANEL-1.4, RULES-3.2): Facade Framework's, Done's editor layer and reachability added. */
export type CardState = 'starting' | 'working' | 'attention' | 'error' | 'done' | 'idle' | 'unknown' | 'reconnecting';

/**
 * A run's state (PANEL-1.4): an error first, then an unreachable machine, then Facade Framework's own state, `done` where either
 * decider says so - Facade Framework's `just_done`, or `editorDone`, the editor's layer. Nothing Facade Framework does not report.
 */
export function cardStateOf(facts: RunFacts, editorDone: boolean): CardState {
	const state = facts.framework?.state ?? 'unknown';
	if (state === 'error' || facts.error) { return 'error'; }
	if (facts.disconnected) { return 'reconnecting'; }
	switch (state) {
		case 'starting': return 'starting';
		case 'working': return 'working';
		case 'waiting_for_you': return 'attention';
		case 'just_done': return 'done';
		case 'idle': return editorDone ? 'done' : 'idle';
		default: return 'unknown';
	}
}

/** The dot of a state (PANEL-1.4): green while it starts or works, steady yellow while it requires attention, red for an error. */
export function dotOf(state: CardState): 'working' | 'attention' | 'error' | 'none' {
	return state === 'starting' || state === 'working' ? 'working' : state === 'attention' ? 'attention' : state === 'error' ? 'error' : 'none';
}
