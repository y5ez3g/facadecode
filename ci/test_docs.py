"""The documentation check: rule IDs cited in code are defined, and relative links resolve."""

import tempfile
import unittest
from pathlib import Path

from check_docs import broken_links, cited_rules, defined_rules, problems


def rule(prefix, number):
    """A rule ID, built so that this file cites none itself."""
    return f'{prefix}-{number}'


class DocsCheckTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)

    def write(self, path, text=''):
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text, encoding='utf-8')

    def test_a_rule_is_defined_by_a_table_row_or_a_list_item(self):
        self.write('docs/framework/spec/network.md', '\n'.join((
            f'1. **{rule("NET", 1)}** A rule in the Guide.',
            f'| {rule("NET", 2)} | WHEN a rule is in the Reference, THE check MUST find it. |',
            f'- `{rule("NET", 3)}`: a bullet.',
            f'Prose that names {rule("NET", 4)} defines nothing.',
            '```',
            f'1. **{rule("NET", 5)}** An example in a code block.',
            '```',
            f'| See {rule("NET", 6)} | in a later word of the first cell |',
        )))
        self.write('docs/extension/spec/vscode/pickers.md', '\n'.join((
            f'1. **{rule("PICK", 1)}** A rule of the Extension in its own documents.',
            f'| {rule("PICK", 2)} | WHEN a rule is in the Reference, THE check MUST find it. |',
            f'1. **{rule("NET", 7)}** A Framework prefix outside the Framework docs.',
        )))
        self.write('docs/framework/README.md', f'1. **{rule("PICK", 3)}** An Extension prefix in the Framework docs.')
        self.assertEqual(defined_rules(self.root),
                         {rule('NET', 1), rule('NET', 2), rule('NET', 3), rule('PICK', 1), rule('PICK', 2)})

    def test_code_and_tests_must_cite_defined_rules(self):
        self.write('docs/framework/spec/network.md', f'1. **{rule("NET", 1)}** Defined.')
        self.write('docs/extension/spec/vscode/panel.md', f'| {rule("VIEW", 5)} | Defined. |')
        self.write('framework/crates/daemon/src/lib.rs', f'// {rule("NET", 1)} and {rule("NET", 2)}\n')
        self.write('extension/vscode/src/core/ports.ts', f'/** {rule("SET", 3)}. */\n')
        self.write('extension/vscode/media/panel.css', f'/* {rule("VIEW", 5)} */\n')
        self.write('extension/vscode/scripts/package.mjs', f'// {rule("DEV", 6)}\n')
        self.write('ci/test_example.py', f'# {rule("ENG", 4)}\n# {rule("ENG", 4)}\n')
        self.assertEqual(set(cited_rules(self.root)),
                         {rule('NET', 1), rule('NET', 2), rule('SET', 3), rule('ENG', 4), rule('VIEW', 5), rule('DEV', 6)})
        self.assertEqual(problems(self.root), [
            f'extension/vscode/scripts/package.mjs:1: rule {rule("DEV", 6)} is not defined in docs/extension/',
            f'ci/test_example.py:1: rule {rule("ENG", 4)} is not defined in docs/framework/ (and 1 more places)',
            f'framework/crates/daemon/src/lib.rs:1: rule {rule("NET", 2)} is not defined in docs/framework/',
            f'extension/vscode/src/core/ports.ts:1: rule {rule("SET", 3)} is not defined in docs/framework/',
        ])

    def test_shared_extension_files_still_require_defined_rules(self):
        for path in ('extension/scripts/framework.mjs', 'extension/media/icon.css', 'extension/test/fakeCli.ts'):
            with self.subTest(path=path):
                self.write(path, f'/* {rule("DEV", 1)} */\n')
                self.assertIn(f'{path}:1', cited_rules(self.root)[rule('DEV', 1)])

    def test_only_whole_ids_with_a_known_prefix_count(self):
        self.write('framework/src/lib.rs', ' '.join((
            f'X{rule("NET", 1)}', f'{rule("NET", 2)}a', rule('net', 3), rule('FOO', 4), f'{rule("MCP", 5)}.1',
            f'({rule("NET", 6)}).', f'{rule("START", 7)},',
        )))
        self.assertEqual(set(cited_rules(self.root)), {rule('NET', 6), rule('START', 7)})

    def test_only_code_in_the_checked_folders_counts(self):
        for path in ('framework/crates/drivers/src/claude/claude.json', 'framework/vendor/vte/src/lib.rs', 'extension/l10n/bundle.l10n.json',
                     'extension/vscode/media/settings.schema.json', 'extension/vscode/node_modules/x/index.js',
                     'docs/framework/notes.md'):
            self.write(path, rule('NET', 1))
        self.write('framework/crates/drivers/src/claude/claude.toml', f'# {rule("START", 2)}\n')
        self.write('extension/vscode/scripts/l10n.mjs', f'// {rule("DEV", 3)}\n')
        self.assertEqual(set(cited_rules(self.root)), {rule('START', 2), rule('DEV', 3)})

    def test_relative_links_must_name_an_existing_file_in_the_same_case(self):
        self.write('README.md', '[Docs](docs/guide.md) [Missing](docs/missing.md) [Root](./)')
        self.write('docs/assets/picture.svg')
        self.write('docs/sub/page one.md')
        self.write('docs/guide.md', '\n'.join((
            '[Same folder](other.md#part) [Wrong case](Other.md) [Folder](sub/) [Up](../README.md)',
            '![Picture](assets/picture.svg) [Escaped](sub/page%20one.md) [Titled](other.md "Other")',
            '[Outside](../../outside.md) [Web](https://example.com/x.md) [Mail](mailto:a@example.com) [Here](#part)',
            'Code `[Code](no-code.md)` is not a link.',
            '```md',
            '[Fenced](no-fence.md)',
            '```',
            '[Reference]: no-reference.md',
            '[^1]: A footnote, not a link.',
            '<img src="no-image.png" alt="Missing">',
        )))
        self.write('docs/other.md')
        self.write('framework/README.md', '[Gone](protocol/GONE.md)')
        self.write('framework/vendor/vte/README.md', '[Upstream](missing.md)')
        self.write('extension/README.md', '[Not checked here](missing.md)')
        self.write('docs/plans/155-feature/notes.md', '[A working file, never committed](missing.md)')
        self.assertEqual(broken_links(self.root), [
            'README.md:1: no file docs/missing.md for the link docs/missing.md',
            'docs/guide.md:1: no file docs/Other.md for the link Other.md',
            'docs/guide.md:3: no file ../outside.md for the link ../../outside.md',
            'docs/guide.md:8: no file docs/no-reference.md for the link no-reference.md',
            'docs/guide.md:10: no file docs/no-image.png for the link no-image.png',
            'framework/README.md:1: no file framework/protocol/GONE.md for the link protocol/GONE.md',
        ])

    def test_repository_docs(self):
        found = problems()
        self.assertFalse(found, 'Fix these rule IDs and links:\n' + '\n'.join(found))


if __name__ == '__main__':
    unittest.main()
