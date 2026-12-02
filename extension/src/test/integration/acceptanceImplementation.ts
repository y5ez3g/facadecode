/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import type { Card } from '../../webview/protocol';

/** A card's agent ID, `aN`, from its run ID `machine/aN` (PANEL-3.1). */
const idOf = (card: { readonly runId: string }) => card.runId.slice(card.runId.lastIndexOf('/') + 1);

/** Identify the serving implementation from the exact card the integration test exercised. */
export function observeAcceptanceImplementation(context: Mocha.Context, card: Card): void {
	if (!process.env.FACADE_IT_EXPECT_TESTS) { return; }
	if (card.runId.includes('/')) {
		assert.match(idOf(card), /^a\d+$/u);
		context.acceptanceImplementation = 'framework';
	} else {
		assert.match(idOf(card), /^#a\d+$/u);
		context.acceptanceImplementation = 'legacy';
	}
}
