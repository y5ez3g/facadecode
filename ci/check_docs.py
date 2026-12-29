"""Check the documentation's rule IDs and relative links.

Rule IDs: every rule ID that code or a test cites under framework/, extension/vscode/src/, extension/vscode/scripts/,
extension/vscode/media/, extension/scripts/, extension/media/, extension/test/ or ci/ is defined in the documents of the product its prefix belongs to, docs/framework/ or
docs/extension/, as the first cell of a table row or at the start of a list item.
Links: every relative link in the Markdown files under docs/ and framework/ and in the root Markdown files names a
file or folder that exists, in the same letter case.

Run python3 -B ci/check_docs.py. It prints each problem and exits with 1 when there is one.
"""

import os
import posixpath
import re
import sys
from pathlib import Path
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parent.parent
# Each product's documents and the prefixes of the rules they define.
SPECS = {
    'docs/framework': ('OVR', 'START', 'MSG', 'TERM', 'NET', 'LIFE', 'SEC', 'SHELL', 'MCP', 'DAPI', 'KAPI', 'STORE',
                       'SET', 'ARCH', 'ENG', 'REL'),
    'docs/extension': ('EXT', 'VIEW', 'PICK', 'AGENT', 'TAB', 'WIN', 'CMD', 'DATA', 'CALL', 'ISL', 'DEV'),
}
OWNER = {prefix: spec for spec, prefixes in SPECS.items() for prefix in prefixes}
RULE = rf'(?:{"|".join(OWNER)})-[0-9]+'
# A number after a dot is not part of an ID, so the section numbers of the Extension's retired documents, which
# Facade Framework's code still cites, are not read as IDs.
CITED = re.compile(rf'\b{RULE}\b(?!\.[0-9])')
DEFINED = re.compile(rf'^\s*(?:\||[-*+]\s|[0-9]+[.)]\s)\s*[*_`]*({RULE})\b(?!\.[0-9])')
CODE = ('framework', 'extension/vscode/src', 'extension/vscode/scripts', 'extension/vscode/media',
        'extension/scripts', 'extension/media', 'extension/test', 'ci')
CODE_SUFFIXES = {'.rs', '.ts', '.tsx', '.js', '.mjs', '.cjs', '.py', '.sh', '.ps1', '.toml', '.sql', '.css'}
SKIPPED_DIRS = {'node_modules', 'target', 'vendor'}
FENCE = re.compile(r'^\s*(`{3,}|~{3,})')
CODE_SPAN = re.compile(r'(`+)[^`\n]*?\1')
INLINE = re.compile(r'\]\(\s*<?([^)\s>]*)>?(?:\s[^)]*)?\)')
REFERENCE = re.compile(r'^\s{0,3}\[(?!\^)[^\]\n]+\]:\s*<?([^\s>]+)>?')
HTML = re.compile(r'\b(?:src|href)\s*=\s*"([^"]*)"', re.IGNORECASE)
EXTERNAL = re.compile(r'^(?:[A-Za-z][A-Za-z0-9+.-]*:|//|#)')


def files(root, top, suffixes):
    """Yield the repository-relative POSIX paths of the files under top with one of the suffixes."""
    for folder, dirs, names in os.walk(root / top):
        dirs[:] = sorted(name for name in dirs if name not in SKIPPED_DIRS and not name.startswith('.'))
        for name in sorted(names):
            if Path(name).suffix in suffixes:
                yield Path(folder, name).relative_to(root).as_posix()


def prose_lines(text):
    """Yield (line number, line) for the lines outside fenced code blocks."""
    fence = None
    for number, line in enumerate(text.splitlines(), 1):
        match = FENCE.match(line)
        if fence is None and match:
            fence = match[1]
        elif fence is not None and match and match[1][0] == fence[0] and len(match[1]) >= len(fence):
            fence = None
        elif fence is None:
            yield number, line


def read(root, path):
    return (root / path).read_text(encoding='utf-8', errors='replace')


def owner(rule):
    """The documents folder of the product a rule ID's prefix belongs to."""
    return OWNER[rule.split('-', 1)[0]]


def defined_rules(root):
    """The rule IDs defined in their own product's documents: a prefix defines nothing in the other's."""
    defined = set()
    for spec in SPECS:
        for path in files(root, spec, {'.md'}):
            for _, line in prose_lines(read(root, path)):
                match = DEFINED.match(line)
                if match and owner(match[1]) == spec:
                    defined.add(match[1])
    return defined


def cited_rules(root):
    """Map each rule ID cited in code and tests to the places that cite it."""
    cited = {}
    for top in CODE:
        for path in files(root, top, CODE_SUFFIXES):
            for number, line in enumerate(read(root, path).splitlines(), 1):
                for rule in CITED.findall(line):
                    cited.setdefault(rule, []).append(f'{path}:{number}')
    return cited


def link_targets(text):
    """Yield (line number, target) for each link, image, reference definition and HTML src or href."""
    for number, line in prose_lines(text):
        line = CODE_SPAN.sub('', line)
        for pattern in (INLINE, REFERENCE, HTML):
            for target in pattern.findall(line):
                yield number, target


def exists(root, path, listings):
    """Tell whether the repository-relative path exists with exactly this letter case, on any file system."""
    folder = root
    for part in path.split('/'):
        if folder not in listings:
            try:
                listings[folder] = set(os.listdir(folder))
            except OSError:
                listings[folder] = set()
        if part not in listings[folder]:
            return False
        folder = folder / part
    return True


def markdown_files(root):
    yield from sorted(path.name for path in root.glob('*.md'))
    # docs/plans holds a feature's working files, which are never committed.
    yield from (path for path in files(root, 'docs', {'.md'}) if not path.startswith('docs/plans/'))
    yield from files(root, 'framework', {'.md'})


def broken_links(root):
    listings = {}
    broken = []
    for path in markdown_files(root):
        for number, target in link_targets(read(root, path)):
            location = unquote(target.split('#', 1)[0].split('?', 1)[0])
            if not location or EXTERNAL.match(target):
                continue
            if location.startswith('/'):
                resolved = posixpath.normpath(location.lstrip('/'))
            else:
                resolved = posixpath.normpath(posixpath.join(posixpath.dirname(path), location))
            if resolved == '.':
                continue
            if resolved == '..' or resolved.startswith('../') or not exists(root, resolved, listings):
                broken.append(f'{path}:{number}: no file {resolved} for the link {target}')
    return broken


def problems(root=ROOT):
    defined = defined_rules(root)
    found = []
    for rule, places in sorted(cited_rules(root).items()):
        if rule not in defined:
            more = f' (and {len(places) - 1} more places)' if len(places) > 1 else ''
            found.append(f'{places[0]}: rule {rule} is not defined in {owner(rule)}/{more}')
    return found + broken_links(root)


def main():
    found = problems()
    for problem in found:
        print(problem)
    return 1 if found else 0


if __name__ == '__main__':
    sys.exit(main())
