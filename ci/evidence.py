"""Run explicit acceptance bindings and verify the exact case receipts they produce."""

import hashlib
import json
import os
import platform
import re
import select
import shutil
import signal
import subprocess
import tempfile
import time
import tomllib
from concurrent.futures import CancelledError, ThreadPoolExecutor
from contextlib import suppress
from pathlib import Path
from threading import Event
from urllib.request import urlopen

from catalog import AcceptanceError, MOCHA_JOURNEYS, json_object, read_json, require_same_ids
from editor_archive import EDITOR, stage_editor

ANSI = re.compile(r'\x1b\[[0-?]*[ -/]*[@-~]')
PLATFORM = 'linux-x64'
HARNESS_FILES = (
    'framework/scripts/leftovers.sh',
    'framework/scripts/test-all.sh',
    'extension/vscode/src/test/integration/index.ts',
    'extension/vscode/src/test/integration/journey.it.ts',
    'extension/vscode/src/test/integration/run.ts',
    'extension/vscode/src/test/integration/builtinFixtures.ts',
    'extension/vscode/src/test/integration/cutover.ts',
    'extension/vscode/src/test/integration/cutoverDriver.ts',
)
INPUT_FILES = (*HARNESS_FILES, '.github/workflows/ci-acceptance.yml', 'docs/process/ci.md')
EDITOR_PASS = 'Facade acceptance test '
REMOTE_EDITOR_EVIDENCE = 'remote editor evidence '
REMOTE_WORKTREE_SCENARIO = 'a_remote_worktree_is_shared_by_the_shell_and_editor'
REPLACEMENT_JOURNEY = 'replacement-in-flight'
PACKAGE_INPUTS = {
    REPLACEMENT_JOURNEY: ('prior', 'candidate'),
    'install-pair': ('candidate',),
    'upgrade-pair': ('prior', 'candidate'),
    'cutover-live': ('prior', 'candidate'),
    'cutover-uncertain': ('prior', 'candidate'),
}
PRIOR_VSIX_URL = 'https://github.com/y5ez3g/facadecode/releases/download/extension/0.1.5/'
PRIOR_VSIX = {
    'facadecode-linux-x64-0.1.5.vsix': (829818, '9c5e719ff7101a45dded2fae0a2923f521a1c2aceb179b5d6859acf11c0dc523'),
    'facadecode-window-0.1.5.vsix': (191918, '6c43c4ef644ff956a19904a8dffdd439da14a5f1ae50b7d78b4c6e7376ac9712'),
}
SCOPE_PATHS = {b'CI_ACCEPTANCE_ROOT', b'FACADE_HOME', b'HOME', b'TMPDIR', b'VSCODE_PORTABLE', b'XDG_RUNTIME_DIR'}


def digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(',', ':')).encode()).hexdigest()


def git(root, *args):
    result = subprocess.run(['git', '-C', str(root), *args], capture_output=True, text=True, check=True)
    return result.stdout.strip()


def run_identity(local_id, env):
    run_id, attempt = (env.get(key, '') for key in ('GITHUB_RUN_ID', 'GITHUB_RUN_ATTEMPT'))
    if run_id or attempt:
        if local_id or not all(re.fullmatch(r'[1-9][0-9]*', value) for value in (run_id, attempt)):
            raise AcceptanceError('expected a GitHub run ID and attempt')
        return f'github/{run_id}/{attempt}'
    if not local_id or not re.fullmatch(r'[A-Za-z0-9._-]+', local_id):
        raise AcceptanceError('provide a unique local --run-id for this attempt')
    return f'local/{local_id}'


def make_plan(root, pilots, run_id):
    dirty = git(
        root, 'status', '--porcelain', '--untracked-files=normal', '--', 'framework', 'extension',
        *(f':(exclude){path}' for path in HARNESS_FILES),
    )
    if dirty:
        raise AcceptanceError(f'pilot evidence requires committed product sources:\n{dirty}')
    policy_files = sorted((root / 'ci').glob('*.py')) + [root / path for path in INPUT_FILES]
    implementation = {
        path.relative_to(root).as_posix(): hashlib.sha256(path.read_bytes()).hexdigest()
        for path in policy_files
    }
    plan = {
        'revision': git(root, 'rev-parse', 'HEAD'),
        'tree': git(root, 'rev-parse', 'HEAD^{tree}'),
        'platform': PLATFORM,
        'editor': EDITOR,
        'rust': tomllib.loads((root / 'framework/rust-toolchain.toml').read_text())['toolchain']['channel'],
        'node_major': (root / 'extension/.nvmrc').read_text().strip(),
        'run': run_id,
        'catalog': hashlib.sha256((root / 'ci/cases.json').read_bytes()).hexdigest(),
        'implementation': digest(implementation),
        'cases': pilots,
    }
    packages = {stage for binding in pilots.values() for stage in PACKAGE_INPUTS.get(binding.get('journey'), ())}
    if 'prior' in packages:
        plan['prior_vsix'] = {name: sha for name, (_, sha) in PRIOR_VSIX.items()}
    if 'candidate' in packages:
        extension = read_json(root / 'extension/vscode/package.json')
        window = read_json(root / 'extension/vscode/window/package.json')
        plan['candidate_vsix'] = [
            f'{extension["name"]}-{PLATFORM}-{extension["version"]}.vsix',
            f'{window["name"]}-{window["version"]}.vsix',
        ]
    plan['id'] = digest(plan)
    return plan


def runtime():
    if platform.system() == 'Linux' and platform.machine() == 'x86_64':
        return PLATFORM
    raise AcceptanceError('the acceptance pilots require a native Linux x64 runner')


def execution_groups(cases):
    groups = {}
    for case_id, binding in cases.items():
        runner = binding['runner']
        if runner in ('framework-scenario', 'extension-unit'):
            key = (runner, binding['target'])
        else:
            key = (runner, binding['journey'], binding['implementation'], binding['built_in'])
        groups.setdefault(key, {})[case_id] = binding
    for cases_in_group in groups.values():
        unique = {binding['name']: binding for binding in cases_in_group.values()}
        yield cases_in_group, [unique[name] for name in sorted(unique)]


def observed_framework_tests(names, output):
    count = len(names)
    results = re.findall(r'^test (.+?) \.\.\. (.+)$', output, re.M)
    summaries = re.findall(r'^test result: (.+)$', output, re.M)
    return (
        re.findall(r'^running (\d+) tests?\s*$', output, re.M) == [str(count)]
        and sorted(results) == [(name, 'ok') for name in sorted(names)]
        and len(summaries) == 1
        and summaries[0].startswith(f'ok. {count} passed; 0 failed; 0 ignored;')
    )


def observed_remote_worktree(output):
    if not observed_framework_tests([REMOTE_WORKTREE_SCENARIO], output):
        return False
    records = [line.removeprefix(REMOTE_EDITOR_EVIDENCE)
               for line in output.splitlines() if line.startswith(REMOTE_EDITOR_EVIDENCE)]
    if len(records) != 1:
        return False
    try:
        record = json.loads(records[0], object_pairs_hook=json_object)
    except ValueError:
        return False
    if not isinstance(record, dict) or not isinstance(record.get('reference'), dict):
        return False
    reference = record['reference']
    return (
        record.get('implementation') == 'framework'
        and record.get('viewers') == [2, 3, 2]
        and isinstance(record.get('origin'), str) and bool(record['origin'])
        and isinstance(reference.get('machine_id'), str) and bool(reference['machine_id'])
        and reference['machine_id'] != record['origin']
        and re.fullmatch(r'a[0-9]+', str(reference.get('agent_id'))) is not None
        and record.get('address') == f'{reference["agent_id"]}@devbox'
        and type(record.get('pid')) is int and record['pid'] > 0
        and isinstance(record.get('cwd'), str) and Path(record['cwd']).is_absolute()
        and Path(record['cwd']).parts[-2:] == ('project.worktrees', 'feat-x')
        and record.get('marker') == 'Editor typed into the remote worktree'
    )


def observed_pass(bindings, output):
    output = ANSI.sub('', output)
    binding = bindings[0]
    if binding['runner'] == 'framework-scenario':
        return observed_framework_tests([entry['name'] for entry in bindings], output)
    if binding['runner'] == 'extension-unit':
        return observed_mocha_tests([entry['name'] for entry in bindings], binding['target'], output)
    markers = [line.removeprefix(EDITOR_PASS) for line in output.splitlines() if line.startswith(EDITOR_PASS)]
    try:
        records = [json.loads(marker, object_pairs_hook=json_object) for marker in markers]
    except ValueError:
        return False
    if not all(
        isinstance(record, dict) and record.keys() == {'name', 'implementation'}
        and isinstance(record['name'], str) and isinstance(record['implementation'], str)
        for record in records
    ):
        return False
    observations = sorted((record['name'], record['implementation']) for record in records)
    expected = sorted((entry['name'], entry['implementation']) for entry in bindings)
    return observations == expected and (
        binding['journey'] != 'remote-worktree' or observed_remote_worktree(output)
    )

def observed_mocha_tests(names, target, output):
    try:
        report = json.loads(output, object_pairs_hook=json_object)
    except ValueError:
        return False
    if not isinstance(report, dict) or not isinstance(report.get('stats'), dict):
        return False
    counts = [report['stats'].get(key) for key in ('tests', 'passes', 'failures', 'pending')]
    if not all(type(count) is int for count in counts) or counts != [len(names), len(names), 0, 0]:
        return False
    if report.get('failures') != [] or report.get('pending') != []:
        return False
    spec = ('build', 'out', 'test', f'{target}.js')
    for field in ('tests', 'passes'):
        rows = report.get(field)
        if not isinstance(rows, list) or not all(
            isinstance(row, dict) and isinstance(row.get('fullTitle'), str) and row.get('err') == {}
            and isinstance(row.get('file'), str) and Path(row['file']).is_absolute()
            and Path(row['file']).parts[-len(spec):] == spec
            for row in rows
        ):
            return False
        if sorted(row['fullTitle'] for row in rows) != sorted(names):
            return False
    return True


def mocha_pattern(names):
    patterns = [re.sub(r'([\\.^$|?*+()[\]{}])', r'\\\1', name) for name in names]
    return '^(?:' + '|'.join(patterns) + ')$'


def command_for(root, bindings, log_path, vscode, env):
    binding = bindings[0]
    if binding['runner'] == 'framework-scenario':
        return root / 'framework', [
            'sh', 'scripts/test-all.sh', str(log_path.with_suffix('')), '--', '--locked', '-p', 'facade-scenarios',
            '--test', binding['target'], '--', '--exact', '--test-threads=1',
            *(entry['name'] for entry in bindings),
        ], env
    names = [entry['name'] for entry in bindings]
    if binding['runner'] == 'extension-unit':
        return root / 'extension/vscode', [
            'node', 'node_modules/mocha/bin/mocha.js', '--ui', 'tdd', '--timeout', '30000',
            '--require', 'build/out/test/setup.js', '--grep', mocha_pattern(names),
            '--reporter', 'json', '--reporter-option', f'output={log_path}',
            f'build/out/test/{binding["target"]}.js',
        ], env
    editor_env = {
        **env,
        'VSCODE_EXECUTABLE': str(vscode),
        'FACADE_IT_IMPLEMENTATION': binding['implementation'],
        'FACADE_IT_ONLY': binding['journey'],
        'FACADE_IT_BUILT_IN': binding['built_in'],
    }
    if binding['journey'] in MOCHA_JOURNEYS:
        editor_env['FACADE_IT_GREP'] = mocha_pattern(names)
        editor_env['FACADE_IT_EXPECT_TESTS'] = json.dumps(names)
    else:
        editor_env['FACADE_IT_EXPECT_DRIVER'] = binding['name']
        if binding['journey'] in ('activation-failure', 'incompatible-activation'):
            # Observe the outcome of Facade Framework startup through the real workbench.
            editor_env['FACADE_IT_IMPLEMENTATION'] = 'framework'
    return root / 'extension/vscode', ['xvfb-run', '-a', 'node', 'build/out/test/integration/run.js'], editor_env


def child_exit_code(process, timeout, cancelled):
    if cancelled is None:
        return process.wait(timeout=timeout)
    deadline = time.monotonic() + timeout
    while not cancelled.is_set():
        remaining = max(0, deadline - time.monotonic())
        try:
            return process.wait(timeout=min(0.25, remaining))
        except subprocess.TimeoutExpired:
            if time.monotonic() >= deadline:
                raise
    raise CancelledError()


def stop_child_group(process):
    with suppress(ProcessLookupError):
        os.killpg(process.pid, signal.SIGTERM)
    try:
        process.wait(timeout=2)
    except subprocess.TimeoutExpired:
        with suppress(ProcessLookupError):
            os.killpg(process.pid, signal.SIGKILL)


def execute(args, cwd, env, log, *, timeout=900, cancelled=None):
    if cancelled is not None and cancelled.is_set():
        return 'cancelled'
    try:
        with subprocess.Popen(
            args, cwd=cwd, env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
        ) as process:
            try:
                return 'pass' if child_exit_code(process, timeout, cancelled) == 0 else 'fail'
            except (subprocess.TimeoutExpired, KeyboardInterrupt, CancelledError) as error:
                stop_child_group(process)
                if isinstance(error, KeyboardInterrupt):
                    raise
                return 'cancelled' if isinstance(error, CancelledError) else 'timeout'
    except OSError as error:
        print(error, file=log, flush=True)
        return 'infra-error'


def download_prior_vsix(directory):
    directory.mkdir()
    for name, (size, sha) in PRIOR_VSIX.items():
        url = PRIOR_VSIX_URL + name
        print(f'Downloading pinned prior VSIX {name}', flush=True)
        try:
            with urlopen(url, timeout=45) as reply:
                contents = reply.read(size + 1)
        except OSError as error:
            raise AcceptanceError(f'could not download {name}: {error}') from error
        if len(contents) != size or hashlib.sha256(contents).hexdigest() != sha:
            raise AcceptanceError(f'{name}: downloaded prior VSIX does not match the pinned digest')
        (directory / name).write_bytes(contents)


def build_extension(root, env, output_dir, package_update=False):
    build = (['npm', 'run', 'package', '--', '--target', PLATFORM] if package_update
             else ['npm', 'run', 'bundle'])
    # CI tests the checkout's own Framework unless the caller chose other programs (DEV-14)
    env = {'FACADE_FRAMEWORK_PROGRAMS': 'source', **env}
    with (output_dir / 'editor-build.log').open('w') as log:
        for args in (
            ['npm', 'ci'], ['npm', 'run', 'compile'], build, ['node', 'scripts/build-it.mjs'],
        ):
            print(f'Preparing editor: {" ".join(args)}', flush=True)
            print('$ ' + ' '.join(args), file=log, flush=True)
            status = execute(args, root / 'extension/vscode', env, log)
            if status != 'pass':
                return status
    return 'pass'


def editor_identity(vscode):
    if not vscode.is_absolute() or not vscode.is_file() or not os.access(vscode, os.X_OK):
        raise AcceptanceError('--vscode must be an absolute, executable path to the pinned official VS Code')
    app = vscode.resolve().parent / 'resources/app'
    product = json.loads((app / 'product.json').read_text())
    package = json.loads((app / 'package.json').read_text())
    identity = {'version': package.get('version'), 'commit': product.get('commit')}
    if product.get('applicationName') != 'code' or product.get('dataFolderName') != '.vscode' or identity != EDITOR:
        raise AcceptanceError(f'{vscode}: expected official VS Code {EDITOR}, found {identity}')
    return identity


def binding_paths(directory, bindings):
    base = directory / digest(bindings)[:12]
    console = base.with_suffix('.console.log')
    suffixes = {'framework-scenario': '.log.full', 'extension-unit': '.mocha.json'}
    observation = base.with_suffix(suffixes.get(bindings[0]['runner'], '.console.log'))
    return observation, console, base.with_suffix('.complete.json')


def update_package_digests(plan, output_dir, stages):
    packages = {}
    for stage in stages:
        names = plan[f'{stage}_vsix']
        folder = output_dir / f'{stage}-vsix'
        if folder.is_symlink() or not folder.is_dir():
            raise AcceptanceError(f'missing or invalid {stage} update package directory')
        require_same_ids(set(names), {file.name for file in folder.iterdir()}, f'{stage} update packages')
        packages[stage] = {}
        for name in names:
            file = folder / name
            if name != Path(name).name or not file.is_file() or file.is_symlink():
                raise AcceptanceError(f'missing or invalid {stage} update package {name}')
            packages[stage][name] = hashlib.sha256(file.read_bytes()).hexdigest()
    if 'prior' in packages and packages['prior'] != plan['prior_vsix']:
        raise AcceptanceError('the prior update packages do not match the pinned digests')
    return packages


def completion_record(plan, bindings, observation, console):
    record = {
        'plan': plan['id'],
        'run': plan['run'],
        'bindings': bindings,
        'status': 'pass',
        'observation': {'name': observation.name, 'sha256': hashlib.sha256(observation.read_bytes()).hexdigest()},
        'cleanup': {'name': console.name, 'sha256': hashlib.sha256(console.read_bytes()).hexdigest()},
    }
    stages = PACKAGE_INPUTS.get(bindings[0].get('journey'))
    if stages:
        record['vsix'] = update_package_digests(plan, observation.parent, stages)
    return record


def verify_completion(plan, bindings, directory):
    observation, console, completion = binding_paths(directory, bindings)
    for path in dict.fromkeys((observation, console, completion)):
        if not path.is_file() or path.is_symlink():
            raise AcceptanceError(f'missing log or completion record {path.name}')
    if read_json(completion) != completion_record(plan, bindings, observation, console):
        raise AcceptanceError('observation or cleanup does not match this binding and attempt')
    if console.read_text(errors='replace').splitlines()[-1:] != ['no processes left']:
        raise AcceptanceError(f'cleanup did not complete in {console.name}')
    if not observed_pass(bindings, observation.read_text(errors='replace')):
        raise AcceptanceError(f'no exact passing observation in {observation.name}')
    return observation.name


def reclaim_scope_processes(isolated, stream, executable=None):
    # PID handles prevent signaling a reused PID after verifying the live process's scope.
    if not hasattr(os, 'pidfd_open') or not hasattr(signal, 'pidfd_send_signal'):
        print('PID handles are unavailable for interrupted fixture cleanup.', file=stream)
        return
    scope = os.fsencode(isolated)

    def inside(value):
        return value == scope or value.startswith(scope + b'/')

    for entry in Path('/proc').iterdir():
        if not entry.name.isdecimal():
            continue
        try:
            if entry.stat().st_uid != os.getuid():
                continue
            pid = int(entry.name)
            descriptor = os.pidfd_open(pid)
            try:
                if executable is not None and not (entry / 'exe').samefile(executable):
                    continue
                try:
                    cwd = os.fsencode(os.readlink(entry / 'cwd'))
                except OSError:
                    cwd = b''
                env = (entry / 'environ').read_bytes().split(b'\0')
                paths = (item.partition(b'=') for item in env)
                if inside(cwd) or any(name in SCOPE_PATHS and inside(value) for name, _, value in paths):
                    completed = select.poll()
                    completed.register(descriptor, select.POLLIN)
                    signal.pidfd_send_signal(descriptor, signal.SIGTERM)
                    if not completed.poll(1000):
                        signal.pidfd_send_signal(descriptor, signal.SIGKILL)
                        completed.poll(1000)
                    name = f' ({executable.name})' if executable is not None else ''
                    print(f'Stopped owned fixture process {pid}{name}.', file=stream, flush=True)
            finally:
                os.close(descriptor)
        except (FileNotFoundError, ProcessLookupError, PermissionError):
            continue


def clean_scope(root, isolated, env, stream, interrupted, *, editor=None):
    if not interrupted and editor is not None:
        # Chromium can leave its detached crash-reporting helper after the editor exits.
        crashpad = editor.resolve().with_name('chrome_crashpad_handler')
        if crashpad.is_file():
            try:
                reclaim_scope_processes(isolated, stream, executable=crashpad)
            except OSError as error:
                print(f'Editor crash reporter cleanup: {error}', file=stream, flush=True)
    command = ['sh', 'framework/scripts/leftovers.sh', str(isolated)]
    # Detached services can finish a launch after an interrupted process's first sweep.
    for _ in range(3 if interrupted else 1):
        if interrupted:
            try:
                reclaim_scope_processes(isolated, stream)
            except OSError as error:
                print(f'Interrupted fixture cleanup: {error}', file=stream, flush=True)
        cleanup = execute(command, root, env, stream, timeout=30)
        if cleanup == 'pass':
            break
    return cleanup


def run_binding(root, bindings, output_dir, vscode, env, cancelled=None):
    output, stdout, _ = binding_paths(output_dir, bindings)
    isolated = Path(tempfile.mkdtemp(prefix='fci-', dir='/tmp'))
    runtime_dir = isolated / 'runtime'
    runtime_dir.mkdir(mode=0o700)
    cwd, args, test_env = command_for(
        root, bindings, output, vscode,
        {**env, 'CI_ACCEPTANCE_ROOT': str(isolated), 'TMPDIR': str(isolated), 'XDG_RUNTIME_DIR': str(runtime_dir)},
    )
    status = 'interrupted'
    with stdout.open('w') as stream:
        try:
            status = execute(args, cwd, test_env, stream, cancelled=cancelled)
        finally:
            interrupted = status in ('cancelled', 'interrupted', 'timeout')
            editor = vscode if bindings[0]['runner'] == 'extension-editor' else None
            cleanup = clean_scope(root, isolated, env, stream, interrupted, editor=editor)
            if cleanup == 'pass':
                try:
                    shutil.rmtree(isolated)
                except OSError as error:
                    print(error, file=stream)
                    cleanup = 'fail'
            if cleanup != 'pass':
                print(f'Cleanup {cleanup}. Kept {isolated} for diagnosis.', file=stream)
                status = 'cleanup-fail' if status == 'pass' else f'{status}+cleanup-fail'
    if status == 'pass' and (not output.is_file() or not observed_pass(bindings, output.read_text(errors='replace'))):
        status = 'missing-pass'
    if status != 'pass':
        return status, stdout.name
    return status, output.name if output.is_file() else stdout.name


def binding_product(binding):
    # The remote worktree case needs both products, so its editor binding runs with the editor job.
    return 'extension' if binding['runner'] in ('extension-editor', 'extension-unit') else 'framework'


def run_pilots(root, plan, product, output_dir, vscode, *, editor_stage, editor_workers=2):
    host = runtime()
    selected = {key: binding for key, binding in plan['cases'].items() if binding_product(binding) == product}
    if not selected:
        raise AcceptanceError(f'{product}: no executable PR pilot bindings')
    editor = editor_identity(vscode) if product == 'extension' and vscode is not None else None
    output_dir.mkdir(parents=True, exist_ok=False)
    env = {
        key: value for key, value in os.environ.items()
        if not key.startswith(('FACADE_', 'CLAUDE_', 'XDG_', 'GIT_', 'RUSTUP_TOOLCHAIN'))
        and key != 'VSCODE_EXECUTABLE'
    }
    env.setdefault('CC_x86_64_unknown_linux_musl', 'musl-gcc')
    rustc = subprocess.check_output(['rustup', 'which', 'rustc'], cwd=root / 'framework', env=env, text=True).strip()
    rust = subprocess.check_output([rustc, '--version'], cwd=root / 'framework', env=env, text=True).strip()
    if not rust.startswith(f'rustc {plan["rust"]} '):
        raise AcceptanceError(f'expected pinned Rust {plan["rust"]}, observed {rust}')
    (output_dir / 'rustc-version.txt').write_text(rust + '\n')
    env.update(RUSTC=rustc, RUSTC_WRAPPER='', RUSTC_WORKSPACE_WRAPPER='')
    node = None
    if product == 'extension':
        node = subprocess.check_output(['node', '--version'], cwd=root / 'extension/vscode', env=env, text=True).strip()
        if not node.startswith(f'v{plan["node_major"]}.'):
            raise AcceptanceError(f'expected Node {plan["node_major"]}, observed {node}')
        (output_dir / 'node-version.txt').write_text(node + '\n')
    started = time.monotonic()
    if product == 'extension' and vscode is None:
        print(f'Staging official VS Code {EDITOR["version"]}', flush=True)
        vscode = stage_editor(root / 'extension/vscode/.vscode-test', editor_stage,
                              output_dir / 'editor-download.log', env)
        editor = editor_identity(vscode)
    package_stages = sorted({
        stage for binding in selected.values() for stage in PACKAGE_INPUTS.get(binding.get('journey'), ())
    })
    released = output_dir / 'prior-vsix'
    if 'prior' in package_stages:
        download_prior_vsix(released)
    prepared = build_extension(root, env, output_dir, package_update='candidate' in package_stages) if product == 'extension' else 'pass'
    candidate_packages = output_dir / 'candidate-vsix'
    staged_digests = {}
    if 'candidate' in package_stages and prepared == 'pass':
        candidate_packages.mkdir()
        for name in plan['candidate_vsix']:
            if name != Path(name).name:
                raise AcceptanceError(f'invalid candidate update package name {name}')
            shutil.copyfile(root / 'extension/vscode' / 'build' / 'vsix' / name, candidate_packages / name)
        staged_digests = update_package_digests(plan, output_dir, package_stages)
    preparation_ms = round((time.monotonic() - started) * 1000)
    cancelled = Event() if product == 'extension' and prepared == 'pass' else None

    def run_group(group):
        group_cases, bindings = group
        names = ', '.join(binding['name'] for binding in bindings)
        print(f'Running {bindings[0]["runner"]} {names}', flush=True)
        started = time.monotonic()
        if prepared == 'pass':
            stages = PACKAGE_INPUTS.get(bindings[0].get('journey'), ())
            group_env = env.copy()
            if 'prior' in stages:
                group_env['FACADE_IT_RELEASED'] = str(released)
            if 'candidate' in stages:
                group_env['FACADE_IT_CURRENT'] = str(candidate_packages)
            status, log = run_binding(root, bindings, output_dir, vscode, group_env, cancelled)
            if status == 'pass':
                observation, console, completion = binding_paths(output_dir, bindings)
                record = completion_record(plan, bindings, observation, console)
                if stages and record['vsix'] != {stage: staged_digests[stage] for stage in stages}:
                    status = 'update-packages-changed'
                else:
                    completion.write_text(json.dumps(record, indent=2) + '\n')
        else:
            status, log = f'build-{prepared}', 'editor-build.log'
        elapsed_ms = round((time.monotonic() - started) * 1000)
        return [
            {'id': case_id, 'status': status, 'binding': binding, 'log': log, 'elapsed_ms': elapsed_ms}
            for case_id, binding in group_cases.items()
        ]

    results = []
    groups = execution_groups(selected)
    if cancelled is not None:
        # Test contexts and displays are isolated. The staged binaries are shared and read-only here.
        with ThreadPoolExecutor(max_workers=editor_workers) as workers:
            pending = []
            try:
                for group in groups:
                    pending.append(workers.submit(run_group, group))
                for future in pending:
                    results.extend(future.result())
            except (Exception, KeyboardInterrupt):
                cancelled.set()
                for future in pending:
                    future.cancel()
                raise
    else:
        for group in groups:
            results.extend(run_group(group))
    if make_plan(root, plan['cases'], plan['run']) != plan:
        raise AcceptanceError('acceptance inputs changed during the run')
    receipt = {
        'plan': plan['id'], 'revision': plan['revision'], 'tree': plan['tree'], 'platform': host,
        'run': plan['run'], 'preparation_ms': preparation_ms, 'results': results,
        'product': product, 'editor': editor, 'rust': rust, 'node': node,
    }
    receipt_path = output_dir / 'receipt.json'
    temporary = receipt_path.with_suffix('.tmp')
    temporary.write_text(json.dumps(receipt, indent=2) + '\n')
    temporary.replace(receipt_path)
    return receipt_path


def verify_receipts(plan, receipts, product=None):
    if not receipts:
        raise AcceptanceError('no pilot receipts supplied')
    expected = {
        case_id: binding for case_id, binding in plan['cases'].items()
        if product is None or binding_product(binding) == product
    }
    if not expected:
        raise AcceptanceError('no cases selected for verification')
    groups = {case_id: bindings for cases, bindings in execution_groups(expected) for case_id in cases}
    verified_logs = {}
    seen = set()
    failures = []
    for path in receipts:
        receipt = read_json(path)
        fields = {'plan', 'revision', 'tree', 'platform', 'run', 'preparation_ms', 'results', 'product', 'editor', 'rust', 'node'}
        if not isinstance(receipt, dict) or receipt.keys() != fields or not isinstance(receipt['results'], list):
            raise AcceptanceError('invalid receipt format')
        if receipt['plan'] != plan['id'] or any(
            receipt[key] != plan[key] for key in ('revision', 'tree', 'platform', 'run')
        ):
            raise AcceptanceError('receipt does not match this source, plan, platform or attempt')
        if type(receipt['preparation_ms']) is not int or receipt['preparation_ms'] < 0:
            raise AcceptanceError('invalid preparation duration')
        if not isinstance(receipt['rust'], str) or not receipt['rust'].startswith(f'rustc {plan["rust"]} '):
            raise AcceptanceError('wrong Rust toolchain in receipt')
        receipt_product = receipt['product']
        if receipt_product not in ('framework', 'extension'):
            raise AcceptanceError('invalid receipt product')
        if receipt_product == 'extension' and (
            not isinstance(receipt['node'], str) or not receipt['node'].startswith(f'v{plan["node_major"]}.')
        ):
            raise AcceptanceError('wrong Node version in receipt')
        for item in receipt['results']:
            if not isinstance(item, dict) or item.keys() != {'id', 'status', 'binding', 'log', 'elapsed_ms'}:
                raise AcceptanceError('invalid case result')
            case_id = item['id']
            if not isinstance(case_id, str) or case_id not in expected or case_id in seen:
                raise AcceptanceError(f'invalid or duplicate result for {case_id!r}')
            if binding_product(expected[case_id]) != receipt_product:
                raise AcceptanceError(f'{case_id}: wrong receipt product')
            seen.add(case_id)
            if item['binding'] != expected[case_id]:
                failures.append(f'{case_id}: wrong runner, implementation or selector')
            if item['status'] != 'pass':
                failures.append(f'{case_id}: {item["status"]!r}')
            elif receipt['editor'] != (plan['editor'] if receipt_product == 'extension' else None):
                failures.append(f'{case_id}: wrong editor build')
            if type(item['elapsed_ms']) is not int or item['elapsed_ms'] < 0:
                failures.append(f'{case_id}: invalid case duration')
            log = item['log']
            if not isinstance(log, str) or not log or log != Path(log).name or log in ('.', '..'):
                failures.append(f'{case_id}: invalid log reference')
            elif item['status'] == 'pass' and item['binding'] == expected[case_id]:
                bindings = groups[case_id]
                key = (path.parent, digest(bindings))
                try:
                    if key not in verified_logs:
                        verified_logs[key] = verify_completion(plan, bindings, path.parent)
                    if log != verified_logs[key]:
                        raise AcceptanceError('wrong log for this group of exact test bindings')
                except AcceptanceError as error:
                    failures.append(f'{case_id}: {error}')
    require_same_ids(set(expected), seen, 'pilot results')
    if failures:
        raise AcceptanceError('\n'.join(failures))
    return len(seen)
