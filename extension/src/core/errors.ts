/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import type { FacadeReason } from './ports';

/** The error codes of every Facade Extension failure, an agent's tool result among them. */
export type ErrorCode = 'INVALID' | 'NOT_FOUND' | 'REFUSED' | 'UNAVAILABLE' | 'FAILED';

/**
 * A failure with its code, its machine reason and an English message for agents and logs; `said`, where given, is what the
 * UI words in the person's language in place of that message (EXT-13).
 */
export class FacadeError extends Error {
	constructor(readonly code: ErrorCode, readonly reason: string, message: string, readonly said?: FacadeReason) {
		super(message);
	}
}

export function invalid(reason: string, message: string, said?: FacadeReason): FacadeError {
	return new FacadeError('INVALID', reason, message, said);
}
