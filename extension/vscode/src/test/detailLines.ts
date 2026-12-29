/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import type { Card } from '../webview/protocol';

/**
 * What the host sends of who a card's agent is, as lines tests compare (VIEW-12, VIEW-33): `Agent: name · reference`, then its
 * session's title where the card has one, `Session: value`. The page adds when it started and, as its details open, where it works.
 */
export function linesOf(card: Pick<Card, 'name' | 'reference' | 'session'>): string[] {
	return [
		`Agent: ${[card.name, card.reference].filter(Boolean).join(' · ')}`,
		...card.session ? [`Session: ${card.session}`] : []
	];
}
