/*---------------------------------------------------------------------------------------------
 *  Copyright (c) Microsoft Corporation. All rights reserved.
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

/**
 * JSON as a program's settings file has it - comments and trailing commas allowed - read with where each of
 * its parts is, so that what Facade Extension adds to it goes in as an edit of the text: the rest of the file, its
 * comments, a number too large for JavaScript, a key written twice and its layout, stays as it was (X-48).
 */

/** Where a part of a JSON text is: from `start` up to `end`, not included. */
interface Place {
	readonly start: number;
	readonly end: number;
}

export interface JsonObjectNode extends Place {
	readonly kind: 'object';
	/** In the order written, a key written twice twice: the last is the one a reader takes. */
	readonly members: readonly JsonMember[];
}

export interface JsonMember {
	readonly key: string;
	readonly keyStart: number;
	readonly keyEnd: number;
	readonly value: JsonNode;
}

export interface JsonArrayNode extends Place {
	readonly kind: 'array';
	readonly items: readonly JsonNode[];
}

export interface JsonScalarNode extends Place {
	readonly kind: 'scalar';
	readonly value: string | number | boolean | null;
}

/** A JSON value as it is written in a text, with where each of its parts is. */
export type JsonNode = JsonObjectNode | JsonArrayNode | JsonScalarNode;

const BYTE_ORDER_MARK = 0xfeff;

/** The longest number text read: longer is no number a settings file has. */
const NUMBER_TEXT_MAX = 512;

/** Reads a JSON text, comments and trailing commas allowed, and a byte order mark; throws a `SyntaxError` for anything else. */
export function parseJsonc(text: string): JsonNode {
	let at = text.charCodeAt(0) === BYTE_ORDER_MARK ? 1 : 0;
	const fail = (what: string): never => {
		throw new SyntaxError(`Expected ${what} at offset ${at}`);
	};
	const blank = () => {
		for (; ;) {
			const char = text[at];
			if (char === ' ' || char === '\t' || char === '\n' || char === '\r') {
				at++;
			} else if (text.startsWith('//', at)) {
				const end = text.indexOf('\n', at);
				at = end < 0 ? text.length : end;
			} else if (text.startsWith('/*', at)) {
				const end = text.indexOf('*/', at + 2);
				if (end < 0) {
					fail('the end of a comment');
				}
				at = end + 2;
			} else {
				return;
			}
		}
	};
	const string = (): string => {
		const start = at;
		for (at++; at < text.length; at++) {
			const char = text[at];
			if (char === '\\') {
				at++;
			} else if (char === '"') {
				at++;
				return JSON.parse(text.slice(start, at));
			}
		}
		return fail('the end of a string');
	};
	const value = (): JsonNode => {
		blank();
		const start = at;
		const char = text[at];
		if (char === '{') {
			at++;
			const members: JsonMember[] = [];
			for (; ;) {
				blank();
				if (text[at] === '}') {
					at++;
					return { kind: 'object', start, end: at, members };
				}
				if (text[at] !== '"') {
					fail('a key');
				}
				const keyStart = at;
				const key = string();
				const keyEnd = at;
				blank();
				if (text[at] !== ':') {
					fail('a colon');
				}
				at++;
				members.push({ key, keyStart, keyEnd, value: value() });
				blank();
				if (text[at] === ',') {
					at++;
				} else if (text[at] !== '}') {
					fail('a comma or the end of an object');
				}
			}
		}
		if (char === '[') {
			at++;
			const items: JsonNode[] = [];
			for (; ;) {
				blank();
				if (text[at] === ']') {
					at++;
					return { kind: 'array', start, end: at, items };
				}
				items.push(value());
				blank();
				if (text[at] === ',') {
					at++;
				} else if (text[at] !== ']') {
					fail('a comma or the end of an array');
				}
			}
		}
		if (char === '"') {
			const read = string();
			return { kind: 'scalar', start, end: at, value: read };
		}
		const literal = /^(?:true|false|null|-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?)/.exec(text.slice(at, at + NUMBER_TEXT_MAX));
		if (!literal) {
			return fail('a value');
		}
		at += literal[0].length;
		return { kind: 'scalar', start, end: at, value: JSON.parse(literal[0]) };
	};
	const root = value();
	blank();
	if (at < text.length) {
		fail('the end of the text');
	}
	return root;
}
