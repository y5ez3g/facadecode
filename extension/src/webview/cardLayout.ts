/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// The first line's measured name (VIEW-14). The full name stays in the card's state, its details and its accessible label.

const graphemes = new Intl.Segmenter(undefined, { granularity: 'grapheme' });

/**
 * Where text is measured as the page draws it - its fonts and their fallbacks, which a canvas can choose otherwise for CJK text, so
 * that a label's width is the width of what it shows (VIEW-14). Hidden, out of the layout of the list, and read for a text only once.
 */
const probe = document.createElement('span');
probe.style.cssText = 'position:absolute;left:0;top:0;white-space:pre';
// In a box of no size, so that a long text measured never widens what the page scrolls
const probeBox = document.createElement('div');
probeBox.setAttribute('aria-hidden', 'true');
probeBox.style.cssText = 'position:fixed;left:0;top:0;width:0;height:0;overflow:hidden;visibility:hidden;pointer-events:none';
probeBox.append(probe);
const measured = new Map<string, number>();
/** Enough for the labels of a few hundred cards; past it the widths are measured anew. */
const MOST_MEASURED = 4_000;

/** Whole-pixel text widths in the font the label draws. */
function measureIn(element: HTMLElement): (text: string) => number {
	const style = getComputedStyle(element);
	const font = style.font;
	const spacing = style.letterSpacing;
	return text => {
		const key = `${font}\n${spacing}\n${text}`;
		let width = measured.get(key);
		if (width === undefined) {
			if (!probeBox.isConnected) {
				document.body.append(probeBox);
			}
			probe.style.font = font;
			probe.style.letterSpacing = spacing;
			probe.textContent = text;
			width = probe.getBoundingClientRect().width;
			// A page not laid out - its view hidden - measures nothing: such a width is not kept
			if (width > 0 || !text) {
				if (measured.size >= MOST_MEASURED) {
					measured.clear();
				}
				measured.set(key, width);
			}
		}
		return Math.ceil(width);
	};
}

/** Whole graphemes from the start and an ellipsis, as many as fit; nothing where not even the ellipsis does (VIEW-14). */
function end(text: string, width: number, measure: (text: string) => number): string {
	if (measure(text) <= width) {
		return text;
	}
	const parts = [...graphemes.segment(text)].map(each => each.segment);
	const cut = (count: number) => `${parts.slice(0, count).join('').trimEnd()}…`;
	if (measure(cut(0)) > width) {
		return '';
	}
	let low = 0;
	let high = parts.length - 1;
	while (low < high) {
		const count = Math.ceil((low + high) / 2);
		if (measure(cut(count)) <= width) {
			low = count;
		} else {
			high = count - 1;
		}
	}
	return cut(low);
}

/**
 * VIEW-11, VIEW-14: reserve the marker before fitting the name. The Session limit is a maximum, so a short name
 * leaves the rest of the row to the summary. Always fit the original text, including after a resize or a change of ID.
 */
export function fitCardTop(top: HTMLElement, name: HTMLElement, fullName: string, session = false): void {
	const line = getComputedStyle(top);
	const width = session
		? top.parentElement!.getBoundingClientRect().width * Number(line.getPropertyValue('--facade-name-share'))
		: top.clientWidth;
	if (!width) {
		if (!name.textContent) { name.textContent = fullName; }
		return;
	}
	// Contact reserves its hover buttons with padding. Session's menu takes space only from the summary.
	const room = Math.floor(width - parseFloat(line.paddingLeft) - parseFloat(line.paddingRight));
	const marker = top.querySelector<HTMLElement>(':scope > .short-id');
	const reserved = marker ? measureIn(marker)(marker.textContent ?? '') + parseFloat(line.columnGap) : 0;
	const measure = measureIn(name);
	const fitted = end(fullName.replace(/\s+/g, ' '), Math.max(0, room - reserved), measure);
	name.hidden = !fitted;
	name.style.width = `${measure(fitted)}px`;
	if (name.textContent !== fitted) {
		name.textContent = fitted;
	}
}
