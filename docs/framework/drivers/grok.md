# Grok Build

This page describes how Facade Framework starts Grok Build, sends it messages and reads its screen.

Read this page before you change `framework/crates/drivers/src/grok/`. What holds for every CLI is not repeated here:
the start sequence is in [Startup](../spec/startup.md), sending in [Messaging](../spec/messaging.md), and the run
credential in [Security](../spec/security.md). Recordings come from Grok Build 1.0.122, 2.0.21 and 2.0.25, and real
sessions of 2026-12-29.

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

The command is `grok`, or the program that your entry names. Facade Framework passes `-s <id>` with a new session's ID
and your `--model`. Grok Build takes no effort; choosing one is an error. To resume, it passes `--resume <id>` instead
of `-s`. It also sets `GROK_PROMPT_SUGGESTIONS=0` on every run.

### 1. YOLO

| How the agent starts | What the launch gets |
| --- | --- |
| YOLO off, whoever starts it | Nothing added for approvals; Grok Build asks under the mode you set up. |
| YOLO on, started in front of you | `--always-approve`; for a new session also `GROK_SANDBOX=off`. |
| YOLO on, in the background or by an agent | The same, plus `GROK_FOLDER_TRUST=0` and `--no-auto-update`. |

- **Sandbox.** A resumed conversation keeps its original sandbox setting. With YOLO on, Facade Framework passes
  `--sandbox=` on resume only if `GROK_SANDBOX` is nonempty and you haven't supplied `--sandbox`. The driver preserves
  an explicit option and ignores an empty variable.
- **Questions at the start.** For an unattended start with YOLO on, `GROK_FOLDER_TRUST=0` turns the folder trust check
  off for that run only. Grok Build does not save the folder as trusted. A person-started run asks as Grok Build does
  for you yourself.
- **Updates.** `--no-auto-update` is passed for an unattended start with YOLO on. A person-started run keeps your
  setting.
- **What can still stop the first message.** No question that we know of. If Grok Build needs a sign-in, it waits for
  you.

### 2. Approvals

With YOLO off, Grok Build asks under the mode you set up. The card shows `Waiting for you` until you or an agent that
can reach this one answers in the terminal.

Facade Framework's own tools are never asked about: `--allow MCPTool(facade__*)` allows the `facade` server's tools by
name, and nothing else.

### 3. MCP server

- **Where.** In `.grok/config.toml` in the workspace folder, as a `[mcp_servers.facade]` table every run in the folder
  shares.
- **Who writes and removes it.** The first run in the folder appends the table; the last to end takes it back out. A
  file you had comes back byte for byte; a file Facade Framework created is deleted.
- **Credential.** The entry's command is the shared launcher of this installation's relay, its `env` holds
  `FACADE_HOME`, and the run's credential reaches it through `FACADE_RUN_TOKEN` in the run's environment.
- **Instructions.** The model reads all of the server's instructions.
- **A `facade` server of your own.** Grok Build gives the run's server priority if Facade Framework can add or reuse its
  entry in the project's file. Another `facade` entry in that file leaves the run without tools, and a launch note says
  why. A `facade` server from Claude Code's or Cursor's configuration does not load beside the run's.
- **When there are no tools.** If `facade-mcp` is missing, the run starts without Facade Framework's tools, and a launch
  note says why (START-18). The same holds if the entry in the project's file cannot be added.

### 4. Session ID

Facade Framework generates a random version 4 UUID for each new session and passes it with `-s`. A shared hook in
`.grok/hooks/facade.json`, written by the first run in a folder and deleted by the last only if Facade Framework created
it and its contents are unchanged, runs `facade hook session-start --cli grok --home <home>`; it names the Facade home
and carries no run ID, session path or credential. `FACADE_AGENT` selects the candidate run. The report counts only
where the run's own Grok Build process is the one above the hook: the process directly below the keeper, which started
it. Any other process with the same file, or named `grok`, counts as a nested one, and its reports are ignored. To
resume, Facade Framework passes `--resume <id>`. Facade Framework also reads Grok Build's saved sessions for the resume
list. Facade Framework refuses an option that opens a session without naming it, such as `--continue`, because Grok
Build does not report which one it opens.

## Typing

### 5. Delivery

After text typed directly, Facade Framework waits at least 180 ms before Enter. Otherwise the general rules in
[Messaging](../spec/messaging.md) apply, except on Windows. There, Facade Framework waits at least 3 ms per UTF-16 code
unit from the start of typing before pressing Enter. It sends ordinary text as UTF-8, characters above U+FFFF as
key-down records and line breaks as Alt+Enter. If the trailing whitespace includes a line break, Facade Framework
removes all of that whitespace before adding the usual space after the last visible character. While the composer's edge
shows `run shell`, a message waits.

## Reading the screen

### 6. State, dialogs and the card

Grok Build reports its state itself. Until its first report, the screen is read. A dialog counts at any time.

| On screen | Read as |
| --- | --- |
| `Starting session…`, or `Resume session` with `ctrl+r` | Still starting |
| `Choose a sign-in`, or a line of sign-in keys with `Continue signed out Esc` | Waiting for sign-in |
| `Do you trust the contents of this directory?`, or a numbered menu with `Yes`, `No`, `Always` or `Never` | Waiting for approval |
| Another numbered menu in a frame | A question (`Waiting for you`) |
| A line that ends with `[stop]` | Working |
| None of these, with the framed composer there | Idle |

### 7. Refinements

- **No suggestions in the input box.** `GROK_PROMPT_SUGGESTIONS=0` is set for every run. Otherwise Grok Build's own
  suggestions stand in the box, where they could be sent as yours.

## Outside the seven

| Still done | Why it stays | When it can go |
| --- | --- | --- |
| A relay without the run's credential acts as this agent only if Grok Build started it directly (SEC-25) | A `facade` server that you set up yourself starts such a relay. Without the check, its calls would count as a guest's. | Stays |
| A shared entry that version 0.1.0 or 0.1.1 wrote is still taken out | It would otherwise stay in your file | When such a run can no longer be resumed |

## Known limits

- **A sandbox stays with its session.** With YOLO turned on later, a resumed session keeps the sandbox it started with,
  and commands can fail in it (SEC-2).
- **A Grok Build that you start inside the run's terminal** is a session of its own, and its reports are ignored.
- **The shared files.** See “Known limits of shared project entries” in [Startup](../spec/startup.md#not-done).
- **Folders trusted by 0.1.0 and 0.1.1.** Those versions passed `--trust`, and Grok Build saved such folders as trusted.
  Facade Framework does not take them back out (START-61).

## Rules

The rule that covers only Grok Build:

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| START-61 | IF a Grok Build launch request specifies a reasoning effort, THEN Facade Framework MUST reject the request. WHEN Grok Build starts, Facade Framework MUST set `GROK_PROMPT_SUGGESTIONS=0`. WHEN the run uses the shared entry, Facade Framework MUST set `FACADE_RUN_TOKEN`. WHILE YOLO is off, Facade Framework MUST add `--allow MCPTool(facade__*)`. WHILE YOLO is on, Facade Framework MUST add `--always-approve`, MUST set `GROK_SANDBOX=off` for a new session and MUST set `GROK_FOLDER_TRUST=0` for an unattended launch. IF a launch with YOLO on opens a saved session, the launch environment sets `GROK_SANDBOX` and the person passes no `--sandbox`, THEN Facade Framework MUST add `--sandbox=`. WHILE the launch is unattended with YOLO on, Facade Framework MUST add `--no-auto-update`. | `framework/crates/drivers/src/grok/grok.json` `launch`, `framework/crates/drivers/src/grok/grok.json` `launch.yolo`, `framework/crates/drivers/src/grok/launch.rs` `prepare()`, `turn_sandbox_off()`, `framework/crates/kernel/src/interface/entries.rs` `choice_refusal()` | `framework/crates/drivers/src/grok/launch.rs` `grok_yolo_approves_every_tool_and_trusts_only_unattended`, `framework/crates/drivers/src/grok/launch.rs` `grok_keeps_its_normal_approvals_with_yolo_off`, `sec_2_yolo_turns_the_sandbox_off_for_a_new_session_only`, `framework/tests/tests/providers.rs` `grok_starts_takes_messages_and_resumes_its_session`, `framework/crates/drivers/tests/entries.rs` `a_start_s_choice_wins_and_a_type_without_one_refuses_it` | implemented |

Facts that the table does not state:

- **START-61** Grok Build saves a session's sandbox profile and refuses to resume the session if `--sandbox` or
  `GROK_SANDBOX` names another one. An empty `--sandbox=` takes precedence over the variable and names none.
  `GROK_FOLDER_TRUST=0` turns the folder trust check off for the run, and Grok Build does not save the folder as
  trusted. With `--trust`, it does.

Rules that several CLIs share: START-17, START-18, START-20, START-39 and START-67 in [Startup](../spec/startup.md),
SEC-2, SEC-3, SEC-21, SEC-42 and SEC-43 in [Security](../spec/security.md) and LIFE-24 and LIFE-48 in
[Lifecycle](../spec/lifecycle.md).

## Recordings and tests

The recordings are in `framework/crates/drivers/src/grok/cases/`. After a change there, run in `framework/`:
`scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers`.
