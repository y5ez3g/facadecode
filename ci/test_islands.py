"""The island check: framework/islands.json, the crates and the documents say the same."""

import json
import tempfile
import unittest
from pathlib import Path

from check_islands import Unreadable, problems, write_table

CONTRACT = {'for': 'Use it.', 'promises': 'It works.', 'on_error': 'It says so.'}
# Four islands: the daemon and the drivers use the kernel, and the relay compiles one of the kernel's files.
MODEL = {
    'levels': [['daemon', 'drivers'], ['kernel', 'relay']],
    'words': {'run': 'One execution of a CLI'},
    'rule_sections': ['program', 'typing'],
    'islands': {
        'daemon': {'does': 'Decides.', 'never': 'Types.', 'uses': ['kernel'], 'tests_use': ['drivers']},
        'drivers': {'does': 'Knows each CLI.', 'never': 'Types.', 'uses': ['kernel']},
        'kernel': {
            'does': 'Runs a CLI.', 'never': 'Decides.', 'uses': [],
            'gives': [
                {'to': ['daemon'], 'names': ['runtime'], **CONTRACT},
                {'to': ['drivers'], 'names': ['catalog::Cli'], **CONTRACT},
            ],
            'shares': [{'file': 'src/home.rs', 'with': ['relay'], 'for': 'Find the home.', 'on_error': 'None.'}],
        },
        'relay': {'does': 'Passes lines on.', 'never': 'Changes a line.', 'uses': []},
    },
}
WORKSPACE = '''[workspace]
members = ["crates/daemon", "crates/drivers", "crates/kernel", "crates/relay", "tests", "vendor/vte"]
[workspace.dependencies]
facade-drivers = { path = "crates/drivers" }
facade-kernel = { path = "crates/kernel" }
serde = "1"
'''
KERNEL = '\n[dependencies]\nfacade-kernel.workspace = true\nserde.workspace = true\n'
MANIFESTS = {
    'daemon': f'{KERNEL}[dev-dependencies]\nfacade-drivers.workspace = true\n',
    'drivers': f'{KERNEL}[features]\ntest-support = []\n',
    'kernel': '\n[features]\nperf = []\ntest-support = []\n',
    'relay': '\n[[bin]]\nname = "facade-mcp"\npath = "src/main.rs"\n',
}
SOURCES = {
    'daemon/src/lib.rs': 'use facade_kernel::runtime::{self, Agent as Running};\n',
    'drivers/src/lib.rs': 'use facade_kernel::catalog::Cli;\n',
    'kernel/src/lib.rs': 'pub mod catalog;\nmod home;\npub mod runtime;\n',
    'kernel/src/catalog.rs': 'pub struct Cli;\n',
    'kernel/src/home.rs': '',
    'kernel/src/runtime.rs': 'pub struct Agent;\n',
    'relay/src/main.rs': '#[path = "../../kernel/src/home.rs"]\nmod home;\n',
}
# What the kernel gives the daemon and not the drivers, as the drivers' code would write it.
STRAY = 'use facade_kernel::runtime::Agent;'
REFUSED = 'drivers: no contract allows access to kernel::runtime::Agent'


class IslandCheckTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.model = json.loads(json.dumps(MODEL))
        self.write('framework/Cargo.toml', WORKSPACE)
        for name, manifest in MANIFESTS.items():
            self.write(f'framework/crates/{name}/Cargo.toml', f'[package]\nname = "facade-{name}"\n{manifest}')
            self.write(f'docs/framework/islands/{name}.md')
        for path, source in SOURCES.items():
            self.write(f'framework/crates/{path}', source)
        self.write('framework/crates/kernel/schema.json', json.dumps({
            'properties': dict.fromkeys(('format', 'program', 'typing', 'own'), {}),
        }))
        self.write('docs/framework/glossary.md', '| Use | Means |\n|---|---|\n| run | One execution of a CLI | — |\n')
        self.write('docs/framework/islands/architecture.md',
                   'Before.\n<!-- generated: islands -->\n<!-- end generated: islands -->\nAfter.\n')
        self.write_model()
        write_table(self.root)

    def write(self, path, text=''):
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text, encoding='utf-8')

    def write_model(self):
        self.write('framework/islands.json', json.dumps(self.model))

    def found(self):
        return problems(self.root)[0]

    def check_drivers(self, source, *expected):
        """What the check says of the drivers' code when `source` follows the name it is given."""
        with self.subTest(source=source):
            self.write('framework/crates/drivers/src/lib.rs', SOURCES['drivers/src/lib.rs'] + source)
            self.assertEqual([problem.split(': ', 1)[1] for problem in self.found()], list(expected))

    def test_this_repository(self):
        found, _ = problems()
        self.assertFalse(found, 'framework/islands.json, the code and the documents differ:\n' + '\n'.join(found))

    def test_valid_workspace_passes_and_only_the_island_table_changes(self):
        self.assertEqual(problems(self.root), ([], []))
        page = (self.root / 'docs/framework/islands/architecture.md').read_text(encoding='utf-8')
        self.assertTrue(page.startswith('Before.\n') and page.endswith('\nAfter.\n'))
        self.assertIn('| 1 | [daemon](daemon.md) | Decides. | Types. | kernel; in tests also drivers |\n', page)
        self.assertIn('| 0 | [relay](relay.md) | Passes lines on. | Changes a line. | none |\n', page)

    def test_cross_crate_paths_must_be_allowed_by_a_contract(self):
        whole = 'drivers: reference to the entire kernel crate. Specify the path to each item you use.'
        module = 'drivers: reference to the entire kernel::catalog module. Use only the allowed paths (catalog::Cli).'
        self.check_drivers(STRAY, REFUSED)
        self.check_drivers('fn f() { facade_kernel :: runtime\n:: Agent::<u8>::new(); }', REFUSED)
        self.check_drivers('use facade_kernel::{catalog::{Cli as Program}, runtime::Agent as r#type};', REFUSED)
        self.check_drivers('use facade_kernel::catalog::Cli as Program;\nfn f() { facade_kernel::catalog::Cli::new() }')
        for source in ('use facade_kernel as k;', 'use facade_kernel::{self as k};', 'use facade_kernel::*;',
                       'extern crate facade_kernel;'):
            self.check_drivers(source, whole)
        for source in ('use facade_kernel::catalog;', 'use facade_kernel::catalog::{self, Cli};',
                       'use facade_kernel::catalog::*;'):
            self.check_drivers(source, module)
        for source in (f'// {STRAY}', f'/* /* {STRAY} */ {STRAY} */', f'const S: &str = "\\"{STRAY}";',
                       f'const S: &str = r#""{STRAY}"#;', "const QUOTE: char = '\"'; // facade_kernel::runtime \""):
            self.check_drivers(source)

    def test_path_checks_skip_test_only_code(self):
        for condition in ('test', 'any(test, feature = "test-support")', 'all(unix, test)', 'all(test, unix)',
                          'all(not(not(test)), feature = "perf")'):
            self.check_drivers(f'#[cfg({condition})]\nmod tests {{ {STRAY} }}')
        for condition in ('any(test, unix)', 'any(unix, test)', 'not(test)', 'windows', 'feature = "perf"',
                          'any(feature = "perf", all(test, unix))'):
            self.check_drivers(f'#[cfg({condition})]\nmod part {{ {STRAY} }}', REFUSED)
        # Only the item itself is left out, and not what follows it.
        for item in ('use std::{fs, io};', 'const fn f() -> [u8; 2] { [0, 1] }', 'pub(crate) type Pair = Map<A, B>;',
                     'impl<A, B> Pair<A, B> for C where A: D, B: E { }', '#[inline]\npub struct One(A, B);'):
            self.check_drivers(f'#[cfg(test)]\n{item}\n{STRAY}', REFUSED)
            self.check_drivers(f'#[cfg(test)]\n{item}')
        self.check_drivers('#[tokio::test(flavor = "current_thread")]\nasync fn f() { facade_kernel::runtime::Agent; }')
        self.check_drivers(f'fn f() {{ #[cfg(test)] let m: Map<A, B> = if a {{ b }} else {{ c }}; {STRAY} }}', REFUSED)
        self.check_drivers(f'fn f() {{ match a {{ #[cfg(test)] A {{ b }} => {{ c }} D => {{ {STRAY} }} }} }}', REFUSED)
        self.check_drivers(f'struct S {{ #[cfg(test)] a: Map<A, B>, b: facade_kernel::runtime::Agent }}', REFUSED)
        self.check_drivers(f'mod part {{ #![cfg(test)] {STRAY} }}\n{STRAY}', REFUSED)

    def test_a_module_file_is_exempt_only_if_all_declarations_are_test_only(self):
        self.write('framework/crates/drivers/src/helper.rs', f'mod deeper;\n{STRAY}')
        self.write('framework/crates/drivers/src/helper/deeper.rs', STRAY)
        self.check_drivers('#[cfg(test)]\nmod helper;')
        self.check_drivers('mod helper;', REFUSED, REFUSED)
        self.check_drivers('#[cfg(test)]\nmod helper;\nmod again { #[path = "../helper.rs"] pub(crate) mod helper; }',
                           REFUSED, REFUSED)
        # A build script can write the declaration, which the check does not see.
        self.check_drivers('include!(concat!(env!("OUT_DIR"), "/catalog.rs"));', REFUSED, REFUSED)

    def test_external_files_must_match_the_sharing_declarations(self):
        outside = 'drivers: no island shares framework/crates/kernel/src/home.rs with this crate'
        for source in ('#[path = "../../kernel/src/home.rs"]\nmod home;', 'include!("../../kernel/src/home.rs");',
                       '#[cfg_attr(unix, path = "../../kernel/src/home.rs")]\npub(crate) mod home;',
                       'const HOME: &str = include_str!("../../kernel/src/home.rs",);'):
            self.check_drivers(source, outside)
        self.check_drivers('#[cfg(test)]\nmod tests { const HOME: &str = include_str!("../../kernel/src/home.rs"); }')
        self.write('framework/crates/relay/src/main.rs')
        self.assertEqual(self.found(), [
            'relay: no reference found to the shared file framework/crates/kernel/src/home.rs',
        ])

    def test_manifests_must_match_declared_dependencies_and_crate_rules(self):
        drivers = 'drivers is in Cargo.toml but not in framework/islands.json (uses)'
        test_support = 'only test dependencies may enable test-support for kernel'
        manifest = f'[package]\nname = "facade-daemon"\n{MANIFESTS["daemon"]}'
        for more, *expected in (
            ('[target."cfg(windows)".dependencies]\nfacade-drivers.workspace = true\n', drivers,
             'drivers is in framework/islands.json but not in Cargo.toml (tests_use)'),
            ('[build-dependencies]\nfacade-drivers = { path = "../drivers" }\n', drivers,
             'drivers is in framework/islands.json but not in Cargo.toml (tests_use)'),
            ('[target."cfg(unix)".dependencies]\nfacade-kernel = { workspace = true, features = ["test-support"] }\n',
             test_support),
            ('[target."cfg(unix)".dev-dependencies]\n'
             'facade-kernel = { workspace = true, features = ["test-support"] }\n',),
            ('[target."cfg(unix)".dependencies]\ncore = { path = "../kernel", package = "facade-kernel" }\n',
             'use facade-kernel as the dependency name. Remove the alias core.'),
            ('[target."cfg(unix)".dependencies]\nfacade-scenarios = { path = "../../tests" }\n',
             'dependency facade-scenarios points outside the island crates'),
            ('[features]\nperf = ["facade-kernel/test-support"]\n',
             'feature perf enables test-support. Only tests may enable it.'),
            ('[lib]\npath = "code/lib.rs"\n', 'move code/lib.rs under src/ so the checker can read it'),
        ):
            with self.subTest(more=more):
                self.write('framework/crates/daemon/Cargo.toml', manifest + more)
                self.assertEqual(self.found(), [f'daemon: {problem}' for problem in expected])

    def test_unreadable_source_stops_the_check_and_reports_the_location(self):
        for source, sign in (('macro_rules! take {\n($item:ident) => { use facade_kernel::{$item}; }\n}', "3: .*'\\$'"),
                             ('fn f() {\n', "2: .*'{'"), ('const S: &str = "open', '2: .*\'"\''),
                             ('/* open', "2: .*'/\\*'"),
                             ('include_str!(concat!("a", "b"));', "2: .*'concat'"),
                             ('use facade_kernel::', "2: .*''")):
            with self.subTest(source=source):
                self.write('framework/crates/drivers/src/lib.rs', SOURCES['drivers/src/lib.rs'] + source)
                with self.assertRaisesRegex(Unreadable, f'^framework/crates/drivers/src/lib.rs:{sign}'):
                    self.found()

    def test_workspace_crates_must_match_top_level_islands(self):
        self.write('framework/crates/ninth/Cargo.toml', '[package]\nname = "facade-ninth"\n')
        self.write('framework/Cargo.toml', WORKSPACE.replace('"tests"', '"tests", "tools"'))
        self.assertEqual(self.found(), [
            'framework/tools: workspace crates belong under framework/crates. '
            'Only framework/tests and crates under framework/vendor/ are exempt.',
            'ninth: expected matching entries in framework/crates, workspace.members and islands.json',
        ])

    def test_island_levels_dependencies_and_contracts_must_agree(self):
        islands = self.model['islands']
        kernel = islands['kernel']
        for change, *expected in (
            (lambda: self.model['levels'][1].append('daemon'),
             'daemon: define this island and list it at exactly one level',
             'daemon: dependency kernel must be at a lower level'),
            (lambda: islands['kernel'].update(uses=['daemon']), 'kernel: dependency daemon must be at a lower level',
             'kernel: no contract allows access to any names from daemon'),
            (lambda: kernel['gives'][0]['to'].append('relay'),
             'kernel: the contract names relay, but relay declares no dependency on kernel'),
            (lambda: kernel['gives'][0]['to'].append('nobody'), 'kernel: unknown island nobody in gives.to'),
            (lambda: kernel['gives'][0]['names'].append('runtime::Agent'),
             'kernel: more than one entry allows daemon to use runtime::Agent'),
            (lambda: kernel['gives'][0]['names'].append('catalog::*'),
             "kernel: invalid path 'catalog::*' in gives.names"),
            (lambda: kernel['gives'].pop(0), 'daemon: no contract allows access to any names from kernel'),
            (lambda: kernel.update(gives=[]), 'kernel: gives must be a nonempty list'),
            (lambda: kernel.update(owns='The runs.'), 'kernel: unknown field owns'),
            (lambda: kernel['gives'][0].pop('promises'), 'kernel: a contract: promises is missing'),
            (lambda: kernel.update(islands={'runtime': {'does': 'Runs.', 'uses': ['kernel/catalog']},
                                            'catalog': {'does': 'Lists.', 'uses': ['kernel/runtime']}}),
             'kernel/runtime: no contract allows access to any names from kernel/catalog',
             'kernel/catalog: no contract allows access to any names from kernel/runtime',
             'kernel/runtime: circular dependency through other islands',
             'kernel/catalog: circular dependency through other islands'),
            (lambda: kernel.update(islands={'typing': {'does': 'Types.'}}),
             'kernel/typing: no matching module under framework/crates/kernel/src'),
        ):
            with self.subTest(expected=expected):
                kept = json.dumps(self.model)
                change()
                self.write_model()
                self.assertEqual(self.found(), expected)
                self.model = json.loads(kept)
                islands = self.model['islands']
                kernel = islands['kernel']

    def test_duplicate_json_keys_are_rejected(self):
        self.write('framework/islands.json', '{"levels": [], "levels": []}')
        expected = '^framework/islands.json: multiple entries for levels in the same JSON object$'
        with self.assertRaisesRegex(Unreadable, expected):
            self.found()

    def test_an_unused_allowed_path_produces_only_a_note(self):
        self.model['islands']['kernel']['gives'][0]['names'].append('entries')
        self.write_model()
        self.assertEqual(problems(self.root), ([], ['no use of kernel::entries found in daemon']))

    def test_island_pages_table_glossary_and_rule_schema_must_match_the_model(self):
        self.model['words']['run'] = 'Another meaning'
        self.model['rule_sections'] = ['program', 'keys']
        self.model['islands']['relay']['does'] = 'Something else.'
        self.write_model()
        (self.root / 'docs/framework/islands/relay.md').unlink()
        both = 'the rule section must appear in both framework/islands.json and framework/crates/kernel/schema.json ' \
               'or in neither'
        self.assertEqual(self.found(), [
            'relay: missing island page docs/framework/islands/relay.md',
            'docs/framework/islands/architecture.md: the island table is missing or out of date. '
            'Check the table markers and run python3 -B ci/check_islands.py --write',
            'docs/framework/glossary.md: define run in exactly one row using the exact definition in '
            'framework/islands.json',
            f'keys: {both}',
            f'typing: {both}',
        ])


if __name__ == '__main__':
    unittest.main()
