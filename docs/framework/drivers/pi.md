# Pi

This page describes how Facade Framework starts Pi, sends it messages and reads its screen.

Read this page before you change `framework/crates/drivers/src/pi/`. What holds for every CLI is not repeated here: the
start sequence is in [Startup](../spec/startup.md), sending in [Messaging](../spec/messaging.md), and the run credential
in [Security](../spec/security.md). Recordings come from Pi 1.4.0 and 1.10.0, and real sessions of 2026-12-29.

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

The command is `pi`, or the program that your entry names. Facade Framework passes `-e <run folder>/facade-pi.mjs` and
`-e <run folder>/facade-session.mjs`, your `--model` and, for a chosen effort, `--thinking <effort>`. To resume, it
passes `--session <id>`.

### 1. YOLO

| How the agent starts | What the launch gets |
| --- | --- |
| YOLO off, whoever starts it | Nothing added. |
| YOLO on, started in front of you | Nothing added for Pi's own work; Pi has no approval or sandbox switch to turn off. |
| YOLO on, in the background or by an agent | `--approve` (trusts the workspace for this run) and `PI_SKIP_VERSION_CHECK=1`. |

- **Sandbox.** Pi has no sandbox or approval switch for Facade Framework to pass. YOLO still limits which agents the
  run's tools can reach, as the design table above says.
- **Questions at the start.** For an unattended start with YOLO on, `--approve` trusts the workspace for this run. A
  person-started run keeps your setting.
- **Updates.** `PI_SKIP_VERSION_CHECK=1` is set for an unattended start with YOLO on, so no version check holds up the
  first message.
- **What can still stop the first message.** No question that we know of. If Pi needs a sign-in, it waits for you.

### 2. Approvals

Pi asks for nothing, so there is nothing to allow in advance (START-20).

### 3. MCP server

- **Where.** In an extension Pi loads at its start, which registers the server with Pi's own `registerMcpServer` under
  the name `facade`, with deferred exposure: its tools load on demand, not all at the start.
- **Who writes and removes it.** Both extensions are files in the run's private folder, written for this run and gone
  when the run's folder goes. Nothing is written in your project or Pi's own folders.
- **Credential.** The entry's command is this run's relay program with the run's credential as its argument,
  `FACADE_HOME` in its `env`, and a timeout longer than any tool call's limit.
- **Instructions.** The model reads only the first line of the server's instructions, which is the rule for replying.
- **A `facade` server of your own.** Pi's own MCP files come before the run's server. A `facade` server there takes the
  run's place, and a `facade-mcp` there acts as this agent (START-32). Facade Framework does not look for yours and
  gives no warning (START-18).
- **When there are no tools.** If `facade-mcp` is missing, the run starts without Facade Framework's tools, and a launch
  note says why (START-18).

### 4. Session ID

The session extension listens for Pi's `session_start` event, which fires at its start, a new session, a resume and a
fork, and writes the session's ID and the file Pi saves it in to the run's session file, once the session has a message.
A session Pi cannot name is no session. The ID is a UUID. To resume, Facade Framework passes `--session <id>`. Facade
Framework also reads Pi's saved sessions for the resume list.

## Typing

### 5. Delivery

The general rules in [Messaging](../spec/messaging.md) apply. In shell mode, where a line of dashes has `!` between
them, a message waits.

## Reading the screen

### 6. State, dialogs and the card

Pi reports its state itself. The reader also recognizes:

| On screen | Read as |
| --- | --- |
| A question between two lines of dashes, or `No matching models` | A question (`Waiting for you`) |
| A line of keys such as `enter to select · escape/ctrl+c to cancel` | A dialog is up; a message waits |
| A line of dashes with `!` between them | Shell mode; a message waits |
| `… not found. Downloading...` | Still starting |

### 7. Refinements

- **Starting, not idle.** Pi downloads the tools it misses as it starts. Its input box shows and Pi reports idle
  meanwhile, but Enter only puts the line back into the box. Until the download ends, the agent reads as starting
  (MSG-28).

## Outside the seven

| Still done | Why it stays | When it can go |
| --- | --- | --- |
| A relay without the run's credential acts as this agent only if Pi started it directly (SEC-25) | A `facade` server that you set up yourself starts such a relay. Without the check, its calls would count as a guest's. | Stays |
| On Windows, the program behind the installer's `pi.cmd` is found (START-21) | The kernel starts programs directly, without a batch file between | Stays |

## Known limits

- **`--model=x` in Pi.** Pi takes a value only after a space. For `--model=x` or `--thinking=high` in a launch's words,
  Facade Framework leaves out the entry's `model` or `effort`, and Pi then uses its own default.

## Rules

The rule that covers only Pi:

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| START-32 | WHEN Pi starts, THE wiring MUST give a run extension that registers the server with deferred exposure, and one that reports the session. | `framework/crates/drivers/src/pi/launch.rs` `tools_extension()`, `framework/crates/drivers/src/pi/launch.rs` `report_extension()` | `framework/crates/drivers/src/pi/launch.rs` `pi_gets_an_extension_of_the_run_that_registers_the_server`, `framework/crates/drivers/src/pi/launch.rs` `pi_reports_its_session_through_an_extension_of_the_run` | implemented |

Facts that the table does not state:

- **START-32** Pi gives its MCP files priority over extensions for servers with the same name. If one of them defines
  `facade`, Pi uses that server instead of the run's. A `facade-mcp` there acts as this agent (SEC-25). Any other
  program there leaves the run without Facade's tools. Pi also refuses a second registration of `facade` by an
  extension.

Rules that several CLIs share: START-18, START-20 and START-21 in [Startup](../spec/startup.md), SEC-3 and SEC-21 in
[Security](../spec/security.md) and MSG-28 in [Messaging](../spec/messaging.md).

## Recordings and tests

The recordings are in `framework/crates/drivers/src/pi/cases/`. After a change there, run in `framework/`:
`scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers`.
