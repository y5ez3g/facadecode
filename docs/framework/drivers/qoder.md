# Qoder

This page describes how Facade Framework starts Qoder, sends it messages and reads its screen.

Read this page before you change `framework/crates/drivers/src/qoder/`. What holds for every CLI is not repeated here:
the start sequence is in [Startup](../spec/startup.md), sending in [Messaging](../spec/messaging.md), and the run
credential in [Security](../spec/security.md). Recordings come from Qoder 1.1.112, with the model menu also at 1.1.101.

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

The command is `qoder`, or the program that your entry names. Your chosen model goes with `--model`, your chosen effort
with `--reasoning-effort`.

### 1. YOLO

| How the agent starts | What the launch gets |
| --- | --- |
| YOLO off, whoever starts it | Nothing added. Qoder asks for approvals as you set it up, keeps its sandbox, and updates itself. |
| YOLO on, started in front of you | `--permission-mode bypass_permissions`. No folder-trust setting is added, so Qoder's own trust stays as you left it. |
| YOLO on, in the background or by an agent | The same, plus trust for this folder and updates off, in the run's settings. |

- **Sandbox.** `bypass_permissions` turns approvals off for this run. No separate sandbox option is passed.
- **Questions at the start.** None is answered. Qoder trusts a folder from its settings, so an unattended start carries
  its trust in the run's settings instead of pressing an answer: `"permissions": {"trustDirectories": [<this folder>]}`.
- **Updates.** With YOLO on and nobody there, the run's settings carry `"general": {"enableAutoUpdate": false}`.
- **What can still stop the first message.** No question that we know of, if Facade Framework could build the run's
  settings (see “Known limits”). If Qoder needs a sign-in, it waits for you.

### 2. Approvals

With YOLO off, Qoder asks in a numbered menu (`1. Allow once`, `2. …`). The card shows `Waiting for you` until you or an
agent that can reach this one answers in the terminal.

Facade Framework's own tools are never asked about: the run's MCP entry is marked `"trust": true`, with YOLO on or off.

### 3. MCP server

- **Where.** Qoder's standard configuration: a run file, `mcp.json` in the run's folder, passed with `--mcp-config`. Its
  `facade` entry is a stdio server with a timeout of 3,660,000 ms, longer than any Facade Framework tool call may run. A
  run file `settings.json` in the run's folder takes the place of a `--settings` you gave: it holds your settings with
  Facade Framework's `SessionStart` hook added (START-37).
- **Who writes and removes it.** Both files belong to this run alone and go with the run's folder. Your own user and
  project files stay in place.
- **Credential.** In the server entry's arguments, beside the relay program. The entry also sets the relay's
  `FACADE_HOME` to this Facade home.
- **Instructions.** How much of the server's instructions Qoder's model reads was never measured.
- **A `facade` server of your own.** Qoder's own order decides. Facade Framework does not look for yours and gives no
  warning (START-18).
- **When there are no tools.** If `facade-mcp` is missing, the run starts without Facade Framework's tools, and a launch
  note says why (START-18). The same holds if your `--settings` cannot be read or its `SessionStart` hooks are not a
  list.

### 4. Session ID

The run's settings carry a `SessionStart` hook, given to Qoder as a program and its arguments separately:

`facade hook session-start <file> --cli qoder --home <Facade home>`

The ID is a UUID. Facade Framework resumes with `--resume <id>` and, where it picks a new session, with
`--session-id <id>`.

Qoder keeps each session as a JSONL file in its configuration folder (`--config-dir`, `QODER_CONFIG_DIR`,
`QODER_CLI_HOME`, or `~/.qoder`), under `projects/<project>/<id>.jsonl`; the resume list reads titles there. The hook
reads `session_id` and `transcript_path` from its input.

## Typing

### 5. Delivery

After text typed directly, Facade Framework waits at least 180 ms before Enter. Otherwise the general rules in
[Messaging](../spec/messaging.md) apply. In shell mode, where a line of dashes has `!` between them, a message waits.

## Reading the screen

### 6. State, dialogs and the card

Qoder reports its state itself. Until its first report, the screen is read. A dialog counts at any time. Qoder's Chinese
wording is recognized as well.

| On screen | Read as |
| --- | --- |
| `Resuming session...` | Still starting |
| `How would you like to authenticate for this project?`, `Sign in to get started, or exit the application.` or `Waiting for authentication...` | Waiting for sign-in |
| `Do you trust the files in this folder?`, `Do you want to proceed?`, or a menu with `1. Allow once` | Waiting for approval |
| `Generating...`, `Thinking...`, or a line that ends with `(esc to cancel, …)` | Working |
| A line of keys such as `↑/↓ navigate · enter select` at the bottom | A dialog is up; a message waits |
| A line of dashes with `!` between them | Shell mode; a message waits |
| None of these, with the input box there | Idle |

### 7. Refinements

None.

## Outside the seven

| Still done | Why it stays | When it can go |
| --- | --- | --- |
| A relay without the run's credential acts as this agent only if Qoder started it directly (SEC-25) | A `facade` server that you set up yourself starts such a relay. Without the check, its calls would count as a guest's. | Stays |
| A prompt hook that version 0.1.0 or 0.1.1 set up (`UserPromptSubmit`) is still answered; prompts of subagents, which carry `agent_id`, are ignored | A run that one of them started may report its session only that way | When such a run can no longer be resumed |

## Known limits

- **Settings that cannot be merged.** If your `--settings` cannot be read, or its `SessionStart` hooks are not a list,
  the run starts with your settings alone: no session hook, no trust for the folder, and updates as you set them. Read
  from the code, not seen in use.
- **Qoder's fallback to `auto`.** If `--model` names an unlisted model, Qoder 1.1.106 starts the session on `auto`,
  which uses the account's Qoder quota. Qoder reports the fallback once on screen and in its own log. The status line
  shows `Auto`. Qoder lists a custom provider's models only if the provider appears in a file Qoder reads directly, such
  as the project's `.qoder/settings.json`. A provider supplied only through `--settings` does not count. Facade
  Framework passes the model name through without checking it.

## Rules

The rule that covers only Qoder:

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| START-37 | WHEN Qoder starts, THE wiring MUST use `--mcp-config` to supply an MCP configuration that marks the server as trusted and MUST use `--settings` to supply the person's settings with a `SessionStart` hook. THE wiring MUST NOT add a hook that runs on every prompt. | `framework/crates/drivers/src/qoder/launch.rs` `prepare()`, `add_hooks()` | `framework/crates/drivers/src/qoder/launch.rs` `start_37_qoder_reports_the_session_from_its_start_hook_alone` | implemented |

Facts that the table does not state:

- **START-37** Qoder blocks the hook in an untrusted folder. Trusting the folder later does not trigger it for the open
  session. If the person also selected that session with an option such as `--continue`, Facade Framework may never
  learn its ID and may be unable to resume it.

Rules that several CLIs share: START-18, START-20 and START-23 in [Startup](../spec/startup.md), SEC-2, SEC-3 and SEC-21
in [Security](../spec/security.md) and LIFE-24 and LIFE-48 in [Lifecycle](../spec/lifecycle.md).

## Recordings and tests

The recordings are in `framework/crates/drivers/src/qoder/cases/`. After a change there, run in `framework/`:
`scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers`.
