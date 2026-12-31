from copy import deepcopy
from hashlib import sha256
from io import BytesIO
import json
import os
import shutil
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from catalog import AcceptanceError, NATIVE_INSTALL_CASES
from check_native_install import (
    ASSET, REFUSALS, REFUSAL_STAGES, SUCCESS_MARKER, archive_metadata, corrupted_archive, install_success,
    installer_args, verified_install, wrong_build,
)
from evidence import digest
from native_framework import ROOT, SYSTEM_PATH, build_order, hash_file, source_identity

# What the installers of 0.1.0 and 0.1.1 added to each profile. BIN stands for the folder.
OLD_BLOCK = b"""# Facade PATH for 'BIN'
export PATH="$(
    _facade_bin='BIN'
    _facade_path=":${PATH-}:"
    while [ "${_facade_path#*":$_facade_bin:"}" != "$_facade_path" ]; do
        _facade_path=${_facade_path%%":$_facade_bin:"*}:${_facade_path#*":$_facade_bin:"}
    done
    if [ "$_facade_path" = : ]; then
        printf '%s' "$_facade_bin"
    else
        _facade_path=${_facade_path#:}
        printf '%s:%s' "$_facade_bin" "${_facade_path%:}"
    fi
)"
"""


def installed_observation(source, archive_sha, sidecar_sha, build, programs, corrupt_sha, *, producer_checkout=ROOT):
    scope = Path('/tmp/fci-install-policy-fixture')
    target = 'a1@fixture-host'
    cwd = str(scope / 'project')
    version = build.split('+', 1)[0]
    bin_dir = scope / 'state/framework/bin'
    executable = str(bin_dir / build / 'facade')
    machine = 'e3969844-767b-4587-a5c6-08835541efd5'
    runtime = {
        'reference': {'machine_id': machine, 'agent_id': 'a1'}, 'address': target, 'cwd': cwd,
        'fake': {'pid': 3, 'start_ticks': 30, 'executable': str(scope / 'fixture-bin/facade-fakecli')},
        'services': {name: {'pid': pid, 'start_ticks': 20, 'executable': executable}
                     for name, pid in (('daemon', 1), ('keeper', 2))},
        'durable_machine': [[machine, 'fixture-host']],
        'durable_agents': [['a1', 'installed-agent', 'qa-install', cwd, 3, 'time', None]],
    }
    tree = {build: [0o700, 'directory']}
    for name, program in programs.items():
        tree[name] = [0o777, 'link', f'{build}/{name}']
        tree[f'{build}/{name}'] = [0o700, 'file', program]
    settings_sha = 'c' * 64
    stable = digest({'install_tree': tree, 'runtime': runtime, 'settings_sha256': settings_sha})
    commands = []
    shell = str(bin_dir / 'facade')
    installer = producer_checkout / 'framework/install.sh'

    def record(label, args, stdout='', stderr='', status=0):
        commands.append({'label': label, 'args': args, 'status': status, 'stdout': stdout, 'stderr': stderr})

    def install(stage, expected=None):
        return installer_args(installer, scope / stage / ASSET, build, expected_build=expected)

    record('install candidate', install('candidate'), f'Installed Facade {build} in {bin_dir}.\n')
    record('select the same candidate again', install('candidate'), f'Facade {build} is already up to date in {bin_dir}.\n')
    record('installed Shell version', [shell, '--version'], f'facade {build}\n')
    record('start fake CLI', [shell, 'start', '-d', '--name', 'installed-agent', '--workdir',
                              cwd, 'qa-install', '--', 'candidate argument'],
           f'Started installed-agent ({target}) in the background.\n')
    screen = [shell, 'screen', target]
    record('read original screen', screen, 'Native install fixture')
    record('list the installed candidate agent', [shell, 'list'], f'installed-agent {target} qa-install {cwd}')
    record('use installed MCP relay', [str(bin_dir / 'facade-mcp')], '\n'.join(map(json.dumps, [
        {'jsonrpc': '2.0', 'id': 1, 'result': {'serverInfo': {'name': 'facade', 'version': version}}},
        {'jsonrpc': '2.0', 'id': 2, 'result': {'tools': [{'name': 'start_agent'}, {'name': 'list_agents'}]}},
    ])))
    refusals = {}
    for label, stage in zip(REFUSALS, REFUSAL_STAGES):
        marker = f'usable after {label}'
        manifest = '0' * 64 if label == 'wrong-digest' else archive_sha
        refusals[label] = {'archive_sha256': corrupt_sha if label == 'corrupted-bytes' else archive_sha,
                           'sidecar_sha256': sha256(f'{manifest}  {ASSET}\n'.encode()).hexdigest(),
                           'state_sha256': stable, 'live_marker': marker}
        record(f'screen before {label}', screen, 'Original screen')
        if label == 'wrong-build':
            pin = wrong_build(build)
            record(f'refuse {label}', install(stage, pin),
                   stderr=f'Error: Expected Facade Framework build {pin}, but the installation package contains {build}.'
                          ' Please pass the matching release package to --package and keep its SHA256SUMS file in the same folder.\n', status=1)
        else:
            record(f'refuse {label}', install(stage),
                   stderr=f'Error: SHA-256 verification failed for {ASSET}. Please rerun the installer to download fresh files. If you use --package, download the package and its matching SHA256SUMS file again first.\n', status=1)
        record(f'screen survived {label}', screen, 'Original screen')
        record(f'use the same fake CLI after {label}', [shell, 'type', target, marker, '--enter'])
        record(f'read screen after {label}', screen, marker)
    record('stop the fixture agent', [shell, 'stop', target])
    return {'source': source, 'archive_sha256': archive_sha, 'sidecar_sha256': sidecar_sha,
            'fixture': str(scope), 'build': build, 'version': version, 'program_sha256': programs,
            'installer_sha256': hash_file(ROOT / 'framework/install.sh'),
            'original_runtime': runtime, 'install_tree': tree, 'settings_sha256': settings_sha, 'fake_sha256': 'e' * 64,
            'commands': commands, 'refusals': refusals,
            'cleanup': {'status': 'pass', 'sockets_absent': True, 'log': 'no processes left\n'}}


def unix_archive(root):
    arch = 'arm64' if os.uname().machine in ('arm64', 'aarch64') else 'x64'
    return root / f'facade-framework-{os.uname().sysname.lower()}-{arch}.tar.gz'


def write_candidate(archive, sums, marker, program):
    with tarfile.open(archive, 'w:gz') as package:
        for name, data in (('VERSION', marker.encode('ascii')), ('LICENSE.txt', b'license'),
                           ('facade', program), ('facade-mcp', program)):
            entry = tarfile.TarInfo(name)
            entry.size = len(data)
            entry.mode = 0o755 if name.startswith('facade') else 0o644
            package.addfile(entry, BytesIO(data))
    sums.write_text(f'{hash_file(archive)}  {archive.name}\n')


def fake_unix_install(root, home):
    archive = unix_archive(root)
    write_candidate(archive, root / 'SHA256SUMS', '0.1.2\n', b"""#!/bin/sh
set -eu
if [ "$1" = --version ]; then echo 'facade 0.1.2'; exit; fi
mkdir -p "$FACADE_HOME/framework/bin"
cp "$0" "$FACADE_HOME/framework/bin/facade"
""")
    return ['sh', str(ROOT / 'framework/install.sh'), '--package', str(archive),
            '--install-root', str(home)]


def terminal_install(command, root, env):
    master, slave = os.openpty()
    try:
        subprocess.run(command, cwd=root, env=env, stdout=slave, check=True, timeout=15)
        return os.read(master, 8192).decode().replace('\r', '')
    finally:
        os.close(slave)
        os.close(master)


class NativeInstallEvidence(unittest.TestCase):
    def test_replays_install_evidence_from_another_runner_checkout(self):
        with tempfile.TemporaryDirectory(prefix='native-install-replay-') as directory:
            root = Path(directory)
            producer = root / 'runner-checkout'
            archive, sums, receipt, output = (root / name for name in (ASSET, 'SHA256SUMS', 'receipt', 'output'))
            run = 'github/1/1'
            source = {'revision': 'a' * 40, 'tree': 'b' * 40, 'run': run}
            build = f"0.1.6+1700000000.{source['revision']}"
            program = bytearray(20)
            program[:6] = b'\x7fELF\x02\x01'
            program[18] = 62
            write_candidate(archive, sums, build + '\n', program)
            _, programs, archive_sha, sidecar_sha = archive_metadata(archive, sums)
            saved = installed_observation(source, archive_sha, sidecar_sha, build, programs,
                                          sha256(corrupted_archive(archive)).hexdigest(), producer_checkout=producer)
            saved['success'] = {'case_ids': list(NATIVE_INSTALL_CASES), 'archive_sha256': archive_sha,
                                'evidence_sha256': digest(saved)}
            receipt.write_text(json.dumps(saved))
            output.write_text(SUCCESS_MARKER + json.dumps(saved['success']) + '\n')
            self.assertFalse(producer.exists())
            self.assertEqual(verified_install(archive, sums, receipt, output, run,
                                              producer_checkout=producer, source=source), 2)

            receipt.write_text(json.dumps({**saved, 'installer_sha256': '0' * 64}))
            with self.assertRaisesRegex(AcceptanceError, 'candidate program pair and installer'):
                verified_install(archive, sums, receipt, output, run, producer_checkout=producer, source=source)

    def test_candidate_marker_is_stamped_and_numeric_debug_archives_are_local(self):
        with tempfile.TemporaryDirectory(prefix='native-install-build-') as directory:
            root = Path(directory)
            archive, sums = root / ASSET, root / 'SHA256SUMS'
            program = bytearray(20)
            program[:6] = b'\x7fELF\x02\x01'
            program[18] = 62

            for build in (f"0.1.6+1700000000.{'a' * 40}", f"0.0.1+framework.1700000000.{'a' * 40}"):
                write_candidate(archive, sums, build + '\n', program)
                self.assertEqual(archive_metadata(archive, sums)[0], build)
            for local_build in ('0.1.6', '0.0.1+framework.dev'):
                write_candidate(archive, sums, local_build + '\n', program)
                with self.assertRaisesRegex(ValueError, 'build identity'):
                    archive_metadata(archive, sums)
                self.assertEqual(archive_metadata(archive, sums, local=True)[0], local_build)

    def test_packaged_upgrades_use_the_framework_version_line_before_the_number(self):
        legacy = build_order('0.1.6+1795920106.28030b7d7')
        current = build_order('0.0.1+framework.1.a')
        self.assertGreater(current, legacy)
        self.assertGreater(build_order('0.0.2+framework.dev'), current)
        self.assertGreater(build_order('0.1.0+framework.dev'), legacy)
        self.assertGreater(build_order('0.1.6+framework.1.b'), legacy)
        self.assertEqual(build_order('0.0.1+framework.1.b'), current)

    @unittest.skipUnless(hasattr(os, 'uname') and os.uname()[:1] == ('Linux',), 'exercises the Linux package fixture')
    def test_wrong_build_pin_is_refused_before_home_selection(self):
        with tempfile.TemporaryDirectory(prefix='native-install-pin-') as directory:
            root = Path(directory).resolve()
            archive, sums = root / ASSET, root / 'SHA256SUMS'
            target, profile, temp = (root / name for name in ('selected home', 'user', 'tmp'))
            profile.mkdir()
            temp.mkdir()
            build = f"0.1.6+1700000000.{'a' * 40}"
            pin = wrong_build(build)
            program = b'#!/bin/sh\nprintf "unexpected executable selection\\n" >&2\nexit 64\n'
            write_candidate(archive, sums, build + '\n', program)
            result = subprocess.run(
                installer_args(ROOT / 'framework/install.sh', archive, build, expected_build=pin),
                cwd=root, env={'PATH': SYSTEM_PATH, 'HOME': str(profile), 'FACADE_HOME': str(target), 'TMPDIR': str(temp)},
                capture_output=True, text=True, timeout=15,
            )
            self.assertEqual(result.returncode, 1, result.stderr)
            self.assertIn(f'Expected Facade Framework build {pin}, but the installation package contains {build}.', result.stderr)
            self.assertFalse(target.exists())
            self.assertEqual(list(profile.iterdir()), [])

    @unittest.skipUnless(shutil.which('pwsh'), 'requires PowerShell')
    def test_net_40_user_path_repair_preserves_an_existing_entry(self):
        # Run only the PATH calculation and update with an in-memory user PATH.
        script = (ROOT / 'framework/install.ps1').read_text()
        functions = (script[script.index('function Get-PathChange'):script.index('function Read-UserPath')]
                     + script[script.index('function Set-FacadePath'):script.index('function Write-PathSummary')])
        with tempfile.TemporaryDirectory(prefix='native-user-path-') as directory:
            env = {**os.environ, 'HOME': directory, 'USERPROFILE': directory, 'FACADE_HOME': directory}
            subprocess.run(['pwsh', '-NoProfile', '-NonInteractive', '-Command', functions + r"""
$ErrorActionPreference = 'Stop'
$bin = 'C:\Facade Home\framework\bin'
$stored = 'C:\Other'
function Read-UserPath { $script:stored }
function Read-MachinePath { $script:bin }
function Write-UserPath([string] $Value) { $script:stored = $Value }
$change = Set-FacadePath $bin $true
if (-not $change.Added -or $stored -cne "$bin;C:\Other") { throw 'Missing user entry' }
$stored = "C:\Other;$bin"
$env:Path = $stored
$change = Set-FacadePath $bin $true
if ($change.Added -or $stored -cne "C:\Other;$bin") { throw 'Reordered existing entry' }
if ($env:Path -cne $stored) { throw 'Reordered process PATH' }
$change = Set-FacadePath $bin $false
if ($env:Path -cne $stored -or $stored -cne "$bin;C:\Other") { throw 'New selection did not take precedence' }
"""], cwd=directory, env=env, check=True, timeout=15)

    @unittest.skipUnless(os.name == 'posix', 'exercises Unix PATH profiles')
    def test_net_40_reinstall_repairs_profiles_once(self):
        with tempfile.TemporaryDirectory(prefix='native-install-repair-') as directory:
            root = Path(directory).resolve()
            user, tools = root / 'user', root / 'tools'
            for folder in (user, tools):
                folder.mkdir()
            (tools / 'fish').touch(mode=0o700)
            home = user / '.facade'
            bin_dir = home / 'framework/bin'
            env = {'HOME': str(user), 'TMPDIR': str(root), 'PATH': f'{tools}:{SYSTEM_PATH}', 'SHELL': '/bin/sh'}
            command = fake_unix_install(root, home)

            def install(*args, **extra):
                return subprocess.run(command + list(args), cwd=root, env={**env, **extra},
                                      capture_output=True, text=True, check=True, timeout=15).stdout

            self.assertEqual(install('--no-path'), f'Installed Facade 0.1.2 in {bin_dir}.\n')
            receipt = f'Facade 0.1.2 is already up to date in {bin_dir}.\n'
            self.assertEqual(install(FACADE_UPGRADE_REPORT='1'), receipt)
            self.assertEqual(install('--no-path'), receipt)
            self.assertEqual([file.name for file in user.iterdir()], ['.facade'])

            login, shell, bash, zsh = (user / name for name in ('.bash_login', '.profile', '.bashrc', '.zshrc'))
            config = user / '.config/fish/conf.d/facade.fish'
            line = b'export PATH="$HOME/.facade/framework/bin:$PATH"\n'
            login.write_bytes(b'# no newline')
            self.assertEqual(install(), receipt)
            self.assertEqual(login.read_bytes(), b'# no newline\n' + line)
            for file in (shell, bash, zsh):
                self.assertEqual(file.read_bytes(), b'\n' + line)
            self.assertEqual(config.read_text(), f"\nfish_add_path --path --prepend --move '{bin_dir}'\n")
            self.assertEqual({file.name for file in home.iterdir()}, {'framework'})

            # Only an exact copy of the block of 0.1.0 and 0.1.1 is replaced, and an earlier line is left alone.
            block = OLD_BLOCK.replace(b'BIN', os.fsencode(bin_dir))
            edited = block.replace(b'while ', b'while  ')
            earlier = f"export PATH='{bin_dir}':\"$PATH\"\n".encode()
            actual = root / 'actual profile'
            actual.write_bytes(b'# caf\xe9 \\n\r\n\n' + block + b'# after\n')
            actual.chmod(0o640)
            shell.unlink()
            shell.symlink_to('../actual profile')
            bash.write_bytes(edited)
            zsh.unlink()
            login.write_bytes(earlier)
            output = terminal_install(command, root, env)
            self.assertIn('  PATH: Added to ~/.bashrc, ~/.zshrc\n', output)
            self.assertIn('  PATH: Updated in ~/.profile\n', output)
            self.assertTrue(output.endswith('\n  Next: Open a new terminal, or run: . ~/.profile\n'
                                            '        Then run: facade --help\n'))
            self.assertTrue(shell.is_symlink())
            self.assertEqual(actual.stat().st_mode & 0o777, 0o640)
            self.assertEqual(actual.read_bytes(), b'# caf\xe9 \\n\r\n\n' + line + b'# after\n')
            self.assertEqual(bash.read_bytes(), edited + b'\n' + line)
            self.assertEqual(zsh.read_bytes(), b'\n' + line)
            self.assertEqual(login.read_bytes(), earlier)

            files = [actual, bash, zsh, login, config]
            for file in files:
                os.utime(file, (100, 100))
            output = terminal_install(command, root, env)
            self.assertIn('  PATH: Already configured in your shell profiles\n', output)
            self.assertEqual(output.count('  PATH:'), 1)
            self.assertTrue(all(file.stat().st_mtime == 100 for file in files))

            zsh.write_bytes(b'# mine\n')
            zsh.chmod(0o444)
            if not os.access(zsh, os.W_OK):
                result = subprocess.run(command, cwd=root, env=env, capture_output=True, text=True, timeout=15)
                self.assertEqual(result.returncode, 1)
                self.assertIn(f'Error: Cannot safely update {zsh}. Check the path', result.stderr)
                self.assertEqual(zsh.read_bytes(), b'# mine\n')

    @unittest.skipUnless(os.name == 'posix', 'exercises Unix PATH profiles')
    def test_net_40_each_home_puts_its_own_folder_on_path(self):
        with tempfile.TemporaryDirectory(prefix='native-install-path-') as directory:
            root = Path(directory).resolve()
            user = root / 'user'
            user.mkdir()
            env = {'HOME': str(user), 'TMPDIR': str(root), 'PATH': SYSTEM_PATH}
            homes = [user / '.facade', root / """Pat's "$HOME" `home` \\ here"""]
            for home in homes:
                subprocess.run(fake_unix_install(root, home), cwd=root, env=env, capture_output=True, check=True,
                               timeout=15)
            # Bash reads .bashrc by itself if its input is a socket.
            for shell, profile in [('sh', '.profile'), ('bash', '.bashrc'), ('zsh', '.zshrc')]:
                if shutil.which(shell, path=SYSTEM_PATH):
                    result = subprocess.run([shell, '-ec', '. "$1"; printf "%s\\n" "$PATH"', '--', str(user / profile)],
                                            env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True,
                                            check=True, timeout=5)
                    self.assertEqual(result.stdout, f'{homes[1]}/framework/bin:{homes[0]}/framework/bin:{SYSTEM_PATH}\n')

    @patch('check_native_install.archive_metadata')
    def test_requires_current_candidate_and_both_cases_after_cleanup(self, metadata):
        with tempfile.TemporaryDirectory(prefix='native-install-evidence-') as directory:
            root = Path(directory)
            archive, sums, receipt, output = (root / name for name in ('archive', 'SHA256SUMS', 'receipt', 'output'))
            archive.write_bytes(b'archive bytes')
            sums.write_text('checksum input\n')
            attempt = 'local/install-1'
            version, programs = '0.1.6', {'facade': 'a' * 64, 'facade-mcp': 'b' * 64}
            source = source_identity(attempt)
            build = f"{version}+1700000000.{source['revision']}"
            archive_sha, sidecar_sha = hash_file(archive), hash_file(sums)
            corrupt_sha = sha256(corrupted_archive(archive)).hexdigest()
            metadata.return_value = (build, programs, archive_sha, sidecar_sha)
            saved = installed_observation(source, archive_sha, sidecar_sha, build, programs, corrupt_sha)
            success = install_success(saved, build, programs, archive_sha, corrupt_sha)
            saved['success'] = success
            receipt.write_text(json.dumps(saved))
            marker = SUCCESS_MARKER + json.dumps(success) + '\n'
            output.write_text(marker)
            self.assertEqual(verified_install(archive, sums, receipt, output, attempt), 2)
            with self.assertRaisesRegex(AcceptanceError, 'source and attempt'):
                verified_install(archive, sums, receipt, output, 'local/install-2')
            for changed in ('', marker + marker, marker.replace(NATIVE_INSTALL_CASES[0], 'other-case')):
                with self.subTest(output=changed):
                    output.write_text(changed)
                    with self.assertRaisesRegex(AcceptanceError, 'exact cases and archive'):
                        verified_install(archive, sums, receipt, output, attempt)
            output.write_text(marker)
            receipt.write_text(json.dumps({**saved, 'cleanup': {**saved['cleanup'], 'log': 'scan failed\n'}}))
            with self.assertRaisesRegex(AcceptanceError, 'cleanup did not complete'):
                verified_install(archive, sums, receipt, output, attempt)
            for field in ('original_runtime', 'install_tree', 'commands', 'refusals'):
                altered = {key: value for key, value in saved.items() if key != field}
                receipt.write_text(json.dumps(altered))
                with self.subTest(missing=field), self.assertRaisesRegex(AcceptanceError, 'observations are incomplete'):
                    verified_install(archive, sums, receipt, output, attempt)
            widened = deepcopy(saved)
            widened['install_tree'][f'{build}/facade'][0] = 0o755
            receipt.write_text(json.dumps(widened))
            with self.assertRaisesRegex(AcceptanceError, 'candidate launchers and program bytes'):
                verified_install(archive, sums, receipt, output, attempt)
            changed_state = deepcopy(saved)
            changed_state['refusals']['wrong-digest']['state_sha256'] = '0' * 64
            receipt.write_text(json.dumps(changed_state))
            with self.assertRaisesRegex(AcceptanceError, 'preserve the working installation'):
                verified_install(archive, sums, receipt, output, attempt)
            duplicate = {**saved, 'commands': [*saved['commands'], saved['commands'][0]]}
            receipt.write_text(json.dumps(duplicate))
            with self.assertRaisesRegex(AcceptanceError, 'unexpected commands after stopping'):
                verified_install(archive, sums, receipt, output, attempt)
            changed_route = deepcopy(saved)
            next(record for record in changed_route['commands'] if record['label'] == 'installed Shell version')['args'] = [
                '/some/other/facade', '--version']
            receipt.write_text(json.dumps(changed_route))
            with self.assertRaisesRegex(AcceptanceError, 'exact command and outcome for installed Shell version'):
                verified_install(archive, sums, receipt, output, attempt)
            changed_pin = deepcopy(saved)
            wrong = next(record for record in changed_pin['commands'] if record['label'] == 'refuse wrong-build')
            wrong['args'][wrong['args'].index('--expected-build') + 1] = build
            receipt.write_text(json.dumps(changed_pin))
            with self.assertRaisesRegex(AcceptanceError, 'exact command and outcome for refuse wrong-build'):
                verified_install(archive, sums, receipt, output, attempt)
            changed_installer = deepcopy(saved)
            for record in changed_installer['commands']:
                if record['args'][0] == 'sh':
                    record['args'][1] = '/wrong/checkout/framework/install.sh'
            receipt.write_text(json.dumps(changed_installer))
            with self.assertRaisesRegex(AcceptanceError, 'exact command and outcome for install candidate'):
                verified_install(archive, sums, receipt, output, attempt)
            changed_digest = deepcopy(saved)
            changed_digest['refusals']['corrupted-bytes']['archive_sha256'] = 'd' * 64
            receipt.write_text(json.dumps(changed_digest))
            with self.assertRaisesRegex(AcceptanceError, 'preserve the working installation'):
                verified_install(archive, sums, receipt, output, attempt)
            receipt.write_text(json.dumps(saved))
            archive.write_bytes(b'different bytes')
            with self.assertRaisesRegex(AcceptanceError, 'candidate archive and checksum file'):
                verified_install(archive, sums, receipt, output, attempt)
