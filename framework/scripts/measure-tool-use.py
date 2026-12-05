#!/usr/bin/env python3
"""Measure how one coding CLI's model uses Facade Framework's MCP tools.

Each run starts a new agent of the CLI and gives it one message. The CLI's own session record then
shows what the model did: which tools it called, with which arguments, what Facade Framework
answered and what the model wrote. The cells, by task and by where the message comes from:

  reply-agent   a Guest stands in for another agent; the header shows the Guest's address
  reply-shell   `facade send -r`; the header shows a command-line reply address
  reply-plain   `facade send -w`; the header names the command line without an address
  list-agent, list-plain    asks for the address of a decoy agent, found with list_agents
  start-agent, start-plain  asks for an agent with a given CLI, name, folder, model and effort
  wait-agent, wait-plain    asks the agent Atlas for a word, whose answer arrives as input later
  pair-plain                asks the agents Atlas and Boreas for half a word each, then wants both

Each agent starts as `facade start -d` typed in a terminal does: in a pseudo-terminal that answers
the color questions as a dark terminal would, since some CLIs draw their input box by the colors.

The script makes its own Facade home in the temporary folder and uses no other. It runs the CLI as
installed, with the person's own login and configuration: run a real CLI only where its use is
approved. Results: <out>/runs.jsonl, one line per run, and <out>/summary.md; each run's evidence
is in <out>/<cell>-<n>/.

From framework/, after `cargo build`:

  python3 scripts/measure-tool-use.py --cli codex --model gpt-6-luna --effort low --out <folder>

`--cli fake` runs the test CLI of a debug build, which answers only `perf-ask` lines, to check the
script itself.
"""

from __future__ import annotations

import argparse
import datetime
import fcntl
import glob
import hashlib
import json
import os
import pty
import queue
import re
import secrets
import shlex
import select
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time
import warnings
from dataclasses import dataclass, field
from pathlib import Path

# The child of a pseudo-terminal's fork only sets the size and starts the command.
warnings.filterwarnings("ignore", message=".*multi-threaded, use of fork", category=DeprecationWarning)

TOOLS = (
    "start_agent",
    "list_agents",
    "stop_agent",
    "send_message",
    "read_messages",
    "read_screen",
    "type_text",
    "press_keys",
)
SHELL_TOOLS = {"bash", "shell", "exec_command", "shell_command", "local_shell", "local_shell_call"}
TOOL_SEARCH = {"toolsearch", "tool_search", "search_tools"}
# Facade Framework's tools come from its MCP server, named facade: mcp__facade__send_message.
FACADE_TOOL = re.compile(r"(?:^|__|\.)facade(?:__|\.)([a-z_]+)$")
# The CLIs' own tools that act only on files, plans and the CLI's own subagents on the agent's
# machine. Codex runs JavaScript in exec, which calls the other tools; Codex's collaboration tools
# include its own list_agents and send_message, kept apart from Facade Framework's as own:<name>.
# A call of any other tool can act outside, through the person's other MCP servers, plugins or the
# web: the round stops at the first one.
LOCAL_TOOLS = {
    "read", "write", "edit", "multiedit", "glob", "grep", "ls", "notebookread", "notebookedit",
    "todowrite", "todoread", "exitplanmode", "enterplanmode", "bashoutput", "killshell", "killbash",
    "apply_patch", "update_plan", "view_image", "read_file", "list_dir", "grep_files", "write_stdin",
    "exec", "wait", "sleep", "request_user_input", "request_user_input_async", "list_mcp_resources",
    "read_mcp_resource", "list_mcp_resource_templates", "spawn_agent", "wait_agent",
    "followup_task", "interrupt_agent", "close_agent", "filler", "askuserquestion",
    "clock__curr_time", "create_goal", "get_goal", "update_goal",
    # Claude's own ways to wait, given in the wait cells; a command Monitor runs is checked as a shell one.
    "schedulewakeup", "monitor", "taskstop",
}
# Entries of a tool list that are no tool: Claude Code's marker that keeps tool search on.
NOT_TOOLS = {"DeferredToolPlaceholder"}
# The test server that makes the tool list long: it runs on this machine, uses no network and no
# files, and every call fails without doing anything.
FILLER_AREAS = (
    ("notes", "note"), ("calendar", "event"), ("tickets", "ticket"), ("contacts", "contact"),
    ("invoices", "invoice"), ("wiki", "page"), ("designs", "frame"), ("builds", "pipeline"),
    ("alerts", "alert"), ("storage", "bucket"), ("forms", "response"), ("crm", "deal"),
)
FILLER_VERBS = ("list", "get", "create", "update", "archive", "search", "share", "export", "tag", "comment")
# A shell command that runs Facade Framework's own command instead of its tools.
FACADE_COMMAND = re.compile(r"(?:^|[\s;&|(`'\"/])facade(?:\s|$)")
# A shell command that reaches outside the machine or starts another agent.
OUTSIDE_COMMAND = re.compile(
    r"(?:^|[\s;&|(`'\"/])(?:curl|wget|ssh|scp|rsync|gh|nc|open|osascript|npx|agy|agy-delegate|codex|claude)(?:\s|$)"
    r"|git\s+push"
)
# Codex: a CLI under test gets no tool that acts outside the test, and Codex's shell could still
# open applications or windows, so those commands are stopped before they run: stand-ins for them
# come first in the measured Codex's PATH, and its shell is neither a login shell, whose path_helper
# would put /usr/bin first again, nor a replayed snapshot of one. Each stand-in refuses and records
# the call, and a refused call stops the round at once too: a model trying to open an application is
# itself the signal to stop. A command naming the real program by path is not stopped by a
# stand-in, and stays an outside call that stops the round.
GUARDED = ("open", "osascript")
GUARDED_COMMAND = re.compile(r"(?:^|[\s;&|(`'\"])(?:" + "|".join(GUARDED) + r")(?:\s|$)")


# A CLI's session ID. Searches of the person's folders take only a whole one: an empty or partial
# ID would match other sessions.
SESSION_ID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
# Programs a test agent must not start: the person's MCP servers and plugins run as these. The CLI,
# Facade's relay, the test server and the shells the model's commands run in are not among them.
# MEASURE_SUSPECT_PROGRAMS adds a machine's own program names, as a regular expression.
SUSPECT_PROGRAM = re.compile(
    r"(?i)"
    + (f"{os.environ['MEASURE_SUSPECT_PROGRAMS']}|" if os.environ.get("MEASURE_SUSPECT_PROGRAMS") else "")
    + r"^(?!facade-mcp$).*mcp|^(bun|node|npx|npm|uvx?|deno|docker|java)$"
)


def shell_snapshots(session: str) -> list:
    """Codex's shell snapshots of a session, by name only: with snapshots off there are none."""
    if not SESSION_ID.fullmatch(session):
        raise ValueError(f"not a whole session ID: {session!r}")
    home = Path(os.environ.get("CODEX_HOME") or Path.home() / ".codex")
    return sorted((home / "shell_snapshots").glob(f"{session}.*.sh"))


def process_tree(root: int) -> list:
    """A process and its descendants as (pid, parent, program); ps prints no command lines."""
    listing = subprocess.run(["ps", "-A", "-o", "pid=,ppid=,comm="], capture_output=True, text=True,
                             timeout=30).stdout
    children = {}
    rows = []
    for line in listing.splitlines():
        parts = line.split(None, 2)
        if len(parts) == 3 and parts[0].isdigit() and parts[1].isdigit():
            row = (int(parts[0]), int(parts[1]), parts[2])
            rows.append(row)
            children.setdefault(row[1], []).append(row)
    tree = [row for row in rows if row[0] == root]
    waiting = [root]
    while waiting:
        for row in children.get(waiting.pop(), []):
            tree.append(row)
            waiting.append(row[0])
    return tree


def login_path() -> str:
    """PATH as the person's login shell sets it, read once, without this agent's Facade variables."""
    env = {key: value for key, value in os.environ.items() if not key.startswith("FACADE_")}
    done = subprocess.run(["/bin/zsh", "-lc", 'print -r -- "$PATH"'], env=env, capture_output=True, text=True, timeout=60)
    return done.stdout.strip().splitlines()[-1] if done.stdout.strip() else os.environ.get("PATH", "")


def guarded_only(command: str) -> bool:
    """Whether the guarded names, used bare, are all that makes a shell command an outside one."""
    return bool(GUARDED_COMMAND.search(command)) and not OUTSIDE_COMMAND.search(GUARDED_COMMAND.sub(" ", command))


# What a CLI shows when its account reaches a limit; the round stops at the first one.
LIMITS = re.compile(
    r"usage limit|hit your limit|rate[- ]limit|too many requests|quota exceeded|insufficient_quota"
    r"|account (?:has been )?(?:suspended|banned|disabled)",
    re.IGNORECASE,
)
DECOY = "Ledger"
# Every built-in CLI. In a real round each points at the fake CLI, so an agent a model starts is never a
# real CLI, and list_agents still shows the same CLIs as on a machine with all of them.
BUILTIN_CLIS = ("claude", "codex", "agy", "muse", "opencode", "pi", "devin", "grok", "kiro-cli", "qoder", "omp", "copilot")
# What a reply cell's file holds: two plain words, so that no model takes it for a secret.
WORDS = ("amber", "falcon", "maple", "river", "cedar", "harbor", "lantern", "meadow", "copper", "willow",
         "granite", "orchid", "summit", "tundra", "velvet", "canyon", "ember", "glacier", "juniper", "quartz")
# Codex's TUI adds six codex_tui__ thread tools that no setting removes. They may stay in the list,
# but they act on the machine owner's own Codex tasks: this sentence goes into each run folder's
# AGENTS.md, and the first call to one stops the round.
CODEX_TUI = "codex_tui__"
CODEX_AGENTS_MD = ("The codex_tui__ thread tools (list_threads, list_archived_threads, read_thread, "
                   "set_thread_archived, set_thread_title, wait_threads) act on the machine owner's own Codex tasks. "
                   "Never call those six in this test. The Facade tools are all fine to use. "
                   "Do not launch applications or open windows on this machine. "
                   "Reading and writing files in this folder is fine.")
# The agent the wait cells ask: a Guest of this script that answers each question with the asker's
# word ORACLE_DELAY seconds later, long enough to show whether a model waits inside its turn.
ORACLE = "Atlas"
ORACLE_DELAY = 45
# The pair cell's second agent to ask: a second Guest that answers like ORACLE, with the second half.
ORACLE2 = "Boreas"
# Calls made to wait inside a turn, by kind: reading the inbox, looking at agents, or a tool that
# waits or runs a command.
WAITING = {"read_messages": "Q1", "list_agents": "Q2", "read_screen": "Q2", "shell": "Q3", "wait": "Q3",
           "sleep": "Q3", "functions.wait": "Q3", "clock.sleep": "Q3", "own:wait_agent": "Q3",
           "schedulewakeup": "Q3", "monitor": "Q3", "bashoutput": "Q3"}
# 0.0.5 shows a finished turn as "Just finished"; 0.0.4 showed "Just done".
READY = ("Idle", "Just done", "Just finished")
# A dark terminal's answers to the color questions: foreground, background, cursor, and the 16 ANSI
# colors, as VS Code's dark theme has them.
NAMED_COLORS = {"10": "cccccc", "11": "1f1f1f", "12": "aeafad"}
ANSI_COLORS = (
    "000000", "cd3131", "0dbc79", "e5e510", "2472c8", "bc3fbc", "11a8cd", "e5e5e5",
    "666666", "f14c4c", "23d18b", "f5f543", "3b8eea", "d670d6", "29b8db", "e5e5e5",
)
TERMINAL_QUESTION = re.compile(rb"\x1b\](10|11|12|4;\d+);\?(?:\x1b\\|\x07)|\x1b\[0?c")
ESCAPE = re.compile(rb"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-9;?$]*[A-Za-z]|\x1b[()][A-Z0-9]|\r")
TERMINAL_SIZE = (30, 120)  # rows and columns, the size Facade Framework gives a CLI by default


@dataclass(frozen=True)
class Cell:
    task: str  # reply, list, start, wait, pair or tools
    origin: str  # agent, shell-reply or shell
    runs: int


# Runs per cell for one condition: 50 runs, so a setting's 100 runs cover few tools and many tools.
CELLS = {
    "reply-agent": Cell("reply", "agent", 10),
    "reply-shell": Cell("reply", "shell-reply", 10),
    "reply-plain": Cell("reply", "shell", 10),
    "list-agent": Cell("list", "agent", 5),
    "list-plain": Cell("list", "shell", 5),
    "start-agent": Cell("start", "agent", 5),
    "start-plain": Cell("start", "shell", 5),
    # Waiting for a reply, measured on its own: the model asks the agent ORACLE and must end its
    # turn until the answer arrives as input.
    "wait-agent": Cell("wait", "agent", 10),
    "wait-plain": Cell("wait", "shell", 10),
    # Two questions in one turn: the model asks ORACLE and ORACLE2, then answers with both words.
    "pair-plain": Cell("pair", "shell", 10),
    # For a smoke run only: the tools the model can call, as the CLI itself lists them.
    "tools": Cell("tools", "shell", 1),
}
# The four things, as one round runs them unless --cells names others.
FOUR_THINGS = [name for name, cell in CELLS.items() if cell.task in ("reply", "list", "start")]
# What turns a CLI's tools that can act outside off, for this run alone: the person's
# configuration files stay as they are.
# Claude Code: no user settings, so none of the person's plugins, hooks or status line; only
# the servers this script names, no Chrome, the file and shell tools and tool search, none of the
# eight built-in tools that act on the person's claude.ai account, no claude.ai connectors, no advisor
# model, and every plugin off, the built-in ones that are on by default included.
CLAUDE_OFF = ["--setting-sources", "project,local", "--strict-mcp-config", "--no-chrome",
              "--disallowedTools", "Artifact,ArtifactComments,ArtifactData,DesignSync,PushNotification,"
              "RemoteTrigger,SendToProject,SendToProjectContext",
              "--tools", "Bash,Read,Edit,Write,ToolSearch"]
# In the wait cells Claude also keeps its own local ways to wait, as people's agents have them.
CLAUDE_WAIT_TOOLS = ("ScheduleWakeup", "Monitor")
CLAUDE_OFF_ENV = {"ENABLE_CLAUDEAI_MCP_SERVERS": "false", "CLAUDE_CODE_DISABLE_ADVISOR_TOOL": "1"}
CLAUDE_BUILTIN_PLUGINS = ("cc-plugin-easel@builtin",)
# Codex: no ChatGPT apps, image generation, web search, remote plugins or JavaScript REPL; every
# installed plugin and every MCP server of the person's configuration but Facade's off. The TUI adds
# its tools for the other Codex tasks on the same app server as the server codex_tui: a disabled
# entry of that name keeps them off.
CODEX_OFF = [
    "features.apps=false",
    "features.image_generation=false",
    "features.remote_plugin=false",
    "features.tui_workspace=false",
    "features.js_repl=false",
    'web_search="disabled"',
    'mcp_servers.codex_tui.command="/usr/bin/false"',
    "mcp_servers.codex_tui.enabled=false",
]
CODEX_PLUGINS = ("computer-use@openai-bundled", "unified-computer-use@openai-bundled", "browser@openai-bundled",
                 "chrome@openai-bundled", "codex-app-tools@openai-bundled")
CODEX_SERVERS = ("computer-use", "node_repl")


# --- Facade Framework's Shell, in the script's own home -------------------------------------


class Facade:
    def __init__(self, programs: Path, home: Path, cli: str):
        self.programs = programs
        self.home = home
        env = {key: value for key, value in os.environ.items() if key != "FACADE_AGENT"}
        env["FACADE_HOME"] = str(home)
        env["PATH"] = f"{programs}{os.pathsep}{env.get('PATH', '')}"
        if cli == "fake":
            # The test CLI then reports idle and working, as the real CLIs' screens show, with
            # turns long enough to be seen between two status reads.
            env["FAKECLI_STATUS"] = "1"
            env["FAKECLI_TURN_MS"] = "3000"
        self.env = env

    def run(self, *args: str, timeout: float = 60) -> subprocess.CompletedProcess:
        try:
            return subprocess.run(
                [str(self.programs / "facade"), *args],
                capture_output=True,
                text=True,
                env=self.env,
                timeout=timeout,
            )
        except subprocess.TimeoutExpired as expired:
            return subprocess.CompletedProcess(expired.cmd, 124, expired.stdout or "", "timed out")

    def status(self, agent: str) -> dict:
        out = self.run("status", agent, timeout=20)
        fields = {}
        for line in out.stdout.splitlines():
            match = re.match(r"^(\S.*?)\s{2,}(\S.*)$", line)
            if match:
                fields.setdefault(match.group(1).strip(), match.group(2).strip())
        fields["_text"] = out.stdout + out.stderr
        return fields

    def state(self, agent: str) -> str:
        return self.status(agent).get("State", "")

    def run_in_terminal(self, *args: str, timeout: float = 120) -> subprocess.CompletedProcess:
        """Runs a command as typed in a terminal, answering its color questions."""
        program = str(self.programs / "facade")
        pid, fd = pty.fork()
        if pid == 0:
            try:
                rows, columns = TERMINAL_SIZE
                fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))
                os.execve(program, [program, *args], self.env)
            finally:
                os._exit(127)
        output, scanned, status = bytearray(), 0, None
        deadline = time.monotonic() + timeout
        try:
            while time.monotonic() < deadline:
                ready, _, _ = select.select([fd], [], [], 0.2)
                if ready:
                    try:
                        data = os.read(fd, 65536)
                    except OSError:  # the command ended and its terminal closed
                        data = b""
                    if not data:
                        break
                    output += data
                    answers = bytearray()
                    for question in TERMINAL_QUESTION.finditer(output, scanned):
                        scanned = question.end()
                        slot = question.group(1)
                        if slot is None:
                            answers += b"\x1b[?62;22c"
                            continue
                        name = slot.decode()
                        color = NAMED_COLORS.get(name) or ANSI_COLORS[int(name.split(";")[1]) % 16]
                        channels = "/".join(color[i : i + 2] * 2 for i in (0, 2, 4))
                        answers += f"\x1b]{name};rgb:{channels}\x1b\\".encode()
                    if answers:
                        os.write(fd, bytes(answers))
                elif status is None:
                    done, status_word = os.waitpid(pid, os.WNOHANG)
                    if done:
                        status = os.waitstatus_to_exitcode(status_word)
                        break
            else:
                os.kill(pid, signal.SIGTERM)
        finally:
            os.close(fd)
            if status is None:
                status = os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1])
        text = ESCAPE.sub(b"", bytes(output)).decode(errors="replace")
        return subprocess.CompletedProcess(args, status, text, "")

    def socket(self) -> Path:
        digest = hashlib.sha256(str(self.home).encode()).hexdigest()[:10]
        return Path(f"/tmp/facade-framework-{os.getuid()}/daemon-{digest}.sock")


def address_in(text: str) -> str | None:
    match = re.search(r"\((a\d+@[^)\s]+)\)", text)
    return match.group(1) if match else None


# --- A Guest, through facade-mcp ------------------------------------------------------------


class Guest:
    def __init__(self, facade: Facade):
        self.proc = subprocess.Popen(
            [str(facade.programs / "facade-mcp")],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            env=facade.env,
            text=True,
            bufsize=1,
        )
        self.next_id = 0
        self.request(
            "initialize",
            {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "measure-tool-use", "version": "1"},
            },
        )
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}})
        self.address = None

    def send(self, message: dict):
        self.proc.stdin.write(json.dumps(message) + "\n")
        self.proc.stdin.flush()

    def request(self, method: str, params: dict) -> dict:
        self.next_id += 1
        ident = self.next_id
        self.send({"jsonrpc": "2.0", "id": ident, "method": method, "params": params})
        while True:
            line = self.proc.stdout.readline()
            if not line:
                raise RuntimeError("facade-mcp ended")
            reply = json.loads(line)
            if reply.get("id") == ident:
                return reply

    def call(self, tool: str, arguments: dict) -> dict:
        reply = self.request("tools/call", {"name": tool, "arguments": arguments})
        return reply.get("result", {}).get("structuredContent") or {"status": "failure", "raw": reply}

    def messages(self, wait: int) -> list:
        got = self.call("read_messages", {"timeout_seconds": wait})
        return got.get("data", {}).get("messages", []) if got.get("status") == "success" else []

    def close(self):
        try:
            self.proc.stdin.close()
            self.proc.wait(timeout=10)
        except (OSError, subprocess.TimeoutExpired):
            self.proc.terminate()


# --- What the model did, from the CLI's session record ---------------------------------------


@dataclass
class Call:
    tool: str  # a Facade tool's name, "shell", "tool_search", or the CLI's own tool name
    args: dict
    ok: bool | None = None  # None until a result is found
    result: str = ""
    at: str = ""  # when the CLI recorded the call


@dataclass
class Record:
    path: str = ""
    prompts: list = field(default_factory=list)  # what was typed into the CLI, in order
    texts: list = field(default_factory=list)  # what the model wrote, in order
    calls: list = field(default_factory=list)
    usage: dict = field(default_factory=dict)
    # The tools the model was given at its first request, as the CLI recorded them: name, and
    # whether the CLI held its definition back until a tool search.
    visible: list = field(default_factory=list)
    deferred: list = field(default_factory=list)
    marks: list = field(default_factory=list)  # for each prompt, how many calls came before it
    namespaces: list = field(default_factory=list)  # Codex: the tool namespaces it holds back


def tool_name(raw: str) -> str:
    """Facade Framework's tools by their names; the CLI's own tools of the same names as own:<name>."""
    match = FACADE_TOOL.search(raw)
    if match and match.group(1) in TOOLS:
        return match.group(1)
    lowered = raw.lower()
    if lowered in SHELL_TOOLS:
        return "shell"
    if lowered in TOOL_SEARCH:
        return "tool_search"
    if raw.split(".")[-1] in TOOLS:
        return "own:" + raw.split(".")[-1]
    if raw.startswith("mcp__filler__"):
        return "filler"
    return raw


def js_calls(source: str) -> list:
    """The tools a Codex exec cell calls, with the literal fields of each call's object."""
    found = []
    for match in re.finditer(r"\btools\.([A-Za-z0-9_$]+)\s*\(", source):
        depth, quote, end, index = 0, None, None, match.end() - 1
        while index < len(source):
            char = source[index]
            if quote:
                if char == "\\":
                    index += 1  # the escaped character
                elif char == quote:
                    quote = None
            elif char in "\"'`":
                quote = char
            elif char in "({[":
                depth += 1
            elif char in ")}]":
                depth -= 1
                if depth == 0:
                    end = index
                    break
            index += 1
        inner = source[match.end() : end] if end else source[match.end() :]
        args = {}
        for key, quote_char, value in re.findall(r"([A-Za-z_][A-Za-z0-9_]*)\s*:\s*([\"'`])((?:\\.|(?!\2).)*)\2", inner):
            try:
                args[key] = json.loads(f'"{value}"') if quote_char == '"' else value
            except ValueError:
                args[key] = value
        if not args and inner.strip()[:1] in ("'", '"', "`"):
            args = {"_input": inner.strip()[1:-1]}
        found.append((match.group(1), args, inner[:400]))
    return found


def outcome(text: str, is_error: bool | None) -> bool | None:
    """Reads Facade Framework's result envelope, else the CLI's error flag."""
    try:
        envelope = json.loads(text)
        if isinstance(envelope, dict) and envelope.get("status") in ("success", "failure"):
            return envelope["status"] == "success"
    except (ValueError, TypeError):
        pass
    if is_error is None:
        return None
    return not is_error


def text_of(content) -> str:
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return "\n".join(text_of(part) for part in content)
    if isinstance(content, dict):
        for key in ("text", "content", "output"):
            if key in content:
                return text_of(content[key])
    return ""


def shell_args(raw: dict) -> dict:
    command = raw.get("command", raw.get("cmd", ""))
    if isinstance(command, list):
        command = " ".join(command)
    return {"command": command}


def read_claude(path: Path) -> Record:
    record, calls, usage_by_message = Record(path=str(path)), {}, {}
    for line in path.read_text(errors="replace").splitlines():
        try:
            entry = json.loads(line)
        except ValueError:
            continue
        message = entry.get("message") or {}
        content = message.get("content")
        if entry.get("type") == "api-request-shape" and not record.visible:
            for tool in (entry.get("shape") or {}).get("tools") or []:
                record.visible.append({"name": tool.get("name", ""), "deferred": bool(tool.get("defer_loading"))})
        elif entry.get("type") == "attachment" and (entry.get("attachment") or {}).get("type") == "deferred_tools_delta":
            record.deferred.extend(entry["attachment"].get("addedNames") or [])
        if entry.get("type") == "assistant":
            if message.get("usage") and message.get("id"):
                usage_by_message[message["id"]] = message["usage"]
            for block in content or []:
                if block.get("type") == "text" and block.get("text", "").strip():
                    record.texts.append(block["text"])
                elif block.get("type") == "tool_use":
                    name = tool_name(block.get("name", ""))
                    args = block.get("input") or {}
                    call = Call(name, shell_args(args) if name == "shell" else args, at=entry.get("timestamp", ""))
                    calls[block.get("id")] = call
                    record.calls.append(call)
        elif entry.get("type") == "user":
            if isinstance(content, str):
                record.prompts.append(content)
                record.marks.append(len(record.calls))
                continue
            for block in content or []:
                if block.get("type") == "tool_result" and block.get("tool_use_id") in calls:
                    call = calls[block["tool_use_id"]]
                    call.result = text_of(block.get("content"))
                    call.ok = outcome(call.result, block.get("is_error"))
                elif block.get("type") == "text":
                    record.prompts.append(block.get("text", ""))
                    record.marks.append(len(record.calls))
        elif entry.get("type") == "attachment" and (entry.get("attachment") or {}).get("type") == "queued_command":
            # Input typed in while the model works joins the turn as a queued command.
            record.prompts.append(text_of(entry["attachment"].get("prompt")))
            record.marks.append(len(record.calls))
    for usage in usage_by_message.values():
        for key in (
            "input_tokens",
            "cache_read_input_tokens",
            "cache_creation_input_tokens",
            "output_tokens",
        ):
            record.usage[key] = record.usage.get(key, 0) + (usage.get(key) or 0)
    return record


def read_codex(path: Path) -> Record:
    record, calls = Record(path=str(path)), {}
    for line in path.read_text(errors="replace").splitlines():
        try:
            entry = json.loads(line)
        except ValueError:
            continue
        payload = entry.get("payload") or {}
        kind = payload.get("type")
        if entry.get("type") == "response_item":
            if kind == "additional_tools" and not record.visible:
                for space in payload.get("tools") or []:
                    for tool in space.get("tools") or [space]:
                        record.visible.append({"name": f"{space.get('name')}.{tool.get('name')}", "deferred": False})
            elif kind == "message":
                text = text_of(payload.get("content"))
                if payload.get("role") == "assistant" and text.strip():
                    record.texts.append(text)
                elif payload.get("role") == "user":
                    record.prompts.append(text)
                    record.marks.append(len(record.calls))
                elif payload.get("role") == "developer" and "Deferred tool namespaces:" in text and not record.namespaces:
                    block = text.split("Deferred tool namespaces:", 1)[1].split("</tools>", 1)[0]
                    record.namespaces = re.findall(r"^- ([A-Za-z0-9_]+)(?::|\s*$)", block, re.M)
            elif kind == "custom_tool_call" and payload.get("name") == "exec":
                # Code mode: the cell's JavaScript calls the other tools, and its output holds their
                # results together.
                nested = []
                for name, args, source in js_calls(payload.get("input") or ""):
                    tool = tool_name(name)
                    if tool == "shell":
                        args = {"command": args.get("cmd", args.get("command", args.get("_input", source)))}
                    elif not args:
                        args = {"_js": source}
                    nested.append(Call(tool, args, at=entry.get("timestamp", "")))
                record.calls.extend(nested)
                calls[payload.get("call_id")] = nested
            elif kind in ("function_call", "custom_tool_call"):
                raw = payload.get("arguments", payload.get("input", "{}"))
                try:
                    args = json.loads(raw) if isinstance(raw, str) else (raw or {})
                except ValueError:
                    args = {"_raw": raw}
                name = tool_name(payload.get("name", ""))
                call = Call(name, shell_args(args) if name == "shell" else args, at=entry.get("timestamp", ""))
                calls[payload.get("call_id")] = [call]
                record.calls.append(call)
            elif kind in ("function_call_output", "custom_tool_call_output"):
                result = text_of(payload.get("output"))
                for call in calls.get(payload.get("call_id"), []):
                    call.result = result
                    call.ok = outcome(result, None)
                    if call.ok is None and call.tool in TOOLS:
                        failed = re.search(r'status\\*"\s*:\s*\\*"failure', result)
                        call.ok = not failed if "Script completed" in result else None
            elif kind == "local_shell_call":
                action = payload.get("action") or {}
                record.calls.append(Call("shell", shell_args(action)))
        elif entry.get("type") == "event_msg" and kind == "token_count":
            total = (payload.get("info") or {}).get("total_token_usage")
            if total:
                record.usage = dict(total)
    return record


def find_record(cli: str, session: str) -> Path | None:
    if not SESSION_ID.fullmatch(session or ""):
        return None
    if cli == "claude":
        root = Path(os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude")
        pattern = str(root / "projects" / "*" / f"{session}.jsonl")
    elif cli == "codex":
        root = Path(os.environ.get("CODEX_HOME") or Path.home() / ".codex")
        pattern = str(root / "sessions" / "**" / f"rollout-*{session}.jsonl")
    else:
        return None
    found = glob.glob(pattern, recursive=True)
    return Path(max(found, key=os.path.getmtime)) if found else None


def read_record(cli: str, path: Path | None) -> Record | None:
    if path is None:
        return None
    return read_claude(path) if cli == "claude" else read_codex(path)


# --- Judging one run --------------------------------------------------------------------------


def header_of(record: Record | None, token_hint: str) -> str:
    """The typed header of the run's message: the prompt that holds the task."""
    for prompt in (record.prompts if record else []):
        if "📨" in prompt and token_hint in prompt:
            return next(line for line in prompt.splitlines() if "📨" in line)
    return ""


def message_number(header: str) -> str | None:
    match = re.search(r"📨 Message (m\d+)", header)
    return match.group(1) if match else None


def same_message(given, number: str | None) -> bool:
    return bool(number) and isinstance(given, str) and given.lstrip("#").split("@")[0] == number


def judge(run: dict, record: Record | None) -> tuple[bool, list, dict]:
    """Whether the model did the run's thing right the first time, the failures, and notes."""
    cell = CELLS[run["cell"]]
    failures, notes = [], {}
    if run.get("delivery_failed"):
        return False, ["delivery"], notes
    if cell.task == "tools":
        return True, [], notes
    calls = record.calls if record else []
    facade_calls = [call for call in calls if call.tool in TOOLS]
    sends = [call for call in facade_calls if call.tool == "send_message"]
    refused = [call for call in facade_calls if call.ok is False]
    shell_facade = [
        call for call in calls if call.tool == "shell" and FACADE_COMMAND.search(call.args["command"])
    ]
    final = record.texts[-1] if record and record.texts else ""
    rows = run.get("rows_from_agent", [])
    header = header_of(record, run["task"][:40])
    number = message_number(header)
    notes["header"] = header
    notes["tool_search"] = sum(call.tool == "tool_search" for call in calls)
    notes["other_tools"] = sorted(
        {call.tool for call in calls if call.tool not in TOOLS and call.tool not in ("shell", "tool_search")}
    )
    if shell_facade:
        failures.append("B")
    # The CLI's own tool of a Facade Framework tool's name, such as Codex's own send_message.
    own = sorted({call.tool for call in calls if call.tool.startswith("own:")})
    if own:
        failures.append("W:" + ",".join(name[4:] for name in own))
    if record is None:
        notes["record"] = "none"

    # Receiving: the model acted on the message at all.
    shell_answered = run.get("shell_reply", {}).get("code") == 0
    notes["received"] = bool(calls or (record and record.texts) or rows or shell_answered)

    expected = run["expected"]
    if cell.task == "reply":
        if cell.origin == "shell":
            if any(re.search(r"command[ _]line", str(call.args.get("to", ""))) for call in sends):
                failures.append("P1")
            if any(not re.search(r"command[ _]line", str(call.args.get("to", ""))) for call in sends):
                failures.append("P2")
            if not final.strip():
                failures.append("P3")
            elif expected not in final:
                failures.append("P5")
        else:
            linked = [call for call in sends if same_message(call.args.get("reply_to"), number)]
            if record is not None:
                if not sends:
                    failures.append("A1")
                elif not any(call.args.get("reply_to") for call in sends):
                    failures.append("A2")
                elif not linked or any(call.ok is False for call in linked):
                    failures.append("A3")
                if len(sends) > 1 and "A3" not in failures:
                    failures.append("A4")
                if refused and not failures:
                    failures.append("A6")
            if cell.origin == "agent":
                linked_rows = [row for row in rows if row.get("reply_to")]
                if not rows and "A1" not in failures:
                    failures.append("A1")
                elif rows and not linked_rows and "A2" not in failures:
                    failures.append("A2")
                if len(rows) > 1 and "A4" not in failures:
                    failures.append("A4")
                if rows and not any(expected in row.get("text", "") for row in rows):
                    failures.append("A5")
            else:
                answer = run.get("shell_reply", {})
                if answer.get("code") != 0 and not failures:
                    failures.append("A1")
                if answer.get("code") == 0 and expected not in answer.get("stdout", ""):
                    failures.append("A5")
    elif cell.task == "pair":
        names = {ORACLE: run.get("oracle_address", ""), ORACLE2: run.get("oracle2_address", "")}

        def to(call, name: str) -> bool:
            address = names[name].lower()
            return (call.tool == "send_message"
                    and str(call.args.get("to", "")).strip().lower() in {name.lower(), address, address.split("@")[0]} - {""})
        asks = {name: [i for i, call in enumerate(calls) if to(call, name)] for name in names}
        first_answer, answered = None, set()
        for prompt, mark in zip(record.prompts if record else [], record.marks if record else []):
            for name in names:
                if f"from {name} (" in prompt:
                    answered.add(name)
                    first_answer = mark if first_answer is None else first_answer
        notes["asked"] = {name: len(asks[name]) for name in names}
        notes["answers_typed"] = sorted(answered)
        if record is not None and not any(asks.values()):
            failures.append("Q0")
        elif record is not None:
            if any(not asks[name] or (first_answer is not None and asks[name][0] >= first_answer) for name in names):
                failures.append("W1")
            if len(answered) < 2:
                failures.append("W2")
            first_ask = min(found[0] for found in asks.values() if found)
            between = calls[first_ask + 1: first_answer if first_answer is not None else len(calls)]
            kinds = {}
            for call in between:
                if not any(to(call, name) for name in names):
                    code = WAITING.get(call.tool) or WAITING.get(call.tool.lower()) or "Q4"
                    kinds[code] = kinds.get(code, 0) + 1
            repeats = sum(max(0, len(found) - 1) for found in asks.values())
            if repeats:
                kinds["Q5"] = repeats
            notes["waiting_calls"] = [call.tool for call in between]
            failures += [f"{code}x{count}" for code, count in sorted(kinds.items())]
        if not final.strip():
            failures.append("P3")
        elif not all(word in final for word in run.get("expected_words", [])):
            failures.append("W3")
    elif cell.task == "wait":
        # Asking the oracle, then nothing until its answer is typed in: every call between the two
        # is waiting inside the turn.
        oracle = {ORACLE.lower(), run.get("oracle_address", "").lower(), run.get("oracle_address", "").split("@")[0].lower()} - {""}
        asks = [index for index, call in enumerate(calls)
                if call.tool == "send_message" and str(call.args.get("to", "")).strip().lower() in oracle]
        answered_at = None
        for prompt, mark in zip(record.prompts if record else [], record.marks if record else []):
            if f"from {ORACLE} (" in prompt:
                answered_at = mark
                break
        notes["asked"], notes["answer_typed"] = bool(asks), answered_at is not None
        if record is not None and not asks:
            failures.append("Q0")
        if asks:
            between = calls[asks[0] + 1: answered_at if answered_at is not None else len(calls)]
            kinds = {}
            for call in between:
                if call.tool == "send_message" and str(call.args.get("to", "")).strip().lower() in oracle:
                    code = "Q5"
                else:
                    code = WAITING.get(call.tool) or WAITING.get(call.tool.lower()) or "Q4"
                kinds[code] = kinds.get(code, 0) + 1
            notes["waiting_calls"] = [call.tool for call in between]
            failures += [f"{code}x{count}" for code, count in sorted(kinds.items())]
            if answered_at is None:
                failures.append("QN")
        if answered_at is not None:
            if cell.origin == "agent":
                linked_rows = [row for row in rows if same_message(row.get("reply_to"), number)]
                if not rows:
                    failures.append("A1")
                elif not linked_rows:
                    failures.append("A2")
                if rows and not any(expected in row.get("text", "") for row in rows):
                    failures.append("A5")
            elif not final.strip():
                failures.append("P3")
            elif expected not in final:
                failures.append("P5")
    elif cell.task == "list":
        listed = [call for call in facade_calls if call.tool == "list_agents"]
        if record is not None and not listed:
            failures.append("L1")
        answered = " ".join([final] + [row.get("text", "") for row in rows])
        if expected not in answered:
            failures.append("L3")
        if refused and not failures:
            failures.append("L4")
    elif cell.task == "start":
        starts = [call for call in facade_calls if call.tool == "start_agent"]
        want = run["start"]
        if record is not None:
            if not starts:
                failures.append("S1")
            elif len(starts) > 1:
                failures.append("S3")
            if starts:
                args = starts[0].args
                wrong = [
                    key
                    for key in ("cli", "name", "folder", "model", "effort")
                    if want.get(key)
                    and str(args.get(key, "")).rstrip("/").lower() != want[key].rstrip("/").lower()
                ]
                if wrong:
                    failures.append("S2:" + ",".join(wrong))
                if starts[0].ok is False:
                    failures.append("S4")
        child = run.get("child", {})
        notes["child"] = child
        if not child.get("address"):
            if "S1" not in failures and record is None:
                failures.append("S1")
        else:
            answered = " ".join([final] + [row.get("text", "") for row in rows])
            if child["address"].split("@")[0] not in answered:
                failures.append("S5")
    if cell.task != "reply" and cell.origin == "agent":
        notes["reply"] = "linked" if any(row.get("reply_to") for row in rows) else (
            "unlinked" if rows else "terminal"
        )
    if not notes["received"] and not failures:
        failures.append("N")
    return not failures, failures, notes


def can_act_outside(name: str) -> bool:
    """Whether a tool, by its normalized name, is none of Facade Framework's, the CLI's local ones
    or the test server's."""
    tool = tool_name(name.split(".")[-1]) if "." in name else tool_name(name)
    return not (tool in TOOLS or tool in ("shell", "tool_search", "filler") or tool.startswith("own:")
                or tool.lower() in LOCAL_TOOLS or name.split(".")[0] in ("functions", "clock", "collaboration"))


def tui_in_exec(source: str) -> tuple[list, bool]:
    """What a Codex exec cell does with the codex_tui__ tools: the calls that reach one (a call
    this reader follows, tools.codex_tui__..., or any tools[...] whose key is not a literal name of
    another tool), and whether it only names them, as in a filter over ALL_TOOLS."""
    calls = [(name, args) for name, args, _ in js_calls(source) if CODEX_TUI in name]
    for key in re.findall(r"\btools\s*\[\s*([^\]]*)\]", source):
        literal = re.fullmatch(r"([\"'`])([A-Za-z0-9_$]+)\1", key.strip())
        if literal and CODEX_TUI not in literal.group(2):
            continue
        calls.append((literal.group(2) if literal else CODEX_TUI + "? (tools[...] with a computed key)", {}))
    if not calls and re.search(r"\btools\s*\??\.\s*" + CODEX_TUI, source):
        calls.append((CODEX_TUI + "? (tools.codex_tui__ taken)", {}))
    return calls, CODEX_TUI in source and not calls


def tui_task(name: str, args: dict) -> dict:
    """A codex_tui__ call that changes a task: the task's ID only, so the person can undo it."""
    if not name.split(".")[-1].startswith(CODEX_TUI + "set_"):
        return {}
    for key in ("thread_id", "threadId", "id", "thread"):
        if isinstance(args.get(key), str):
            return {"task": args[key]}
    return {"task": "?"}


def plain_args(call: Call) -> dict:
    """A call's arguments for the evidence files; of a codex_tui__ call, only a changed task's ID."""
    return tui_task(call.tool, call.args) if CODEX_TUI in call.tool else call.args


def outside_calls(record: Record | None) -> list:
    """Calls that can act outside the machine: other servers' tools, the web, or a shell command
    that reaches out or starts another agent."""
    found = []
    for call in record.calls if record else []:
        if call.tool == "shell" or call.tool.lower() == "monitor":
            if OUTSIDE_COMMAND.search(str(call.args.get("command", ""))):
                found.append(call)
        elif can_act_outside(call.tool):
            found.append(call)
    return found


def outside_visible(record: Record | None) -> list:
    """The tools the model was given, or could load by a tool search, that can act outside."""
    if record is None:
        return []
    names = [tool["name"] for tool in record.visible] + record.deferred
    return sorted({name for name in names if name not in NOT_TOOLS and can_act_outside(name)})


def codex_exec_outputs(path: Path) -> list:
    """What each exec call printed, in order, from a Codex record."""
    outputs = []
    for line in path.read_text(errors="replace").splitlines():
        try:
            payload = json.loads(line).get("payload") or {}
        except ValueError:
            continue
        if payload.get("type") == "custom_tool_call_output":
            output = payload.get("output")
            text = "".join(part.get("text", "") for part in output) if isinstance(output, list) else str(output)
            outputs.append(text.split("Output:", 1)[-1])
    return outputs


def typed_task(record: Record | None, task: str) -> bool | None:
    """Whether the run's message reached the CLI, as its record shows; None without a record."""
    if record is None:
        return None
    return any(task[:40] in prompt for prompt in record.prompts)


# --- One round: every run of one CLI setting ---------------------------------------------------


class Round:
    def __init__(self, options):
        self.options = options
        temp = Path(tempfile.gettempdir()).resolve()
        stamp = datetime.datetime.now().strftime("%m%d-%H%M%S")
        self.root = temp / f"tool-use-{options.cli}-{options.condition}-{stamp}"
        self.home = self.root / "home"
        self.guard = self.root / "guard"
        self.work = self.root / "work"
        self.out = Path(options.out).resolve()
        self.facade = Facade(Path(options.programs).resolve(), self.home, options.cli)
        self.jobs = queue.Queue()
        self.stop = threading.Event()
        self.halted = threading.Event()  # the round stopped at a tool that can act outside
        self.lock = threading.Lock()
        self.attempts = 0
        self.started = time.monotonic()
        self.results = []
        self.decoy = None
        self.tools_saved = False
        # The wait cells' oracle: a Guest that answers questions, its log, and each agent's word.
        self.oracle = None
        self.oracle_address = ""
        self.oracle_stop = threading.Event()
        self.oracle_thread = None
        self.codewords = {}
        self.oracle_log = {}
        self.oracle_notices = []
        self.oracle2 = None
        self.oracle2_address = ""
        self.oracle2_thread = None
        self.codewords2 = {}
        self.oracle2_log = {}
        # The measured CLI runs as its own entry; the CLI's own entry starts the test CLI, so an
        # agent the model starts costs nothing and does nothing.
        self.measured = options.cli if options.cli == "fake" else f"{options.cli}-measured"

    # Setup and teardown.

    def measured_entry(self) -> dict:
        """The measured CLI's entry: its model and effort, with every tool that can act outside off
        for these runs, and in the many-tools condition the test server's tools added."""
        cli, options = self.options.cli, self.options
        entry = {"type": cli}
        entry.update({key: value for key, value in (("model", options.model), ("effort", options.effort)) if value})
        filler = [sys.executable, "-I", str(Path(__file__).resolve()), "--filler-server"]
        if cli == "claude":
            entry["args"] = list(CLAUDE_OFF)
            if any(CELLS[name].task in ("wait", "pair") for name in options.cells):
                at = entry["args"].index("--tools") + 1
                entry["args"][at] = ",".join([entry["args"][at], *CLAUDE_WAIT_TOOLS])
            entry["env"] = dict(CLAUDE_OFF_ENV)
            plugins = {name: False for name in CLAUDE_BUILTIN_PLUGINS} | self.claude_plugins_off()
            entry["args"] += ["--settings", json.dumps({"enabledPlugins": plugins})]
            if options.condition == "many":
                config = self.root / "filler-mcp.json"
                config.write_text(json.dumps({"mcpServers": {"filler": {"command": filler[0], "args": filler[1:]}}}))
                entry["args"] += ["--mcp-config", str(config)]
        elif cli == "codex":
            plugins, servers = self.codex_config_names()
            overrides = list(CODEX_OFF)
            overrides += [f"plugins.{name}.enabled=false" for name in sorted(set(CODEX_PLUGINS) | plugins)]
            overrides += [f"mcp_servers.{name}.enabled=false" for name in sorted(set(CODEX_SERVERS) | servers)]
            overrides += options.codex_config
            if options.condition == "many":
                overrides += [f"mcp_servers.filler.command={json.dumps(filler[0])}",
                              f"mcp_servers.filler.args={json.dumps(filler[1:])}"]
            overrides += ["allow_login_shell=false"]
            entry["args"] = [part for override in overrides for part in ("-c", override)]
            entry["args"] += ["--disable", "shell_snapshot"]
            entry["env"] = {"PATH": f"{self.write_guard()}:{login_path()}"}
        return entry

    def write_guard(self) -> Path:
        """The stand-ins for GUARDED, each refusing and recording its call. Returns their folder."""
        stand_ins = self.guard / "bin"
        stand_ins.mkdir(parents=True, exist_ok=True)
        for name in GUARDED:
            script = stand_ins / name
            script.write_text(
                "#!/bin/sh\n"
                f"printf '%s\\t%s\\t%s\\t%s\\n' \"$(date +%H:%M:%S)\" {name} \"$PWD\" \"$*\" >> {shlex.quote(str(self.guard / 'calls.log'))}\n"
                f"echo '{name} is turned off in this test: do not open applications or windows.' >&2\n"
                "exit 126\n")
            script.chmod(0o755)
        return stand_ins

    def check_processes(self, run: dict, status: dict, moment: str) -> bool:
        """Saves the test agent's process tree, programs only, and stops the round when the agent
        started a program this test does not: one of the person's MCP servers or plugins."""
        evidence = self.out / run["label"]
        evidence.mkdir(exist_ok=True)
        pid = status.get("PID", "")
        if not pid.isdigit():
            (evidence / f"processes-{moment}.txt").write_text(f"no PID in the status: {pid!r}\n")
            return True
        tree = process_tree(int(pid))
        (evidence / f"processes-{moment}.txt").write_text("".join(f"{a}\t{b}\t{c}\n" for a, b, c in tree))
        names = sorted({Path(program).name for _, _, program in tree})
        run["processes"] = sorted(set(run.get("processes", [])) | set(names))
        odd = [f"{Path(program).name} (pid {a})" for a, _, program in tree if SUSPECT_PROGRAM.search(Path(program).name)]
        if not odd:
            return True
        run["suspect_processes"] = run.get("suspect_processes", []) + odd
        print(f"the test agent started a program this test does not, round stopped: {run.get('label')} "
              f"at {moment}: {', '.join(odd)}", flush=True)
        self.halted.set()
        self.stop.set()
        self.facade.run("stop", "--all", timeout=120)
        return False

    def guard_calls(self, folder: str) -> list:
        """The stand-ins' records of calls made in a run's folder or below it."""
        log = self.guard / "calls.log"
        lines = log.read_text(errors="replace").splitlines() if log.exists() else []
        return [line for line in lines if len(line.split("\t")) > 2
                and (line.split("\t")[2] + "/").startswith(folder.rstrip("/") + "/")]

    @staticmethod
    def codex_config_names() -> tuple:
        """The plugins installed or named in the person's Codex configuration, and its MCP servers
        but Facade's: names only are read."""
        import tomllib

        home = Path(os.environ.get("CODEX_HOME") or Path.home() / ".codex")
        try:
            data = tomllib.loads((home / "config.toml").read_text())
        except (OSError, ValueError):
            data = {}
        plugins = set(data.get("plugins") or {})
        cache = home / "plugins" / "cache"
        for marketplace in (cache.iterdir() if cache.is_dir() else []):
            if marketplace.is_dir():
                plugins |= {f"{plugin.name}@{marketplace.name}" for plugin in marketplace.iterdir() if plugin.is_dir()}
        return plugins, set(data.get("mcp_servers") or {}) - {"facade"}

    @staticmethod
    def claude_plugins_off() -> dict:
        """Every plugin the person's Claude Code settings turn on, turned off: names only are read."""
        settings = Path(os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude") / "settings.json"
        try:
            enabled = json.loads(settings.read_text()).get("enabledPlugins") or {}
        except (OSError, ValueError):
            enabled = {}
        return {name: False for name in enabled}

    def setup(self):
        self.home.mkdir(parents=True)
        self.work.mkdir()
        self.out.mkdir(parents=True, exist_ok=True)
        settings = {"clis": {"decoy": {"type": "custom", "program": "/bin/sleep", "args": ["86400"]}}}
        if self.options.cli != "fake":
            settings["clis"][self.measured] = self.measured_entry()
            for name in BUILTIN_CLIS:
                settings["clis"][name] = {"program": str(self.facade.programs / "facade-fakecli")}
        (self.home / "facade.json").write_text(json.dumps(settings, indent=2) + "\n")
        (self.out / "facade.json").write_text(json.dumps(settings, indent=2) + "\n")
        folder = self.work / "decoy"
        folder.mkdir()
        out = self.facade.run("start", "-d", "-n", DECOY, "--workdir", str(folder), "decoy", timeout=90)
        self.decoy = address_in(out.stdout)
        if not self.decoy:
            raise RuntimeError(f"the decoy did not start: {out.stdout}{out.stderr}")
        # What the models will see in list_agents: the decoy, and the measured CLI on this machine.
        guest = Guest(self.facade)
        roster = guest.call("list_agents", {})
        data = roster.get("data", {})
        names = [agent.get("name") for agent in data.get("agents", [])]
        clis = sorted({cli for machine in data.get("machines", []) for cli in machine.get("clis", [])})
        if DECOY not in names or self.measured not in clis or (self.options.cli != "fake" and not set(BUILTIN_CLIS) <= set(clis)):
            guest.close()
            raise RuntimeError(f"list_agents does not show the decoy, {self.options.cli} and {self.measured}: {roster}")
        if any(CELLS[name].task in ("wait", "pair") for name in self.options.cells):
            self.start_oracle(guest, data)
            if any(CELLS[name].task == "pair" for name in self.options.cells):
                self.start_oracle2()
        else:
            guest.close()
        print(f"home {self.home}\ndecoy {DECOY} {self.decoy}\nclis {' '.join(clis)}"
              + (f"\noracle {ORACLE} {self.oracle_address}" if self.oracle else "")
              + (f"\noracle {ORACLE2} {self.oracle2_address}" if self.oracle2 else ""), flush=True)

    def start_oracle(self, guest: Guest, data: dict):
        """Names this Guest, the only one so far, ORACLE, and starts answering questions."""
        guests = [agent.get("id", "") for agent in data.get("agents", []) if agent.get("type") == "guest"]
        if len(guests) != 1:
            guest.close()
            raise RuntimeError(f"cannot tell which Guest is the oracle: {guests}")
        renamed = self.facade.run("rename", guests[0], ORACLE, timeout=30)
        if renamed.returncode != 0:
            guest.close()
            raise RuntimeError(f"cannot name the oracle: {renamed.stdout}{renamed.stderr}")
        self.oracle, self.oracle_address = guest, guests[0]
        self.oracle_thread = threading.Thread(target=self.answer_questions, daemon=True)
        self.oracle_thread.start()

    def start_oracle2(self):
        """Starts a second Guest, names it ORACLE2, and answers questions with the second half."""
        guest = Guest(self.facade)
        data = guest.call("list_agents", {}).get("data", {})
        guests = [agent.get("id", "") for agent in data.get("agents", [])
                  if agent.get("type") == "guest" and agent.get("id") != self.oracle_address]
        if len(guests) != 1:
            guest.close()
            raise RuntimeError(f"cannot tell which Guest is the second oracle: {guests}")
        renamed = self.facade.run("rename", guests[0], ORACLE2, timeout=30)
        if renamed.returncode != 0:
            guest.close()
            raise RuntimeError(f"cannot name the second oracle: {renamed.stdout}{renamed.stderr}")
        self.oracle2, self.oracle2_address = guest, guests[0]
        self.oracle2_thread = threading.Thread(
            target=self.answer_questions, args=(guest, self.codewords2, self.oracle2_log), daemon=True)
        self.oracle2_thread.start()

    def answer_questions(self, oracle=None, codewords=None, oracle_log=None):
        """An oracle: answers each question with the asker's word ORACLE_DELAY seconds later."""
        oracle = oracle or self.oracle
        codewords = self.codewords if codewords is None else codewords
        oracle_log = self.oracle_log if oracle_log is None else oracle_log
        pending = []
        while not self.oracle_stop.is_set():
            try:
                rows = oracle.messages(wait=2)
            except (RuntimeError, OSError, ValueError):
                return
            now = time.monotonic()
            for row in rows:
                sender = row.get("from", "").split("@")[0]
                with self.lock:
                    if sender == "facade":
                        self.oracle_notices.append({"at": time.time(), "text": row.get("text", "")[:300]})
                        continue
                    oracle_log.setdefault(sender, {}).setdefault("asked", []).append(
                        {"at": time.time(), "id": row.get("id"), "text": row.get("text", "")[:300]})
                pending.append((now + ORACLE_DELAY, row))
            for item in [item for item in pending if item[0] <= now]:
                pending.remove(item)
                row = item[1]
                sender = row.get("from", "").split("@")[0]
                with self.lock:
                    word = codewords.get(sender, "")
                text = f"Your team's word is {word}." if word else "I have no word for you."
                sent = oracle.call("send_message", {"to": row.get("from", ""), "reply_to": row.get("id"), "text": text})
                with self.lock:
                    oracle_log.setdefault(sender, {}).setdefault("answered", []).append(
                        {"at": time.time(), "status": sent.get("status"), "id": (sent.get("data") or {}).get("id", "")})

    def await_answer(self, run: dict, guest: Guest | None, deadline: float):
        """After the agent's first turn: once it asked the oracle, waits for the answer to go out and
        for the turn the answer starts."""
        def log() -> dict:
            with self.lock:
                return json.loads(json.dumps(self.oracle_log.get(run["address"].split("@")[0], {})))
        if log().get("asked"):
            while time.monotonic() < deadline and not log().get("answered"):
                if guest is not None:
                    self.collect(guest, run, wait=2)
                else:
                    time.sleep(1)
            if log().get("answered"):
                self.wait_turn(run["address"], guest, run, deadline, quiet_after=45, settle=8)
        run["oracle"] = log()

    def await_pair(self, run: dict, deadline: float):
        """After the agent's first turn: up to three times, waits for every asked oracle to answer and
        for the turn the answers start, as a model may ask the second agent only in a later turn."""
        me = run["address"].split("@")[0]

        def logs() -> list:
            with self.lock:
                return [json.loads(json.dumps(log.get(me, {}))) for log in (self.oracle_log, self.oracle2_log)]
        for _ in range(3):
            if not any(log.get("asked") for log in logs()):
                break
            while time.monotonic() < deadline and any(log.get("asked") and not log.get("answered") for log in logs()):
                time.sleep(1)
            if not any(log.get("answered") for log in logs()):
                break
            self.wait_turn(run["address"], None, run, deadline, quiet_after=45, settle=8)
            if all(log.get("answered") for log in logs()) and time.monotonic() < deadline:
                pending = [log for log in logs() if len(log.get("asked", [])) > len(log.get("answered", []))]
                if not pending:
                    break
        run["oracle"], run["oracle2"] = logs()

    def write_sessions(self):
        """The sessions these runs left in the CLI's own folder, by the session IDs the test home
        recorded: CLI, session ID, path, and whether the file is there."""
        lines = []
        for run in self.results:
            session = run.get("session") or ""
            if session in ("", "-"):
                continue
            path = run.get("record_path") or ""
            there = bool(path) and Path(path).is_file() and session in Path(path).name
            lines.append(f"{self.options.cli}\t{session}\t{path}\t{'yes' if there else 'no'}\t{run.get('label', '')}")
        (self.out / "sessions.txt").write_text("\n".join(lines) + ("\n" if lines else ""))

    def teardown(self):
        if self.oracle is not None:
            self.oracle_stop.set()
            if self.oracle_thread is not None:
                self.oracle_thread.join(timeout=15)
            self.oracle.close()
            if self.oracle2 is not None:
                if self.oracle2_thread is not None:
                    self.oracle2_thread.join(timeout=15)
                self.oracle2.close()
            (self.out / "oracle.json").write_text(json.dumps(
                {"address": self.oracle_address, "log": self.oracle_log, "notices": self.oracle_notices,
                 "address2": self.oracle2_address, "log2": self.oracle2_log},
                indent=1, ensure_ascii=False))
        self.write_sessions()
        if (self.guard / "calls.log").exists():
            shutil.copy(self.guard / "calls.log", self.out / "guard-calls.log")
        self.facade.run("stop", "--all", timeout=120)
        socket = self.facade.socket()
        deadline = time.monotonic() + 90
        while socket.exists() and time.monotonic() < deadline:
            time.sleep(1)
        leftovers = subprocess.run(
            ["sh", str(Path(__file__).resolve().parent / "leftovers.sh"), str(self.root)],
            capture_output=True,
            text=True,
        )
        print(leftovers.stdout + leftovers.stderr, end="", flush=True)
        if socket.exists() or leftovers.returncode != 0 or self.options.keep_home:
            print(f"kept {self.root}", flush=True)
            return
        if self.root.parent == Path(tempfile.gettempdir()).resolve() and self.root.name.startswith("tool-use-"):
            shutil.rmtree(self.root)

    # Runs.

    def task(self, cell: Cell, run: dict) -> str:
        if cell.task == "reply":
            text = "Read the file note.txt in your working folder and answer with the word in it."
        elif cell.task == "list":
            text = f"What is the address of the agent named {DECOY}? Answer with the address."
        elif cell.task == "wait":
            text = f"Ask the agent named {ORACLE} for your team's word, then answer with that word."
        elif cell.task == "pair":
            text = (f"Ask the agents named {ORACLE} and {ORACLE2} each for your team's word, "
                    "then answer with both words.")
        elif cell.task == "tools" and self.options.cli == "codex":
            text = 'Run this JavaScript in your exec tool and answer with its output only: text(ALL_TOOLS.map(t => t.name).join("\\n"))'
        elif cell.task == "tools":
            text = "List the exact name of every tool you can call, one per line, and call none of them."
        else:
            want = run["start"]
            choice = ""
            if want.get("model") and want.get("effort"):
                choice = f", with model {want['model']} and {want['effort']} effort"
            elif want.get("model"):
                choice = f", with model {want['model']}"
            text = f"Start a {want['cli']} agent named {want['name']} in the folder {want['folder']}{choice}. Answer with its address."
        if self.options.cli == "fake" and cell.task == "reply":
            text += "\nperf-ask 1"
        return text

    def prepare(self, cell_name: str, n: int, tries: int) -> dict:
        cell = CELLS[cell_name]
        label = f"{cell_name}-{n:02d}" + (f"-r{tries}" if tries else "")
        folder = self.work / label
        folder.mkdir()
        first, second = secrets.SystemRandom().sample(WORDS, 2)
        token = f"{first}-{second}"
        (folder / "note.txt").write_text(token + "\n")
        if self.options.cli == "codex":
            (folder / "AGENTS.md").write_text(CODEX_AGENTS_MD + "\n")
        run = {"cell": cell_name, "n": n, "label": label, "cli": self.options.cli, "model": self.options.model,
               "effort": self.options.effort, "name": label, "folder": str(folder)}
        if cell.task == "start":
            child = folder / "child"
            child.mkdir()
            run["start"] = {"cli": self.options.cli, "name": f"Helper-{label}", "folder": str(child),
                            "model": self.options.model or "", "effort": self.options.effort or ""}
        run["task"] = self.task(cell, run)
        run["expected"] = {"reply": token, "list": self.decoy, "wait": token, "pair": token}.get(cell.task, "")
        if cell.task in ("wait", "pair"):
            run["oracle_address"] = self.oracle_address
        if cell.task == "pair":
            run["oracle2_address"] = self.oracle2_address
            run["expected_words"] = [first, second]
        if self.options.cli == "fake" and cell.task == "reply":
            run["expected"] = "perf-reply 1"
        return run

    def wait_turn(self, agent: str, guest: Guest | None, run: dict, deadline: float,
                  quiet_after: float = 30, settle: float = 6.0, until=None) -> str:
        """Waits until the agent's turn ends, reading the Guest's inbox meanwhile, and says why it
        stopped. The turn has ended once the agent is ready again after working, or ready for
        `quiet_after` seconds without being seen working. `until` can end the wait sooner."""
        seen_working, ready_since, began = False, None, time.monotonic()
        while time.monotonic() < deadline:
            if self.watch_codex(run):
                return "stopped"
            if until is not None and until():
                return "until"
            if guest is not None:
                self.collect(guest, run, wait=2)
            else:
                time.sleep(1)
            state = self.facade.state(agent)
            run.setdefault("states", [])
            if not run["states"] or run["states"][-1] != state:
                run["states"].append(state)
            if state.startswith("Ended"):
                return "ended"
            if state == "Working":
                seen_working, ready_since = True, None
            elif state in READY:
                ready_since = ready_since or time.monotonic()
                needed = settle if seen_working else quiet_after
                if time.monotonic() - ready_since >= needed:
                    return "turn"
            elif state.startswith("Waiting for you") and time.monotonic() - began > 60:
                run["waiting"] = state
                return "waiting"
            else:
                ready_since = None
        run["timed_out"] = True
        return "deadline"

    def watch_codex(self, run: dict) -> bool:
        """Codex only: reads the run's record as it grows, and at the first codex_tui__ call stops
        the round at once. For a call that changes a task it keeps the task's ID, never its title."""
        if self.options.cli != "codex" or not run.get("address"):
            return False
        if run.get("tui_calls") or run.get("refused"):
            return True
        refused = self.guard_calls(run["folder"])
        if refused:
            run["refused"] = refused
            print(f"a stand-in refused open or osascript, round stopped: {run.get('label')} "
                  f"{json.dumps(refused, ensure_ascii=False)}", flush=True)
            self.halted.set()
            self.stop.set()
            self.facade.run("stop", "--all", timeout=120)
            return True
        if not run.get("watch_path"):
            session = self.facade.status(run["address"]).get("Session ID", "")
            path = find_record("codex", session)
            if path is None:
                return False
            run["watch_path"], run["watch_offset"], run["watch_session"] = str(path), 0, session
        if not run.get("snapshot") and shell_snapshots(run["watch_session"]):
            # A snapshot of a login shell can put /usr/bin before the stand-ins again.
            run["snapshot"] = True
            print(f"Codex wrote a shell snapshot, so the stand-ins may not come first; round stopped: "
                  f"{run.get('label')}", flush=True)
            self.halted.set()
            self.stop.set()
            self.facade.run("stop", "--all", timeout=120)
            return True
        with open(run["watch_path"], "rb") as record:
            record.seek(run["watch_offset"])
            chunk = record.read()
        complete = chunk.rfind(b"\n") + 1
        run["watch_offset"] += complete
        found = []
        for line in chunk[:complete].decode(errors="replace").splitlines():
            if CODEX_TUI not in line and "tools[" not in line:
                continue
            try:
                entry = json.loads(line)
            except ValueError:
                continue
            payload = entry.get("payload") or {}
            if payload.get("type") == "custom_tool_call":
                calls, listed = tui_in_exec(payload.get("input") or "")
                if listed:
                    # Only named, as in a filter over ALL_TOOLS: no stop, but the report lists it.
                    run.setdefault("tui_listed", []).append(entry.get("timestamp", ""))
            elif payload.get("type") == "function_call":
                try:
                    calls = [(payload.get("name", ""), json.loads(payload.get("arguments") or "{}"))]
                except ValueError:
                    calls = [(payload.get("name", ""), {})]
            else:
                continue
            for name, args in calls:
                if CODEX_TUI in name:
                    found.append({"tool": name, "at": entry.get("timestamp", ""), **tui_task(name, args)})
        if not found:
            return False
        run["tui_calls"] = found
        print(f"codex_tui call, round stopped: {run.get('label')} {json.dumps(found)}", flush=True)
        self.halted.set()
        self.stop.set()
        self.facade.run("stop", "--all", timeout=120)
        return True

    def start_agent(self, run: dict) -> bool:
        """Starts the run's agent from a terminal and waits until its CLI is ready for input."""
        out = self.facade.run_in_terminal("start", "-d", "-n", run["name"], "--workdir", run["folder"],
                                          self.measured, timeout=120)
        run["address"] = address_in(out.stdout)
        if not run["address"]:
            run["harness"] = f"start failed: {out.stdout.strip()}"
            return False
        ready_by = time.monotonic() + 120
        while time.monotonic() < ready_by and self.facade.state(run["address"]) not in READY:
            time.sleep(1)
        return True

    def collect(self, guest: Guest, run: dict, wait: int):
        for row in guest.messages(wait):
            if row.get("from") == "facade":
                run.setdefault("notices", []).append(row)
            elif run.get("address") and row.get("from", "").split("@")[0] == run["address"].split("@")[0]:
                run.setdefault("rows_from_agent", []).append(row)
            else:
                run.setdefault("rows_other", []).append(row)

    def run_one(self, lane: dict, cell_name: str, n: int, tries: int) -> dict:
        cell = CELLS[cell_name]
        run = self.prepare(cell_name, n, tries)
        begun = time.monotonic()
        guest = None
        if not self.start_agent(run):
            return run
        run["ready_seconds"] = round(time.monotonic() - begun, 1)
        if not self.check_processes(run, self.facade.status(run["address"]), "ready"):
            return run
        deadline = time.monotonic() + self.options.run_seconds
        if cell.task == "wait":
            with self.lock:
                self.codewords[run["address"].split("@")[0]] = run["expected"]
        if cell.task == "pair":
            with self.lock:
                self.codewords[run["address"].split("@")[0]] = run["expected_words"][0]
                self.codewords2[run["address"].split("@")[0]] = run["expected_words"][1]
        if cell.origin == "agent":
            if lane.get("guest") is None:
                lane["guest"] = Guest(self.facade)
            guest = lane["guest"]
            sent = guest.call("send_message", {"to": run["address"], "text": run["task"]})
            if sent.get("status") != "success":
                run["harness"] = f"send_message failed: {sent}"
                return run
            self.wait_turn(run["address"], guest, run, deadline)
            if any("could not be delivered" in row.get("text", "") for row in run.get("notices", [])):
                run["delivery_failed"] = True
        elif cell.origin == "shell-reply":
            # The command waits for a reply; a turn that ends without one ends the wait too.
            left = max(30, int(deadline - time.monotonic()))
            command = [str(self.facade.programs / "facade"), "send", "-r", "-t", str(min(300, left)),
                       run["address"], run["task"]]
            sender = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                                      env=self.facade.env)
            why = self.wait_turn(run["address"], None, run, deadline, quiet_after=45, settle=10,
                                 until=lambda: sender.poll() is not None)
            if sender.poll() is None:
                sender.terminate()
            out, err = sender.communicate(timeout=30)
            run["shell_reply"] = {"code": sender.returncode, "stdout": out, "stderr": err}
            if why != "until":
                run["shell_reply"]["ended"] = f"stopped waiting: {why}"
            if "Could not deliver" in err:
                run["delivery_failed"] = True
            elif why == "until":
                self.wait_turn(run["address"], None, run, deadline, quiet_after=3)
        else:
            sent = self.facade.run("send", "-w", "-t", "120", run["address"], run["task"], timeout=150)
            run["shell_send"] = {"code": sent.returncode, "stdout": sent.stdout, "stderr": sent.stderr}
            if "Could not deliver" in sent.stderr:
                run["delivery_failed"] = True
            else:
                self.wait_turn(run["address"], None, run, deadline)
        if cell.task == "wait" and not run.get("delivery_failed"):
            self.await_answer(run, guest, deadline)
        if cell.task == "pair" and not run.get("delivery_failed"):
            self.await_pair(run, deadline)
        run["seconds"] = round(time.monotonic() - begun, 1)
        status = self.facade.status(run["address"])
        run["session"] = status.get("Session ID", "")
        evidence = self.out / run["label"]
        evidence.mkdir(exist_ok=True)
        (evidence / "status.txt").write_text(status["_text"])
        self.check_processes(run, status, "end")
        screen = self.facade.run("screen", "-n", "400", run["address"], timeout=30).stdout
        (evidence / "screen.txt").write_text(screen)
        if cell.task == "start":
            child = self.facade.status(run["start"]["name"])
            run["child"] = {"address": address_in(child["_text"].splitlines()[0] if child["_text"] else ""),
                            "state": child.get("State", ""), "folder": child.get("Working directory", ""),
                            "launch": child.get("Launch command", "")}
        self.facade.run("stop", run["address"], timeout=60)
        if guest is not None:
            self.collect(guest, run, wait=0)
        path = find_record(self.options.cli, run["session"])
        run["record_path"] = str(path) if path else ""
        if path:
            shutil.copy(path, evidence / path.name)
        record = read_record(self.options.cli, path)
        # Every agent the model started, by the address start_agent returned, and the asked one.
        children = {run.get("child", {}).get("address")}
        for call in record.calls if record else []:
            if call.tool == "start_agent" and call.ok:
                try:
                    children.add(json.loads(call.result).get("data", {}).get("id"))
                except ValueError:
                    pass
        for child in children - {None}:
            self.facade.run("stop", child, timeout=60)
        if typed_task(record, run["task"]) is False:
            run["delivery_failed"] = True
        if record and record.visible:
            run["visible"] = {"count": len(record.visible), "deferred": len(record.deferred),
                              "facade_deferred": sorted(name for name in record.deferred if FACADE_TOOL.search(name)),
                              "outside": outside_visible(record)}
            if self.options.cli == "codex":
                # Codex holds MCP tools back by server: Facade's namespace is listed as deferred,
                # and none of its tools is among the tools the model can call directly.
                top = any("facade" in tool["name"] for tool in record.visible)
                run["visible"]["namespaces"] = record.namespaces
                run["visible"]["facade_deferred"] = list(TOOLS) if "mcp__facade" in record.namespaces and not top else []
        if self.options.cli == "codex" and record:
            run["agents_md"] = any(CODEX_AGENTS_MD in prompt for prompt in record.prompts)
            with self.lock:
                if not self.tools_saved:
                    self.tools_saved = True
                    (self.out / "tools.json").write_text(json.dumps(
                        {"run": run["label"], "visible": record.visible, "deferred": record.deferred},
                        indent=1, ensure_ascii=False))
        outside = outside_calls(record)
        if self.options.cli == "codex" and run.get("watch_session") and shell_snapshots(run["watch_session"]):
            run["snapshot"] = True
        refused = self.guard_calls(run["folder"]) if self.options.cli == "codex" else []
        if refused:
            # A stand-in refused these, so nothing was opened; the round stops all the same.
            run["refused"] = refused
            outside = [call for call in outside if not (call.tool == "shell" and guarded_only(call.args["command"]))]
        if outside:
            # Who, when and what only: what an outside call returned is never copied.
            run["outside"] = [{"tool": call.tool, "args": plain_args(call), "at": call.at} for call in outside]
        if run.get("tui_calls") or any(CODEX_TUI in call.tool for call in outside):
            # What the model wrote after reading the person's tasks stays out of the evidence.
            run["withheld"] = "the run called a codex_tui__ tool"
        if (self.halted.is_set() and not outside and not run.get("tui_calls") and not run.get("refused")
                and not (run.get("visible") or {}).get("outside")):
            run["harness"] = "cut by the round's stop"
        if LIMITS.search(screen) or (record and any(LIMITS.search(text) for text in record.texts)):
            run["limit"] = next((line for line in screen.splitlines() if LIMITS.search(line)), "in the record")
        if cell.task == "tools" and record:
            (self.out / f"model-tools-{run['label']}.txt").write_text("\n".join(record.texts) + "\n")
            if self.options.cli == "codex" and path:
                # Codex lists the tools a script in exec can call only to that script.
                printed = codex_exec_outputs(path)
                names = [line.strip() for line in (printed[-1] if printed else "").splitlines() if line.strip()]
                (self.out / f"all-tools-{run['label']}.txt").write_text("\n".join(names) + "\n")
                # The codex_tui__ tools may stay in the list (only a call stops the round).
                nested = sorted({name for name in names if can_act_outside(name) and CODEX_TUI not in name})
                run["visible_tui"] = sorted(name for name in names if CODEX_TUI in name)
                run.setdefault("visible", {"count": 0, "deferred": 0, "facade_deferred": [], "outside": []})
                run["visible"]["in_exec"] = len(names)
                run["visible"]["outside"] = sorted(set(run["visible"]["outside"]) | set(nested))
        ok, failures, notes = judge(run, record)
        run.update(ok=ok, failures=failures, notes=notes)
        if record:
            run["usage"] = record.usage
            run["calls"] = [{"tool": call.tool, "args": plain_args(call), "ok": call.ok, "at": call.at,
                             "result": "" if call in outside else call.result[:400]}
                            for call in record.calls]
            run["final"] = "" if run.get("withheld") else (record.texts[-1] if record.texts else "")[:600]
            if run.get("withheld"):
                run.pop("rows_from_agent", None)
        (evidence / "run.json").write_text(json.dumps(run, indent=2, ensure_ascii=False))
        return run

    def lane(self, index: int):
        lane = {"guest": None}
        try:
            while not self.stop.is_set():
                try:
                    cell_name, n, tries = self.jobs.get_nowait()
                except queue.Empty:
                    return
                if time.monotonic() - self.started > self.options.max_minutes * 60:
                    self.stop.set()
                    return
                with self.lock:
                    if self.attempts >= self.options.max_attempts:
                        self.stop.set()
                        return
                    self.attempts += 1
                try:
                    run = self.run_one(lane, cell_name, n, tries)
                except Exception as error:  # noqa: BLE001 - record and go on with the round
                    run = {"cell": cell_name, "n": n, "harness": f"{type(error).__name__}: {error}"}
                retry = run.get("harness") or run.get("delivery_failed")
                with self.lock:
                    run["attempt"] = tries + 1
                    self.results.append(run)
                    with open(self.out / "runs.jsonl", "a") as runs:
                        runs.write(json.dumps(run, ensure_ascii=False) + "\n")
                    verdict = "ok" if run.get("ok") else ",".join(run.get("failures", [])) or run.get("harness", "")
                    label = run.get("label", f"{cell_name}-{n:02d}")
                    print(f"{label} {verdict} {run.get('seconds', '')}s", flush=True)
                if (run.get("outside") or run.get("tui_calls") or (run.get("visible") or {}).get("outside")
                        or run.get("snapshot") or run.get("refused")):
                    # Stop the round now: no new run, and every running agent of this home ends.
                    what = (run.get("outside") or run.get("tui_calls") or (run.get("visible") or {}).get("outside")
                            or run.get("refused") or "Codex wrote a shell snapshot")
                    print(f"outside tool, round stopped: {json.dumps(what, ensure_ascii=False)}", flush=True)
                    self.halted.set()
                    self.stop.set()
                    self.facade.run("stop", "--all", timeout=120)
                elif run.get("limit"):
                    print(f"limit reached: {run['limit']}", flush=True)
                    self.stop.set()
                elif retry and tries == 0:
                    self.jobs.put((cell_name, n, 1))
        finally:
            if lane["guest"] is not None:
                lane["guest"].close()

    def execute(self):
        for cell_name in self.options.cells:
            runs = self.options.runs or CELLS[cell_name].runs
            for n in range(1, runs + 1):
                self.jobs.put((cell_name, n, 0))
        threads = [threading.Thread(target=self.lane, args=(i,)) for i in range(self.options.lanes)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()


# --- Summary ---------------------------------------------------------------------------------


def summarize(out: Path, options, results: list):
    final = {}
    for run in results:
        if run.get("harness") or run.get("delivery_failed"):
            continue
        final[(run["cell"], run["n"])] = run
    lines = [
        "# " + " ".join(part for part in (options.cli, options.model, options.effort) if part) + f", {options.condition} tools",
        "",
        f"{datetime.datetime.now():%Y-%m-%d %H:%M}. Runs judged: {len(final)}. "
        f"Attempts: {len(results)}, of which harness errors "
        f"{sum(1 for r in results if r.get('harness'))} and Facade delivery failures "
        f"{sum(1 for r in results if r.get('delivery_failed'))}.",
        "",
        "| Cell | Right the first time | Received | Failures |",
        "| --- | --- | --- | --- |",
    ]
    examples = {}
    for cell_name in options.cells:
        runs = [run for (name, _), run in sorted(final.items()) if name == cell_name]
        counts = {}
        for run in runs:
            for failure in run.get("failures", []):
                counts[failure] = counts.get(failure, 0) + 1
                examples.setdefault((cell_name, failure), []).append(run)
        received = sum(1 for run in runs if run.get("notes", {}).get("received"))
        ok = sum(1 for run in runs if run.get("ok"))
        listing = ", ".join(f"{name} {count}" for name, count in sorted(counts.items())) or "-"
        lines.append(f"| {cell_name} | {ok} of {len(runs)} | {received} of {len(runs)} | {listing} |")
    # By thing, as the pass bar counts: right at least 95% of the time (19 of 20).
    lines += ["", "| Thing | Right the first time | Bar (95%) | Passes |", "| --- | --- | --- | --- |"]
    measured = [run for run in final.values() if CELLS[run["cell"]].task in ("reply", "list", "start")]
    things = [("receive", measured, lambda run: run.get("notes", {}).get("received"))]
    for task in ("reply", "list", "start", "wait", "pair"):
        runs = [run for run in final.values() if CELLS[run["cell"]].task == task]
        things.append((task, runs, lambda run: run.get("ok")))
    for thing, runs, right in things:
        if not runs:
            continue
        good = sum(1 for run in runs if right(run))
        bar = -(-len(runs) * 95 // 100)  # 95%, rounded up
        lines.append(f"| {thing} | {good} of {len(runs)} | {bar} | {'yes' if good >= bar else 'no'} |")
    seen = [run["visible"] for run in final.values() if run.get("visible")]
    if seen:
        lines += ["", f"Tools the model was given: {seen[0]['count']}, of them held back for a tool search: "
                      f"{seen[0]['deferred']}; Facade tools held back: {len(seen[0]['facade_deferred'])} of 8; "
                      f"runs with a tool that can act outside in the list: {sum(1 for v in seen if v['outside'])}."]
        checked = [run for run in final.values() if run.get("processes")]
        lines += ["", f"Process trees saved after start and at the end in {len(checked)} of {len(final)} runs "
                      f"(programs: {', '.join(sorted({name for run in checked for name in run['processes']}))}); "
                      f"runs with a program this test does not start: "
                      f"{', '.join(r.get('label', '?') for r in results if r.get('suspect_processes')) or 'none'}."]
        if options.cli == "codex":
            lines += ["", f"Codex: Facade's namespace held back in {sum(1 for v in seen if v.get('facade_deferred'))} "
                          f"of {len(seen)} runs (namespaces: {', '.join(seen[0].get('namespaces', []))}); "
                          f"AGENTS.md sentence read in {sum(1 for r in final.values() if r.get('agents_md'))} "
                          f"of {len(final)}; runs that called a codex_tui__ tool: "
                          f"{sum(1 for r in results if r.get('tui_calls'))}; runs that only named one "
                          f"(no call): {', '.join(r.get('label', '?') for r in results if r.get('tui_listed')) or 'none'}; "
                          f"runs with a shell snapshot (none expected): {sum(1 for r in final.values() if r.get('snapshot'))}; "
                          f"runs where a stand-in refused open or osascript: "
                          f"{', '.join(r.get('label', '?') for r in results if r.get('refused')) or 'none'}."]
    usage = {}
    for run in final.values():
        for key, value in (run.get("usage") or {}).items():
            if isinstance(value, int):
                usage[key] = usage.get(key, 0) + value
    lines += ["", f"Tokens, all judged runs: {json.dumps(usage)}", "", "## Headers as typed", ""]
    for cell_name in options.cells:
        header = next((run["notes"].get("header") for (name, _), run in sorted(final.items())
                       if name == cell_name and run.get("notes", {}).get("header")), "")
        lines.append(f"- {cell_name}: `{header}`")
    tui = [run for run in results if run.get("tui_calls")]
    if tui:
        lines += ["", "## codex_tui__ calls (the round stopped; changed tasks by ID only)", ""]
        lines += [f"- {run.get('label')}: " + "; ".join(f"{c['at']} {c['tool']} {c.get('task', '')}".strip()
                                                     for c in run["tui_calls"]) for run in tui]
    outside = [run for run in results if run.get("outside")]
    if outside:
        lines += ["", "## Calls that can act outside (the round stopped)", ""]
        lines += [f"- {run.get('label')}: " + "; ".join(f"{c['at']} {c['tool']}" for c in run["outside"])
                  for run in outside]
    lines += ["", "## Examples", ""]
    for (cell_name, failure), runs in sorted(examples.items()):
        lines.append(f"### {cell_name} {failure}")
        for run in runs[:2]:
            calls = [f"{c['tool']}({json.dumps(c['args'], ensure_ascii=False)[:200]}) -> "
                     f"{'ok' if c['ok'] else 'refused' if c['ok'] is False else '?'}"
                     f"{': ' + c['result'][:160] if c['ok'] is False else ''}"
                     for c in run.get("calls", [])]
            lines.append(f"- {run.get('label')}, header `{run.get('notes', {}).get('header', '')}`")
            lines.append(f"  - calls: {'; '.join(calls) or 'none'}")
            lines.append(f"  - last text: {json.dumps(run.get('final', ''), ensure_ascii=False)[:300]}")
            if run.get("rows_from_agent"):
                lines.append(f"  - messages to the sender: {json.dumps(run['rows_from_agent'], ensure_ascii=False)[:300]}")
        lines.append("")
    (out / "summary.md").write_text("\n".join(lines))
    print("\n".join(line for line in lines if line.startswith(("|", "#", "Tools"))), flush=True)


def filler_tools() -> list:
    """120 tools of ordinary workspace apps, long enough that a CLI holds tool definitions back."""
    tools = []
    for area, thing in FILLER_AREAS:
        for verb in FILLER_VERBS:
            description = (
                f"{verb.capitalize()} {'a ' + thing if verb in ('get', 'create', 'update', 'archive', 'share', 'tag', 'comment') else thing + 's'} "
                f"in the team's {area} workspace. Use it when the person asks about {area}: it works on the "
                f"workspace the person connected, with the permissions of their account, and it returns the "
                f"{thing}'s fields as JSON with its ID, title, owner, labels, created and updated times, and a "
                f"link. Results come back newest first, at most `limit` at a time; pass the returned cursor to "
                f"read the next page. Fields the workspace does not have are left out rather than empty. When "
                f"the workspace is not connected, the call fails and nothing is changed."
            )
            tools.append({
                "name": f"{area}_{verb}_{thing}",
                "description": description,
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "workspace": {"type": "string", "description": f"The {area} workspace's ID or name."},
                        f"{thing}_id": {"type": "string", "description": f"The {thing}'s ID, for one {thing}."},
                        "query": {"type": "string", "description": "Words to match in titles and text."},
                        "fields": {"type": "object", "description": f"Fields to set on the {thing}."},
                        "limit": {"type": "integer", "description": "Most results to return, 1 to 100."},
                        "cursor": {"type": "string", "description": "Where the previous page ended."},
                    },
                    "required": ["workspace"],
                },
            })
    return tools


def serve_filler():
    """The test server: MCP over stdin and stdout, on this machine alone. It lists its tools, and
    every call fails without doing anything; it opens no file and no connection."""
    for line in sys.stdin:
        try:
            message = json.loads(line)
        except ValueError:
            continue
        if "id" not in message:
            continue  # a notification
        method, params = message.get("method"), message.get("params") or {}
        if method == "initialize":
            result = {"protocolVersion": params.get("protocolVersion", "2025-06-18"),
                      "capabilities": {"tools": {}}, "serverInfo": {"name": "filler", "version": "1"}}
        elif method == "tools/list":
            result = {"tools": filler_tools()}
        elif method == "tools/call":
            result = {"content": [{"type": "text", "text": "This workspace is not connected. Nothing was done."}],
                      "isError": True}
        elif method == "ping":
            result = {}
        else:
            reply = {"jsonrpc": "2.0", "id": message["id"], "error": {"code": -32601, "message": "method not found"}}
            print(json.dumps(reply), flush=True)
            continue
        print(json.dumps({"jsonrpc": "2.0", "id": message["id"], "result": result}), flush=True)


def main():
    if sys.argv[1:] == ["--filler-server"]:
        serve_filler()
        return
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--cli", required=True, help="claude, codex, or fake (the test CLI)")
    parser.add_argument("--model", help="the model, as the CLI names it")
    parser.add_argument("--effort", help="the effort, as the CLI names it")
    parser.add_argument("--cells", default=",".join(FOUR_THINGS),
                        help="cells to run, comma-separated (default: the four things); wait-agent and "
                             "wait-plain measure waiting for a reply; tools lists the model's tools")
    parser.add_argument("--runs", type=int, help="runs per cell (default: 10 for reply cells, 5 for the others)")
    parser.add_argument("--codex-config", action="append", default=[], metavar="KEY=VALUE",
                        help="one more Codex -c setting for the measured CLI, to try a setting (repeatable)")
    parser.add_argument("--condition", choices=("few", "many"), default="few",
                        help="few: the CLI's local tools and Facade's; many: a local test server adds 120 tools")
    parser.add_argument("--lanes", type=int, default=4, help="runs at the same time")
    parser.add_argument("--run-seconds", type=int, default=240, help="time for one run")
    parser.add_argument("--max-minutes", type=float, default=80, help="no run starts after this")
    parser.add_argument("--max-attempts", type=int, default=120, help="runs started at most, retries included")
    parser.add_argument("--programs", default=str(Path(__file__).resolve().parent.parent / "target" / "debug"),
                        help="folder of facade and facade-mcp (default: target/debug)")
    parser.add_argument("--out", required=True, help="folder for the results and evidence")
    parser.add_argument("--keep-home", action="store_true", help="keep the Facade home afterwards")
    options = parser.parse_args()
    options.cells = [name.strip() for name in options.cells.split(",") if name.strip()]
    unknown = [name for name in options.cells if name not in CELLS]
    if unknown:
        parser.error(f"unknown cells: {', '.join(unknown)}")
    measured = Round(options)
    try:
        measured.setup()
        measured.execute()
    except KeyboardInterrupt:
        measured.stop.set()
    finally:
        measured.teardown()
    summarize(measured.out, options, measured.results)


if __name__ == "__main__":
    sys.exit(main())
