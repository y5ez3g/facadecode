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
                {'names': {'daemon': ['runtime::Agent']}, **CONTRACT},
                {'names': {'drivers': ['catalog::Cli']}, **CONTRACT},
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
# In this example, runtime uses catalog. Both can use home because it has no boundary.
CHILDREN = {
    'runtime': {'does': 'Runs.', 'uses': ['kernel/catalog'],
                'gives': [{'names': {'daemon': ['runtime::Agent']}, **CONTRACT}]},
    'catalog': {'does': 'Lists.', 'gives': [
        {'names': {'drivers': ['catalog::Cli'], 'kernel/runtime': ['catalog::Cli']}, **CONTRACT},
    ]},
    'home': {'does': 'Finds the home.'},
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

    def write(self, path, text=''):
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text, encoding='utf-8')

    def write_model(self):
        """Write islands.json and regenerate the table and lists on the architecture page."""
        self.write('framework/islands.json', json.dumps(self.model))
        write_table(self.root)

    def found(self):
        return problems(self.root)

    def check_drivers(self, source, *expected):
        """What the check says of the drivers' code when `source` follows the name it is given."""
        with self.subTest(source=source):
            self.write('framework/crates/drivers/src/lib.rs', SOURCES['drivers/src/lib.rs'] + source)
            self.assertEqual([problem.split(': ', 1)[1] for problem in self.found()], list(expected))

    def divide_kernel(self):
        kernel = self.model['islands']['kernel']
        del kernel['gives']
        kernel['islands'] = json.loads(json.dumps(CHILDREN))
        self.write_model()
        self.write('framework/crates/kernel/src/runtime.rs', 'use crate::catalog::Cli;\npub struct Agent;\n')

    def check_runtime(self, source, *expected):
        """Check the diagnostics for `source` after importing `crate::catalog::Cli` in the runtime module."""
        with self.subTest(source=source):
            self.write('framework/crates/kernel/src/runtime.rs', f'use crate::catalog::Cli;\n{source}')
            self.assertEqual([problem.split(': ', 1)[1] for problem in self.found()], list(expected))

    def test_this_repository(self):
        found = problems()
        self.assertFalse(found, 'framework/islands.json, the code and the documents differ:\n' + '\n'.join(found))

    def test_valid_workspace_passes_and_only_the_island_table_changes(self):
        self.assertEqual(self.found(), [])
        page = (self.root / 'docs/framework/islands/architecture.md').read_text(encoding='utf-8')
        self.assertTrue(page.startswith('Before.\n') and page.endswith('\nAfter.\n'))
        self.assertIn('| 1 | [daemon](daemon.md) | Decides. | Types. | kernel; in tests also drivers |\n', page)
        self.assertIn('| 0 | [relay](relay.md) | Passes lines on. | Changes a line. | none |\n', page)

    def test_cross_crate_paths_must_be_allowed_by_a_contract(self):
        self.check_drivers(STRAY, REFUSED)
        self.check_drivers('fn f() { facade_kernel :: runtime\n:: Agent::<u8>::new(); }', REFUSED)
        self.check_drivers('use facade_kernel::{catalog::{Cli as Program}, runtime::Agent as r#type};', REFUSED)
        self.check_drivers('use facade_kernel::catalog::Cli as Program;\nfn f() { facade_kernel::catalog::Cli::new() }')
        for source in ('use facade_kernel as k;', 'extern crate facade_kernel;', 'use facade_kernel::catalog::{self};',
                       'extern crate self as _;\nextern crate facade_kernel as _;',
                       # Outside the crate root, the name counts in its own module only.
                       'mod one { extern crate self as k; }\nmod two { extern crate facade_kernel as k; }'):
            self.check_drivers(source)
        for source, path in (
            ('use facade_kernel::*;', 'kernel::*'),
            ('use facade_kernel::catalog::*;', 'kernel::catalog::*'),
            ('macro_rules! new { ($name:ident) => { facade_kernel::catalog::$name::new() } }', 'kernel::catalog::*'),
        ):
            self.check_drivers(source, f'drivers: {path} can stand for any item. Name each item you use.')
        self.check_drivers('macro_rules! call { ($name:ident) => { facade_kernel::catalog::Cli::$name() } }')
        self.check_drivers('macro_rules! open { ($word:ident, $body:block) => {} }\nopen!(mod, {});')
        for source in (f'// {STRAY}', f'/* /* {STRAY} */ {STRAY} */', f'const S: &str = "\\"{STRAY}";',
                       f'const S: &str = r#""{STRAY}"#;', "const QUOTE: char = '\"'; // facade_kernel::runtime \""):
            self.check_drivers(source)

    def test_imports_are_followed_to_the_item_each_path_names(self):
        for source in (
            'use facade_kernel::runtime;\nfn f() { runtime::Agent::new() }',
            'use facade_kernel::runtime as engine;\nfn f() { engine::Agent }',
            'use facade_kernel::{catalog as part, runtime as engine};\nfn f() { engine::Agent }',
            'use facade_kernel as k;\nuse k::runtime as engine;\nfn f() { engine::Agent }',
            'extern crate facade_kernel as k;\nfn f() { k::runtime::Agent }',
            'extern crate facade_kernel as k;\nmod part { fn f() { ::k::runtime::Agent } }',
            'mod part { pub extern crate facade_kernel as k; }\nfn f() { part::k::runtime::Agent }',
            'use facade_kernel::runtime;\nmod part { extern crate self as k; fn f() { k::runtime::Agent } }',
            'use facade_kernel::runtime as engine;\nmod part { fn f() { super::engine::Agent } }',
            'use facade_kernel::runtime;\nmod part { use super::*; fn f() { runtime::Agent } }',
            'use part::engine;\nmod part { pub use facade_kernel::runtime as engine; }\nfn f() { engine::Agent }',
            'fn f() { use facade_kernel::runtime as engine; engine::Agent }',
            # A module and a function or method can have the same name.
            'use facade_kernel::runtime;\nimpl Cli { fn runtime(&self) { runtime::Agent } }',
            'use facade_kernel::runtime;\nfn f() { fn runtime() {} runtime::Agent }',
            # A bare name never means an associated type.
            'use facade_kernel::runtime;\ntrait Held { type runtime; fn f() { runtime::Agent } }',
            'use facade_kernel::runtime;\nimpl Cli { type runtime = u8; fn f() { runtime::Agent } }',
            # A module in a block has names of its own, even beside a module of the same name.
            'fn f() { mod facade_kernel { pub use ::facade_kernel::runtime; } facade_kernel::runtime::Agent }',
            'mod part { mod runtime {} }\nfn f() { mod part { pub use facade_kernel::runtime; } part::runtime::Agent }',
            'use ::facade_kernel::runtime::Agent;',
            'mod part { mod facade_kernel {} fn f() { ::facade_kernel::runtime::Agent::new() } }',
            'mod part { extern crate std as facade_kernel; fn f() { ::facade_kernel::runtime::Agent::new() } }',
            'use r#facade_kernel::runtime as r#engine;\nfn f() { engine::r#Agent }',
            # A keyword in front of the path is no part of it.
            'fn f() -> impl Sized { return ::facade_kernel::runtime::Agent; }',
            'struct Held(pub ::facade_kernel::runtime::Agent);',
            'type Held = *const ::facade_kernel::runtime::Agent;',
        ):
            self.check_drivers(source, REFUSED)
        # A name declared closer hides the import, unless some builds lack it.
        for inner, *expected in (
            ('mod runtime {}',),
            ('#[inline] mod runtime { #![allow(unused)] }',),
            ('#[cfg_attr(docsrs, doc(cfg(windows)))] mod runtime {}',),
            ('#[cfg_attr(unix, cfg(not(test)))] mod runtime {}',),
            ('use crate::part::*;',),
            ('macro_rules! add { () => {} } enum runtime { Agent }',),
            ('#[cfg(windows)] mod runtime {}', REFUSED),
            ('#[cfg(windows)] pub unsafe trait runtime {}', REFUSED),
            ('#[cfg_attr(unix, inline, cfg_attr(unix, cfg(windows)))] type runtime = Cli;', REFUSED),
            ('mod runtime { #![cfg(windows)] }', REFUSED),
            ('#[cfg(windows)] use crate::part::*;', REFUSED),
            ('use crate::part::inner::*;', REFUSED),
            ('macro_rules! add { () => { mod runtime {} } }', REFUSED),
        ):
            self.check_drivers('use facade_kernel::runtime;\n'
                               'mod part { pub mod runtime {} pub mod inner { #[cfg(windows)] pub mod runtime {} } }\n'
                               f'fn f() {{ {inner} runtime::Agent }}', *expected)
        self.check_drivers('#[cfg(windows)] mod facade_kernel {}\nfn f() { facade_kernel::runtime::Agent }', REFUSED)
        # An outside crate, or a module declared in the block, hides the dependency.
        for inner in ('extern crate std as facade_kernel;', 'mod facade_kernel { pub mod runtime {} }'):
            self.check_drivers(f'mod part {{ {inner} fn f() {{ facade_kernel::runtime::Agent }} }}')
            self.check_drivers(f'fn f() {{ {inner} facade_kernel::runtime::Agent }}')
        for source in ('trait Held { fn f() { enum runtime { Agent } runtime::Agent } }',
                       'fn f() { mod part { mod runtime {} struct A; impl A { pub fn a() {} } } part::runtime::B }'):
            self.check_drivers(f'use facade_kernel::runtime;\nmod part {{ use facade_kernel::runtime; }}\n{source}')
        self.write('framework/crates/drivers/src/lib.rs', 'extern crate self as facade_kernel;')
        with self.assertRaisesRegex(Unreadable, "lib.rs:1: crate alias 'facade_kernel' conflicts with an existing"):
            self.found()

    def test_an_import_of_another_island_s_module_cannot_share_its_name(self):
        unclear = 'drivers: part has more than one meaning here. Give each import its own name.'
        for source, *expected in (
            ('#[cfg(unix)] use facade_kernel::catalog as part;\n#[cfg(windows)] use facade_kernel::home as part;',
             unclear, unclear),
            ('#[cfg(unix)] use facade_kernel::catalog as part;\n#[cfg(windows)] mod part { pub struct Cli; }', unclear),
            # The check cannot tell that `id` is a function, which does not hide the module.
            ('use facade_kernel::catalog as part;\nfn f() { use std::process::id as part; }', unclear),
            # Builds for other systems use the module.
            ('use facade_kernel::catalog as part;\nfn f() { #[cfg(unix)] use facade_kernel::catalog::Cli as part; }',
             unclear),
            ('mod one {}\n#[cfg(windows)] use one as facade_kernel;', unclear.replace('part', 'facade_kernel')),
            ('mod one { #[cfg(windows)] extern crate self as facade_kernel; }',
             unclear.replace('part', 'facade_kernel')),
            ('mod one { #[cfg(windows)] extern crate std as facade_kernel; }',
             unclear.replace('part', 'facade_kernel')),
            ('fn f() { use std::process::id as facade_kernel; facade_kernel::runtime::Agent }',
             unclear.replace('part', 'facade_kernel'), REFUSED),
            ('mod one {}\nfn f() { use one as facade_kernel; }',),
            ('fn f() { #[cfg(windows)] use ::facade_kernel; }',),
            ('use facade_kernel::catalog as part;\nfn part() {}',),
            ('use facade_kernel::catalog as part;\nfn f() { #[inline] use facade_kernel::catalog::Cli as part; }',),
            ('#[cfg(unix)] use facade_kernel::catalog::Cli as part;\n#[cfg(windows)] use std::fs::File as part;',),
            ('#[cfg(unix)] use one as part;\n#[cfg(windows)] use two as part;\nmod one {}\nmod two {}',),
        ):
            self.check_drivers(source, *expected)
        self.divide_kernel()
        self.write('framework/crates/kernel/src/lib.rs',
                   f'{SOURCES["kernel/src/lib.rs"]}fn f() {{ use std::process::id as runtime; }}')
        self.assertIn('framework/crates/kernel/src/lib.rs:4: kernel: runtime has more than one meaning here. '
                      'Give each import its own name.', self.found())

    def test_one_list_decides_who_may_use_a_name(self):
        self.divide_kernel()
        kernel = self.model['islands']['kernel']['islands']
        names = kernel['catalog']['gives'][0]['names']
        kernel['runtime']['islands'] = {'agent': {'does': 'Types.', 'uses': ['kernel/catalog']}}
        names['kernel/runtime'] += ['catalog::List']
        self.write_model()
        self.write('framework/crates/kernel/src/runtime/agent.rs', 'use crate::catalog::{Cli, List};')
        self.assertEqual(self.found(), [])
        names['kernel/runtime/agent'] = ['catalog::Cli']
        self.write_model()
        self.assertEqual(self.found(), [
            'framework/crates/kernel/src/runtime/agent.rs:1: kernel/runtime/agent: '
            'no contract allows access to kernel::catalog::List',
            'kernel/catalog: no code in kernel/runtime uses catalog::List. Remove it from gives.names.',
        ])
        self.model['islands']['kernel']['gives'] = [{'names': {'drivers': ['catalog::Cli']}, **CONTRACT}]
        names['kernel/runtime/agent'] += names.pop('kernel/runtime')[1:]
        self.write_model()
        self.assertIn('kernel: no code in drivers uses catalog::Cli. Remove it from gives.names.', self.found())

    def test_the_members_open_to_other_islands_must_be_listed(self):
        def check(source, *expected):
            with self.subTest(source=source):
                self.write('framework/crates/kernel/src/catalog.rs', source)
                self.assertEqual(self.found(), list(expected))

        def unlisted(giver, member):
            return (f'{giver}: catalog::Cli::{member} is open to other islands. '
                    'List it in members or narrow its visibility.')

        members = ('pub const fn name<const N: usize>() -> *const u8 {} pub(crate) const SIZE: Size = Size { a }; '
                   'pub(crate) async fn rule() {} pub(super) fn keys() {} pub(self) fn list() {} fn find() {}')
        struct = (f'pub struct Cli<T>;\nimpl<T: Fn() -> u8> Cli<{{ N > 1 }}> where T: Copy {{ {members} }}\n'
                  'impl Drop for Cli { fn drop() {} }')
        for source in (
            struct,
            f'mod part {{ use super::Cli; impl Cli {{ {members} }} }}\npub struct Cli;',
            f'pub struct Cli;\ntype Short = Cli;\nimpl Short {{ {members} }}',
            f'pub struct Cli;\ntype Short<T> where T: Iterator<Item = u8> = (Cli);\nimpl Short<T> {{ {members} }}',
            f'mod part {{ pub struct Program; impl Program {{ {members} }} }}\npub type Cli = part::Program;',
            f'macro_rules! cli {{ ($($a:ident)*) => {{ $(struct $a;)* impl Cli {{ {members} }} pub struct Cli; }} }}',
            f'macro_rules! cli {{ ($($a:ident)*) => {{ pub struct Cli; $(impl Cli {{ {members} }})* }} }}',
            f'pub struct Cli;\nmacro_rules! add {{ (impl) => (impl Cli {{ {members} }}); (trait Name) => {{}} }}',
            f'pub struct Cli;\nmacro_rules! add {{ (impl) => [impl Cli {{ {members} }}]; (trait Name) => () }}',
            'pub trait Cli { type Name; fn name(&self); }',
            'pub trait Cli { const name: u8; }',
        ):
            check(source, unlisted('kernel', 'name'))
        check('pub struct Cli;\nimpl Cli { pub fn union() {} pub const r#async: u8 = 1; }',
              unlisted('kernel', 'async'), unlisted('kernel', 'union'))
        check('pub struct Cli;\nfn f() { struct Part; impl Part { pub fn name() {} } }')
        for name, more in (('Part', ''), ('$name', ''), ('Both', 'type Both = (Cli, u8);'),
                           ('Any', 'type Any = dyn Cli;')):
            self.write('framework/crates/kernel/src/catalog.rs', f'pub struct Cli; {more}\nmacro_rules! add '
                       f'{{ ($name:ident) => {{ impl {name} {{ pub fn name() {{}} }} }} }}')
            with self.assertRaisesRegex(Unreadable, 'catalog.rs:2: cannot resolve the type of this impl'):
                self.found()
        self.model['islands']['kernel']['members'] = {'catalog::Cli': ['name', 'rule']}
        self.write_model()
        check(struct, 'kernel: catalog::Cli::rule is in members but not open to other islands. Remove it from members.')
        self.model['islands']['kernel']['members'] = {'catalog::Cli': ['name'], 'home::Home': ['find']}
        self.write_model()
        check(struct, 'kernel: home::Home is in members but not in gives.names')
        self.divide_kernel()
        del self.model['islands']['kernel']['members']
        self.write_model()
        opened = ['SIZE', 'keys', 'name', 'rule']
        check(struct, *(unlisted('kernel/catalog', member) for member in opened))
        self.model['islands']['kernel']['islands']['catalog']['members'] = {'catalog::Cli': opened}
        self.write_model()
        check(struct)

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

    def test_paths_between_siblings_with_boundaries_require_a_contract(self):
        self.divide_kernel()
        self.write('framework/crates/kernel/src/catalog.rs', 'macro_rules! list { () => {} }')
        self.write('framework/crates/kernel/src/home.rs', 'macro_rules! mark { () => {} }')
        parent = "belongs to the layer of kernel. A child island cannot use items defined in an ancestor's layer."
        for source in ('', 'use super::catalog::Cli;', 'use crate::catalog::Cli as Program;', 'use self::Agent;',
                       'use super::catalog;', 'use crate as kernel;',
                       'use crate::{home, runtime::Agent};', 'pub(in crate::runtime) fn f() {}', 'crate::mark!();',
                       'mod part { use super::super::{catalog::Cli, home::find}; use super::Agent; }',
                       '#[macro_export]\nmacro_rules! mark { () => { $crate::mark_now() } }',
                       '#[cfg(test)]\nmod tests { use crate::{Kernel, catalog::List}; }', '// crate::Kernel'):
            self.check_runtime(source)
        self.check_runtime('use crate::catalog::{Cli, List};',
                           'kernel/runtime: no contract allows access to kernel::catalog::List')
        self.check_runtime('crate::list!();', 'kernel/runtime: no contract allows access to kernel::catalog::list')
        self.check_runtime('use super::catalog;\nfn f() { catalog::List }',
                           'kernel/runtime: no contract allows access to kernel::catalog::List')
        for source in ('use crate::Kernel;', 'mod part { use super::super::Kernel; }',
                       'use crate as kernel;\nfn f() { kernel::Kernel }'):
            self.check_runtime(source, f'kernel/runtime: kernel::Kernel {parent}')
        self.check_runtime('use super::*;', f'kernel/runtime: kernel::* {parent}')
        self.write('framework/crates/kernel/src/lib.rs', f'{SOURCES["kernel/src/lib.rs"]}extern crate self as whole;')
        self.check_runtime('use whole::catalog::{Cli, List};',
                           'kernel/runtime: no contract allows access to kernel::catalog::List')

    def test_the_page_lists_the_child_islands_of_each_crate(self):
        self.divide_kernel()
        self.model['islands']['kernel']['islands']['runtime']['islands'] = {'agent': {'does': 'Types.'}}
        self.write_model()
        page = (self.root / 'docs/framework/islands/architecture.md').read_text(encoding='utf-8')
        self.assertTrue(page.endswith(' | none |\n\nThe [kernel](kernel.md) crate has these child islands:\n\n'
                                      '- `kernel/runtime`: Runs.\n  - `kernel/runtime/agent`: Types.\n'
                                      '- `kernel/catalog`: Lists.\n- `kernel/home`: Finds the home.\n'
                                      '<!-- end generated: islands -->\nAfter.\n'))

    def test_a_child_with_a_boundary_must_declare_its_dependencies(self):
        self.divide_kernel()
        kernel = self.model['islands']['kernel']['islands']
        del kernel['runtime']['uses'], kernel['catalog']['gives'][0]['names']['kernel/runtime']
        self.write_model()
        self.write('framework/crates/kernel/src/runtime.rs', SOURCES['kernel/src/runtime.rs'])
        self.write('framework/crates/kernel/src/catalog.rs', 'use crate::runtime::Agent;')
        self.write('framework/crates/kernel/src/lib.rs',
                   f'{SOURCES["kernel/src/lib.rs"]}use catalog::List;\nuse crate::runtime::Agent;')
        self.write('framework/crates/kernel/src/keys.rs')
        self.assertEqual(self.found(), [
            'framework/crates/kernel/src/catalog.rs:1: kernel/catalog: the uses list does not cover kernel/runtime',
            'framework/crates/kernel/src/keys.rs: none of the child islands listed by kernel covers this file',
        ])
        self.model['islands']['daemon']['islands'] = {'bus': {'does': 'Passes on.', 'uses': []}}
        self.write_model()
        self.write('framework/crates/daemon/src/bus.rs', 'use facade_kernel::runtime::Agent;')
        self.assertIn('framework/crates/daemon/src/bus.rs:1: daemon/bus: the uses list does not cover kernel',
                      self.found())

    def test_siblings_cannot_depend_on_each_other_in_a_cycle(self):
        self.divide_kernel()
        self.model['islands']['kernel']['islands']['keys'] = {'does': 'Reads keys.'}
        self.write_model()
        names = {'runtime': 'runtime::Agent', 'home': 'home::find', 'keys': 'keys::Key'}

        def step(here, used):
            return (f'kernel/{here}: kernel::{names[used]} belongs to kernel/{used}, which depends directly or '
                    f'indirectly on kernel/{here}. Dependencies between siblings must not form a cycle.')

        def upward(file):
            return ('kernel/runtime: kernel::home::find belongs to kernel/home, which depends directly or indirectly '
                    'on the layer of kernel. Because kernel/runtime has a boundary, it cannot use kernel/home. '
                    f'See framework/crates/kernel/src/{file}:1.')

        runtime, home, keys, layer = (f'use crate::{name};' for name in (*names.values(), 'Kernel'))
        for in_runtime, in_home, in_keys, *expected in (
            (home, 'use crate::catalog::List;', ''),
            (home, keys, ''),
            (home, f'#[cfg(test)]\nmod tests {{ {runtime} }}', ''),
            (home, runtime, '', step('home', 'runtime'), step('runtime', 'home')),
            (home, keys, runtime, step('home', 'keys'), step('keys', 'runtime'), step('runtime', 'home')),
            # Neither home nor keys has a boundary. Runtime can still use home, which does not depend on runtime.
            (home, keys, home, step('home', 'keys'), step('keys', 'home')),
            (home, layer, '', upward('home.rs')),
            (home, keys, layer, upward('keys.rs')),
            ('', keys, layer),
        ):
            self.write('framework/crates/kernel/src/home.rs', in_home)
            self.write('framework/crates/kernel/src/keys.rs', in_keys)
            self.check_runtime(in_runtime, *expected)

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
            ('[target."cfg(unix)".dependencies]\nfacade-drivers = { workspace = true, optional = true }\n'
             '[features]\ntest-support = ["dep:facade-drivers"]\n',),
            ('[target."cfg(unix)".dependencies]\nfacade-drivers = { workspace = true, optional = true }\n'
             '[features]\ntest-support = ["facade-drivers"]\n', drivers,
             'drivers is in framework/islands.json but not in Cargo.toml (tests_use)'),
            ('[target."cfg(unix)".dependencies]\nfacade-drivers = { workspace = true, optional = true }\n'
             '[features]\ntest-support = ["dep:facade-drivers"]\nperf = ["facade-drivers/perf"]\n', drivers,
             'drivers is in framework/islands.json but not in Cargo.toml (tests_use)'),
            ('[features]\nperf = ["facade-kernel/test-support"]\n',
             'feature perf enables test-support. Only tests may enable it.'),
            ('[lib]\npath = "code/lib.rs"\n', 'move code/lib.rs under src/ so the checker can read it'),
        ):
            with self.subTest(more=more):
                self.write('framework/crates/daemon/Cargo.toml', manifest + more)
                self.assertEqual(self.found(), [f'daemon: {problem}' for problem in expected])

    def test_unreadable_source_stops_the_check_and_reports_the_location(self):
        for source, sign in (('macro_rules! m {\n($($i:ident)*) => { use facade_kernel::{$($i),*}; }\n}', "3: .*'\\$'"),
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
            (lambda: kernel['gives'][0]['names'].update(relay=['home::find']),
             'kernel: the contract names relay, but relay declares no dependency on kernel'),
            (lambda: kernel['gives'][0]['names'].update(nobody=['home::find']),
             'kernel: unknown island nobody in gives.names'),
            (lambda: kernel['gives'][1]['names'].update(daemon=['runtime::Agent']),
             'kernel: more than one entry allows daemon to use runtime::Agent'),
            (lambda: kernel['gives'][0]['names']['daemon'].append('catalog::*'),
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
            (lambda: self.divide_kernel() or kernel['islands'].update(typing={'does': 'Types.'}),
             'kernel/typing: no matching module under framework/crates/kernel/src'),
            (lambda: self.divide_kernel() or
             kernel['islands']['catalog']['gives'][0]['names']['drivers'].append('home::find'),
             'kernel/catalog: home::find in gives.names must start with catalog'),
            (lambda: islands['daemon'].update(islands={'bus': {'does': 'Passes on.', 'uses': ['kernel']}})
             or kernel['gives'][0]['names'].update({'daemon/bus': ['runtime::Agent']}),
             'kernel: invalid cross-crate target daemon/bus in gives.names. Use the crate name daemon.'),
            (lambda: self.divide_kernel() or kernel['islands']['catalog'].update(uses=['daemon']),
             'kernel/catalog: no contract allows access to any names from daemon',
             'kernel/catalog: the uses list of kernel must also cover daemon'),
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

    def test_every_listed_name_must_be_an_item_the_code_uses(self):
        names = self.model['islands']['kernel']['gives'][0]['names']['daemon']
        names += ['catalog::Cli', 'home']
        self.write_model()
        self.assertEqual(self.found(), [
            'kernel: no code in daemon uses catalog::Cli. Remove it from gives.names.',
            'kernel: home in gives.names is a module. List each item that daemon uses.',
        ])
        self.divide_kernel()
        self.write('framework/crates/kernel/src/runtime.rs')
        self.assertEqual(self.found(), [
            'kernel/catalog: no code in kernel/runtime uses catalog::Cli. Remove it from gives.names.',
            'kernel/runtime: no code uses kernel/catalog. Remove it from uses.',
        ])

    def test_island_pages_table_glossary_and_rule_schema_must_match_the_model(self):
        self.model['words']['run'] = 'Another meaning'
        self.model['rule_sections'] = ['program', 'keys']
        self.model['islands']['relay']['does'] = 'Something else.'
        self.write('framework/islands.json', json.dumps(self.model))
        (self.root / 'docs/framework/islands/relay.md').unlink()
        both = 'the rule section must appear in both framework/islands.json and framework/crates/kernel/schema.json ' \
               'or in neither'
        self.assertEqual(self.found(), [
            'relay: missing island page docs/framework/islands/relay.md',
            'docs/framework/islands/architecture.md: the generated island table or a child island list is missing or '
            'out of date. Check the table markers and run python3 -B ci/check_islands.py --write',
            'docs/framework/glossary.md: define run in exactly one row using the exact definition in '
            'framework/islands.json',
            f'keys: {both}',
            f'typing: {both}',
        ])


if __name__ == '__main__':
    unittest.main()
