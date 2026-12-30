# Devin

This page describes how Facade Framework starts Devin, sends it messages and reads its screen.

Read this page before you change `framework/crates/drivers/src/devin/`. What holds for every CLI is not repeated here:
the start sequence is in [Startup](../spec/startup.md), sending in [Messaging](../spec/messaging.md), and the run
credential in [Security](../spec/security.md). Recordings come from Devin 3000.15.14, 3000.17.16 and 3000.18.13.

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

The command is `devin`, or the program that your entry names, with `--config` naming a run copy of your Devin settings,
`--process-model in-process`, and your `--model`. Devin takes no effort; choosing one is an error. To resume, Facade
Framework passes `--resume <id>`.

### 1. YOLO

| How the agent starts | What the launch gets |
| --- | --- |
| YOLO off, whoever starts it | Nothing added. Devin asks as you set it up. |
| YOLO on, started in front of you | `--permission-mode dangerous`. |
| YOLO on, in the background or by an agent | The same, plus `--respect-workspace-trust=false`, and `auto_update: false` in the run's settings copy. |

- **Sandbox.** With YOLO on, Facade Framework sets `DEVIN_SANDBOX` to false for that run if it has a nonempty value,
  turning off Devin's sandbox. The driver leaves empty values alone. A sandbox your employer requires cannot be turned
  off this way.
- **Questions at the start.** For an unattended start with YOLO on, `--respect-workspace-trust=false` skips the
  workspace trust question for the run. A person-started run keeps your setting.
- **Updates.** The run's settings copy carries `auto_update: false` for an unattended start, so no update prompt holds
  up the first message. Your own settings file is not changed.
- **What can still stop the first message.** The theme question: when the theme in your Devin settings does not match
  the terminal, Devin asks whether to switch. Facade Framework does not answer it, whoever starts the run; the agent
  shows `Waiting for you` until someone answers in Devin's terminal.

### 2. Approvals

With YOLO off, Devin asks as you set it up. The card shows `Waiting for you` until you or an agent that can reach this
one answers in the terminal.

Facade Framework's own tools are never asked about: the settings copy's `permissions.allow` carries `mcp__facade__*`.
Your own settings file is not changed.

### 3. MCP server

- **Where.** In `.devin/mcp_config.local.json` in the working folder, as the shared `facade` entry every run in the
  folder shares; Devin runs the local agent in its own process (`--process-model in-process`).
- **Who writes and removes it.** When a Devin run needs Facade Framework's tools, Facade Framework adds the
  `facade` entry if it is missing. It removes the unchanged entry when the last Devin run in the folder ends.
  If this version added the entry and the file is otherwise unchanged, Facade Framework restores a pre-existing
  file byte for byte or deletes a file it created.

  If Facade Framework creates the file and you add a setting to it while Devin is running, cleanup keeps your
  setting and removes the `facade` entry if it is unchanged. An empty `mcpServers` object (`"mcpServers": {}`)
  may remain.

  Some earlier builds used the same format when creating a file and when adding the entry to a file containing
  only `{}` and a newline. If cleanup cannot tell which happened, it keeps `.devin/mcp_config.local.json` with just
  `{}` and a newline.
- **Credential.** The file holds no agent identity and no credential. The run's credential travels in the environment
  variable `FACADE_RUN_TOKEN`, which the shared launcher reads; the launcher is this installation's relay program with
  `FACADE_HOME` in its `env`. A Devin you start yourself in that folder gets no tools from this entry without the
  variable.
- **Instructions.** How much of the server's instructions Devin's model reads was never measured.
- **A `facade` server of your own.** Devin gives the run's server priority if Facade Framework can add or reuse its
  entry in the project's file. Another `facade` entry in that file leaves the run without tools, and a launch note says
  why. An entry in `.devin/config.local.json` at the repository root still comes before the run's.
- **When there are no tools.** If `facade-mcp` is missing, the run starts without Facade Framework's tools, and a launch
  note says why (START-18). The same holds if your Devin settings cannot be read or the entry in the project's file
  cannot be added.

### 4. Session ID

The settings copy carries a `SessionStart` hook that runs
`facade hook session-start <session file> --cli devin --home <home>` and writes down the conversation Devin reports. The
ID is the UUID Devin reports, or the short ID Devin shows when it reports one. After the first message in a
conversation, Devin also reports the session's resume command to the terminal (OSC 7577). Facade Framework can read the
session ID from that command even if it cannot add the `SessionStart` hook to Devin's settings (START-16). To resume,
Facade Framework passes `--resume <id>`. Facade Framework also reads Devin's saved sessions for the resume list.

## Typing

### 5. Delivery

The general rules in [Messaging](../spec/messaging.md) apply. In Bash mode, where the composer's edge shows
`(bash mode)`, a message waits.

## Reading the screen

### 6. State, dialogs and the card

Devin reports its state itself. Until its first report, the screen is read. A dialog counts at any time.

| On screen | Read as |
| --- | --- |
| `Log in to Devin` or `How would you like to log in?` | Waiting for sign-in |
| `Do you trust the authors of this directory?` | Waiting for approval |
| A line that ends with `(esc twice to interrupt)` | Working |
| A menu over `↑↓ select · ↵ confirm` | A dialog is up; a message waits |
| None of these, with the input box there | Idle |

### 7. Refinements

None.

## Outside the seven

| Still done | Why it stays | When it can go |
| --- | --- | --- |
| A relay without the run's credential acts as this agent only if Devin's MCP host, a second process of the same program, started it (SEC-25) | A `facade` server that you set up yourself starts such a relay. Without the check, its calls would count as a guest's. | Stays |
| A shared entry that version 0.1.0 or 0.1.1 wrote is still recognized | A run that one of them started can still be going, and its entry must go when it ends | When such a run can no longer be resumed |

## Known limits

- **The theme question.** Nobody answers it for you, not even on an unattended start with YOLO on.
- **A sandbox that your company requires** stays on with YOLO on, and commands can fail in it.
- **The shared file.** See “Known limits of shared project entries” in [Startup](../spec/startup.md#not-done).

## Rules

The rule that covers only Devin:

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| START-38 | WHEN Devin starts, THE wiring MUST pass `--config` with a run copy of the person's settings that allows `mcp__facade__*` and adds the `SessionStart` hook, and MUST leave `XDG_CONFIG_HOME` and `APPDATA` as they are. | `framework/crates/drivers/src/devin/launch.rs` `prepare()`, `settings_file()` | `framework/crates/drivers/src/devin/launch.rs` `runs_share_a_project_entry_without_the_run_s_identity`, `framework/tests/tests/providers.rs` `devin_starts_takes_messages_and_resumes_its_session` | implemented |

Rules that several CLIs share: START-18, START-20 and START-39 in [Startup](../spec/startup.md) and SEC-2, SEC-3,
SEC-21, SEC-42 and SEC-43 in [Security](../spec/security.md).

## Recordings and tests

The recordings are in `framework/crates/drivers/src/devin/cases/`. After a change there, run in `framework/`:
`scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers`.
