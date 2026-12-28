"""Check the code and documentation against framework/islands.json (ARCH-21).

The file defines each island's responsibilities, boundaries and dependencies. It lists the items each island makes
available to each caller, and the functions and constants that these types and traits open to other islands. The check
covers these parts of the repository:

- crate folders, package names and dependencies, including platform-specific and build dependencies
- Rust paths to items in other crates and in other islands of the same crate, excluding test-only code
- the functions and constants that the types and traits an island gives open to other islands
- the location of each child island and whether the children cover every source file except their parent's root file
- files that crates include from outside their own folders
- section names in the CLI rule schema at framework/crates/kernel/schema.json
- the table and lists in docs/framework/islands/architecture.md and the definitions in docs/framework/glossary.md

The script assigns code to islands by source file. It follows each path through `use` declarations to the item it
names, without resolving types. The Scripts section of docs/framework/quality/testing.md lists the checks reviewers
still need to make.

Run python3 -B ci/check_islands.py from the repository root. Add --write to regenerate the island table and the
lists of child islands before checking. The script reports each problem and exits with status 1 if it finds any.
"""

import argparse
import json
import re
import sys
import tomllib
from collections import defaultdict
from functools import cache, cached_property, partial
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
# A path that starts with one of these words leads to a module of its own crate.
OWN = ('crate', 'self', 'super')
# These keywords can stand directly in front of a path. None of them can be part of one.
BEFORE_PATH = {'as', 'break', 'const', 'dyn', 'for', 'if', 'impl', 'in', 'let', 'match', 'mut', 'pub', 'return',
               'where', 'while'}
# The name of an item comes directly after one of these tokens.
VALUES, TYPES = {'fn', 'const', 'static'}, {'struct', 'enum', 'union', 'trait', 'type'}
# After one of these tokens, `impl` starts a block. The last three end a repetition in a macro.
BEFORE_IMPL = {'', ';', '{', '}', ']', 'unsafe', '*', '+', '?'}
# After `const`, each of these keywords starts a function.
TO_NAME = {'fn', 'unsafe', 'async', 'extern'}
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
        self.imports, self.starts_of_paths = [], []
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
        if first == 'const' and self.tokens[at + 1] in TO_NAME:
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

    def attributes(self, at):
        """Yield the start and the end of each attribute of the item whose keyword is at `at`."""
        at -= self.tokens[at - 1] in ('unsafe', 'extern')
        if self.tokens[at - 1] == ')':
            at = self.pair[at - 1]
        at -= self.tokens[at - 1] == 'pub'
        while self.tokens[at - 1] == ']':
            start, end = self.pair[at - 1], at - 1
            yield start, end
            at = start - 1

    def path_attributes(self, at):
        """Return the module paths specified by `path` attributes, including those inside `cfg_attr`."""
        return [self.string(key + 2) for start, end in self.attributes(at) for key in range(start, end)
                if self.tokens[key:key + 2] == ['path', '=']]

    def conditional(self, start):
        """Return whether some builds leave out the item that has the attribute at `start`."""
        if self.tokens[start + 1] == 'cfg':
            return self.condition(start + 3)[2]
        # An attribute that `cfg_attr` adds reads the same there. `doc(cfg(...))` leaves nothing out.
        return self.tokens[start + 1] == 'cfg_attr' and any(self.conditional(at - 1) for at in self.inside(start + 2))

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

    def module(self, src):
        """Return the path of this file's module from the crate root. The root itself has an empty path."""
        parts = self.file.relative_to(src).with_suffix('').parts
        return parts[:-1] if parts[-1] in ('mod', 'lib', 'main') else parts

    def word(self, at):
        """Return the token at `at` without the prefix of a raw identifier."""
        return self.tokens[at].removeprefix('r#')

    def read_names(self, module, code):
        """Record the names that this file's modules and blocks declare or import, and where its paths start.

        `module` is the scope of the file itself.
        """
        scopes, macros, modules, associated, at, called = [module], set(), {}, set(), 0, 0

        def certain():
            # What a macro declares is there only if something calls the macro.
            return at >= called and not any(self.conditional(start) for start, _ in self.attributes(at))

        while at < len(self.tokens) - 1:
            token, scope = self.tokens[at], scopes[-1]
            before, after = self.tokens[at - 1], self.word(at + 1)
            if token == '{':
                if at in macros:  # What a macro declares counts for the module that defines it, wherever it is called.
                    scopes.append(scope)
                else:
                    scopes.append(modules.get(at) or Scope(scope.crate, scope.path, scope))
            elif token == '}':
                scopes.pop()
            elif token == '[' and self.tokens[at - 2:at] == ['#', '!']:
                scope.optional |= self.conditional(at)
            elif token == 'use' and after not in ('<', '$'):
                start, sure, found = at, certain(), []
                at = self.read_path(at + 1, (), found)
                for path, name in found:
                    self.imports.append((start, scope, path, name))
                    if path[-1] == '*':
                        scope.globs.append((path[:-1], sure))
                    else:
                        scope.names[name].append((path, sure))
                continue
            elif token == 'crate' and before == 'extern':
                # `extern crate x as y;` imports a crate like `use ::x as y;`.
                path = ('crate',) if after == 'self' else ('::', after)
                name = self.word(at + 3) if self.tokens[at + 2] == 'as' else after
                self.imports.append((at, scope, path, name))
                scope.names[name].append((path, certain()))
                if name != '_' and scope is code.module(scope.crate, ()):
                    # At the root, it also gives every other module the crate under this name.
                    crates = code.crates[scope.crate]
                    crate = scope.crate if after == 'self' else crates.get(after)
                    if crates.get(name, crate) != crate:
                        raise Unreadable(f'{self.place(at)}: crate alias {name!r} conflicts with an existing '
                                         'crate name. Choose another alias.')
                    if crate:
                        crates[name] = crate
            elif token == 'mod' and WORD.fullmatch(after):
                # A module in a block has a path of its own, with a name that no code can use.
                name = f'{after} at {at}' if scope.around else after
                modules[at + 2] = inner = code.module(scope.crate, (*scope.path, name))
                scope.names[after].append((inner, certain()))
                if scope.around:
                    code.module(scope.crate, scope.path).names[name].append((inner, True))
            elif token == 'macro_rules':
                name, body = self.word(at + 2), at + 3
                scope.names[name].append((None, False))
                code.macros[scope.crate, (name,)] = (*scope.path, name)
                called = max(called, self.pair[body])
                macros.update((body, *(each for each in self.inside(body) if self.tokens[each - 1] == '=>')))
            elif token in VALUES and WORD.fullmatch(after) and before != '*':
                scope.names[after].append((None, False))
            elif token in TYPES and WORD.fullmatch(after) and at not in associated:
                scope.names[after].append((item := Item(), certain()))
                if token == 'trait':
                    associated.update(self.body(at))
                    item.members = [(name, None) for name, _ in self.members(at)]
                if token == 'type':
                    equals = self.next(at, '=')
                    item.alias = scope, self.type_path(equals + 1) if equals else ()
            elif token == 'impl' and (before in BEFORE_IMPL or self.tokens[at - 2] == '$' or at - 1 in macros):
                associated.update(self.body(at))
                # Members that implement a trait have no visibility.
                if opened := [member for member in self.members(at) if member[1] is not None]:
                    start = self.after_generics(at + 1)
                    code.impls.append((self, start, scope, self.type_path(start), opened))
            elif self.starts_path(at) and (after == '::' or token == '::' and before != '>'):
                # Skip `$crate::...`. It leads to the crate that defines the macro, even when another crate invokes it.
                # Also skip the path in a visibility restriction such as `pub(in crate::...)`.
                if before != '$' and self.tokens[at - 2:at] != ['(', 'in']:
                    self.starts_of_paths.append((at, scope))
                at += token == '::'
                while self.tokens[at + 1] == '::' and WORD.fullmatch(self.tokens[at + 2]):
                    at += 2
            at += 1

    def starts_path(self, at):
        """Return whether a path can start at `at`, with a name or with the `::` in front of a crate's name."""
        word = self.tokens[at + (self.tokens[at] == '::')]
        return word not in BEFORE_PATH and bool(WORD.fullmatch(word))

    def type_path(self, at):
        """Return the path of the type at `at`, even in parentheses, or () for a type that is not a path."""
        start = at
        while self.tokens[start] == '(':
            start += 1
        if not self.starts_path(start):
            return ()
        end = self.after_generics(self.read_path(start, (), found := []))
        # A tuple has a comma where the parenthesis would close.
        return found[0][0] if self.tokens[end:end + start - at] == [')'] * (start - at) else ()

    def after_generics(self, at):
        """Return the index after the generic parameters or arguments at `at`, or `at` if there are none."""
        depth = 0
        while depth or self.tokens[at] == '<':
            depth += (self.tokens[at] == '<') - (self.tokens[at] == '>')
            at = self.pair.get(at, at) + 1
        return at

    def next(self, at, wanted):
        """Return the index of the first `wanted` token of the item at `at` outside its parameters, or None."""
        while self.tokens[at] != wanted:
            if self.tokens[at] in (';', '', *CLOSES.values()):
                return None
            at = self.after_generics(self.pair.get(at, at) + 1)
        return at

    def inside(self, opening):
        """Yield the index of each token directly inside the delimiters that open at `opening`."""
        at = opening + 1
        while at < self.pair[opening]:
            yield at
            at = self.pair.get(at, at) + 1

    def body(self, at):
        """Yield the index of each token directly in the body of the trait or `impl` block at `at`, if it has one."""
        opening = self.next(at, '{')
        return self.inside(opening) if opening else ()

    def members(self, at):
        """Yield the name and visibility of each function and constant that the trait or `impl` block at `at` declares.

        The visibility is () for plain `pub`, None without `pub` and otherwise the path that restricts it.
        """
        visibility, named = None, False
        for each in self.body(at):
            token, after = self.tokens[each], self.word(each + 1)
            if token == 'pub':
                words = self.tokens[each + 2:self.pair[each + 1]] if after == '(' else ()
                visibility = tuple(word for word in words if word not in ('in', '::'))
            elif not named and WORD.fullmatch(after) and (
                token == 'fn' or token == 'const' and self.tokens[each + 1] not in TO_NAME
            ):
                named = True  # Any other `const` before the body is part of a type, such as `*const u8`.
                yield after, visibility
            elif token in (';', '{'):
                visibility, named = None, False

    def read_path(self, at, head, found):
        """Add each path starting at `at` and the name it brings to `found`. Return the index after the last one."""
        token = self.tokens[at]
        if token == '::':
            return self.read_path(at + 1, ('::',), found)
        if token == '{':
            at += 1
            while self.tokens[at] != '}':
                at = self.read_path(at, head, found)
                if self.tokens[at] not in (',', '}'):
                    raise self.unreadable(at)
                at += self.tokens[at] == ','
            return at + 1
        if token == '$' and WORD.fullmatch(self.tokens[at + 1]):  # a macro argument, which can name any item
            found.append(((*head, '*'), None))
            return at + 2
        if token != '*' and not WORD.fullmatch(token):
            raise self.unreadable(at)
        path = head if token == 'self' and head else (*head, self.word(at))
        if self.tokens[at + 1] == '::' and self.tokens[at + 2] != '<':
            return self.read_path(at + 2, path, found)
        renamed = self.tokens[at + 1] == 'as'
        found.append((path, self.word(at + 2) if renamed else path[-1]))
        return at + (3 if renamed else 1)


class Item:
    """A type or trait.

    `members` pairs each function and constant with the module it is open to, or None for all. `alias` is the scope and
    the path that a type alias stands for. The path is () if the alias stands for a type that is not a path.
    """

    def __init__(self):
        self.members, self.alias = [], None


class Scope:
    """The names that a module or a block declares or imports.

    Each name has a list of meanings. A meaning is the scope of a module, an `Item`, the parts of the path that an
    import stands for or, for a function, constant or macro, None. The flag next to it tells whether the meaning is
    certain to hide a module or type of the same name further out. A function never does, and neither does a meaning
    that some builds leave out.
    """

    def __init__(self, crate, path, around=None):
        self.crate, self.path, self.around = crate, path, around
        self.names, self.globs, self.optional = defaultdict(list), [], False


class Code:
    """Follow paths through the modules and `use` declarations of every crate."""

    def __init__(self, crates, root):
        self.modules, self.macros, self.impls = {}, {}, []
        self.crates = {name: dict(crate.names) for name, crate in crates.items()}
        self.sources = {name: shipped(crate.folder, crate.manifest['package'].get('build', 'build.rs'), root)
                        for name, crate in crates.items()}
        for name, sources in self.sources.items():
            src = crates[name].folder / 'src'
            for source in sources:
                # No path can name a build script, which has a root of its own.
                source.path = source.module(src) if src in source.file.parents else ('build.rs',)
                source.read_names(self.module(name, source.path), self)
        for source, at, scope, path, opened in self.impls:
            items = {item for place in self.places(scope, path) for item in self.types(*place) if not item.alias}
            if not items and not scope.around:  # Other islands cannot name a type declared in a block.
                raise Unreadable(f'{source.place(at)}: cannot resolve the type of this impl. Name the type directly.')
            for item in items:
                item.members += [(name, self.places(scope, visibility)[0] if visibility else None)
                                 for name, visibility in opened]

    def module(self, crate, path):
        return self.modules.setdefault((crate, path), Scope(crate, path))

    def look(self, scope, name, seen=frozenset()):
        """Return (scope, meaning, certain) for each meaning of a name.

        Look in `scope`, then through its `*` imports, then around it, up to a meaning that is certain. `seen` holds
        the imports already followed on the way here.
        """
        found, globs = [], False
        while scope and not any(certain for *_, certain in found):
            if not globs:
                found += [(scope, meaning, certain and not (isinstance(meaning, Scope) and meaning.optional))
                          for meaning, certain in scope.names.get(name, ()) if (scope, meaning) not in seen]
            for path, certain in scope.globs if globs else ():
                if (scope, (*path, '*')) not in seen:
                    beyond = seen | {(scope, (*path, '*'))}
                    for place in self.places(scope, path, beyond):
                        for module in self.meanings(*place, beyond):
                            if isinstance(module, Scope):
                                found += [(*each, sure and certain) for *each, sure in self.look(module, name, beyond)]
            scope, globs = scope.around if globs else scope, not globs
        return [*dict.fromkeys(found)]

    def places(self, scope, path, seen=frozenset()):
        """Return the crate and the path from its root for each place where a path written in `scope` leads."""
        if not path:
            return []
        if path[0] == '::':
            crate = self.crates[scope.crate].get(path[1])
            return [(crate, path[2:])] if crate else []
        if path[0] in OWN:
            around = () if path[0] == 'crate' else scope.path
            while path and path[0] in OWN:
                around, path = around[:-1] if path[0] == 'super' else around, path[1:]
            return [(scope.crate, (*around, *path))]
        found, hidden = [], False
        for holder, meaning, certain in self.look(scope, path[0], seen):
            if isinstance(meaning, tuple):
                places = self.places(holder, (*meaning, *path[1:]), seen | {(holder, meaning)})
                # What an outside crate gives can be a function, which hides no module. The crate itself hides one.
                certain = certain and (bool(places) or names_crate(meaning))
            elif isinstance(meaning, Scope):
                places = [(meaning.crate, (*meaning.path, *path[1:]))]
            else:
                # Other islands cannot name an item that a block declares.
                usable = not holder.around and (meaning or len(path) == 1)
                places = [(holder.crate, (*holder.path, *path))] if usable else []
            found += places
            hidden |= certain
        if path[0] in self.crates[scope.crate] and not hidden:
            found.append((self.crates[scope.crate][path[0]], path[1:]))
        return [*dict.fromkeys(found)]

    def meanings(self, crate, path, seen=frozenset()):
        """Return each module and item that a path from the crate root names. The code may declare none."""
        reached = [self.module(crate, ())]
        for name in path:
            found = [each for module in reached if isinstance(module, Scope) for each in self.look(module, name, seen)]
            reached = []
            for holder, meaning, _ in found:
                if isinstance(meaning, tuple):
                    beyond = seen | {(holder, meaning)}
                    reached += [each for place in self.places(holder, meaning, beyond)
                                for each in self.meanings(*place, beyond)]
                else:
                    reached.append(meaning)
        return [*dict.fromkeys(reached)]

    @cache
    def item(self, crate, path):
        """Return the path up to the item it names, without the item's own members, or None if it names a module."""
        for end in range(1, len(path) + 1):
            kinds = {type(meaning) for meaning in self.meanings(crate, path[:end])}
            if path[end - 1] != '*' and (Scope not in kinds or end == len(path) and kinds != {Scope}):
                return path[:end]
        return None

    def types(self, crate, path):
        """Return each type and trait that a path names, or the type that an alias it names stands for."""
        found = []
        for item in self.meanings(crate, path):
            if isinstance(item, Item):
                places = self.places(*item.alias) if item.alias else ()
                found += [each for place in places for each in self.types(*place)] or [item]
        return found

    def opened(self, giver, path):
        """Return the functions and constants that the type or trait at `path` opens to other islands than `giver`."""
        crate, *module = giver.split('/')
        return {name for item in self.types(crate, tuple(path.split('::'))) for name, inside in item.members
                if inside is None or inside[0] == crate and inside[1][:len(module)] != (*module,)}

    def follow(self, scope, path, own, seen=frozenset()):
        """Yield the crate and the path from its root for each place that a path written in `scope` leads through.

        Follow the imports of each module that `own` accepts. Any other module belongs to another island. What counts
        there is the name as the path uses it.
        """
        for crate, place in self.places(scope, path, seen):
            if crate == scope.crate:
                place = self.macros.get((crate, place), place)
            if (crate, place) in seen:
                continue
            seen |= {(crate, place)}
            yield crate, place
            for end, name in enumerate(place):
                module = self.modules.get((crate, place[:end]))
                if not module or not own(crate, place[:end]):
                    break
                for holder, meaning, _ in self.look(module, name, seen):
                    if isinstance(meaning, tuple):
                        yield from self.follow(holder, (*meaning, *place[end + 1:]), own, seen | {(holder, meaning)})
                    elif holder is not module:
                        yield from self.follow(holder, ('self', *place[end:]), own, seen)

    def paths(self, source):
        """Yield the token index, the scope, the parts and the imported name, if any, of each path in a file."""
        yield from source.imports
        for at, scope in source.starts_of_paths:
            source.read_path(at, (), found := [])
            yield from ((at, scope, path, None) for path, _ in found)

    def unclear(self, scope, path, name, own):
        """Return whether an imported name has a second meaning and one of the two is a module outside `own`.

        The check cannot tell which meaning a path uses if each applies to one operating system. It also cannot tell
        whether an import from another crate is a function, which would not hide a module imported further out.
        """
        def stands_for(holder, meaning):
            if not isinstance(meaning, tuple):
                return {meaning}
            return {each for place in self.places(holder, meaning) for each in self.meanings(*place)}

        here = stands_for(scope, path)
        known = any(here) or names_crate(path)
        found = self.look(scope, name, frozenset() if known else frozenset({(scope, path)}))
        others = [(holder, meaning) for holder, meaning, _ in found if meaning is not None]
        if name in self.crates[scope.crate] and not any(certain for *_, certain in found):
            others.append((scope, ('::', name)))
        # Two ways to the same module are one meaning.
        others = [other for other in others if stands_for(*other) != here]
        return bool(others) and any(
            not own(*place) and not self.item(*place)
            for holder, meaning in ((scope, path), *others)
            for place in self.follow(holder, meaning if isinstance(meaning, tuple) else ('self', name), own)
        )


def names_crate(path):
    """Return whether a path is `::x`, which always names a crate, one of ours or not."""
    return path[0] == '::' and len(path) == 2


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


def lists(value):
    """a nonempty object that has a nonempty list of unique, nonempty strings under each key"""
    return isinstance(value, dict) and value and all(map(names, value.values()))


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
    'gives?': some, 'members?': lists, 'shares?': some, 'islands?': named,
}
CHILD = {'does': text, 'never?': text, 'uses?': names_or_none, 'gives?': some, 'members?': lists, 'islands?': named}
# Any of these fields gives a child island a boundary. Otherwise its code counts as part of its parent.
BOUNDARY = {'uses', 'gives', 'islands'}
CONTRACT = {'for': text, 'names': lists, 'promises': text, 'on_error': text}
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
        for user, paths in (pair for contract in island.get('gives', []) for pair in contract['names'].items()):
            for path in paths:
                if not PATH.fullmatch(path):
                    found.append(f'{giver}: invalid path {path!r} in gives.names')
                elif module and not path.startswith(f'{module}::'):
                    found.append(f'{giver}: {path} in gives.names must start with {module}')
            given[giver, user] += paths
            if '/' in user and crate_of(user) != crate_of(giver):
                found.append(f'{giver}: invalid cross-crate target {user} in gives.names. '
                             f'Use the crate name {crate_of(user)}.')
        for share in island.get('shares', []):
            for user in share['with']:
                if user not in islands:
                    found.append(f'{giver}: unknown island {user} in shares.with')
    for (giver, user), paths in given.items():
        if user not in islands:
            found.append(f'{giver}: unknown island {user} in gives.names')
        elif not any(within(giver, used) for used in islands[user].get('uses', [])):
            found.append(f'{giver}: the contract names {user}, but {user} declares no dependency on {giver}')
        for path in sorted({*paths}):
            if paths.count(path) > 1:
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
    """Check paths against contracts and track which names the code uses."""

    def __init__(self, islands):
        self.islands = islands
        self.bounded = {name for name, island in islands.items() if BOUNDARY & island.keys()}
        self.given = defaultdict(lambda: defaultdict(set))
        for giver, island in islands.items():
            for contract in island.get('gives', []):
                for user, paths in contract['names'].items():
                    self.given[user][giver].update(paths)
        self.unused = {(giver, user, path) for user, by in self.given.items()
                       for giver, paths in by.items() for path in paths}
        self.reached = set()
        self.links = defaultdict(dict)

    def nearest(self, here, giver, item):
        """Return the user and the giver of the one list that decides whether `here` can use an item.

        Only the innermost island around `here` that has a list for the item counts, and only its innermost giver.
        """
        for user in outward(here):
            if givers := [island for island in self.given[user] if within('/'.join((giver, *item)), island)]:
                return user, max(givers, key=len)
        return here, giver

    def problem(self, here, giver, place, item):
        """Return the reason `here` cannot use `place` in crate `giver`, or None if access is allowed.

        `item` is the path of the item that `place` names. It is None if `place` names a module.
        """
        target, path = giver, '::'.join((giver, *place))
        if giver == crate_of(here):
            target = innermost(giver, place, self.bounded)
            if within(target, here):
                return None
            if within(here, target):
                # A child can use an ancestor's children that have no boundary. It cannot use the ancestor's own layer.
                if innermost(giver, place, self.islands) != target or not item and place[-1:] != ('*',):
                    return None
                return (f'{path} belongs to the layer of {target}. '
                        "A child island cannot use items defined in an ancestor's layer.")
        if not item:
            # Naming a module uses none of its items yet. The paths that go through it do.
            return f'{path} can stand for any item. Name each item you use.' if place[-1:] == ('*',) else None
        self.reached.add((here, target))
        if '/' in here and not listed(target, self.islands[here]):
            return f'the uses list does not cover {target}'
        path = '::'.join(item)
        user, island = self.nearest(here, giver, item)
        if path not in self.given[user][island]:
            return f'no contract allows access to {giver}::{path}'
        self.unused.discard((island, user, path))
        return None

    def link(self, place, here, path):
        """Record the first path from one branch of this crate to another, even if either branch has no boundary."""
        crate = crate_of(here)
        here, used = branches(here, innermost(crate, path, self.islands))
        if here != used:
            self.links[here].setdefault(used, (place, '::'.join((crate, *path))))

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
                    found.append(f'{place()}: {here}: {path} belongs to {used}, which depends directly or '
                                 f'indirectly on {here}. Dependencies between siblings must not form a cycle.')
                elif upward and here in self.bounded and used not in self.bounded:
                    found.append(f'{place()}: {here}: {path} belongs to {used}, which depends directly or '
                                 f'indirectly on the layer of {layer}. Because {here} has a boundary, '
                                 f'it cannot use {used}. See {self.links[upward[0]][layer][0]()}.')
        return found

    def unneeded(self, code):
        """Report each listed name that no code uses and each unused dependency declared by a child island."""
        found = []
        for giver, user, path in sorted(self.unused):
            crate = crate_of(giver)
            found.append(f'{giver}: no code in {user} uses {path}. Remove it from gives.names.'
                         if code.item(crate, tuple(path.split('::'))) else
                         f'{giver}: {path} in gives.names is a module. List each item that {user} uses.')
        return found + [
            f'{name}: no code uses {used}. Remove it from uses.'
            for name in sorted(self.bounded) if '/' in name for used in self.islands[name].get('uses', [])
            if not any(within(here, name) and within(target, used) for here, target in self.reached)
        ]


def member_problems(islands, code):
    """Compare the functions and constants listed for each type and trait with those it opens to other islands."""
    found = []
    for giver, island in islands.items():
        given = {path for contract in island.get('gives', []) for paths in contract['names'].values() for path in paths}
        members = island.get('members', {})
        found += [f'{giver}: {path} is in members but not in gives.names' for path in sorted(members.keys() - given)]
        for path in sorted(given):
            named, opened = {*members.get(path, ())}, code.opened(giver, path)
            found += [f'{giver}: {path}::{name} is open to other islands. List it in members or narrow its visibility.'
                      for name in sorted(opened - named)]
            found += [f'{giver}: {path}::{name} is in members but not open to other islands. Remove it from members.'
                      for name in sorted(named - opened)]
    return found


def code_problems(model, crates, root):
    """Report disallowed paths, unused permissions, differences in members and mismatches in file sharing."""
    found = []
    islands = dict(all_islands(model))
    code, contracts, shared = Code(crates, root), Contracts(islands), set()
    for giver, island in islands.items():
        for share in island.get('shares', []):
            shared.update((user, root / CRATES / giver / share['file']) for user in share['with'])
        crate, *children = giver.split('/')
        module = root.joinpath(CRATES, crate, 'src', *children)
        if children and not module.is_dir() and not module.with_suffix('.rs').is_file():
            found.append(f'{giver}: no matching module under {CRATES}/{crate}/src')
    missing = {*shared}
    for user, sources in code.sources.items():
        for source in sources:
            here, branch = (innermost(user, source.path, among) for among in (contracts.bounded, islands))
            for at, file in (*source.modules(), *source.included()):
                missing.discard((user, file))
                if crates[user].folder not in file.parents and (user, file) not in shared:
                    outside = file.relative_to(root).as_posix()
                    found.append(f'{source.place(at)}: {user}: no island shares {outside} with this crate')
            if source.path != ('build.rs',) and (name := left_out(user, source.path, islands)):
                found.append(f'{source.name}: none of the child islands listed by {name} covers this file')

            def own(crate, path, user=user, here=here):
                return crate == user and within(here, innermost(crate, path, contracts.bounded))

            for at, scope, path, name in code.paths(source):
                if name not in (None, '_') and code.unclear(scope, path, name, own):
                    found.append(f'{source.place(at)}: {here}: {name} has more than one meaning here. '
                                 'Give each import its own name.')
                for giver, place in code.follow(scope, path, own):
                    if giver == user:
                        contracts.link(partial(source.place, at), branch, place)
                    if problem := contracts.problem(here, giver, place, code.item(giver, place)):
                        found.append(f'{source.place(at)}: {here}: {problem}')
                        break
    for user, file in sorted(missing):
        found.append(f'{user}: no reference found to the shared file {file.relative_to(root).as_posix()}')
    return [*found, *contracts.cycles(), *contracts.unneeded(code), *member_problems(islands, code)]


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
    """Return every mismatch between islands.json, the code and the documents."""
    model = read_model(root)
    if found := form_problems(model) or fit_problems(model):
        return found
    found, crates = crate_problems(model, root)
    return [*found, *code_problems(model, crates, root), *document_problems(model, root)]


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
        found = problems()
    except Unreadable as error:
        found = [str(error)]
    for problem in found:
        print(problem)
    return 1 if found else 0


if __name__ == '__main__':
    sys.exit(main())
