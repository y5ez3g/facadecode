# Oh My Pi

This page describes how Facade Framework starts Oh My Pi, sends it messages and reads its screen.

Read this page before you change `framework/crates/drivers/src/omp/`. What holds for every CLI is not repeated here: the
start sequence is in [Startup](../spec/startup.md), sending in [Messaging](../spec/messaging.md), and the run credential
in [Security](../spec/security.md). Recordings come from Oh My Pi 19.2.1 and 19.6.0, and real sessions of 2026-12-29.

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

The command is `omp`, or the program that your entry names. Facade Framework passes `--allow-home`,
`--plugin-dir <run folder>/omp-facade`, `--config <run folder>/omp-settings.yaml`, the run's settings overlay, after any
`--config` of your own, `--extension <run folder>/facade-omp.mjs`, your `--model` and, for a chosen effort,
`--thinking <effort>`. To resume, it passes `--session <id>`.

### 1. YOLO

| How the agent starts | What the launch gets |
| --- | --- |
| YOLO off, whoever starts it | Nothing added for approvals. |
| YOLO on, started in front of you | `--approval-mode yolo`. |
| YOLO on, in the background or by an agent | The same, and the overlay also turns its three update settings off. |

- **Sandbox.** Facade Framework passes no sandbox option for Oh My Pi; its approval mode is the switch it has.
- **Updates.** For an unattended start with YOLO on, the overlay sets its startup update check, auto-update and
  marketplace auto-update off for the run. A person-started run keeps your settings.
- **What can still stop the first message.** No question that we know of. If Oh My Pi needs a sign-in, it waits for you.

### 2. Approvals

When YOLO is off, Facade Framework omits `--approval-mode`, so Oh My Pi uses your configured mode. Its own default asks
for nothing.

Facade Framework's own tools are allowed one by one in the overlay: `tools.approval` carries an `allow` entry for each
of the `facade` server's tools, named as Oh My Pi names them. Your own `--config` overlays keep their order and come
before the run's.

### 3. MCP server

- **Where.** In the plugin in the run's folder, in its `.mcp.json`, under the name `facade`. The plugin's manifest names
  it `facade-managed`, so its server is the run's alone.
- **Who writes and removes it.** The plugin, the session extension and the settings overlay are files in the run's
  private folder, written for this run and gone when the run's folder goes. Nothing is written in your project or your
  Oh My Pi settings.
- **Credential.** The entry's command is this run's relay program with the run's credential as its argument,
  `FACADE_HOME` in its `env`, and a timeout longer than any tool call's limit. The overlay sets `mcp.shared=false` and
  `mcp.idleStopMinutes=0`, so the relay belongs to this run's process and is not stopped while idle. Your own
  `disabledExtensions` list is kept.
- **Instructions.** The model reads the server's instructions.
- **A `facade` server of your own.** Oh My Pi loads both servers, so the model sees two sets of tools. Yours also acts
  as this agent if Oh My Pi starts its relay directly (SEC-25). Facade Framework does not look for yours and gives no
  warning (START-18).
- **When there are no tools.** If `facade-mcp` is missing, the run starts without Facade Framework's tools, and a launch
  note says why (START-18).

### 4. Session ID

The session extension listens for Oh My Pi's `session_start`, `session_switch` and `session_branch` events and, where
the terminal is shown, writes the session's ID and the file Oh My Pi saves it in to the run's session file, whole, by a
rename. The ID is a UUID. To resume, Facade Framework passes `--session <id>`. Facade Framework also reads Oh My Pi's
saved sessions for the resume list.

## Typing

### 5. Delivery

The general rules in [Messaging](../spec/messaging.md) apply. On Windows, the text goes in as key records. The run's
settings make a long paste an attachment at once (`paste.largeMenuThreshold` is 0), so Oh My Pi's menu for large pastes
does not hold up a message. In shell mode, and while a shell command runs, a message waits.

## Reading the screen

### 6. State, dialogs and the card

Oh My Pi reports its state itself once `terminal.programStatus` is on, and the run's settings turn it on. The reader
also recognizes:

| On screen | Read as |
| --- | --- |
| A dialog's line of keys, in each of Oh My Pi's symbol sets | A dialog is up; a message waits |
| Input that begins with `!` | Shell mode; a message waits |
| A line of dashes with `running…` | A shell command is running; a message waits |

### 7. Refinements

- **No notice about the run's own server.** Oh My Pi announces each server it connects. The session extension takes the
  run's own out of that notice, so the conversation opens as it does without Facade Framework. A failed connection still
  shows.

## Outside the seven

| Still done | Why it stays | When it can go |
| --- | --- | --- |
| A relay without the run's credential acts as this agent only if Oh My Pi started it directly (SEC-25) | A `facade` server that you set up yourself starts such a relay. Without the check, its calls would count as a guest's. | Stays |

## Known limits

- **Two sets of tools.** If you set up a `facade` server of your own, the model sees both sets, with the same names.
- **Oh My Pi's MCP cache lock.** Processes that share an Oh My Pi state folder use the same MCP cache even with
  `mcp.shared=false`. If another process holds the cache's write lock when Oh My Pi 19.2.1 loads the run's server, Oh My
  Pi may report `database is locked` and leave the run without Facade Framework's tools.
- **Oh My Pi's `/reload`.** In Oh My Pi 19.1.1, `/reload` stops the run's `facade-mcp`. Oh My Pi still lists the server
  as connected and idle. It restarts the server only when the model next calls a Facade Framework tool or the person
  runs `/mcp reconnect facade-managed:facade`. The CLI continues to respond and the agent still receives messages.

## Rules

The rule that covers only Oh My Pi:

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| START-33 | WHEN Oh My Pi starts, THE wiring MUST give a run plugin, a settings overlay that allows each Facade tool and sets `mcp.shared=false`, `mcp.idleStopMinutes=0` and `terminal.programStatus=true`, and an extension that reports the session. THE extension MUST NOT report the agent's state, which Oh My Pi reports to the terminal via OSC 7501. | `framework/crates/drivers/src/omp/launch.rs` `prepare()`, `framework/crates/drivers/src/omp/launch.rs` `overlay()`, `framework/crates/drivers/src/omp/launch.rs` `extension()` | `framework/crates/drivers/src/omp/launch.rs` `a_facade_server_of_the_person_s_own_withholds_no_tools`, `a_run_turns_oh_my_pi_s_own_state_reports_on`, `framework/tests/tests/providers.rs` `oh_my_pi_s_extension_reports_its_session_and_no_state` | implemented |

Facts that the table does not state:

- **START-33** `mcp.shared=false` and `mcp.idleStopMinutes=0` keep the relay alive in Oh My Pi.

Rules that several CLIs share: START-18 and START-20 in [Startup](../spec/startup.md) and SEC-2, SEC-3 and SEC-21 in
[Security](../spec/security.md).

## Recordings and tests

The recordings are in `framework/crates/drivers/src/omp/cases/`. After a change there, run in `framework/`:
`scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers`.
