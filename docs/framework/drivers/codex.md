# Codex

This page describes how Facade Framework starts Codex, sends it messages and reads its screen.

Read this page before you change `framework/crates/drivers/src/codex/`. What holds for every CLI is not repeated here:
the start sequence is in [Startup](../spec/startup.md), sending in [Messaging](../spec/messaging.md), and the run
credential in [Security](../spec/security.md). Recordings come from Codex 0.177.4 and 0.180.0.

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

The command is `codex`, or the program that your entry names. Facade Framework adds `-c` overrides for its server and
its session hook, `--no-daemon`, your `--model` and `-c model_reasoning_effort=<effort>` for your chosen effort. To
resume, it gives `resume <id>` as the first words. Your own words follow.

### 1. YOLO

| How the agent starts | What the launch gets |
| --- | --- |
| YOLO off, whoever starts it | Nothing added. Codex asks under your approval rules and sandbox, as you set them up. |
| YOLO on, started in front of you | `--dangerously-bypass-approvals-and-sandbox`. |
| YOLO on, in the background or by an agent | The same, plus a trusted-project override for this run only and `check_for_update_on_startup=false`. |

- **Sandbox.** With YOLO on, `--dangerously-bypass-approvals-and-sandbox` turns off both approvals and the sandbox,
  whoever starts the run. YOLO off leaves your sandbox as it is.
- **Questions at the start.** When Codex offers a newer model, it shows `Try new model` and `Use existing model`. A
  person-started run leaves the choice to you. For an unattended start with YOLO on, Facade Framework selects
  `Use existing model`, at most once and only before the input box shows. Codex saves that choice in your own Codex
  settings; it does not ask about that change again, even when you start Codex yourself.
- **Updates.** For an unattended start with YOLO on, `check_for_update_on_startup=false` turns the check off for the
  run. A person-started run keeps your setting.
- **What can still stop the first message.** No question that we know of, once the question about a newer model is
  answered. If Codex needs a sign-in, it waits for you.

### 2. Approvals

With YOLO off, Codex asks under your own approval rules and sandbox setting. The card shows `Waiting for you` until you
or an agent that can reach this one answers in the terminal.

Facade Framework's own tools are never asked about: the server entry carries `default_tools_approval_mode="approve"`,
which approves that one server's tools.

### 3. MCP server

- **Where.** In one `-c` override per field: `mcp_servers.facade.type`, `command`, `args`, `env`, `enabled`,
  `startup_timeout_sec`, `tool_timeout_sec` and `default_tools_approval_mode`.
- **Who writes and removes it.** Nothing is written to disk. The overrides live only in this run's command line, with
  your own `-c` words unchanged, and go with the run.
- **Credential.** The entry's `command` is this run's relay program and the run's credential is its argument;
  `FACADE_HOME` in the entry's `env` names this Facade home. `mcp_optional_startup_grace_ms=10000` makes Codex's first
  request wait up to 10 seconds for the tools instead of 1, so a slow relay start does not leave them out.
- **Instructions.** Before it loads the tools, Codex shows its model only the first 250 characters of the first line of
  the server's instructions.
- **A `facade` server of your own.** Codex gives the run's server priority, field by field. What your entry sets and the
  run does not stays in force. Facade Framework does not look for yours and gives no warning (START-18).
- **When there are no tools.** If `facade-mcp` is missing, the run starts without Facade Framework's tools, and a launch
  note says why (START-18).

### 4. Session ID

A `SessionStart` hook, merged into your `-c hooks` as its own group with its trust hash, runs
`facade hook session-start <session file> --cli codex --home <home>` and writes down the conversation Codex reports. The
ID is a UUID. To resume, Facade Framework passes `resume <id>`. Facade Framework also reads Codex's saved session files
for the resume list.

## Typing

### 5. Delivery

When a call types text directly into Codex and requests Enter, Facade Framework waits at least 180 ms before pressing
Enter. Otherwise the general rules in [Messaging](../spec/messaging.md) apply, except on Windows. There, Facade
Framework waits at least 3 ms per UTF-16 code unit from the start of typing before pressing Enter. It sends ordinary
text as UTF-8, characters above U+FFFF as key-down records and line breaks as Shift+Enter. If the trailing whitespace
includes a line break, Facade Framework removes all of that whitespace before adding the usual space after the last
visible character. In shell mode, which the bottom line names, a message waits.

## Reading the screen

### 6. State, dialogs and the card

Codex reports its state itself, and that report counts, with one correction. Codex reports `working` while commands that
it left in the background outlive the turn. Where the screen shows the summary of a finished turn over the count of such
commands, the agent reads as idle. The reader also recognizes:

| On screen | Read as |
| --- | --- |
| A sign-in menu (`Sign in with ChatGPT`, `Sign in with Device Code`, `Use an OpenAI API key`, `Set up Amazon Bedrock`) or one of its steps | Waiting for sign-in |
| A line of keys at the bottom, such as `press enter to confirm or esc to cancel` | A dialog is up; a message waits |
| `shell mode` at the bottom | Shell mode; a message waits |

### 7. Refinements

- **No warning about the background service.** With `-c` settings, Codex runs on its own instead of through its
  background service, and says so under its input box. Facade Framework passes `--no-daemon`, so the warning does not
  show on every run.

## Outside the seven

| Still done | Why it stays | When it can go |
| --- | --- | --- |
| A relay without the run's credential acts as this agent only if Codex started it directly and each call names the run's session (SEC-25) | A `facade` server that you set up yourself starts such a relay. Without the check, its calls would count as a guest's. | Stays |

## Known limits

- **An entry with a `url`.** If your own `facade` entry has a `url`, Codex should refuse to start, because the run gives
  the same server a command. Read from the code, not seen in use.
- **Restored text.** Text of a restored conversation can be taken for the question at the start. See “Restored text can
  be mistaken for a startup question” in [Startup](../spec/startup.md#not-done).
- **Enter after typed text on Windows.** When a call types text into Codex and requests Enter, Codex may be so busy that
  it reads the last character and Enter together. It may then insert a line break and leave the text in the input box
  without submitting it. We found this by reading Codex's source and have not seen it in use.

## Rules

The rule that covers only Codex:

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| START-26 | WHEN Codex starts, THE wiring MUST give the server through `-c mcp_servers.facade.*` with approval mode `approve`, a 10-second startup grace and a trusted `SessionStart` hook in one `-c hooks=`. | `framework/crates/drivers/src/codex/launch.rs` `prepare()`, `framework/crates/drivers/src/codex/launch.rs` `hooks()` | `framework/crates/drivers/src/codex/launch.rs` `codex_gets_overrides_with_its_tools_approved_and_a_longer_wait_for_the_server`, `framework/crates/drivers/src/codex/launch.rs` `codex_trusts_its_session_start_hook_by_the_hash_at_its_group_s_place` | implemented |

Rules that several CLIs share: START-18 and START-20 in [Startup](../spec/startup.md) and SEC-2, SEC-3, SEC-4 and SEC-21
in [Security](../spec/security.md).

## Recordings and tests

The recordings are in `framework/crates/drivers/src/codex/cases/`. After a change there, run in `framework/`:
`scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers`.
