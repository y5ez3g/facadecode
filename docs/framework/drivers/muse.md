# Muse Code

This page describes how Facade Framework starts Muse Code, sends it messages and reads its screen.

Read this page before you change `framework/crates/drivers/src/muse/`. What holds for every CLI is not repeated here:
the start sequence is in [Startup](../spec/startup.md), sending in [Messaging](../spec/messaging.md), and the run
credential in [Security](../spec/security.md). Recordings come from Muse Code 1.4.28 and 1.5.5, and real sessions of
2026-12-29.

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

The command is `muse`, or the program that your entry names. Facade Framework adds
`-c mcpServers.facade_managed=<entry>`, one `-c hooks=<merged hooks>`, your `--model` and, for a chosen effort,
`--effort <effort>`. To resume, it gives `resume <id>` as the first words.

### 1. YOLO

| How the agent starts | What the launch gets |
| --- | --- |
| YOLO off, whoever starts it | Nothing added. Muse Code asks as you set it up. |
| YOLO on, started in front of you | `--disable-approval --disable-sandbox`. |
| YOLO on, in the background or by an agent | The same, plus `--trust-workspace`, `MUSE_NO_AUTO_UPDATE=1` and `MUSE_LAUNCHER_INSTALL=0`. |

- **Questions at the start.** For an unattended start with YOLO on, `--trust-workspace` trusts the folder for the run. A
  person-started run keeps your setting.
- **Updates.** `MUSE_NO_AUTO_UPDATE=1` and `MUSE_LAUNCHER_INSTALL=0` are set for an unattended start with YOLO on. A
  person-started run keeps your setting.
- **What can still stop the first message.** No question that we know of. If Muse Code needs a sign-in, it waits for
  you.

### 2. Approvals

With YOLO off, Muse Code asks in its own way. The card shows `Waiting for you` until you or an agent that can reach this
one answers in the terminal.

Facade Framework's own tools are never asked about: a `PermissionRequest` hook approves calls to the `facade_managed`
server's tools by their full names, on every run, YOLO on or off. The hook is configured in the same merged `-c hooks=`
argument as the session hook, after your own hooks.

### 3. MCP server

- **Where.** With `-c mcpServers.facade_managed=<entry>`, always under that name.
- **Who writes and removes it.** Nothing is written to disk for the server. The entry lives only in this run's command
  line and goes with the run.
- **Credential.** The entry's command is this run's relay program with the run's credential as its argument, `mode` is
  `optional`, and its `env` holds `FACADE_HOME` as a whole reference to the run's own variable, which Muse Code expands
  at launch.
- **Instructions.** From Muse Code 1.4.28 on, the model reads all of the server's instructions. Before, it read none.
- **A `facade` server of your own.** Muse Code loads both servers, so the model can see two sets of tools. With YOLO
  off, it asks before it uses yours. Yours acts as this agent where `MUSE_SESSION_ID` names the run's session, and as a
  guest otherwise. Facade Framework does not look for yours and gives no warning (START-18). Beside a project
  `.mcp.json` that it cannot load, Muse Code does not start at all.
- **When there are no tools.** If `facade-mcp` is missing, the run starts without Facade Framework's tools, and a launch
  note says why (START-18).

### 4. Session ID

A `SessionStart` hook, merged with your own `-c hooks` in one argument, runs
`facade hook session-start <session file> --cli muse --home <home>` and writes down the conversation Muse Code reports,
where the input names this run's own session. The ID is a UUID. To resume, Facade Framework passes `resume <id>`. Facade
Framework also reads Muse Code's saved sessions for the resume list.

## Typing

### 5. Delivery

After text typed directly, Facade Framework waits at least 220 ms before Enter. Otherwise the general rules in
[Messaging](../spec/messaging.md) apply, except on Windows. There, Facade Framework waits at least 1 ms per UTF-16 code
unit from the start of typing before pressing Enter. It sends ordinary text as UTF-8, characters above U+FFFF as
key-down records and line breaks as Shift+Enter. If the trailing whitespace includes a line break, Facade Framework
removes all of that whitespace before adding the usual space after the last visible character. In shell mode, where a
line begins with `!`, a message waits.

## Reading the screen

### 6. State, dialogs and the card

Muse Code reports its state itself. Until its first report, the screen is read. A dialog counts at any time.

| On screen | Read as |
| --- | --- |
| `Log in with browser` or `Set an API key` | Waiting for sign-in |
| `Do you trust this workspace?` | Waiting for approval |
| The working line over the input frame, with the time and `esc to interrupt` | Working |
| The header, a finished answer or the end of an earlier conversation over the input frame | Idle |
| A selected choice such as `⟩ 1. A` with `Enter to select` below it | Waiting for your choice; a message waits |
| A line of keys such as `↑↓ move` at the bottom | A dialog is up; a message waits |

### 7. Refinements

- **An answer that ends with a question.** Muse Code sends the same report for a question you need to answer and a
  question at the end of a reply. Facade Framework holds messages as soon as that report arrives. Facade
  Framework recognizes that the turn has ended only when Muse Code redraws the prompt and both borders of its
  idle input box in a single frame that began after the report. Messages still wait while a choice box is
  open (MSG-30, MSG-48). The footer can appear later.

## Outside the seven

| Still done | Why it stays | When it can go |
| --- | --- | --- |
| A relay without the run's credential acts as this agent only if Muse Code started it directly and `MUSE_SESSION_ID` in its environment names the run's session (SEC-25) | A `facade` server that you set up yourself starts such a relay. Without the check, its calls would count as a guest's. | Stays |
| Hooks of an older installation for guests are left out of the run's hooks; your settings file stays as it is | Muse Code would run them in this run, and they would take its session for a guest's | When no settings file can still hold them |
| Questions of a run that version 0.1.0 or 0.1.1 started are still answered | Its approval hook names its server another way | When such a run can no longer be resumed |
| On Windows, the program behind the installer's batch file is found (START-21) | A batch file cannot pass the run's settings | Stays |

## Known limits

- **The effort you choose** for an agent becomes Muse Code's default for your own later sessions. Muse Code saves what
  `--effort` names, and Facade Framework does not undo it.
- **A reply that ends with a question.** If Muse Code leaves the old input box on screen or redraws only part
  of it, messages can remain queued until Muse Code redraws the prompt and both borders together in a single
  frame or withdraws the reported question.

## Rules

The rule that covers only Muse Code:

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| START-29 | WHEN Muse Code starts, THE wiring MUST give an optional server by `-c` under the name `facade_managed` and its hooks in one `-c hooks=`. | `framework/crates/drivers/src/muse/launch.rs` `tools()`, `framework/crates/drivers/src/muse/launch.rs` `server()` | `framework/crates/drivers/src/muse/launch.rs` `muse_code_gets_an_optional_server_for_the_run_and_hooks_with_its_environment`, `a_facade_server_of_the_person_s_own_withholds_no_tools`, `start_29_only_whole_groups_of_old_muse_hooks_are_removed` | implemented |

Facts that the table does not state:

- **START-29** The server is optional because Muse Code fails the entire session if a required server fails to start.

Rules that several CLIs share: START-5, START-17, START-18, START-20, START-21 and START-67 in
[Startup](../spec/startup.md), SEC-2, SEC-3 and SEC-21 in [Security](../spec/security.md) and MSG-48 in
[Messaging](../spec/messaging.md).

## Recordings and tests

The recordings are in `framework/crates/drivers/src/muse/cases/`. After a change there, run in `framework/`:
`scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers`.
