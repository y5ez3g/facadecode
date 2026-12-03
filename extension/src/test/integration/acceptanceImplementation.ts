/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import type { Card } from '../../webview/protocol';
import { agentNumber } from './editors';

export { agentNumber };

/** Identify the serving implementation from the exact card the integration test exercised: every card is Facade Framework's. */
export function observeAcceptanceImplementation(context: Mocha.Context, card: Card): void {
	if (!process.env.FACADE_IT_EXPECT_TESTS) { return; }
	agentNumber(card);
	context.acceptanceImplementation = 'framework';
}
