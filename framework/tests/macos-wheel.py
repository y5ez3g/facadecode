#!/usr/bin/env python3
"""Run the fractional-wheel regression in an 80×24 Terminal.app window.

Usage: python3 framework/tests/macos-wheel.py /path/to/facade [--attach]
Keep the test window frontmost during the check. macOS must allow the
calling process to post Quartz events. The path printed at startup holds
the terminal views, event fields and bytes the fixture received.
"""

import argparse
import json
import os
from pathlib import Path
import shlex
import signal
import subprocess
import sys
import tempfile
import time
import tty

SCRIPT = Path(__file__).resolve()
LEFTOVERS = SCRIPT.parents[1] / "scripts/leftovers.sh"
APPLE = """
on run argv
    set action to item 1 of argv
    tell application "Terminal"
        if action is "open" then
            set qaTab to do script ""
            set qaWindow to first window whose selected tab is qaTab
            set custom title of qaTab to "Facade wheel QA"
            set number of columns of qaTab to 80
            set number of rows of qaTab to 24
            set index of qaWindow to 1
            activate
            return (id of qaWindow as text) & " " & tty of qaTab
        end if
        set qaWindow to window id (item 2 of argv as integer)
        set qaTab to selected tab of qaWindow
        if (count of tabs of qaWindow) is not 1 or tty of qaTab is not item 3 of argv then
            error "Test TTY identity changed"
        end if
        if action is "view" then return (contents of selected tab of qaWindow) as text
        if action is "idle" then return not busy of qaTab
        if action is "start" then
            if busy of qaTab then error "Test tab is busy"
            do script (item 4 of argv) in qaTab
        end if
        if action is "close" and not busy of qaTab then close qaWindow
    end tell
end run
"""


def apple(script, *args):
    env = os.environ.copy()
    if env.get("NO_COLOR") == "1":
        env.pop("NO_COLOR")
    return subprocess.check_output(
        ["/usr/bin/osascript", str(script), *args], env=env, text=True, timeout=5
    ).strip()


def wait_for(condition, description):
    deadline = time.monotonic() + 8
    while time.monotonic() < deadline:
        if condition():
            return
        time.sleep(0.1)
    raise RuntimeError(description)


def processes(scope):
    result = subprocess.run([LEFTOVERS, scope], capture_output=True, text=True)
    if result.returncode not in (0, 1):
        raise RuntimeError(result.stdout + result.stderr)
    return {int(row.split()[0]) for row in result.stdout.splitlines()
            if row.split() and row.split()[0].isdigit()}


def cleanup(scope):
    for sig in (signal.SIGTERM, signal.SIGKILL):
        for pid in processes(scope):
            try:
                os.kill(pid, sig)
            except ProcessLookupError:
                pass
        time.sleep(0.2)
    wait_for(lambda: not processes(scope), "QA processes remain")


def run(scope, facade, route):
    if os.environ.get("TERM_PROGRAM") != "Apple_Terminal" or os.get_terminal_size() != (80, 24):
        raise SystemExit("Expected the private Terminal.app window at 80×24")
    env = dict(os.environ, HOME=str(scope / "profile"), TMPDIR=str(scope / "tmp"),
               FACADE_HOME=str(scope / "facade"))
    for name in ("FACADE_AGENT", "FACADE_LAUNCH_ENV"):
        env.pop(name, None)
    version = subprocess.check_output([facade, "--version"], env=env, text=True)
    (scope / "terminal.txt").write_text(f"Apple_Terminal 80×24 {os.ttyname(0)}\n{version}")
    args = [str(facade), "start", "--name", "wheel", "fixture"]
    if route == "attach":
        subprocess.run([*args[:2], "-d", *args[2:]], env=env, cwd=scope, check=True)
        args = [str(facade), "attach", "wheel"]
    os.chdir(scope)
    os.execve(facade, args, env)


def fixture(received):
    tty.setraw(0)
    rows = [f"HISTORY-{row:02}" for row in range(1, 61)]
    os.write(1, "\r\n".join([*rows, "R3-LIVE"]).encode())
    with received.open("ab", buffering=0) as out:
        while keys := os.read(0, 4096):
            out.write(keys)


def verify(scope, facade, route):
    script = scope / "Terminal.applescript"
    script.write_text(APPLE)
    events = scope / "events"
    subprocess.run(
        ["/usr/bin/swiftc", SCRIPT.with_name("macos-wheel-events.swift"), "-o", events],
        check=True,
    )
    for name in ("profile", "facade", "tmp"):
        (scope / name).mkdir()
    received = scope / "cli-input.bin"
    (scope / "facade/facade.json").write_text(json.dumps({"clis": {"fixture": {
        "type": "custom", "program": sys.executable,
        "args": [str(SCRIPT), "_fixture", str(received)],
    }}}))
    window, terminal = apple(script, "open").split()
    try:
        wait_for(lambda: apple(script, "idle", window, terminal) == "true", "Login shell is busy")
        launch = shlex.join([sys.executable, str(SCRIPT), "_run", str(scope), str(facade), route])
        apple(script, "start", window, terminal, launch)

        def save(label, marker):
            def snapshot():
                content = apple(script, "view", window, terminal)
                (scope / f"{label}.txt").write_text(content + "\n")
                return marker in content
            wait_for(snapshot, f"{label} did not show {marker}")

        def post(action, *args):
            with (scope / "events.log").open("a") as log:
                subprocess.run([events, window, action, *args], stdout=log, check=True)

        save("live", "R3-LIVE")
        wait_for(received.exists, "The private CLI did not start")
        post("line", "24")
        save("discrete-up", "HISTORY-14")
        post("line", "-24")
        save("discrete-down", "R3-LIVE")
        post("pixel", "96")
        save("continuous-up", "HISTORY-28")
        post("pixel", "-96")
        save("continuous-down", "R3-LIVE")
        post("pixel", "96")
        save("before-typing", "HISTORY-28")
        post("x")
        save("after-typing", "R3-LIVE")
        wait_for(lambda: received.read_bytes() == b"x", "The fixture did not receive exactly x")
        post("down")
        wait_for(lambda: received.read_bytes() == b"x\x1b[B", "Down did not reach the CLI as CSI Down")
        post("detach")
        wait_for(lambda: apple(script, "idle", window, terminal) == "true", "Detach did not return")
    finally:
        cleanup(scope)
        apple(script, "close", window, terminal)


if __name__ == "__main__":
    if sys.argv[1:2] == ["_fixture"]:
        fixture(Path(sys.argv[2]))
    elif sys.argv[1:2] == ["_run"]:
        run(Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4])
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("facade", type=Path)
        parser.add_argument("--attach", action="store_true")
        options = parser.parse_args()
        scope = Path(tempfile.mkdtemp(prefix="facade-wheel-")).resolve()
        route = "attach" if options.attach else "start"
        print(f"{route} evidence in {scope}", flush=True)
        verify(scope, options.facade.resolve(strict=True), route)
        print("Continuous and discrete scroll, return to live, typing and Down passed")
