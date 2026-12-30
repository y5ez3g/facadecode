# GitHub Copilot CLI

This page describes how Facade Framework starts Copilot, sends it messages and reads its screen.

Read this page before you change `framework/crates/drivers/src/copilot/`. What holds for every CLI is not repeated here:
the start sequence is in [Startup](../spec/startup.md), sending in [Messaging](../spec/messaging.md), and the run
credential in [Security](../spec/security.md). Recordings come from Copilot 1.0.125.

A CLI runs the way you set it up. Facade Framework makes an exception for only two reasons: you turned YOLO on, or
nobody is there to answer.

| How the agent starts | Approvals and sandbox | Facade Framework's own tools | Questions and updates at the start | Agents it can reach |
| --- | --- | --- | --- | --- |
| YOLO off, whoever starts it | As you set up the CLI | Never asked about | Left alone | Those of its own tree: the first agent and all that were started from it |
| YOLO on, started in front of you (`facade start`, VS Code) | Off, where the CLI can | Never asked about | Left to you | All, on every connected machine |
| YOLO on, started in the background (`facade start -d`, `facade resume -d`) or by an agent (`start_agent`) | Off, where the CLI can | Never asked about | Turned off or answered if they would hold up the first message | All, on every connected machine |

- **Why it answers questions for you.** An agent started in the background gets its task as the first message. If the
  CLI first asks whether to trust the folder, the task waits for someone who is not there. With YOLO on, Facade
  Framework turns such a question off with the CLI's own switch or, where there is none, answers it once. That is its
  only reason, and it ends with the first message.
- **What that costs.** In a trusted folder a CLI also loads what the repository brings, such as hooks and MCP servers,
  and those can run programs. Do not start an agent in the background with YOLO on in a repository that you do not
  trust.
- **What it does not cover.** Some questions have no switch. “What can still stop the first message” below names them.
  An agent that started the waiting one gets a notice after 30 seconds and can answer. If you started it, check
  `facade list`, which shows `Waiting for you`.

The [README](README.md) explains the rest of this design. Below, an unattended start is one of the third row.

## Start

The command is `copilot`, or the program that your entry names. Your chosen model goes with `--model`, your chosen
effort with `--reasoning-effort`.

### 1. YOLO

| How the agent starts | What the launch gets |
| --- | --- |
| YOLO off, whoever starts it | Nothing added. Copilot asks for approvals as you set it up, keeps its sandbox, asks whether to trust the folder, and updates itself. |
| YOLO on, started in front of you | `--allow-all` and `--no-sandbox`. The folder trust question stays on your screen. |
| YOLO on, in the background or by an agent | The same, plus `COPILOT_ALLOW_ALL=true` and updates off. Nothing is asked. |

- **Sandbox.** `--no-sandbox` with YOLO on, for that run only.
- **Questions at the start.** Copilot asks whether to trust the workspace folder; Copilot has its own switch for it, so
  Facade Framework never presses an answer. With YOLO off, or YOLO on in front of you, the question is yours.
- **Updates.** With YOLO on and nobody there, `COPILOT_AUTO_UPDATE=false` is set for the run.
- **What can still stop the first message.** No question that we know of. If Copilot needs a sign-in, it waits for you.

### 2. Approvals

With YOLO off, Copilot asks for approval before tools that need it, in its own menus. The card shows `Waiting for you`
until you or an agent that can reach this one answers in the terminal.

Facade Framework's own tools are never asked about: the run passes `--allow-tool=facade`, with YOLO on or off.

### 3. MCP server

- **Where.** Copilot's own override: a run file, `copilot-mcp.json` in the run's folder, passed as the last argument,
  `--additional-mcp-config=@<file>`. It is Copilot's highest-priority configuration. The entry loads every tool
  (`"tools": ["*"]`) and sets `"deferTools": "never"`: when Copilot defers tools behind search, a later turn's search no
  longer lists the tools an earlier turn loaded, and the model says it has no `send_message`.
- **Who writes and removes it.** The file and the session plugin belong to this run alone and go with the run's folder.
  Nothing is written into your projects or Copilot's configuration. Facade Framework writes no instructions folder for
  Copilot; a Copilot started from inside a run of 0.1.0 or 0.1.1 leaves out that run's folder (START-57).
- **Credential.** In the server entry's arguments, beside the relay program. The entry also sets the relay's
  `FACADE_HOME` to this Facade home.
- **Instructions.** The model reads all of the server's instructions, because Facade Framework passes
  `--allow-all-mcp-server-instructions` (START-34).
- **A `facade` server of your own.** Copilot loads no server named `facade` if you turned one off in the settings or
  with `--disable-mcp-server`, so the run then has no Facade Framework tools. Facade Framework does not look for that
  and gives no warning (START-18).
- **When there are no tools.** If `facade-mcp` is missing, the run starts without Facade Framework's tools, and a launch
  note says why (START-18).

### 4. Session ID

A plugin of the run's, passed with `--plugin-dir`, has a `SessionStart` hook that reports the conversation to the run's
session file. The ID is a UUID. Facade Framework resumes with `--resume=<id>` and, where it picks a new session, with
`--session-id=<id>`. After the first message in a conversation, Copilot also reports the session's resume command to the
terminal (OSC 7577). Facade Framework can read the session ID from that command as well as from the hook (START-16).

Copilot keeps each session in its configuration folder (`--config-dir`, `COPILOT_HOME`, or `~/.copilot`), under
`session-state/<id>/`, with workspace metadata (folder and title) and an event log. A session counts as saved when both
are there and the log holds a user message. An ended agent without a saved session is still offered for resuming, and
the resume starts a new session instead ([LIFE-24](../spec/lifecycle.md)).

## Typing

### 5. Delivery

The general rules in [Messaging](../spec/messaging.md) apply. In shell mode, where the hint line shows `shell`, a
message waits.

## Reading the screen

### 6. State, dialogs and the card

Copilot reports its state itself, and until its screen is ready that report is not taken (see “Refinements”). The reader
also recognizes:

| On screen | Read as |
| --- | --- |
| `Please use /login to sign in to use Copilot` | Waiting for sign-in (`Waiting for you`) |
| `enter to select · esc to cancel`, with or without a `ctrl+x → m manage` prefix | A dialog is up; a message waits |
| A hint line ending in `shell …`, or a navigation hint line (`↑/↓ to navigate · enter to select · esc to cancel`) | A dialog or shell mode is up; a message waits |

### 7. Refinements

- **Starting, not idle.** Copilot reports idle before it asks about the folder and before its input box appears. Until
  then its screen is empty or still ends with its tabs or its logo, and the agent is read as starting. Without this, the
  card would show the agent idle and a message could be typed before Copilot can take it (MSG-28).

## Outside the seven

| Still done | Why it stays | When it can go |
| --- | --- | --- |
| A relay without the run's credential acts as this agent only if Copilot started it directly (SEC-25) | A `facade` server that you set up yourself starts such a relay. Without the check, its calls would count as a guest's. | Stays |

## Known limits

- **Copilot older than 1.0.70.** Facade Framework passes `--allow-all-mcp-server-instructions` (START-34), which
  requires Copilot 1.0.66 or later. With YOLO on, it also passes `--no-sandbox` (SEC-2), which requires 1.0.70 or later.
  It does not check the version.

## Rules

The rule that covers only Copilot:

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| START-34 | WHEN Copilot starts, THE wiring MUST add `--allow-tool=facade`, `--allow-all-mcp-server-instructions`, `--additional-mcp-config` with `deferTools: "never"` after the person's options, and a run plugin with its `SessionStart` hook. For an unattended launch with YOLO on, Facade Framework MUST set `COPILOT_ALLOW_ALL=true`, so Copilot does not ask whether to trust the workspace folder. | `framework/crates/drivers/src/copilot/launch.rs` `add_tools()`, `report()`; `framework/crates/drivers/src/copilot/copilot.json` `launch.env` | `framework/crates/drivers/src/copilot/launch.rs` `copilot_keeps_facade_tools_out_of_tool_search`, `copilot_is_given_the_tools_beside_a_selected_plugin_that_is_not_on_the_machine`, `copilot_adds_no_run_instructions_beside_the_person_s_instructions`, `unattended_yolo_sets_copilot_allow_all` | implemented |

Facts that the table does not state:

- **START-34** When Copilot defers tools, a search on a later turn omits tools loaded on an earlier turn.

Rules that several CLIs share: START-18, START-20, START-23 and START-57 in [Startup](../spec/startup.md), SEC-2, SEC-3
and SEC-21 in [Security](../spec/security.md), MSG-28 in [Messaging](../spec/messaging.md) and LIFE-23, LIFE-24 and
LIFE-48 in [Lifecycle](../spec/lifecycle.md).

## Recordings and tests

The recordings are in `framework/crates/drivers/src/copilot/cases/`. After a change there, run in `framework/`:
`scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers`.
