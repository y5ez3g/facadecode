# OpenCode

This page describes how Facade Framework starts OpenCode, sends it messages and reads its screen.

Read this page before you change `framework/crates/drivers/src/opencode/`. What holds for every CLI is not repeated
here: the start sequence is in [Startup](../spec/startup.md), sending in [Messaging](../spec/messaging.md), and the run
credential in [Security](../spec/security.md). Recordings come from OpenCode 2.5.1, with input screens also at 2.1.4.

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

The command is `opencode`, or the program that your entry names. Facade Framework passes neither a model nor an effort:
setting either in the entry is an error. Configure them in OpenCode's own configuration instead.

### 1. YOLO

| How the agent starts | What the launch gets |
| --- | --- |
| YOLO off, whoever starts it | Nothing added. OpenCode asks for approvals as you set it up, and updates itself. |
| YOLO on, started in front of you | `--auto`, which turns OpenCode's tool approvals off for this run. |
| YOLO on, in the background or by an agent | The same, plus updates off. |

- **Sandbox.** No sandbox option is passed; `--auto` covers approvals only.
- **Questions at the start.** None is answered: OpenCode shows no folder-trust question at the start.
- **Updates.** With YOLO on and nobody there, `OPENCODE_DISABLE_AUTOUPDATE=1` is set for the run.
- **What can still stop the first message.** No question that we know of. If OpenCode needs a sign-in, it waits for you.

### 2. Approvals

With YOLO off, OpenCode asks before sensitive actions, under `Permission required`. The card shows `Waiting for you`
until you or an agent that can reach this one answers in the terminal.

Facade Framework's own tools are never asked about: the run's inline configuration carries an allow rule for `facade_*`,
placed after your own permission rules, with YOLO on or off.

### 3. MCP server

- **Where.** OpenCode's own inline configuration, the variable `OPENCODE_CONFIG_CONTENT` — not a file. Facade Framework
  puts its `facade` server into that configuration's `mcp` servers, and its `facade_*` rule after your rules; OpenCode
  reads your other servers and permissions as usual. The session plugin goes beside your plugins the same way, in
  `OPENCODE_CLI_CONFIG_CONTENT`. OpenCode is started with `--standalone`, so it serves this run itself.
- **Who writes and removes it.** Nothing is written into your projects or OpenCode's configuration files, and nothing is
  saved in the run's folder for the server entry. The kernel records the value the variable had before the run and gives
  it back to a child launch, so an agent this run starts gets your configuration alone (START-57).
- **Credential.** The server entry holds no credential. OpenCode starts its servers with its own environment, so the
  server finds the run credential in `FACADE_RUN_TOKEN` there.
- **Instructions.** The model reads the server's instructions.
- **A `facade` server of your own.** The run's server takes the place of a `facade` server in your inline configuration.
  It does not stand beside it.
- **When there are no tools.** If `facade-mcp` is missing, the run starts without Facade Framework's tools, and a launch
  note says why (START-18). The same holds if your `OPENCODE_CONFIG_CONTENT` is not a JSON object that Facade Framework
  can read.

### 4. Session ID

A plugin of the run's, loaded through `OPENCODE_CLI_CONFIG_CONTENT`, writes down which conversation the agent is in. A
canonical ID is `ses_` plus 1 to 64 letters or digits. Facade Framework resumes with `--session <id>`; it does not pick
a new OpenCode session, so a resume without a recorded ID is refused ([LIFE-24](../spec/lifecycle.md)).

OpenCode keeps its sessions in a SQLite database: the file `OPENCODE_DB` names, or `opencode.db` in its data folder
(`XDG_DATA_HOME`, else `~/.local/share`). The resume list reads them there.

## Typing

### 5. Delivery

The general rules in [Messaging](../spec/messaging.md) apply, with one difference: on Windows, a message that ends in a
line break loses the spaces and line breaks at its end. In shell mode, where the box shows `shell` or
`esc exit shell mode`, a message waits.

## Reading the screen

### 6. State, dialogs and the card

OpenCode reports its state itself. Its input box is drawn with `┃` bars. The reader also recognizes:

| On screen | Read as |
| --- | --- |
| A `┃ △ Permission required` panel with `Allow once`, `Always allow`, `Reject` | Waiting for approval |
| `┃ shell …` in the box line, or `╹▀… esc exit shell mode` | Shell mode; a message waits |
| `view all integrations ctrl+a` / `connect an integration ctrl+a` at the box | A dialog of OpenCode's own is up; a message waits |

### 7. Refinements

- **A failed turn reads as an error.** OpenCode reports a turn whose model call failed as a turn that ended. When the
  error it draws over the input box, ending at that turn's summary line, is found, the agent reads as Error with the
  error's words, instead of idle. Without this, the card would show a failed turn as finished work.

## Outside the seven

| Still done | Why it stays | When it can go |
| --- | --- | --- |
| A relay without the run's credential acts as this agent only if a second process of OpenCode's program started it and each call names the run's session (SEC-25) | A `facade` server that you set up yourself starts such a relay. Without the check, its calls would count as a guest's. | Stays |
| `opencode` is also looked for in `~/.opencode/bin` | The installer can put it there without adding the folder to `PATH` | When the installer adds the folder to `PATH` |

## Known limits

- **An error drawn another way.** The words of a failed turn are read from the layout that OpenCode draws. Drawn another
  way, the turn reads as ended, not as failed.
- **OpenCode 1.x is not supported.** Facade Framework needs OpenCode 2.x and does not check the version. OpenCode 1.x
  starts, but Facade Framework was never tested with it, so its state and message delivery can be wrong.
- **After an upgrade from 0.1.0 or 0.1.1.** If you leave an OpenCode agent running during the upgrade, it does not pass
  your `OPENCODE_CONFIG_CONTENT` value to any OpenCode agent it starts afterward. The new agent does not inherit the MCP
  servers or permission rules you set in that variable. To avoid this, stop the old agent and resume it from a terminal
  where the variable is set, or start the new agent from there.

## Rules

The rule that covers only OpenCode:

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| START-31 | WHEN OpenCode starts, THE wiring MUST put the server and a `facade_*` allow rule after the person's rules into `OPENCODE_CONFIG_CONTENT` and its session plugin into `OPENCODE_CLI_CONFIG_CONTENT`, and THE daemon MUST record the replaced value for launches that inherit the run's environment. | `framework/crates/drivers/src/opencode/launch.rs` `wiring()`, `framework/crates/drivers/src/opencode/launch.rs` `plugin()`, `framework/crates/kernel/src/interface/environment.rs` `apply()` | `framework/crates/drivers/src/opencode/launch.rs` `opencode_gets_the_server_in_the_person_s_own_inline_configuration_after_their_rules`, `opencode_child_launch_restores_the_original_inline_configuration` | implemented |

Rules that several CLIs share: START-18, START-20 and START-57 in [Startup](../spec/startup.md), SEC-2, SEC-3 and SEC-21
in [Security](../spec/security.md) and LIFE-24 in [Lifecycle](../spec/lifecycle.md).

## Recordings and tests

The recordings are in `framework/crates/drivers/src/opencode/cases/`. After a change there, run in `framework/`:
`scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers`.
