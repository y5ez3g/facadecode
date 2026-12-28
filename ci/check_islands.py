"""Check the code and documentation against framework/islands.json (ARCH-21).

The file defines each island's responsibilities, boundaries and dependencies. It lists the names each island makes
available to each caller. The check covers these parts of the repository:

- crate folders, package names and dependencies, including platform-specific and build dependencies
- explicit Rust paths to items in other crates and in other islands of the same crate, excluding test-only code
- the location of each child island and whether the children cover every source file except their parent's root file
- files that crates include from outside their own folders
- section names in the CLI rule schema at framework/crates/kernel/schema.json
- the table and lists in docs/framework/islands/architecture.md and the definitions in docs/framework/glossary.md

The script assigns code to islands by source file and checks explicit Rust paths without resolving types. The
Scripts section of docs/framework/quality/testing.md lists the checks reviewers still need to make.

Run python3 -B ci/check_islands.py from the repository root. Add --write to regenerate the island table and the
lists of child islands before checking. The script reports each problem and exits with status 1 if it finds any.
If it finds no use of an allowed path or of a dependency declared by a child island, it prints only a note.
"""

import argparse
import json
import re
import sys
import tomllib
from collections import defaultdict
from functools import cached_property
from os.path import normpath
from pathlib import Path

from check_docs import prose_lines

ROOT = Path(__file__).resolve().parent.parent
MODEL = 'framework/islands.json'
CRATES = 'framework/crates'
SCHEMA = f'{CRATES}/kernel/schema.json'
PAGES = 'docs/framework/islands'
ARCHITECTURE = f'{PAGES}/architecture.md'
GLOSSARY = 'docs/framework/glossary.md'
TABLE = re.compile(r'(?<=<!-- generated: islands -->\n).*?(?=<!-- end generated: islands -->)', re.DOTALL)
# Crates use this feature to expose helpers only to tests.
TEST_FEATURE = 'test-support'
# Exclude the format version and the optional data for each CLI's `Driver` from the shared sections.
NO_SECTION = {'format', 'own'}

NOT_NESTED = r'[^*/]|\*(?!/)|/(?!\*)'
RAW_STRINGS = '|'.join(rf'[bc]?r{"#" * count}".*?"{"#" * count}' for count in range(6))
# Treat each comment or string as one token so paths inside it do not count as code.
TOKEN = re.compile(
    rf'//[^\n]*|/\*(?:{NOT_NESTED}|/\*(?:{NOT_NESTED})*\*/)*\*/|/\*'
    rf'|{RAW_STRINGS}|[bc]?"[^"\\]*(?:\\.[^"\\]*)*"'
    r"|b?'(?:[^'\\\n]|\\(?:u\{[^}]*\}|x..|.))'|'(?:r#)?\w+"
    r'|(?:r#)?\w+|::|->|=>|\S',
    re.DOTALL,
)
STRING = re.compile(r'[bc]?r?#*"(.*)"#*', re.DOTALL)
WORD = re.compile(r'(?:r#)?[^\W\d]\w*')
PATH = re.compile(rf'{WORD.pattern}(?:::{WORD.pattern})*')
CLOSES = {'(': ')', '[': ']', '{': '}'}
# The first group ends at a semicolon. The second allows commas before the body. A comma can end other items.
TO_SEMICOLON = {'let', 'use', 'const', 'static', 'type'}
TO_BODY = {'fn', 'impl', 'struct', 'enum', 'union', 'trait', 'mod', 'unsafe', 'async', 'extern', 'macro_rules'}
# These tokens can continue the current item after a closing brace.
AFTER_BLOCK = {'=>', 'else', '.', '?', ',', ';'}
INCLUDES = {'include', 'include_str', 'include_bytes'}


class Unreadable(Exception):
    """Identify the token the checker could not parse and its location."""


def enabled(parts):
    """Return the names of the dependencies enabled by a Cargo feature."""
    return {part.removeprefix('dep:').split('/')[0] for part in parts}


def is_code(token):
    return token[:2] != '//' and token[-2:] != '*/'


class Source:
    """Represent a Rust file as tokens and pair each opening delimiter with its closing delimiter."""

    def __init__(self, file, root):
        self.file = file
        self.name = file.relative_to(root).as_posix()
        self.text = file.read_text(encoding='utf-8')
        # Pad both ends so the parser can inspect adjacent tokens without special cases.
        self.tokens = ['', *filter(is_code, TOKEN.findall(self.text)), '', '']
        self.pair = {}
        opened = []
        for at, token in enumerate(self.tokens):
            if token in ('"', "'", '/*'):
                raise self.unreadable(at)
            if token in CLOSES:
                opened.append(at)
            elif token in CLOSES.values():
                if not opened or CLOSES[self.tokens[opened[-1]]] != token:
                    raise self.unreadable(at)
                self.pair[at] = opened.pop()
                self.pair[self.pair[at]] = at
        if opened:
            raise self.unreadable(opened[-1])

    @cached_property
    def starts(self):
        """Where each token starts in the text."""
        return [match.start() for match in TOKEN.finditer(self.text) if is_code(match[0])]

    def place(self, at):
        """The file and line of a token."""
        line = self.text.count('\n', 0, self.starts[min(at, len(self.starts)) - 1]) + 1
        return f'{self.name}:{line}'

    def unreadable(self, at):
        return Unreadable(f'{self.place(at)}: cannot parse {self.tokens[at]!r} here. '
                          'Rewrite this construct so the checker can parse it.')

    def string(self, at):
        """The text of the string at `at`."""
        if match := STRING.fullmatch(self.tokens[at]):
            return match[1]
        raise self.unreadable(at)

    def condition(self, at):
        """Return the next token index and two flags for non-test builds.

        The first flag indicates whether the condition can be true and the second whether it can be false.
        """
        name, after = self.tokens[at], self.tokens[at + 1]
        if after == '=':
            return at + 3, (name, self.tokens[at + 2]) != ('feature', f'"{TEST_FEATURE}"'), True
        if after != '(':
            return at + 1, name not in ('test', 'false'), name != 'true'
        end = self.pair[at + 1]
        holds, fails = [], []
        at += 2
        while at < end:
            at, hold, fail = self.condition(at)
            holds.append(hold)
            fails.append(fail)
            at += self.tokens[at] == ','
        if name == 'not':
            return end + 1, *fails, *holds
        if name == 'any':
            return end + 1, any(holds), all(fails)
        if name == 'all':
            return end + 1, all(holds), any(fails)
        raise self.unreadable(end)

    def only_tests(self, start):
        """Return whether the attribute at `start` restricts the item or block to tests."""
        if self.tokens[start + 1] == 'cfg':
            return not self.condition(start + 3)[1]
        # #[test], or #[tokio::test] with or without arguments.
        name = start + 1
        while self.tokens[name + 1] == '::':
            name += 2
        return self.tokens[name] == 'test'

    def block_end(self, at):
        """Where the block around `at` ends."""
        while at < len(self.tokens) and self.tokens[at] not in CLOSES.values():
            at = self.pair.get(at, at) + 1
        return at

    def item_end(self, at):
        """Where the item, statement, field, parameter or match arm at `at` ends."""
        while self.tokens[at] == '#':
            at = self.pair[at + 1] + 1
        if self.tokens[at] == 'pub':
            at = self.pair.get(at + 1, at) + 1
        first = self.tokens[at]
        if first == 'const' and self.tokens[at + 1] in TO_BODY:
            first = 'fn'
        # The type of a field or parameter can have commas between angle brackets.
        typed, angles = self.tokens[at + 1] == ':', 0
        block = self.block_end(at)
        while at < block:
            token = self.tokens[at]
            if token == ';' or (token == ',' and not angles and first not in TO_SEMICOLON | TO_BODY):
                return at + 1
            angles += typed * ((token == '<') - (token == '>'))
            at = self.pair.get(at, at) + 1
            if token == '{' and first not in TO_SEMICOLON and self.tokens[at] not in AFTER_BLOCK:
                return at
        return at

    def drop_tests(self):
        """Replace test-only tokens with empty strings to preserve the other tokens' positions."""
        for at, token in enumerate(self.tokens):
            if token != '#':
                continue
            whole_block = self.tokens[at + 1] == '!'
            start = at + 1 + whole_block
            if self.tokens[start] == '[' and self.only_tests(start):
                after = self.pair[start] + 1
                end = self.block_end(after) if whole_block else self.item_end(after)
                self.tokens[at:end] = [''] * (end - at)

    def modules(self):
        """Yield (token index, file) for each module declared here and defined in a separate file."""
        beside = self.file.parent
        own = beside if self.file.name in ('mod.rs', 'lib.rs', 'main.rs') else self.file.with_suffix('')
        around = []
        for at, token in enumerate(self.tokens):
            if token != 'mod' or not WORD.fullmatch(self.tokens[at + 1]):
                continue
            around = [(name, end) for name, end in around if at < end]
            name = self.tokens[at + 1].removeprefix('r#')
            if self.tokens[at + 2] == '{':
                around.append((name, self.pair[at + 2]))
            elif self.tokens[at + 2] == ';':
                inside = own.joinpath(*(name for name, _ in around))
                given = [(inside if around else beside) / path for path in self.path_attributes(at)]
                # A module loaded through `#[path]` can have submodules next to its source file.
                usual = [folder / file for folder in (inside, beside) for file in (f'{name}.rs', f'{name}/mod.rs')]
                for file in given or [file for file in usual if file.is_file()][:1]:
                    yield at, Path(normpath(file))

    def path_attributes(self, at):
        """Return the module paths specified by `path` attributes, including those inside `cfg_attr`."""
        if self.tokens[at - 1] == ')':
            at = self.pair[at - 1]
        at -= self.tokens[at - 1] == 'pub'
        found = []
        while self.tokens[at - 1] == ']':
            end, at = at - 1, self.pair[at - 1] - 1
            found += [self.string(key + 2) for key in range(at, end) if self.tokens[key:key + 2] == ['path', '=']]
        return found

    def included(self):
        """Yield (token index, file) for each include macro, skipping paths that refer to `OUT_DIR`."""
        for at, token in enumerate(self.tokens):
            if token in INCLUDES and self.tokens[at + 1] == '!':
                start, end = at + 3, self.pair[at + 2]
                if '"OUT_DIR"' in self.tokens[start:end]:
                    continue
                if end - start - (self.tokens[end - 1] == ',') != 1:
                    raise self.unreadable(start)
                yield at, Path(normpath(self.file.parent / self.string(start)))

    def paths(self, crates):
        """Yield (token index, crate, path) for each reference, expanding grouped `use` declarations."""
        for at, token in enumerate(self.tokens):
            if token in crates:
                found = []
                if self.tokens[at + 1] == '::':
                    self.read_path(at + 2, (), found)
                for path in found or ['']:
                    yield at, token, path

    def module(self, src):
        """Return the path of this file's module from the crate root. The root itself has an empty path."""
        parts = self.file.relative_to(src).with_suffix('').parts
        return parts[:-1] if parts[-1] in ('mod', 'lib', 'main') else parts

    def own_names(self):
        """Yield each alias this crate declares with `extern crate self as`."""
        for at, token in enumerate(self.tokens):
            if token == 'self' and self.tokens[at - 2:at] == ['extern', 'crate']:
                yield self.tokens[at + 2]

    def crate_paths(self, src, names):
        """Yield the starting token index and the path from the crate root for each explicit path within this crate.

        `names` contains `crate` and any aliases declared with `extern crate self as`.
        """
        inline = [(at + 2, self.tokens[at + 1]) for at, token in enumerate(self.tokens)
                  if token == 'mod' and self.tokens[at + 2] == '{']
        for start, token in enumerate(self.tokens):
            if token in names and self.tokens[start + 1] == 'as':
                yield start, ''
            if token not in {'super', 'self', *names} or self.tokens[start + 1] != '::':
                continue
            # Skip paths already in progress and paths in visibility restrictions such as `pub(in crate::...)`.
            # Skip `$crate::` too. It refers to the crate that defines the macro, even when another crate invokes it.
            if self.tokens[start - 1] in ('::', '$') or self.tokens[start - 2:start] == ['(', 'in']:
                continue
            head, at = [*self.module(src), *(name for body, name in inline if body < start < self.pair[body])], start
            while self.tokens[at] in {'super', 'self', *names} and self.tokens[at + 1] == '::':
                head = {'self': head, 'super': head[:-1]}.get(self.tokens[at], [])
                at += 2
            found = []
            self.read_path(at, tuple(head), found)
            for path in found:
                yield start, path

    def macros(self, src):
        """Yield the name and module path of each `macro_rules!` macro defined in this file."""
        for at, token in enumerate(self.tokens):
            if token == 'macro_rules':
                yield self.tokens[at + 2], '::'.join((*self.module(src), self.tokens[at + 2]))

    def read_path(self, at, head, found):
        """Add the paths starting at `at` to `found` and return the index after the last one."""
        token = self.tokens[at]
        if token == '{':
            at += 1
            while self.tokens[at] != '}':
                at = self.read_path(at, head, found)
                if self.tokens[at] not in (',', '}'):
                    raise self.unreadable(at)
                at += self.tokens[at] == ','
            return at + 1
        if token == '$' and WORD.fullmatch(self.tokens[at + 1]):  # a macro argument, which can name any item
            found.append('::'.join((*head, '*')))
            return at + 2
        if token != '*' and not WORD.fullmatch(token):
            raise self.unreadable(at)
        path = head if token == 'self' else (*head, token)
        if self.tokens[at + 1] == '::' and self.tokens[at + 2] != '<':
            return self.read_path(at + 2, path, found)
        found.append('::'.join(path))
        return at + (3 if self.tokens[at + 1] == 'as' else 1)


def shipped(folder, build, root):
    """Return the crate's sources with test-only files excluded and test-only tokens blanked out."""
    files = [*sorted(folder.glob('src/**/*.rs')), *([folder / build] if build and (folder / build).is_file() else [])]
    sources = {file: Source(file, root) for file in files}
    declared = defaultdict(list)
    for file, source in sources.items():
        modules = list(source.modules())
        source.drop_tests()
        for at, module in modules:
            declared[module].append((file, not source.tokens[at]))
    # Exclude a file only if every declaration is test-only or belongs to a test-only file.
    tests = set()
    while more := {
        file for file, places in declared.items()
        if file not in tests and all(in_test or parent in tests for parent, in_test in places)
    }:
        tests |= more
    return [source for file, source in sources.items() if file not in tests]


# Each validator's docstring completes the message "{field} must be ...".
def text(value):
    """a nonempty string"""
    return isinstance(value, str) and value


def names(value):
    """a nonempty list of unique, nonempty strings"""
    return isinstance(value, list) and value and all(map(text, value)) and len(set(value)) == len(value)


def names_or_none(value):
    """a list of unique, nonempty strings or an empty list"""
    return value == [] or names(value)


def some(value):
    """a nonempty list"""
    return isinstance(value, list) and value


def named(value):
    """a nonempty object"""
    return isinstance(value, dict) and value


# A trailing question mark marks an optional field. Its value must still pass the validator.
FILE = {'levels': some, 'words': named, 'rule_sections': names, 'islands': named}
CRATE = {
    'does': text, 'never': text, 'uses': names_or_none, 'tests_use?': names,
    'gives?': some, 'shares?': some, 'islands?': named,
}
CHILD = {'does': text, 'never?': text, 'uses?': names_or_none, 'gives?': some, 'islands?': named}
# Any of these fields gives a child island a boundary. Otherwise its code counts as part of its parent.
BOUNDARY = {'uses', 'gives', 'islands'}
CONTRACT = {'to': names, 'for': text, 'names': names, 'promises': text, 'on_error': text}
SHARE = {'file': text, 'with': names, 'for': text, 'on_error': text}


def field_problems(where, part, fields):
    """Return errors for missing, unknown or invalid fields in this object."""
    if not isinstance(part, dict):
        return [f'{where}: must be an object']
    known = {field.removesuffix('?'): fits for field, fits in fields.items()}
    wrong = {field: fits for field, fits in known.items() if field in part and not fits(part[field])}
    return [
        *(f'{where}: {field} is missing' for field in fields if field[-1] != '?' and field not in part),
        *(f'{where}: unknown field {field}' for field in part if field not in known),
        *(f'{where}: {field} must be {fits.__doc__}' for field, fits in wrong.items()),
    ]


def island_problems(name, island, fields):
    """Check the fields of an island, its contracts, shared files and child islands."""
    if found := field_problems(name, island, fields):
        return found
    for contract in island.get('gives', []):
        found += field_problems(f'{name}: a contract', contract, CONTRACT)
    for share in island.get('shares', []):
        found += field_problems(f'{name}: a shared file', share, SHARE)
    for child, part in island.get('islands', {}).items():
        found += island_problems(f'{name}/{child}', part, CHILD)
    return found


def form_problems(model):
    """Check the structure of islands.json and the types of its fields."""
    if found := field_problems(MODEL, model, FILE):
        return found
    if not all(map(names, model['levels'])):
        return [f'{MODEL}: each level must be {names.__doc__}']
    return [problem for name, island in model['islands'].items() for problem in island_problems(name, island, CRATE)]


def all_islands(part, inside=''):
    """Yield (name, island) for each island, using full names such as kernel/runtime for nested islands."""
    for name, island in part.get('islands', {}).items():
        yield inside + name, island
        yield from all_islands(island, f'{inside}{name}/')


def within(name, other):
    """Return whether `name` identifies `other` itself or one of its descendants."""
    return f'{name}/'.startswith(f'{other}/')


def crate_of(name):
    return name.split('/')[0]


def outward(name):
    """Return the island followed by its ancestors, from its parent up to the crate."""
    parts = name.split('/')
    return ['/'.join(parts[:end]) for end in range(len(parts), 0, -1)]


def innermost(crate, path, among):
    """Return the innermost island in `among` that contains `path`, or the crate if none does."""
    return next((name for name in outward('/'.join((crate, *path))) if name in among), crate)


def listed(used, island):
    """Return whether the island's `uses` list includes `used` or one of its ancestors."""
    return any(within(used, other) for other in island.get('uses', []))


def branches(*names):
    """Return the two branches immediately below the islands' nearest common ancestor.

    If one of the islands is that ancestor, return its name to represent its own layer.
    """
    parts = [name.split('/') for name in names]
    common = next((at for at, (one, other) in enumerate(zip(*parts)) if one != other), min(map(len, parts)))
    return ['/'.join(part[:common + 1]) for part in parts]


def followed(uses):
    """Return each island's direct and indirect dependencies."""
    for _ in uses:
        uses = {name: used.union(*(uses.get(other, ()) for other in used)) for name, used in uses.items()}
    return uses


def fit_problems(model):
    """Check that island levels, dependencies and contracts agree."""
    found = []
    islands = dict(all_islands(model))
    levels = [name for level in model['levels'] for name in level]
    for name in sorted({*levels, *model['islands']}):
        if levels.count(name) != 1 or name not in model['islands']:
            found.append(f'{name}: define this island and list it at exactly one level')
    given = defaultdict(list)
    for giver, island in islands.items():
        module = '::'.join(giver.split('/')[1:])
        for contract in island.get('gives', []):
            for path in contract['names']:
                if not PATH.fullmatch(path):
                    found.append(f'{giver}: invalid path {path!r} in gives.names')
                elif module and not f'{path}::'.startswith(f'{module}::'):
                    found.append(f'{giver}: {path} in gives.names must start with {module}')
            for user in contract['to']:
                given[giver, user] += contract['names']
                if '/' in user and crate_of(user) != crate_of(giver):
                    found.append(f'{giver}: invalid cross-crate target {user} in gives.to. '
                                 f'Use the crate name {crate_of(user)}.')
        for share in island.get('shares', []):
            for user in share['with']:
                if user not in islands:
                    found.append(f'{giver}: unknown island {user} in shares.with')
    for (giver, user), paths in given.items():
        if user not in islands:
            found.append(f'{giver}: unknown island {user} in gives.to')
        elif not any(within(giver, used) for used in islands[user].get('uses', [])):
            found.append(f'{giver}: the contract names {user}, but {user} declares no dependency on {giver}')
        for path in sorted({*paths}):
            if paths.count(path) > 1 or any(path.startswith(f'{other}::') for other in paths):
                found.append(f'{giver}: more than one entry allows {user} to use {path}')
    depth = {name: number for number, level in enumerate(model['levels']) for name in level}
    reach = {}
    for name, island in islands.items():
        uses, tests = island.get('uses', []), island.get('tests_use', [])
        reach[name] = {*uses}
        for used in [*uses, *tests]:
            if used not in islands or within(used, name) or within(name, used):
                found.append(f'{name}: invalid dependency {used}. An island cannot depend on itself, its ancestors, '
                             'its descendants or an unknown island.')
        for used in uses:
            if used in tests:
                found.append(f'{name}: {used} appears in both uses and tests_use')
            if name in depth and used in depth and depth[used] <= depth[name]:
                found.append(f'{name}: dependency {used} must be at a lower level')
            if not any(within(giver, used) and (within(name, user) or within(user, name)) for giver, user in given):
                found.append(f'{name}: no contract allows access to any names from {used}')
            parent = name.rpartition('/')[0]
            if parent and not within(used, parent) and not listed(used, islands[parent]):
                found.append(f'{name}: the uses list of {parent} must also cover {used}')
    # Levels prevent cycles between crates. Follow indirect dependencies to find cycles within a crate.
    reach = followed(reach)
    return found + [f'{name}: circular dependency through other islands'
                    for name in islands if '/' in name and name in reach[name]]


class Crate:
    """Read a crate's manifest and track its dependencies, their local names and any errors."""

    def __init__(self, folder, shared):
        self.folder = folder
        self.manifest = tomllib.loads((folder / 'Cargo.toml').read_text(encoding='utf-8'))
        self.problems = []
        self.names = {}
        self.uses, self.tests_use = set(), set()
        features = self.manifest.get('features', {})
        others = [enabled(parts) for feature, parts in features.items() if feature != TEST_FEATURE]
        # Without `dep:`, Cargo creates a feature named after the dependency. Other crates can enable that feature
        # directly.
        named = {part.removeprefix('dep:') for part in features.get(TEST_FEATURE, []) if part.startswith('dep:')}
        self.only_in_tests = named.difference(*others)
        for part in (self.manifest, *self.manifest.get('target', {}).values()):
            for kind in ('dependencies', 'build-dependencies', 'dev-dependencies'):
                for key, entry in part.get(kind, {}).items():
                    self.depend(key, entry, kind == 'dev-dependencies', shared)
        self.tests_use -= {*self.uses, folder.name}
        package = self.manifest['package']['name']
        if package not in (folder.name, f'facade-{folder.name}'):
            self.problems.append(f'invalid package name {package}. Use {folder.name} or facade-{folder.name}.')
        for target in (self.manifest.get('lib', {}), *self.manifest.get('bin', [])):
            if not target.get('path', 'src/').startswith('src/'):
                self.problems.append(f'move {target["path"]} under src/ so the checker can read it')
        for feature, parts in features.items():
            if feature != TEST_FEATURE and any(part.split('/')[-1] == TEST_FEATURE for part in parts):
                self.problems.append(f'feature {feature} enables {TEST_FEATURE}. Only tests may enable it.')

    def depend(self, key, entry, for_tests, shared):
        """Record a dependency on another crate in this repository."""
        entry, folder = entry if isinstance(entry, dict) else {}, self.folder
        # A crate's test helpers may need an optional dependency enabled only by `test-support`.
        for_tests = for_tests or entry.get('optional', False) and key in self.only_in_tests
        features = entry.get('features', [])
        if entry.get('workspace'):
            entry, folder = shared[key] if isinstance(shared[key], dict) else {}, self.folder.parent.parent
            features = [*features, *entry.get('features', [])]
        if 'path' not in entry:
            return
        target = Path(normpath(folder / entry['path']))
        if target.parent != self.folder.parent:
            self.problems.append(f'dependency {key} points outside the island crates')
            return
        if entry.get('package', key) != key:
            self.problems.append(f'use {entry["package"]} as the dependency name. Remove the alias {key}.')
        if TEST_FEATURE in features and not for_tests:
            self.problems.append(f'only test dependencies may enable {TEST_FEATURE} for {target.name}')
        self.names[key.replace('-', '_')] = target.name
        (self.tests_use if for_tests else self.uses).add(target.name)


def crate_problems(model, root):
    """Return the manifest and workspace errors along with the crates to check."""
    workspace = tomllib.loads((root / 'framework/Cargo.toml').read_text(encoding='utf-8'))['workspace']
    members = {member.removeprefix('crates/') for member in workspace['members'] if member.startswith('crates/')}
    # Exclude scenario tests and vendored crates from the island definitions.
    found = [
        f'framework/{member}: workspace crates belong under {CRATES}. '
        'Only framework/tests and crates under framework/vendor/ are exempt.'
        for member in workspace['members'] if not member.startswith(('crates/', 'vendor/')) and member != 'tests'
    ]
    folders = {manifest.parent.name: manifest.parent for manifest in (root / CRATES).glob('*/Cargo.toml')}
    for name in sorted({*folders, *members, *model['islands']}):
        if name not in folders or name not in members or name not in model['islands']:
            found.append(f'{name}: expected matching entries in framework/crates, workspace.members and islands.json')
    shared = workspace.get('dependencies', {})
    crates = {name: Crate(folders[name], shared) for name in model['islands'] if name in folders}
    for name, crate in crates.items():
        found += [f'{name}: {problem}' for problem in crate.problems]
        for field, actual in (('uses', crate.uses), ('tests_use', crate.tests_use)):
            for other in sorted(actual.symmetric_difference(model['islands'][name].get(field, []))):
                has, lacks = ('Cargo.toml', MODEL) if other in actual else (MODEL, 'Cargo.toml')
                found.append(f'{name}: {other} is in {has} but not in {lacks} ({field})')
    return found, crates


def left_out(crate, path, islands):
    """Return the first island whose list of children omits a module on this path, or None."""
    name = crate
    for part in path:
        if 'islands' not in islands[name]:
            return None
        if f'{name}/{part}' not in islands:
            return name
        name += f'/{part}'
    return None


class Contracts:
    """Check paths against contracts and track which permissions the code uses."""

    def __init__(self, islands):
        self.islands = islands
        self.bounded = {name for name, island in islands.items() if BOUNDARY & island.keys()}
        self.given = defaultdict(set)
        for giver, island in islands.items():
            for contract in island.get('gives', []):
                for user in contract['to']:
                    self.given[user, crate_of(giver)].update(contract['names'])
        self.unused = {pair: {*paths} for pair, paths in self.given.items()}
        self.reached = set()
        self.links = defaultdict(dict)

    def problem(self, here, giver, path):
        """Return the reason `here` cannot use `path` in crate `giver`, or None if access is allowed."""
        target, parts = giver, path.split('::')
        if giver == crate_of(here):
            target = innermost(giver, parts, self.bounded)
            if within(target, here):
                return None
            if within(here, target):
                # A child can use an ancestor's children that have no boundary. It cannot use the ancestor's own layer.
                if innermost(giver, parts, self.islands) != target:
                    return None
                item = f'{giver}::{path}' if path else f'the entire {giver} crate'
                return (f'{item} belongs to the layer of {target}. '
                        "A child island cannot use items defined in an ancestor's layer.")
        self.reached.add((here, target))
        if '/' in here and not listed(target, self.islands[here]):
            return f'the uses list does not cover {target}'
        # A contract that grants access to an island also covers its descendants.
        allowed = {name for island in outward(here) for name in self.given.get((island, giver), ())}
        if covers := {name for name in allowed if f'{path}::'.startswith(f'{name}::')}:
            for island in outward(here):
                self.unused.get((island, giver), set()).difference_update(covers)
            return None
        whole = path.removesuffix('*').removesuffix('::')
        if not whole:
            return f'reference to the entire {giver} crate. Specify the path to each item you use.'
        if parts := sorted(name for name in allowed if name.startswith(f'{whole}::')):
            return f'reference to the entire {giver}::{whole} module. Use only the allowed paths ({", ".join(parts)}).'
        return f'no contract allows access to {giver}::{path}'

    def link(self, place, here, path):
        """Record the first path from one branch of this crate to another, even if either branch has no boundary."""
        crate = crate_of(here)
        here, used = branches(here, innermost(crate, path.split('::'), self.islands))
        if here != used:
            self.links[here].setdefault(used, (place, f'{crate}::{path}'))

    def cycles(self):
        """Check dependencies between siblings.

        Report each dependency in a cycle once, whether or not the siblings have boundaries. For each remaining
        dependency, report a violation if a child with a boundary uses a sibling without a boundary and that sibling
        depends directly or indirectly on their parent's layer.
        """
        siblings = {here: {used for used in uses if used.rpartition('/')[0] == here.rpartition('/')[0]}
                    for here, uses in self.links.items()}
        reach, found = followed(siblings), []
        for here, uses in self.links.items():
            layer = here.rpartition('/')[0]
            for used, (place, path) in uses.items():
                if used not in siblings[here]:
                    continue
                beyond = {used, *reach.get(used, ())}
                upward = sorted(name for name in beyond if layer in self.links.get(name, ()))
                if here in beyond:
                    found.append(f'{place}: {here}: {path} belongs to {used}, which depends directly or indirectly on '
                                 f'{here}. Dependencies between siblings must not form a cycle.')
                elif upward and here in self.bounded and used not in self.bounded:
                    found.append(f'{place}: {here}: {path} belongs to {used}, which depends directly or indirectly on '
                                 f'the layer of {layer}. Because {here} has a boundary, it cannot use {used}. '
                                 f'See {self.links[upward[0]][layer][0]}.')
        return found

    def notes(self):
        """List unused permissions for paths and unused dependencies declared by child islands."""
        names = [
            f'no use of {giver}::{path} found in {user}'
            for (user, giver), paths in self.unused.items() for path in sorted(paths)
        ]
        return names + [
            f'no use of {used} found in {name}'
            for name in sorted(self.bounded) if '/' in name for used in self.islands[name].get('uses', [])
            if not any(within(here, name) and within(target, used) for here, target in self.reached)
        ]


def code_problems(model, crates, root):
    """Report disallowed paths and mismatches in file sharing. List unused permissions separately."""
    found = []
    islands = dict(all_islands(model))
    contracts, shared = Contracts(islands), set()
    for giver, island in islands.items():
        for share in island.get('shares', []):
            shared.update((user, root / CRATES / giver / share['file']) for user in share['with'])
        crate, *children = giver.split('/')
        module = root.joinpath(CRATES, crate, 'src', *children)
        if children and not module.is_dir() and not module.with_suffix('.rs').is_file():
            found.append(f'{giver}: no matching module under {CRATES}/{crate}/src')
    missing = {*shared}
    for user, crate in crates.items():
        src = crate.folder / 'src'
        sources = shipped(crate.folder, crate.manifest['package'].get('build', 'build.rs'), root)
        divided = [source for source in sources if 'islands' in islands[user] and src in source.file.parents]
        own_names = {'crate', *(name for source in divided for name in source.own_names())}
        macros = dict(macro for source in divided for macro in source.macros(src))
        for source in sources:
            for at, file in (*source.modules(), *source.included()):
                missing.discard((user, file))
                if crate.folder not in file.parents and (user, file) not in shared:
                    outside = file.relative_to(root).as_posix()
                    found.append(f'{source.place(at)}: {user}: no island shares {outside} with this crate')
            here, paths = user, [(at, crate.names[word], path) for at, word, path in source.paths(crate.names)]
            if source in divided:
                module = source.module(src)
                here = innermost(user, module, contracts.bounded)
                for at, path in source.crate_paths(src, own_names):
                    path = macros.get(path, path)
                    paths.append((at, user, path))
                    contracts.link(source.place(at), innermost(user, module, islands), path)
                if name := left_out(user, module, islands):
                    found.append(f'{source.name}: none of the child islands listed by {name} covers this file')
            for at, giver, path in paths:
                if problem := contracts.problem(here, giver, path):
                    found.append(f'{source.place(at)}: {here}: {problem}')
    for user, file in sorted(missing):
        found.append(f'{user}: no reference found to the shared file {file.relative_to(root).as_posix()}')
    return found + contracts.cycles(), contracts.notes()


def table(model):
    """Generate the island table and the lists of child islands for the architecture page."""
    rows = ['| Level | Island | Does | Never | Uses |', '| --- | --- | --- | --- | --- |']
    for number, level in enumerate(model['levels'], 1):
        for name in level:
            island = model['islands'][name]
            uses = ', '.join(island['uses']) or 'none'
            if 'tests_use' in island:
                uses += f'; in tests also {", ".join(island["tests_use"])}'
            height = len(model['levels']) - number
            rows.append(f'| {height} | [{name}]({name}.md) | {island["does"]} | {island["never"]} | {uses} |')
    for name, island in all_islands(model):
        if '/' in name:
            rows.append('  ' * (name.count('/') - 1) + f'- `{name}`: {island["does"]}')
        elif 'islands' in island:
            rows += ['', f'The [{name}]({name}.md) crate has these child islands:', '']
    return '\n'.join(rows) + '\n'


def document_problems(model, root):
    """Check the island pages, generated table and lists, glossary and CLI rule schema against islands.json."""
    found = []
    for name in model['islands']:
        if not (root / PAGES / f'{name}.md').is_file():
            found.append(f'{name}: missing island page {PAGES}/{name}.md')
    written = TABLE.search((root / ARCHITECTURE).read_text(encoding='utf-8'))
    if written is None or written[0] != table(model):
        found.append(f'{ARCHITECTURE}: the generated island table or a child island list is missing or out of date. '
                     'Check the table markers and run python3 -B ci/check_islands.py --write')
    meanings = defaultdict(list)
    for _, line in prose_lines((root / GLOSSARY).read_text(encoding='utf-8')):
        word, *cells = line.removeprefix('| ').split(' | ')
        meanings[word] += cells[:1]
    for word, meaning in model['words'].items():
        if meanings[word] != [meaning]:
            found.append(f'{GLOSSARY}: define {word} in exactly one row using the exact definition in {MODEL}')
    sections = json.loads((root / SCHEMA).read_text(encoding='utf-8'))['properties'].keys() - NO_SECTION
    for section in sorted(sections.symmetric_difference(model['rule_sections'])):
        found.append(f'{section}: the rule section must appear in both {MODEL} and {SCHEMA} or in neither')
    return found


def once(pairs):
    """Reject duplicate keys before Python's JSON decoder can silently keep the last value."""
    keys = [key for key, _ in pairs]
    if twice := sorted({key for key in keys if keys.count(key) > 1}):
        raise ValueError(f'multiple entries for {", ".join(twice)} in the same JSON object')
    return dict(pairs)


def read_model(root):
    try:
        return json.loads((root / MODEL).read_text(encoding='utf-8'), object_pairs_hook=once)
    except ValueError as error:
        raise Unreadable(f'{MODEL}: {error}') from error


def problems(root=ROOT):
    """Return errors and nonfatal notes separately."""
    model = read_model(root)
    if found := form_problems(model) or fit_problems(model):
        return found, []
    in_crates, crates = crate_problems(model, root)
    in_code, notes = code_problems(model, crates, root)
    return [*in_crates, *in_code, *document_problems(model, root)], notes


def write_table(root=ROOT):
    page = root / ARCHITECTURE
    rows = table(read_model(root))
    page.write_text(TABLE.sub(lambda _: rows, page.read_text(encoding='utf-8')), encoding='utf-8', newline='\n')


def main():
    parser = argparse.ArgumentParser(
        description="Check Facade Framework's code and documentation against framework/islands.json.",
    )
    parser.add_argument('--write', action='store_true',
                        help='regenerate the island table and lists of child islands '
                             f'in {ARCHITECTURE} before checking')
    arguments = parser.parse_args()
    try:
        if arguments.write:
            write_table()
        found, notes = problems()
    except Unreadable as error:
        found, notes = [str(error)], []
    for note in notes:
        print(f'note: {note}')
    for problem in found:
        print(problem)
    return 1 if found else 0


if __name__ == '__main__':
    sys.exit(main())
