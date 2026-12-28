/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import { spawnSync } from 'child_process';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';

// Tests compile to build/out/test (or another build/<dir>/test); the repository is three levels up.
const ROOT = path.join(__dirname, '..', '..', '..');
const SCRIPT = path.join(ROOT, 'scripts', 'l10n.mjs');

/** The translated languages of DEV-18. */
const LOCALES = ['zh-cn', 'zh-tw', 'pt-br', 'es', 'ru', 'de', 'ja', 'fr', 'ko', 'tr', 'pl'] as const;

function run(command: 'check' | 'export', root?: string): { readonly status: number | null; readonly output: string } {
	const result = spawnSync(process.execPath, [SCRIPT, command, ...root ? ['--root', root] : []], { cwd: ROOT, encoding: 'utf8' });
	return { status: result.status, output: `${result.stdout}${result.stderr}` };
}

type Json = Record<string, unknown>;

const readJson = (file: string): Json => JSON.parse(fs.readFileSync(file, 'utf8')) as Json;

const textOf = (value: unknown): string => typeof value === 'string' ? value : String((value as { message?: unknown }).message);

interface Text { readonly id: string; readonly english: string; readonly text: string; readonly file: string }

/** All text a person reads, including the editor's completion and validation help for facade.json. */
function textsOf(locale: string): Text[] {
	const english = readJson(path.join(ROOT, '..', 'l10n', 'bundle.l10n.json'));
	const englishNls = readJson(path.join(ROOT, '..', 'l10n', 'package.nls.json'));
	const bundle = readJson(path.join(ROOT, '..', 'l10n', `bundle.l10n.${locale}.json`));
	const nls = readJson(path.join(ROOT, '..', 'l10n', `package.nls.${locale}.json`));
	const settings = readJson(path.join(ROOT, '..', 'l10n', `settings.${locale}.json`));
	return [
		...Object.entries(settings).map(([key, text]) => ({ id: key, english: key, text: textOf(text), file: `settings.${locale}.json` })),
		...Object.entries(bundle).map(([key, text]) => ({ id: key, english: textOf(english[key] ?? key), text: textOf(text), file: `bundle.l10n.${locale}.json` })),
		...Object.entries(nls).map(([key, text]) => ({ id: key, english: textOf(englishNls[key] ?? key), text: textOf(text), file: `package.nls.${locale}.json` }))
	];
}

const shown = ({ file, english, text }: Text): string => `${file}: ${JSON.stringify(english)} -> ${JSON.stringify(text)}`;

/** What is kept as written in every language - `code`, setting and tool IDs, file and Git names - removed before words are compared. */
const IDS = /`[^`]*`|\b[\w-]+(?:\.[\w-]+)+\b|\.worktreeinclude|\.facade\/worktrees\.json|git worktree(?: [a-z]+)?|\b[a-z]+_worktrees?\b/g;
const words = (text: string): string => text.replace(IDS, ' ');

suite('Localization: every text in every language (DEV-18)', () => {

	test('the repository passes `node scripts/l10n.mjs check`: keys, placeholders and manifest strings complete in all languages', () => {
		const { status, output } = run('check');
		assert.strictEqual(status, 0, output);
	});

	test('no runtime text holds a placeholder inside other braces, which VS Code leaves unfilled: `${env:{1}}` shows as written', () => {
		// VS Code fills `{name}` with /{([^}]+)}/g, so `{env:{1}` is read as one placeholder and the `{1}` inside it never filled
		const nested = /\{[^{}]*\{\d+\}/;
		for (const file of ['bundle.l10n.json', ...LOCALES.map(locale => `bundle.l10n.${locale}.json`)]) {
			const bundle = readJson(path.join(ROOT, '..', 'l10n', file)) as { readonly [key: string]: unknown };
			const texts = Object.entries(bundle).flatMap(([key, value]) => [key, typeof value === 'string' ? value : JSON.stringify(value)]);
			assert.deepStrictEqual(texts.filter(text => nested.test(text)), [], file);
		}
	});

	test('VIEW-25: the card\'s renamed words are in every bundle under their new English texts, and no bundle keeps an old one', () => {
		const renamed: readonly (readonly [old: string, now: string])[] = [
			['Needs permission', 'Action required: Check the terminal'],
			['Permission needed', 'Action required: Check the terminal'],
			['Approval required', 'Action required: Check the terminal'],
			['Approval required: {0}', 'Action required: {0}'],
			['Needs sign-in', 'Action required: Check the terminal'],
			['Sign-in needed', 'Action required: Check the terminal'],
			['Needs an answer', 'Action required: Check the terminal'],
			['Answer needed', 'Action required: Check the terminal'],
			['Input required', 'Action required: Check the terminal'],
			['Input required: {0}', 'Action required: {0}'],
			['Action required: check terminal', 'Action required: Check the terminal'],
			['Needs attention', 'Action required'],
			['Attention needed', 'Action required'],
			['Waiting for you', 'Action required'],
			['Waiting for you: {0}', 'Action required: {0}'],
			['{0} requires approval', '{0} requires attention'],
			['{0} requires input', '{0} requires attention'],
			['{0} requires sign-in', '{0} requires attention'],
			['{0}: Facade tools unavailable', '{0} encountered an error'],
			['Exited with code {0}', 'exit code {0}'],
			['Process exited · code {0}', 'exit code {0}'],
			['Terminated by signal {0}', 'stopped by signal {0}'],
			['Process terminated · {0}', 'stopped by signal {0}'],
			['Could not confirm that it stopped', 'Facade Code could not confirm whether {0} stopped. Check whether the agent is still running before trying again.'],
			['Stop unconfirmed · check process', 'Facade Code could not confirm whether {0} stopped. Check whether the agent is still running before trying again.'],
			['Collaboration off · replace .cmd with CLI in facade.json', 'Error: Facade tools unavailable'],
			['Facade Framework tools unavailable · replace .cmd with CLI in facade.json', 'Error: Facade tools unavailable'],
			['Collaboration stopped · end and resume', 'Error: Facade tools disconnected'],
			['Facade Framework tools disconnected', 'Error: Facade tools disconnected'],
			['Facade tools disconnected', 'Error: Facade tools disconnected'],
			['Collaboration off · move or rename {0}', 'Error: Facade tools unavailable'],
			['Facade Framework tools unavailable · move or rename {0}', 'Error: Facade tools unavailable'],
			['Collaboration off · {0} unreadable', 'Error: Facade tools unavailable'],
			['Facade Framework tools unavailable · {0} unreadable', 'Error: Facade tools unavailable'],
			['Collaboration off · file creation failed', 'Error: Facade tools unavailable'],
			['Facade Framework tools unavailable · file creation failed', 'Error: Facade tools unavailable'],
			['Facade tools unavailable', 'Error: Facade tools unavailable'],
			['Your last input: {0}', 'Last input: {0}'],
			['Status unavailable · check terminal', 'Status unavailable: Check the terminal'],
			['State unavailable · check terminal', 'Status unavailable: Check the terminal'],
			['No initial status · check terminal', 'Error: Startup timed out'],
			['No initial state · check terminal', 'Error: Startup timed out'],
			['Startup timed out: check terminal', 'Error: Startup timed out'],
			['Error · {0}', 'Error: {0}']
		];
		const wrong: string[] = [];
		for (const locale of ['', ...LOCALES]) {
			const name = locale ? `bundle.l10n.${locale}.json` : 'bundle.l10n.json';
			const bundle = readJson(path.join(ROOT, '..', 'l10n', name));
			for (const [old, now] of renamed) {
				if (!Object.hasOwn(bundle, now)) {
					wrong.push(`${name}: missing ${JSON.stringify(now)}`);
				}
				if (Object.hasOwn(bundle, old)) {
					wrong.push(`${name}: still has ${JSON.stringify(old)}`);
				}
			}
		}
		assert.deepStrictEqual(wrong, []);
	});

	test('Resume and Pin use the same session terminology in each language', () => {
		const sessionWords = {
			'zh-cn': /会话/, 'zh-tw': /工作階段/, 'pt-br': /sess(?:ão|ões)/i, es: /sesi(?:ó|o)n(?:es)?/i,
			ru: /сеанс/i, de: /Sitzung/, ja: /セッション/, fr: /session/i, ko: /세션/, tr: /oturum/i, pl: /sesj/i,
		};
		const ids = new Set([
			'Saved CLI Sessions',
			'No agents or saved sessions are available to resume. Use New Agent to start one.',
			'no saved session was found',
			'Facade Code unpinned {0} because its saved session is no longer available. Start a new agent.',
		]);
		for (const locale of LOCALES) {
			const texts = textsOf(locale).filter(each => ids.has(each.id));
			assert.strictEqual(texts.length, ids.size, locale);
			for (const each of texts) {
				assert.match(each.text, sessionWords[locale], shown(each));
			}
		}
	});

	suite('the checker finds each problem it owns', () => {
		let workspace: string;
		let root: string;
		const write = (file: string, content: unknown): void => {
			fs.mkdirSync(path.dirname(path.join(root, file)), { recursive: true });
			fs.writeFileSync(path.join(root, file), typeof content === 'string' ? content : `${JSON.stringify(content, undefined, '\t')}\n`);
		};
		const CODE = 'import * as vscode from \'vscode\';\nvscode.l10n.t("Hello {0}", name);\nvscode.l10n.t({ message: "Bye", comment: ["a farewell"] });\n';

		setup(() => {
			workspace = fs.mkdtempSync(path.join(os.tmpdir(), 'facade-l10n-'));
			root = path.join(workspace, 'vscode');
			write('src/a.ts', CODE);
			write('src/test/b.ts', 'import * as vscode from \'vscode\';\nvscode.l10n.t("Only a test says this");\n');
			write('package.json', { displayName: '%displayName%', contributes: { commands: [{ command: 'x', title: '%command.x%' }], jsonValidation: [{ url: './media/settings.schema.json' }] } });
			write('media/settings.schema.json', { title: 'Settings', markdownEnumDescriptions: ['Use `foo`'], defaultSnippets: [{ label: 'Example', body: { title: 'Keep' } }] });
			write('../l10n/bundle.l10n.json', { 'Hello {0}': 'Hello {0}', 'Bye/a farewell': { message: 'Bye', comment: ['a farewell'] } });
			write('../l10n/package.nls.json', { displayName: 'Facade Extension', 'command.x': 'Do X' });
			for (const locale of LOCALES) {
				write(`../l10n/bundle.l10n.${locale}.json`, { 'Hello {0}': `[${locale}] {0}`, 'Bye/a farewell': `[${locale}] bye` });
				write(`../l10n/package.nls.${locale}.json`, { displayName: 'Facade Extension', 'command.x': `[${locale}] X` });
				write(`../l10n/settings.${locale}.json`, { Settings: 'Options', 'Use `foo`': 'Use this `foo`', Example: 'Demo' });
			}
		});

		teardown(() => fs.rmSync(workspace, { recursive: true, force: true }));

		test('CMD-14: settings help covers enum text and snippet labels while preserving code and ignoring snippet bodies', () => {
			fails('../l10n/settings.fr.json', json => { json['Use `foo`'] = 'Utiliser `bar`'; }, 'changes the code spans');
			fails('../l10n/settings.de.json', json => { delete json.Example; }, 'missing settings text "Example"');
		});

		/** Applies one change to the clean fixture and expects the check to fail naming `expected`. */
		function fails(file: string, change: (json: Json) => void, expected: string): void {
			const json = readJson(path.join(root, file));
			change(json);
			write(file, json);
			const { status, output } = run('check', root);
			assert.strictEqual(status, 1, output);
			assert.ok(output.includes(expected), `expected ${JSON.stringify(expected)} in:\n${output}`);
		}

		test('a clean fixture passes, a text said only in src/test is not required, and the object form keeps its comment', () => {
			const { status, output } = run('check', root);
			assert.strictEqual(status, 0, output);
		});

		test('an English bundle a Windows checkout holds with CRLF line endings (Git\'s core.autocrlf) is laid out as export writes it', () => {
			const bundle = path.join(workspace, 'l10n', 'bundle.l10n.json');
			fs.writeFileSync(bundle, fs.readFileSync(bundle, 'utf8').replace(/\n/g, '\r\n'));
			const { status, output } = run('check', root);
			assert.strictEqual(status, 0, output);
		});

		test('a translated bundle missing a text, or keeping an obsolete one', () => {
			fails('../l10n/bundle.l10n.de.json', json => delete json['Hello {0}'], 'bundle.l10n.de.json: missing text "Hello {0}"');
			fails('../l10n/bundle.l10n.fr.json', json => json['Gone'] = 'Parti', 'bundle.l10n.fr.json: obsolete text "Gone"');
			fails('../l10n/bundle.l10n.zh-cn.json', json => json['Hello {0}'] = ' ', 'bundle.l10n.zh-cn.json: "Hello {0}" has no translation');
		});

		test('a translation whose placeholders differ from its English', () => {
			fails('../l10n/bundle.l10n.ja.json', json => json['Hello {0}'] = 'こんにちは {1}', 'bundle.l10n.ja.json: "Hello {0}" has placeholders {1}, the English {0}');
			fails('../l10n/bundle.l10n.ko.json', json => json['Hello {0}'] = '안녕하세요', 'has placeholders none, the English {0}');
		});

		test('a translated package.nls with other keys than the English, or other `code` spans', () => {
			fails('../l10n/package.nls.ko.json', json => delete json['command.x'], 'package.nls.ko.json: missing key "command.x"');
			fails('../l10n/package.nls.tr.json', json => json['command.old'] = 'Eski', 'package.nls.tr.json: obsolete key "command.old"');
			fails('../l10n/package.nls.json', json => json['command.x'] = 'Do `x`', 'package.nls.pl.json: "command.x" changes the `code` spans');
		});

		test('a %key% the manifest uses that package.nls.json lacks, and a key it never uses', () => {
			fails('package.json', json => (json.contributes as { commands: Json[] }).commands.push({ command: 'y', title: '%command.y%' }), 'package.nls.json: missing "command.y", which package.json uses as %command.y%');
			fails('../l10n/package.nls.json', json => json['command.unused'] = 'Unused', 'package.nls.json: "command.unused" is not used by package.json');
		});

		test('an English bundle unlike what export writes, which export then fixes', () => {
			write('src/a.ts', `${CODE}vscode.l10n.t('New text');\n`);
			let { status, output } = run('check', root);
			assert.strictEqual(status, 1, output);
			assert.ok(output.includes('bundle.l10n.json: missing "New text" (src/a.ts:4:1)'), output);
			({ status, output } = run('export', root));
			assert.strictEqual(status, 0, output);
			({ status, output } = run('check', root));
			assert.ok(!output.includes('bundle.l10n.json:') && output.includes('bundle.l10n.es.json: missing text "New text"'), output);
			fails('../l10n/bundle.l10n.json', json => json['Hello {0}'] = 'Hi {0}', 'bundle.l10n.json: "Hello {0}" is not its English text');
		});

		test('a message the code computes, which neither check nor export can read', () => {
			write('src/a.ts', `${CODE}vscode.l10n.t(message);\nconst t = vscode.l10n.t;\n`);
			const checked = run('check', root);
			assert.strictEqual(checked.status, 1, checked.output);
			assert.ok(checked.output.includes('src/a.ts:4:1: the message is not a string literal but an expression (Identifier): vscode.l10n.t(message)'), checked.output);
			assert.ok(checked.output.includes('src/a.ts:5:11: vscode.l10n.t is used other than by calling it directly'), checked.output);
			const exported = run('export', root);
			assert.strictEqual(exported.status, 1, exported.output);
		});
	});
});

/** Names no language translates (DEV-20), and the built-in CLIs' product names. */
const NAMES = ['Facade Code', 'Facade Framework', 'Facade Extension', 'CLI', 'YOLO', 'Claude Code', 'Codex', 'Antigravity', 'Muse Code', 'OpenCode', 'Pi', 'Kimi Code'];

/**
 * Whether `text` says `name` as a word of its own: `Pi`, never the start of `Pick`. Only Latin letters and digits join a name, as a
 * Korean particle or a CJK character follows one directly: `Codex를`.
 */
const says = (text: string, name: string): boolean => new RegExp(`(?<![A-Za-z0-9])${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}(?![A-Za-z0-9])`).test(text);

/**
 * Each language's word for a Git worktree - Microsoft's, which the Git extension's commands use - and for a working location,
 * which may be a plain folder (DEV-18); each as its forms are found in a text. `not` is what a text of that language must
 * never say for either.
 */
const TERMS: { readonly [locale in typeof LOCALES[number]]: { readonly worktree: RegExp; readonly location: RegExp; readonly not: RegExp } } = {
	'zh-cn': { worktree: /工作树/, location: /工作位置/, not: /worktree|工作樹/i },
	'zh-tw': { worktree: /工作樹/, location: /工作位置/, not: /worktree|工作树/i },
	'pt-br': { worktree: /árvores? de trabalho/i, location: /(?:local|locais) de trabalho/i, not: /worktree/i },
	'es': { worktree: /árbol(?:es)? de trabajo/i, location: /ubicaci(?:ón|ones) de trabajo/i, not: /worktree/i },
	'ru': { worktree: /рабоч\S* дерев/i, location: /рабоч\S* расположени/i, not: /worktree/i },
	'de': { worktree: /Worktree/, location: /Arbeitsort/, not: /Arbeitsbaum|Arbeitsverzeichnisbaum/i },
	'ja': { worktree: /作業ツリー/, location: /作業場所/, not: /worktree|ワークツリー/i },
	'fr': { worktree: /arborescences? de travail/i, location: /emplacements? de travail/i, not: /worktree/i },
	'ko': { worktree: /작업 트리/, location: /작업 위치/, not: /worktree|워크트리/i },
	'tr': { worktree: /çalışma ağa[cç]/i, location: /çalışma konum/i, not: /worktree/i },
	'pl': { worktree: /drzew\S* robocz|robocz\S* drzew/i, location: /lokalizac\S* robocz/i, not: /worktree/i }
};

suite('Localization: the words each language has for Facade Extension\'s things (DEV-18)', () => {

	test('VIEW-37: each label a screen reader says before a card\'s details\' facts, from a `Label: {0}` text, keeps its one value last, after its colon, in every language - so that taking the value away leaves the label', () => {
		const labels = ['Session: {0}', 'Agent reference: {0}', 'Start time: {0}', 'Location: {0}', 'Path: {0}'];
		const wrong: string[] = [];
		for (const locale of ['', ...LOCALES]) {
			const bundle = readJson(path.join(ROOT, '..', 'l10n', locale ? `bundle.l10n.${locale}.json` : 'bundle.l10n.json'));
			for (const label of labels) {
				const text = textOf(bundle[label]);
				// Its words, then a colon - full-width, or with spaces round it, a no-break one among them - then its value alone
				if (text.split('{0}').length !== 2 || !/^[^{}]*[^\s:：{}][^{}]*?\s*[:：]\s*\{0\}$/u.test(text)) {
					wrong.push(`${locale || 'en'}: ${JSON.stringify(label)} -> ${JSON.stringify(text)}`);
				}
			}
		}
		assert.deepStrictEqual(wrong, []);
	});

	test('CMD-13, PICK-11: agent list settings and the Auto label retain their translated characters', () => {
		const wrong = LOCALES.flatMap(locale => textsOf(locale).filter(({ id, text }) =>
			(id.startsWith('config.agentListStyle') || id === 'Agents in this workspace’s folders and worktrees') && /[?\uFFFD]/u.test(text))).map(shown);
		assert.deepStrictEqual(wrong, []);
	});

	test('the product names, CLI, YOLO and the CLIs\' names stay as they are in every language', () => {
		const wrong = LOCALES.flatMap(locale => textsOf(locale).filter(text => NAMES.some(name => says(text.english, name) && !says(text.text, name)))).map(shown);
		assert.deepStrictEqual(wrong, []);
		// A name is a word: Pick and Pipe do not say Pi
		assert.deepStrictEqual([says('Pick a CLI', 'Pi'), says('Use Pi.', 'Pi'), says('Pi の', 'Pi'), says('Codex-Agenten', 'Codex'), says('Codex를', 'Codex'), says('OpenCodex', 'Codex')], [false, true, true, true, true, false]);
	});

	test('Chinese says agent, untranslated, wherever the English does', () => {
		const wrong = (['zh-cn', 'zh-tw'] as const).flatMap(locale => textsOf(locale).filter(text =>
			/代理|智能体|智能體/.test(text.text) || (/\bagents?\b/i.test(words(text.english)) && !/agent/i.test(words(text.text))))).map(shown);
		assert.deepStrictEqual(wrong, []);
	});

	test('Chinese writes that English word as Agent, capitalized, in titles and sentences alike - never agent - its IDs and code kept as they are (DEV-20)', () => {
		const wrong = (['zh-cn', 'zh-tw'] as const).flatMap(locale => textsOf(locale).filter(text => /(?<![A-Za-z0-9_])agents?(?![A-Za-z0-9_])/.test(words(text.text)))).map(shown);
		assert.deepStrictEqual(wrong, []);
	});

	test('a worktree is called by its language\'s word for it exactly where the English says worktree; IDs and file names kept as they are', () => {
		const wrong: string[] = [];
		for (const locale of LOCALES) {
			const { worktree, not } = TERMS[locale];
			for (const text of textsOf(locale)) {
				const says = words(text.text);
				if (not.test(says) || /\bworktrees?\b/i.test(words(text.english)) !== worktree.test(says)) {
					wrong.push(shown(text));
				}
			}
		}
		assert.deepStrictEqual(wrong, []);
	});

	test('a working location is called by one word in each language, wherever the English says it', () => {
		const wrong = LOCALES.flatMap(locale => textsOf(locale).filter(text => /working locations?/i.test(text.english) && !TERMS[locale].location.test(text.text))).map(shown);
		assert.deepStrictEqual(wrong, []);
	});

	test('a command\'s title is the same words in the palette, its pickers, buttons and the settings that name it (CMD-1)', () => {
		const englishNls = readJson(path.join(ROOT, '..', 'l10n', 'package.nls.json'));
		const english = readJson(path.join(ROOT, '..', 'l10n', 'bundle.l10n.json'));
		const bare = (title: string): string => title.replace(/(?:\.\.\.|…)$/, '');
		const titles = Object.keys(englishNls).filter(key => key.startsWith('command.') && key !== 'command.category');
		const wrong: string[] = [];
		for (const locale of LOCALES) {
			const nls = readJson(path.join(ROOT, '..', 'l10n', `package.nls.${locale}.json`));
			const bundle = readJson(path.join(ROOT, '..', 'l10n', `bundle.l10n.${locale}.json`));
			for (const key of titles) {
				const title = bare(textOf(englishNls[key]));
				const translated = bare(textOf(nls[key]));
				for (const text of Object.keys(english).filter(text => bare(text) === title)) {
					if (bare(textOf(bundle[text])) !== translated) {
						wrong.push(`${locale}: ${JSON.stringify(text)} is ${JSON.stringify(bundle[text])}, the command ${key} ${JSON.stringify(nls[key])}`);
					}
				}
				for (const setting of Object.keys(englishNls).filter(setting => textOf(englishNls[setting]).includes(`**${title}**`))) {
					if (!textOf(nls[setting]).includes(`**${translated}**`)) {
						wrong.push(`${locale}: ${setting} does not name the command ${key} as **${translated}**`);
					}
				}
			}
		}
		assert.deepStrictEqual(wrong, []);
	});

	test('PICK-47, PICK-48: machine actions name their buttons, preserve the SSH option and identify the machine', () => {
		const bundleOf = (locale: string) => readJson(path.join(ROOT, '..', 'l10n', `bundle.l10n.${locale}.json`));
		for (const locale of LOCALES) {
			const bundle = bundleOf(locale);
			assert.ok(Object.hasOwn(bundle, 'This machine'), locale);
			assert.doesNotMatch(textOf(bundle['This machine']), /Facade|This machine/i, locale);
			const prompt = textOf(bundle['Enter an SSH destination (user@host). Use --bidirectional to let the host connect back.']);
			assert.match(prompt, /user@host/, locale);
			assert.match(prompt, /--bidirectional/, locale);
			const key = Object.keys(bundle).find(text => text.startsWith('Remove Connection deletes'));
			assert.ok(key, locale);
			const detail = textOf(bundle[key]);
			const paragraphs = detail.split('\n\n');
			assert.strictEqual(paragraphs.length, 3, locale);
			for (const [index, action] of ['Remove Connection', 'Remove Both Connections'].entries()) {
				assert.ok(paragraphs[index].includes(textOf(bundle[action])), `${locale}: ${detail}`);
			}
		}
		assert.strictEqual(bundleOf('zh-cn')['Sign-in required'], '需要登录');
		assert.strictEqual(bundleOf('zh-tw')['Sign-in required'], '需要登入');
		assert.strictEqual(bundleOf('ru')['Unavailable'], 'Недоступно');
	});

	test('DEV-20: translate Pin, Unpin and Resume in actions and in the help that refers to them', () => {
		const wrong = LOCALES.flatMap(locale => textsOf(locale).filter(text => /\b(?:Pin|Unpin|Resume)\b/u.test(words(text.text)))).map(shown);
		assert.deepStrictEqual(wrong, []);
	});
});
