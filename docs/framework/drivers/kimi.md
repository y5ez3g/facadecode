# Kimi Code

This page describes how Facade Framework starts Kimi Code, sends it messages and reads its screen.

Read this page before you change `framework/crates/drivers/src/kimi/`. What holds for every CLI is not repeated here:
the start sequence is in [Startup](../spec/startup.md), sending in [Messaging](../spec/messaging.md), and the run
credential in [Security](../spec/security.md). Recordings come from Kimi Code 2.11.1 on macOS and Windows, and some
single screens from 2.10.2.

A CLI runs the way you set it up. Facade Framework makes an exception for only two reasons: you turned YOLO on, or
nobody is there to answer.

| How the agent starts | Approvals and sandbox | Facade Framework's own tools | Questions and updates at the start | Agents it can reach |
| --- | --- | --- | --- | --- |
| YOLO off, whoever starts it | As you set up the CLI | Kimi Code may ask for approval | Left alone | Those of its own tree: the first agent and all that were started from it |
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

The [README](README.md) explains the rest of this design. Here, an unattended start means a start in the background
or by another agent, as shown in the third row.

## Start

Facade Framework starts `kimi` or the program named in your entry. If you choose a model, Facade Framework passes it
with `--model`. Facade Framework passes no effort, and choosing one is an error. Set it in Kimi Code's own settings. To
resume, Facade Framework passes `--session <id>`.

### 1. YOLO

| How the agent starts | What the launch gets |
| --- | --- |
| YOLO off, whoever starts it | Facade Framework adds no approval option. Kimi Code uses your permission settings and may approve tool calls automatically. |
| YOLO on, started in front of you | `--auto`. |
| YOLO on, in the background or by an agent | The same, plus `KIMI_CODE_TRUST_WORKSPACE=1` and `KIMI_CODE_NO_AUTO_UPDATE=1`. |

- **Sandbox.** No sandbox option is passed.
- **Questions at the start.** In a project that it does not trust yet, Kimi Code asks `Trust this project?`. For an
  unattended start with YOLO on, `KIMI_CODE_TRUST_WORKSPACE=1` skips the trust question for that run. It covers every
  MCP server of the project, yours included (SEC-3). Otherwise the question is yours.

  In a linked Git worktree, Kimi Code can ask you to trust the main repository even when the MCP configuration
  path shown in the prompt points into the linked worktree. Check which folder you are about to trust before
  you answer.
- **Updates.** For an unattended start with YOLO on, `KIMI_CODE_NO_AUTO_UPDATE=1` turns off automatic updates for that
  run.
- **What can still stop the first message.** On an unattended start with YOLO on, Kimi Code may still wait for you to
  sign in.
- **What Kimi Code still asks with YOLO on.** `--auto` lets Kimi Code approve tool calls automatically. In Plan mode,
  Kimi Code still waits for you to review the plan.

### 2. Approvals

With YOLO off, Kimi Code asks as you set it up, for example `Run this command?`. The card shows `Waiting for you` until
you or an agent that can reach this one answers in the terminal.

With YOLO off, Facade Framework does not pre-approve its own tools (START-20). Kimi Code may ask before using them.
It reads permissions from your settings, the project's settings and your organization's settings. Facade Framework
leaves these permissions unchanged.

### 3. MCP server

- **Where.** Kimi Code runs that use the same `.kimi-code/mcp.json` file and the same Facade home share the
  `facade_managed` entry. Kimi Code reads the file at the root of the checkout around the working folder. It reads the one in the working folder if there
  is no checkout, if the checkout contains your home folder or if the folder has sessions from before Kimi Code 2.9.0.
  Facade Framework adds the entry in the working folder. It also adds the entry at the checkout root unless the root is
  the working folder or the checkout contains your home folder. For MCP configuration, a linked worktree is
  a checkout of its own.
- **Who writes and removes it.** When a Kimi Code run uses Facade Framework's tools, Facade Framework adds the
  entry if it is missing. Kimi Code watches the file and applies changes to open conversations immediately. When
  the run ends, Facade Framework keeps the entry in any file that another Kimi Code run in the same Facade home
  might read. In the remaining files, it removes the entry only if it is unchanged. It preserves your other
  settings (START-39, START-69).

  When cleanup removes the entry, it deletes a file Facade Framework created or restores a pre-existing file byte
  for byte, provided the file is otherwise unchanged. This also works if the original file contained only `{}` and
  a newline. If another program reformats the file, cleanup may change the formatting or delete the file if only
  Facade Framework's entry remains.
- **Credential.** The `facade_managed` entry contains neither an agent ID nor a run credential. The run's credential
  travels in the environment variable `FACADE_RUN_TOKEN`, which the shared launcher reads. A Kimi Code you start
  yourself in that folder gets no tools from this entry without the variable (SEC-43). If Kimi Code tries to start the
  server without `FACADE_RUN_TOKEN`, it shows `MCP server "facade_managed" failed: …` in the conversation.
- **When the tools connect.** After the first message of a conversation. Kimi Code waits up to eight seconds for them
  (`KIMI_MCP_STARTUP_WAIT_MS=8000`). `/mcp` in Kimi Code shows their state.
- **Instructions.** The model reads the description of each tool, but not the server's instructions
  ([MCP](../spec/interfaces/mcp.md)).
- **A `facade` server of your own.** Kimi Code loads both servers, so the model can see two sets of tools. If your
  `facade-mcp` relay connects without the run credential, Facade Framework treats it as a Guest. Facade Framework does
  not look for yours and gives no warning (START-18).
- **When there are no tools.** If `facade-mcp` is missing or Facade Framework cannot add its entry, the run
  starts without Facade Framework's tools. A launch note explains why (START-18). For example, a file may contain
  a conflicting `facade_managed` entry, more than one top-level `mcpServers` key or repeated server names.
  Facade Framework also skips a file if the file or a folder on its path is a symbolic link.

  Facade Framework updates the file in the working folder first. If it then finds a conflict at the checkout root,
  it leaves the root file unchanged. The run starts without tools, but the entry in the working folder remains.
  The daemon keeps track of that file for cleanup when the last Kimi Code run that might read it ends.

### 4. Session ID

Kimi Code reports the command that resumes its session in the terminal, with OSC 7577, the public
[Program Resume Protocol](https://www.superlogical.com/rex/docs/build/program-resume). Each run gets a token of its own
in `OSC7577_TOKEN`, and only a report signed with it counts. Facade Framework reads the ID from the command and never
runs it (START-16).

The ID is `session_` plus a lowercase UUID. For a new conversation, Kimi Code reports the ID after the first message. A
resumed agent already has a session ID. Facade Framework also reads Kimi Code's saved sessions for the resume list. They
are in `~/.kimi-code/sessions/` by default. If `KIMI_CODE_HOME` is set to a nonempty path, they are in its `sessions/`
subfolder.

## Typing

### 5. Delivery

For direct typing with Enter, Facade Framework waits at least 300 ms after the paste reaches the terminal before
pressing Enter. Otherwise the general rules in [Messaging](../spec/messaging.md) apply. In shell mode, where the input
box shows `! shell mode` in its edge, a message waits.

`KIMI_CODE_EXPERIMENTAL_PROMPT_PREDICTION=0` turns off Kimi Code's prompt suggestions in the input box.

## Reading the screen

### 6. State, dialogs and the card

Kimi Code reports its state itself. `PI_PROGRAM_STATUS=1` turns these reports on (OSC 7501). A dialog counts at any
time.

| On screen | Read as |
| --- | --- |
| Nothing, or only a spinner with its words, such as `Preparing Kimi Code…` or `Restoring session…` | Still starting |
| Numbered answers over `↑/↓ select`, as under `Run this command?` | Waiting for approval |
| The list of saved sessions | Waiting for an answer |
| `! shell mode` in the edge of the input box | A dialog is up; a message waits |

### 7. Refinements

- **Always in full-screen mode.** `KIMI_CODE_TUI_FULL_SCREEN=1` starts Kimi Code in full-screen mode, even if you chose
  the regular one. The patterns for its screens and the recordings are for that mode.

## Outside the seven

None.

## Known limits

- **The session on the card.** After `/new`, the card may show the previous session until Kimi Code reports the new
  ID after the first message. If Facade Framework cannot save the ID, it logs a warning and keeps the previous ID.
  A later report can update it. If the daemon cannot save the sender's process ID or timestamp, it stops processing
  OSC 7577 reports for that run. On Windows, Kimi Code sends no OSC 7577 report if it cannot find a Kimi Code
  executable it trusts. If the card shows the wrong session, select the saved session from the resume list.
- **Another project.** If you resume a session from another folder, Kimi Code can read that folder's file and have no
  Facade Framework tools.
- **An entry left at the checkout root.** If you start Kimi Code in a subfolder, Facade Framework may add
  `facade_managed` both there and at the checkout root. The daemon keeps those paths only in memory. If the
  checkout's `.git` file or folder is already missing when a new daemon takes over, the new daemon may be unable
  to identify the original root. Cleanup can then leave `facade_managed` in `.kimi-code/mcp.json` at that root.
  A later Kimi Code session without the run credential may show `MCP server "facade_managed" failed`.

  Wait until all managed Kimi Code runs in that checkout have ended. Open `.kimi-code/mcp.json` at the original
  root. Find `facade_managed` under `mcpServers` and check the value of `FACADE_HOME` under `env`. If it matches
  the Facade home you used for that run and you recognize the entry as Facade Framework's, remove only that entry.
  If you are unsure, leave it in place.
- **The shared file.** See “Known limits of shared project entries” in [Startup](../spec/startup.md#not-done).
- **Run tokens and MCP servers.** Local servers that Kimi Code starts inherit `FACADE_RUN_TOKEN` when it is set. An HTTP
  or SSE server can receive the token if its `bearerTokenEnvVar` setting names that variable. See
  [Security](../spec/security.md#not-done).

## Rules

No rule covers only Kimi Code. Rules that several CLIs share: START-16, START-18, START-20, START-39 and START-69 in
[Startup](../spec/startup.md), SEC-2, SEC-3, SEC-21, SEC-42 and SEC-43 in [Security](../spec/security.md), and MSG-28
and MSG-59 in [Messaging](../spec/messaging.md).

## Recordings and tests

The recordings are in `framework/crates/drivers/src/kimi/cases/`. After changing them, run the driver tests
and the kernel's message and startup replays from `framework/`.

```sh
scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers
scripts/test-all.sh target/kimi-replays.log -- --locked -p facade-kernel --test runtime -- every_recording_gives_its_right_values start_42_the_prompt_waits_for_the_input_box_in_recorded_starts
```
