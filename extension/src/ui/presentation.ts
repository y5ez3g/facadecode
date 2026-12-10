/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import { PROGRAM_ICON, robotOf } from '../base/robot';

/** Native agent presentation shared by pickers, terminal tabs and notifications (ISL-11). */
const LOGOS: { readonly [cli: string]: { readonly name: string; readonly light: string; readonly dark: string } } = {
	claude: { name: 'Claude Code', light: 'claude.svg', dark: 'claude.svg' },
	codex: { name: 'Codex', light: 'codex-light.svg', dark: 'codex-dark.svg' },
	agy: { name: 'Antigravity', light: 'antigravity.png', dark: 'antigravity.png' },
	muse: { name: 'Muse Code', light: 'muse.png', dark: 'muse.png' },
	opencode: { name: 'OpenCode', light: 'opencode-light.svg', dark: 'opencode-dark.svg' },
	pi: { name: 'Pi', light: 'pi.svg', dark: 'pi.svg' },
	devin: { name: 'Devin', light: 'devin-light.svg', dark: 'devin-dark.svg' },
	grok: { name: 'Grok Build', light: 'grok-light.svg', dark: 'grok-dark.svg' },
	'kiro-cli': { name: 'Kiro', light: 'kiro.svg', dark: 'kiro.svg' },
	qoder: { name: 'Qoder', light: 'qoder.svg', dark: 'qoder.svg' },
	omp: { name: 'Oh My Pi', light: 'omp.png', dark: 'omp.png' },
	copilot: { name: 'GitHub Copilot CLI', light: 'copilot-light.svg', dark: 'copilot-dark.svg' }
};

/**
 * Whether the editor is Devin (PICK-57), whose pickers leave an empty place where a row's icon is an image and show a row's
 * buttons only under the pointer: there a picker of agents or CLIs has no icons, and counts are words.
 */
export function inDevin(): boolean {
	return /^Devin\b/u.test(vscode.env.appName ?? '');
}

/** The name behind a built-in's logo, for searching rows that show only that logo (PICK-44). */
export function cliDisplayName(cli: string): string {
	return Object.hasOwn(LOGOS, cli) ? LOGOS[cli].name : cli;
}

/** Names an agent in a failure or notice, adding its reference when its name repeats (EXT-12). */
export function agentTarget(agent: { readonly name: string; readonly cli: string; readonly reference: string; readonly repeated: boolean }): string {
	const name = agent.name.trim();
	if (!name) {
		return cliDisplayName(agent.cli);
	}
	return agent.repeated ? `${name} · ${agent.reference}` : name;
}

/**
 * The icon `icon` as one there is (VIEW-16): itself, a built-in's logo or a robot; anything else - a CLI's name where no icon
 * is known for it - as a program's.
 */
function knownIcon(icon: string): string {
	return Object.hasOwn(LOGOS, icon) || robotOf(icon) ? icon : PROGRAM_ICON;
}

/**
 * An entry's icon in native pickers (TAB-1, VIEW-16): a built-in's logo, in each theme's variant where it has two, or
 * a robot's image - the same files as its card's. Terminal tabs use cliTerminalIcon.
 */
export function cliIcon(media: vscode.Uri, icon: string): vscode.IconPath {
	const known = knownIcon(icon);
	const logo = Object.hasOwn(LOGOS, known) ? LOGOS[known] : undefined;
	if (logo) {
		return { light: vscode.Uri.joinPath(media, 'agents', logo.light), dark: vscode.Uri.joinPath(media, 'agents', logo.dark) };
	}
	const robot = vscode.Uri.joinPath(media, 'agents', `robot-${robotOf(known)}.svg`);
	return { light: robot, dark: robot };
}

/**
 * An entry's icon on its terminal tab (TAB-13): a glyph Facade Extension contributes, which survives the native file-icon
 * theme rules that can hide a tab's image icon - a built-in's logo in the theme's text color, or a robot in its own colors.
 */
export function cliTerminalIcon(icon: string): vscode.ThemeIcon {
	const known = knownIcon(icon);
	return Object.hasOwn(LOGOS, known)
		? facadeIcon(`cli-${known}`, new vscode.ThemeColor('foreground'))
		: facadeIcon(`robot-${robotOf(known)}`);
}

/**
 * The icon `facade-<name>-2` Facade Extension contributes (DEV-4). Its icons and their fonts have names 0.1.5's did not: an
 * editor that updates the extension without reloading the window adds the new version's icons, then removes the old
 * version's by name, and keeps the font a path had, so an icon with the old name would not show until the window reloads.
 */
export function facadeIcon(name: string, color?: vscode.ThemeColor): vscode.ThemeIcon {
	return new vscode.ThemeIcon(`facade-${name}-2`, color);
}

/**
 * `text` as a picker's row or an input box's message shows it, word for word: the editor draws `$(name)` there as a theme icon, and a
 * name, path, branch or conversation title may hold it (VIEW-64). A title draws it as it is, and is given it as it is.
 */
export function plainText(text: string): string {
	return text.replace(/\$\(/g, '\\$(');
}

/** How many agents, in words, as Filter Agents and New Agent's Location say it alike (PICK-8). */
export function agentCountText(count: number): string {
	return count === 1 ? vscode.l10n.t("1 agent") : vscode.l10n.t("{0} agents", count);
}

/** The command that opens the editor's Settings at Facade Extension's section, as its gear and its items in New Agent say it (CMD-1). */
export function openSettingsLabel(): string {
	return vscode.l10n.t("Open Settings");
}

/** The link that opens facade.json, as Facade Extension's Settings section says it, and so the button of an error it holds (CMD-1). */
export function editSettingsFileLabel(): string {
	return vscode.l10n.t("Edit in facade.json");
}


/**
 * History-list age in the window's language (PICK-35). Unit thresholds, rounding and short phrases follow VS Code's
 * `fromNow` with `ago` enabled (Microsoft, MIT; ThirdPartyNotices.txt). No private editor API is imported.
 */
export function ago(time: number, now: number, language: string): string {
	// Preserve a source clock ahead of this window instead of inventing fresh activity.
	if (time > now) {
		return new Intl.DateTimeFormat(language, { dateStyle: 'medium', timeStyle: 'medium' }).format(time);
	}
	const seconds = Math.round((now - time) / 1_000);
	if (seconds < 30) {
		return vscode.l10n.t("just now");
	}
	if (seconds < 60) {
		return vscode.l10n.t("{0} seconds ago", seconds);
	}
	if (seconds < 3_600) {
		const minutes = Math.round(seconds / 60);
		return minutes === 1 ? vscode.l10n.t("{0} minute ago", minutes) : vscode.l10n.t("{0} minutes ago", minutes);
	}
	if (seconds < 86_400) {
		const hours = Math.round(seconds / 3_600);
		return hours === 1 ? vscode.l10n.t("{0} hour ago", hours) : vscode.l10n.t("{0} hours ago", hours);
	}
	if (seconds < 604_800) {
		const days = Math.round(seconds / 86_400);
		return days === 1 ? vscode.l10n.t("{0} day ago", days) : vscode.l10n.t("{0} days ago", days);
	}
	if (seconds < 2_592_000) {
		const weeks = Math.round(seconds / 604_800);
		return weeks === 1 ? vscode.l10n.t("{0} week ago", weeks) : vscode.l10n.t("{0} weeks ago", weeks);
	}
	if (seconds < 31_536_000) {
		const months = Math.round(seconds / 2_592_000);
		return months === 1 ? vscode.l10n.t("{0} month ago", months) : vscode.l10n.t("{0} months ago", months);
	}
	const years = Math.round(seconds / 31_536_000);
	return years === 1 ? vscode.l10n.t("{0} year ago", years) : vscode.l10n.t("{0} years ago", years);
}
