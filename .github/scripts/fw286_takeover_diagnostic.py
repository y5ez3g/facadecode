#!/usr/bin/env python3
"""Retain one native takeover scenario's logs without bypassing test-all (ENG-21)."""

import datetime
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import stat
import subprocess
import sys
import time


SOURCE_SHA = "c76e55f1c38672e90a816d389c2d73fd413e4993"
BRANCH = "refs/heads/feature/345-intel-takeover-diagnostic"
CASE = "messages_sent_through_a_takeover_arrive_once_each_after_a_short_pause"
TEST_ARGS = [CASE, "--exact", "--nocapture", "--test-threads=1"]
CUT_SECONDS = 600
EVIDENCE_ERROR = 70
DIAGNOSTIC_CUT = 124
SCENARIO_FILES = {
    "daemon.log": "home/framework/logs/daemon.log",
    "keeper.log": "home/framework/logs/keeper.log",
    "fake.log": "fake.log",
    "ran.log": "build-0.0.6+framework.dev/ran.log",
}
EVIDENCE_FILES = {
    "provisioning-start.txt", "toolchain.log", "build-timing.log", "build-helpers.log",
    "build-upgrade.jsonl", "build-upgrade.stderr", "metadata.json", "artifacts.json",
    "homes.txt", "runner.json", "test-all.log", "test-all.log.full", "test-all.log.stderr",
    "test-all-exit.json", *SCENARIO_FILES,
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def utc():
    return datetime.datetime.now(datetime.timezone.utc).isoformat()


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


def digest(path):
    hasher = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            hasher.update(chunk)
    return hasher.hexdigest()


def command(args, cwd):
    return subprocess.check_output(args, cwd=cwd, text=True).strip()


def context():
    require(os.environ.get("GITHUB_ACTIONS") == "true", "GHA execution required")
    require(os.environ.get("GITHUB_EVENT_NAME") == "workflow_dispatch", "dispatch required")
    require(os.environ.get("GITHUB_REF") == BRANCH, "unexpected diagnostic ref")
    require(os.environ.get("GITHUB_RUN_ATTEMPT") == "1", "no repeat attempt is authorized")
    require(platform.system() == "Darwin" and platform.machine() == "x86_64", "native Darwin x64 required")
    root = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True)
    paths = {}
    for key, leaf in [("control", "fw286-control"), ("evidence", "fw286-evidence"), ("scratch", "f286-t")]:
        path = Path(os.environ[f"FW286_{key.upper()}"])
        require(path.resolve(strict=True) == root / leaf and not path.is_symlink(), f"unexpected {key} path")
        paths[key] = path.resolve(strict=True)
    workspace = Path(os.environ["GITHUB_WORKSPACE"]).resolve(strict=True)
    paths["source"] = workspace / "source"
    paths["envelope"] = workspace / "envelope"
    paths["framework"] = paths["source"] / "framework"
    require(Path(__file__).resolve() == paths["control"] / "runner.py", "private runner copy required")
    return paths


def clean_source(paths):
    require(command(["git", "rev-parse", "HEAD"], paths["source"]) == SOURCE_SHA, "source SHA changed")
    require(not command(["git", "status", "--porcelain", "--untracked-files=no"], paths["source"]), "source files changed")


def prepare(paths):
    clean_source(paths)
    envelope = os.environ["FW286_ENVELOPE_SHA"]
    require(re.fullmatch(r"[0-9a-f]{40}", envelope), "invalid envelope SHA")
    require(envelope == os.environ["GITHUB_SHA"], "workflow and dispatch SHAs differ")
    require(command(["git", "rev-parse", "HEAD"], paths["envelope"]) == envelope, "envelope checkout differs")
    require(not any(paths["scratch"].iterdir()), "scratch must start empty")
    require("CARGO_BUILD_TARGET" not in os.environ, "an explicit build target is not allowed")
    require("CARGO_TARGET_DIR" not in os.environ, "use the unchanged native target directory")
    require("CARGO_TARGET_X86_64_APPLE_DARWIN_RUNNER" not in os.environ, "prebuild must not use the runner")
    rustc = command(["rustc", "-vV"], paths["framework"])
    require("host: x86_64-apple-darwin" in rustc.splitlines(), "toolchain is not native x64")
    require("release: 1.98.1" in rustc.splitlines(), "toolchain differs from the pinned release")
    original = paths["envelope"] / ".github/scripts/fw286_takeover_diagnostic.py"
    require(digest(original) == digest(Path(__file__)), "private runner differs from envelope")
    write_json(paths["evidence"] / "metadata.json", {
        "prepared_utc": utc(), "source_sha": SOURCE_SHA, "envelope_sha": envelope,
        "runner_sha256": digest(Path(__file__)), "rustc": rustc,
        "cargo": command(["cargo", "-V"], paths["framework"]),
        "uname": command(["uname", "-m"], paths["framework"]),
        "run_id": os.environ["GITHUB_RUN_ID"], "run_attempt": 1,
        "cache_exact_hit": os.environ.get("FW286_CACHE_EXACT_HIT", ""),
        "disk_free_bytes": shutil.disk_usage(paths["framework"]).free,
        "framework": str(paths["framework"]), "cut_seconds": CUT_SECONDS,
    })


def pin(paths):
    clean_source(paths)
    framework = paths["framework"]
    package = (framework / "tests/Cargo.toml").read_text(encoding="utf-8")
    require(re.search(r'^name = "facade-scenarios"$', package, re.MULTILINE), "unexpected scenario package")
    matches = []
    for line in (paths["evidence"] / "build-upgrade.jsonl").read_text(encoding="utf-8").splitlines():
        record = json.loads(line)
        target = record.get("target", {})
        if (record.get("reason") == "compiler-artifact" and target.get("name") == "upgrade"
                and target.get("kind") == ["test"] and record.get("profile", {}).get("test")
                and Path(target["src_path"]).resolve() == framework / "tests/tests/upgrade.rs"):
            matches.append(record)
    require(len(matches) == 1, "expected exactly one upgrade test artifact")
    executable = Path(matches[0]["executable"])
    debug = framework / "target/debug"
    require(executable.parent.resolve() == debug / "deps" and executable.name.startswith("upgrade-"), "unexpected executable path")
    require(executable.is_file() and not executable.is_symlink(), "test artifact must be a regular file")
    helpers = {}
    for name in ["facade", "facade-mcp", "facade-fakecli"]:
        path = debug / name
        require(path.is_file() and not path.is_symlink(), f"missing native helper: {name}")
        helpers[name] = {"path": str(path), "sha256": digest(path)}
    selection = {
        "source_sha": SOURCE_SHA, "executable": str(executable.resolve()),
        "sha256": digest(executable), "args": TEST_ARGS, "helpers": helpers,
        "package_id": matches[0]["package_id"], "pinned_utc": utc(),
    }
    write_json(paths["control"] / "selection.json", selection)
    write_json(paths["evidence"] / "artifacts.json", selection)


def isolated_tmp(paths):
    tmp = Path(os.environ["TMPDIR"]).resolve(strict=True)
    require(tmp.parent == paths["scratch"] and tmp.name.startswith("facade-test-all."), "not test-all scratch")
    require(Path(os.environ["HOME"]).resolve() == tmp / "home", "HOME differs from test-all")
    require(Path(os.environ["FACADE_HOME"]).resolve() == tmp / "home/.facade", "fallback home differs")
    require(Path(os.environ["GIT_CONFIG_GLOBAL"]).resolve() == tmp / "gitconfig", "Git isolation differs")
    require("FACADE_AGENT" not in os.environ, "agent identity leaked into test-all")
    require(os.environ.get("CARGO_INCREMENTAL") == "0" and os.environ.get("CARGO_BUILD_JOBS") == "2", "build isolation differs")
    return tmp


def copy_logs(paths, receipt):
    home_log = paths["evidence"] / "homes.txt"
    require(home_log.is_file() and not home_log.is_symlink(), "missing scenario home index")
    homes = home_log.read_text(encoding="utf-8").splitlines()
    require(len(homes) == 1, "expected exactly one scenario home")
    home = Path(homes[0])
    base = home.parent
    tmp = Path(receipt["tmpdir"])
    require(home.name == "home" and base.parent.resolve() == tmp, "home is outside this test-all run")
    require(re.fullmatch(rf"fcs-takeoverload-{receipt['child_pid']}-\d+-[0-9a-f]+", base.name), "home belongs to another testcase")
    require(not base.is_symlink() and not home.is_symlink(), "scenario home cannot be a symlink")
    base = base.resolve(strict=True)
    receipt["home"] = str(home.resolve(strict=True))
    receipt["files"] = {}
    for name, relative in SCENARIO_FILES.items():
        source = base / relative
        entry = {"source": str(source)}
        receipt["files"][name] = entry
        if not source.exists():
            entry["status"] = "missing"
            continue
        require(source.resolve(strict=True) == source and source.is_file(), f"not a regular in-home log: {name}")
        # O_NOFOLLOW also rejects a changed final symlink before copying the whitelist (ENG-23).
        with os.fdopen(os.open(source, os.O_RDONLY | os.O_NOFOLLOW), "rb") as incoming:
            require(stat.S_ISREG(os.fstat(incoming.fileno()).st_mode), f"not a regular log: {name}")
            destination = paths["evidence"] / name
            with destination.open("xb") as outgoing:
                shutil.copyfileobj(incoming, outgoing)
        entry.update(status="copied", sha256=digest(destination), size=destination.stat().st_size)
    require(all(entry["status"] == "copied" for entry in receipt["files"].values()), "scenario logs are incomplete")


def run_test(paths, args):
    # Exclusive creation forbids a second executable invocation, including an accidental retry.
    with (paths["control"] / "invoked").open("x", encoding="utf-8") as marker:
        marker.write(utc() + "\n")
    receipt = {"state": "validating", "started_utc": utc(), "raw_child_exit": None, "cut": False}
    receipt_path = paths["evidence"] / "runner.json"
    write_json(receipt_path, receipt)
    child = None
    started = None
    status = EVIDENCE_ERROR
    try:
        selection = read_json(paths["control"] / "selection.json")
        require(selection["source_sha"] == SOURCE_SHA and selection["args"] == TEST_ARGS, "selection changed")
        require(args == [selection["executable"], *TEST_ARGS], "unexpected executable or arguments")
        require(digest(Path(args[0])) == selection["sha256"], "executable changed after pinning")
        tmp = isolated_tmp(paths)
        receipt.update(executable=args[0], executable_sha256=selection["sha256"], args=args[1:], tmpdir=str(tmp), cwd=os.getcwd())
        environment = os.environ.copy()
        environment["FACADE_SCENARIO_KEEP"] = "1"
        environment["FACADE_SCENARIO_HOME_LOG"] = str(paths["evidence"] / "homes.txt")
        require(not Path(environment["FACADE_SCENARIO_HOME_LOG"]).exists(), "home index is not fresh")
        started = time.monotonic()
        receipt["child_started_utc"] = utc()
        # Inherit the original regular-file stdout/stderr; add no pipe reader or cwd override.
        child = subprocess.Popen(args, env=environment)
        receipt.update(state="running", child_pid=child.pid)
        write_json(receipt_path, receipt)
        try:
            remaining = max(0, CUT_SECONDS - (time.monotonic() - started))
            raw = child.wait(timeout=remaining)
        except subprocess.TimeoutExpired:
            receipt["cut"] = True
            receipt["cut_utc"] = utc()
            # Only this direct child PID is signalled. Original leftovers still reports descendants.
            child.kill()
            raw = child.wait()
        receipt.update(raw_child_exit=raw, child_finished_utc=utc(), child_elapsed_seconds=time.monotonic() - started)
        status = DIAGNOSTIC_CUT if receipt["cut"] else (raw if raw >= 0 else 128 - raw)
        try:
            copy_logs(paths, receipt)
        except (OSError, ValueError) as error:
            receipt["evidence_error"] = str(error)
            if status == 0:
                status = EVIDENCE_ERROR
        receipt["state"] = "diagnostic_cut" if receipt["cut"] else "completed"
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        receipt.update(state="infrastructure_error", error=str(error))
        if child is not None and child.poll() is None:
            child.kill()
            receipt["raw_child_exit"] = child.wait()
    finally:
        receipt.update(wrapper_exit=status, finished_utc=utc())
        write_json(receipt_path, receipt)
    return status


def finish(paths):
    evidence = paths["evidence"]
    require(not (evidence / "evidence-manifest.json").exists(), "evidence was already finalized")
    inventory = {}
    for name in sorted(EVIDENCE_FILES):
        path = evidence / name
        require(not path.is_symlink(), "evidence cannot be a symlink")
        if path.exists():
            require(path.is_file(), "evidence must be a regular file")
            inventory[name] = {"sha256": digest(path), "bytes": path.stat().st_size}
    problems = []
    try:
        clean_source(paths)
        receipt = read_json(evidence / "runner.json")
        require(receipt["state"] == "completed" and not receipt["cut"], "no normal testcase completion")
        require(receipt["raw_child_exit"] == 0 and receipt["wrapper_exit"] == 0, "testcase or evidence failed")
        require(read_json(evidence / "test-all-exit.json")["exit"] == 0, "test-all did not pass")
        output = (evidence / "test-all.log.full").read_text(encoding="utf-8")
        require("running 1 test\n" in output, "not exactly one testcase")
        require(re.search(r"^test result: ok\. 1 passed; 0 failed;", output, re.MULTILINE), "missing one-test result")
        summary = (evidence / "test-all.log").read_text(encoding="utf-8")
        require("nothing written to the home folder\n" in summary and "no processes left\n" in summary, "isolation checks did not pass")
        require(not Path(receipt["tmpdir"]).exists(), "test-all did not remove its successful scratch tree")
        require(EVIDENCE_FILES <= inventory.keys(), "required evidence is missing")
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        problems.append(str(error))
    write_json(evidence / "evidence-manifest.json", {
        "finished_utc": utc(), "files": inventory, "missing": sorted(EVIDENCE_FILES - inventory.keys()),
        "diagnostic_complete": not problems, "problems": problems,
        "scope": "one diagnostic only; not full-job or FW-286 verification",
    })
    # Safe to upload the explicit whitelist even when build/test/cleanup evidence is incomplete.
    with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as output:
        output.write("safe=true\n")
    print(json.dumps({"diagnostic_complete": not problems, "problems": problems}))
    return 1 if problems else 0


def main():
    paths = context()
    args = sys.argv[1:]
    if args == ["prepare"]:
        prepare(paths)
    elif args == ["pin"]:
        pin(paths)
    elif args == ["finish"]:
        return finish(paths)
    else:
        return run_test(paths, args)
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        print(f"Diagnostic infrastructure error: {error}", file=sys.stderr)
        sys.exit(EVIDENCE_ERROR)
