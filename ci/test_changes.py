"""Exercise the Framework register check with Git history and pull request event files."""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from check_changes import check_commits

CI = Path(__file__).resolve().parent
REGISTER = 'docs/framework/changes/0.0.4.md'
APPROVALS = 'docs/framework/release/approvals.md'
PROCESS = 'docs/framework/release/process.md'
MANIFEST = 'framework/Cargo.toml'
VISIBLE_FILE = 'framework/crates/facade/src/help.rs'
ISLANDS = 'framework/islands.json'
APPROVED = '2026-12-02 Approved by the owner.'
EXACT = '2026-12-02 Approved by the owner: show "Ready" when the connection opens.'
ISLANDS_RULE = (
    '2026-12-27 Approved by the owner: "OK, let\'s do it this way for now." (translated, relayed by Screen-Mac)\n'
    f'  The island design in FW-403 reserves changes to `{ISLANDS}` for the owner once the boundaries\n'
    '  are in place.'
)
POLICY_PAGE = f'''### User-facing files

| Path | Holds |
| --- | --- |
| `{VISIBLE_FILE}` | Shell help |
| `framework/crates/drivers/src/<cli>/settings.jsonc` | Settings |
| `extension/l10n/` | Editor texts |
| `{ISLANDS}` | The islands |

### Checks to build
'''


class FrameworkChangeTests(unittest.TestCase):
    def setUp(self):
        sandbox = self.enterContext(tempfile.TemporaryDirectory(prefix='framework-change-check-'))
        self.root = Path(sandbox) / 'repo'
        self.root.mkdir()
        self.event = Path(sandbox) / 'event.json'
        self.env = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
        self.env.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM='1', PYTHONPATH=str(CI))
        self.git('init', '-q', '-b', 'main')
        self.git('config', 'user.email', 'fixture@example.invalid')
        self.git('config', 'user.name', 'CI Fixture')
        self.items = {
            'FW-201': ('Implemented', APPROVED, 'No.'),
            'FW-202': ('Approved', APPROVED, 'No.'),
            'FW-204': ('Approved', APPROVED, 'No.'),
            'FW-205': ('Deferred', '', 'No.'),
            'FW-206': ('Rejected', '', 'No.'),
        }
        self.write_register()
        self.write(APPROVALS, POLICY_PAGE)
        self.write(MANIFEST, '[workspace.package]\nversion = "0.0.3"\n')
        self.write(VISIBLE_FILE, 'old help')
        self.base = self.commit('base')
        self.git('switch', '-qc', 'candidate')
        self.write('framework/legacy', 'work already in the release history')
        self.legacy = self.commit('historical commit without a trailer')
        (self.root / 'ci').mkdir()
        self.checker = self.root / 'ci/check_changes.py'
        shutil.copyfile(CI / 'check_changes.py', self.checker)
        self.introduction = self.commit('introduce the check without retroactive enforcement')

    def git(self, *args):
        return subprocess.check_output(
            ['git', '-C', str(self.root), *args], env=self.env, text=True, stderr=subprocess.PIPE,
        ).strip()

    def write(self, path, text):
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text, encoding='utf-8')

    def write_register(self):
        rows = ['| ID | Type | Title | Status |', '| --- | --- | --- | --- |']
        records = []
        for change, (status, history, visible) in self.items.items():
            rows.append(f'| {change} | test | Fixture | {status} |')
            records.append(f'### {change} · Fixture\n\n**Visible.** {visible}\n\n**History.**\n\n- {history}\n')
        self.write(REGISTER, '\n'.join(rows) + '\n\n' + '\n'.join(records))

    def commit(self, subject, body=''):
        self.git('add', '--all')
        self.git('commit', '-qm', subject, '-m', body)
        return self.git('rev-parse', 'HEAD')

    def check(self, *, draft=True, number=19, branch='candidate', base=None, head=None):
        self.event.write_text(json.dumps({
            'number': number,
            'pull_request': {
                'draft': draft,
                'base': {'ref': 'main', 'sha': base or self.base},
                'head': {'ref': branch, 'sha': head or self.git('rev-parse', 'HEAD')},
            },
        }), encoding='utf-8')
        return subprocess.run(
            [sys.executable, '-B', str(self.checker), '--pull-request', str(self.event)],
            env=self.env, text=True, capture_output=True,
        )

    def assert_pass(self, result, checked):
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f'checked {checked} commit(s)', result.stdout)

    def assert_failure(self, result, *messages):
        self.assertEqual(result.returncode, 1, result.stdout)
        for message in messages:
            self.assertIn(message, result.stderr)

    def test_only_checks_pr_history_after_introduction_even_with_a_newer_checkout(self):
        self.write('framework/after', 'first change after introduction')
        good = self.commit('implement the approved work', 'Change: FW-202')
        self.write('framework/after', 'bad change outside the event head')
        self.commit('a different head without a trailer')
        self.assert_pass(self.check(head=self.legacy), 0)
        self.assert_pass(self.check(head=self.introduction), 0)
        self.assert_pass(self.check(head=good), 1)
        self.assert_pass(self.check(base=good, head=good), 0)
        self.assert_failure(self.check(base=good), 'REL-13', 'missing Change:')

    def test_checker_already_on_base_covers_a_branch_forked_before_it(self):
        self.git('switch', '-qc', 'behind', self.base)
        self.write('framework/behind', 'Framework change missing a trailer')
        revision = self.commit('commit on an older branch')
        self.checker.parent.mkdir()
        shutil.copyfile(CI / 'check_changes.py', self.checker)
        self.assert_failure(self.check(base=self.introduction), f'REL-13 {revision[:12]}')

    def test_merge_checks_only_new_content_created_by_the_merge(self):
        self.git('switch', '-qc', 'side')
        self.write('framework/side', 'valid side branch work')
        self.commit('approved Framework change', 'Change: FW-202')
        self.git('switch', '-q', 'candidate')
        self.write('ide/src/editor.ts', 'independent change')
        self.commit('independent IDE change')
        self.git('merge', '--no-ff', '--no-commit', 'side')
        self.commit('merge preserves the side branch content')
        self.assert_pass(self.check(), 1)

        self.git('switch', '-q', 'side')
        self.write('framework/second', 'more approved side branch work')
        self.commit('another approved Framework change', 'Change: FW-202')
        self.git('switch', '-q', 'candidate')
        self.git('merge', '--no-ff', '--no-commit', 'side')
        self.write('framework/second', 'new content authored in the merge')
        revision = self.commit('merge adds unregistered Framework changes')
        self.assert_failure(self.check(), f'REL-13 {revision[:12]}')

    def test_windows_history_needs_the_exact_pair_and_a_separately_approved_port(self):
        page = 'docs/framework/changes/0.1.2.md'
        windows = 'framework/crates/base/src/platform/unix_process/windows.rs'

        ancestors = 'framework/crates/base/src/platform/unix_process.rs'
        accepted = '2026-12-28 Approved by the owner for 0.1.2. Keep both original commits of #163 under FW-505.'

        def register(number, status, decision):
            self.write(page, f'| FW-{number} | test | Windows | {status} |\n\n'
                             f'### FW-{number} · Windows\n\n**History.**\n\n- {decision}\n')

        register(402, 'Proposed', '2026-12-28 Proposed.')
        proposal = self.commit('propose a change on the fork', 'Change: FW-402')
        self.write(windows, 'original query')
        self.write(ancestors, 'cached snapshots')
        original = self.commit('implement it on the fork', 'Change: FW-402')
        self.git('switch', '-qc', 'receiving', self.introduction)
        register(505, 'Approved', accepted)
        receiving = self.commit('approve the port', 'Change: FW-201')
        self.git('switch', '-q', 'candidate')
        self.git('merge', '--no-ff', '--no-commit', '-X', 'theirs', 'receiving')
        self.git('restore', '--source=receiving', '--staged', '--worktree', page)
        merge = self.commit('keep the approved record')
        self.write(windows, 'port to the current parent query')
        self.write(ancestors, 'independent checks')
        port = self.commit('port the query', 'Change: FW-505')
        pair = (self.introduction, proposal, original)
        expected = {name: self.git('rev-parse', f'{port}:{name}') for name in (windows, ancestors)}

        def findings(head=port, history=pair, base=receiving, version=None):
            with (patch('check_changes.WINDOWS_PARENT_HISTORY', history),
                  patch('check_changes.WINDOWS_PARENT_PORT', expected)):
                return '\n'.join(check_commits(self.root, base, head, version)[1])

        first = f'REL-6 {proposal[:12]}'
        second = f'REL-10 {original[:12]}'
        self.assertEqual(findings(), '')
        self.assertEqual(findings(base=self.introduction, version='0.1.2'), '')
        self.assertIn(first, findings(history=(self.base, proposal, original)))
        self.assertIn(second, findings(history=(self.introduction, proposal, port)))
        self.assertIn(first, findings(head=merge))
        self.assertIn(second, findings(base=proposal))
        self.assertIn(first, findings(version='0.1.3'))
        with patch('check_changes.visible_paths_at', return_value=(windows,)):
            self.assertIn(f'REL-11 {original[:12]}', findings())

        self.write('framework/extra', 'another change needs a trailer')
        extra = self.commit('an unrelated problem')
        self.assertIn(f'REL-13 {extra[:12]}', findings(extra))
        register(505, 'Approved', APPROVED)
        unrelated = self.commit('withdraw the specific approval for #163', 'Change: FW-201')
        self.assertIn(second, findings(unrelated))

        self.git('switch', '-qc', 'not-a-port', merge)
        self.write(windows, 'old implementation with a comment')
        self.write(ancestors, 'independent checks')
        old = self.commit('keep the old implementation', 'Change: FW-505')
        self.assertIn(second, findings(old))

        self.git('switch', '-qc', 'grok', port)
        with (self.root / page).open('a', encoding='utf-8') as stream:
            stream.write('\n| FW-402 | feature | Grok | Proposed |\n\n### FW-402 · Grok\n')
        self.commit('propose the local change', 'Change: FW-201')
        self.write('framework/grok', 'not approved')
        grok = self.commit('implement the local change', 'Change: FW-402')
        self.assertEqual(findings(grok).split(':')[0], f'REL-10 {grok[:12]}')

    def test_pure_ide_and_extension_changes_are_exempt_but_mixed_commits_are_not(self):
        self.write('ide/src/editor.ts', 'IDE only')
        self.commit('independent IDE change')
        self.write('extension/l10n/messages.json', 'Extension only')
        self.commit('independent Extension change')
        self.assert_pass(self.check(), 0)
        self.write('ide/src/editor.ts', 'mixed')
        self.write('docs/framework/quality/example.md', 'Framework docs')
        mixed = self.commit('mixed product change')
        self.assert_failure(self.check(), f'REL-13 {mixed[:12]}: missing Change:')

    def test_release_history_checks_both_client_layouts(self):
        for client in ('extension', 'extension/vscode'):
            for file in ('scripts/release.mjs', 'src/base/names.ts'):
                with self.subTest(client=client, file=file):
                    self.write(f'{client}/{file}', 'shared')
                    revision = self.commit('unregistered change')
                    self.assert_failure(self.check(), f'REL-13 {revision[:12]}: missing Change:')

    def test_draft_release_checks_the_generated_protocol_copy(self):
        release = {'number': 131, 'branch': 'feature/210-framework-0.0.4'}
        path = 'extension/vscode/src/base/frameworkProtocol.ts'
        self.write(path, 'shared protocol')
        revision = self.commit('change only the generated protocol copy')
        self.assert_failure(self.check(**release), f'REL-13 {revision[:12]}: missing Change:')

        self.write(path, 'registered shared protocol')
        self.commit('register the generated protocol copy change', 'Change: FW-202')
        self.assert_pass(self.check(base=revision, **release), 1)

    def test_git_trailer_validation_includes_multiple_values(self):
        self.write('framework/example', 'one')
        missing = self.commit('message with unrelated text', 'Change: FW-202\n\nExplanatory paragraph.')
        self.write('framework/example', 'two')
        invalid = self.commit('malformed trailer', 'Change: FW-202\nChange: FW-02')
        self.write('framework/example', 'three')
        unknown = self.commit('unknown trailer', 'Change: FW-999')
        result = self.check()
        self.assert_failure(result, f'REL-13 {missing[:12]}', f'REL-13 {invalid[:12]}', f'REL-6 {unknown[:12]}')
        self.write('framework/example', 'four')
        self.commit('two approved changes', 'Change: FW-202\nChange: FW-204')
        self.assert_pass(self.check(base=unknown), 1)

    def test_first_implementation_uses_parent_approval_and_flags_missing_dated_history(self):
        self.items['FW-202'] = ('Approved', '', 'No.')
        self.items['FW-204'] = ('Proposed', '', 'No.')
        self.write_register()
        self.commit('prepare two records', 'Change: FW-201')
        self.write('framework/example', 'implementation before approval')
        early = self.commit('implement too early', 'Change: FW-202\nChange: FW-204')
        for change in ('FW-202', 'FW-204'):
            self.items[change] = ('Approved', APPROVED, 'No.')
        self.write_register()
        self.commit('record the later decision', 'Change: FW-201')
        result = self.check()
        self.assert_failure(result, f'REL-10 {early[:12]}: FW-202', f'REL-10 {early[:12]}: FW-204')
        self.assertEqual(result.stderr.count('REL-10'), 2)

    def write_short_register(self):
        self.write('docs/framework/changes/0.0.3.md', '| FW-200 | An earlier change | Released |\n')
        self.write(REGISTER, (
            '| ID | Change | Status |\n'
            '| --- | --- | --- |\n'
            '| FW-201 | Keep the original register | Verified |\n'
            '| FW-202 | Show the last message | Verified |\n'
            '| FW-204 | Start with a saved setting | Verified |\n'
            '| FW-205 | Drop the old format | Rejected |\n\n'
            '### FW-204 · Start with a saved setting\n\n'
            '**Problem.** The saved setting is ignored.\n'
            '**Visible.** No.\n'
            '**History.**\n'
            f'- {APPROVED}\n'
        ))

    def test_short_register_keeps_outcomes_for_release_but_only_approved_bodies_authorize_work(self):
        self.write(MANIFEST, '[workspace.package]\nversion = "0.0.4"\n')
        self.write_short_register()
        self.commit('summarize completed entries', 'Change: FW-201')
        self.write('framework/example', 'use the active decision')
        active = self.commit('implement the setting', 'Change: FW-204')
        self.assert_pass(self.check(draft=False, branch='release/framework-0.0.4'), 2)

        self.write(REGISTER, (self.root / REGISTER).read_text() + '\n')
        maintenance = self.commit('cite a released row with no decision', 'Change: FW-200')
        self.write(ISLANDS, 'drivers\n')
        wrong = self.commit('cite a verified row alongside a real decision', 'Change: FW-202\nChange: FW-204')
        self.assert_failure(self.check(base=active), f'REL-10 {maintenance[:12]}: FW-200',
                            f'REL-10 {wrong[:12]}: FW-202', f'REL-27 {wrong[:12]}')

    def test_follow_up_still_requires_approval_in_its_parent(self):
        self.write('framework/example', 'approved implementation')
        self.commit('implement', 'Change: FW-202')
        self.write_short_register()
        self.commit('summarize the decision', 'Change: FW-204')
        self.write('framework/example', 'later implementation')
        follow_up = self.commit('cite a completed row again', 'Change: FW-202')
        self.assert_failure(self.check(), f'REL-10 {follow_up[:12]}: FW-202')

    def test_record_only_approval_does_not_count_as_implementation(self):
        self.items['FW-201'] = ('Released', APPROVED, 'No.')
        self.items['FW-202'] = ('Proposed', '', 'No.')
        self.write_register()
        self.commit('maintain tracker via its existing process', 'Change: FW-201')
        self.items['FW-202'] = ('Approved', APPROVED, 'No.')
        self.write_register()
        self.commit('record approval via its existing process', 'Change: FW-201')
        self.write('framework/example', 'approved implementation')
        self.commit('implement after approval', 'Change: FW-202')
        self.assert_pass(self.check(), 3)

    def test_visible_approval_must_predate_the_change_and_name_specific_behavior(self):
        self.items['FW-204'] = ('Approved', EXACT, 'Yes. Show "Ready".')
        self.write_register()
        self.commit('record a decision for a different item', 'Change: FW-201')
        self.items['FW-202'] = ('Approved', EXACT, 'Yes. Show "Ready".')
        self.write_register()
        self.write(VISIBLE_FILE, 'Ready')
        early = self.commit('change visible help and add its approval together', 'Change: FW-202')
        self.assert_failure(self.check(), f'REL-11 {early[:12]}', VISIBLE_FILE)
        self.write(VISIBLE_FILE, 'Ready again')
        self.commit('visible follow-up with prior approval', 'Change: FW-202')
        self.assert_pass(self.check(base=early), 1)

    def test_a_listed_path_can_stand_for_the_same_file_of_every_cli(self):
        for file in ('settings.jsonc', 'launch.rs', 'cases/settings.jsonc'):
            self.write(f'framework/crates/drivers/src/one/{file}', 'Ready')
        change = self.commit('change more than the listed file', 'Change: FW-202')
        failed = self.check()
        self.assert_failure(failed, f'REL-11 {change[:12]}', 'src/one/settings.jsonc')
        self.assertNotIn('src/one/launch.rs', failed.stdout + failed.stderr)
        self.assertNotIn('cases/settings.jsonc', failed.stdout + failed.stderr)

    def test_visible_approval_can_cite_tpm_precedent_and_the_table_can_move(self):
        self.git('mv', APPROVALS, PROCESS)
        self.items['FW-202'] = ('Approved',
                                '2026-12-02 Approved by the TPM from precedent (keep states legible):\n'
                                '  show "Ready" on first connection.',
                                'Yes. Show "Ready".')
        self.write_register()
        self.commit('move policy and record precedent', 'Change: FW-201')
        self.git('mv', VISIBLE_FILE, 'framework/crates/facade/src/help_output.rs')
        self.commit('rename the user-facing file', 'Change: FW-202')
        self.assert_pass(self.check(), 2)

    def test_visible_scope_approval_and_unresolved_text_references_do_not_qualify(self):
        self.items['FW-202'] = ('Approved',
                                '2026-12-02 Approved by the TPM from precedent (scope): added to the 0.0.4 scope.',
                                'No.')
        self.items['FW-204'] = ('Approved', '2026-12-02 Approved by the owner: the text above.', 'No.')
        self.write_register()
        self.commit('register scope and an unresolved approval', 'Change: FW-201')
        self.write(VISIBLE_FILE, 'Ready')
        self.commit('change requires exact approval', 'Change: FW-202\nChange: FW-204')
        self.assert_failure(self.check(), 'REL-11')

    def test_visible_approval_can_reference_the_exact_text_in_the_same_record(self):
        self.items['FW-202'] = ('Approved', '2026-12-02 Approved by the owner: the exact text above.',
                                'Yes. Show "Ready" when the connection opens.')
        self.write_register()
        self.commit('record the exact decision', 'Change: FW-201')
        self.write(VISIBLE_FILE, 'Ready')
        self.commit('use the recorded visible text', 'Change: FW-202')
        self.assert_pass(self.check(), 2)

    def test_islands_json_requires_prior_owner_approval_that_names_the_file(self):
        base = self.introduction
        for history in (
            f'2026-12-02 Approved by the TPM from precedent (the relay): give the relay a name in `{ISLANDS}`.',
            EXACT,
            f'2026-12-02 Approved by the owner: update the backup `{ISLANDS}.bak`.',
            f'2026-12-02 Approved by the owner: change `other/{ISLANDS}`.',
            f'2026-12-02 Approved by the owner: change `{ISLANDS} (copy)`.',
            f'2026-12-02 Approved by the owner: change `other {ISLANDS}`.',
            f'2026-12-02 Approved by the owner: change `{ISLANDS},old`.',
            f'2026-12-02 Approved by the owner: change ``{ISLANDS} (copy)``.',
            f'2026-12-02 Approved by the owner: change "other {ISLANDS}".',
            f'2026-12-29 Approved by the owner: "{ISLANDS} (copy)" may be updated.',
            f'2026-12-29 Approved by the owner: "{ISLANDS}!" may be updated.',
            f'2026-12-29 Approved by the owner: “{ISLANDS} (copy)!” may be updated.',
            '2026-12-02 Approved by the owner: give the relay a name in `extension/vscode/islands.json`.',
        ):
            with self.subTest(history):
                self.items['FW-202'] = ('Approved', history, 'No.')
                self.write_register()
                self.commit('record a decision that does not cover the islands', 'Change: FW-201')
                self.write(ISLANDS, history)
                revision = self.commit('change the islands', 'Change: FW-202')
                self.assert_failure(self.check(base=base), f'REL-27 {revision[:12]}')
                base = revision
        approval = f'2026-12-02 Approved by the owner: give the relay a name in `{ISLANDS}`.'
        self.items['FW-202'] = ('Approved', approval, 'No.')
        self.write_register()
        self.write(ISLANDS, 'too early')
        early = self.commit('change the islands and add the approval together', 'Change: FW-202')
        self.assert_failure(self.check(base=base), f'REL-27 {early[:12]}')
        self.write(ISLANDS, 'approved')
        self.commit('change the islands with prior approval', 'Change: FW-202')
        self.assert_pass(self.check(base=early), 1)

    def test_a_path_in_the_explanation_after_an_approval_does_not_count(self):
        base = self.introduction
        for history in (
            ISLANDS_RULE,
            f'2026-12-27 Approved by the owner: adopt this rule. It covers {ISLANDS}.',
            f'2026-12-27 Approved by the TPM from precedent (the relay): “Change {ISLANDS}.”',
        ):
            with self.subTest(history):
                self.items['FW-202'] = ('Approved', history, 'No.')
                self.write_register()
                self.commit('record the rule', 'Change: FW-201')
                self.write(ISLANDS, history)
                revision = self.commit('change the islands', 'Change: FW-202')
                self.assert_failure(self.check(base=base), f'REL-27 {revision[:12]}')
                base = revision

    def test_the_owner_can_quote_a_whole_decision_that_names_the_islands_file(self):
        history = f'2026-12-02 Approved by the owner: “Give the relay a name in {ISLANDS}.” (translated)'
        self.items['FW-202'] = ('Approved', history, 'No.')
        self.write_register()
        self.commit('record the quoted decision', 'Change: FW-201')
        self.write(ISLANDS, 'relay')
        self.commit('give the relay a name', 'Change: FW-202')
        self.assert_pass(self.check(), 2)

        history = f'2026-12-29 Approved by the owner: "{ISLANDS}" may be updated.'
        self.items['FW-202'] = ('Approved', history, 'No.')
        self.write_register()
        base = self.commit('quote just the file name at the start', 'Change: FW-201')
        self.write(ISLANDS, 'updated relay')
        self.commit('change the named file', 'Change: FW-202')
        self.assert_pass(self.check(base=base), 1)

    def test_a_mixed_commit_needs_a_separate_decision_for_help(self):
        islands = f'2026-12-02 Approved by the owner: give the relay a name in {ISLANDS}.'
        self.items['FW-202'] = ('Approved', islands, 'No.')
        self.write_register()
        self.commit('record only the islands decision', 'Change: FW-201')
        self.write(ISLANDS, 'relay')
        self.write(VISIBLE_FILE, 'Ready')
        early = self.commit('also change help', 'Change: FW-202')
        result = self.check()
        self.assert_failure(result, f'REL-11 {early[:12]}')
        self.assertNotIn('REL-27', result.stderr)
        self.items['FW-202'] = ('Approved', f'{islands}\n- {EXACT}', 'Yes. Show "Ready" when connected.')
        self.write_register()
        self.commit('record the separate wording decision', 'Change: FW-201')
        self.write(ISLANDS, 'relay\n')
        self.write(VISIBLE_FILE, 'Ready\n')
        self.commit('apply both decisions', 'Change: FW-202')
        self.assert_pass(self.check(base=early), 2)

    def test_the_islands_rule_does_not_approve_help_in_a_mixed_commit(self):
        islands = f'2026-12-02 Approved by the owner: give the relay a name in {ISLANDS}.'
        self.items['FW-202'] = ('Approved', islands, 'No.')
        self.items['FW-204'] = ('Approved', ISLANDS_RULE, 'No.')
        self.write_register()
        self.commit('record the rule and an approved island name', 'Change: FW-201')
        self.write(ISLANDS, 'relay')
        self.write(VISIBLE_FILE, 'Ready')
        both = 'Change: FW-202\nChange: FW-204'
        early = self.commit('change the help without a wording decision', both)
        result = self.check()
        self.assert_failure(result, f'REL-11 {early[:12]}', VISIBLE_FILE)
        self.assertNotIn('REL-27', result.stderr)

        self.items['FW-204'] = ('Approved', '2026-12-29 Approved by the owner: no user-facing text changes.', 'No.')
        self.write_register()
        self.commit('confirm the wording will stay the same', 'Change: FW-201')
        self.write(ISLANDS, 'relay\n')
        self.write(VISIBLE_FILE, 'Ready\n')
        self.commit('format the files without changing the help text', both)
        self.assert_pass(self.check(base=early), 2)

    def test_release_commit_needs_a_record_for_its_version(self):
        self.write('docs/framework/changes/0.0.5.md',
                   '| FW-300 | test | Later work | Approved |\n\n'
                   '### FW-300 · Later work\n\n'
                   f'**History.**\n\n- {APPROVED}\n')
        self.commit('record later work', 'Change: FW-201')
        self.write('framework/example', 'implementation of the later work')
        self.commit('implement later work', 'Change: FW-300')
        self.assert_pass(self.check(), 2)
        result = self.check(branch='release/framework-0.0.4')
        self.assert_failure(result, 'REL-6', 'FW-300 belongs to', REGISTER)
        self.assertNotIn('REL-17', result.stderr)

    def test_draft_and_ready_legacy_release_check_the_same_head_differently(self):
        legacy = {'number': 131, 'branch': 'feature/210-framework-0.0.4'}
        self.write('framework/example', 'approved change')
        self.commit('implement approved work', 'Change: FW-202')
        self.items['FW-202'] = ('Implemented', APPROVED, 'No.')
        self.write_register()
        self.commit('mark integrated work Implemented', 'Change: FW-201')
        self.assert_pass(self.check(**legacy), 2)
        self.assert_failure(self.check(draft=False, **legacy), 'REL-1', 'REL-17', 'FW-202 is Implemented')
        self.assert_pass(self.check(draft=False, branch=legacy['branch']), 2)

        self.write(MANIFEST, '[workspace.package]\nversion = "0.0.4"\n')
        self.commit('set the Framework version', 'Change: FW-204')
        for change in ('FW-201', 'FW-202', 'FW-204'):
            self.items[change] = ('Verified', APPROVED, 'No.')
        self.write_register()
        self.commit('record the successful release checks', 'Change: FW-201')
        for release in (legacy, {'branch': 'release/framework-0.0.4'}):
            with self.subTest(release=release):
                result = self.check(draft=False, **release)
                self.assert_pass(result, 4)
                self.assertIn('Framework 0.0.4 release version and verification passed.', result.stdout)

    def test_draft_release_still_checks_trailers(self):
        self.write('framework/example', 'missing trailer')
        self.commit('unregistered Framework work')
        result = self.check(branch='release/framework-0.0.4')
        self.assert_failure(result, 'REL-13')
        self.assertNotIn('REL-17', result.stderr)


if __name__ == '__main__':
    unittest.main()
