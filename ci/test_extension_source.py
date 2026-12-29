"""DEV-14: exercise the workflow's source guard before builds and signing access."""

import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
WORKFLOW = ROOT / '.github/workflows/extension-check.yml'
SHA = 'a' * 40


def steps(text):
    """Keep the actual step text, including the shell that the runner executes."""
    body = text.split('    steps:\n', 1)[1]
    starts = [match.start() for match in re.finditer(r'^      - ', body, re.MULTILINE)]
    return [body[start:end] for start, end in zip(starts, starts[1:] + [len(body)])]


def named(blocks, name):
    matches = [block for block in blocks if block.startswith(f'      - name: {name}\n')]
    if len(matches) != 1:
        raise AssertionError(f'Expected one workflow step named {name}')
    return matches[0]


def shell(block):
    lines = block.split('        run: |\n', 1)[1].splitlines()
    result = []
    for line in lines:
        if line and not line.startswith('          '):
            break
        result.append(line[10:] if line else '')
    return '\n'.join(result) + '\n'


def input_block(section, name):
    match = re.search(
        rf'^      {name}:\n(.*?)(?=^      \w|^    \w|^  \w|\Z)',
        section, re.MULTILINE | re.DOTALL,
    )
    if match is None:
        raise AssertionError(f'Missing workflow input {name}')
    return match.group(1)


class ExtensionSourceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.workflow = WORKFLOW.read_text()
        cls.blocks = steps(cls.workflow)
        cls.selection = named(cls.blocks, 'Select the Framework source')
        cls.checkout_check = named(cls.blocks, 'Verify the source checkout')
        cls.evidence_check = named(cls.blocks, 'Verify the source before package evidence')

    def run_shell(self, script, **values):
        with tempfile.TemporaryDirectory(prefix='facade-source-policy-') as directory:
            root = Path(directory)
            output = root / 'github-env'
            output.touch()
            env = {
                'PATH': os.environ.get('PATH', os.defpath),
                'HOME': directory,
                'SOURCE_CHOICE': 'source',
                'SIGN': 'true',
                'FRAMEWORK_ONLY': 'false',
                'RUN_REF': 'refs/heads/release/framework-0.0.5',
                'RUN_SHA': SHA,
                'CHECKOUT_REF': '',
                'GITHUB_ENV': str(output),
                **values,
            }
            result = subprocess.run(
                ['bash', '--noprofile', '--norc', '-e', '-o', 'pipefail', '-c', script],
                cwd=root, env=env, text=True, capture_output=True, timeout=10,
            )
            return result, output.read_text()

    def select(self, **values):
        return self.run_shell(shell(self.selection), **values)

    def assert_rejected(self, **values):
        result, output = self.select(**values)
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(output, '', 'A refused request must not select released programs')

    def test_release_builds_locate_the_current_client_or_a_pre_move_tag(self):
        layout = shell(named(self.blocks, 'Locate the VS Code client in the source checkout'))
        for manifest, client in (('vscode/package.json', 'vscode'), ('package.json', '.')):
            with self.subTest(manifest=manifest):
                setup = f'mkdir vscode && touch {manifest}\n'
                result, output = self.run_shell(setup + layout, GITHUB_OUTPUT='/dev/stdout')
                self.assertEqual(result.returncode, 0, result.stderr)
                directory = 'extension/vscode' if client == 'vscode' else 'extension'
                self.assertEqual(result.stdout, f'client={directory}\n')
                self.assertEqual(output, f'CLIENT_DIR={client}\n')
        result, output = self.run_shell(layout, GITHUB_OUTPUT='/dev/stdout')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('Missing VS Code package manifest', result.stdout)
        self.assertEqual(output, '')

    def test_source_accepts_both_branch_families_and_only_the_same_checkout(self):
        for branch in ['refs/heads/release/framework-0.0.5', 'refs/heads/integration/framework-0.0.5']:
            for ref in ['', branch, SHA]:
                with self.subTest(branch=branch, ref=ref):
                    result, output = self.select(RUN_REF=branch, CHECKOUT_REF=ref)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(output, 'FACADE_FRAMEWORK_PROGRAMS=source\n')

    def test_source_rejects_other_calling_contexts(self):
        for ref in [
            '', 'refs/heads/main', 'refs/heads/feature/source-signing',
            'refs/tags/framework/0.0.5', 'refs/pull/136/merge',
            'refs/heads/release/', 'refs/heads/integration/',
            'refs/heads/releases/framework-0.0.5', 'refs/heads/integration-other/head',
            'release/framework-0.0.5',
        ]:
            with self.subTest(ref=ref):
                self.assert_rejected(RUN_REF=ref)

    def test_an_allowed_context_cannot_select_another_checkout(self):
        for ref in [
            'refs/heads/feature/source-signing', 'refs/heads/main', 'refs/tags/framework/0.0.5',
            'refs/heads/integration/another-head', 'refs/heads/release/another-head',
            'release/framework-0.0.5', 'b' * 40,
        ]:
            with self.subTest(ref=ref):
                self.assert_rejected(CHECKOUT_REF=ref)

    def test_source_requires_the_complete_run_sha(self):
        for sha in ['', 'a' * 39, 'a' * 41, 'g' * 40, 'refs/heads/release/framework-0.0.5']:
            with self.subTest(sha=sha):
                self.assert_rejected(RUN_SHA=sha)

    def test_unknown_source_choices_do_not_fall_back(self):
        for choice in ['', 'release', 'SOURCE', 'other']:
            with self.subTest(choice=choice):
                self.assert_rejected(SOURCE_CHOICE=choice)

    def test_default_keeps_the_previous_sign_and_framework_only_combinations(self):
        for sign in ['', 'false', 'true']:
            for framework_only in ['', 'false', 'true']:
                with self.subTest(sign=sign, framework_only=framework_only):
                    result, output = self.select(
                        SOURCE_CHOICE='default', SIGN=sign, FRAMEWORK_ONLY=framework_only,
                        RUN_REF='refs/tags/framework/0.0.5', CHECKOUT_REF='b' * 40,
                    )
                    self.assertEqual(result.returncode, 0, result.stderr)
                    expected = 'release' if sign == 'true' and framework_only != 'true' else 'source'
                    self.assertEqual(output, f'FACADE_FRAMEWORK_PROGRAMS={expected}\n')

    def test_actual_checkout_must_match_before_build_and_before_evidence(self):
        # The shell body is unchanged; only the git process is stood in for.
        git = "git() { [[ \"$*\" == 'rev-parse HEAD' ]] || return 2; printf '%s\\n' \"$FIXTURE_HEAD\"; }\n"
        for block in [self.checkout_check, self.evidence_check]:
            for head in [SHA, 'b' * 40, '']:
                with self.subTest(step=block.splitlines()[0], head=head):
                    result, output = self.run_shell(
                        git + shell(block), EXPECTED_SOURCE_SHA=SHA, FIXTURE_HEAD=head,
                    )
                    self.assertEqual(result.returncode == 0, head == SHA, result.stderr)
                    self.assertEqual(output, '')

    def test_both_entry_points_use_the_same_guard_and_safe_input_transport(self):
        dispatch = self.workflow.split('  workflow_dispatch:\n', 1)[1].split('  workflow_call:\n', 1)[0]
        call = self.workflow.split('  workflow_call:\n', 1)[1].split('\npermissions:\n', 1)[0]
        for section, kind in [(dispatch, 'choice'), (call, 'string')]:
            block = input_block(section, 'framework_source')
            self.assertIn(f'        type: {kind}\n', block)
            self.assertIn('        default: default\n', block)
            if kind == 'choice':
                self.assertIn('        options: [default, source]\n', block)
            mac = input_block(section, 'mac_sign')
            self.assertIn('        type: boolean\n', mac)
            self.assertIn('        default: false\n', mac)
        self.assertNotIn('        if:', self.selection, 'Both entry points must execute the guard')
        self.assertIn('        working-directory: ${{ runner.temp }}\n', self.selection)
        for key, expression in {
            'SOURCE_CHOICE': "(!inputs || toJSON(inputs) == '{}') && 'default' || inputs.framework_source",
            'SIGN': 'inputs.sign', 'FRAMEWORK_ONLY': 'inputs.framework_only',
            'RUN_REF': 'github.ref', 'RUN_SHA': 'github.sha', 'CHECKOUT_REF': 'inputs.ref',
        }.items():
            self.assertIn('          ' + key + ': ${{ ' + expression + ' }}\n', self.selection)
        self.assertNotIn('${{', shell(self.selection), 'Inputs must not be interpolated into shell code')
        self.assertNotIn('github.event_name', self.selection, 'Reusable calls keep their caller context')
        for block in [self.checkout_check, self.evidence_check]:
            self.assertIn("        if: inputs.framework_source == 'source'\n", block)
            self.assertIn('          EXPECTED_SOURCE_SHA: ${{ github.sha }}\n', block)
            self.assertNotIn('${{', shell(block))

    def test_checkout_and_signing_steps_cannot_bypass_the_guards(self):
        checkout = next(block for block in self.blocks if block.startswith('      - uses: actions/checkout@'))
        self.assertIn(
            "          ref: ${{ inputs.framework_source == 'source' && github.sha || inputs.ref || '' }}\n",
            checkout,
        )
        selection_index = self.blocks.index(self.selection)
        checkout_index = self.blocks.index(checkout)
        checked_index = self.blocks.index(self.checkout_check)
        self.assertEqual(selection_index, 0)
        self.assertEqual(checkout_index, 1)
        self.assertEqual(checked_index, 2)
        for label in [
            'Rust toolchain for framework', 'Artifact Signing client',
            'Sign the macOS Framework programs', 'Sign the standalone Windows programs',
        ]:
            self.assertLess(checked_index, self.blocks.index(named(self.blocks, label)))
        azure = next(block for block in self.blocks if block.startswith('      - uses: azure/login@'))
        self.assertLess(checked_index, self.blocks.index(azure))
        package = next(block for block in self.blocks if block.startswith('      - run: npm run package '))
        self.assertLess(checked_index, self.blocks.index(package))
        evidence = named(self.blocks, 'Record the tested native package digests')
        self.assertEqual(self.blocks.index(self.evidence_check) + 1, self.blocks.index(evidence))
        self.assertIn('native-package-evidence.mjs stamp build', shell(evidence))
        self.assertIn('--mac-signing "$RUNNER_TEMP/facade-macos-signing.json"', shell(evidence))
        self.assertIn('$FACADE_SIGN', shell(evidence))
        job_env = self.workflow.split('    env:\n', 1)[1].split('    defaults:\n', 1)[0]
        self.assertNotIn('FACADE_FRAMEWORK_PROGRAMS:', job_env)

    def test_product_tag_callers_retain_their_existing_inputs(self):
        release = (ROOT / '.github/workflows/extension-release.yml').read_text()
        caller = release.split('    uses: ./.github/workflows/extension-check.yml\n', 1)[1]
        caller = caller.split('    secrets:\n', 1)[0]
        for line in [
            '      ref: ${{ needs.plan.outputs.source }}',
            '      sign: true', '      mac_sign: true',
            "      framework_only: ${{ needs.plan.outputs.product == 'framework' }}",
            "      package_only: ${{ needs.plan.outputs.package_only == 'true' }}",
        ]:
            self.assertIn(line + '\n', caller)
        self.assertNotIn('framework_source:', caller)


if __name__ == '__main__':
    unittest.main()
