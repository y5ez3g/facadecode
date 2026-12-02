/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as vscode from 'vscode';
import { PROGRAM_ICON, robotOf } from '../base/robot';

/** Native agent presentation shared by pickers, terminal tabs and notifications (ARCHITECTURE-1.3). */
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

/** The name behind a built-in's logo, for searching rows that show only that logo (LIFECYCLE-2.3). */
export function cliDisplayName(cli: string): string {
	return Object.hasOwn(LOGOS, cli) ? LOGOS[cli].name : cli;
}

/** Names an agent in a failure or notice, adding its reference when its name repeats (UX-1.3). */
export function agentTarget(agent: { readonly name: string; readonly cli: string; readonly reference: string; readonly repeated: boolean }): string {
	const name = agent.name.trim();
	if (!name) {
		return cliDisplayName(agent.cli);
	}
	return agent.repeated ? `${name} · ${agent.reference}` : name;
}

/**
 * The icon `icon` as one there is (CONFIGURATION-2.4): itself, a built-in's logo or a robot; anything else - a CLI's name where no icon
 * is known for it - as a program's.
 */
function knownIcon(icon: string): string {
	return Object.hasOwn(LOGOS, icon) || robotOf(icon) ? icon : PROGRAM_ICON;
}

/**
 * An entry's icon in native pickers (LIFECYCLE-2.2, CONFIGURATION-2.4): a built-in's logo, in each theme's variant where it has two, or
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
 * An entry's icon on its terminal tab (LIFECYCLE-2.2, CONFIGURATION-2.4): a glyph Facade Extension contributes, which survives the native file-icon
 * theme rules that can hide a tab's image icon - a built-in's logo in the theme's text color, or a robot in its own colors.
 */
export function cliTerminalIcon(icon: string): vscode.ThemeIcon {
	const known = knownIcon(icon);
	return Object.hasOwn(LOGOS, known)
		? new vscode.ThemeIcon(`facade-cli-${known}`, new vscode.ThemeColor('foreground'))
		: new vscode.ThemeIcon(`facade-robot-${robotOf(known)}`);
}

/**
 * `text` as a picker's row or an input box's message shows it, word for word: the editor draws `$(name)` there as a theme icon, and a
 * name, path, branch or conversation title may hold it (PANEL-3.2). A title draws it as it is, and is given it as it is.
 */
export function plainText(text: string): string {
	return text.replace(/\$\(/g, '\\$(');
}

/** How many agents, in words, as Filter Agents and New Agent's Location say it alike (PANEL-2.3, LIFECYCLE-1.3). */
export function agentCountText(count: number): string {
	return count === 1 ? vscode.l10n.t("1 agent") : vscode.l10n.t("{0} agents", count);
}

/** The command that opens the editor's Settings at Facade Extension's section, as its gear and its items in New Agent say it (UX-1.3). */
export function openSettingsLabel(): string {
	return vscode.l10n.t("Open Settings");
}

/** The link that opens facade.json, as Facade Extension's Settings section says it, and so the button of an error it holds (UX-1.3). */
export function editSettingsFileLabel(): string {
	return vscode.l10n.t("Edit in facade.json");
}


/**
 * History-list age in the window's language (UX-2.4). Unit thresholds, rounding and short phrases follow VS Code's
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
		return vscode.l10n.t("{0} secs ago", seconds);
	}
	if (seconds < 3_600) {
		const minutes = Math.round(seconds / 60);
		return minutes === 1 ? vscode.l10n.t("{0} min ago", minutes) : vscode.l10n.t("{0} mins ago", minutes);
	}
	if (seconds < 86_400) {
		const hours = Math.round(seconds / 3_600);
		return hours === 1 ? vscode.l10n.t("{0} hr ago", hours) : vscode.l10n.t("{0} hrs ago", hours);
	}
	if (seconds < 604_800) {
		const days = Math.round(seconds / 86_400);
		return days === 1 ? vscode.l10n.t("{0} day ago", days) : vscode.l10n.t("{0} days ago", days);
	}
	if (seconds < 2_592_000) {
		const weeks = Math.round(seconds / 604_800);
		return weeks === 1 ? vscode.l10n.t("{0} wk ago", weeks) : vscode.l10n.t("{0} wks ago", weeks);
	}
	if (seconds < 31_536_000) {
		const months = Math.round(seconds / 2_592_000);
		return months === 1 ? vscode.l10n.t("{0} mo ago", months) : vscode.l10n.t("{0} mos ago", months);
	}
	const years = Math.round(seconds / 31_536_000);
	return years === 1 ? vscode.l10n.t("{0} yr ago", years) : vscode.l10n.t("{0} yrs ago", years);
}
