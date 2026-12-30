"""Check Framework change records in the history and head of a pull request."""

import argparse
import json
import re
import subprocess
import sys
import tomllib
from dataclasses import dataclass
from functools import cache
from os import fsdecode
from pathlib import Path

from acceptance import affected_products, base_commit
from check_docs import prose_lines
from evidence import git

ROOT = Path(__file__).resolve().parent.parent
CHECKER = 'ci/check_changes.py'
REGISTER = 'docs/framework/changes/'
MANIFEST = 'framework/Cargo.toml'
RELEASE_BRANCH = 'release/framework-'
LEGACY_RELEASE = (131, 'feature/210-framework-0.0.4', '0.0.4')
# The original parent, proposal and implementation of #163, in order (FW-510).
WINDOWS_PARENT_HISTORY = (
    '585c63ff8d4604423adb4b09f380f88e2c0bf037',
    'b65d40d99e718f6e2d1c8d3685a65df0cf499115',
    '89d760275bac36878c459e4fe94efca04c159fdf',
)
# Check these two files at the port commit, before the driver refactor changes them.
WINDOWS_PARENT_PORT = {
    'framework/crates/base/src/platform/unix_process.rs': '668e9584d26d374633aa160fc47ed719d38239de',
    'framework/crates/base/src/platform/unix_process/windows.rs': 'f32aa3bab8c54463d0ee67ec878aed040a357c69',
}
WINDOWS_PARENT_APPROVAL = 'by the owner for 0.1.2. Keep both original commits of #163 under FW-505.'
APPROVAL_PAGES = ('docs/framework/release/process.md', 'docs/framework/release/approvals.md')
ISLANDS = 'framework/islands.json'
SHARED_FRAMEWORK_PATHS = {
    '.github/workflows/framework-change-check.yml',
    'extension/scripts/framework.mjs',
} | {
    # A release branch can contain commits from both sides of the client move.
    f'{client}/{path}'
    for client in ('extension', 'extension/vscode')
    for path in ('scripts/native-package-evidence.mjs', 'scripts/release-mirror.mjs', 'scripts/release.mjs',
                 'scripts/release.test.mjs', 'src/base/frameworkProtocol.ts', 'src/base/names.ts')
}
VERSION = r'[0-9]+\.[0-9]+\.[0-9]+'
CHANGE_ID = r'FW-[1-9][0-9]*'
APPROVED = {'Approved', 'Implemented', 'Verified'}
OUT_OF_SCOPE = {'Rejected', 'Deferred'}
STATES = APPROVED | OUT_OF_SCOPE | {'Proposed', 'Released'}
INDEX_ROW = re.compile(rf'^\|\s*({CHANGE_ID})\s*\|.*\|\s*([^|]+?)\s*\|\s*$')
RECORD_HEADING = re.compile(rf'^### ({CHANGE_ID}) · .+')
HISTORY_APPROVAL = re.compile(r'[0-9]{4}-[0-9]{2}-[0-9]{2} Approved\b(.*)')
BY_OWNER = r'by the owner(?: for [^:]+)?'
VISIBLE_APPROVAL = re.compile(rf'(?:{BY_OWNER}|by the TPM from precedent \(.+?\)):\s*(.+)')
ISLANDS_APPROVAL = re.compile(rf'{BY_OWNER}:\s*(.+)')
QUOTED = re.compile(
    r'(?<!`)(`+)(?!`)(.*?)(?<!`)\1(?!`)'
    r'|"([^"]*)"'
    r"|(?<!\w)'(.*?)'(?!\w)"
    r'|“([^”]*)”|‘([^’]*)’'
)
ISLANDS_PATH = re.compile(rf'(?:^|[\s(\[]){re.escape(ISLANDS)}(?=$|[\s)\]]|[.,;:!?](?:\s|$))')
VISIBLE_REFERENCE = re.compile(r'(?:the (?:exact )?(?:texts?|wording|behavior|behaviour) above|option [0-9]+)\b')
UNCHANGED_TEXT = re.compile(
    r'(?:no (?:user-facing |visible )?(?:text|wording) changes?'
    r'|(?:the )?(?:user-facing |visible )?(?:text|wording) (?:stays the same|is unchanged|remains unchanged))[.!]?'
)
STATUS_ONLY_APPROVAL = re.compile(
    r'(?:added to|included in) (?:the )?.+ scope\b|(?:as proposed|as written|the change|this change)[.!]?'
)


def names_islands(decision):
    """Only the first sentence of the decision can name the file (REL-27)."""
    # Accept an entire quoted sentence, optionally followed by an attribution.
    # A quoted file name can itself end in punctuation. Do not strip its
    # quotes and discard the rest of a continuing sentence.
    quote = QUOTED.match(decision)
    if quote and not quote[1] and quote[0][-2] in '.!?':
        if not re.fullmatch(r'\s*(?:\([^()]+\))?[.!?]?', decision[quote.end():]):
            return False
        decision = quote[0][1:-1]

    # An inline quoted path is one name, even if it contains spaces or punctuation.
    def quoted_name(span):
        return ISLANDS if ISLANDS in span.groups() else '_'

    words = QUOTED.sub(quoted_name, decision)
    sentence = re.split(r'[.!?](?=\s|$)', words, maxsplit=1)[0]
    return bool(ISLANDS_PATH.search(sentence))


@dataclass(frozen=True)
class Record:
    path: str
    status: str
    visible: str
    approvals: tuple[str, ...]

    def approved(self, maintenance):
        return bool(self.approvals) and (
            self.status in APPROVED or (maintenance and self.status == 'Released')
        )

    def has_visible_approval(self, *, changing_islands):
        visible = re.match(r'^Yes\b[.:\s]+(\S.*)', self.visible)
        wording = visible[1] if visible else ''
        if wording.lower().startswith(('awaiting approval', 'approval pending')):
            wording = ''
        for approval in self.approvals:
            match = VISIBLE_APPROVAL.fullmatch(approval)
            if not match or (changing_islands and names_islands(match[1])):
                continue
            decision = match[1].lower()
            if STATUS_ONLY_APPROVAL.fullmatch(decision.rstrip('.!')):
                continue
            if VISIBLE_REFERENCE.match(decision):
                if wording:
                    return True
                continue
            if not changing_islands:
                return True
            # REL-11. A separate policy decision is not evidence of approved wording.
            if UNCHANGED_TEXT.fullmatch(decision):
                return True
            quotes = [span[0] for span in QUOTED.finditer(wording)]
            if wording and (wording in match[1] or (quotes and all(q in match[1] for q in quotes))):
                return True
        return False

    def has_islands_approval(self):
        for approval in self.approvals:
            match = ISLANDS_APPROVAL.fullmatch(approval)
            if match and names_islands(match[1]):
                return True
        return False


def parse_register(path, markdown):
    lines = [line for _, line in prose_lines(markdown)]
    indexes = {}
    headings = []
    for number, line in enumerate(lines):
        if row := INDEX_ROW.fullmatch(line):
            change, status = row.groups()
            if change in indexes or status not in STATES:
                raise ValueError(f'REL-6 {path}: duplicate index entry or invalid status for {change}')
            indexes[change] = status
        if heading := RECORD_HEADING.fullmatch(line):
            headings.append((number, heading[1]))

    records = {}
    ends = [number for number, _ in headings[1:]] + [len(lines)]
    for (start, change), end in zip(headings, ends, strict=True):
        if change not in indexes or change in records:
            raise ValueError(f'REL-6 {path}: missing index entry or duplicate section for {change}')
        body = '\n'.join(lines[start + 1:end])
        fields = re.split(r'(?m)^\*\*([A-Z][A-Za-z ]+)\.\*\*[ \t]*', body)[1:]
        fields = dict(zip(fields[::2], fields[1::2], strict=True))
        approvals = []
        for entry in re.split(r'(?m)^- ', fields.get('History', ''))[1:]:
            if approval := HISTORY_APPROVAL.fullmatch(' '.join(entry.split())):
                approvals.append(approval[1].strip())
        records[change] = Record(path, indexes[change], ' '.join(fields.get('Visible', '').split()),
                                 tuple(approvals))

    if indexes.keys() != records.keys():
        missing = ', '.join(sorted(indexes.keys() - records.keys()))
        raise ValueError(f'REL-6 {path}: missing record sections for {missing}')
    return records


def blob(root, revision, path):
    if git(root, 'ls-tree', '--name-only', revision, '--', path):
        return git(root, 'show', f'{revision}:{path}')
    return None


@cache
def records_at(root, revision):
    records = {}
    paths = git(root, 'ls-tree', '-r', '--name-only', revision, '--', REGISTER).splitlines()
    for path in paths:
        if not re.fullmatch(rf'{REGISTER}{VERSION}\.md', path):
            continue
        current = parse_register(path, git(root, 'show', f'{revision}:{path}'))
        if overlap := records.keys() & current.keys():
            raise ValueError(f'REL-6 {path}: duplicate records: {", ".join(sorted(overlap))}')
        records.update(current)
    return records


@cache
def visible_paths_at(root, revision):
    for page in APPROVAL_PAGES:
        markdown = blob(root, revision, page)
        if markdown is None:
            continue
        in_table = False
        paths = []
        for _, line in prose_lines(markdown):
            if line == '### User-facing files':
                in_table = True
            elif in_table and line.startswith('#'):
                break
            elif in_table and (entry := re.match(r'^\|\s*`([^`]+)`\s*\|', line)):
                paths.append(entry[1])
        if paths:
            return paths
    raise ValueError(f'REL-11 {revision[:12]}: missing user-facing files table')


def is_listed(path, listed):
    # A listed folder covers everything under it. In a path, <cli> matches any single folder name.
    pattern = re.escape(listed).replace('<cli>', '[^/]+') + ('.*' if listed.endswith('/') else '')
    return re.fullmatch(pattern, path, re.DOTALL)


def framework_change(paths):
    return (
        'framework' in affected_products(paths)
        or any(path.startswith(('framework/', 'docs/framework/')) for path in paths)
        or bool(SHARED_FRAMEWORK_PATHS.intersection(paths))
    )


def changed_in(root, revision):
    # For a merge, only the paths that differ from every parent belong to the merge itself.
    paths = subprocess.check_output([
        'git', '-C', str(root), 'diff-tree', '--no-commit-id', '--name-only', '--no-renames', '--cc', '-r', '-z',
        revision, '--',
    ], stderr=subprocess.PIPE)
    return tuple(fsdecode(path) for path in paths.split(b'\0') if path)


def checked_history(root, base, head):
    # Once the checker exists on the base branch, every proposed commit is in scope,
    # including commits on branches that forked before it landed. When the PR adds the
    # checker, its first addition anchors the policy across rebases.
    excluded = [base]
    if not git(root, 'ls-tree', '--name-only', base, '--', CHECKER):
        introductions = git(root, 'log', '--full-history', '--topo-order', '--reverse', '--diff-filter=A',
                            '--no-renames', '--format=%H', head, '--', CHECKER).splitlines()
        if not introductions:
            return []
        excluded.append(introductions[0])
    return git(root, 'log', '--reverse', '--topo-order', '--format=%H %P',
               head, '--not', *excluded, '--').splitlines()


def is_ancestor(root, older, newer):
    result = subprocess.run(['git', '-C', str(root), 'merge-base', '--is-ancestor', older, newer],
                            capture_output=True, text=True)
    if result.returncode != 1:
        result.check_returncode()
    return result.returncode == 0


def windows_parent_import(root, history, head):
    """Recognize the two original commits only when the receiving branch approved their replacement."""
    base, proposal, implementation = WINDOWS_PARENT_HISTORY
    if history.get(proposal) != [base] or history.get(implementation) != [proposal]:
        return False
    page = f'{REGISTER}0.1.2.md'

    def entry(revision, path):
        return git(root, 'ls-tree', revision, '--', path)

    def approved(revision):
        record = records_at(root, revision).get('FW-505')
        return (record is not None and record.path == page and record.approved(maintenance=False)
                and any(text.startswith(WINDOWS_PARENT_APPROVAL) for text in record.approvals))

    # The merge must take the receiving branch's register intact. The port is a separate,
    # normally checked change to the Windows implementation, directly on top of that merge.
    for merge, parents in history.items():
        if len(parents) != 2 or parents[0] != implementation:
            continue
        receiving = parents[1]
        if not approved(receiving) or entry(merge, page) != entry(receiving, page):
            continue
        for port, previous in history.items():
            if previous != [merge] or set(changed_in(root, port)) != WINDOWS_PARENT_PORT.keys():
                continue
            trailer = git(root, 'show', '-s', '--format=%(trailers:key=Change,valueonly,unfold)', port)
            if trailer != 'FW-505' or not approved(head):
                continue
            if all(entry(port, path) == f'100644 blob {oid}\t{path}'
                   for path, oid in WINDOWS_PARENT_PORT.items()):
                return True
    return False


def check_commits(root, base, head, version):
    problems = []
    checked = 0
    implementations = {}
    scope_file = f'{REGISTER}{version}.md' if version else None
    history = {rev: parents for rev, *parents in (line.split() for line in checked_history(root, base, head))}
    imported = version in (None, '0.1.2') and windows_parent_import(root, history, head)
    _, proposal, implementation = WINDOWS_PARENT_HISTORY
    for revision, (parent, *_) in history.items():
        paths = changed_in(root, revision)
        if not framework_change(paths):
            continue
        checked += 1
        label = revision[:12]
        trailers = git(root, 'show', '-s', '--format=%(trailers:key=Change,valueonly,unfold)', revision)
        values = trailers.splitlines()
        if not values:
            problems.append(f'REL-13 {label}: missing Change: FW-<n> trailer')
            continue

        records = records_at(root, parent)
        maintenance = all(path.startswith(REGISTER) for path in paths)
        visible_paths = visible_paths_at(root, parent)
        visible_files = [path for path in paths if any(is_listed(path, listed) for listed in visible_paths)]
        visible_approved = islands_approved = False
        for change in dict.fromkeys(values):
            if not re.fullmatch(CHANGE_ID, change):
                problems.append(f'REL-13 {label}: invalid Change trailer {change!r}; expected FW-<n>')
                continue
            record = records.get(change)
            if record is None:
                if imported and revision == proposal and change == 'FW-402' and maintenance:
                    print(f'REL-6 {label}: original #163 proposal covered by FW-505')
                    continue
                problems.append(f'REL-6 {label}: {change} has no version record in parent {parent[:12]}')
                continue
            if scope_file and not maintenance and record.path != scope_file:
                problems.append(f'REL-6 {label}: {change} belongs to {record.path}; expected {scope_file}')
                continue
            # The fork's proposal must never count as the first implementation of our FW-402.
            if imported and revision == implementation and change == 'FW-402' and record.status == 'Proposed':
                print(f'REL-10 {label}: original #163 implementation covered by FW-505')
                continue
            earlier = implementations.setdefault(change, [])
            first = not any(is_ancestor(root, start, parent) for start in earlier)
            if maintenance or first:
                if not record.approved(maintenance):
                    problems.append(f'REL-10 {label}: {change} was not Approved with dated history in parent '
                                    f'{parent[:12]} (status {record.status})')
            if first and not maintenance:
                earlier.append(revision)
            if record.approved(maintenance=False):
                visible_approved |= record.has_visible_approval(changing_islands=ISLANDS in visible_files)
                islands_approved |= record.has_islands_approval()
        if ISLANDS in visible_files:
            visible_files.remove(ISLANDS)
            if not islands_approved:
                problems.append(f"REL-27 {label}: no cited record in parent {parent[:12]} contains the owner's "
                                f"approval explicitly naming {ISLANDS}")
        if visible_files and not visible_approved:
            problems.append(f'REL-11 {label}: no named record has prior owner or TPM precedent approval for '
                            f'the user-facing change ({", ".join(visible_files)})')
    return checked, problems


def release_version(event):
    pr = event['pull_request']
    if pr['base']['ref'] != 'main':
        return None
    branch = pr['head']['ref']
    if (event['number'], branch) == LEGACY_RELEASE[:2]:
        return LEGACY_RELEASE[2]
    if branch.startswith(RELEASE_BRANCH):
        version = branch.removeprefix(RELEASE_BRANCH)
        if re.fullmatch(VERSION, version):
            return version
        if not pr['draft']:
            raise ValueError(f'REL-1 invalid Framework release branch name: {branch}')
    return None


def check_release(root, head, version):
    problems = []
    manifest = tomllib.loads(blob(root, head, MANIFEST) or '')
    actual = manifest.get('workspace', {}).get('package', {}).get('version')
    if actual != version:
        problems.append(f'REL-1 release branch version {version} differs from {MANIFEST} ({actual or "missing"})')
    path = f'{REGISTER}{version}.md'
    source = blob(root, head, path)
    records = parse_register(path, source) if source is not None else {}
    if not records:
        problems.append(f'REL-17 {path}: missing release records')
    for change, record in records.items():
        if record.status not in OUT_OF_SCOPE and record.status != 'Verified':
            problems.append(f'REL-17 {path}: {change} is {record.status}; expected Verified')
    return problems


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument('--pull-request', type=Path, help='GitHub pull request event JSON')
    source.add_argument('--base', help='base Git revision for a local history check')
    parser.add_argument('--head', help='head Git revision for a local history check (default: HEAD)')
    args = parser.parse_args()
    if args.pull_request and args.head:
        parser.error('--head is only valid with --base')
    try:
        version = None
        ready = False
        base, head = args.base, args.head or 'HEAD'
        if args.pull_request:
            event = json.loads(args.pull_request.read_text(encoding='utf-8'))
            pr = event['pull_request']
            base, head = pr['base']['sha'], pr['head']['sha']
            version = release_version(event)
            ready = not pr['draft']
        if git(ROOT, 'rev-parse', '--is-shallow-repository') == 'true':
            raise ValueError('full Git history is required for the change register check')
        base, head = base_commit(ROOT, base), base_commit(ROOT, head)
        checked, problems = check_commits(ROOT, base, head, version)
        if ready and version:
            problems.extend(check_release(ROOT, head, version))
    except subprocess.CalledProcessError as error:
        print(f'Framework change register: {fsdecode(error.stderr or "").strip() or error}', file=sys.stderr)
        return 1
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(f'Framework change register: {error}', file=sys.stderr)
        return 1
    if problems:
        print('\n'.join(problems), file=sys.stderr)
        return 1
    print(f'Framework change register checked {checked} commit(s).')
    if ready and version:
        print(f'Framework {version} release version and verification passed.')
    return 0


if __name__ == '__main__':
    sys.exit(main())
